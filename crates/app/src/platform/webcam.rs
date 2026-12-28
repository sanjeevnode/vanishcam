//! Reading the real webcam, through Windows Media Foundation.
//!
//! A thread of its own reads frames as the webcam delivers them and keeps
//! only the newest, so the rest of the program never works through a backlog.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use windows::core::Interface;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

use vanishcam_engine::frame::{fit_bgra_into, RGB_BYTES};

use crate::logfile::log;
use crate::source::FrameSource;

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

struct Slot {
    rgb: Vec<u8>,
    /// Counts frames, so a reader can tell a new one from one it has seen.
    number: u64,
    /// Why reading stopped, once it has.
    error: Option<String>,
}

struct Shared {
    slot: Mutex<Slot>,
    arrived: Condvar,
    stop: AtomicBool,
}

pub struct Webcam {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
    name: String,
    seen: u64,
}

/// Starts Media Foundation for the calling thread, and stops it when dropped.
pub(super) struct MediaFoundation {
    com: bool,
}

impl MediaFoundation {
    pub(super) fn start() -> anyhow::Result<MediaFoundation> {
        unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            MFStartup(MF_VERSION, MFSTARTUP_FULL)
                .map_err(|e| anyhow!("Media Foundation could not start: {}", e.message()))?;
            Ok(MediaFoundation { com })
        }
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

/// Every camera Windows lists, in Windows' order. Our own is left out unless
/// `include_ours`: reading it as the webcam would feed the picture back into
/// itself.
unsafe fn devices(include_ours: bool) -> anyhow::Result<Vec<(String, IMFActivate)>> {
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
            .map_err(|e| anyhow!("Windows could not list cameras: {}", e.message()))?;
        let mut found = Vec::new();
        if !list.is_null() {
            for slot in core::slice::from_raw_parts_mut(list, count as usize) {
                if let Some(device) = slot.take() {
                    let name = super::friendly_name(&device);
                    if include_ours || !super::is_our_camera(&name) {
                        found.push((name, device));
                    }
                }
            }
            CoTaskMemFree(Some(list as *const _));
        }
        Ok(found)
    }
}

/// The names of the webcams, in Windows' order.
pub fn list() -> anyhow::Result<Vec<String>> {
    let _media_foundation = MediaFoundation::start()?;
    Ok(unsafe { devices(false)? }
        .into_iter()
        .map(|(name, _)| name)
        .collect())
}

/// How well a format the webcam offers suits us. Higher is better.
fn suitability(width: u32, height: u32, rate: f32) -> (bool, bool, i64) {
    let area = width as i64 * height as i64;
    // First a usable frame rate, then exactly 1280×720, then the nearest size.
    (
        rate >= 24.0,
        (width, height) == (1280, 720),
        -(area - 1280 * 720).abs(),
    )
}

struct Reader {
    reader: IMFSourceReader,
    source: IMFMediaSource,
    name: String,
    width: usize,
    height: usize,
    /// Bytes from one row to the next; negative when the bottom row is first.
    stride: i32,
}

