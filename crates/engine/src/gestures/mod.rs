//! The gestures: rules on the tracked points of a hand and a face.
//!
//! Five to choose from, one active at a time. Each is a small file of rules
//! made from the measurements in `blocks.rs`; the timing that makes a
//! gesture fire once, and only once, is shared and lives here.

pub mod blocks;
mod circle;
mod forehead;
mod poof;
mod snap;
pub mod track;
mod wipe;

#[cfg(test)]
pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;

use vanishcam_mediapipe::{Face, Hand, Handedness};

use blocks::{FaceBox, HandShape};

/// The gestures a person can choose from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureKind {
    Forehead,
    Wipe,
    Poof,
    Circle,
    Snap,
}

impl GestureKind {
    pub const ALL: [GestureKind; 5] = [
        GestureKind::Forehead,
        GestureKind::Wipe,
        GestureKind::Poof,
        GestureKind::Circle,
        GestureKind::Snap,
    ];

    /// The name used in commands and settings.
    pub fn name(self) -> &'static str {
        match self {
            GestureKind::Forehead => "forehead",
            GestureKind::Wipe => "wipe",
            GestureKind::Poof => "poof",
            GestureKind::Circle => "circle",
            GestureKind::Snap => "snap",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            GestureKind::Forehead => "Forehead touch",
            GestureKind::Wipe => "Face wipe",
            GestureKind::Poof => "Poof",
            GestureKind::Circle => "Air circle",
            GestureKind::Snap => "Snap",
        }
    }

    /// What the person does.
    pub fn how(self) -> &'static str {
        match self {
            GestureKind::Forehead => "Raise your index and middle fingers, curl the other two, touch the fingertips to your forehead and hold for a moment.",
            GestureKind::Wipe => "Hold an open hand beside your face and sweep it across in front of your face to the other side.",
            GestureKind::Poof => "Hold a closed fist up beside your head, pause, then spring all your fingers open.",
            GestureKind::Circle => "Point with your index finger and draw one full circle in the air, about the size of your face.",
            GestureKind::Snap => "Raise your hand, press your thumb and middle finger together, and snap.",
        }
    }

    pub fn parse(text: &str) -> Option<GestureKind> {
        let text = text.trim().to_ascii_lowercase();
        GestureKind::ALL
            .into_iter()
            .find(|kind| kind.name() == text)
    }
}

/// What a gesture's rules made of one hand in one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// For a pose: the pose is there in this frame. For a movement: it is
    /// under way.
    pub present: bool,
    /// For a movement: it finished in this frame. A pose never sets this; it
    /// counts once it has been held.
    pub done: bool,
    /// How far along, 0 to 1, for the overlay.
    pub progress: f32,
    /// Why not, or what is wanted next. Shown by the overlay and `status`.
    pub note: &'static str,
}

impl Seen {
    pub fn no(note: &'static str) -> Seen {
        Seen {
            present: false,
            done: false,
            progress: 0.0,
            note,
        }
    }
    pub fn partly(progress: f32, note: &'static str) -> Seen {
        Seen {
            present: true,
            done: false,
            progress: progress.clamp(0.0, 1.0),
            note,
        }
    }
    pub fn done() -> Seen {
        Seen {
            present: true,
            done: true,
            progress: 1.0,
            note: "done",
        }
    }
}

/// The rules of one gesture, following one hand.
trait Rules {
    /// Looks at the hand in one frame. `time` is in seconds and only grows.
    fn observe(&mut self, time: f32, hand: Option<&HandShape>, face: Option<&FaceBox>) -> Seen;
}

fn rules_for(kind: GestureKind) -> Box<dyn Rules + Send> {
    match kind {
        GestureKind::Forehead => Box::new(forehead::Forehead),
        GestureKind::Wipe => Box::new(wipe::Wipe::default()),
        GestureKind::Poof => Box::new(poof::Poof::default()),
        GestureKind::Circle => Box::new(circle::Circle::default()),
        GestureKind::Snap => Box::new(snap::Snap::default()),
    }
}

/// After a gesture fires, the hand must leave it for this long before it can
/// fire again, so holding a pose cannot fire twice.
const RELEASE: f32 = 0.3;
/// And nothing fires for this long after a gesture has.
const COOLDOWN: f32 = 1.5;
/// A lost face is remembered for this long: a hand passing in front of the
/// face hides it from the tracker for a moment.
const FACE_MEMORY: f32 = 1.0;
/// Of the frames in the hold time, this share must show the pose: one good
/// frame is not a gesture, and a few dropped ones do not break one.
const HOLD_SHARE: f32 = 0.8;
/// The pose has to be gone for this long for a hold to start over.
const HOLD_BREAK: f32 = 0.2;

/// One hand's history with the active gesture.
struct Follower {
    rules: Box<dyn Rules + Send>,
    /// For a pose: when the current hold began, and the frames since.
    hold_started: Option<f32>,
    held: VecDeque<(f32, bool)>,
    last_present: Option<f32>,
}

impl Follower {
    fn new(kind: GestureKind) -> Follower {
        Follower {
            rules: rules_for(kind),
            hold_started: None,
            held: VecDeque::new(),
            last_present: None,
        }
    }
}

