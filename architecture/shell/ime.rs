// The native edit owns composition and candidate selection. Keep only the
// lifecycle flags, never candidate text or a borrowed input context.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct State {
    composing: bool,
    candidates: u32,
}

const START: u32 = 0x010d; // WM_IME_STARTCOMPOSITION
const END: u32 = 0x010e;
const NOTIFY: u32 = 0x0282;
const OPEN: usize = 5; // IMN_OPENCANDIDATE
const CLOSE: usize = 4; // IMN_CLOSECANDIDATE

impl State {
    fn active(self) -> bool {
        self.composing || self.candidates != 0
    }

    // True only on the final transition back to normal editing.
    fn observe(&mut self, msg: u32, command: usize, mask: u32) -> bool {
        let before = self.active();
        match msg {
            START => self.composing = true,
            END => self.composing = false,
            NOTIFY if command == OPEN => self.candidates |= mask,
            NOTIFY if command == CLOSE => self.candidates &= !mask,
            // Focus loss, language change, control teardown or IME deactivation.
            0x0008 | 0x0051 | 0x0082 => *self = Self::default(),
            0x0281 if command == 0 => *self = Self::default(),
            _ => {}
        }
        before && !self.active()
    }
}

#[cfg(windows)]
pub use native::*;

#[cfg(windows)]
mod native {
    use super::*;
    use crate::{search_ui, PostMessageW, H};
    use std::cell::Cell;

    // One frame per UI thread. Each field has an independent lifecycle even
    // if Windows shares an input context between both edits.
    thread_local! {
        static SEARCH: Cell<State> = Cell::default();
        static ADDRESS: Cell<State> = Cell::default();
    }
    const SEARCH_ID: usize = 1;
    const ADDRESS_ID: usize = 2;

    type Proc = extern "system" fn(H, u32, usize, H, usize, usize) -> H;
    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(h: H, proc: Proc, id: usize, data: usize) -> i32;
        fn DefSubclassProc(h: H, m: u32, w: usize, l: H) -> H;
        fn RemoveWindowSubclass(h: H, proc: Proc, id: usize) -> i32;
    }

    extern "system" fn observe(h: H, msg: u32, w: usize, l: H, id: usize, frame: usize) -> H {
        let field = if id == SEARCH_ID { &SEARCH } else { &ADDRESS };
        let mut state = field.get();
        let finished = state.observe(msg, w, l as u32);
        field.set(state);
        unsafe {
            if msg == 0x0082 {
                RemoveWindowSubclass(h, observe, id);
            }
            // Publish state before entering potentially reentrant native code.
            let result = DefSubclassProc(h, msg, w, l);
            if finished && id == SEARCH_ID && msg != 0x0082 {
                // A final EN_CHANGE may already have arrived during conversion.
                PostMessageW(frame as H, search_ui::CHANGED, 0, 0);
            }
            result
        }
    }

    pub unsafe fn attach(frame: H, search: H, address: H) {
        // If subclass installation fails, ordinary editing and the existing
        // IMM composition-string check remain available for that field.
        SEARCH.set(State::default());
        ADDRESS.set(State::default());
        SetWindowSubclass(search, observe, SEARCH_ID, frame as usize);
        SetWindowSubclass(address, observe, ADDRESS_ID, frame as usize);
    }

    pub fn pending_search() -> bool {
        SEARCH.get().active()
    }

    pub fn owns_key(h: H, search: H, address: H) -> bool {
        if h == search {
            pending_search() || search_ui::composing(h)
        } else if h == address {
            ADDRESS.get().active() || search_ui::composing(h)
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_composition_and_overlapping_candidate_lists_hold_keys() {
        let mut state = State::default();
        assert!(!state.observe(START, 0, 0));
        assert!(state.active());
        assert!(!state.observe(NOTIFY, OPEN, 3));
        assert!(!state.observe(NOTIFY, OPEN, 2));
        assert!(!state.observe(END, 0, 0));
        assert!(!state.observe(NOTIFY, CLOSE, 1));
        assert!(state.active());
        assert!(state.observe(NOTIFY, CLOSE, 2));
        assert!(!state.observe(NOTIFY, CLOSE, 2));
        assert!(!state.active());
    }

    #[test]
    fn candidate_only_input_and_unrelated_notifications() {
        let mut state = State::default();
        state.observe(NOTIFY, OPEN, 0x80000000);
        state.observe(NOTIFY, 3, 1);
        state.observe(NOTIFY, CLOSE, 1);
        assert!(state.active());
        assert!(state.observe(NOTIFY, CLOSE, 0x80000000));
        state.observe(NOTIFY, OPEN, 0);
        assert!(!state.active());
    }

    #[test]
    fn closing_candidates_before_commit_waits_for_composition_end() {
        let mut state = State::default();
        state.observe(START, 0, 0);
        state.observe(NOTIFY, OPEN, 1);
        assert!(!state.observe(NOTIFY, CLOSE, 1));
        assert!(state.observe(END, 0, 0));
        assert!(!state.observe(END, 0, 0));
    }

    #[test]
    fn interrupted_input_releases_only_its_own_field() {
        for msg in [0x0008, 0x0051, 0x0082, 0x0281] {
            let mut search = State::default();
            search.observe(START, 0, 0);
            search.observe(NOTIFY, OPEN, 5);
            let mut address = search;
            assert!(!address.observe(0x0281, 1, 0));
            assert!(address.observe(msg, 0, 0));
            assert_eq!(address, State::default());
            assert!(search.active());
        }
    }
}
