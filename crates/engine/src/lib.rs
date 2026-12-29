//! VanishCam's engine: frames in, frames out.
//!
//! It knows nothing about commands, the dashboard or Windows, so it can be
//! built and tested anywhere. A frame of the webcam goes in; the picture the
//! VanishCam camera should show comes out.

pub mod background;
pub mod card;
pub mod compositor;
pub mod effects;
pub mod frame;
pub mod gestures;
pub mod mask;
pub mod overlay;
pub mod state;
pub mod testcard;
pub mod tracker;

mod engine;

pub use engine::{CaptureProgress, Engine, FrameReport, Settings, VisionFiles};
pub use state::{Trigger, Visibility};

/// The stages of a background capture, under a name that reads well in a
/// `match`: `background_capture::Done`.
pub mod background_capture {
    pub use crate::engine::CaptureProgress::*;
}
