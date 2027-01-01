// One shell frame per UI thread. The native owner-data control requests names
// synchronously. Share the current snapshot instead of retaining UI pointers.
use super::{folder_items::RowMove, icon_grid::Icons};
use super::{wide, CreateWindowExW, SendMessageW, H};
use std::collections::HashSet;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    ptr::null,
    rc::Rc,
};

type Snapshot = Rc<Vec<PathBuf>>;
thread_local! {
    static ROWS:RefCell<Snapshot>=RefCell::default();
}
// Only the frame and its name callback may own this snapshot. Release
// the callback's reference for the edit and restore it before any Win32
// call can synchronously request text or perform type-ahead.
fn move_report_row(rows: &mut Snapshot, plan: &RowMove, new: &Path) -> bool {
    ROWS.with(|slot| {
        let Ok(mut published) = slot.try_borrow_mut() else {
            return false;
        };
        if !Rc::ptr_eq(&published, rows) || Rc::strong_count(rows) != 2 {
            return false;
        }
        *published = Rc::default();
        let changed = Rc::get_mut(rows).is_some_and(|items| {
            plan.apply(items, new);
            true
        });
        *published = rows.clone();
        changed
    })
}

const LIMIT: usize = 1024;
const LVN_GETDISPINFOW: i32 = -177;
const LVN_ODFINDITEMW: i32 = -179;
const LVM_SETITEMCOUNT: u32 = 0x102f;
const LVM_SETITEMSTATE: u32 = 0x102b;
const LVM_ENSUREVISIBLE: u32 = 0x1013;
type Proc = extern "system" fn(H, u32, usize, H, usize, usize) -> H;
#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControlsEx(init: *const u32) -> i32;
    fn SetWindowSubclass(h: H, proc: Proc, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(h: H, proc: Proc, id: usize) -> i32;
    fn DefSubclassProc(h: H, m: u32, w: usize, l: H) -> H;
}
#[link(name = "user32")]
extern "system" {
    fn ShowWindow(h: H, cmd: i32) -> i32;
    fn DestroyWindow(h: H) -> i32;
}

#[repr(C)]
struct Header {
    from: H,
    id: usize,
    code: i32,
}
#[repr(C)]
struct Item {
    mask: u32,
    index: i32,
    sub: i32,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    capacity: i32,
    image: i32,
    param: H,
    indent: i32,
    group: i32,
    columns: u32,
    indices: *mut u32,
    formats: *mut i32,
    group_index: i32,
}
#[repr(C)]
struct Display {
    header: Header,
    item: Item,
}
#[repr(C)]
struct Column {
    mask: u32,
    format: i32,
    width: i32,
    text: *const u16,
    capacity: i32,
    sub: i32,
    image: i32,
    order: i32,
    min: i32,
    preferred: i32,
    ideal: i32,
}
#[repr(C)]
struct FindInfo {
    flags: u32,
    text: *const u16,
    param: H,
    x: i32,
    y: i32,
    key: u32,
}
#[repr(C)]
struct Find {
    header: Header,
    start: i32,
    info: FindInfo,
}

fn copy_name(name: &std::ffi::OsStr, out: &mut [u16]) {
    use std::os::windows::ffi::OsStrExt;
    if out.is_empty() {
        return;
    }
    let mut n = 0;
    for unit in name.encode_wide().take(out.len() - 1) {
        out[n] = unit;
        n += 1;
    }
    if n > 0 && (0xd800..=0xdbff).contains(&out[n - 1]) {
        n -= 1;
    }
    out[n] = 0;
}

fn find(rows: &[PathBuf], start: usize, query: &str) -> H {
    let prefix = query.to_lowercase();
    let split = start.min(rows.len());
    (split..rows.len())
        .chain(0..split)
        .find(|&i| {
            rows[i]
                .file_name()
                .is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with(&prefix))
        })
        .map_or(-1, |i| i as H)
}

