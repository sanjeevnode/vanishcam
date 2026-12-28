//! Rust bindings to the C library that ships inside MediaPipe.
//!
//! MediaPipe's Python package is a thin wrapper over a plain C library
//! (`libmediapipe.dll` on Windows, `libmediapipe.so` on Linux). This crate
//! calls that library directly, so VanishCam needs no Python.
//!
//! The C interface is what MediaPipe's own Python package uses, but it is not
//! documented for outside use and changes between versions. These bindings
//! are written against **MediaPipe 0.10.33** and must only be used with the
//! library from that version. `cargo xtask fetch` downloads exactly that.
//!
//! Why 0.10.33 and not the newest: from 0.10.35 on, the library carries a
//! logging client that reports usage to Google and has no switch to turn it
//! off. 0.10.33 is the last release without it; its Windows build does not
//! even link a networking library. VanishCam promises that nothing leaves the
//! PC, so the version stays pinned until there is a newer build without it.

mod ffi;

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;

/// The MediaPipe version these bindings match.
pub const MEDIAPIPE_VERSION: &str = "0.10.33";

/// File name of the library on this system.
pub const LIBRARY_FILE: &str = if cfg!(windows) {
    "libmediapipe.dll"
} else {
    "libmediapipe.so"
};

/// Model file names, as downloaded by `cargo xtask fetch`.
pub const SEGMENTER_MODEL: &str = "selfie_segmenter.tflite";
pub const HAND_MODEL: &str = "hand_landmarker.task";
pub const FACE_MODEL: &str = "face_landmarker.task";

/// Points per hand.
pub const HAND_POINTS: usize = 21;

