// A modeless native drawer. Leave the folder watcher, query and history alive.
use super::{
    appearance, display,
    notifications::{Inbox, Notice},
    settings::{Change, Settings, Status},
    topology::Session,
    wide, EnableWindow, GetFocus, GetKeyState, IsWindowVisible, SendMessageW, SetFocus,
    SetWindowTextW, H,
};

pub const COMMAND: u32 = 0x8000 + 49;
#[link(name = "user32")]
extern "system" {
    fn ShowWindow(h: H, cmd: i32) -> i32;
    fn IsWindowEnabled(h: H) -> i32;
}

// Control IDs in visual and keyboard traversal order.
const IDS: [usize; 8] = [27, 31, 28, 29, 30, 35, 33, 34];

fn waker(frame: H, session: Option<&Session>) -> impl FnOnce() + Send + 'static {
    let broadcast = session.map(Session::preference_waker);
    move || {
        if let Some(wake) = broadcast {
            wake();
        } else {
            super::topology::wake_frame(frame);
        }
    }
}

pub struct Panel<'a> {
    session: Option<&'a Session>,
    prefs: &'a Settings,
    status: Option<H>,
    last_status: Option<Status>,
    frame: H,
    toggle: H,
    heading: H,
    controls: Vec<H>,
    previous: H,
    open: bool,
    inbox: Inbox,
}

