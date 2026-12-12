//! The OS and webview are asynchronous. Only the active generation can finish.
pub type Id = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Start(Id),
    Finish(Id),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Drawing,
    Finishing,
    Delivering,
}

#[derive(Default)]
pub struct Session {
    serial: Id,
    attempt: u64,
    phase: Phase,
    down: bool,
}

impl Session {
    pub fn current(&self) -> Option<Id> {
        (self.phase != Phase::Idle).then_some(self.serial)
    }

    /// Only a fresh press toggles the canvas. Key-up never exports a sketch.
    pub fn press(&mut self) -> Option<Effect> {
        if self.down {
            return None;
        }
        let next = match self.phase {
            Phase::Idle => self.draw().map(Effect::Start),
            Phase::Drawing => self.finish(self.serial),
            Phase::Finishing | Phase::Delivering => None,
        };
        self.down = next.is_some();
        next
    }

    pub fn release(&mut self) {
        self.down = false;
    }

    /// Start Draw Mode from the tray without fabricating a key down.
    pub fn draw(&mut self) -> Option<Id> {
        if self.phase != Phase::Idle || self.down {
            return None;
        }
        self.serial += 1;
        self.phase = Phase::Drawing;
        Some(self.serial)
    }

    pub fn drawing(&self) -> bool {
        self.phase == Phase::Drawing
    }

    fn finishing(&self, id: Id) -> bool {
        self.serial == id && self.phase == Phase::Finishing
    }

    pub fn export_attempt(&self, id: Id) -> Option<u64> {
        self.finishing(id).then_some(self.attempt)
    }

    pub fn retry_export(&mut self, id: Id) -> bool {
        if self.finishing(id) {
            self.phase = Phase::Drawing;
        }
        self.serial == id && self.drawing()
    }

    pub fn finish(&mut self, id: Id) -> Option<Effect> {
        if self.serial != id || self.phase != Phase::Drawing {
            return None;
        }
        self.attempt = self.attempt.wrapping_add(1);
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
    fn each_press_toggles_once_and_repeat_never_finishes() {
        let mut s = Session::default();
        assert_eq!(s.press(), Some(Start(1)));
        assert!(s.drawing());
        for _ in 0..100 {
            assert_eq!(s.press(), None);
        }
        s.release();
        s.release();
        assert!(s.drawing());
        assert!(!s.claim(1));
        assert_eq!(s.press(), Some(Finish(1)));
        assert_eq!(s.press(), None);
        assert!(s.claim(1));
        assert!(!s.claim(1));
        assert!(!s.cancel(1));
        assert!(s.complete(1));
        assert_eq!(s.press(), None);
        s.release();
        assert_eq!(s.press(), Some(Start(2)));
    }

    #[test]
    fn tray_and_shortcut_share_the_same_canvas() {
        let mut s = Session::default();
        assert_eq!(s.draw(), Some(1));
        assert!(s.drawing());
        assert_eq!(s.press(), Some(Finish(1)));
        assert_eq!(s.finish(1), None);
        s.release();
        assert!(s.claim(1));
        assert!(s.complete(1));
        assert_eq!(s.current(), None);
    }

    #[test]
    fn cancel_while_held_ignores_repeats_until_release() {
        let mut s = Session::default();
        s.press();
        assert!(s.cancel(1));
        assert_eq!(s.press(), None);
        s.release();
        assert!(!s.claim(1));
        assert_eq!(s.press(), Some(Start(2)));
    }

    #[test]
    fn empty_or_cancelled_export_and_stale_events_cannot_commit() {
        let mut s = Session::default();
        s.press();
        s.release();
        assert_eq!(s.press(), Some(Finish(1)));
        s.release();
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
        assert_eq!(session.draw(), Some(1));
        assert_eq!(session.finish(1), Some(Finish(1)));
        assert_eq!(session.press(), None);
        assert!(session.claim(1));
        assert_eq!(session.press(), None);
        assert!(session.complete(1));
        assert_eq!(session.press(), Some(Start(2)));
        session.cancel(2);
        session.release();
        assert_eq!(session.draw(), Some(3));
        assert!(!session.latest_completed(1));
    }

    #[test]
    fn failed_encode_is_retryable_and_invalidates_its_timeout() {
        let mut s = Session::default();
        let id = s.draw().unwrap();
        s.finish(id);
        let first = s.export_attempt(id).unwrap();
        assert!(!s.retry_export(id + 1));
        assert!(s.retry_export(id));
        assert!(s.drawing());
        assert!(s.export_attempt(id).is_none());
        assert_eq!(s.press(), Some(Finish(id)));
        assert_ne!(s.export_attempt(id), Some(first));
        assert!(s.claim(id));
        assert!(!s.retry_export(id));
        assert!(s.complete(id));
        assert!(!s.retry_export(id));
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