#[derive(Debug)]
pub enum Error {
    /// The library file could not be loaded.
    Load { path: PathBuf, reason: String },
    /// The library is missing a function these bindings need: wrong version.
    MissingFunction { name: &'static str, reason: String },
    /// A path could not be passed to C.
    BadPath(PathBuf),
    /// The picture's size does not match its bytes.
    BadImage {
        width: u32,
        height: u32,
        bytes: usize,
    },
    /// MediaPipe reported a failure.
    MediaPipe {
        what: &'static str,
        status: i32,
        message: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Load { path, reason } => write!(
                f,
                "could not load MediaPipe from {}: {reason}",
                path.display()
            ),
            Error::MissingFunction { name, reason } => {
                write!(f, "MediaPipe has no function `{name}` ({reason}); these bindings need version {MEDIAPIPE_VERSION}")
            }
            Error::BadPath(path) => write!(f, "path cannot be used: {}", path.display()),
            Error::BadImage {
                width,
                height,
                bytes,
            } => {
                write!(
                    f,
                    "a {width}x{height} RGB picture needs {} bytes, got {bytes}",
                    *width as usize * *height as usize * 3
                )
            }
            Error::MediaPipe {
                what,
                status,
                message,
            } => write!(f, "MediaPipe failed to {what} (status {status}): {message}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// One tracked point. For picture coordinates `x` and `y` run 0 to 1 across the
/// picture and `z` is depth on the same scale as `x`. For world coordinates all
/// three are in metres from the hand's centre.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handedness {
    Left,
    Right,
    Unknown,
}

/// One detected hand.
#[derive(Debug, Clone, PartialEq)]
pub struct Hand {
    /// 21 points in picture coordinates.
    pub points: [Point; HAND_POINTS],
    /// The same 21 points in metres, unaffected by distance from the camera.
    pub world: [Point; HAND_POINTS],
    /// Which hand MediaPipe thinks it is, as seen in the picture it was given.
    pub handedness: Handedness,
    /// How sure it is of that, 0 to 1.
    pub handedness_score: f32,
}

/// One detected face: 478 points in picture coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub points: Vec<Point>,
}

/// The loaded MediaPipe library. Cheap to clone.
#[derive(Clone)]
pub struct MediaPipe {
    api: Arc<ffi::Api>,
}

impl MediaPipe {
    /// Loads the library. `path` is the library file, or a folder that holds it.
    pub fn load(path: impl AsRef<Path>) -> Result<MediaPipe> {
        let path = path.as_ref();
        let file = if path.is_dir() {
            path.join(LIBRARY_FILE)
        } else {
            path.to_path_buf()
        };
        Ok(MediaPipe {
            api: Arc::new(ffi::Api::load(&file)?),
        })
    }

    /// Opens the outline model.
    pub fn segmenter(&self, model: impl AsRef<Path>) -> Result<Segmenter> {
        let model = c_path(model.as_ref())?;
        let locale = CString::default();
        let options = ffi::SegmenterOptions {
            base_options: ffi::BaseOptions::for_model(&model),
            running_mode: ffi::RUNNING_MODE_VIDEO,
            display_names_locale: locale.as_ptr(),
            output_confidence_masks: true,
            output_category_mask: false,
            result_callback: null(),
        };
        let mut handle = null_mut();
        let mut err = null_mut();
        let status = unsafe { (self.api.segmenter_create)(&options, &mut handle, &mut err) };
        self.api.check("open the outline model", status, err)?;
        Ok(Segmenter {
            api: self.api.clone(),
            handle,
        })
    }

    /// Opens the hand tracker, looking for up to `max_hands` hands.
    pub fn hand_landmarker(
        &self,
        model: impl AsRef<Path>,
        max_hands: u32,
    ) -> Result<HandLandmarker> {
        let model = c_path(model.as_ref())?;
        let options = ffi::HandOptions {
            base_options: ffi::BaseOptions::for_model(&model),
            running_mode: ffi::RUNNING_MODE_VIDEO,
            num_hands: max_hands.clamp(1, 4) as c_int,
            min_hand_detection_confidence: 0.5,
            min_hand_presence_confidence: 0.5,
            min_tracking_confidence: 0.5,
            result_callback: null(),
        };
        let mut handle = null_mut();
        let mut err = null_mut();
        let status = unsafe { (self.api.hand_create)(&options, &mut handle, &mut err) };
        self.api.check("open the hand model", status, err)?;
        Ok(HandLandmarker {
            api: self.api.clone(),
            handle,
        })
    }

    /// Opens the face tracker, for one face.
    pub fn face_landmarker(&self, model: impl AsRef<Path>) -> Result<FaceLandmarker> {
        let model = c_path(model.as_ref())?;
        let options = ffi::FaceOptions {
            base_options: ffi::BaseOptions::for_model(&model),
            running_mode: ffi::RUNNING_MODE_VIDEO,
            num_faces: 1,
            min_face_detection_confidence: 0.5,
            min_face_presence_confidence: 0.5,
            min_tracking_confidence: 0.5,
            output_face_blendshapes: false,
            output_facial_transformation_matrixes: false,
            result_callback: null(),
        };
        let mut handle = null_mut();
        let mut err = null_mut();
        let status = unsafe { (self.api.face_create)(&options, &mut handle, &mut err) };
        self.api.check("open the face model", status, err)?;
        Ok(FaceLandmarker {
            api: self.api.clone(),
            handle,
        })
    }
}

fn c_path(path: &Path) -> Result<CString> {
    let text = path
        .to_str()
        .ok_or_else(|| Error::BadPath(path.to_path_buf()))?;
    CString::new(text).map_err(|_| Error::BadPath(path.to_path_buf()))
}

/// A picture handed to MediaPipe for the length of one call.
struct Image<'a> {
    api: &'a ffi::Api,
    ptr: *mut c_void,
    _pixels: std::marker::PhantomData<&'a [u8]>,
}

impl<'a> Image<'a> {
    fn from_rgb(api: &'a ffi::Api, rgb: &'a [u8], width: u32, height: u32) -> Result<Image<'a>> {
        if width == 0 || height == 0 || rgb.len() != width as usize * height as usize * 3 {
            return Err(Error::BadImage {
                width,
                height,
                bytes: rgb.len(),
            });
        }
        let mut ptr = null_mut();
        let mut err = null_mut();
        let status = unsafe {
            (api.image_create_u8)(
                ffi::IMAGE_FORMAT_SRGB,
                width as c_int,
                height as c_int,
                rgb.as_ptr(),
                rgb.len() as c_int,
                &mut ptr,
                &mut err,
            )
        };
        api.check("read the picture", status, err)?;
        Ok(Image {
            api,
            ptr,
            _pixels: std::marker::PhantomData,
        })
    }
}

impl Drop for Image<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.image_free)(self.ptr) };
    }
}

/// Finds the person's outline.
pub struct Segmenter {
    api: Arc<ffi::Api>,
    handle: *mut c_void,
}

