//! The camera's one video stream.
//!
//! Windows asks for frames one at a time with `RequestSample`. Each request is
//! handed to a worker thread, which waits until the next frame is due (30 a
//! second), copies the newest frame out of the shared memory into a sample
//! Windows gave us, and queues it. If no fresh frame is there, it draws the
//! plain card instead.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use windows::core::{implement, IUnknown, Interface, Ref, Result, GUID, HRESULT};
use windows::Win32::Foundation::{ERROR_SET_NOT_FOUND, E_POINTER, E_UNEXPECTED, S_OK};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, IKsControl_Impl, KSIDENTIFIER, PINNAME_VIDEO_CAPTURE,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use vanishcam_camera_link::mapping::Mapping;
use vanishcam_camera_link::{clock, pixels, Read, FPS, FRAME_BYTES, FRAME_INTERVAL, HEIGHT, WIDTH};

use crate::attributes::{forward_attributes, Shared};
use crate::log::log;

const W: usize = WIDTH as usize;
const H: usize = HEIGHT as usize;

/// How many samples the allocator keeps ready.
const SAMPLE_POOL: u32 = 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Format {
    Nv12,
    Rgb32,
}

struct State {
    run: MF_STREAM_STATE,
    format: Format,
    queue: Option<IMFMediaEventQueue>,
    descriptor: Option<IMFStreamDescriptor>,
    source: Option<IMFMediaSource>,
    allocator: Option<IMFVideoSampleAllocatorEx>,
    allocator_ready: bool,
    current_type: Option<IMFMediaType>,
    mapping: Option<Mapping>,
    mapping_error_logged: bool,
    frame: Vec<u8>,
    card_tick: u64,
    delivered: u64,
    showing_card: bool,
    /// The number of the last frame of VanishCam's that was handed over.
    last_index: u64,
}

// Every COM pointer in here is a free-threaded Media Foundation object, and
// the whole struct is only touched under the mutex.
unsafe impl Send for State {}

/// A request for one frame, with the token Windows wants handed back.
struct Request(Option<IUnknown>);
unsafe impl Send for Request {}

/// The stream's working parts, shared with the media source and the worker.
pub(crate) struct Inner {
    state: Mutex<State>,
    requests: Mutex<Option<Sender<Request>>>,
}

fn not_found() -> windows::core::Error {
    ERROR_SET_NOT_FOUND.to_hresult().into()
}

fn pack(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | low as u64
}

