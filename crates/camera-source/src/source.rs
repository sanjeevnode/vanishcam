//! The media source and its activator.
//!
//! Windows creates the **activator** through COM, sets a few attributes on it
//! and asks it for the **media source**. The source owns one stream, answers
//! Start and Stop, and passes events along. All the picture work is in
//! `stream.rs`.

use std::sync::{Arc, Mutex, MutexGuard};

use windows::core::{
    implement, w, IUnknown, IUnknownImpl, Interface, Ref, Result, BOOL, GUID, HRESULT, PCWSTR,
};
use windows::Win32::Foundation::{
    ERROR_SET_NOT_FOUND, E_INVALIDARG, E_POINTER, E_UNEXPECTED, S_OK,
};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, IKsControl_Impl, KSCAMERAPROFILE_Legacy, KSIDENTIFIER,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

use vanishcam_camera_link::CLSID_U128;

use crate::attributes::{forward_attributes, Shared};
use crate::log::log;
use crate::stream::{Inner as StreamInner, MediaStream};

/// Our one stream's id, and its index in the presentation descriptor.
const STREAM: u32 = 0;

fn not_found() -> windows::core::Error {
    ERROR_SET_NOT_FOUND.to_hresult().into()
}

fn new_attributes() -> Result<IMFAttributes> {
    let mut attributes = None;
    unsafe { MFCreateAttributes(&mut attributes, 8)? };
    attributes.ok_or_else(|| E_UNEXPECTED.into())
}

fn now_as_variant() -> PROPVARIANT {
    PROPVARIANT::from(unsafe { MFGetSystemTime() })
}

struct SourceState {
    queue: Option<IMFMediaEventQueue>,
    descriptor: Option<IMFPresentationDescriptor>,
}

unsafe impl Send for SourceState {}

#[implement(
    IMFMediaSourceEx,
    IMFGetService,
    IKsControl,
    IMFSampleAllocatorControl,
    IMFAttributes
)]
pub(crate) struct MediaSource {
    attributes: Shared<IMFAttributes>,
    stream: Shared<IMFMediaStream2>,
    stream_inner: Arc<StreamInner>,
    state: Mutex<SourceState>,
}

impl MediaSource {
    /// Makes the source, copying the attributes Windows put on the activator.
    pub(crate) fn create(from_activator: &IMFAttributes) -> Result<IMFMediaSourceEx> {
        unsafe {
            let attributes = new_attributes()?;
            from_activator.CopyAllItems(&attributes)?;

            // Tell Windows this is an ordinary camera limited to 30 frames a second.
            let profiles = MFCreateSensorProfileCollection()?;
            let profile = MFCreateSensorProfile(&KSCAMERAPROFILE_Legacy, 0, PCWSTR::null())?;
            profile.AddProfileFilter(STREAM, w!("((RES==;FRT<=30,1;SUT==))"))?;
            profiles.AddProfile(&profile)?;
            attributes.SetUnknown(&MF_DEVICEMFT_SENSORPROFILE_COLLECTION, &profiles)?;

            let (stream, stream_inner) = MediaStream::create()?;
            let descriptor =
                MFCreatePresentationDescriptor(Some(&[Some(stream_inner.descriptor()?)]))?;
            let queue = MFCreateEventQueue()?;

            let source: IMFMediaSourceEx = MediaSource {
                attributes: Shared(attributes),
                stream: Shared(stream),
                stream_inner: Arc::clone(&stream_inner),
                state: Mutex::new(SourceState {
                    queue: Some(queue),
                    descriptor: Some(descriptor),
                }),
            }
            .into();
            // The stream must be able to name its source. This makes a cycle,
            // which `Shutdown` breaks.
            stream_inner.set_source(source.cast()?);
            Ok(source)
        }
    }

    fn lock(&self) -> MutexGuard<'_, SourceState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn queue(&self) -> Result<IMFMediaEventQueue> {
        self.lock()
            .queue
            .clone()
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }

    fn descriptor(&self) -> Result<IMFPresentationDescriptor> {
        self.lock()
            .descriptor
            .clone()
            .ok_or_else(|| MF_E_SHUTDOWN.into())
    }
}

