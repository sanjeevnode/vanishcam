//! What the user can change, kept in one file they can also edit by hand:
//! `%LOCALAPPDATA%\VanishCam\settings.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vanishcam_engine::effects::particles::Direction;
use vanishcam_engine::gestures::GestureKind;
use vanishcam_engine::tracker::TrackerSettings;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The webcam to use, by name. Empty means the first one found.
    pub webcam: String,
    /// How long a transition takes, in seconds.
    pub duration: f32,
    /// Roughly how many specks the person becomes.
    pub particles: usize,
    /// Which way the specks drift: up, down, left or right.
    pub direction: String,
    /// How far, in pixels, the mask stays solid past the person's outline.
    pub grow: usize,
    /// How wide, in pixels, the fade beyond that is.
    pub soften: usize,
    /// The gesture that hides you and brings you back.
    pub gesture: String,
    /// Whether gestures are looked for at all.
    pub gestures_on: bool,
    /// How long a pose has to be held, in seconds.
    pub hold: f32,
    /// Whether the room is learned as the camera runs, so that no photo of
    /// it has to be taken first.
    pub learn_room: bool,
    /// Whether what the tracker sees is drawn onto the picture.
    pub overlay: bool,
    /// Whether the dashboard, the overview page in the browser, is on.
    pub dashboard: bool,
    /// The port the dashboard answers on.
    pub dashboard_port: u16,
    /// Whether the icon by the clock is shown.
    pub tray: bool,
    /// A keyboard shortcut that hides you or brings you back from any app,
    /// such as `ctrl+alt+v`. Empty for none.
    pub shortcut: String,
}

impl Default for Settings {
    fn default() -> Self {
        let engine = vanishcam_engine::Settings::default();
        Settings {
            webcam: String::new(),
            duration: engine.duration,
            particles: engine.particles,
            direction: engine.direction.name().to_string(),
            grow: engine.grow,
            soften: engine.soften,
            gesture: GestureKind::Forehead.name().to_string(),
            gestures_on: true,
            hold: 0.4,
            learn_room: true,
            overlay: false,
            dashboard: false,
            dashboard_port: DASHBOARD_PORT,
            tray: false,
            shortcut: String::new(),
        }
    }
}

/// The dashboard's port unless changed: 4, then VCAM on a phone keypad.
pub const DASHBOARD_PORT: u16 = 48226;

/// One setting as `vanishcam get` and `vanishcam set` see it.
pub struct Entry {
    pub name: &'static str,
    pub help: &'static str,
}

#[rustfmt::skip]
pub const ENTRIES: &[Entry] = &[
    Entry { name: "webcam", help: "the webcam to use, by name; empty for the first one found" },
    Entry { name: "gesture", help: "the gesture that hides you: forehead, wipe, poof, circle or snap" },
    Entry { name: "gestures_on", help: "whether gestures are looked for: on or off" },
    Entry { name: "hold", help: "seconds a pose has to be held, 0.2 to 2" },
    Entry { name: "duration", help: "seconds a transition takes, 0.2 to 5" },
    Entry { name: "particles", help: "roughly how many specks you become, 2000 to 80000" },
    Entry { name: "direction", help: "which way the specks drift: up, down, left or right" },
    Entry { name: "grow", help: "pixels the mask stays solid past your outline, 0 to 60" },
    Entry { name: "soften", help: "pixels of fade beyond that, 4 to 40" },
    Entry { name: "learn_room", help: "learn the room as the camera runs, so no photo of it is needed: on or off" },
    Entry { name: "overlay", help: "draw what the tracker sees onto the picture: on or off" },
    Entry { name: "dashboard", help: "the overview page in your browser: on or off" },
    Entry { name: "dashboard_port", help: "the port the dashboard answers on, 1024 to 65535" },
    Entry { name: "tray", help: "the icon by the clock: on or off" },
    Entry { name: "shortcut", help: "keys that hide you or bring you back from any app, as in ctrl+alt+v; empty for none" },
];

/// Reads a switch: on or off, in the words people use.
fn switch(value: &str) -> anyhow::Result<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        other => anyhow::bail!("`{other}` is neither on nor off"),
    }
}