fn video_type(subtype: &GUID, stride: u32, frame_bytes: u32) -> Result<IMFMediaType> {
    unsafe {
        let media_type = MFCreateMediaType()?;
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        media_type.SetUINT64(&MF_MT_FRAME_SIZE, pack(WIDTH, HEIGHT))?;
        media_type.SetUINT32(&MF_MT_DEFAULT_STRIDE, stride)?;
        media_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        media_type.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        media_type.SetUINT64(&MF_MT_FRAME_RATE, pack(FPS, 1))?;
        media_type.SetUINT32(&MF_MT_AVG_BITRATE, frame_bytes * 8 * FPS)?;
        media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        Ok(media_type)
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A poisoned lock only means another thread panicked while holding it;
        // the data is still the best we have.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn descriptor(&self) -> Result<IMFStreamDescriptor> {
        self.lock()
            .descriptor
            .clone()
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }

    pub(crate) fn set_source(&self, source: IMFMediaSource) {
        self.lock().source = Some(source);
    }

    pub(crate) fn run_state(&self) -> MF_STREAM_STATE {
        self.lock().run
    }

    pub(crate) fn set_allocator(&self, allocator: &IUnknown) -> Result<()> {
        let allocator: IMFVideoSampleAllocatorEx = allocator.cast()?;
        let mut state = self.lock();
        state.allocator = Some(allocator);
        state.allocator_ready = false;
        Ok(())
    }

    /// Starts the stream. `media_type` is the format the reader picked; when
    /// absent, the last one is kept.
    pub(crate) fn start(self: &Arc<Self>, media_type: Option<&IMFMediaType>) -> Result<()> {
        // Events are queued after the lock is released, so a listener that
        // calls straight back into the stream cannot deadlock.
        let queue = {
            let mut state = self.lock();
            let Some(queue) = state.queue.clone() else {
                return Err(MF_E_SHUTDOWN.into());
            };

            if let Some(media_type) = media_type {
                let subtype = unsafe { media_type.GetGUID(&MF_MT_SUBTYPE)? };
                state.format = if subtype == MFVideoFormat_RGB32 {
                    Format::Rgb32
                } else {
                    Format::Nv12
                };
                state.current_type = Some(media_type.clone());
            }
            let Some(current) = state.current_type.clone() else {
                return Err(MF_E_NOT_INITIALIZED.into());
            };

            // Windows normally hands us its own allocator. If it did not, make one,
            // so the stream also works when something activates it directly.
            if state.allocator.is_none() {
                let mut raw = core::ptr::null_mut();
                unsafe {
                    MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut raw)?
                };
                state.allocator = Some(unsafe { IMFVideoSampleAllocatorEx::from_raw(raw) });
                state.allocator_ready = false;
                log!("stream: no allocator was provided, made our own");
            }
            if !state.allocator_ready {
                if let Some(allocator) = &state.allocator {
                    unsafe { allocator.InitializeSampleAllocator(SAMPLE_POOL, &current)? };
                }
                state.allocator_ready = true;
            }

            if state.mapping.is_none() {
                state.open_mapping();
            }
            state.run = MF_STREAM_STATE_RUNNING;
            log!("stream: started, format {:?}", state.format);
            queue
        };
        self.ensure_worker();
        unsafe {
            queue.QueueEventParamVar(
                MEStreamStarted.0 as u32,
                &GUID::zeroed(),
                S_OK,
                core::ptr::null(),
            )
        }
    }

    pub(crate) fn stop(&self) -> Result<()> {
        let queue = {
            let mut state = self.lock();
            let Some(queue) = state.queue.clone() else {
                return Err(MF_E_SHUTDOWN.into());
            };
            if let Some(allocator) = &state.allocator {
                if state.allocator_ready {
                    let _ = unsafe { allocator.UninitializeSampleAllocator() };
                }
            }
            state.allocator_ready = false;
            state.run = MF_STREAM_STATE_STOPPED;
            log!("stream: stopped after {} frames", state.delivered);
            queue
        };
        unsafe {
            queue.QueueEventParamVar(
                MEStreamStopped.0 as u32,
                &GUID::zeroed(),
                S_OK,
                core::ptr::null(),
            )
        }
    }

    pub(crate) fn shutdown(&self) {
        // Closing the channel ends the worker.
        *self.requests.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let mut state = self.lock();
        if let Some(queue) = state.queue.take() {
            let _ = unsafe { queue.Shutdown() };
        }
        if let Some(allocator) = state.allocator.take() {
            if state.allocator_ready {
                let _ = unsafe { allocator.UninitializeSampleAllocator() };
            }
        }
        state.allocator_ready = false;
        state.descriptor = None;
        state.source = None;
        state.current_type = None;
        state.mapping = None;
        state.run = MF_STREAM_STATE_STOPPED;
    }

    fn queue(&self) -> Result<IMFMediaEventQueue> {
        self.lock()
            .queue
            .clone()
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }

    fn ensure_worker(self: &Arc<Self>) {
        let mut requests = self.requests.lock().unwrap_or_else(|p| p.into_inner());
        if requests.is_some() {
            return;
        }
        let (sender, receiver) = channel();
        let inner = Arc::clone(self);
        match std::thread::Builder::new()
            .name("vanishcam-frames".into())
            .spawn(move || worker(inner, receiver))
        {
            Ok(_) => *requests = Some(sender),
            Err(error) => log!("stream: could not start the frame thread: {error}"),
        }
    }

    fn request(self: &Arc<Self>, token: Option<IUnknown>) -> Result<()> {
        if self.lock().queue.is_none() {
            return Err(MF_E_SHUTDOWN.into());
        }
        self.ensure_worker();
        let requests = self.requests.lock().unwrap_or_else(|p| p.into_inner());
        match requests.as_ref() {
            Some(sender) => sender
                .send(Request(token))
                .map_err(|_| MF_E_SHUTDOWN.into()),
            None => Err(E_UNEXPECTED.into()),
        }
    }

    /// Builds one sample and queues it. Returns `Ok(false)` when the stream is
    /// not running and the request is simply dropped.
    /// Whether a frame of VanishCam's is waiting that has not been handed
    /// over, or is about to be.
    fn ahead(&self) -> Ahead {
        let state = self.lock();
        let Some(mapping) = &state.mapping else {
            return Ahead::Quiet;
        };
        let link = mapping.link();
        if !link.is_compatible() {
            return Ahead::Quiet;
        }
        match link.newest() {
            // Being written this moment.
            None => Ahead::Soon,
            Some((index, written)) => {
                if index == 0 || clock::now().saturating_sub(written) > SENDING {
                    Ahead::Quiet
                } else if index != state.last_index {
                    Ahead::New
                } else {
                    Ahead::Soon
                }
            }
        }
    }

    fn deliver(&self, token: Option<IUnknown>) -> Result<bool> {
        let (queue, sample) = {
            let mut state = self.lock();
            if state.run != MF_STREAM_STATE_RUNNING {
                return Ok(false);
            }
            let (Some(queue), Some(allocator)) = (state.queue.clone(), state.allocator.clone())
            else {
                return Ok(false);
            };

            let sample = unsafe { allocator.AllocateSample()? };
            state.fill_frame();
            let format = state.format;
            write_sample(&sample, &state.frame, format)?;

            state.delivered += 1;
            if state.delivered == 1 {
                log!(
                    "stream: first frame, format {:?}, showing {}",
                    format,
                    if state.showing_card {
                        "the card"
                    } else {
                        "VanishCam's frames"
                    }
                );
            }
            (queue, sample)
        };

        unsafe {
            sample.SetSampleTime(MFGetSystemTime())?;
            sample.SetSampleDuration(FRAME_INTERVAL)?;
            if let Some(token) = &token {
                sample.SetUnknown(&MFSampleExtension_Token, token)?;
            }
            queue.QueueEventParamUnk(MEMediaSample.0 as u32, &GUID::zeroed(), S_OK, &sample)?;
        }
        Ok(true)
    }
}

