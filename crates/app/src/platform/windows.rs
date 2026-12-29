//! The Windows 11 side: the virtual camera, the shared memory, installing the
//! camera part, and checking that it all works.

use std::fmt::Write as _;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, E_ACCESSDENIED, HANDLE,
    REGDB_E_CLASSNOTREG, WAIT_OBJECT_0,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject,
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, INFINITE,
};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use vanishcam_camera_link::mapping::Mapping;
use vanishcam_camera_link::pixels::{looks_like_placeholder, rgb_to_yuv};
use vanishcam_camera_link::{
    registration, CAMERA_DLL, CAMERA_NAME, CLSID, FRAME_BYTES, HEIGHT, WIDTH,
};
use vanishcam_engine::frame::{H, RGB_BYTES, W};
use vanishcam_engine::{testcard, VisionFiles};

use crate::ipc::{self, Request, Response, Status};
use crate::paths;
use crate::source::FrameSource;

#[path = "desk.rs"]
mod desk;
#[path = "webcam.rs"]
mod webcam;

pub use desk::{Desk, Wanted as DeskWanted};

/// Presses a shortcut's keys, to check that the shortcut works.
pub fn press_shortcut(shortcut: &crate::shortcut::Shortcut) -> anyhow::Result<()> {
    desk::press(shortcut)
}

/// Hides the console window Windows opened for this program, as it does
/// when it starts VanishCam at sign-in: a window that would only flash.
///
/// A window shared with anything else is left alone. Typed into a terminal,
/// the same command must not make the terminal disappear.
pub fn hide_console() {
    use windows::Win32::System::Console::{GetConsoleProcessList, GetConsoleWindow};
    unsafe {
        let mut attached = [0u32; 4];
        if GetConsoleProcessList(&mut attached) != 1 {
            return;
        }
        let console = GetConsoleWindow();
        if !console.is_invalid() {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(console, SW_HIDE);
        }
    }
}

// ------------------------------------------------------------ start at sign-in

/// Where Windows keeps what to start when this user signs in.
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("VanishCam");

/// The command Windows runs at sign-in, if VanishCam is set to start then.
pub fn autostart_command() -> Option<String> {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    let mut buffer = [0u16; 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let length = (bytes as usize / 2).min(buffer.len());
    Some(
        String::from_utf16_lossy(&buffer[..length])
            .trim_end_matches('\0')
            .to_string(),
    )
}

/// Sets or clears starting at sign-in, for this user only.
pub fn autostart(on: bool) -> anyhow::Result<()> {
    use windows::Win32::System::Registry::{
        RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    };
    if on {
        let exe = std::env::current_exe()?;
        let command: Vec<u16> = format!("\"{}\" start --hidden", exe.display())
            .encode_utf16()
            .chain([0])
            .collect();
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(command.as_ptr().cast()),
                (command.len() * 2) as u32,
            )
        };
        status
            .ok()
            .context("Windows did not accept the sign-in entry")?;
    } else {
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE) };
        if status.is_err() && status != ERROR_FILE_NOT_FOUND {
            status
                .ok()
                .context("Windows did not remove the sign-in entry")?;
        }
    }
    Ok(())
}

/// Opens the webcam called `name`, or the first one found if that is empty.
pub fn open_webcam(name: &str) -> anyhow::Result<Box<dyn FrameSource>> {
    Ok(Box::new(webcam::Webcam::open(name)?))
}

/// The names of the webcams, in Windows' order.
pub fn webcams() -> anyhow::Result<Vec<String>> {
    webcam::list()
}

/// Opens a link in the default browser, unless `VANISHCAM_NO_BROWSER` is
/// set, as it is in tests.
pub fn open_in_browser(link: &str) -> anyhow::Result<()> {
    if std::env::var_os("VANISHCAM_NO_BROWSER").is_some() {
        return Ok(());
    }
    // The link is handed to Windows as it is, not through a command line,
    // so nothing in it can be taken for a command.
    let (link, verb) = (HSTRING::from(link), w!("open"));
    let result = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            verb,
            &link,
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    // By Windows' own rule, anything above 32 means it worked.
    if result.0 as usize > 32 {
        Ok(())
    } else {
        bail!("Windows could not open the link")
    }
}

/// The first Windows build with `MFCreateVirtualCamera`: Windows 11.
const FIRST_SUPPORTED_BUILD: u32 = 22000;

// ---------------------------------------------------------------- the camera

/// The "VanishCam" camera. It exists for as long as this value does.
pub struct Camera {
    camera: IMFVirtualCamera,
}

/// Turns a Windows error into something a person can act on. `step` says
/// which call failed.
fn explain(step: &str, error: windows::core::Error) -> anyhow::Error {
    let code = error.code();
    if code == E_ACCESSDENIED {
        anyhow!(
            "Windows refused while {step} (access denied). Either camera access is switched off in {CAMERA_SETTINGS} (both \"Camera access\" and \"Let desktop apps access your camera\" must be on), or the Windows camera service cannot read the camera part; `vanishcam camera install` puts it where it can. [{code:?}]"
        )
    } else if code == REGDB_E_CLASSNOTREG {
        anyhow!("the camera part is not registered ({step}). Run `vanishcam camera install`. [{code:?}]")
    } else {
        anyhow!("{} ({step}) [{code:?}]", error.message())
    }
}