fn on_off(value: bool) -> &'static str {
    if value {
        "on"
    } else {
        "off"
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        crate::paths::user_dir().join("settings.toml")
    }

    /// Reads the settings file. A missing file gives the defaults; a file
    /// that cannot be understood is an error, so a typo is not silently
    /// ignored.
    pub fn load() -> anyhow::Result<Settings> {
        let path = Self::path();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Settings::default())
            }
            Err(error) => anyhow::bail!("could not read {}: {error}", path.display()),
        };
        let settings: Settings = toml::from_str(&text)
            .map_err(|error| anyhow::anyhow!("{} has a mistake in it: {error}", path.display()))?;
        settings.check()?;
        Ok(settings)
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::path();
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&path, toml::to_string_pretty(self)?)?;
        Ok(())
    }

    fn check(&self) -> anyhow::Result<()> {
        if !(0.2..=5.0).contains(&self.duration) {
            anyhow::bail!("duration must be between 0.2 and 5 seconds");
        }
        if !(2_000..=80_000).contains(&self.particles) {
            anyhow::bail!("particles must be between 2000 and 80000");
        }
        if Direction::parse(&self.direction).is_none() {
            anyhow::bail!("direction must be up, down, left or right");
        }
        if self.grow > 60 {
            anyhow::bail!("grow must be between 0 and 60");
        }
        if !(4..=40).contains(&self.soften) {
            anyhow::bail!("soften must be between 4 and 40");
        }
        if GestureKind::parse(&self.gesture).is_none() {
            anyhow::bail!("gesture must be forehead, wipe, poof, circle or snap");
        }
        if !(0.2..=2.0).contains(&self.hold) {
            anyhow::bail!("hold must be between 0.2 and 2 seconds");
        }
        if self.dashboard_port < 1024 {
            anyhow::bail!("dashboard_port must be between 1024 and 65535");
        }
        if !self.shortcut.is_empty() {
            crate::shortcut::Shortcut::parse(&self.shortcut)
                .map_err(|problem| anyhow::anyhow!(problem))?;
        }
        Ok(())
    }

    /// The value of one setting, as text.
    pub fn get(&self, name: &str) -> Option<String> {
        Some(match name {
            "webcam" => self.webcam.clone(),
            "duration" => self.duration.to_string(),
            "particles" => self.particles.to_string(),
            "direction" => self.direction.clone(),
            "grow" => self.grow.to_string(),
            "soften" => self.soften.to_string(),
            "gesture" => self.gesture.clone(),
            "gestures_on" => on_off(self.gestures_on).to_string(),
            "hold" => self.hold.to_string(),
            "learn_room" => on_off(self.learn_room).to_string(),
            "overlay" => on_off(self.overlay).to_string(),
            "dashboard" => on_off(self.dashboard).to_string(),
            "dashboard_port" => self.dashboard_port.to_string(),
            "tray" => on_off(self.tray).to_string(),
            "shortcut" => self.shortcut.clone(),
            _ => return None,
        })
    }

    /// Changes one setting from text. Nothing changes if the value is not allowed.
    pub fn set(&mut self, name: &str, value: &str) -> anyhow::Result<()> {
        let mut changed = self.clone();
        let number = |what: &str| anyhow::anyhow!("`{value}` is not {what}");
        match name {
            "webcam" => changed.webcam = value.trim().to_string(),
            "duration" => {
                changed.duration = value
                    .trim()
                    .parse()
                    .map_err(|_| number("a number of seconds"))?
            }
            "particles" => {
                changed.particles = value.trim().parse().map_err(|_| number("a whole number"))?
            }
            "direction" => changed.direction = value.trim().to_ascii_lowercase(),
            "grow" => {
                changed.grow = value
                    .trim()
                    .parse()
                    .map_err(|_| number("a whole number of pixels"))?
            }
            "soften" => {
                changed.soften = value
                    .trim()
                    .parse()
                    .map_err(|_| number("a whole number of pixels"))?
            }
            "gesture" => changed.gesture = value.trim().to_ascii_lowercase(),
            "gestures_on" => changed.gestures_on = switch(value)?,
            "hold" => {
                changed.hold = value
                    .trim()
                    .parse()
                    .map_err(|_| number("a number of seconds"))?
            }
            "learn_room" => changed.learn_room = switch(value)?,
            "overlay" => changed.overlay = switch(value)?,
            "dashboard" => changed.dashboard = switch(value)?,
            "dashboard_port" => {
                changed.dashboard_port =
                    value.trim().parse().map_err(|_| number("a port number"))?
            }
            "tray" => changed.tray = switch(value)?,
            "shortcut" => {
                let value = value.trim();
                changed.shortcut = match value.to_ascii_lowercase().as_str() {
                    "" | "off" | "none" => String::new(),
                    _ => crate::shortcut::Shortcut::parse(value)
                        .map_err(|problem| anyhow::anyhow!(problem))?
                        .name(),
                };
            }
            _ => anyhow::bail!("there is no setting called `{name}`. `vanishcam get` lists them."),
        }
        changed.check()?;
        *self = changed;
        Ok(())
    }

    /// The part of the settings the engine uses.
    pub fn for_engine(&self) -> vanishcam_engine::Settings {
        vanishcam_engine::Settings {
            grow: self.grow,
            soften: self.soften,
            duration: self.duration,
            particles: self.particles,
            direction: Direction::parse(&self.direction).unwrap_or(Direction::Up),
            learn: self.learn_room,
        }
    }

    pub fn gesture_kind(&self) -> GestureKind {
        GestureKind::parse(&self.gesture).unwrap_or(GestureKind::Forehead)
    }

    /// The part of the settings the tracker uses.
    pub fn for_tracker(&self) -> TrackerSettings {
        TrackerSettings {
            gesture: self.gesture_kind(),
            hold: self.hold,
            enabled: self.gestures_on,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_setting_can_be_read_and_written() {
        let mut settings = Settings::default();
        for entry in ENTRIES {
            let value = settings
                .get(entry.name)
                .unwrap_or_else(|| panic!("{} should be readable", entry.name));
            settings
                .set(entry.name, &value)
                .unwrap_or_else(|e| panic!("{} should accept its own value: {e}", entry.name));
        }
        assert_eq!(settings, Settings::default());
        // Every field of the file is listed, so none can only be reached by hand.
        let file = toml::to_string_pretty(&settings).unwrap();
        assert_eq!(
            file.lines().filter(|line| line.contains('=')).count(),
            ENTRIES.len(),
            "{file}"
        );
    }

    #[test]
    fn values_out_of_range_are_refused_and_change_nothing() {
        let mut settings = Settings::default();
        for (name, value) in [
            ("duration", "0"),
            ("duration", "soon"),
            ("particles", "5"),
            ("direction", "sideways"),
            ("grow", "500"),
            ("soften", "1"),
            ("gesture", "salute"),
            ("gestures_on", "maybe"),
            ("hold", "9"),
            ("overlay", "2"),
            ("learn_room", "later"),
            ("dashboard", "perhaps"),
            ("dashboard_port", "80"),
            ("dashboard_port", "99999"),
            ("tray", "sometimes"),
            ("shortcut", "v"),
            ("shortcut", "ctrl+alt"),
        ] {
            assert!(
                settings.set(name, value).is_err(),
                "{name} = {value} should be refused"
            );
        }
        assert!(settings.set("colour", "blue").is_err());
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn settings_survive_the_file_format() {
        let mut settings = Settings::default();
        settings.set("webcam", "HD Webcam").unwrap();
        settings.set("direction", "Left").unwrap();
        settings.set("duration", "2.5").unwrap();
        settings.set("gesture", "circle").unwrap();
        settings.set("overlay", "on").unwrap();
        let text = toml::to_string_pretty(&settings).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
        assert_eq!(settings.for_engine().direction, Direction::Left);
    }

    #[test]
    fn switches_take_the_words_people_use() {
        let mut settings = Settings::default();
        for (word, wanted) in [
            ("off", false),
            ("ON", true),
            ("no", false),
            ("yes", true),
            ("false", false),
            ("true", true),
        ] {
            settings.set("gestures_on", word).unwrap();
            assert_eq!(settings.gestures_on, wanted, "{word}");
        }
        settings.set("gesture", " Wipe ").unwrap();
        assert_eq!(settings.gesture_kind(), GestureKind::Wipe);
        settings.set("hold", "0.8").unwrap();
        let tracker = settings.for_tracker();
        assert_eq!(
            (tracker.gesture, tracker.hold, tracker.enabled),
            (GestureKind::Wipe, 0.8, true)
        );
    }

    #[test]
    fn a_shortcut_is_kept_in_its_standard_form_and_can_be_cleared() {
        let mut settings = Settings::default();
        settings.set("shortcut", " Alt + Control + V ").unwrap();
        assert_eq!(settings.shortcut, "ctrl+alt+v");
        for none in ["", "off", "none"] {
            settings.set("shortcut", "ctrl+alt+v").unwrap();
            settings.set("shortcut", none).unwrap();
            assert_eq!(settings.shortcut, "", "`{none}` should clear it");
        }
    }

    #[test]
    fn a_misspelt_setting_in_the_file_is_an_error() {
        assert!(toml::from_str::<Settings>("duraton = 2.0").is_err());
        // A file with only some settings is fine; the rest keep their defaults.
        let partial: Settings = toml::from_str("duration = 2.0").unwrap();
        assert_eq!(partial.duration, 2.0);
        assert_eq!(partial.particles, Settings::default().particles);
        assert_eq!(partial.gesture, "forehead");
    }
}