forward_attributes!(MediaSource_Impl);

#[allow(non_snake_case)]
impl IMFMediaEventGenerator_Impl for MediaSource_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        // Not under our lock: this call may wait for an event.
        let queue = self.queue()?;
        unsafe { queue.GetEvent(flags.0) }
    }

    fn BeginGetEvent(&self, callback: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        let queue = self.queue()?;
        unsafe { queue.BeginGetEvent(callback.as_ref(), state.as_ref()) }
    }

    fn EndGetEvent(&self, result: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        let queue = self.queue()?;
        unsafe { queue.EndGetEvent(result.as_ref()) }
    }

    fn QueueEvent(
        &self,
        event: u32,
        extended_type: *const GUID,
        status: HRESULT,
        value: *const PROPVARIANT,
    ) -> Result<()> {
        let queue = self.queue()?;
        unsafe { queue.QueueEventParamVar(event, extended_type, status, value) }
    }
}

#[allow(non_snake_case)]
impl IMFMediaSource_Impl for MediaSource_Impl {
    fn GetCharacteristics(&self) -> Result<u32> {
        Ok(MFMEDIASOURCE_IS_LIVE.0 as u32)
    }

    fn CreatePresentationDescriptor(&self) -> Result<IMFPresentationDescriptor> {
        unsafe { self.descriptor()?.Clone() }
    }

    fn Start(
        &self,
        presentation: Ref<IMFPresentationDescriptor>,
        time_format: *const GUID,
        start_position: *const PROPVARIANT,
    ) -> Result<()> {
        let Some(presentation) = presentation.as_ref() else {
            return Err(E_POINTER.into());
        };
        if start_position.is_null() {
            return Err(E_POINTER.into());
        }
        if !time_format.is_null() && unsafe { *time_format } != GUID::zeroed() {
            return Err(E_INVALIDARG.into());
        }
        let queue = self.queue()?;
        let ours = self.descriptor()?;

        unsafe {
            if presentation.GetStreamDescriptorCount()? != 1 {
                return Err(E_INVALIDARG.into());
            }
            let mut wanted = BOOL(0);
            let mut their_stream = None;
            presentation.GetStreamDescriptorByIndex(STREAM, &mut wanted, &mut their_stream)?;
            let their_stream = their_stream.ok_or(E_UNEXPECTED)?;
            let wanted = wanted.as_bool();
            let running = self.stream_inner.run_state() != MF_STREAM_STATE_STOPPED;
            log!("source: Start, stream wanted {wanted}, running {running}");

            if wanted && !running {
                ours.SelectStream(STREAM)?;
                queue.QueueEventParamUnk(
                    MENewStream.0 as u32,
                    &GUID::zeroed(),
                    S_OK,
                    &self.stream.0,
                )?;
                let media_type = their_stream.GetMediaTypeHandler()?.GetCurrentMediaType()?;
                self.stream_inner.start(Some(&media_type))?;
            } else if !wanted && running {
                ours.DeselectStream(STREAM)?;
                self.stream_inner.stop()?;
            }
            queue.QueueEventParamVar(
                MESourceStarted.0 as u32,
                &GUID::zeroed(),
                S_OK,
                &now_as_variant(),
            )
        }
    }

    fn Stop(&self) -> Result<()> {
        log!("source: Stop");
        let queue = self.queue()?;
        let ours = self.descriptor()?;
        unsafe {
            if self.stream_inner.run_state() != MF_STREAM_STATE_STOPPED {
                self.stream_inner.stop()?;
            }
            ours.DeselectStream(STREAM)?;
            queue.QueueEventParamVar(
                MESourceStopped.0 as u32,
                &GUID::zeroed(),
                S_OK,
                &now_as_variant(),
            )
        }
    }

    fn Pause(&self) -> Result<()> {
        Err(MF_E_INVALID_STATE_TRANSITION.into())
    }

