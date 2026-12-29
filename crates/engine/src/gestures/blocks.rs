//! The measurements every gesture is made from.
//!
//! All sizes are compared with the size of the hand or of the face, never
//! with the picture, so a rule holds close to the webcam and far from it.

use vanishcam_mediapipe::{Face, Hand, Handedness, Point};

use crate::frame::{H, W};

/// A point or a step in the picture, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct V2 {
    pub x: f32,
    pub y: f32,
}

impl V2 {
    pub const fn new(x: f32, y: f32) -> V2 {
        V2 { x, y }
    }
    pub fn len(self) -> f32 {
        self.x.hypot(self.y)
    }
    pub fn dist(self, other: V2) -> f32 {
        (self - other).len()
    }
    pub fn dot(self, other: V2) -> f32 {
        self.x * other.x + self.y * other.y
    }
    /// Positive when `other` is clockwise from `self` on screen.
    pub fn cross(self, other: V2) -> f32 {
        self.x * other.y - self.y * other.x
    }
    pub fn scale(self, by: f32) -> V2 {
        V2::new(self.x * by, self.y * by)
    }
    pub fn mid(self, other: V2) -> V2 {
        V2::new((self.x + other.x) / 2.0, (self.y + other.y) / 2.0)
    }
}

impl std::ops::Sub for V2 {
    type Output = V2;
    fn sub(self, other: V2) -> V2 {
        V2::new(self.x - other.x, self.y - other.y)
    }
}

impl std::ops::Add for V2 {
    type Output = V2;
    fn add(self, other: V2) -> V2 {
        V2::new(self.x + other.x, self.y + other.y)
    }
}

/// A point of the tracker, which gives positions as shares of the picture,
/// in pixels.
fn pixels(point: &Point) -> V2 {
    V2::new(point.x * W as f32, point.y * H as f32)
}

fn apart(a: &Point, b: &Point) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

// Which of the hand's 21 points is which.
pub const WRIST: usize = 0;
pub const THUMB_TIP: usize = 4;
/// The knuckles of the four fingers: index, middle, ring, little.
pub const KNUCKLES: [usize; 4] = [5, 9, 13, 17];
/// The fingertips of the four fingers.
pub const TIPS: [usize; 4] = [8, 12, 16, 20];

/// The four fingers, as positions in the arrays below. The thumb is left
/// out: people hold it too differently for a rule to lean on it.
pub const INDEX: usize = 0;
pub const MIDDLE: usize = 1;
pub const RING: usize = 2;
pub const LITTLE: usize = 3;
pub const FINGER_NAMES: [&str; 4] = ["index", "middle", "ring", "little"];

/// A finger counts as raised when its tip is this much further from the
/// wrist than its middle joint. Measured on real hands, a straight finger
/// gives 1.2 to 1.3.
const RAISED: f32 = 1.12;
/// And as curled when its tip is nearer the wrist than its middle joint.
const CURLED: f32 = 0.98;
/// In a tight fist every fingertip is tucked well in. Measured on real
/// hands, a fist gives 0.6 to 0.8.
const TIGHT: f32 = 0.88;

/// One hand in one frame, measured.
#[derive(Debug, Clone)]
pub struct HandShape {
    pub handedness: Handedness,
    /// All 21 points, in pixels.
    pub points: [V2; 21],
    /// For index, middle, ring and little: how far the tip is from the wrist
    /// compared with the middle joint, in the hand's own 3D space. Well above
    /// 1 is a straight finger, below 1 a curled one.
    pub reach: [f32; 4],
    /// The middle of the wrist and the four knuckles, in pixels.
    pub palm: V2,
    /// The size of the palm in the picture, in pixels: wrist to middle
    /// knuckle, or the width across the knuckles when the hand points at the
    /// webcam and that length is foreshortened.
    pub size: f32,
    /// Thumb tip to middle fingertip, in metres.
    pub pinch: f32,
}

impl HandShape {
    pub fn from(hand: &Hand) -> HandShape {
        let mut points = [V2::default(); 21];
        for (out, point) in points.iter_mut().zip(&hand.points) {
            *out = pixels(point);
        }
        let wrist = &hand.world[WRIST];
        let mut reach = [0.0; 4];
        for (finger, slot) in reach.iter_mut().enumerate() {
            let middle_joint = KNUCKLES[finger] + 1;
            *slot = apart(&hand.world[TIPS[finger]], wrist)
                / apart(&hand.world[middle_joint], wrist).max(1e-6);
        }
        let mut palm = points[WRIST];
        for knuckle in KNUCKLES {
            palm = palm + points[knuckle];
        }
        let palm = palm.scale(1.0 / 5.0);
        let size = points[WRIST]
            .dist(points[KNUCKLES[MIDDLE]])
            .max(points[KNUCKLES[INDEX]].dist(points[KNUCKLES[LITTLE]]) * 1.3)
            .max(1.0);
        HandShape {
            handedness: hand.handedness,
            points,
            reach,
            palm,
            size,
            pinch: apart(&hand.world[THUMB_TIP], &hand.world[TIPS[MIDDLE]]),
        }
    }

    pub fn raised(&self, finger: usize) -> bool {
        self.reach[finger] >= RAISED
    }

