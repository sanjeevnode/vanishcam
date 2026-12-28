//! Everything that depends on the operating system.
//!
//! VanishCam is a Windows 11 program. On other systems the same commands
//! exist and the background program runs, but there is no camera: that is
//! enough to build and test everything else.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
pub use self::other::*;