extern "system" fn notify(h: H, msg: u32, w: usize, l: H, id: usize, view: usize) -> H {
    unsafe {
        if msg == 0x4e && l != 0 && (*(l as *const Header)).from == view as H {
            // WM_NOTIFY storage and text buffers belong to the calling control.
            match (*(l as *const Header)).code {
                LVN_GETDISPINFOW => {
                    let item = &mut (*(l as *mut Display)).item;
                    if item.mask & 1 != 0 && !item.text.is_null() && item.capacity > 0 {
                        let out = std::slice::from_raw_parts_mut(item.text, item.capacity as usize);
                        out[0] = 0;
                        ROWS.with(|rows| {
                            if let Some(name) = rows
                                .borrow()
                                .get(item.index as usize)
                                .and_then(|p| p.file_name())
                            {
                                copy_name(name, out);
                            }
                        });
                    }
                    return 0;
                }
                LVN_ODFINDITEMW => {
                    let f = &*(l as *const Find);
                    if f.info.flags & 2 == 0 || f.info.text.is_null() {
                        return -1;
                    }
                    let mut n = 0;
                    while n < 32767 && *f.info.text.add(n) != 0 {
                        n += 1;
                    }
                    let query =
                        String::from_utf16_lossy(std::slice::from_raw_parts(f.info.text, n));
                    return ROWS.with(|rows| find(&rows.borrow(), f.start.max(0) as usize, &query));
                }
                _ => {}
            }
        }
        if msg == 0x82 {
            RemoveWindowSubclass(h, notify, id);
            ROWS.with(|rows| rows.take());
        }
        DefSubclassProc(h, msg, w, l)
    }
}

unsafe fn create(frame: H) -> H {
    if InitCommonControlsEx([8, 1].as_ptr()) == 0 {
        return 0;
    }
    // LVS_REPORT | LVS_OWNERDATA | LVS_NOCOLUMNHEADER | LVS_SHOWSELALWAYS
    let h = CreateWindowExW(
        0,
        wide("SysListView32").as_ptr(),
        wide("Files").as_ptr(),
        0x40815009,
        12,
        96,
        820,
        386,
        frame,
        13,
        0,
        null(),
    );
    if h == 0 {
        return 0;
    }
    super::appearance::apply_list(h);
    SendMessageW(h, 0x2005, 1, 0); // CCM_SETUNICODEFORMAT
    SendMessageW(h, 0x1036, 0x20, 0x20); // full-row selection
    let name = wide("Name");
    let col = Column {
        mask: 6,
        format: 0,
        width: 790,
        text: name.as_ptr(),
        capacity: 0,
        sub: 0,
        image: 0,
        order: 0,
        min: 0,
        preferred: 0,
        ideal: 0,
    };
    if SendMessageW(h, 0x1061, 0, &col as *const _ as H) < 0
        || SetWindowSubclass(frame, notify, 2, h as usize) == 0
    {
        DestroyWindow(h);
        return 0;
    }
    h
}

unsafe fn create_grid(frame: H, icons: &Icons) -> H {
    if InitCommonControlsEx([8, 1].as_ptr()) == 0 {
        return 0;
    }
    // LVS_ICON | LVS_AUTOARRANGE | LVS_SHOWSELALWAYS |
    // LVS_SHAREIMAGELISTS. View owns the image list.
    let h = CreateWindowExW(
        0,
        wide("SysListView32").as_ptr(),
        wide("Desktop").as_ptr(),
        0x40810148,
        12,
        96,
        820,
        386,
        frame,
        14,
        0,
        null(),
    );
    if h != 0 {
        super::appearance::apply_list(h);
        SendMessageW(h, 0x1003, 0, icons.list);
    }
    h
}
unsafe fn insert_icon(h: H, icons: &Icons, path: &Path, folder: bool, i: usize) -> H {
    let mut label = wide(path.file_name().unwrap_or_default());
    let item = Item {
        mask: 3,
        index: i as i32,
        text: label.as_mut_ptr(),
        image: icons.index(path, folder),
        ..std::mem::zeroed()
    };
    SendMessageW(h, 0x104d, 0, &item as *const _ as H)
}

unsafe fn populate_grid(
    h: H,
    icons: &Icons,
    rows: &[PathBuf],
    folders: &HashSet<PathBuf>,
    selection: Option<usize>,
) -> bool {
    SendMessageW(h, 0xb, 0, 0);
    SendMessageW(h, 0x1009, 0, 0);
    let mut ok = true;
    for (i, path) in rows.iter().enumerate() {
        if insert_icon(h, icons, path, folders.contains(path), i) != i as H {
            ok = false;
            break;
        }
    }
    SendMessageW(h, 0x1016, 0, 0);
    if let Some(i) = selection {
        let state = Item {
            state: 3,
            state_mask: 3,
            ..std::mem::zeroed()
        };
        SendMessageW(h, LVM_SETITEMSTATE, i, &state as *const _ as H);
        SendMessageW(h, LVM_ENSUREVISIBLE, i, 0);
    }
    SendMessageW(h, 0xb, 1, 0);
    ok
}