impl Camera {
    pub fn start() -> anyhow::Result<Camera> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .context("COM could not start")?;
            MFStartup(MF_VERSION, MFSTARTUP_FULL).context("Media Foundation could not start")?;
            let camera = MFCreateVirtualCamera(
                MFVirtualCameraType_SoftwareCameraSource,
                // Session: the camera goes when this program does.
                MFVirtualCameraLifetime_Session,
                // Current user: no administrator rights needed to run.
                MFVirtualCameraAccess_CurrentUser,
                &HSTRING::from(CAMERA_NAME),
                &HSTRING::from(CLSID),
                None,
            )
            .map_err(|e| explain("creating the camera", e))?;
            camera
                .Start(None)
                .map_err(|e| explain("starting the camera", e))?;
            Ok(Camera { camera })
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        unsafe {
            let _ = self.camera.Remove();
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

// --------------------------------------------------------- the shared memory

/// The background program's end of the shared memory.
pub struct FrameLink {
    mapping: Option<Mapping>,
}

impl FrameLink {
    pub fn new() -> FrameLink {
        FrameLink { mapping: None }
    }

    pub fn is_open(&self) -> bool {
        self.mapping.is_some()
    }

    /// Opens the memory once the camera part has created it. The error is
    /// empty when the memory simply is not there yet.
    pub fn open(&mut self) -> Result<(), String> {
        match Mapping::open() {
            Ok(mapping) if mapping.link().is_compatible() => {
                self.mapping = Some(mapping);
                Ok(())
            }
            Ok(_) => Err(String::from("it was made by a different version of the camera part; run `vanishcam camera install`")),
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Err(String::new()),
            Err(error) => Err(format!("{} [{:?}]", error.message(), error.code())),
        }
    }

    pub fn is_watched(&self, now: i64) -> bool {
        self.mapping
            .as_ref()
            .is_some_and(|m| m.link().is_watched(now))
    }

    pub fn frames_shown(&self) -> u64 {
        self.mapping
            .as_ref()
            .map_or(0, |m| m.link().stats().frames_delivered)
    }

    /// How long a frame waits to be handed to an app, in milliseconds, as
    /// the camera part measures it. Zero until it has.
    pub fn wait_ms(&self) -> f32 {
        self.mapping
            .as_ref()
            .map_or(0.0, |m| m.link().stats().wait as f32 / 10_000.0)
    }

    pub fn write(&self, frame: &[u8], now: i64) {
        if let Some(mapping) = &self.mapping {
            mapping.link().write_frame(frame, now, std::process::id());
        }
    }
}

// ------------------------------------------------------------------ starting

fn windows_build() -> Option<u32> {
    let mut buffer = [0u16; 32];
    let mut bytes = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let length = (bytes as usize / 2).min(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
        .trim_end_matches('\0')
        .trim()
        .parse()
        .ok()
}

/// Reads one of Windows' camera privacy switches for this user.
/// `sub_key` is "" for "Camera access" as a whole, or "\\NonPackaged" for
/// "Let desktop apps access your camera". `None` means the switch is not set.
fn camera_consent(sub_key: &str) -> Option<String> {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    let key = HSTRING::from(format!(
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\webcam{sub_key}"
    ));
    let mut buffer = [0u16; 32];
    let mut bytes = (buffer.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            w!("Value"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_err() {
        return None;
    }
    let length = (bytes as usize / 2).min(buffer.len());
    Some(
        String::from_utf16_lossy(&buffer[..length])
            .trim_end_matches('\0')
            .to_string(),
    )
}

/// The name of the camera privacy switch that is off, if one is.
fn camera_access_switched_off() -> Option<&'static str> {
    if camera_consent("").as_deref() == Some("Deny") {
        return Some("Camera access");
    }
    if camera_consent("\\NonPackaged").as_deref() == Some("Deny") {
        return Some("Let desktop apps access your camera");
    }
    None
}

const CAMERA_SETTINGS: &str = "Windows Settings, Privacy & security, Camera";

fn installed_dll() -> std::path::PathBuf {
    paths::installed_camera_dir().join(CAMERA_DLL)
}

fn same_contents(a: &Path, b: &Path) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Whether the camera part is in place in Windows.
enum CameraSetup {
    /// Registered, and the same as the copy next to `vanishcam.exe`.
    Ready,
    /// Never registered, or its file is gone.
    Missing,
    /// Registered, but from a different version than this download.
    Outdated,
}

fn camera_setup() -> CameraSetup {
    match registration::registered_path() {
        Some(path) if Path::new(&path).exists() => {
            let bundled = paths::bundled_camera_dll();
            if bundled.exists() && !same_contents(&bundled, Path::new(&path)) {
                CameraSetup::Outdated
            } else {
                CameraSetup::Ready
            }
        }
        _ => CameraSetup::Missing,
    }
}

/// Checks what `start` needs, and sets the camera up if it is not yet.
///
/// Windows only accepts a camera that is registered for the whole machine,
/// which takes administrator rights. So the first start, and the first start
/// after an update, asks for them once. Every other start does not.
/// Makes sure the camera can be created. `hidden` is how Windows starts
/// VanishCam at sign-in: nobody is there to answer a prompt, so nothing is
/// asked and nothing is printed.
pub fn ready_to_start(hidden: bool) -> anyhow::Result<()> {
    if let Some(build) = windows_build() {
        if build < FIRST_SUPPORTED_BUILD {
            bail!("VanishCam needs Windows 11. This is Windows build {build}; the camera feature arrived in build {FIRST_SUPPORTED_BUILD}.");
        }
    }
    // Windows refuses to create a camera for a user whose camera access is
    // off. Say so before asking for administrator permission for nothing.
    if let Some(switch) = camera_access_switched_off() {
        bail!("\"{switch}\" is switched off for you in {CAMERA_SETTINGS}. Switch it on, then run `vanishcam start` again.");
    }

    let reason = match camera_setup() {
        CameraSetup::Ready => return Ok(()),
        CameraSetup::Missing => {
            "The VanishCam camera has to be added to Windows. This happens once."
        }
        CameraSetup::Outdated => {
            "The VanishCam camera in Windows is from a different version and has to be updated."
        }
    };
    if !paths::bundled_camera_dll().exists() {
        bail!(
            "{} should be next to vanishcam.exe but is missing. Unzip the whole download.",
            CAMERA_DLL
        );
    }
    if hidden {
        bail!(
            "the camera is not set up for this version. Run `vanishcam start` once in a terminal."
        );
    }
    println!("{reason}");
    if !run_as_administrator("install")? {
        bail!("the camera could not be set up, so VanishCam was not started.");
    }
    if !matches!(camera_setup(), CameraSetup::Ready) {
        bail!("the camera still is not set up. `vanishcam doctor` shows what is missing.");
    }
    Ok(())
}

pub fn spawn_background() -> anyhow::Result<()> {
    Command::new(std::env::current_exe()?)
        .arg("__background")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // No window, and not tied to the terminal that started it.
        .creation_flags(CREATE_NO_WINDOW.0 | CREATE_NEW_PROCESS_GROUP.0)
        .spawn()
        .context("could not start the background program")?;
    Ok(())
}

// ------------------------------------------------- installing the camera part

fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0u32;
        let result = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            core::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        result.is_ok() && elevation.TokenIsElevated != 0
    }
}

fn exit_code(worked: bool) -> ExitCode {
    if worked {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Runs `action` with administrator rights and prints what it reported.
/// Returns whether it worked.
fn run_as_administrator(action: &str) -> anyhow::Result<bool> {
    let report =
        std::env::temp_dir().join(format!("vanishcam-{}-{action}.txt", std::process::id()));
    let _ = std::fs::remove_file(&report);

    let worked = if is_elevated() {
        perform(action, &report)?
    } else {
        println!("Windows will ask for administrator permission.");
        let exe = HSTRING::from(std::env::current_exe()?.as_os_str());
        let arguments = HSTRING::from(format!("__elevated {action} \"{}\"", report.display()));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: core::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(arguments.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        if let Err(error) = unsafe { ShellExecuteExW(&mut info) } {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                println!("You said no to the administrator prompt. Nothing was changed.");
                return Ok(false);
            }
            return Err(error).context("could not ask for administrator permission");
        }
        let mut exit = 1u32;
        unsafe {
            if WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0 {
                let _ = GetExitCodeProcess(info.hProcess, &mut exit);
            }
            let _ = CloseHandle(info.hProcess);
        }
        exit == 0
    };

    match std::fs::read_to_string(&report) {
        Ok(text) => print!("{text}"),
        Err(_) => println!("The administrator step left no report, so it probably did not run."),
    }
    let _ = std::fs::remove_file(&report);
    Ok(worked)
}

fn stop_background_first() {
    if let Ok(Some(_)) = ipc::send(&Request::Stop) {
        println!("Stopping VanishCam first.");
        let deadline = Instant::now() + Duration::from_secs(10);
        while matches!(ipc::send(&Request::Status), Ok(Some(_))) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

pub fn camera_install() -> anyhow::Result<ExitCode> {
    if !paths::bundled_camera_dll().exists() {
        bail!(
            "{} should be next to vanishcam.exe but is missing. Unzip the whole download.",
            CAMERA_DLL
        );
    }
    stop_background_first();
    let worked = run_as_administrator("install")?;
    if worked {
        println!("Start VanishCam with `vanishcam start`.");
    }
    Ok(exit_code(worked))
}

pub fn camera_uninstall() -> anyhow::Result<ExitCode> {
    stop_background_first();
    Ok(exit_code(run_as_administrator("uninstall")?))
}

pub fn camera_status() -> anyhow::Result<ExitCode> {
    match registration::registered_path() {
        None => {
            println!("The VanishCam camera is not registered. Run `vanishcam camera install`.");
            Ok(ExitCode::from(1))
        }
        Some(path) if !Path::new(&path).exists() => {
            println!("The VanishCam camera is registered at {path}, but that file is gone. Run `vanishcam camera install`.");
            Ok(ExitCode::from(1))
        }
        Some(path) => {
            println!("The VanishCam camera is registered.");
            println!("  Camera part   {path}");
            let bundled = paths::bundled_camera_dll();
            if bundled.exists() && !same_contents(&bundled, Path::new(&path)) {
                println!("  It differs from the copy next to vanishcam.exe. Run `vanishcam camera install` to update it.");
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// Stops Windows' camera services so the camera part's file can be replaced.
/// They start again by themselves the next time an app opens a camera.
fn stop_camera_services(report: &mut String) {
    for service in ["FrameServerMonitor", "FrameServer"] {
        let _ = Command::new("sc.exe")
            .args(["stop", service])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    std::thread::sleep(Duration::from_millis(1500));
    let _ = writeln!(report, "Restarted Windows' camera service. An app that was using a camera may need its camera turned on again.");
}

fn install(report: &mut String) -> anyhow::Result<()> {
    if let Some(build) = windows_build() {
        if build < FIRST_SUPPORTED_BUILD {
            bail!("VanishCam needs Windows 11. This is Windows build {build}.");
        }
    }
    let source = paths::bundled_camera_dll();
    if !source.exists() {
        bail!("{} is missing next to vanishcam.exe.", source.display());
    }
    let folder = paths::installed_camera_dir();
    let target = folder.join(CAMERA_DLL);
    std::fs::create_dir_all(&folder)
        .with_context(|| format!("could not create {}", folder.display()))?;

    if target.exists() && same_contents(&source, &target) {
        let _ = writeln!(
            report,
            "The camera part is already up to date: {}",
            target.display()
        );
    } else {
        if target.exists() {
            // The camera service keeps the old file open.
            stop_camera_services(report);
        }
        let mut copied = std::fs::copy(&source, &target);
        for _ in 0..10 {
            if copied.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
            copied = std::fs::copy(&source, &target);
        }
        copied
            .with_context(|| format!("could not copy the camera part to {}", target.display()))?;
        let _ = writeln!(report, "Copied the camera part to {}", target.display());
    }
    // A downloaded file carries a "came from the internet" mark, and Windows
    // can refuse to load it into the camera service. Remove the mark.
    let _ = std::fs::remove_file(format!("{}:Zone.Identifier", target.display()));

    // The camera part runs as the Local Service account (S-1-5-19) and writes
    // its log here.
    let logs = paths::machine_dir().join("logs");
    std::fs::create_dir_all(&logs)
        .with_context(|| format!("could not create {}", logs.display()))?;
    let _ = Command::new("icacls.exe")
        .arg(paths::machine_dir())
        .args(["/grant", "*S-1-5-19:(OI)(CI)M", "/T", "/Q"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    registration::register(&target.display().to_string())
        .map_err(|e| anyhow!("could not register the camera: {}", e.message()))?;
    let _ = writeln!(report, "The VanishCam camera is registered in Windows.");
    Ok(())
}

fn uninstall(report: &mut String) -> anyhow::Result<()> {
    registration::unregister()
        .map_err(|e| anyhow!("could not remove the registration: {}", e.message()))?;
    let target = installed_dll();
    if target.exists() {
        stop_camera_services(report);
        let mut removed = std::fs::remove_file(&target);
        for _ in 0..10 {
            if removed.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
            removed = std::fs::remove_file(&target);
        }
        removed.with_context(|| format!("could not delete {}", target.display()))?;
    }
    let _ = std::fs::remove_dir(paths::installed_camera_dir());
    let _ = writeln!(
        report,
        "The VanishCam camera is removed. Logs stay in {}.",
        paths::machine_dir().display()
    );
    Ok(())
}

/// The part of `camera install` and `camera uninstall` that needs
/// administrator rights. It writes what happened to `report`, because its own
/// window is hidden.
pub fn elevated(action: &str, report_path: &Path) -> anyhow::Result<ExitCode> {
    Ok(exit_code(perform(action, report_path)?))
}

/// Does the work of `action` and writes what happened to `report_path`.
/// Returns whether it worked.
fn perform(action: &str, report_path: &Path) -> anyhow::Result<bool> {
    let mut report = String::new();
    let result = match action {
        "install" => install(&mut report),
        "uninstall" => uninstall(&mut report),
        other => Err(anyhow!("unknown action `{other}`")),
    };
    let worked = match result {
        Ok(()) => true,
        Err(error) => {
            let _ = writeln!(report, "It did not work: {error:#}");
            false
        }
    };
    std::fs::write(report_path, report)
        .with_context(|| format!("could not write {}", report_path.display()))?;
    Ok(worked)
}

// ----------------------------------------------------------------- self-test

/// The two picture formats the camera offers.
#[derive(Clone, Copy)]
enum Format {
    /// What the Windows camera stack prefers.
    Nv12,
    /// What some older apps ask for. The camera part converts to it.
    Rgb32,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Format::Nv12 => "NV12",
            Format::Rgb32 => "RGB32",
        }
    }
}

struct Reading {
    cameras: Vec<String>,
    format: String,
    frames: u32,
    seconds: f32,
    test_cards: u32,
    counters: Vec<u64>,
}

unsafe fn friendly_name(device: &IMFActivate) -> String {
    let mut text = windows::core::PWSTR::null();
    let mut length = 0u32;
    if unsafe {
        device.GetAllocatedString(
            &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
            &mut text,
            &mut length,
        )
    }
    .is_err()
        || text.is_null()
    {
        return String::new();
    }
    let name = unsafe { text.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(text.0 as *const _)) };
    name
}

/// Windows lists a virtual camera under its name plus a note of its own, as
/// in "VanishCam (Windows Virtual Camera)". The note is Windows' wording and
/// may be translated, so only the start of the name is compared.
fn is_our_camera(listed: &str) -> bool {
    listed == CAMERA_NAME || listed.starts_with(&format!("{CAMERA_NAME} ("))
}

/// The VanishCam camera, opened exactly as an app opens it: through Windows'
/// camera service.
struct OurCamera {
    reader: IMFSourceReader,
    source: IMFMediaSource,
    format: Format,
    /// Every camera Windows listed.
    cameras: Vec<String>,
    /// The format Windows agreed to, in words.
    described: String,
}

const FIRST_VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

impl OurCamera {
    unsafe fn open(format: Format) -> anyhow::Result<OurCamera> {
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.context("no attribute store")?;
            attributes.SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )?;

            let mut list: *mut Option<IMFActivate> = core::ptr::null_mut();
            let mut count = 0u32;
            MFEnumDeviceSources(&attributes, &mut list, &mut count)
                .context("Windows could not list cameras")?;
            let mut cameras = Vec::new();
            let mut ours = None;
            if !list.is_null() {
                for slot in core::slice::from_raw_parts_mut(list, count as usize) {
                    if let Some(device) = slot.take() {
                        let name = friendly_name(&device);
                        if is_our_camera(&name) && ours.is_none() {
                            ours = Some(device);
                        }
                        cameras.push(name);
                    }
                }
                CoTaskMemFree(Some(list as *const _));
            }
            let Some(device) = ours else {
                bail!("Windows does not list a camera whose name starts with \"{CAMERA_NAME}\". It lists: {cameras:?}");
            };

            let source: IMFMediaSource = device
                .ActivateObject()
                .context("the camera could not be opened")?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, None)
                .context("the camera could not be read")?;

            let subtype = match format {
                Format::Nv12 => MFVideoFormat_NV12,
                Format::Rgb32 => MFVideoFormat_RGB32,
            };
            let asked = MFCreateMediaType()?;
            asked.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            asked.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            reader
                .SetCurrentMediaType(FIRST_VIDEO_STREAM, None, &asked)
                .with_context(|| format!("the camera does not offer {}", format.name()))?;
            let current = reader.GetCurrentMediaType(FIRST_VIDEO_STREAM)?;
            let size = current.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let rate = current.GetUINT64(&MF_MT_FRAME_RATE)?;
            let described = format!(
                "{} {}x{} at {} frames per second",
                format.name(),
                size >> 32,
                size as u32,
                (rate >> 32) as u32 / (rate as u32).max(1)
            );
            Ok(OurCamera {
                reader,
                source,
                format,
                cameras,
                described,
            })
        }
    }

    /// Reads one frame and hands its pixels to `look`. `Ok(false)` when
    /// Windows had no frame ready this time.
    unsafe fn read(&self, look: impl FnOnce(&[u8])) -> anyhow::Result<bool> {
        unsafe {
            let mut flags = 0u32;
            let mut sample = None;
            self.reader
                .ReadSample(
                    FIRST_VIDEO_STREAM,
                    0,
                    None,
                    Some(&mut flags),
                    None,
                    Some(&mut sample),
                )
                .context("reading a frame failed")?;
            let Some(sample) = sample else {
                return Ok(false);
            };
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut data = core::ptr::null_mut();
            let mut length = 0u32;
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let needed = match self.format {
                Format::Nv12 => FRAME_BYTES,
                Format::Rgb32 => WIDTH as usize * HEIGHT as usize * 4,
            };
            if !data.is_null() && length as usize >= needed {
                look(core::slice::from_raw_parts(data, needed));
            }
            buffer.Unlock()?;
            Ok(true)
        }
    }
}

impl Drop for OurCamera {
    fn drop(&mut self) {
        unsafe {
            let _ = self.source.Shutdown();
        }
    }
}

/// Reads frames from the VanishCam camera in the given format and notes how
/// many of them are the test card.
unsafe fn read_camera(wanted: u32, format: Format) -> anyhow::Result<Reading> {
    unsafe {
        let camera = OurCamera::open(format)?;
        let (w, h) = (WIDTH as usize, HEIGHT as usize);
        let started = Instant::now();
        let mut reading = Reading {
            cameras: camera.cameras.clone(),
            format: camera.described.clone(),
            frames: 0,
            seconds: 0.0,
            test_cards: 0,
            counters: Vec::new(),
        };
        while reading.frames < wanted && started.elapsed() < Duration::from_secs(15) {
            let mut seen = None;
            let arrived = camera.read(|pixels| {
                seen = Some(match format {
                    Format::Nv12 => (
                        testcard::looks_like_test_card(pixels, w, h),
                        testcard::read_counter(pixels, w, h),
                    ),
                    Format::Rgb32 => {
                        let luma = |x: usize, y: usize| testcard::bgra_luma(pixels, w * 4, x, y);
                        (
                            testcard::looks_like_test_card_by(luma, w, h),
                            testcard::read_counter_by(luma, w, h),
                        )
                    }
                });
            })?;
            if !arrived {
                continue;
            }
            reading.frames += 1;
            if let Some((true, counter)) = seen {
                reading.test_cards += 1;
                reading.counters.push(counter);
            }
        }
        reading.seconds = started.elapsed().as_secs_f32();
        Ok(reading)
    }
}

/// How one round of the self-test went.
#[derive(PartialEq)]
enum Outcome {
    Passed,
    Failed,
    /// Another app has the camera open, so it could not be read at all.
    InUse,
}

/// True when the error is Windows saying the camera is already in use.
/// Windows words it oddly: "Hardware MFT failed to start streaming due to
/// lack of hardware resources".
fn is_camera_in_use(error: &anyhow::Error) -> bool {
    error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<windows::core::Error>())
        .any(|cause| cause.code() == MF_E_HW_MFT_FAILED_START_STREAMING)
}

/// Reads the camera in one format and prints what came back.
fn selftest_in(format: Format) -> Outcome {
    const WANTED: u32 = 60;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let result = unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED);
            let result = match MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                Ok(()) => {
                    let result = read_camera(WANTED, format);
                    let _ = MFShutdown();
                    result
                }
                Err(error) => Err(anyhow!(
                    "Media Foundation could not start: {}",
                    error.message()
                )),
            };
            if com.is_ok() {
                CoUninitialize();
            }
            result
        };
        let _ = sender.send(result);
    });

    let reading = match receiver.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(reading)) => reading,
        Ok(Err(error)) if is_camera_in_use(&error) => {
            println!("  Another app is using the camera, so the self-test cannot open it.");
            return Outcome::InUse;
        }
        Ok(Err(error)) => {
            println!("  FAILED: {error:#}");
            return Outcome::Failed;
        }
        Err(_) => {
            println!("  FAILED: the camera opened but gave no answer within 30 seconds.");
            return Outcome::Failed;
        }
    };

    let rate = if reading.seconds > 0.0 {
        reading.frames as f32 / reading.seconds
    } else {
        0.0
    };
    let moving = reading
        .counters
        .windows(2)
        .filter(|pair| pair[1] > pair[0])
        .count();
    println!(
        "  Listed        yes, among {} camera(s): {:?}",
        reading.cameras.len(),
        reading.cameras
    );
    println!("  Format        {}", reading.format);
    println!(
        "  Frames        {} in {:.1} s ({rate:.1} per second)",
        reading.frames, reading.seconds
    );
    println!(
        "  Test card     recognised in {} of {} frames",
        reading.test_cards, reading.frames
    );
    println!("  Moving        the frame counter advanced {moving} times");

    let enough_frames = reading.frames >= WANTED;
    // The first frames can be the plain card, shown until VanishCam's own frames arrive.
    let mostly_test_card = reading.test_cards * 10 >= reading.frames * 7;
    if enough_frames && mostly_test_card && moving >= 5 {
        println!("  PASSED");
        return Outcome::Passed;
    }
    if !enough_frames {
        println!("  FAILED: the camera gave too few frames.");
    } else if reading.test_cards == 0 {
        println!(
            "  FAILED: the camera works, but shows its plain card instead of VanishCam's picture. Frames are not getting across from the background program."
        );
    } else {
        println!("  FAILED: the picture arrives only some of the time, or does not move.");
    }
    Outcome::Failed
}