// A task is used by one thread at a time; moving it between threads is fine.
unsafe impl Send for Segmenter {}

impl Segmenter {
    /// Finds the outline in one RGB frame of a video.
    ///
    /// `rgb` is packed RGB, top row first. `timestamp_ms` must grow from call
    /// to call. `mask` is filled with one value per pixel, 0 (background) to 1
    /// (person); its size is returned and normally equals the picture's.
    pub fn segment(
        &mut self,
        rgb: &[u8],
        width: u32,
        height: u32,
        timestamp_ms: i64,
        mask: &mut Vec<f32>,
    ) -> Result<(u32, u32)> {
        let image = Image::from_rgb(&self.api, rgb, width, height)?;
        let mut result = ffi::SegmenterResult::empty();
        let mut err = null_mut();
        let status = unsafe {
            (self.api.segmenter_video)(
                self.handle,
                image.ptr,
                null(),
                timestamp_ms,
                &mut result,
                &mut err,
            )
        };
        self.api.check("find the outline", status, err)?;

        // Same order as MediaPipe's own wrapper: take a second handle on the
        // mask, hand the result back, then read the pixels through our handle.
        let shared = unsafe { self.share_person_mask(&result) };
        unsafe { (self.api.segmenter_close_result)(&mut result) };
        mask.clear();
        let Some(shared) = shared? else {
            return Ok((0, 0));
        };

        let (w, h) = unsafe {
            (
                (self.api.image_width)(shared.ptr),
                (self.api.image_height)(shared.ptr),
            )
        };
        let mut data: *const f32 = null();
        let mut err = null_mut();
        let status = unsafe { (self.api.image_data_f32)(shared.ptr, &mut data, &mut err) };
        self.api.check("read the outline", status, err)?;
        if data.is_null() || w <= 0 || h <= 0 {
            return Ok((0, 0));
        }
        mask.extend_from_slice(unsafe {
            std::slice::from_raw_parts(data, w as usize * h as usize)
        });
        Ok((w as u32, h as u32))
    }

    unsafe fn share_person_mask(&self, result: &ffi::SegmenterResult) -> Result<Option<Image<'_>>> {
        if result.confidence_masks.is_null() || result.confidence_masks_count == 0 {
            return Ok(None);
        }
        // The person is the last mask; the selfie model has only one.
        let owned_by_result = unsafe {
            *result
                .confidence_masks
                .add(result.confidence_masks_count as usize - 1)
        };
        let mut shared = null_mut();
        let mut err = null_mut();
        let status = unsafe { (self.api.image_share)(owned_by_result, &mut shared, &mut err) };
        self.api.check("read the outline", status, err)?;
        Ok(Some(Image {
            api: &self.api,
            ptr: shared,
            _pixels: std::marker::PhantomData,
        }))
    }
}

impl Drop for Segmenter {
    fn drop(&mut self) {
        let mut err = null_mut();
        let status = unsafe { (self.api.segmenter_close)(self.handle, &mut err) };
        let _ = self.api.check("close the outline model", status, err);
    }
}

/// Tracks hands.
pub struct HandLandmarker {
    api: Arc<ffi::Api>,
    handle: *mut c_void,
}

unsafe impl Send for HandLandmarker {}

impl HandLandmarker {
    /// Finds the hands in one RGB frame of a video. See [`Segmenter::segment`]
    /// for the picture format.
    pub fn detect(
        &mut self,
        rgb: &[u8],
        width: u32,
        height: u32,
        timestamp_ms: i64,
    ) -> Result<Vec<Hand>> {
        let image = Image::from_rgb(&self.api, rgb, width, height)?;
        let mut result = ffi::HandResult::empty();
        let mut err = null_mut();
        let status = unsafe {
            (self.api.hand_video)(
                self.handle,
                image.ptr,
                null(),
                timestamp_ms,
                &mut result,
                &mut err,
            )
        };
        self.api.check("find hands", status, err)?;

        let hands = unsafe { read_hands(&result) };
        unsafe { (self.api.hand_close_result)(&mut result) };
        Ok(hands)
    }
}