pub struct View {
    grid: H,
    icons: Option<Icons>,
    icon_size: i32,
    showing_grid: bool,
    pub handle: H,
    pub active: bool,
}
impl View {
    pub fn new() -> Self {
        Self {
            grid: 0,
            icons: None,
            icon_size: 32,
            showing_grid: false,
            handle: 0,
            active: false,
        }
    }
    pub unsafe fn scale_icons(&mut self, size: i32) {
        self.icon_size = size;
        if self.icons.as_ref().is_some_and(|icons| icons.size != size) {
            // Keep the old list attached if allocation fails. Indices are stable.
            if let Some(next) = Icons::load(size) {
                if self.grid != 0 {
                    SendMessageW(self.grid, 0x1003, 0, next.list);
                }
                self.icons = Some(next);
            }
        }
    }
    // Return the control which should receive keyboard input and repaint.
    pub unsafe fn set(
        &mut self,
        frame: H,
        plain: H,
        rows: &Snapshot,
        selection: Option<usize>,
        anchor: Option<usize>,
        folders: Option<&HashSet<PathBuf>>,
    ) -> H {
        let was = self.active && !self.showing_grid;
        self.active = false;
        if let Some(folders) = folders {
            if self.icons.is_none() {
                self.icons = Icons::load(self.icon_size);
            }
            if let Some(icons) = &self.icons {
                if self.grid == 0 {
                    self.grid = create_grid(frame, icons);
                }
                if self.grid != 0 && populate_grid(self.grid, icons, rows, folders, selection) {
                    if was {
                        ShowWindow(self.handle, 0);
                        SendMessageW(self.handle, LVM_SETITEMCOUNT, 0, 0);
                        ROWS.with(|slot| slot.take());
                    }
                    ShowWindow(plain, 0);
                    ShowWindow(self.grid, 5);
                    self.showing_grid = true;
                    self.active = true;
                    return self.grid;
                }
            }
        }
        if self.grid != 0 {
            ShowWindow(self.grid, 0);
            SendMessageW(self.grid, 0x1009, 0, 0);
            if self.showing_grid {
                ShowWindow(plain, 5);
            }
            self.showing_grid = false;
        }
        if !cfg!(eager_rows) && (LIMIT..=100_000_000).contains(&rows.len()) {
            if self.handle == 0 {
                self.handle = create(frame);
            }
            let h = self.handle;
            if h != 0 {
                SendMessageW(h, 0xb, 0, 0);
                let clear = Item {
                    state_mask: 3,
                    ..std::mem::zeroed()
                };
                SendMessageW(h, LVM_SETITEMSTATE, usize::MAX, &clear as *const _ as H);
                ROWS.with(|slot| slot.replace(rows.clone()));
                if SendMessageW(h, LVM_SETITEMCOUNT, rows.len(), 0) != 0 {
                    if let Some(i) = selection {
                        let selected = Item {
                            state: 3,
                            state_mask: 3,
                            ..std::mem::zeroed()
                        };
                        SendMessageW(h, LVM_SETITEMSTATE, i, &selected as *const _ as H);
                    }
                    SendMessageW(h, LVM_ENSUREVISIBLE, selection.unwrap_or(0), 0);
                    if let Some(i) = anchor {
                        let mut rect = [0i32; 4];
                        if SendMessageW(h, 0x100e, i, rect.as_mut_ptr() as H) != 0 {
                            SendMessageW(h, 0x1014, 0, rect[1] as H);
                        }
                    }
                    ShowWindow(plain, 0);
                    self.active = true;
                    SendMessageW(h, 0xb, 1, 0);
                    ShowWindow(h, 5);
                    return h;
                }
                SendMessageW(h, 0xb, 1, 0);
                ShowWindow(h, 0);
                ROWS.with(|slot| slot.take());
            }
        }
        if was {
            ShowWindow(self.handle, 0);
            SendMessageW(self.handle, LVM_SETITEMCOUNT, 0, 0);
            ROWS.with(|slot| slot.take());
            ShowWindow(plain, 5);
        }
        plain
    }
    unsafe fn rename_report(
        &self,
        list: H,
        rows: &mut Snapshot,
        plan: &RowMove,
        new: &Path,
    ) -> bool {
        if list != self.handle
            || SendMessageW(list, 0x1004, 0, 0) != rows.len() as H
            || !move_report_row(rows, plan, new)
        {
            return false;
        }
        SendMessageW(list, 0xb, 0, 0);
        self.finish_move(list, plan.selected, rows.len())
    }