pub fn selftest() -> anyhow::Result<ExitCode> {
    let mut passed = true;
    for format in [Format::Nv12, Format::Rgb32] {
        println!(
            "Opening the {CAMERA_NAME} camera the way an app would, asking for {}...",
            format.name()
        );
        match selftest_in(format) {
            Outcome::Passed => {}
            Outcome::Failed => passed = false,
            Outcome::InUse => {
                println!("NOT TESTED: the {CAMERA_NAME} camera is in use by another app, such as a call in your browser.");
                println!("Windows lets one app at a time read a camera. If that app shows VanishCam's picture, the camera is working.");
                println!("To run this test, switch the camera off in that app or close it, then run `vanishcam selftest` again.");
                return Ok(ExitCode::from(4));
            }
        }
        // Give the camera a moment to settle between readers.
        std::thread::sleep(Duration::from_millis(500));
    }
    if passed {
        println!("PASSED: the camera shows VanishCam's picture in both formats.");
        Ok(ExitCode::SUCCESS)
    } else {
        println!("FAILED. `vanishcam logs` shows what both sides saw.");
        Ok(ExitCode::FAILURE)
    }
}

// ---------------------------------------------------------- built-in checks

/// Sends a request that is answered with one line.
fn request(request: Request) -> anyhow::Result<String> {
    match ipc::send(&request)? {
        Some(Response::Done(text)) => Ok(text),
        Some(Response::Error(text)) => bail!("{text}"),
        Some(other) => bail!("unexpected answer from the background program: {other:?}"),
        None => bail!("VanishCam is not running"),
    }
}

