//! Recordings of tracking: the points of the hands and the face, frame by
//! frame, as numbers in a text file.
//!
//! A recording holds no picture. It is what `vanishcam record` writes, and
//! what the gesture tests replay, so a gesture that misbehaves for someone
//! can be studied and fixed without anyone sending video of themselves.
//!
//! One line of JSON per frame, after one line that says what the file is.

use std::fmt::Write as _;
use std::io::{BufRead, Write};

use serde_json::Value;
use vanishcam_mediapipe::{Face, Hand, Handedness, Point, HAND_POINTS};

use super::blocks::FACE_KEY_POINTS;
use super::{GestureKind, Recognizer};

/// One frame of a recording.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackFrame {
    /// Seconds since the recording began.
    pub time: f32,
    pub hands: Vec<Hand>,
    /// Only the few points the gestures use are kept; the rest are zero.
    pub face: Option<Face>,
}

/// The first line of a recording.
pub fn header(gesture: GestureKind) -> String {
    format!(
        "{{\"vanishcam_track\":1,\"gesture\":\"{}\"}}",
        gesture.name()
    )
}

fn points(out: &mut String, points: &[Point]) {
    out.push('[');
    for (index, point) in points.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(out, "[{:.5},{:.5},{:.5}]", point.x, point.y, point.z);
    }
    out.push(']');
}

/// One frame as a line of a recording.
pub fn line(time: f32, hands: &[Hand], face: Option<&Face>) -> String {
    let mut out = String::with_capacity(1500);
    let _ = write!(out, "{{\"t\":{time:.3},\"hands\":[");
    for (index, hand) in hands.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let name = match hand.handedness {
            Handedness::Left => "left",
            Handedness::Right => "right",
            Handedness::Unknown => "unknown",
        };
        let _ = write!(out, "{{\"hand\":\"{name}\",\"points\":");
        points(&mut out, &hand.points);
        out.push_str(",\"world\":");
        points(&mut out, &hand.world);
        out.push('}');
    }
    out.push_str("],\"face\":");
    match face.filter(|face| face.points.len() > *FACE_KEY_POINTS.iter().max().expect("not empty"))
    {
        Some(face) => {
            let kept: Vec<Point> = FACE_KEY_POINTS
                .iter()
                .map(|index| face.points[*index])
                .collect();
            points(&mut out, &kept);
        }
        None => out.push_str("null"),
    }
    out.push('}');
    out
}

/// Writes a whole recording.
pub fn write(
    mut to: impl Write,
    gesture: GestureKind,
    frames: &[TrackFrame],
) -> std::io::Result<()> {
    writeln!(to, "{}", header(gesture))?;
    for frame in frames {
        writeln!(
            to,
            "{}",
            line(frame.time, &frame.hands, frame.face.as_ref())
        )?;
    }
    Ok(())
}

fn read_points(value: &Value) -> Option<Vec<Point>> {
    value
        .as_array()?
        .iter()
        .map(|point| {
            let numbers = point.as_array()?;
            let at = |index: usize| numbers.get(index).and_then(Value::as_f64).map(|n| n as f32);
            Some(Point {
                x: at(0)?,
                y: at(1)?,
                z: at(2).unwrap_or(0.0),
            })
        })
        .collect()
}

fn read_frame(value: &Value) -> Option<TrackFrame> {
    let time = value.get("t")?.as_f64()? as f32;
    let mut hands = Vec::new();
    for hand in value.get("hands")?.as_array()? {
        let (picture, world) = (
            read_points(hand.get("points")?)?,
            read_points(hand.get("world")?)?,
        );
        if picture.len() != HAND_POINTS || world.len() != HAND_POINTS {
            return None;
        }
        let handedness = match hand.get("hand").and_then(Value::as_str) {
            Some("left") => Handedness::Left,
            Some("right") => Handedness::Right,
            _ => Handedness::Unknown,
        };
        hands.push(Hand {
            points: picture.try_into().ok()?,
            world: world.try_into().ok()?,
            handedness,
            handedness_score: 1.0,
        });
    }
    let face = match value.get("face") {
        Some(Value::Null) | None => None,
        Some(kept) => {
            let kept = read_points(kept)?;
            if kept.len() != FACE_KEY_POINTS.len() {
                return None;
            }
            let mut all = vec![Point::default(); 478];
            for (index, point) in FACE_KEY_POINTS.iter().zip(kept) {
                all[*index] = point;
            }
            Some(Face { points: all })
        }
    };
    Some(TrackFrame { time, hands, face })
}