    unsafe fn rename_icon(
        &self,
        list: H,
        rows: &mut Snapshot,
        folders: &mut HashSet<PathBuf>,
        folder: &Path,
        old: &Path,
        new: &Path,
    ) -> bool {
        if list != self.grid || SendMessageW(list, 0x1004, 0, 0) != rows.len() as H {
            return false;
        }
        let (Some(icons), Some(rows)) = (&self.icons, Rc::get_mut(rows)) else {
            return false;
        };
        let Some(plan) = super::folder_items::grid_move(rows, folder, old, new) else {
            return false;
        };
        SendMessageW(list, 0xb, 0, 0);
        let inserted = insert_icon(list, icons, new, folders.contains(old), plan.insert);
        // Insert before deleting so we can roll back a failed native edit.
        if inserted != plan.insert as H || SendMessageW(list, 0x1008, plan.remove, 0) == 0 {
            if inserted >= 0 {
                SendMessageW(list, 0x1008, inserted as usize, 0);
            }
            SendMessageW(list, 0xb, 1, 0);
            return false;
        }
        plan.apply(rows, new);
        if folders.remove(old) {
            folders.insert(new.to_owned());
        }
        SendMessageW(list, 0x1016, 0, 0); // LVM_ARRANGE
        self.finish_move(list, plan.selected, rows.len())
    }

    // Restore selection, focus, Shift anchor and viewport before painting.
    unsafe fn finish_move(&self, list: H, selected: usize, len: usize) -> bool {
        let mut state = Item {
            state_mask: 3,
            ..std::mem::zeroed()
        };
        SendMessageW(list, LVM_SETITEMSTATE, usize::MAX, &state as *const _ as H);
        state.state = 3;
        SendMessageW(list, LVM_SETITEMSTATE, selected, &state as *const _ as H);
        self.restore(list, &[selected], len);
        SendMessageW(list, LVM_ENSUREVISIBLE, selected, 0);
        SendMessageW(list, 0xb, 1, 0);
        super::InvalidateRect(list, null(), 1);
        super::UpdateWindow(list);
        self.count(list) == 1
            && self.selected(list, true) == selected
            && SendMessageW(list, 0x100c, usize::MAX, 1) == selected as H
            && SendMessageW(list, 0x1042, 0, 0) == selected as H
    }

    pub unsafe fn rename_row(
        &self,
        list: H,
        rows: &mut Snapshot,
        folders: &mut HashSet<PathBuf>,
        folder: &Path,
        old: &Path,
        new: &Path,
    ) -> bool {
        if self.showing_grid {
            return self.rename_icon(list, rows, folders, folder, old, new);
        }
        if super::folder_items::desktop(folder).is_some() {
            return false;
        }
        let Some(plan) = super::folder_items::rename_row(rows, folder, old, new) else {
            return false;
        };
        if self.active {
            return self.rename_report(list, rows, &plan, new);
        }
        let Some(rows) = Rc::get_mut(rows) else {
            return false;
        };
        let Some(name) = new.file_name() else {
            return false;
        };
        if SendMessageW(list, 0x18b, 0, 0) != rows.len() as H {
            return false;
        }
        const LB_INSERTSTRING: u32 = 0x181;
        const LB_DELETESTRING: u32 = 0x182;
        SendMessageW(list, 0xb, 0, 0);
        let index = if plan.insert == rows.len() {
            usize::MAX
        } else {
            plan.insert
        };
        let inserted = SendMessageW(list, LB_INSERTSTRING, index, wide(name).as_ptr() as H);
        let changed = inserted == plan.insert as H
            && SendMessageW(list, LB_DELETESTRING, plan.remove, 0) >= 0;
        if changed {
            plan.apply(rows, new);
            self.mark_all(list, false);
            self.restore(list, &[plan.selected], rows.len());
        } else if inserted >= 0 {
            SendMessageW(list, LB_DELETESTRING, inserted as usize, 0);
        }
        SendMessageW(list, 0xb, 1, 0);
        super::InvalidateRect(list, null(), 1);
        super::UpdateWindow(list);
        changed && self.count(list) == 1 && self.selected(list, true) == plan.selected
    }