    fn Shutdown(&self) -> Result<()> {
        log!("source: Shutdown");
        let queue = {
            let mut state = self.lock();
            state.descriptor = None;
            state.queue.take()
        };
        let Some(queue) = queue else {
            return Err(MF_E_SHUTDOWN.into());
        };
        let _ = unsafe { queue.Shutdown() };
        self.stream_inner.shutdown();
        Ok(())
    }
}

#[allow(non_snake_case)]
impl IMFMediaSourceEx_Impl for MediaSource_Impl {
    fn GetSourceAttributes(&self) -> Result<IMFAttributes> {
        Ok(self.to_interface())
    }

    fn GetStreamAttributes(&self, stream: u32) -> Result<IMFAttributes> {
        if stream != STREAM {
            return Err(E_INVALIDARG.into());
        }
        self.stream.cast()
    }

    fn SetD3DManager(&self, _manager: Ref<IUnknown>) -> Result<()> {
        // Frames are written on the CPU, so the graphics device is not used.
        Ok(())
    }
}

#[allow(non_snake_case)]
impl IMFGetService_Impl for MediaSource_Impl {
    fn GetService(
        &self,
        _service: *const GUID,
        _iid: *const GUID,
        object: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        if !object.is_null() {
            unsafe { *object = core::ptr::null_mut() };
        }
        Err(MF_E_UNSUPPORTED_SERVICE.into())
    }
}

#[allow(non_snake_case)]
impl IMFSampleAllocatorControl_Impl for MediaSource_Impl {
    fn SetDefaultAllocator(&self, stream: u32, allocator: Ref<IUnknown>) -> Result<()> {
        if stream != STREAM {
            return Err(E_INVALIDARG.into());
        }
        let Some(allocator) = allocator.as_ref() else {
            return Err(E_POINTER.into());
        };
        self.stream_inner.set_allocator(allocator)
    }

    fn GetAllocatorUsage(
        &self,
        stream: u32,
        input_stream: *mut u32,
        usage: *mut MFSampleAllocatorUsage,
    ) -> Result<()> {
        if input_stream.is_null() || usage.is_null() {
            return Err(E_POINTER.into());
        }
        if stream != STREAM {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            *input_stream = stream;
            *usage = MFSampleAllocatorUsage_UsesProvidedAllocator;
        }
        Ok(())
    }
}

// The camera has no brightness, zoom or other controls to offer.
#[allow(non_snake_case)]
impl IKsControl_Impl for MediaSource_Impl {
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

/// What Windows creates first. It is an attribute store, and hands out the
/// media source when asked.
#[implement(IMFActivate)]
pub(crate) struct Activator {
    attributes: Shared<IMFAttributes>,
    source: Mutex<Option<Shared<IMFMediaSourceEx>>>,
}

impl Activator {
    pub(crate) fn create() -> Result<IMFActivate> {
        let attributes = new_attributes()?;
        unsafe {
            attributes.SetUINT32(&MF_VIRTUALCAMERA_PROVIDE_ASSOCIATED_CAMERA_SOURCES, 1)?;
            attributes.SetGUID(&MFT_TRANSFORM_CLSID_Attribute, &GUID::from_u128(CLSID_U128))?;
        }
        let source = MediaSource::create(&attributes)?;
        Ok(Activator {
            attributes: Shared(attributes),
            source: Mutex::new(Some(Shared(source))),
        }
        .into())
    }
}

forward_attributes!(Activator_Impl);

#[allow(non_snake_case)]
impl IMFActivate_Impl for Activator_Impl {
    fn ActivateObject(&self, iid: *const GUID, object: *mut *mut core::ffi::c_void) -> Result<()> {
        if iid.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = core::ptr::null_mut() };
        let mut source = self
            .source
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if source.is_none() {
            *source = Some(Shared(MediaSource::create(&self.attributes)?));
        }
        let Some(source) = source.as_ref() else {
            return Err(E_UNEXPECTED.into());
        };
        log!("activator: ActivateObject");
        unsafe { source.query(iid, object).ok() }
    }

    fn ShutdownObject(&self) -> Result<()> {
        Ok(())
    }

    fn DetachObject(&self) -> Result<()> {
        *self
            .source
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        Ok(())
    }
}
