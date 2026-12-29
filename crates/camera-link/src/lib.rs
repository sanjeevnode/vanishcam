//! The contract between the VanishCam background program and its camera part.
//!
//! Two processes share one block of memory. The background program (running as
//! the signed-in user) writes finished frames into it. The camera part (loaded
//! by Windows into its camera service) reads them and hands them to whichever
//! app has the "VanishCam" camera open.
//!
//! This crate has no dependencies and no Windows code, so both sides agree on
//! one definition and the logic can be tested anywhere.

pub mod clock;
#[cfg(windows)]
pub mod mapping;
pub mod pixels;
#[cfg(windows)]
pub mod registration;

use core::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};

/// The version of this build.
///
/// A release build sets `VANISHCAM_VERSION` (see `cargo xtask version`), so
/// every release gets its own number without the source files changing.
/// Without it, the version written in `Cargo.toml` is used.
pub const VERSION: &str = match option_env!("VANISHCAM_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// The name apps show in their camera list.
pub const CAMERA_NAME: &str = "VanishCam";

/// COM class id of the camera part, in registry format.
pub const CLSID: &str = "{663213ED-6A15-42B4-AC80-81B27E2B5878}";
/// The same class id as a number, for building a GUID.
pub const CLSID_U128: u128 = 0x663213ED_6A15_42B4_AC80_81B27E2B5878;

/// File name of the camera part.
pub const CAMERA_DLL: &str = "vanishcam_camera.dll";

/// Name of the shared memory. `Global\` makes it visible across Windows
/// sessions: the camera service lives in session 0, the user does not.
pub const SHARED_MEMORY_NAME: &str = "Global\\VanishCam.Frame.v1";

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;
pub const FPS: u32 = 30;

/// One NV12 frame: a full-size brightness plane, then a half-size colour plane.
pub const FRAME_BYTES: usize = (WIDTH as usize * HEIGHT as usize * 3) / 2;
/// The header gets a whole page so the frame starts page-aligned.
pub const HEADER_BYTES: usize = 4096;
pub const MAPPING_BYTES: usize = HEADER_BYTES + FRAME_BYTES;

pub const MAGIC: u32 = u32::from_le_bytes(*b"VCAM");
/// Version of the shared-memory layout. Both sides must agree on it.
pub const LAYOUT_VERSION: u32 = 1;

/// Times are in units of 100 nanoseconds, the unit Media Foundation uses.
pub const SECOND: i64 = 10_000_000;
pub const FRAME_INTERVAL: i64 = SECOND / FPS as i64;
/// A frame older than this is not shown; the camera part shows its card instead.
pub const STALE_AFTER: i64 = 2 * SECOND;
/// The camera counts as "watched" if a frame was handed to Windows this recently.
pub const WATCHED_WINDOW: i64 = SECOND;

/// The first bytes of the shared memory.
///
/// Every field is atomic, so a shared reference to it is sound even though
/// another process is writing.
#[repr(C)]
pub struct Header {
    magic: AtomicU32,
    version: AtomicU32,
    width: AtomicU32,
    height: AtomicU32,
    frame_bytes: AtomicU32,
    writer_pid: AtomicU32,
    /// Odd while a frame is being written, even when it is whole.
    seq: AtomicU64,
    frame_index: AtomicU64,
    frame_time: AtomicI64,
    reader_frames: AtomicU64,
    reader_time: AtomicI64,
    /// How long a frame has been waiting when it is handed to an app, in
    /// clock units, smoothed. Added after the rest, at the end, so that an
    /// older camera part and a newer background program still agree on
    /// everything before it.
    reader_wait: AtomicI64,
}

const _: () = assert!(core::mem::size_of::<Header>() <= HEADER_BYTES);

/// What a read gave back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    /// A whole, recent frame was copied out.
    Fresh { index: u64 },
    /// The last frame is too old to show.
    Stale,
    /// Nothing has been written yet.
    Never,
    /// The writer kept changing the frame; nothing usable was copied.
    Busy,
}

/// A snapshot of the counters, for `vanishcam status`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub frames_written: u64,
    pub frames_delivered: u64,
    pub writer_pid: u32,
    pub last_write: i64,
    pub last_delivery: i64,
    /// How long a frame waits to be handed to an app, in clock units,
    /// smoothed. Zero until the camera part has measured it.
    pub wait: i64,
}