impl State {
    fn open_mapping(&mut self) {
        match Mapping::create_or_open() {
            Ok(mapping) => {
                log!(
                    "stream: shared memory {}",
                    if mapping.created() {
                        "created"
                    } else {
                        "opened"
                    }
                );
                self.mapping = Some(mapping);
            }
            Err(error) => {
                if !self.mapping_error_logged {
                    log!("stream: no shared memory yet: {error}");
                    self.mapping_error_logged = true;
                }
            }
        }
    }

    /// Puts the picture to show into `self.frame`: the newest frame from
    /// VanishCam if it is fresh, otherwise the card.
    fn fill_frame(&mut self) {
        if self.mapping.is_none() && self.card_tick.is_multiple_of(u64::from(FPS)) {
            self.open_mapping();
        }
        let now = clock::now();
        let mut fresh = false;
        if let Some(mapping) = &self.mapping {
            let link = mapping.link();
            if link.is_compatible() {
                // A frame caught half-written is not a reason to show the
                // card: it is whole a moment later.
                let mut read = link.read_frame(&mut self.frame, now);
                for _ in 0..10 {
                    if !matches!(read, Read::Busy) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                    read = link.read_frame(&mut self.frame, clock::now());
                }
                if let Read::Fresh { index } = read {
                    fresh = true;
                    if index != self.last_index {
                        // A frame not shown before: note how long it waited.
                        self.last_index = index;
                        link.note_wait(clock::now());
                    }
                }
                link.mark_delivered(now);
            }
        }
        if !fresh {
            pixels::placeholder_nv12(&mut self.frame, W, H, self.card_tick);
        }
        if fresh == self.showing_card && self.delivered > 0 {
            log!(
                "stream: now showing {}",
                if fresh {
                    "VanishCam's frames"
                } else {
                    "the card"
                }
            );
        }
        self.showing_card = !fresh;
        self.card_tick += 1;
    }
}

