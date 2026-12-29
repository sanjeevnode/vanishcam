//! The parts of VanishCam that live on the Windows desktop: the icon by the
//! clock and the keyboard shortcut. Both are off unless switched on.
//!
//! Windows delivers both through a window, so a thread of its own keeps a
//! hidden one and waits for messages.

use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, SendInput, UnregisterHotKey, HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD,
    KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    MOD_WIN, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use vanishcam_engine::Trigger;

use crate::background::{Core, DeskState};
use crate::logfile::log;
use crate::pipeline::Command;
use crate::shortcut::Shortcut;

/// The tray icon's message to its window.
const WM_TRAY: u32 = WM_APP + 1;
/// "The settings changed": sent from other threads.
const WM_APPLY: u32 = WM_APP + 2;
const HOTKEY_ID: i32 = 1;
const TIMER_ID: usize = 1;

/// What the settings ask for.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Wanted {
    pub tray: bool,
    pub shortcut: Option<Shortcut>,
}

/// The desktop thread, as the rest of the program sees it.
pub struct Desk {
    wanted: Arc<Mutex<Wanted>>,
    /// The hidden window, once it exists. Kept as a number, because a window
    /// handle may not be passed between threads as it is.
    window: Arc<AtomicIsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Desk {
    pub fn start(core: Arc<Core>, stop: Arc<AtomicBool>, wanted: Wanted) -> Desk {
        let wanted = Arc::new(Mutex::new(wanted));
        let window = Arc::new(AtomicIsize::new(0));
        let thread = {
            let (wanted, window) = (Arc::clone(&wanted), Arc::clone(&window));
            std::thread::Builder::new()
                .name("vanishcam-desk".into())
                .spawn(move || run(core, stop, wanted, window))
                .ok()
        };
        Desk {
            wanted,
            window,
            thread,
        }
    }

    /// Shows or hides the icon and sets or clears the shortcut.
    pub fn apply(&self, wanted: Wanted) {
        *self.wanted.lock().unwrap_or_else(|p| p.into_inner()) = wanted;
        let window = self.window.load(Ordering::SeqCst);
        if window != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(window as *mut _)), WM_APPLY, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Waits for the thread to finish. It does so once `stop` is set.
    pub fn join(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Everything the window's code needs. It lives on the desk thread only.
struct State {
    core: Arc<Core>,
    stop: Arc<AtomicBool>,
    wanted: Arc<Mutex<Wanted>>,
    icon: HICON,
    tray_shown: bool,
    shortcut: Option<Shortcut>,
    tip: String,
    /// Windows' "the taskbar has just been made" message, sent when Explorer
    /// restarts: the icon has to be put back.
    taskbar_created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `with` on the state. The borrow never lasts across a call that can
/// send this window another message, or the two would collide.
fn state<T>(with: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|cell| cell.borrow_mut().as_mut().map(with))
}

/// The icon: a half disc breaking up into dots, in VanishCam's blue so it
/// shows on a light taskbar and a dark one. It is the same upside down, so
/// the order Windows wants its rows in cannot get it wrong.
fn make_icon() -> HICON {
    const SIZE: usize = 32;
    let dots: [(f32, f32, f32); 7] = [
        (19.5, 16.0, 2.3),
        (21.0, 9.5, 2.0),
        (21.0, 22.5, 2.0),
        (25.0, 13.0, 1.7),
        (25.0, 19.0, 1.7),
        (26.5, 7.0, 1.3),
        (26.5, 25.0, 1.3),
    ];
    let inside = |x: f32, y: f32| {
        let half_disc = x <= 15.5 && (x - 16.0).hypot(y - 16.0) <= 12.5;
        half_disc
            || dots
                .iter()
                .any(|(cx, cy, radius)| (x - cx).hypot(y - cy) <= *radius)
    };
    let mut colour = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            // Sixteen samples a pixel, for smooth edges.
            let covered = (0..16)
                .filter(|sample| {
                    inside(
                        x as f32 + (sample % 4) as f32 / 4.0 + 0.125,
                        y as f32 + (sample / 4) as f32 / 4.0 + 0.125,
                    )
                })
                .count();
            let pixel = &mut colour[(y * SIZE + x) * 4..][..4];
            pixel.copy_from_slice(&[255, 132, 86, (covered * 255 / 16) as u8]);
        }
    }
    let mask = [0u8; SIZE * SIZE / 8];
    unsafe {
        CreateIcon(
            None,
            SIZE as i32,
            SIZE as i32,
            1,
            32,
            mask.as_ptr(),
            colour.as_ptr(),
        )
    }
    .unwrap_or_default()
}

fn copy_into(target: &mut [u16], text: &str) {
    let last = target.len() - 1;
    for (slot, unit) in target[..last].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
}

fn icon_data(window: HWND, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: core::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    copy_into(&mut data.szTip, tip);
    data
}

fn tip_now(core: &Core) -> String {
    let status = core.status();
    match status.problem {
        Some(problem) => format!("VanishCam: {problem}").chars().take(120).collect(),
        None => format!("VanishCam: you are {}", status.visibility),
    }
}

fn modifiers(shortcut: &Shortcut) -> HOT_KEY_MODIFIERS {
    let mut held = MOD_NOREPEAT;
    for (on, modifier) in [
        (shortcut.ctrl, MOD_CONTROL),
        (shortcut.alt, MOD_ALT),
        (shortcut.shift, MOD_SHIFT),
        (shortcut.win, MOD_WIN),
    ] {
        if on {
            held |= modifier;
        }
    }
    held
}

/// Makes the icon and the shortcut match what the settings ask for, and
/// tells the rest of the program how that went.
fn apply(window: HWND) {
    let Some((wanted, icon, shown, shortcut, core)) = state(|state| {
        let wanted = *state.wanted.lock().unwrap_or_else(|p| p.into_inner());
        (
            wanted,
            state.icon,
            state.tray_shown,
            state.shortcut,
            Arc::clone(&state.core),
        )
    }) else {
        return;
    };
    let mut problem = None;

    let mut now_shown = shown;
    if wanted.tray && !shown {
        let tip = tip_now(&core);
        now_shown = unsafe { Shell_NotifyIconW(NIM_ADD, &icon_data(window, icon, &tip)) }.as_bool();
        if now_shown {
            state(|state| state.tip = tip);
        } else {
            problem = Some(String::from("Windows did not accept the tray icon"));
        }
    } else if !wanted.tray && shown {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(window, icon, ""));
        }
        now_shown = false;
    }

    let mut now_shortcut = shortcut;
    if wanted.shortcut != shortcut {
        if shortcut.is_some() {
            unsafe {
                let _ = UnregisterHotKey(Some(window), HOTKEY_ID);
            }
            now_shortcut = None;
        }
        if let Some(asked) = wanted.shortcut {
            match unsafe { RegisterHotKey(Some(window), HOTKEY_ID, modifiers(&asked), asked.key as u32) } {
                Ok(()) => now_shortcut = Some(asked),
                Err(_) => problem = Some(format!("the shortcut {} is already used by another program; choose another with `vanishcam set shortcut`", asked.name())),
            }
        }
    }

    state(|state| {
        state.tray_shown = now_shown;
        state.shortcut = now_shortcut;
    });
    if let Some(problem) = &problem {
        log!("desktop: {problem}");
    }
    core.set_desk(DeskState {
        tray_shown: now_shown,
        shortcut: now_shortcut.map(|shortcut| shortcut.name()),
        problem,
    });
}

