//! The raw C interface of MediaPipe 0.10.33.
//!
//! The layouts mirror the C headers of that release (`mediapipe/tasks/c/...`
//! at tag `v0.10.33`). Every struct is `repr(C)` and field order matters.
//! Later versions add fields to several of these structs, so the library
//! version must match.
//!
//! The headers are the reference, not MediaPipe's Python wrapper: in this
//! release the wrapper declares `ImageSegmenterResult` two fields short, and
//! copying that mistake makes the library write past the end of the struct.

use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::path::Path;
use std::ptr::{null, null_mut};

use crate::{Error, Result};

pub const IMAGE_FORMAT_SRGB: c_int = 1;
pub const RUNNING_MODE_VIDEO: c_int = 2;
const DELEGATE_CPU: c_int = 0;

#[repr(C)]
pub struct BaseOptions {
    pub model_asset_buffer: *const c_char,
    pub model_asset_buffer_count: c_uint,
    pub model_asset_path: *const c_char,
    pub delegate: c_int,
    pub host_environment: c_int,
    pub host_system: c_int,
    pub host_version: *const c_char,
}

impl BaseOptions {
    /// Options for a model file on disk, run on the CPU.
    pub fn for_model(path: &CString) -> BaseOptions {
        BaseOptions {
            model_asset_buffer: null(),
            model_asset_buffer_count: 0,
            model_asset_path: path.as_ptr(),
            delegate: DELEGATE_CPU,
            host_environment: 0,
            host_system: 0,
            host_version: c"".as_ptr(),
        }
    }
}

#[repr(C)]
pub struct SegmenterOptions {
    pub base_options: BaseOptions,
    pub running_mode: c_int,
    pub display_names_locale: *const c_char,
    pub output_confidence_masks: bool,
    pub output_category_mask: bool,
    pub result_callback: *const c_void,
}

#[repr(C)]
pub struct SegmenterResult {
    pub confidence_masks: *mut *mut c_void,
    pub confidence_masks_count: u32,
    pub category_mask: *mut c_void,
    pub has_category_mask: u32,
    pub quality_scores: *mut f32,
    pub quality_scores_count: u32,
}

impl SegmenterResult {
    pub fn empty() -> SegmenterResult {
        SegmenterResult {
            confidence_masks: null_mut(),
            confidence_masks_count: 0,
            category_mask: null_mut(),
            has_category_mask: 0,
            quality_scores: null_mut(),
            quality_scores_count: 0,
        }
    }
}

#[repr(C)]
pub struct Landmark {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub has_visibility: bool,
    pub visibility: f32,
    pub has_presence: bool,
    pub presence: f32,
    pub name: *const c_char,
}

#[repr(C)]
pub struct Landmarks {
    pub landmarks: *mut Landmark,
    pub count: u32,
}

#[repr(C)]
pub struct Category {
    pub index: c_int,
    pub score: f32,
    pub category_name: *const c_char,
    pub display_name: *const c_char,
}

#[repr(C)]
pub struct Categories {
    pub categories: *mut Category,
    pub count: u32,
}

#[repr(C)]
pub struct HandOptions {
    pub base_options: BaseOptions,
    pub running_mode: c_int,
    pub num_hands: c_int,
    pub min_hand_detection_confidence: f32,
    pub min_hand_presence_confidence: f32,
    pub min_tracking_confidence: f32,
    pub result_callback: *const c_void,
}

#[repr(C)]
pub struct HandResult {
    pub handedness: *mut Categories,
    pub handedness_count: u32,
    pub hand_landmarks: *mut Landmarks,
    pub hand_landmarks_count: u32,
    pub hand_world_landmarks: *mut Landmarks,
    pub hand_world_landmarks_count: u32,
}

impl HandResult {
    pub fn empty() -> HandResult {
        HandResult {
            handedness: null_mut(),
            handedness_count: 0,
            hand_landmarks: null_mut(),
            hand_landmarks_count: 0,
            hand_world_landmarks: null_mut(),
            hand_world_landmarks_count: 0,
        }
    }
}

#[repr(C)]
pub struct FaceOptions {
    pub base_options: BaseOptions,
    pub running_mode: c_int,
    pub num_faces: c_int,
    pub min_face_detection_confidence: f32,
    pub min_face_presence_confidence: f32,
    pub min_tracking_confidence: f32,
    pub output_face_blendshapes: bool,
    pub output_facial_transformation_matrixes: bool,
    pub result_callback: *const c_void,
}

#[repr(C)]
pub struct FaceResult {
    pub face_landmarks: *mut Landmarks,
    pub face_landmarks_count: u32,
    pub face_blendshapes: *mut Categories,
    pub face_blendshapes_count: u32,
    pub facial_transformation_matrixes: *mut c_void,
    pub facial_transformation_matrixes_count: u32,
}

impl FaceResult {
    pub fn empty() -> FaceResult {
        FaceResult {
            face_landmarks: null_mut(),
            face_landmarks_count: 0,
            face_blendshapes: null_mut(),
            face_blendshapes_count: 0,
            facial_transformation_matrixes: null_mut(),
            facial_transformation_matrixes_count: 0,
        }
    }
}

/// Where C functions write an error message.
pub type ErrOut = *mut *mut c_char;
type Handle = *mut c_void;

/// The functions VanishCam uses, looked up once when the library loads.
pub struct Api {
    pub error_free: unsafe extern "C" fn(*mut c_char),