/// The share of an NV12 picture that is clearly brighter than a dark wall.
fn bright_share(nv12: &[u8]) -> f32 {
    let luma = &nv12[..W * H];
    luma.iter().step_by(7).filter(|y| **y > 110).count() as f32 / luma.len().div_ceil(7) as f32
}

/// Watches the VanishCam camera the way an app in a call does.
struct Watcher {
    camera: OurCamera,
    frame: Vec<u8>,
    frames: u32,
}

impl Watcher {
    unsafe fn look(&mut self) -> anyhow::Result<()> {
        let frame = &mut self.frame;
        if unsafe { self.camera.read(|pixels| frame.copy_from_slice(pixels))? } {
            self.frames += 1;
        }
        Ok(())
    }

    /// Keeps watching for a number of frames, so a change has reached the camera.
    unsafe fn watch(&mut self, frames: u32) -> anyhow::Result<()> {
        let until = self.frames + frames;
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.frames < until && Instant::now() < deadline {
            unsafe { self.look()? };
        }
        Ok(())
    }

    /// Keeps watching until `done` says so, looking at VanishCam's status and
    /// the picture every few frames.
    unsafe fn watch_until(
        &mut self,
        seconds: u64,
        what: &str,
        done: impl Fn(&Status, &[u8]) -> bool,
    ) -> anyhow::Result<Status> {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            unsafe { self.watch(3)? };
            let status = ipc::status()?.context("VanishCam stopped")?;
            if done(&status, &self.frame) {
                return Ok(status);
            }
            if Instant::now() > deadline {
                bail!(
                    "waited {seconds} s for {what}. You: {}, room: {} with {:.0}% known, capture: {}, picture: {}, bright: {:.3}, problem: {:?}",
                    status.visibility,
                    status.background,
                    status.room_seen * 100.0,
                    status.capture,
                    status.picture,
                    bright_share(&self.frame),
                    status.problem
                );
            }
        }
    }
}