/// Copies the NV12 frame into the sample's buffer, converting if the reader
/// asked for RGB32.
fn write_sample(sample: &IMFSample, nv12: &[u8], format: Format) -> Result<()> {
    let buffer = unsafe { sample.GetBufferByIndex(0)? };
    let wanted = match format {
        Format::Nv12 => FRAME_BYTES,
        Format::Rgb32 => W * H * 4,
    };

    if let Ok(buffer_2d) = buffer.cast::<IMF2DBuffer2>() {
        let mut scanline = core::ptr::null_mut::<u8>();
        let mut pitch = 0i32;
        let mut start = core::ptr::null_mut::<u8>();
        let mut length = 0u32;
        unsafe {
            buffer_2d.Lock2DSize(
                MF2DBuffer_LockFlags_Write,
                &mut scanline,
                &mut pitch,
                &mut start,
                &mut length,
            )?
        };
        let written = unsafe {
            write_pitched(
                nv12,
                format,
                scanline,
                pitch as isize,
                start,
                length as usize,
            )
        };
        unsafe { buffer_2d.Unlock2D()? };
        written?;
    } else {
        let mut data = core::ptr::null_mut::<u8>();
        let mut capacity = 0u32;
        unsafe { buffer.Lock(&mut data, Some(&mut capacity), None)? };
        let written = if data.is_null() || (capacity as usize) < wanted {
            Err(MF_E_BUFFERTOOSMALL.into())
        } else {
            let stride = match format {
                Format::Nv12 => W,
                Format::Rgb32 => W * 4,
            };
            unsafe { write_pitched(nv12, format, data, stride as isize, data, capacity as usize) }
        };
        unsafe { buffer.Unlock()? };
        written?;
    }
    unsafe { buffer.SetCurrentLength(wanted as u32)? };
    Ok(())
}

/// Writes the frame through a locked buffer.
///
/// # Safety
/// `start..start + length` must be writable and `scanline` must lie inside it.
unsafe fn write_pitched(
    nv12: &[u8],
    format: Format,
    scanline: *mut u8,
    pitch: isize,
    start: *mut u8,
    length: usize,
) -> Result<()> {
    if scanline.is_null() || start.is_null() {
        return Err(E_POINTER.into());
    }
    let begin = start as isize;
    let end = begin + length as isize;
    let row_fits = |row: isize, bytes: usize| {
        let first = scanline as isize + row * pitch;
        first >= begin && first + bytes as isize <= end
    };
    match format {
        Format::Nv12 => {
            // Brightness rows, then colour rows, all `pitch` apart.
            let rows = (H * 3 / 2) as isize;
            if pitch < W as isize || !row_fits(0, W) || !row_fits(rows - 1, W) {
                return Err(MF_E_BUFFERTOOSMALL.into());
            }
            unsafe { pixels::copy_nv12_pitched(nv12, W, H, scanline, pitch as usize) };
        }
        Format::Rgb32 => {
            // The pitch is negative when the picture is stored bottom row first.
            if pitch.unsigned_abs() < W * 4
                || !row_fits(0, W * 4)
                || !row_fits(H as isize - 1, W * 4)
            {
                return Err(MF_E_BUFFERTOOSMALL.into());
            }
            unsafe { pixels::nv12_to_bgra_raw(nv12, W, H, scanline, pitch) };
        }
    }
    Ok(())
}

/// What the worker can see coming from VanishCam.
enum Ahead {
    /// A frame that has not been handed over yet.
    New,
    /// None yet, but VanishCam is sending: one is due any moment.
    Soon,
    /// VanishCam is not sending.
    Quiet,
}