/// A view of the shared memory.
pub struct Link {
    base: *mut u8,
}

// The memory is shared between processes by design; all access to the header
// is atomic and the frame bytes are guarded by the sequence counter.
unsafe impl Send for Link {}
unsafe impl Sync for Link {}

impl Link {
    /// Wraps a mapped block of memory.
    ///
    /// # Safety
    /// `base` must point to at least [`MAPPING_BYTES`] readable and writable
    /// bytes, aligned to 8, that stay mapped for as long as the `Link` lives.
    pub unsafe fn from_ptr(base: *mut u8, len: usize) -> Option<Link> {
        if base.is_null() || len < MAPPING_BYTES || !(base as usize).is_multiple_of(8) {
            return None;
        }
        Some(Link { base })
    }

    fn header(&self) -> &Header {
        // Safety: guaranteed by `from_ptr`.
        unsafe { &*(self.base as *const Header) }
    }

    fn frame_ptr(&self) -> *mut u8 {
        // Safety: guaranteed by `from_ptr`.
        unsafe { self.base.add(HEADER_BYTES) }
    }

    /// Fills in the header if this memory is new. Safe to call from both sides.
    pub fn init(&self) {
        let h = self.header();
        if h.magic.load(Ordering::SeqCst) == MAGIC {
            return;
        }
        h.version.store(LAYOUT_VERSION, Ordering::SeqCst);
        h.width.store(WIDTH, Ordering::SeqCst);
        h.height.store(HEIGHT, Ordering::SeqCst);
        h.frame_bytes.store(FRAME_BYTES as u32, Ordering::SeqCst);
        h.magic.store(MAGIC, Ordering::SeqCst);
    }

    /// True when the header describes the layout this build understands.
    pub fn is_compatible(&self) -> bool {
        let h = self.header();
        h.magic.load(Ordering::SeqCst) == MAGIC
            && h.version.load(Ordering::SeqCst) == LAYOUT_VERSION
            && h.width.load(Ordering::SeqCst) == WIDTH
            && h.height.load(Ordering::SeqCst) == HEIGHT
            && h.frame_bytes.load(Ordering::SeqCst) as usize == FRAME_BYTES
    }

    /// Publishes one frame. There must be only one writer.
    pub fn write_frame(&self, nv12: &[u8], now: i64, pid: u32) {
        assert_eq!(nv12.len(), FRAME_BYTES, "frame has the wrong size");
        let h = self.header();
        h.seq.fetch_add(1, Ordering::SeqCst); // now odd: writing
                                              // Safety: the destination is FRAME_BYTES long and does not overlap `nv12`.
        unsafe { core::ptr::copy_nonoverlapping(nv12.as_ptr(), self.frame_ptr(), FRAME_BYTES) };
        h.frame_index.fetch_add(1, Ordering::SeqCst);
        h.frame_time.store(now, Ordering::SeqCst);
        h.writer_pid.store(pid, Ordering::SeqCst);
        h.seq.fetch_add(1, Ordering::SeqCst); // even again: whole
    }

    /// Copies the newest whole frame into `out`.
    pub fn read_frame(&self, out: &mut [u8], now: i64) -> Read {
        assert_eq!(out.len(), FRAME_BYTES, "buffer has the wrong size");
        let h = self.header();
        if h.frame_index.load(Ordering::SeqCst) == 0 {
            return Read::Never;
        }
        if now.saturating_sub(h.frame_time.load(Ordering::SeqCst)) > STALE_AFTER {
            return Read::Stale;
        }
        for _ in 0..8 {
            let before = h.seq.load(Ordering::SeqCst);
            if before % 2 == 1 {
                core::hint::spin_loop();
                std::thread::yield_now();
                continue;
            }
            // Safety: the source is FRAME_BYTES long and does not overlap `out`.
            // The writer may change it under us; the counter check below
            // throws such a copy away.
            unsafe {
                core::ptr::copy_nonoverlapping(self.frame_ptr(), out.as_mut_ptr(), FRAME_BYTES)
            };
            if h.seq.load(Ordering::SeqCst) == before {
                return Read::Fresh {
                    index: h.frame_index.load(Ordering::SeqCst),
                };
            }
        }
        Read::Busy
    }