unsafe fn run_end_to_end(person: &str, empty_room: &str) -> anyhow::Result<()> {
    unsafe {
        let mut watcher = Watcher {
            camera: OurCamera::open(Format::Nv12)?,
            frame: vec![0u8; FRAME_BYTES],
            frames: 0,
        };
        println!("  Camera        opened as {}", watcher.camera.described);

        // First with the webcam as it is on this machine. Whatever that is, a
        // picture of VanishCam's own must arrive: the webcam's, or a card
        // saying why there is none.
        let status = watcher.watch_until(20, "VanishCam's own picture", |status, frame| {
            !looks_like_placeholder(frame, W, H)
                && (status.frames_sent > 5 || status.problem.is_some())
        })?;
        match &status.problem {
            Some(problem) => println!("  Webcam        none usable here, and the camera shows a card saying so: {problem}"),
            None => println!("  Webcam        {} reaches the camera", status.picture),
        }

        request(Request::UseSource(empty_room.to_string()))?;

        watcher.watch_until(15, "the picture of the empty room", |status, frame| {
            status.frames_sent > 5
                && status.problem.is_none()
                && !looks_like_placeholder(frame, W, H)
                && bright_share(frame) < 0.01
        })?;
        println!("  Empty room    its picture reaches the camera");

        request(Request::CaptureBackground {
            delay: 0.0,
            anyway: false,
        })?;
        let status = watcher.watch_until(25, "the background capture", |status, _| {
            status.capture == "done" || status.capture == "failed"
        })?;
        if status.capture != "done" {
            bail!(
                "the background was not captured: {}",
                status.capture_problem.unwrap_or_default()
            );
        }
        println!("  Background    captured");

        request(Request::UseSource(person.to_string()))?;
        let status = watcher.watch_until(15, "the picture of the person", |status, frame| {
            status.person > 0.05 && bright_share(frame) > 0.05
        })?;
        watcher.watch(15)?;
        let before = bright_share(&watcher.frame);
        println!(
            "  Person        fills {:.0}% of the picture; {:.1}% of it is bright; background {}",
            status.person * 100.0,
            before * 100.0,
            status.background
        );
        if status.visibility != "visible" {
            bail!(
                "the person should be visible before anything is asked, but is {}",
                status.visibility
            );
        }

        // The photo shows two open hands and a face with a hand across it.
        // The tracker must find them, and must not take an open hand on the
        // forehead for the two-finger touch.
        let status = watcher.watch_until(15, "the hands to be tracked", |status, _| {
            status.hands == 2
                && status.tracking_rate > 0.0
                && status.gesture_note.contains("finger")
        })?;
        println!(
            "  Tracking      {} hands, {:.0} times a second, {:.0} ms each; the {} gesture says: {}",
            status.hands,
            status.tracking_rate,
            status.tracking_ms,
            status.gesture,
            status.gesture_note
        );
        // The speed at this moment, to set beside the speed with the overlay
        // on a few seconds from now. The machine's own speed moves from
        // minute to minute, so only figures taken together compare.
        println!(
            "  Speed         {:.1} frames per second without the overlay, {}",
            status.fps,
            status.delay_words()
        );

        // The overlay writes along the bottom of the picture. It must appear
        // when switched on and go when switched off.
        let words_in_strip = |frame: &[u8]| {
            (H - 40..H - 6)
                .flat_map(|y| (16..600).map(move |x| y * W + x))
                .filter(|index| frame[*index] > 200)
                .count()
        };
        let plain = words_in_strip(&watcher.frame);
        let mut settings = crate::settings::Settings::load()?;
        settings.set("overlay", "on")?;
        settings.save()?;
        request(Request::SettingsChanged)?;
        watcher.watch(20)?;
        let overlaid = words_in_strip(&watcher.frame);
        // With the overlay on, a frame waits for the tracker, so that the
        // drawing is of that very frame. It must be, and the picture must
        // keep its speed. A second and a half first, for the figures to
        // settle.
        watcher.watch(45)?;
        let with_overlay =
            watcher.watch_until(15, "the overlay to be drawn in step", |status, _| {
                status.overlay && status.tracking_rate > 0.0 && status.overlay_behind_ms < 10.0
            })?;
        println!(
            "  Overlay       {}; {:.1} frames per second with it on, tracking {:.0} ms each, {}",
            with_overlay.overlay_words(),
            with_overlay.fps,
            with_overlay.tracking_ms,
            with_overlay.delay_words()
        );
        settings.set("overlay", "off")?;
        settings.save()?;
        request(Request::SettingsChanged)?;
        watcher.watch(20)?;
        let cleared = words_in_strip(&watcher.frame);
        println!("  Overlay       {overlaid} bright dots of writing when on, {cleared} when off again ({plain} before)");
        if overlaid < plain + 300 || cleared > plain + 50 {
            bail!("the overlay did not appear and go as asked");
        }

        request(Request::Trigger(String::from("disappear")))?;
        let began = Instant::now();
        let mut part_way = 0;
        loop {
            watcher.watch(2)?;
            let share = bright_share(&watcher.frame);
            if share > before * 0.1 && share < before * 0.9 {
                part_way += 1;
            }
            let status = ipc::status()?.context("VanishCam stopped")?;
            if status.visibility == "invisible" {
                break;
            }
            if began.elapsed() > Duration::from_secs(10) {
                bail!(
                    "asked to disappear, but after 10 s the state is still {}",
                    status.visibility
                );
            }
        }
        let took = began.elapsed().as_secs_f32();
        watcher.watch(10)?;
        let gone = bright_share(&watcher.frame);
        println!("  Disappear     took {took:.1} s; {part_way} glimpses part-way; {:.2}% of the picture is bright afterwards", gone * 100.0);
        if gone > before * 0.05 {
            bail!(
                "the person is still showing after disappearing: {:.1}% bright, was {:.1}%",
                gone * 100.0,
                before * 100.0
            );
        }
        if part_way == 0 {
            bail!("the person went in one step: no frame of the transition reached the camera");
        }

        request(Request::Trigger(String::from("reappear")))?;
        let status = watcher.watch_until(10, "the person to come back", |status, _| {
            status.visibility == "visible"
        })?;
        watcher.watch(10)?;
        let back = bright_share(&watcher.frame);
        println!(
            "  Reappear      {:.1}% of the picture is bright again",
            back * 100.0
        );
        if (back - before).abs() > before * 0.1 {
            bail!(
                "the person did not come back as they were: {:.1}% bright, was {:.1}%",
                back * 100.0,
                before * 100.0
            );
        }
        println!(
            "  Speed         {:.1} frames per second, {:.0} ms a frame",
            status.fps, status.frame_ms
        );
        println!("  Delay         {}", status.delay_words());

        // And with no photo at all. The room is forgotten, the person has
        // been in the picture all along, and they still vanish: into the
        // room as learned around them, with a guess for what is behind.
        request(Request::ClearBackground)?;
        let status = watcher.watch_until(
            20,
            "the room to be learned around the person",
            |status, _| {
                status.background != "none" && status.room_seen > 0.5 && status.room_seen < 0.97
            },
        )?;
        println!(
            "  No photo      {:.0}% of the room learned around the person; room {}",
            status.room_seen * 100.0,
            status.background
        );
        request(Request::Trigger(String::from("disappear")))?;
        watcher.watch_until(
            10,
            "the person to vanish into the learned room",
            |status, _| status.visibility == "invisible",
        )?;
        watcher.watch(10)?;
        let gone = bright_share(&watcher.frame);
        println!(
            "  Disappear     with what is behind them guessed: {:.2}% of the picture is bright afterwards",
            gone * 100.0
        );
        if gone > before * 0.05 {
            bail!(
                "with no photo the person is still showing: {:.1}% bright, was {:.1}%",
                gone * 100.0,
                before * 100.0
            );
        }
        // Still hidden, they step out. The whole room is then known.
        request(Request::UseSource(empty_room.to_string()))?;
        let status = watcher.watch_until(20, "the whole room to be learned", |status, _| {
            status.room_seen > 0.995
        })?;
        println!(
            "  Stepped out   {:.0}% of the room is known; room {}",
            status.room_seen * 100.0,
            status.background
        );
        request(Request::UseSource(person.to_string()))?;
        watcher.watch(20)?;
        let hidden = bright_share(&watcher.frame);
        if hidden > before * 0.05 {
            bail!(
                "back in the picture and still meant to be hidden, the person shows: {:.1}% bright",
                hidden * 100.0
            );
        }
        request(Request::Trigger(String::from("reappear")))?;
        watcher.watch_until(10, "the person to come back", |status, _| {
            status.visibility == "visible"
        })?;
        Ok(())
    }
}