    // A double-click on empty space must never launch a retained selection.
    pub unsafe fn hit_selected(&self, list: H, point: usize, index: usize) -> bool {
        if !self.showing_grid {
            return true;
        }
        self.icon_at(list, point) == Some(index)
    }

    pub unsafe fn icon_at(&self, list: H, point: usize) -> Option<usize> {
        if !self.showing_grid || list != self.grid {
            return None;
        }
        // LVHITTESTINFO starts with a signed client POINT followed by flags.
        let mut hit = [point as i16 as i32, (point >> 16) as i16 as i32, 0, 0, 0, 0];
        let row = SendMessageW(list, 0x1012, 0, hit.as_mut_ptr() as H);
        (row >= 0 && hit[2] & 6 != 0).then_some(row as usize)
    }

    pub unsafe fn select_icon(&self, list: H, index: usize) {
        self.mark_all(list, false);
        let state = Item {
            state: 3,
            state_mask: 3,
            ..std::mem::zeroed()
        };
        SendMessageW(list, LVM_SETITEMSTATE, index, &state as *const _ as H);
        SendMessageW(list, 0x1043, 0, index as H);
    }

    pub unsafe fn drop_highlight(&self, list: H, index: usize, on: bool) {
        let state = Item {
            state: if on { 8 } else { 0 },
            state_mask: 8,
            ..std::mem::zeroed()
        };
        SendMessageW(list, LVM_SETITEMSTATE, index, &state as *const _ as H);
    }
    // Folder controls only. Commands and running windows remain single-select.
    pub unsafe fn count(&self, list: H) -> usize {
        let message = if self.active { 0x1032 } else { 0x190 }; // LVM_GETSELECTEDCOUNT / LB_GETSELCOUNT
        SendMessageW(list, message, 0, 0).max(0) as usize
    }

    pub unsafe fn indices(&self, list: H, len: usize) -> Vec<usize> {
        let count = self.count(list).min(len);
        if count == 0 {
            return vec![];
        }
        let mut rows: Vec<usize> = if count == len {
            (0..len).collect()
        } else if self.active {
            let mut rows = Vec::with_capacity(count);
            let mut last = usize::MAX;
            for _ in 0..count {
                let next = SendMessageW(list, 0x100c, last, 2) as usize;
                if next >= len {
                    break;
                }
                rows.push(next);
                last = next;
            }
            rows
        } else {
            let mut indices = vec![0i32; count];
            let copied = SendMessageW(list, 0x191, count, indices.as_mut_ptr() as H);
            indices
                .into_iter()
                .take(copied.max(0) as usize)
                .map(|i| i as usize)
                .collect()
        };
        let focus = if self.active {
            SendMessageW(list, 0x100c, usize::MAX, 1)
        } else {
            SendMessageW(list, 0x19f, 0, 0)
        };
        if let Ok(i) = rows.binary_search(&(focus as usize)) {
            rows.swap(0, i);
        }
        rows
    }

    // Both controls accept -1 for all items. Change only the selected bit.
    unsafe fn mark(&self, list: H, row: usize, on: bool) {
        if self.active {
            let item = Item {
                state_mask: 2,
                state: if on { 2 } else { 0 },
                ..std::mem::zeroed()
            };
            SendMessageW(list, LVM_SETITEMSTATE, row, &item as *const _ as H);
        } else {
            SendMessageW(list, 0x185, on as usize, row as H);
        }
    }
    pub unsafe fn mark_all(&self, list: H, on: bool) {
        self.mark(list, usize::MAX, on);
    }
    // Update the control's selection and caret without activating its frame.
    pub unsafe fn reveal(&self, list: H, rows: &[usize], len: usize) {
        let Some(&first) = rows.first() else { return };
        if self.active {
            self.select_icon(list, first);
            self.restore(list, rows, len);
            SendMessageW(list, LVM_ENSUREVISIBLE, first, 0);
            return;
        }
        // LB_SETSEL can move the caret as it marks noncontiguous rows.
        // Establish the final caret and viewport after the last selection.
        self.mark_all(list, false);
        for &i in rows {
            self.mark(list, i, true);
        }
        SendMessageW(list, 0x19e, first, 0); // LB_SETCARETINDEX
        SendMessageW(list, 0x19c, first, 0); // LB_SETANCHORINDEX
        #[link(name = "user32")]
        extern "system" {
            fn GetClientRect(hwnd: H, rect: *mut i32) -> i32;
        }
        let mut client = [0; 4];
        let mut row = [0i32; 4];
        if GetClientRect(list, client.as_mut_ptr()) != 0
            && SendMessageW(list, 0x198, first, row.as_mut_ptr() as H) != -1
            && (row[1] < client[1] || row[3] > client[3])
        {
            SendMessageW(list, 0x197, first, 0); // LB_SETTOPINDEX
        }
    }