unsafe fn open(wanted: &str, include_ours: bool) -> anyhow::Result<Reader> {
    unsafe {
        let mut found = devices(include_ours)?;
        if found.is_empty() {
            bail!("no webcam was found");
        }
        let wanted = wanted.trim().to_lowercase();
        let index = if wanted.is_empty() {
            0
        } else {
            found
                .iter()
                .position(|(name, _)| name.to_lowercase() == wanted)
                .or_else(|| {
                    found
                        .iter()
                        .position(|(name, _)| name.to_lowercase().contains(&wanted))
                })
                .ok_or_else(|| {
                    anyhow!("no webcam is called \"{wanted}\". `vanishcam webcams` lists them.")
                })?
        };
        let (name, device) = found.swap_remove(index);

        let source: IMFMediaSource = device.ActivateObject().map_err(|e| in_use_or(&name, e))?;
        let mut options = None;
        MFCreateAttributes(&mut options, 1)?;
        let options = options.context("no attribute store")?;
        // Lets the reader convert whatever the webcam sends (often compressed)
        // into plain pixels for us.
        options.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromMediaSource(&source, &options)
            .map_err(|e| in_use_or(&name, e))?;

        // Pick the webcam's own format nearest to 1280×720 at 30 a second.
        let mut best: Option<(IMFMediaType, (bool, bool, i64))> = None;
        for index in 0u32.. {
            let Ok(offered) = reader.GetNativeMediaType(STREAM, index) else {
                break;
            };
            let (Ok(size), Ok(rate)) = (
                offered.GetUINT64(&MF_MT_FRAME_SIZE),
                offered.GetUINT64(&MF_MT_FRAME_RATE),
            ) else {
                continue;
            };
            let rate = (rate >> 32) as f32 / ((rate as u32).max(1)) as f32;
            let score = suitability((size >> 32) as u32, size as u32, rate);
            if best
                .as_ref()
                .is_none_or(|(_, best_score)| score > *best_score)
            {
                best = Some((offered, score));
            }
        }
        if let Some((native, _)) = &best {
            let _ = reader.SetCurrentMediaType(STREAM, None, native);
        }

        // Ask for plain BGRA pixels at that size.
        let wanted_type = MFCreateMediaType()?;
        wanted_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        if let Some((native, _)) = &best {
            if let Ok(size) = native.GetUINT64(&MF_MT_FRAME_SIZE) {
                wanted_type.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            }
        }
        reader
            .SetCurrentMediaType(STREAM, None, &wanted_type)
            .map_err(|e| {
                anyhow!(
                    "the webcam \"{name}\" offers no format VanishCam can read: {}",
                    e.message()
                )
            })?;

        let current = reader.GetCurrentMediaType(STREAM)?;
        let size = current.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (width, height) = ((size >> 32) as usize, size as u32 as usize);
        let stride = current
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map(|s| s as i32)
            .unwrap_or((width * 4) as i32);
        log!("webcam \"{name}\" opened at {width}x{height}");
        Ok(Reader {
            reader,
            source,
            name,
            width,
            height,
            stride,
        })
    }
}

/// Windows reports a webcam another app is using with an error that reads
/// like a hardware fault. Say what it means.
fn in_use_or(name: &str, error: windows::core::Error) -> anyhow::Error {
    if error.code() == MF_E_HW_MFT_FAILED_START_STREAMING
        || error.code() == MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED
    {
        anyhow!("another app is using the webcam \"{name}\". In that app, choose the VanishCam camera instead, so VanishCam can have the webcam.")
    } else {
        anyhow!(
            "the webcam \"{name}\" could not be opened: {} [{:?}]",
            error.message(),
            error.code()
        )
    }
}

/// Reads one frame into `out`. `Ok(false)` when the webcam had none ready.
unsafe fn read(reader: &Reader, out: &mut [u8]) -> anyhow::Result<bool> {
    unsafe {
        let mut flags = 0u32;
        let mut sample = None;
        reader
            .reader
            .ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample))
            .map_err(|e| in_use_or(&reader.name, e))?;
        if flags & (MF_SOURCE_READERF_ERROR.0 as u32 | MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0
        {
            bail!("the webcam \"{}\" stopped sending pictures", reader.name);
        }
        let Some(sample) = sample else {
            return Ok(false);
        };
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (width, height) = (reader.width, reader.height);

        if let Ok(rows) = buffer.cast::<IMF2DBuffer>() {
            // This buffer knows its own row order.
            let mut scanline = core::ptr::null_mut();
            let mut pitch = 0i32;
            rows.Lock2D(&mut scanline, &mut pitch)?;
            if !scanline.is_null() && pitch.unsigned_abs() as usize >= width * 4 {
                fit_bgra_into(out, scanline, pitch as isize, width, height);
            }
            rows.Unlock2D()?;
        } else {
            let mut data = core::ptr::null_mut();
            let mut length = 0u32;
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let row = width * 4;
            if !data.is_null() && length as usize >= row * height {
                if reader.stride < 0 {
                    fit_bgra_into(
                        out,
                        data.add(row * (height - 1)),
                        -(row as isize),
                        width,
                        height,
                    );
                } else {
                    fit_bgra_into(out, data, row as isize, width, height);
                }
            }
            buffer.Unlock()?;
        }
        Ok(true)
    }
}

