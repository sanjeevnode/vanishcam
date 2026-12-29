//! Replays every recording in `tests/tracks` and checks that the gesture
//! fires as often as the file's name says. See the README in that folder.

use std::path::PathBuf;

use vanishcam_engine::gestures::track;

/// The number in a name like `forehead-fires-1.jsonl`.
fn expected(name: &str) -> Option<u32> {
    name.strip_suffix(".jsonl")?
        .rsplit_once("-fires-")?
        .1
        .parse()
        .ok()
}

#[test]
fn recorded_gestures_fire_as_often_as_their_names_say() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/tracks");
    let mut replayed = 0;
    for entry in std::fs::read_dir(&folder).expect("the tracks folder") {
        let path = entry.expect("a file").path();
        let name = path
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        if !name.ends_with(".jsonl") {
            continue;
        }
        let wanted = expected(&name)
            .unwrap_or_else(|| panic!("{name}: the name should end in -fires-<number>.jsonl"));
        let file = std::io::BufReader::new(std::fs::File::open(&path).expect("readable"));
        let (gesture, frames) = track::read(file).unwrap_or_else(|error| panic!("{name}: {error}"));
        let fired = track::replay(gesture, 0.4, &frames);
        assert_eq!(
            fired,
            wanted,
            "{name}: the {} gesture fired {fired} times in {} frames",
            gesture.name(),
            frames.len()
        );
        replayed += 1;
    }
    println!("{replayed} recording(s) replayed");
}

#[test]
fn the_number_of_fires_is_read_from_the_name() {
    assert_eq!(expected("forehead-fires-1.jsonl"), Some(1));
    assert_eq!(expected("wipe-too-slow-fires-0.jsonl"), Some(0));
    assert_eq!(expected("poof-three-times-fires-3.jsonl"), Some(3));
    assert_eq!(expected("forehead.jsonl"), None);
    assert_eq!(expected("forehead-fires-many.jsonl"), None);
}