    /// Called by the camera part each time it hands a frame to Windows.
    pub fn mark_delivered(&self, now: i64) {
        let h = self.header();
        h.reader_frames.fetch_add(1, Ordering::SeqCst);
        h.reader_time.store(now, Ordering::SeqCst);
    }

    /// The number of the newest whole frame and when it was written, or
    /// `None` while one is being written. The camera part uses this to see a
    /// new frame coming without copying it.
    pub fn newest(&self) -> Option<(u64, i64)> {
        let h = self.header();
        let before = h.seq.load(Ordering::SeqCst);
        if before % 2 == 1 {
            return None;
        }
        let newest = (
            h.frame_index.load(Ordering::SeqCst),
            h.frame_time.load(Ordering::SeqCst),
        );
        (h.seq.load(Ordering::SeqCst) == before).then_some(newest)
    }

    /// Notes how long a new frame had been waiting when it was handed over.
    pub fn note_wait(&self, now: i64) {
        let h = self.header();
        let waited = now
            .saturating_sub(h.frame_time.load(Ordering::SeqCst))
            .clamp(0, SECOND);
        let before = h.reader_wait.load(Ordering::SeqCst);
        let smoothed = if before == 0 {
            waited
        } else {
            before + (waited - before) / 8
        };
        h.reader_wait.store(smoothed, Ordering::SeqCst);
    }

    /// True while some app is pulling frames from the camera.
    pub fn is_watched(&self, now: i64) -> bool {
        let h = self.header();
        h.reader_frames.load(Ordering::SeqCst) > 0
            && now.saturating_sub(h.reader_time.load(Ordering::SeqCst)) <= WATCHED_WINDOW
    }

