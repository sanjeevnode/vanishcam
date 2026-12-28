//! What the user can change, kept in one file they can also edit by hand:
//! `%LOCALAPPDATA%\VanishCam\settings.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use vanishcam_engine::effects::particles::Direction;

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
        }
    }
}

/// One setting as `vanishcam get` and `vanishcam set` see it.
pub struct Entry {
    pub name: &'static str,
    pub help: &'static str,
}

pub const ENTRIES: &[Entry] = &[
    Entry {
        name: "webcam",
        help: "the webcam to use, by name; empty for the first one found",
    },
    Entry {
        name: "duration",
        help: "seconds a transition takes, 0.2 to 5",
    },
    Entry {
        name: "particles",
        help: "roughly how many specks the person becomes, 2000 to 80000",
    },
    Entry {
        name: "direction",
        help: "which way the specks drift: up, down, left or right",
    },
    Entry {
        name: "grow",
        help: "pixels the mask stays solid past your outline, 0 to 60",
    },
    Entry {
        name: "soften",
        help: "pixels of fade beyond that, 4 to 40",
    },
];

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
        let text = toml::to_string_pretty(&settings).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
        assert_eq!(settings.for_engine().direction, Direction::Left);
    }

    #[test]
    fn a_misspelt_setting_in_the_file_is_an_error() {
        assert!(toml::from_str::<Settings>("duraton = 2.0").is_err());
        // A file with only some settings is fine; the rest keep their defaults.
        let partial: Settings = toml::from_str("duration = 2.0").unwrap();
        assert_eq!(partial.duration, 2.0);
        assert_eq!(partial.particles, Settings::default().particles);
    }
}