/// Frames are handed over no closer together than this. It is a little
/// under one frame at 30 a second, so that a frame which comes a few
/// milliseconds early is not kept waiting.
const SOONEST: i64 = FRAME_INTERVAL - 50_000;
/// With VanishCam sending but no new frame for this long, the last one is
/// handed over again, so the app is never left with nothing.
const LONGEST: i64 = 3 * FRAME_INTERVAL;
/// VanishCam counts as sending while its last frame is no older than this.
const SENDING: i64 = 5 * FRAME_INTERVAL;

/// Answers frame requests until the channel closes, handing each frame over
/// as soon as VanishCam has made it.
///
/// The worker used to keep time by a clock of its own, 30 a second. Its
/// beat and VanishCam's were not in step, so a finished frame waited for the
/// next beat: half a frame on average, almost a whole one at worst, and now
/// and then a frame was shown twice or not at all. Now it waits for the
/// frame, which takes that delay away. With nothing coming from VanishCam it
/// keeps the even 30 a second, for the card.
fn worker(inner: Arc<Inner>, requests: Receiver<Request>) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut next_due = 0i64;
    let mut last = 0i64;
    while let Ok(Request(token)) = requests.recv() {
        let now = unsafe { MFGetSystemTime() };
        if next_due > now {
            std::thread::sleep(Duration::from_micros(((next_due - now) / 10) as u64));
        }
        // Look for a frame not shown yet, a millisecond at a time.
        let mut quiet = false;
        loop {
            match inner.ahead() {
                Ahead::New => break,
                Ahead::Quiet => {
                    quiet = true;
                    break;
                }
                Ahead::Soon => {
                    if unsafe { MFGetSystemTime() } - last >= LONGEST {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        let now = unsafe { MFGetSystemTime() };
        last = now;
        next_due = if quiet {
            // Keep an even rhythm, but never try to catch up after a long
            // pause.
            next_due.max(now - FRAME_INTERVAL) + FRAME_INTERVAL
        } else {
            now + SOONEST
        };

        // Every sample can be in use for a moment; wait briefly for one.
        let mut attempt = 0;
        loop {
            match inner.deliver(token.clone()) {
                Ok(_) => break,
                Err(error) if error.code() == MF_E_SAMPLEALLOCATOR_EMPTY && attempt < 100 => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => {
                    log!("stream: could not deliver a frame: {error}");
                    break;
                }
            }
        }
    }
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
}

#[implement(IMFMediaStream2, IKsControl, IMFAttributes)]
pub(crate) struct MediaStream {
    attributes: Shared<IMFAttributes>,
    inner: Arc<Inner>,
}

impl MediaStream {
    /// Makes the stream. Returns its COM face and its working parts.
    pub(crate) fn create() -> Result<(IMFMediaStream2, Arc<Inner>)> {
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 4)?;
            let attributes = attributes.ok_or(E_UNEXPECTED)?;
            attributes.SetGUID(&MF_DEVICESTREAM_STREAM_CATEGORY, &PINNAME_VIDEO_CAPTURE)?;
            attributes.SetUINT32(&MF_DEVICESTREAM_STREAM_ID, 0)?;
            attributes.SetUINT32(&MF_DEVICESTREAM_FRAMESERVER_SHARED, 1)?;
            attributes.SetUINT32(
                &MF_DEVICESTREAM_ATTRIBUTE_FRAMESOURCE_TYPES,
                MFFrameSourceTypes_Color.0 as u32,
            )?;

            // NV12 first: it is what the Windows camera stack prefers.
            let nv12 = video_type(&MFVideoFormat_NV12, WIDTH, FRAME_BYTES as u32)?;
            let rgb32 = video_type(&MFVideoFormat_RGB32, WIDTH * 4, WIDTH * HEIGHT * 4)?;
            let descriptor = MFCreateStreamDescriptor(0, &[Some(nv12.clone()), Some(rgb32)])?;
            descriptor
                .GetMediaTypeHandler()?
                .SetCurrentMediaType(&nv12)?;

            let inner = Arc::new(Inner {
                state: Mutex::new(State {
                    run: MF_STREAM_STATE_STOPPED,
                    format: Format::Nv12,
                    queue: Some(MFCreateEventQueue()?),
                    descriptor: Some(descriptor),
                    source: None,
                    allocator: None,
                    allocator_ready: false,
                    current_type: Some(nv12),
                    mapping: None,
                    mapping_error_logged: false,
                    frame: vec![0u8; FRAME_BYTES],
                    card_tick: 0,
                    delivered: 0,
                    showing_card: true,
                    last_index: 0,
                }),
                requests: Mutex::new(None),
            });
            let stream: IMFMediaStream2 = MediaStream {
                attributes: Shared(attributes),
                inner: Arc::clone(&inner),
            }
            .into();
            Ok((stream, inner))
        }
    }
}

impl Drop for MediaStream {
    fn drop(&mut self) {
        self.inner.shutdown();
    }
}

forward_attributes!(MediaStream_Impl);

#[allow(non_snake_case)]
impl IMFMediaEventGenerator_Impl for MediaStream_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        // Not under our lock: this call may wait for an event.
        let queue = self.inner.queue()?;
        unsafe { queue.GetEvent(flags.0) }
    }

    fn BeginGetEvent(&self, callback: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        let queue = self.inner.queue()?;
        unsafe { queue.BeginGetEvent(callback.as_ref(), state.as_ref()) }
    }

    fn EndGetEvent(&self, result: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        let queue = self.inner.queue()?;
        unsafe { queue.EndGetEvent(result.as_ref()) }
    }

    fn QueueEvent(
        &self,
        event: u32,
        extended_type: *const GUID,
        status: HRESULT,
        value: *const PROPVARIANT,
    ) -> Result<()> {
        let queue = self.inner.queue()?;
        unsafe { queue.QueueEventParamVar(event, extended_type, status, value) }
    }
}

