//! The OS and webview are asynchronous. Only the active generation can finish.
use std::time::{Duration, Instant};

pub const HOLD: Duration = Duration::from_millis(220);
pub type Id = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Start(Id),
    Draw(Id),
    Finish(Id),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Pressed,
    Drawing,
    Finishing,
    Delivering,
}

#[derive(Default)]
pub struct Session {
    serial: Id,
    phase: Phase,
    down: Option<Instant>,
}

impl Session {
    pub fn current(&self) -> Option<Id> {
        (self.phase != Phase::Idle).then_some(self.serial)
    }

    pub fn press(&mut self, now: Instant) -> Option<Effect> {
        if self.down.is_some() {
            return None; // key repeat
        }
        if !matches!(self.phase, Phase::Idle | Phase::Drawing) {
            return None;
        }
        self.down = Some(now);
        match self.phase {
            Phase::Idle => {
                self.serial += 1;
                self.phase = Phase::Pressed;
                Some(Effect::Start(self.serial))
            }
            Phase::Drawing => self.finish(self.serial),
            _ => None,
        }
    }

    pub fn binding_changed(&mut self) {
        self.down = None;
    }

    pub fn release(&mut self, now: Instant) -> Option<Effect> {
        let start = self.down.take()?;
        if self.phase != Phase::Pressed {
            return None;
        }
        if now.saturating_duration_since(start) < HOLD {
            self.phase = Phase::Drawing;
            Some(Effect::Draw(self.serial))
        } else {
            self.finish(self.serial)
        }
    }

    /// Start Draw Mode from the tray without fabricating a key down.
    pub fn draw(&mut self) -> Option<Id> {
        if self.phase != Phase::Idle || self.down.is_some() {
            return None;
        }
        self.serial += 1;
        self.phase = Phase::Drawing;
        Some(self.serial)
    }

    pub fn drawing(&self) -> bool {
        self.phase == Phase::Drawing
    }

    pub fn finishing(&self, id: Id) -> bool {
        self.serial == id && self.phase == Phase::Finishing
    }

    pub fn finish(&mut self, id: Id) -> Option<Effect> {
        if self.serial != id || !matches!(self.phase, Phase::Drawing | Phase::Pressed) {
            return None;
        }
        self.phase = Phase::Finishing;
        Some(Effect::Finish(id))
    }

    /// Claim a completed image once, after the renderer has sealed its final stroke.
    pub fn claim(&mut self, id: Id) -> bool {
        if !self.finishing(id) {
            return false;
        }
        self.phase = Phase::Delivering;
        true
    }

    pub fn latest_completed(&self, id: Id) -> bool {
        self.phase == Phase::Idle && self.serial == id
    }

    pub fn retry(&mut self, id: Id) {
        if self.serial == id && self.phase == Phase::Delivering {
            self.phase = Phase::Drawing;
        }
    }

    pub fn complete(&mut self, id: Id) -> bool {
        if self.serial != id || self.phase != Phase::Delivering {
            return false;
        }
        self.phase = Phase::Idle;
        true
    }

    pub fn cancel(&mut self, id: Id) -> bool {
        if self.current() != Some(id) || self.phase == Phase::Delivering {
            return false;
        }
        self.phase = Phase::Idle;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Effect::*;

    #[test]
    fn a_tap_toggles_and_another_press_finishes_once() {
        let mut s = Session::default();
        let now = Instant::now();
        assert_eq!(s.press(now), Some(Start(1)));
        assert_eq!(s.press(now), None);
        assert_eq!(s.release(now + HOLD / 2), Some(Draw(1)));
        assert!(s.drawing());
        assert_eq!(s.release(now + HOLD), None);
        assert_eq!(s.press(now + HOLD * 2), Some(Finish(1)));
        assert_eq!(s.press(now + HOLD * 2), None);
        assert_eq!(s.release(now + HOLD * 3), None);
        assert!(s.claim(1));
        assert!(!s.claim(1));
        assert!(!s.cancel(1));
        assert!(s.complete(1));
        assert_eq!(s.current(), None);
    }

    #[test]
    fn hold_starts_immediately_and_release_seals_once() {
        let mut s = Session::default();
        let now = Instant::now();
        assert_eq!(s.press(now), Some(Start(1)));
        assert!(!s.claim(1));
        assert_eq!(s.press(now + HOLD * 3), None);
        assert_eq!(s.release(now + HOLD * 4), Some(Finish(1)));
        assert_eq!(s.release(now + HOLD * 4), None);
        assert_eq!(s.finish(1), None);
        assert!(s.claim(1));
        assert!(s.complete(1));
    }

    #[test]
    fn cancel_while_held_ignores_repeats_until_release() {
        let mut s = Session::default();
        let now = Instant::now();
        s.press(now);
        assert!(s.cancel(1));
        assert_eq!(s.press(now), None);
        assert_eq!(s.release(now + HOLD), None);
        assert!(!s.claim(1));
        assert_eq!(s.press(now + HOLD), Some(Start(2)));
    }

    #[test]
    fn empty_or_cancelled_export_and_stale_events_cannot_commit() {
        let mut s = Session::default();
        let now = Instant::now();
        s.press(now);
        assert_eq!(s.release(now + HOLD), Some(Finish(1)));
        assert!(s.cancel(1)); // empty
        assert_eq!(s.draw(), Some(2));
        assert_eq!(s.finish(1), None);
        assert!(!s.cancel(1));
        assert_eq!(s.finish(2), Some(Finish(2)));
        assert!(!s.claim(1));
        assert!(s.cancel(2)); // Escape while waiting for pixels
        assert!(!s.claim(2));
        assert_eq!(s.current(), None);
    }

    #[test]
    fn ignored_press_during_export_cannot_latch_the_next_gesture() {
        let mut session = Session::default();
        let now = Instant::now();
        assert_eq!(session.draw(), Some(1));
        assert_eq!(session.finish(1), Some(Finish(1)));
        assert_eq!(session.press(now), None);
        assert!(session.claim(1));
        assert_eq!(session.press(now), None);
        assert!(session.complete(1));
        assert_eq!(session.press(now), Some(Start(2)));
        session.cancel(2);
        session.binding_changed();
        assert_eq!(session.draw(), Some(3));
        assert!(!session.latest_completed(1));
    }

    #[test]
    fn failed_copy_preserves_a_retryable_session() {
        let mut session = Session::default();
        let id = session.draw().unwrap();
        session.finish(id);
        assert!(session.claim(id));
        session.retry(id);
        assert!(session.drawing());
        assert!(!session.claim(id));
        assert_eq!(session.finish(id), Some(Finish(id)));
        assert!(session.claim(id));
        assert!(session.complete(id));
    }

    #[test]
    fn previous_delivery_cannot_clear_another_session() {
        let mut s = Session::default();
        s.draw();
        s.finish(1);
        assert!(s.claim(1));
        assert!(s.complete(1));
        assert_eq!(s.draw(), Some(2));
        assert!(s.draw().is_none());
        s.finish(2);
        assert!(s.claim(2));
        assert!(!s.complete(1));
        assert_eq!(s.current(), Some(2));
    }
}