/// Captures a background, vanishes and comes back, with picture files in
/// place of the webcam, watching the camera the way an app would.
///
/// `person` is a photo of someone in front of a plain wall. The empty room
/// is made from it: the same picture, all wall.
pub fn end_to_end(person: &Path) -> anyhow::Result<ExitCode> {
    let photo = image::open(person)
        .with_context(|| format!("could not read the picture {}", person.display()))?
        .to_rgb8();
    let wall = *photo.get_pixel(10, 10);
    let empty_room =
        std::env::temp_dir().join(format!("vanishcam-empty-room-{}.png", std::process::id()));
    image::RgbImage::from_pixel(photo.width(), photo.height(), wall)
        .save(&empty_room)
        .context("could not write the picture of the empty room")?;
    let person = std::fs::canonicalize(person)?
        .to_string_lossy()
        .into_owned();

    println!("Vanishing and coming back, watched through the {CAMERA_NAME} camera...");
    let result = {
        let _media_foundation = webcam::MediaFoundation::start()?;
        unsafe { run_end_to_end(&person, &empty_room.to_string_lossy()) }
    };
    // Leave things as they were found.
    let _ = ipc::send(&Request::UseSource(String::from("webcam")));
    let _ = ipc::send(&Request::ClearBackground);
    let _ = std::fs::remove_file(&empty_room);
    match result {
        Ok(()) => {
            println!("PASSED: the person vanished from the camera's picture and came back.");
            Ok(ExitCode::SUCCESS)
        }
        Err(error) => {
            println!("FAILED: {error:#}");
            Ok(ExitCode::FAILURE)
        }
    }
}