/// Runs a `vanishcam` command, without a window, as the menu's way of doing
/// exactly what the terminal does.
fn run_command(arguments: &[&[&str]]) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let arguments: Vec<Vec<String>> = arguments
        .iter()
        .map(|one| one.iter().map(|word| word.to_string()).collect())
        .collect();
    let _ = std::thread::Builder::new()
        .name("vanishcam-menu".into())
        .spawn(move || {
            // One after the other: "dashboard on", then "dashboard open".
            for one in arguments {
                let _ = std::process::Command::new(&exe)
                    .args(&one)
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .status();
            }
        });
}

fn show_menu(window: HWND) {
    const TOGGLE: usize = 1;
    const CAPTURE: usize = 2;
    const DASHBOARD: usize = 3;
    const STOP: usize = 4;
    let Some(core) = state(|state| Arc::clone(&state.core)) else {
        return;
    };
    let status = core.status();
    let chosen = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let toggle = if status.visibility == "invisible" {
            w!("Reappear")
        } else {
            w!("Disappear")
        };
        let _ = AppendMenuW(menu, MF_STRING, TOGGLE, toggle);
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CAPTURE,
            w!("Take the photo of the empty room (5 seconds)"),
        );
        let _ = AppendMenuW(menu, MF_STRING, DASHBOARD, w!("Open the dashboard"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, STOP, w!("Stop VanishCam"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu does not close when clicked away from.
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            window,
            None,
        );
        let _ = DestroyMenu(menu);
        chosen.0 as usize
    };
    match chosen {
        TOGGLE => {
            if let Err(problem) = core.pipeline.ask(Command::Trigger(Trigger::Toggle)) {
                log!("menu: {problem}");
            }
        }
        CAPTURE => run_command(&[&["background", "capture"]]),
        DASHBOARD => run_command(&[&["dashboard", "on"], &["dashboard", "open"]]),
        STOP => run_command(&[&["stop"]]),
        _ => {}
    }
}