fn capture(
    shared: Arc<Shared>,
    wanted: String,
    include_ours: bool,
    opened: mpsc::Sender<anyhow::Result<String>>,
) {
    let result = (|| -> anyhow::Result<()> {
        let _media_foundation = MediaFoundation::start()?;
        let reader = match unsafe { open(&wanted, include_ours) } {
            Ok(reader) => {
                let _ = opened.send(Ok(reader.name.clone()));
                reader
            }
            Err(error) => {
                let _ = opened.send(Err(error));
                return Ok(());
            }
        };
        let mut frame = vec![0u8; RGB_BYTES];
        let mut outcome = Ok(());
        while !shared.stop.load(Ordering::SeqCst) {
            match unsafe { read(&reader, &mut frame) } {
                Ok(true) => {
                    let mut slot = shared.slot.lock().unwrap_or_else(|p| p.into_inner());
                    std::mem::swap(&mut slot.rgb, &mut frame);
                    slot.number += 1;
                    drop(slot);
                    shared.arrived.notify_all();
                }
                Ok(false) => {}
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            }
        }
        unsafe {
            let _ = reader.source.Shutdown();
        }
        outcome
    })();
    if let Err(error) = result {
        log!("webcam: {error:#}");
        shared.slot.lock().unwrap_or_else(|p| p.into_inner()).error = Some(format!("{error:#}"));
        shared.arrived.notify_all();
    }
}

impl Webcam {
    /// Opens the webcam called `wanted`, or the first one if that is empty.
    pub fn open(wanted: &str) -> anyhow::Result<Webcam> {
        Webcam::open_among(wanted, false)
    }

    /// As [`Webcam::open`], but the VanishCam camera itself may be chosen
    /// too. Only the built-in check of this very code does that.
    pub fn open_among(wanted: &str, include_ours: bool) -> anyhow::Result<Webcam> {
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot {
                rgb: vec![0u8; RGB_BYTES],
                number: 0,
                error: None,
            }),
            arrived: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let (opened, result) = mpsc::channel();
        let thread = {
            let (shared, wanted) = (Arc::clone(&shared), wanted.to_string());
            std::thread::Builder::new()
                .name("vanishcam-webcam".into())
                .spawn(move || capture(shared, wanted, include_ours, opened))?
        };
        match result.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok(name)) => Ok(Webcam {
                shared,
                thread: Some(thread),
                name,
                seen: 0,
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                shared.stop.store(true, Ordering::SeqCst);
                bail!("the webcam did not answer within 15 seconds")
            }
        }
    }
}

impl FrameSource for Webcam {
    fn next(&mut self, timeout: Duration, out: &mut [u8]) -> anyhow::Result<bool> {
        let slot = self.shared.slot.lock().unwrap_or_else(|p| p.into_inner());
        let (slot, _) = self
            .shared
            .arrived
            .wait_timeout_while(slot, timeout, |slot| {
                slot.number == self.seen && slot.error.is_none()
            })
            .unwrap_or_else(|p| p.into_inner());
        if let Some(error) = &slot.error {
            bail!("{error}");
        }
        if slot.number == self.seen {
            return Ok(false);
        }
        self.seen = slot.number;
        out.copy_from_slice(&slot.rgb);
        Ok(true)
    }

    fn name(&self) -> String {
        format!("webcam \"{}\"", self.name)
    }
}

impl Drop for Webcam {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
