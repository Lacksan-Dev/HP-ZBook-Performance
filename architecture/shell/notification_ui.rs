// A modeless native drawer. Leave the folder watcher, query and history alive.
use super::{
    display,
    notifications::{Inbox, Notice},
    wide, EnableWindow, GetFocus, GetKeyState, IsWindowVisible, SendMessageW, SetFocus,
    SetWindowTextW, H,
};

pub const COMMAND: u32 = 0x8000 + 49;
#[link(name = "user32")]
extern "system" {
    fn ShowWindow(h: H, cmd: i32) -> i32;
    fn IsWindowEnabled(h: H) -> i32;
}

pub struct Panel {
    frame: H,
    toggle: H,
    heading: H,
    // Tab order: list, dismiss, clear, close.
    controls: [H; 4],
    previous: H,
    open: bool,
    inbox: Inbox,
}

impl Panel {
    pub fn new(frame: H, mut create: impl FnMut(&str, &str, u32, H) -> H) -> Self {
        let toggle = create("BUTTON", "Alerts (0)", 0x50010000, 25);
        let heading = create("STATIC", "Notifications", 0x40000200, 26);
        let controls = [
            create("LISTBOX", "", 0x40a10101, 27),
            create("BUTTON", "Dismiss", 0x40010000, 28),
            create("BUTTON", "Clear all", 0x40010000, 29),
            create("BUTTON", "Close", 0x40010000, 30),
        ];
        Self {
            frame,
            toggle,
            heading,
            controls,
            previous: 0,
            open: false,
            inbox: Inbox::default(),
        }
    }
    unsafe fn selection(&self) -> Option<usize> {
        usize::try_from(SendMessageW(self.controls[0], 0x188, 0, 0)).ok()
    }
    unsafe fn draw(&mut self, selected: Option<usize>) {
        if self.open {
            self.inbox.read();
        }
        SetWindowTextW(
            self.toggle,
            wide(format!("Alerts ({})", self.inbox.unread())).as_ptr(),
        );
        if !self.open {
            return;
        }
        let [list, dismiss, clear, _] = self.controls;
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
        self.draw(if empty { Some(0) } else { selected });
    }
    unsafe fn toggle(&mut self, fallback: H, dpi: u32) {
        self.open = !self.open;
        if self.open {
            self.previous = GetFocus();
            self.draw(Some(0));
        }
        for h in [self.heading].into_iter().chain(self.controls) {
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
                    let step = if GetKeyState(0x10) < 0 { 3 } else { 1 };
                    for n in 1..=4 {
                        let next = self.controls[(i + n * step) % 4];
                        if IsWindowEnabled(next) != 0 {
                            SetFocus(next);
                            break;
                        }
                    }
                    return true;
                }
                46 if i == 0 => 28,
                13 if i > 0 => 27 + i,
                _ => return false,
            }
        } else {
            return false;
        };
        match command {
            25 => self.toggle(fallback, dpi),
            30 if self.open => self.toggle(fallback, dpi),
            28 | 29 if self.open => {
                if repeat {
                    return true;
                }
                let selected = if command == 29 {
                    self.inbox = Inbox::default();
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