    pub fn curled(&self, finger: usize) -> bool {
        self.reach[finger] <= CURLED
    }

    pub fn tip(&self, finger: usize) -> V2 {
        self.points[TIPS[finger]]
    }

    /// All four fingers raised.
    pub fn open(&self) -> bool {
        (0..4).all(|finger| self.raised(finger))
    }

    /// All four fingers curled.
    pub fn fist(&self) -> bool {
        (0..4).all(|finger| self.curled(finger))
    }

    /// All four fingers tucked right in. A hand on its way open stops being
    /// this almost at once, which is what tells a spring from a slow stretch.
    pub fn tight_fist(&self) -> bool {
        self.reach.iter().all(|reach| *reach <= TIGHT)
    }

    /// The first finger that is not raised, for saying why a hand is not open.
    pub fn first_not_raised(&self) -> Option<usize> {
        (0..4).find(|finger| !self.raised(*finger))
    }

    /// The first finger that is not curled, for saying why a hand is not a fist.
    pub fn first_not_curled(&self) -> Option<usize> {
        (0..4).find(|finger| !self.curled(*finger))
    }
}

// Which of the face's points are used.
const FACE_TOP: usize = 10;
const FACE_CHIN: usize = 152;
const FACE_LEFT: usize = 234;
const FACE_RIGHT: usize = 454;
const BROW_LEFT: usize = 105;
const BROW_RIGHT: usize = 334;
/// The face points a recording keeps, in this order.
pub const FACE_KEY_POINTS: [usize; 6] = [
    FACE_TOP, FACE_CHIN, FACE_LEFT, FACE_RIGHT, BROW_LEFT, BROW_RIGHT,
];

/// Where the face is, and which way up. A head is often tilted, so places on
/// the face are measured along the face's own two directions, in face widths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceBox {
    pub centre: V2,
    /// One step across the face, cheek to cheek.
    pub across: V2,
    /// One step down the face, forehead to chin.
    pub down: V2,
    /// Cheek to cheek, in pixels.
    pub width: f32,
    /// How far below the centre the top of the forehead, the eyebrows and the
    /// chin are, in face widths. The first two are negative: above the centre.
    pub top: f32,
    pub brow: f32,
    pub chin: f32,
}

impl FaceBox {
    pub fn from(face: &Face) -> Option<FaceBox> {
        if face.points.len() <= FACE_RIGHT {
            return None;
        }
        let at = |index: usize| pixels(&face.points[index]);
        let (top, chin, left, right) = (at(FACE_TOP), at(FACE_CHIN), at(FACE_LEFT), at(FACE_RIGHT));
        let width = left.dist(right);
        let height = top.dist(chin);
        if width < 8.0 || height < 8.0 {
            return None;
        }
        let across = (right - left).scale(1.0 / width);
        let down = (chin - top).scale(1.0 / height);
        let centre = left.mid(right).mid(top.mid(chin));
        let along = |point: V2| (point - centre).dot(down) / width;
        Some(FaceBox {
            centre,
            across,
            down,
            width,
            top: along(top),
            brow: along(at(BROW_LEFT).mid(at(BROW_RIGHT))),
            chin: along(chin),
        })
    }

    /// A point as seen from the face: how far across (x) and down (y) from
    /// its centre, in face widths.
    pub fn local(&self, point: V2) -> V2 {
        let step = point - self.centre;
        V2::new(
            step.dot(self.across) / self.width,
            step.dot(self.down) / self.width,
        )
    }

    /// The other way: a place on the face, in pixels.
    pub fn place(&self, local: V2) -> V2 {
        self.centre
            + self.across.scale(local.x * self.width)
            + self.down.scale(local.y * self.width)
    }

    /// The forehead zone: an oval from the eyebrows to the top of the
    /// forehead, with a margin all round so that "near" counts. Returned as
    /// its centre and its two radii, in face widths.
    pub fn forehead(&self) -> (V2, V2) {
        const MARGIN: f32 = 0.14;
        let centre = V2::new(0.0, (self.top + self.brow) / 2.0);
        let radii = V2::new(0.36 + MARGIN, (self.brow - self.top).abs() / 2.0 + MARGIN);
        (centre, radii)
    }

    pub fn in_forehead(&self, point: V2) -> bool {
        let (centre, radii) = self.forehead();
        let local = self.local(point);
        ((local.x - centre.x) / radii.x).powi(2) + ((local.y - centre.y) / radii.y).powi(2) <= 1.0
    }

    /// The face's height, forehead to chin, in face widths.
    pub fn height(&self) -> f32 {
        self.chin - self.top
    }
}

/// True when the hand is held up: its palm is between the top of the head
/// and one face-height below the chin. With no face to go by, anywhere but
/// the bottom of the picture counts.
pub fn hand_raised(hand: &HandShape, face: Option<&FaceBox>) -> bool {
    match face {
        Some(face) => {
            let down = face.local(hand.palm).y;
            down >= face.top - 0.6 && down <= face.chin + face.height()
        }
        None => hand.palm.y < H as f32 * 0.8,
    }
}

/// The width to measure against when no face is in the picture: a face is
/// about one and a half palms wide.
pub fn face_width_or(face: Option<&FaceBox>, hand: &HandShape) -> f32 {
    face.map_or(hand.size * 1.5, |face| face.width)
}
