//! Tells a press, a long press and a double press of a button apart.
//!
//! A button with only a press action fires as soon as it goes down. The other
//! gestures cost a wait only when they are assigned: with a long press the
//! press fires on release, and with a double press it fires once the time for
//! a second press has run out.

use std::time::Duration;

/// How long a button has to be held to count as a long press.
const LONG_PRESS: Duration = Duration::from_millis(500);
/// Longest gap between a release and the next press of a double press.
const DOUBLE_PRESS_GAP: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gesture {
    Press,
    LongPress,
    DoublePress,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Idle,
    Down {
        double: bool,
    },
    AwaitingSecond,
}

/// What the caller has to do after an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Fire(Gesture),
    /// Call `timeout` with this serial when the time is up.
    Wait(Duration, u32),
}

#[derive(Debug, Default)]
pub struct PressTracker {
    state: State,
    /// Changes with every event, so that timers of older ones are ignored.
    serial: u32,
}

impl PressTracker {
    fn enter(&mut self, state: State) {
        self.state = state;
        self.serial = self.serial.wrapping_add(1);
    }

    /// `long` and `double` say whether those gestures have an action.
    pub fn press(&mut self, long: bool, double: bool) -> Step {
        if self.state == State::AwaitingSecond {
            self.enter(State::Idle);
            return Step::Fire(Gesture::DoublePress);
        }
        if !long && !double {
            self.enter(State::Idle);
            return Step::Fire(Gesture::Press);
        }
        self.enter(State::Down { double });
        if long {
            Step::Wait(LONG_PRESS, self.serial)
        } else {
            Step::Nothing
        }
    }

    pub fn release(&mut self) -> Step {
        match self.state {
            State::Down { double: true } => {
                self.enter(State::AwaitingSecond);
                Step::Wait(DOUBLE_PRESS_GAP, self.serial)
            }
            State::Down { double: false } => {
                self.enter(State::Idle);
                Step::Fire(Gesture::Press)
            }
            State::Idle | State::AwaitingSecond => Step::Nothing,
        }
    }

    pub fn timeout(&mut self, serial: u32) -> Step {
        if serial != self.serial {
            return Step::Nothing;
        }
        let gesture = match self.state {
            State::Down { .. } => Gesture::LongPress,
            State::AwaitingSecond => Gesture::Press,
            State::Idle => return Step::Nothing,
        };
        self.enter(State::Idle);
        Step::Fire(gesture)
    }

    /// Forgets the press in progress, e.g. when the dial disconnects.
    pub fn cancel(&mut self) {
        self.enter(State::Idle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(step: Step) -> u32 {
        match step {
            Step::Wait(_, serial) => serial,
            other => panic!("expected a wait, got {other:?}"),
        }
    }

    #[test]
    fn press_is_immediate_without_other_gestures() {
        let mut t = PressTracker::default();
        assert_eq!(t.press(false, false), Step::Fire(Gesture::Press));
        assert_eq!(t.release(), Step::Nothing);
    }

    #[test]
    fn long_press_fires_while_held_and_only_once() {
        let mut t = PressTracker::default();
        let serial = wait(t.press(true, true));
        assert_eq!(t.timeout(serial), Step::Fire(Gesture::LongPress));
        assert_eq!(t.release(), Step::Nothing);
    }

    #[test]
    fn short_press_with_long_assigned_fires_on_release() {
        let mut t = PressTracker::default();
        let serial = wait(t.press(true, false));
        assert_eq!(t.release(), Step::Fire(Gesture::Press));
        assert_eq!(t.timeout(serial), Step::Nothing);
    }

    #[test]
    fn single_press_with_double_assigned_waits_for_the_second() {
        let mut t = PressTracker::default();
        assert_eq!(t.press(false, true), Step::Nothing);
        let serial = wait(t.release());
        assert_eq!(t.timeout(serial), Step::Fire(Gesture::Press));
    }

    #[test]
    fn double_press_replaces_the_single_one() {
        let mut t = PressTracker::default();
        let long = wait(t.press(true, true));
        let gap = wait(t.release());
        assert_eq!(t.press(true, true), Step::Fire(Gesture::DoublePress));
        assert_eq!(t.release(), Step::Nothing);
        assert_eq!(t.timeout(long), Step::Nothing);
        assert_eq!(t.timeout(gap), Step::Nothing);
    }

    #[test]
    fn cancel_drops_the_press_in_progress() {
        let mut t = PressTracker::default();
        let serial = wait(t.press(true, false));
        t.cancel();
        assert_eq!(t.timeout(serial), Step::Nothing);
        assert_eq!(t.release(), Step::Nothing);
    }
}