/// What the recogniser made of a frame, for the overlay and `status`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reading {
    /// The gesture counted in this frame.
    pub fired: bool,
    pub progress: f32,
    pub note: &'static str,
}

pub struct Recognizer {
    kind: GestureKind,
    hold: f32,
    /// One follower for each hand the tracker tells apart.
    followers: [Follower; 2],
    face: Option<(FaceBox, f32)>,
    last_fired: Option<f32>,
    /// False from a gesture firing until the hand has left it.
    armed: bool,
    absent_since: Option<f32>,
}

impl Recognizer {
    /// `hold` is how long a pose has to be held, in seconds.
    pub fn new(kind: GestureKind, hold: f32) -> Recognizer {
        Recognizer {
            kind,
            hold,
            followers: [Follower::new(kind), Follower::new(kind)],
            face: None,
            last_fired: None,
            armed: true,
            absent_since: None,
        }
    }

    pub fn kind(&self) -> GestureKind {
        self.kind
    }

    /// The face as last seen, if that was recently.
    pub fn face(&self) -> Option<&FaceBox> {
        self.face.as_ref().map(|(face, _)| face)
    }

    /// Starts over, as when a transition begins: whatever the hand was doing
    /// does not count towards the next gesture.
    pub fn reset(&mut self) {
        self.followers = [Follower::new(self.kind), Follower::new(self.kind)];
        self.armed = false;
        self.absent_since = None;
    }

    /// Looks at one frame of tracking. `time` is in seconds and only grows.
    ///
    /// `busy` is true while a transition is playing: gestures are ignored
    /// then, and the hand has to leave the gesture before the next one counts.
    pub fn observe(
        &mut self,
        time: f32,
        hands: &[Hand],
        face: Option<&Face>,
        busy: bool,
    ) -> Reading {
        if let Some(found) = face.and_then(FaceBox::from) {
            self.face = Some((found, time));
        } else if self.face.is_some_and(|(_, seen)| time - seen > FACE_MEMORY) {
            self.face = None;
        }
        let face = self.face.map(|(face, _)| face);

        // Give each follower its own hand: left to the first, right to the
        // second, and a hand the tracker cannot name to whichever is free.
        let mut slots: [Option<HandShape>; 2] = [None, None];
        for hand in hands.iter().take(2) {
            let shape = HandShape::from(hand);
            let preferred = usize::from(hand.handedness == Handedness::Right);
            let slot = if slots[preferred].is_none() {
                preferred
            } else {
                1 - preferred
            };
            slots[slot] = Some(shape);
        }

        let mut reading = Reading {
            fired: false,
            progress: 0.0,
            note: if hands.is_empty() {
                "no hand in the picture"
            } else {
                ""
            },
        };
        let mut any_present = false;
        let mut completed = false;
        for (follower, hand) in self.followers.iter_mut().zip(&slots) {
            let seen = follower.rules.observe(time, hand.as_ref(), face.as_ref());
            any_present |= seen.present;
            let (progress, finished) = match self.kind {
                GestureKind::Forehead => hold(follower, time, seen.present, self.hold),
                _ => (seen.progress, seen.done),
            };
            completed |= finished;
            // Report the hand that is furthest along.
            if hand.is_some() && (progress > reading.progress || reading.note.is_empty()) {
                reading.progress = progress;
                reading.note = seen.note;
            }
        }

        // The hand has to come away before the gesture can count again.
        if any_present {
            self.absent_since = None;
        } else {
            let since = *self.absent_since.get_or_insert(time);
            if time - since >= RELEASE {
                self.armed = true;
            }
        }
        if busy {
            self.reset();
            reading.note = "a transition is playing";
            reading.progress = 0.0;
            return reading;
        }
        if self.last_fired.is_some_and(|fired| time - fired < COOLDOWN) {
            if completed {
                reading.note = "too soon after the last one";
            }
            return reading;
        }
        if !self.armed {
            if any_present {
                reading.note = "take your hand away first";
            }
            return reading;
        }
        if completed {
            self.last_fired = Some(time);
            self.reset();
            reading.fired = true;
            reading.progress = 1.0;
            reading.note = "done";
        }
        reading
    }
}

/// Counts how long a pose has been held. Returns how far along the hold is,
/// 0 to 1, and whether it is complete.
fn hold(follower: &mut Follower, time: f32, present: bool, wanted: f32) -> (f32, bool) {
    if present {
        follower.last_present = Some(time);
        follower.hold_started.get_or_insert(time);
    } else if follower
        .last_present
        .is_none_or(|last| time - last > HOLD_BREAK)
    {
        follower.hold_started = None;
        follower.held.clear();
    }
    let Some(started) = follower.hold_started else {
        return (0.0, false);
    };
    follower.held.push_back((time, present));
    while follower
        .held
        .front()
        .is_some_and(|(at, _)| time - at > wanted)
    {
        follower.held.pop_front();
    }
    let shown = follower.held.iter().filter(|(_, present)| *present).count() as f32;
    let share = shown / follower.held.len() as f32;
    let length = time - started;
    let complete = present && length >= wanted && share >= HOLD_SHARE;
    ((length / wanted.max(0.01)).min(1.0), complete)
}
