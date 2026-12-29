//! Whether the person is shown, and the moves between.
//!
//! ```text
//! Visible → Disappearing → Invisible → Reappearing → Visible
//! ```
//!
//! A trigger only counts in the two resting states. While a transition plays,
//! triggers are ignored, so two animations can never overlap.

/// Where things stand. `progress` runs from 0 (just started) to 1 (done).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Visibility {
    Visible,
    Disappearing { progress: f32 },
    Invisible,
    Reappearing { progress: f32 },
}

impl Visibility {
    /// A short word for `vanishcam status` and the dashboard.
    pub fn name(self) -> &'static str {
        match self {
            Visibility::Visible => "visible",
            Visibility::Disappearing { .. } => "disappearing",
            Visibility::Invisible => "invisible",
            Visibility::Reappearing { .. } => "reappearing",
        }
    }

    /// True while a transition is playing.
    pub fn in_transition(self) -> bool {
        matches!(
            self,
            Visibility::Disappearing { .. } | Visibility::Reappearing { .. }
        )
    }

    /// How much of the person is dissolved: 0 when fully there, 1 when gone.
    /// The effect is drawn from this one number, so reappearing is simply
    /// disappearing played backwards.
    pub fn dissolved(self) -> f32 {
        match self {
            Visibility::Visible => 0.0,
            Visibility::Disappearing { progress } => progress,
            Visibility::Invisible => 1.0,
            Visibility::Reappearing { progress } => 1.0 - progress,
        }
    }
}

/// What a gesture, a command or the shortcut asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Disappear,
    Reappear,
    /// Whichever applies. This is what the gesture sends.
    Toggle,
}

/// Why a trigger did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A transition is playing.
    Busy,
    /// Already in the state that was asked for.
    AlreadyThere,
    /// Not enough of the room is known to show in the person's place.
    NoBackground,
}

impl Refused {
    pub fn explain(self) -> &'static str {
        match self {
            Refused::Busy => "a transition is still playing",
            Refused::AlreadyThere => "that is how things already are",
            Refused::NoBackground => "VanishCam has not seen enough of your room yet. It learns the room while the picture runs, so open the camera in an app for a couple of seconds and try again",
        }
    }
}

impl Visibility {
    /// Applies a trigger. `has_background` says whether there is a saved
    /// background to put in the person's place.
    pub fn trigger(&mut self, trigger: Trigger, has_background: bool) -> Result<(), Refused> {
        let disappear = match (*self, trigger) {
            (Visibility::Visible, Trigger::Disappear | Trigger::Toggle) => true,
            (Visibility::Invisible, Trigger::Reappear | Trigger::Toggle) => false,
            (Visibility::Visible, Trigger::Reappear)
            | (Visibility::Invisible, Trigger::Disappear) => return Err(Refused::AlreadyThere),
            (Visibility::Disappearing { .. } | Visibility::Reappearing { .. }, _) => {
                return Err(Refused::Busy)
            }
        };
        if disappear {
            if !has_background {
                return Err(Refused::NoBackground);
            }
            *self = Visibility::Disappearing { progress: 0.0 };
        } else {
            *self = Visibility::Reappearing { progress: 0.0 };
        }
        Ok(())
    }

    /// Moves a playing transition on by `seconds`, out of `duration` in all.
    pub fn advance(&mut self, seconds: f32, duration: f32) {
        let step = if duration > 0.0 {
            seconds / duration
        } else {
            1.0
        };
        *self = match *self {
            Visibility::Disappearing { progress } if progress + step >= 1.0 => {
                Visibility::Invisible
            }
            Visibility::Disappearing { progress } => Visibility::Disappearing {
                progress: progress + step,
            },
            Visibility::Reappearing { progress } if progress + step >= 1.0 => Visibility::Visible,
            Visibility::Reappearing { progress } => Visibility::Reappearing {
                progress: progress + step,
            },
            resting => resting,
        };
    }

    /// Makes the person visible at once, with no transition. Used when the
    /// saved background is thrown away.
    pub fn force_visible(&mut self) {
        *self = Visibility::Visible;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_round_trip() {
        let mut state = Visibility::Visible;
        assert_eq!(state.trigger(Trigger::Toggle, true), Ok(()));
        assert_eq!(state, Visibility::Disappearing { progress: 0.0 });
        state.advance(0.6, 1.2);
        assert_eq!(state.dissolved(), 0.5);
        state.advance(0.7, 1.2);
        assert_eq!(state, Visibility::Invisible);
        assert_eq!(state.dissolved(), 1.0);

        assert_eq!(state.trigger(Trigger::Toggle, true), Ok(()));
        state.advance(0.3, 1.2);
        assert_eq!(state.dissolved(), 0.75);
        state.advance(2.0, 1.2);
        assert_eq!(state, Visibility::Visible);
    }

    #[test]
    fn triggers_during_a_transition_are_ignored() {
        let mut state = Visibility::Visible;
        state.trigger(Trigger::Disappear, true).unwrap();
        state.advance(0.1, 1.2);
        let before = state;
        for trigger in [Trigger::Toggle, Trigger::Disappear, Trigger::Reappear] {
            assert_eq!(state.trigger(trigger, true), Err(Refused::Busy));
        }
        assert_eq!(state, before);
    }

    #[test]
    fn disappearing_needs_a_background() {
        let mut state = Visibility::Visible;
        assert_eq!(
            state.trigger(Trigger::Toggle, false),
            Err(Refused::NoBackground)
        );
        assert_eq!(
            state.trigger(Trigger::Disappear, false),
            Err(Refused::NoBackground)
        );
        assert_eq!(state, Visibility::Visible);
    }

    #[test]
    fn coming_back_never_needs_a_background() {
        let mut state = Visibility::Invisible;
        assert_eq!(state.trigger(Trigger::Reappear, false), Ok(()));
    }

    #[test]
    fn asking_for_the_current_state_says_so() {
        let mut state = Visibility::Visible;
        assert_eq!(
            state.trigger(Trigger::Reappear, true),
            Err(Refused::AlreadyThere)
        );
        let mut state = Visibility::Invisible;
        assert_eq!(
            state.trigger(Trigger::Disappear, true),
            Err(Refused::AlreadyThere)
        );
    }

    #[test]
    fn a_zero_duration_finishes_at_once() {
        let mut state = Visibility::Visible;
        state.trigger(Trigger::Disappear, true).unwrap();
        state.advance(0.01, 0.0);
        assert_eq!(state, Visibility::Invisible);
    }
}
