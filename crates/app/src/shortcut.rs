//! A keyboard shortcut, as written in the settings: `ctrl+alt+v`.

/// A key with the modifier keys held with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// The key's Windows virtual-key code. For letters and digits that is
    /// the character itself; F1 to F12 are 0x70 to 0x7B.
    pub key: u16,
}

impl Shortcut {
    /// Reads a shortcut such as `ctrl+alt+v` or `Ctrl + Shift + F9`.
    ///
    /// It needs Ctrl, Alt or the Windows key, so that typing can never set
    /// it off, and exactly one key that is a letter, a digit or F1 to F12.
    pub fn parse(text: &str) -> Result<Shortcut, String> {
        let mut shortcut = Shortcut {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: 0,
        };
        for part in text.split('+').map(|part| part.trim().to_ascii_lowercase()) {
            match part.as_str() {
                "ctrl" | "control" => shortcut.ctrl = true,
                "alt" => shortcut.alt = true,
                "shift" => shortcut.shift = true,
                "win" | "windows" => shortcut.win = true,
                key => {
                    if shortcut.key != 0 {
                        return Err(format!("`{text}` names more than one key"));
                    }
                    let bytes = key.as_bytes();
                    shortcut.key = match bytes {
                        [letter @ b'a'..=b'z'] => letter.to_ascii_uppercase() as u16,
                        [digit @ b'0'..=b'9'] => *digit as u16,
                        [b'f', number @ ..] => match std::str::from_utf8(number).ok().and_then(|n| n.parse::<u16>().ok()) {
                            Some(n @ 1..=12) => 0x70 + n - 1,
                            _ => return Err(format!("`{key}` is not a key VanishCam can use: letters, digits and F1 to F12")),
                        },
                        _ => return Err(format!("`{key}` is not a key VanishCam can use: letters, digits and F1 to F12")),
                    };
                }
            }
        }
        if shortcut.key == 0 {
            return Err(format!("`{text}` names no key, as in ctrl+alt+v"));
        }
        if !(shortcut.ctrl || shortcut.alt || shortcut.win) {
            return Err(String::from(
                "a shortcut needs Ctrl, Alt or the Windows key, so that typing cannot set it off",
            ));
        }
        Ok(shortcut)
    }

    /// The shortcut written the standard way: `ctrl+alt+v`.
    pub fn name(&self) -> String {
        let mut parts = Vec::new();
        for (held, name) in [
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
            (self.win, "win"),
        ] {
            if held {
                parts.push(name.to_string());
            }
        }
        parts.push(match self.key {
            0x70..=0x7B => format!("f{}", self.key - 0x70 + 1),
            key => (key as u8 as char).to_ascii_lowercase().to_string(),
        });
        parts.join("+")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_read_however_they_are_written() {
        let wanted = Shortcut {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            key: b'V' as u16,
        };
        for text in [
            "ctrl+alt+v",
            "Ctrl + Alt + V",
            "alt+control+v",
            " CTRL+ALT+v ",
        ] {
            assert_eq!(Shortcut::parse(text), Ok(wanted), "{text}");
        }
        assert_eq!(
            Shortcut::parse("win+shift+f9").unwrap(),
            Shortcut {
                ctrl: false,
                alt: false,
                shift: true,
                win: true,
                key: 0x78
            }
        );
        assert_eq!(Shortcut::parse("ctrl+7").unwrap().key, b'7' as u16);
        assert_eq!(Shortcut::parse("alt+f12").unwrap().key, 0x7B);
    }

    #[test]
    fn a_shortcut_reads_back_as_it_is_named() {
        for text in [
            "ctrl+alt+v",
            "ctrl+shift+f9",
            "win+0",
            "ctrl+alt+shift+win+z",
        ] {
            assert_eq!(Shortcut::parse(text).unwrap().name(), text);
        }
    }

    #[test]
    fn shortcuts_that_would_get_in_the_way_are_refused() {
        for text in [
            "v",
            "shift+v",
            "f5",
            "",
            "ctrl+alt",
            "ctrl+a+b",
            "ctrl+f13",
            "ctrl+f0",
            "ctrl+enter",
            "ctrl+é",
            "ctrl++",
        ] {
            assert!(Shortcut::parse(text).is_err(), "`{text}` should be refused");
        }
        assert!(Shortcut::parse("shift+v")
            .unwrap_err()
            .contains("Ctrl, Alt or the Windows key"));
    }
}