    pub image_create_u8:
        unsafe extern "C" fn(c_int, c_int, c_int, *const u8, c_int, *mut Handle, ErrOut) -> c_int,
    /// Makes a second handle that shares, and keeps alive, an image's pixels.
    pub image_share: unsafe extern "C" fn(Handle, *mut Handle, ErrOut) -> c_int,
    pub image_free: unsafe extern "C" fn(Handle),
    pub image_width: unsafe extern "C" fn(Handle) -> c_int,
    pub image_height: unsafe extern "C" fn(Handle) -> c_int,
    pub image_data_f32: unsafe extern "C" fn(Handle, *mut *const f32, ErrOut) -> c_int,

    pub segmenter_create:
        unsafe extern "C" fn(*const SegmenterOptions, *mut Handle, ErrOut) -> c_int,
    pub segmenter_video: unsafe extern "C" fn(
        Handle,
        Handle,
        *const c_void,
        i64,
        *mut SegmenterResult,
        ErrOut,
    ) -> c_int,
    pub segmenter_close_result: unsafe extern "C" fn(*mut SegmenterResult),
    pub segmenter_close: unsafe extern "C" fn(Handle, ErrOut) -> c_int,

    pub hand_create: unsafe extern "C" fn(*const HandOptions, *mut Handle, ErrOut) -> c_int,
    pub hand_video:
        unsafe extern "C" fn(Handle, Handle, *const c_void, i64, *mut HandResult, ErrOut) -> c_int,
    pub hand_close_result: unsafe extern "C" fn(*mut HandResult),
    pub hand_close: unsafe extern "C" fn(Handle, ErrOut) -> c_int,

    pub face_create: unsafe extern "C" fn(*const FaceOptions, *mut Handle, ErrOut) -> c_int,
    pub face_video:
        unsafe extern "C" fn(Handle, Handle, *const c_void, i64, *mut FaceResult, ErrOut) -> c_int,
    pub face_close_result: unsafe extern "C" fn(*mut FaceResult),
    pub face_close: unsafe extern "C" fn(Handle, ErrOut) -> c_int,
}

// The function pointers are plain addresses into a library that is never unloaded.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

macro_rules! symbol {
    ($library:expr, $name:literal) => {
        *unsafe { $library.get(concat!($name, "\0").as_bytes()) }.map_err(|e| {
            Error::MissingFunction {
                name: $name,
                reason: e.to_string(),
            }
        })?
    };
}

impl Api {
    pub fn load(file: &Path) -> Result<Api> {
        // Loading a library runs its start-up code; the caller chooses the file.
        let library = unsafe { libloading::Library::new(file) }.map_err(|e| Error::Load {
            path: file.to_path_buf(),
            reason: e.to_string(),
        })?;
        // MediaPipe starts worker threads that outlive any one task. Unloading
        // the library while they run crashes the process, so it stays loaded
        // until the process ends.
        let library: &'static libloading::Library = Box::leak(Box::new(library));
        Ok(Api {
            error_free: symbol!(library, "MpErrorFree"),
            image_create_u8: symbol!(library, "MpImageCreateFromUint8Data"),
            image_share: symbol!(library, "MpImageCreateFromImageFrame"),
            image_free: symbol!(library, "MpImageFree"),
            image_width: symbol!(library, "MpImageGetWidth"),
            image_height: symbol!(library, "MpImageGetHeight"),
            image_data_f32: symbol!(library, "MpImageDataFloat32"),
            segmenter_create: symbol!(library, "MpImageSegmenterCreate"),
            segmenter_video: symbol!(library, "MpImageSegmenterSegmentForVideo"),
            segmenter_close_result: symbol!(library, "MpImageSegmenterCloseResult"),
            segmenter_close: symbol!(library, "MpImageSegmenterClose"),
            hand_create: symbol!(library, "MpHandLandmarkerCreate"),
            hand_video: symbol!(library, "MpHandLandmarkerDetectForVideo"),
            hand_close_result: symbol!(library, "MpHandLandmarkerCloseResult"),
            hand_close: symbol!(library, "MpHandLandmarkerClose"),
            face_create: symbol!(library, "MpFaceLandmarkerCreate"),
            face_video: symbol!(library, "MpFaceLandmarkerDetectForVideo"),
            face_close_result: symbol!(library, "MpFaceLandmarkerCloseResult"),
            face_close: symbol!(library, "MpFaceLandmarkerClose"),
        })
    }

    /// Turns a status code and message from C into a `Result`.
    pub fn check(&self, what: &'static str, status: c_int, err: *mut c_char) -> Result<()> {
        if status == 0 {
            if !err.is_null() {
                unsafe { (self.error_free)(err) };
            }
            return Ok(());
        }
        Err(Error::MediaPipe {
            what,
            status,
            message: crate::message_from(self, err),
        })
    }
}

// The sizes the C headers give on a 64-bit system. A mismatch here means a
// struct no longer matches the library and must not compile.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(core::mem::size_of::<BaseOptions>() == 48);
    assert!(core::mem::size_of::<SegmenterOptions>() == 80);
    assert!(core::mem::size_of::<SegmenterResult>() == 48);
    assert!(core::mem::size_of::<HandOptions>() == 80);
    assert!(core::mem::size_of::<HandResult>() == 48);
    assert!(core::mem::size_of::<FaceOptions>() == 80);
    assert!(core::mem::size_of::<FaceResult>() == 48);
    assert!(core::mem::size_of::<Landmark>() == 40);
    assert!(core::mem::size_of::<Landmarks>() == 16);
    assert!(core::mem::size_of::<Category>() == 24);
    assert!(core::mem::size_of::<Categories>() == 16);
};