/// Once a second: keep the icon's words current, and leave when told to.
fn tick(window: HWND) {
    let Some((stop, core, shown, icon, tip)) = state(|state| {
        (
            state.stop.load(Ordering::SeqCst),
            Arc::clone(&state.core),
            state.tray_shown,
            state.icon,
            state.tip.clone(),
        )
    }) else {
        return;
    };
    if stop {
        unsafe {
            let _ = DestroyWindow(window);
        }
        return;
    }
    if shown {
        let now = tip_now(&core);
        if now != tip {
            let mut data = icon_data(window, icon, &now);
            data.uFlags = NIF_TIP;
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            }
            state(|state| state.tip = now);
        }
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TRAY => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP || event == WM_CONTEXTMENU {
                show_menu(window);
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if let Some(core) = state(|state| Arc::clone(&state.core)) {
                match core.pipeline.ask(Command::Trigger(Trigger::Toggle)) {
                    Ok(answer) => log!("shortcut: {answer}"),
                    Err(problem) => log!("shortcut: {problem}"),
                }
            }
            LRESULT(0)
        }
        WM_APPLY => {
            apply(window);
            LRESULT(0)
        }
        WM_TIMER => {
            tick(window);
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some((shown, icon, shortcut)) =
                state(|state| (state.tray_shown, state.icon, state.shortcut))
            {
                unsafe {
                    if shown {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(window, icon, ""));
                    }
                    if shortcut.is_some() {
                        let _ = UnregisterHotKey(Some(window), HOTKEY_ID);
                    }
                    PostQuitMessage(0);
                }
            }
            LRESULT(0)
        }
        other => {
            let taskbar_created = state(|state| state.taskbar_created).unwrap_or(0);
            if other == taskbar_created && taskbar_created != 0 {
                // Explorer restarted and lost the icon: put it back.
                state(|state| state.tray_shown = false);
                apply(window);
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
    }
}

fn run(
    core: Arc<Core>,
    stop: Arc<AtomicBool>,
    wanted: Arc<Mutex<Wanted>>,
    shared_window: Arc<AtomicIsize>,
) {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            lpszClassName: w!("VanishCamDesk"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            log!("desktop: the window class could not be registered");
            return;
        }
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        STATE.with(|cell| {
            *cell.borrow_mut() = Some(State {
                core,
                stop,
                wanted,
                icon: make_icon(),
                tray_shown: false,
                shortcut: None,
                tip: String::new(),
                taskbar_created,
            });
        });
        // A window that is never shown. It is not a message-only window,
        // because those are not told when the taskbar is made anew.
        let window = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("VanishCamDesk"),
            w!("VanishCam"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        ) {
            Ok(window) => window,
            Err(error) => {
                log!("desktop: the window could not be made: {}", error.message());
                return;
            }
        };
        shared_window.store(window.0 as isize, Ordering::SeqCst);
        SetTimer(Some(window), TIMER_ID, 1000, None);
        apply(window);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        shared_window.store(0, Ordering::SeqCst);
        if let Some(icon) = state(|state| state.icon) {
            let _ = DestroyIcon(icon);
        }
        STATE.with(|cell| *cell.borrow_mut() = None);
    }
}

/// Presses a shortcut's keys, as a person would. Used to check that the
/// shortcut works; nothing else in VanishCam types anything.
pub fn press(shortcut: &Shortcut) -> anyhow::Result<()> {
    let key = |code: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let held: Vec<u16> = [
        (shortcut.ctrl, VK_CONTROL),
        (shortcut.alt, VK_MENU),
        (shortcut.shift, VK_SHIFT),
        (shortcut.win, VK_LWIN),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, code)| code.0)
    .collect();
    let mut keys: Vec<INPUT> = held.iter().map(|code| key(*code, false)).collect();
    keys.push(key(shortcut.key, false));
    keys.push(key(shortcut.key, true));
    keys.extend(held.iter().rev().map(|code| key(*code, true)));
    let sent = unsafe { SendInput(&keys, core::mem::size_of::<INPUT>() as i32) };
    if sent as usize != keys.len() {
        anyhow::bail!("Windows took only {sent} of {} key presses", keys.len());
    }
    Ok(())
}