    pub unsafe fn restore(&self, list: H, rows: &[usize], len: usize) {
        let Some((&first, rest)) = rows.split_first() else {
            return;
        };
        // The report and grid already set their primary item during population.
        if self.active {
            SendMessageW(list, 0x1043, 0, first as H); // LVM_SETSELECTIONMARK
        } else {
            self.mark(list, first, true);
            SendMessageW(list, 0x19e, first, 0); // LB_SETCARETINDEX
            SendMessageW(list, 0x19c, first, 0); // LB_SETANCHORINDEX
        }
        if rows.len() == len && !rest.is_empty() {
            self.mark_all(list, true);
        } else {
            for &i in rest {
                self.mark(list, i, true);
            }
        }
    }

    pub unsafe fn selected(&self, list: H, folder: bool) -> usize {
        if self.active {
            SendMessageW(list, 0x100c, usize::MAX, 2) as usize
        } else if folder {
            let mut row = -1i32;
            SendMessageW(list, 0x191, 1, &mut row as *mut _ as H);
            row as usize
        } else {
            SendMessageW(list, 0x188, 0, 0) as usize
        }
    }
    pub unsafe fn top(&self, list: H) -> usize {
        if self.showing_grid {
            return usize::MAX;
        }
        SendMessageW(list, if self.active { 0x1027 } else { 0x18e }, 0, 0) as usize
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn published_rows_follow_edits_and_reject_stale_owners() {
        let root = Path::new("folder");
        let old = root.join("Alpha");
        let new = root.join("Zulu");
        let mut rows = Rc::new(vec![old.clone(), root.join("Beta")]);
        let plan = crate::folder_items::rename_row(&rows, root, &old, &new).unwrap();
        ROWS.with(|slot| {
            slot.replace(Rc::new((*rows).clone()));
            assert!(!move_report_row(&mut rows, &plan, &new));
            slot.replace(rows.clone());
            let other = rows.clone();
            assert!(!move_report_row(&mut rows, &plan, &new));
            drop(other);
            let reader = slot.borrow();
            assert!(!move_report_row(&mut rows, &plan, &new));
            assert_eq!(reader[0], old);
            drop(reader);
            assert!(move_report_row(&mut rows, &plan, &new));
            assert!(Rc::ptr_eq(&rows, &slot.borrow()));
            assert_eq!(find(&slot.borrow(), 0, "zul"), 1);
            assert_eq!(find(&slot.borrow(), 0, "alpha"), -1);
            slot.take();
        });
    }

    #[test]
    fn bounded_utf16_labels() {
        let mut buf = [9; 5];
        copy_name("東京🚀".as_ref(), &mut buf);
        assert_eq!(String::from_utf16(&buf[..4]).unwrap(), "東京🚀");
        assert_eq!(buf[4], 0);
        copy_name("東京🚀".as_ref(), &mut buf[..4]);
        assert_eq!(buf[2], 0);
        copy_name("x".as_ref(), &mut buf[..1]);
        assert_eq!(buf[0], 0);
    }
    #[test]
    fn type_ahead_wraps_and_skips_unmatched_names() {
        let rows = vec!["d/Alpha".into(), "d/Beta".into(), "d/alpha2".into()];
        assert_eq!(find(&rows, 1, "ALP"), 2);
        assert_eq!(find(&rows, 3, "a"), 0);
        assert_eq!(find(&rows, 0, "no"), -1);
    }
}