#[allow(non_snake_case)]
impl IMFMediaStream_Impl for MediaStream_Impl {
    fn GetMediaSource(&self) -> Result<IMFMediaSource> {
        self.inner
            .lock()
            .source
            .clone()
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }

    fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
        self.inner.descriptor()
    }

    fn RequestSample(&self, token: Ref<IUnknown>) -> Result<()> {
        self.inner.request(token.as_ref().cloned())
    }
}

#[allow(non_snake_case)]
impl IMFMediaStream2_Impl for MediaStream_Impl {
    fn SetStreamState(&self, value: MF_STREAM_STATE) -> Result<()> {
        let current = self.inner.run_state();
        log!("stream: SetStreamState {} -> {}", current.0, value.0);
        if current == value {
            return Ok(());
        }
        if value == MF_STREAM_STATE_RUNNING {
            self.inner.start(None)
        } else if value == MF_STREAM_STATE_STOPPED {
            self.inner.stop()
        } else if value == MF_STREAM_STATE_PAUSED {
            if current != MF_STREAM_STATE_RUNNING {
                return Err(MF_E_INVALID_STATE_TRANSITION.into());
            }
            self.inner.lock().run = MF_STREAM_STATE_PAUSED;
            Ok(())
        } else {
            Err(MF_E_INVALID_STATE_TRANSITION.into())
        }
    }

    fn GetStreamState(&self) -> Result<MF_STREAM_STATE> {
        Ok(self.inner.run_state())
    }
}

// The camera has no brightness, zoom or other controls to offer.
#[allow(non_snake_case)]
impl IKsControl_Impl for MediaStream_Impl {
    fn KsProperty(
        &self,
        _property: *const KSIDENTIFIER,
        _length: u32,
        _data: *mut core::ffi::c_void,
        _data_length: u32,
        _returned: *mut u32,
    ) -> Result<()> {
        Err(not_found())
    }

    fn KsMethod(
        &self,
        _method: *const KSIDENTIFIER,
        _length: u32,
        _data: *mut core::ffi::c_void,
        _data_length: u32,
        _returned: *mut u32,
    ) -> Result<()> {
        Err(not_found())
    }

    fn KsEvent(
        &self,
        _event: *const KSIDENTIFIER,
        _length: u32,
        _data: *mut core::ffi::c_void,
        _data_length: u32,
        _returned: *mut u32,
    ) -> Result<()> {
        Err(not_found())
    }
}
