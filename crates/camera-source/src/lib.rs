//! The VanishCam camera part.
//!
//! Windows 11 lets a program add a camera with `MFCreateVirtualCamera`. The
//! frames for it come from a *media source*: a COM component that Windows
//! loads into its own camera service (Frame Server). This crate is that
//! component, built as `vanishcam_camera.dll`.
//!
//! It does one thing: each time Windows asks for a frame, it copies the newest
//! one out of the memory it shares with the VanishCam background program. If
//! no fresh frame is there, it shows a plain card instead. It never opens the
//! real webcam.
//!
//! The structure follows Simon Mourier's VCamSample (MIT), the public sample
//! for this Windows API: an activator, a media source and one stream.
//!
//! Everything here is Windows-only. On other systems the crate is empty so the
//! workspace still builds.

#[cfg(windows)]
mod attributes;
#[cfg(windows)]
mod dll;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod source;
#[cfg(windows)]
mod stream;
