//! VanishCam's engine: frames in, frames out.
//!
//! It knows nothing about commands, the dashboard or Windows, so it can be
//! built and tested anywhere. For now it holds the test card used to prove the
//! camera; the outline, the gestures and the effect arrive in later milestones.

pub mod testcard;