/// Reads the VanishCam camera, showing its test card, with the same code
/// that reads a webcam. The test card is a known picture, so this shows
/// whether that code gets the colours and the way up right.
pub fn webcam_test() -> anyhow::Result<ExitCode> {
    request(Request::TestCard { seconds: 60 })?;
    let result = (|| -> anyhow::Result<bool> {
        let mut webcam = webcam::Webcam::open_among(CAMERA_NAME, true)?;
        println!(
            "Reading the {CAMERA_NAME} camera with the webcam reader, as {}...",
            webcam.name()
        );
        let mut rgb = vec![0u8; RGB_BYTES];
        let (mut frames, mut cards, mut colours) = (0u32, 0u32, 0u32);
        let mut counters = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while frames < 45 && Instant::now() < deadline {
            if !webcam.next(Duration::from_millis(500), &mut rgb)? {
                continue;
            }
            frames += 1;
            let luma = |x: usize, y: usize| {
                let px = &rgb[(y * W + x) * 3..][..3];
                rgb_to_yuv(px[0], px[1], px[2]).0
            };
            // The bars are told apart by brightness, which also puts the
            // counter at the bottom: an upside-down picture fails here.
            if testcard::looks_like_test_card_by(luma, W, H) {
                cards += 1;
                counters.push(testcard::read_counter_by(luma, W, H));
            }
            // Red and blue swapped is the classic mistake; look at both bars.
            let bar = |index: usize| &rgb[((H / 2) * W + index * (W / 8) + W / 16) * 3..][..3];
            let (red, blue) = (bar(5), bar(6));
            if red[0] > 180 && red[2] < 80 && blue[2] > 180 && blue[0] < 80 {
                colours += 1;
            }
        }
        let moving = counters.windows(2).filter(|pair| pair[1] > pair[0]).count();
        println!("  Frames        {frames}");
        println!("  Test card     recognised in {cards} of {frames} frames, the right way up");
        println!(
            "  Colours       red and blue in the right places in {colours} of {frames} frames"
        );
        println!("  Moving        the frame counter advanced {moving} times");
        Ok(frames >= 45 && cards * 10 >= frames * 7 && colours * 10 >= frames * 7 && moving >= 5)
    })();
    let _ = ipc::send(&Request::TestCard { seconds: 0 });
    match result {
        Ok(true) => {
            println!("PASSED: the webcam reader shows the picture as it is.");
            Ok(ExitCode::SUCCESS)
        }
        Ok(false) => {
            println!("FAILED: the webcam reader does not show the picture as it is.");
            Ok(ExitCode::FAILURE)
        }
        Err(error) => {
            println!("FAILED: {error:#}");
            Ok(ExitCode::FAILURE)
        }
    }
}