unsafe fn read_points<const N: usize>(
    landmarks: *const ffi::Landmark,
    count: u32,
) -> Option<[Point; N]> {
    if landmarks.is_null() || count as usize != N {
        return None;
    }
    let raw = unsafe { std::slice::from_raw_parts(landmarks, N) };
    let mut out = [Point::default(); N];
    for (slot, lm) in out.iter_mut().zip(raw) {
        *slot = Point {
            x: lm.x,
            y: lm.y,
            z: lm.z,
        };
    }
    Some(out)
}

unsafe fn read_hands(result: &ffi::HandResult) -> Vec<Hand> {
    let mut hands = Vec::new();
    if result.hand_landmarks.is_null() {
        return hands;
    }
    for i in 0..result.hand_landmarks_count as usize {
        let list = unsafe { &*result.hand_landmarks.add(i) };
        let Some(points) = (unsafe { read_points::<HAND_POINTS>(list.landmarks, list.count) })
        else {
            continue;
        };

        let world = if !result.hand_world_landmarks.is_null()
            && i < result.hand_world_landmarks_count as usize
        {
            let list = unsafe { &*result.hand_world_landmarks.add(i) };
            unsafe { read_points::<HAND_POINTS>(list.landmarks, list.count) }
                .unwrap_or([Point::default(); HAND_POINTS])
        } else {
            [Point::default(); HAND_POINTS]
        };

        let (mut handedness, mut handedness_score) = (Handedness::Unknown, 0.0);
        if !result.handedness.is_null() && i < result.handedness_count as usize {
            let list = unsafe { &*result.handedness.add(i) };
            if !list.categories.is_null() && list.count > 0 {
                let category = unsafe { &*list.categories };
                handedness_score = category.score;
                if !category.category_name.is_null() {
                    handedness = match unsafe { CStr::from_ptr(category.category_name) }.to_bytes()
                    {
                        b"Left" => Handedness::Left,
                        b"Right" => Handedness::Right,
                        _ => Handedness::Unknown,
                    };
                }
            }
        }
        hands.push(Hand {
            points,
            world,
            handedness,
            handedness_score,
        });
    }
    hands
}

impl Drop for HandLandmarker {
    fn drop(&mut self) {
        let mut err = null_mut();
        let status = unsafe { (self.api.hand_close)(self.handle, &mut err) };
        let _ = self.api.check("close the hand model", status, err);
    }
}

/// Tracks one face.
pub struct FaceLandmarker {
    api: Arc<ffi::Api>,
    handle: *mut c_void,
}

unsafe impl Send for FaceLandmarker {}

impl FaceLandmarker {
    /// Finds the face in one RGB frame of a video. See [`Segmenter::segment`]
    /// for the picture format.
    pub fn detect(
        &mut self,
        rgb: &[u8],
        width: u32,
        height: u32,
        timestamp_ms: i64,
    ) -> Result<Option<Face>> {
        let image = Image::from_rgb(&self.api, rgb, width, height)?;
        let mut result = ffi::FaceResult::empty();
        let mut err = null_mut();
        let status = unsafe {
            (self.api.face_video)(
                self.handle,
                image.ptr,
                null(),
                timestamp_ms,
                &mut result,
                &mut err,
            )
        };
        self.api.check("find a face", status, err)?;

        let mut face = None;
        if !result.face_landmarks.is_null() && result.face_landmarks_count > 0 {
            let list = unsafe { &*result.face_landmarks };
            if !list.landmarks.is_null() && list.count > 0 {
                let raw =
                    unsafe { std::slice::from_raw_parts(list.landmarks, list.count as usize) };
                face = Some(Face {
                    points: raw
                        .iter()
                        .map(|lm| Point {
                            x: lm.x,
                            y: lm.y,
                            z: lm.z,
                        })
                        .collect(),
                });
            }
        }
        unsafe { (self.api.face_close_result)(&mut result) };
        Ok(face)
    }
}

impl Drop for FaceLandmarker {
    fn drop(&mut self) {
        let mut err = null_mut();
        let status = unsafe { (self.api.face_close)(self.handle, &mut err) };
        let _ = self.api.check("close the face model", status, err);
    }
}

pub(crate) fn message_from(api: &ffi::Api, err: *mut c_char) -> String {
    if err.is_null() {
        return String::from("no details");
    }
    let text = unsafe { CStr::from_ptr(err) }
        .to_string_lossy()
        .into_owned();
    unsafe { (api.error_free)(err) };
    text
}