/// Reads a recording: the gesture it was made for, and its frames.
pub fn read(from: impl BufRead) -> Result<(GestureKind, Vec<TrackFrame>), String> {
    let mut lines = from.lines();
    let first = lines
        .next()
        .ok_or("the file is empty")?
        .map_err(|error| error.to_string())?;
    let first: Value = serde_json::from_str(&first)
        .map_err(|_| "the first line does not say this is a VanishCam recording")?;
    if first.get("vanishcam_track").and_then(Value::as_u64) != Some(1) {
        return Err(String::from(
            "the first line does not say this is a VanishCam recording",
        ));
    }
    let gesture = first
        .get("gesture")
        .and_then(Value::as_str)
        .and_then(GestureKind::parse)
        .ok_or("the recording does not say which gesture it is of")?;
    let mut frames = Vec::new();
    for (number, text) in lines.enumerate() {
        let text = text.map_err(|error| error.to_string())?;
        if text.trim().is_empty() {
            continue;
        }
        let value: Value =
            serde_json::from_str(&text).map_err(|error| format!("line {}: {error}", number + 2))?;
        frames.push(
            read_frame(&value)
                .ok_or_else(|| format!("line {}: not a frame of tracking", number + 2))?,
        );
    }
    Ok((gesture, frames))
}

/// Plays a recording to a fresh recogniser and counts how often the gesture
/// fires.
pub fn replay(gesture: GestureKind, hold: f32, frames: &[TrackFrame]) -> u32 {
    let mut recognizer = Recognizer::new(gesture, hold);
    frames
        .iter()
        .filter(|frame| {
            recognizer
                .observe(frame.time, &frame.hands, frame.face.as_ref(), false)
                .fired
        })
        .count() as u32
}

#[cfg(test)]
mod tests {
    use super::super::blocks::V2;
    use super::super::model::{face, hand, Pose};
    use super::*;

    fn recording() -> Vec<TrackFrame> {
        // Two fingers held on the forehead for a second, at 30 frames a second.
        let centre = V2::new(640.0, 300.0);
        let pose = Pose::new(Pose::TWO_FINGERS).with_point_at(8, V2::new(628.0, 212.0));
        (0..30)
            .map(|index| TrackFrame {
                time: index as f32 / 30.0,
                hands: vec![hand(&pose)],
                // The face is tracked on every third frame only.
                face: (index % 3 == 0).then(|| face(centre, 180.0, 0.0)),
            })
            .collect()
    }

    #[test]
    fn a_recording_reads_back_as_it_was_written() {
        let frames = recording();
        let mut file = Vec::new();
        write(&mut file, GestureKind::Forehead, &frames).unwrap();
        let text = String::from_utf8(file.clone()).unwrap();
        assert_eq!(text.lines().count(), 31);
        assert!(!text.contains("NaN"));

        let (gesture, read_back) = read(file.as_slice()).unwrap();
        assert_eq!(gesture, GestureKind::Forehead);
        assert_eq!(read_back.len(), frames.len());
        let (was, is) = (&frames[3], &read_back[3]);
        assert!((was.time - is.time).abs() < 0.001);
        assert_eq!(was.hands[0].handedness, is.hands[0].handedness);
        for (a, b) in was.hands[0].points.iter().zip(&is.hands[0].points) {
            assert!((a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4);
        }
        assert!(is.face.is_some() && read_back[4].face.is_none());
    }

    #[test]
    fn a_recording_replays_to_the_same_result() {
        let frames = recording();
        assert_eq!(replay(GestureKind::Forehead, 0.4, &frames), 1);
        let mut file = Vec::new();
        write(&mut file, GestureKind::Forehead, &frames).unwrap();
        let (gesture, read_back) = read(file.as_slice()).unwrap();
        assert_eq!(replay(gesture, 0.4, &read_back), 1);
        // The same hand means nothing to another gesture.
        assert_eq!(replay(GestureKind::Poof, 0.4, &read_back), 0);
    }

    #[test]
    fn files_that_are_not_recordings_are_refused_with_a_reason() {
        assert!(read(&b""[..]).unwrap_err().contains("empty"));
        assert!(read(&b"hello\n"[..])
            .unwrap_err()
            .contains("VanishCam recording"));
        assert!(read(&b"{\"vanishcam_track\":1}\n"[..])
            .unwrap_err()
            .contains("which gesture"));
        let broken = b"{\"vanishcam_track\":1,\"gesture\":\"wipe\"}\n{\"t\":0.1,\"hands\":[{\"hand\":\"left\",\"points\":[[1,2,3]],\"world\":[]}],\"face\":null}\n";
        assert!(read(&broken[..]).unwrap_err().contains("line 2"));
    }
}