// -------------------------------------------------------------------- doctor

pub fn doctor() -> anyhow::Result<ExitCode> {
    let mut problems = 0;
    let mut check = |ok: bool, good: String, bad: String| {
        if ok {
            println!("  ok       {good}");
        } else {
            problems += 1;
            println!("  PROBLEM  {bad}");
        }
    };

    match windows_build() {
        Some(build) => check(
            build >= FIRST_SUPPORTED_BUILD,
            format!("Windows build {build}"),
            format!("Windows build {build} is too old. VanishCam needs Windows 11 (build {FIRST_SUPPORTED_BUILD} or later)."),
        ),
        None => check(false, String::new(), String::from("could not read the Windows build number.")),
    }

    let bundled = paths::bundled_camera_dll();
    check(
        bundled.exists(),
        String::from("camera part found next to vanishcam.exe"),
        format!(
            "{} is missing. Unzip the whole download into one folder.",
            bundled.display()
        ),
    );

    // `vanishcam start` sets the camera up or updates it by itself, so a
    // camera that is not ready yet is worth a note, not a problem.
    match camera_setup() {
        CameraSetup::Ready => check(
            true,
            format!("camera registered at {}", registration::registered_path().unwrap_or_default()),
            String::new(),
        ),
        CameraSetup::Missing => println!("  note     the camera is not added to Windows yet. `vanishcam start` does that the first time; it asks for administrator permission once."),
        CameraSetup::Outdated => println!("  note     the camera in Windows is from a different version. `vanishcam start` updates it; it asks for administrator permission once."),
    }

    let vision = VisionFiles::in_folder(&paths::vision_folder());
    let missing: Vec<String> = vision
        .missing()
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    check(
        missing.is_empty(),
        String::from("vision library and models found next to vanishcam.exe"),
        format!(
            "these files are missing: {}. Unzip the whole download into one folder.",
            missing.join(", ")
        ),
    );

    // No webcam is not something wrong with VanishCam, so it is a note.
    let mut no_webcam = false;
    match webcams() {
        Ok(found) if found.is_empty() => {
            no_webcam = true;
            println!("  note     no webcam was found. Until one is plugged in, the camera shows a card saying so.");
        }
        Ok(found) => println!("  ok       webcam found: {}", found.join(", ")),
        Err(error) => println!("  note     the webcams could not be listed: {error:#}"),
    }

    match camera_access_switched_off() {
        Some(switch) => check(
            false,
            String::new(),
            format!("\"{switch}\" is switched off for you in {CAMERA_SETTINGS}. Windows will refuse to create the camera until it is on."),
        ),
        None => check(true, String::from("camera access is allowed in Windows Settings"), String::new()),
    }

    let service = Command::new("sc.exe")
        .args(["query", "FrameServer"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    check(
        service.is_ok_and(|s| s.success()),
        String::from("Windows camera service is present"),
        String::from("the Windows camera service (FrameServer) was not found. Cameras cannot work on this PC."),
    );

    // Starting at sign-in names one copy of the program. Say so if that is
    // no longer this one.
    if let Some(command) = autostart_command() {
        let here = std::env::current_exe()
            .map(|exe| exe.display().to_string())
            .unwrap_or_default();
        if command.to_lowercase().contains(&here.to_lowercase()) {
            println!("  ok       starts when you sign in to Windows");
        } else {
            println!("  note     set to start at sign-in, but from another place: {command}. `vanishcam autostart on` points it here.");
        }
    }

    match ipc::send(&Request::Status) {
        Ok(Some(Response::Status(status))) => {
            check(
                status.camera_error.is_none(),
                format!(
                    "VanishCam is running, camera {}",
                    if status.camera_listed {
                        "listed"
                    } else {
                        "starting"
                    }
                ),
                format!(
                    "VanishCam is running but the camera failed: {}",
                    status.camera_error.clone().unwrap_or_default()
                ),
            );
        }
        _ => println!("  note     VanishCam is not running. `vanishcam start` starts it."),
    }

    println!("  logs     {}", paths::app_log().display());
    println!("  logs     {}", paths::camera_log().display());
    if problems == 0 && no_webcam {
        println!("VanishCam itself is in place, but there is no webcam for it to show.");
        Ok(ExitCode::SUCCESS)
    } else if problems == 0 {
        println!("Everything VanishCam needs is in place.");
        Ok(ExitCode::SUCCESS)
    } else {
        println!("{problems} problem(s) found.");
        Ok(ExitCode::FAILURE)
    }
}
