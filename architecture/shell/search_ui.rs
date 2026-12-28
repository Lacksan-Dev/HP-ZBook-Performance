use super::{wide, GetWindowTextW, SendMessageW, H};
use crate::programs::Programs;

pub const CHANGED: u32 = 0x8000 + 42;
pub const EDIT_ID: H = 10;
type Proc = extern "system" fn(H, u32, usize, H, usize, usize) -> H;
#[link(name = "comctl32")]
extern "system" {
    fn SetWindowSubclass(h: H, proc: Proc, id: usize, data: usize) -> i32;
    fn DefSubclassProc(h: H, m: u32, w: usize, l: H) -> H;
    fn RemoveWindowSubclass(h: H, proc: Proc, id: usize) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn PostMessageW(h: H, m: u32, w: usize, l: H) -> i32;
    fn MoveWindow(h: H, x: i32, y: i32, w: i32, height: i32, repaint: i32) -> i32;
    fn ShowWindow(h: H, cmd: i32) -> i32;
}
#[link(name = "imm32")]
extern "system" {
    fn ImmGetContext(h: H) -> H;
    fn ImmGetCompositionStringW(context: H, index: u32, buf: *mut u8, len: u32) -> i32;
    fn ImmReleaseContext(h: H, context: H) -> i32;
}
pub fn composing(edit: H) -> bool {
    unsafe {
        let ctx = ImmGetContext(edit);
        if ctx == 0 {
            return false;
        }
        let active = ImmGetCompositionStringW(ctx, 8, std::ptr::null_mut(), 0) > 0;
        ImmReleaseContext(edit, ctx);
        active
    }
}
// Queue the invalidation. No pointers into the Rust model escape the UI loop.
extern "system" fn notify(h: H, m: u32, w: usize, l: H, id: usize, edit: usize) -> H {
    unsafe {
        if m == 0x111 && l == edit as H && w >> 16 == 0x300 {
            PostMessageW(h, CHANGED, 0, 0);
        }
        if m == 0x82 {
            RemoveWindowSubclass(h, notify, id);
        }
        DefSubclassProc(h, m, w, l)
    }
}
pub fn init(frame: H, edit: H) {
    unsafe {
        assert_ne!(SetWindowSubclass(frame, notify, 1, edit as usize), 0);
        SendMessageW(edit, 0xc5, 256, 0);
        SendMessageW(
            edit,
            0x1501,
            1,
            wide("Search programs by name (Ctrl+F)").as_ptr() as H,
        );
    }
}
pub fn layout(list: H, edit: H, label: H, address: H, search: bool, folder: bool) {
    unsafe {
        ShowWindow(edit, if search { 5 } else { 0 });
        for h in [label, address] {
            ShowWindow(h, if folder { 5 } else { 0 });
        }
        let top = if search || folder { 96 } else { 58 };
        MoveWindow(list, 12, top, 820, 482 - top, 1);
    }
}
pub fn query(edit: H) -> String {
    let mut text = [0u16; 257];
    let len = unsafe { GetWindowTextW(edit, text.as_mut_ptr(), text.len() as i32) };
    String::from_utf16_lossy(&text[..len as usize])
}
pub fn render(list: H, catalog: &Programs, query: &str) {
    render_selected(list, catalog, query, Some(0));
}
pub fn render_selected(list: H, catalog: &Programs, query: &str, selected: Option<usize>) {
    let rows = catalog.matches(query);
    unsafe {
        SendMessageW(list, 0xb, 0, 0);
        SendMessageW(list, 0x184, 0, 0);
        for row in rows {
            assert!(SendMessageW(list, 0x180, 0, wide(&row.label).as_ptr() as H) >= 0);
        }
        if let Some(index) = selected.filter(|&i| i < rows.len()) {
            SendMessageW(list, 0x186, index, 0);
        }
        SendMessageW(list, 0xb, 1, 0);
        #[link(name = "user32")]
        extern "system" {
            fn InvalidateRect(h: H, r: *const u8, erase: i32) -> i32;
        }
        InvalidateRect(list, std::ptr::null(), 1);
    }
}