impl<'a> Panel<'a> {
    pub fn new(
        frame: H,
        session: Option<&'a Session>,
        prefs: &'a Settings,
        mut create: impl FnMut(&str, &str, u32, H) -> H,
    ) -> Self {
        let toggle = create("BUTTON", "Alerts (0)", 0x50010000, 25);
        let heading = create("STATIC", "Notifications", 0x40000200, 26);
        let mut controls = vec![
            create("LISTBOX", "", 0x40a10101, 27),
            // BS_CHECKBOX. The model supplies the checked state for both
            // the native click path (including Space) and Enter.
            create("BUTTON", "Do Not Disturb", 0x40010002, 31),
            create("BUTTON", "Dismiss", 0x40010000, 28),
            create("BUTTON", "Clear all", 0x40010000, 29),
            create("BUTTON", "Close", 0x40010000, 30),
            create("BUTTON", "High contrast", 0x40010002, 35),
        ];
        let status = prefs.has_profile().then(|| {
            prefs.on_loaded(waker(frame, session));
            let label = create("STATIC", "", 0x40000200, 32);
            controls.push(create("BUTTON", "Save default", 0x40010000, 33));
            controls.push(create("BUTTON", "Reset alerts", 0x40010000, 34));
            label
        });
        Self {
            session,
            prefs,
            status,
            last_status: None,
            frame,
            toggle,
            heading,
            controls,
            previous: 0,
            open: false,
            inbox: Inbox::default(),
        }
    }
    pub unsafe fn sync(&mut self) {
        appearance::sync(
            self.frame,
            self.prefs
                .contrast
                .load(std::sync::atomic::Ordering::Relaxed),
        );
        let mut refresh = false;
        let track = self.open || matches!(self.last_status, None | Some(Status::Loading));
        if let Some(status) = self.status.filter(|_| track) {
            let state = self.prefs.status();
            if self.last_status != Some(state) {
                refresh = state == Status::Loading || self.last_status == Some(Status::Loading);
                let busy = state.busy();
                // Keep Tab and Escape available if the active button goes away.
                let actions = &self.controls[6..];
                if busy && actions.contains(&GetFocus()) {
                    SetFocus(self.controls[1]);
                }
                for &button in actions {
                    EnableWindow(button, i32::from(!busy));
                }
                SetWindowTextW(status, wide(state.label()).as_ptr());
                self.last_status = Some(state);
            }
        }
        if self.inbox.sync(&self.prefs.quiet) {
            // Leave list selection, keyboard focus and the drawer alone.
            SendMessageW(self.controls[1], 0xf1, usize::from(self.inbox.quiet()), 0);
            refresh = true;
        }
        if refresh {
            self.update_badge();
        }
    }
    unsafe fn selection(&self) -> Option<usize> {
        usize::try_from(SendMessageW(self.controls[0], 0x188, 0, 0)).ok()
    }
    unsafe fn update_badge(&self) {
        // Defer the unread count until we know the default or have live input.
        let label = if self.last_status == Some(Status::Loading) && self.inbox.revision() == 0 {
            "Loading (F9)".to_owned()
        } else if self.inbox.quiet() {
            "Quiet (F9)".to_owned()
        } else {
            format!("Alerts ({})", self.inbox.unread())
        };
        SetWindowTextW(self.toggle, wide(label).as_ptr());
    }
    unsafe fn draw(&mut self, selected: Option<usize>) {
        if self.open {
            self.inbox.read();
        }
        self.update_badge();
        if !self.open {
            return;
        }
        let (list, dismiss, clear) = (self.controls[0], self.controls[2], self.controls[3]);
        SendMessageW(list, 0x184, 0, 0);
        for label in self.inbox.labels() {
            if SendMessageW(list, 0x180, 0, wide(label).as_ptr() as H) < 0 {
                break;
            }
        }
        let count = SendMessageW(list, 0x18b, 0, 0);
        if let Some(i) = selected {
            SendMessageW(list, 0x186, i, 0);
        }
        EnableWindow(dismiss, i32::from(count > 0));
        EnableWindow(clear, i32::from(count > 0));
        let title = if count == 0 {
            "No notifications".to_owned()
        } else {
            format!("Notifications ({count})")
        };
        SetWindowTextW(self.heading, wide(title).as_ptr());
    }
    pub unsafe fn push(&mut self, event: Notice) {
        let empty = self.inbox.is_empty();
        let current = if self.open { self.selection() } else { None };
        let selected = self.inbox.push(event, current);
        if self.open || !self.inbox.quiet() {
            self.draw(if empty { Some(0) } else { selected });
        }
    }
    unsafe fn toggle(&mut self, fallback: H, dpi: u32) {
        self.open = !self.open;
        if self.open {
            self.previous = GetFocus();
            self.sync();
            self.draw(Some(0));
        }
        for h in [self.heading]
            .into_iter()
            .chain(self.status)
            .chain(self.controls.iter().copied())
        {
            ShowWindow(h, if self.open { 5 } else { 0 });
        }
        display::arrange(self.frame, dpi);
        if self.open {
            SetFocus(self.controls[0]);
        } else {
            let target = if self.previous != self.toggle
                && IsWindowVisible(self.previous) != 0
                && IsWindowEnabled(self.previous) != 0
            {
                self.previous
            } else {
                fallback
            };
            SetFocus(target);
        }
    }
    // Route only panel commands. Native list navigation still goes to Windows.
    pub unsafe fn handle(
        &mut self,
        h: H,
        event: u32,
        key: usize,
        repeat: bool,
        fallback: H,
        dpi: u32,
    ) -> bool {
        let keydown = event == 0x100;
        let inside = self.controls.iter().position(|&c| c == h);
        let command = if h == self.frame && event == COMMAND {
            key
        } else if keydown && key == 0x78 && GetKeyState(0x11) >= 0 {
            if repeat {
                return true;
            }
            25 // F9
        } else if keydown && h == self.toggle && key == 13 {
            25
        } else if let Some(i) = inside.filter(|_| self.open && keydown) {
            match key {
                27 => 30,
                9 => {
                    let step = if GetKeyState(0x10) < 0 {
                        self.controls.len() - 1
                    } else {
                        1
                    };
                    for n in 1..=self.controls.len() {
                        let next = self.controls[(i + n * step) % self.controls.len()];
                        if IsWindowEnabled(next) != 0 {
                            SetFocus(next);
                            break;
                        }
                    }
                    return true;
                }
                46 if i == 0 => 28,
                13 if i > 0 => IDS[i],
                _ => return false,
            }
        } else {
            return false;
        };
        match command {
            25 => self.toggle(fallback, dpi),
            30 if self.open => self.toggle(fallback, dpi),
            31 if self.open && !repeat => {
                if self.prefs.quiet.set(!self.inbox.quiet()) {
                    if let Some(session) = self.session {
                        session.preferences_changed();
                    }
                }
                self.sync();
            }
            35 if self.open && !repeat => {
                if let Some(next) = appearance::next_choice() {
                    self.prefs
                        .contrast
                        .store(next, std::sync::atomic::Ordering::Relaxed);
                    if let Some(session) = self.session {
                        session.preferences_changed();
                    }
                    self.sync();
                }
            }
            33 | 34 if self.open && !repeat && self.status.is_some() => {
                let change = if command == 34 {
                    Change::Reset(self.inbox.revision())
                } else {
                    Change::Save(self.inbox.quiet())
                };
                self.prefs.submit(change, waker(self.frame, self.session));
                // Publish pending state or a worker launch failure too.
                if let Some(session) = self.session {
                    session.preferences_changed();
                }
                self.sync();
            }
            28 | 29 if self.open => {
                if repeat {
                    return true;
                }
                let selected = if command == 29 {
                    self.inbox.clear();
                    None
                } else if let Some(i) = self.selection() {
                    self.inbox.dismiss(i)
                } else {
                    return true;
                };
                self.draw(selected);
                SetFocus(self.controls[0]);
            }
            _ => {}
        }
        true
    }
}