    pub fn stats(&self) -> Stats {
        let h = self.header();
        Stats {
            frames_written: h.frame_index.load(Ordering::SeqCst),
            frames_delivered: h.reader_frames.load(Ordering::SeqCst),
            writer_pid: h.writer_pid.load(Ordering::SeqCst),
            last_write: h.frame_time.load(Ordering::SeqCst),
            last_delivery: h.reader_time.load(Ordering::SeqCst),
            wait: h.reader_wait.load(Ordering::SeqCst),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Page-aligned memory standing in for the real mapping.
    struct Block(Vec<u64>);

    impl Block {
        fn new() -> Block {
            Block(vec![0u64; MAPPING_BYTES / 8 + 1])
        }
        fn link(&mut self) -> Link {
            unsafe { Link::from_ptr(self.0.as_mut_ptr() as *mut u8, self.0.len() * 8).unwrap() }
        }
    }

    #[test]
    fn rejects_bad_memory() {
        assert!(unsafe { Link::from_ptr(core::ptr::null_mut(), MAPPING_BYTES) }.is_none());
        let mut small = vec![0u64; 16];
        assert!(unsafe { Link::from_ptr(small.as_mut_ptr() as *mut u8, 128) }.is_none());
    }

    #[test]
    fn new_memory_has_no_frame() {
        let mut block = Block::new();
        let link = block.link();
        assert!(!link.is_compatible());
        link.init();
        assert!(link.is_compatible());
        let mut out = vec![0u8; FRAME_BYTES];
        assert_eq!(link.read_frame(&mut out, 0), Read::Never);
        assert!(!link.is_watched(0));
    }

    #[test]
    fn a_written_frame_comes_back_whole() {
        let mut block = Block::new();
        let link = block.link();
        link.init();
        let frame: Vec<u8> = (0..FRAME_BYTES).map(|i| (i % 251) as u8).collect();
        link.write_frame(&frame, 5 * SECOND, 42);
        let mut out = vec![0u8; FRAME_BYTES];
        assert_eq!(
            link.read_frame(&mut out, 5 * SECOND + 10),
            Read::Fresh { index: 1 }
        );
        assert_eq!(out, frame);
        assert_eq!(link.stats().writer_pid, 42);
        assert_eq!(link.stats().frames_written, 1);
    }

    #[test]
    fn an_old_frame_is_stale() {
        let mut block = Block::new();
        let link = block.link();
        link.init();
        link.write_frame(&vec![7u8; FRAME_BYTES], SECOND, 1);
        let mut out = vec![0u8; FRAME_BYTES];
        assert_eq!(
            link.read_frame(&mut out, SECOND + STALE_AFTER),
            Read::Fresh { index: 1 }
        );
        assert_eq!(
            link.read_frame(&mut out, SECOND + STALE_AFTER + 1),
            Read::Stale
        );
    }

    #[test]
    fn a_half_written_frame_is_never_returned() {
        let mut block = Block::new();
        let link = block.link();
        link.init();
        link.write_frame(&vec![1u8; FRAME_BYTES], SECOND, 1);
        // Simulate a writer that stopped in the middle of a frame.
        link.header().seq.fetch_add(1, Ordering::SeqCst);
        let mut out = vec![0u8; FRAME_BYTES];
        assert_eq!(link.read_frame(&mut out, SECOND), Read::Busy);
    }

    #[test]
    fn watching_follows_deliveries() {
        let mut block = Block::new();
        let link = block.link();
        link.init();
        link.mark_delivered(10 * SECOND);
        assert!(link.is_watched(10 * SECOND + WATCHED_WINDOW));
        assert!(!link.is_watched(10 * SECOND + WATCHED_WINDOW + 1));
        assert_eq!(link.stats().frames_delivered, 1);
    }

    #[test]
    fn a_new_frame_can_be_seen_coming_and_its_wait_is_measured() {
        let mut block = Block::new();
        let link = block.link();
        link.init();
        assert_eq!(link.newest(), Some((0, 0)), "nothing written yet");
        assert_eq!(link.stats().wait, 0);

        let frame = vec![7u8; FRAME_BYTES];
        link.write_frame(&frame, 1_000_000, 1);
        assert_eq!(link.newest(), Some((1, 1_000_000)));
        // While the next one is being written there is nothing to hand over.
        link.header().seq.fetch_add(1, Ordering::SeqCst);
        assert_eq!(link.newest(), None);
        link.header().seq.fetch_add(1, Ordering::SeqCst);
        assert_eq!(link.newest(), Some((1, 1_000_000)));
        // Handed over 4 ms after it was written.
        link.note_wait(1_040_000);
        assert_eq!(link.stats().wait, 40_000);
        // Later frames are handed over at once: the figure follows, smoothly.
        for index in 2..60 {
            let written = 1_000_000 + index * FRAME_INTERVAL;
            link.write_frame(&frame, written, 1);
            assert_eq!(link.newest(), Some((index as u64, written)));
            link.note_wait(written + 5_000);
        }
        let wait = link.stats().wait;
        assert!(
            (5_000..7_000).contains(&wait),
            "about half a millisecond: {wait}"
        );
        // A clock that runs backwards, or a frame from long ago, cannot
        // produce a wait that makes no sense.
        link.note_wait(0);
        link.note_wait(i64::MAX);
        assert!((0..=SECOND).contains(&link.stats().wait));
    }

    #[test]
    fn a_reader_racing_a_writer_never_sees_a_mixed_frame() {
        let mut block = Block::new();
        let link = std::sync::Arc::new(block.link());
        link.init();
        let writer = {
            let link = link.clone();
            std::thread::spawn(move || {
                let mut frame = vec![0u8; FRAME_BYTES];
                for i in 1..=200u32 {
                    frame.fill((i % 250) as u8);
                    link.write_frame(&frame, SECOND, 1);
                }
            })
        };
        let mut out = vec![0u8; FRAME_BYTES];
        let mut fresh = 0;
        while !writer.is_finished() {
            if let Read::Fresh { .. } = link.read_frame(&mut out, SECOND) {
                fresh += 1;
                let first = out[0];
                assert!(out.iter().all(|b| *b == first), "frame mixes two writes");
            }
        }
        writer.join().unwrap();
        assert_eq!(
            link.read_frame(&mut out, SECOND),
            Read::Fresh { index: 200 }
        );
        assert!(out.iter().all(|b| *b == 200));
        let _ = fresh;
    }
}
