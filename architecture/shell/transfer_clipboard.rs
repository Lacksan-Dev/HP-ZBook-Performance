// Read an owned snapshot of CF_HDROP. Never pass clipboard pointers to the copy engine.
use super::{checked, AtomicBool, Component, Ordering, Path, PathBuf, LIMIT};
use std::collections::HashSet;

const MAX_BYTES: usize = 1024 * 1024;

fn decode(bytes: &[u8]) -> Option<Vec<String>> {
    // DROPFILES starts with a byte offset and ends with a BOOL at byte 16.
    if !(20..=MAX_BYTES).contains(&bytes.len()) || bytes[16..20] == [0; 4] {
        return None;
    }
    let start = u32::from_le_bytes(bytes[..4].try_into().ok()?) as usize;
    if start < 20 || start % 2 != 0 {
        return None;
    }
    let mut names = Vec::new();
    let mut name = Vec::new();
    for pair in bytes.get(start..)?.chunks_exact(2) {
        let unit = u16::from_le_bytes([pair[0], pair[1]]);
        if unit == 0 {
            if name.is_empty() {
                // Two NULs end the list. GlobalSize can include allocator padding.
                return (!names.is_empty()).then_some(names);
            }
            if names.len() == LIMIT {
                return None;
            }
            names.push(String::from_utf16(&name).ok()?);
            name.clear();
        } else {
            if name.len() >= 32767 {
                return None;
            }
            name.push(unit);
        }
    }
    None
}

fn validate(
    base: &Path,
    root: &Path,
    names: Vec<String>,
    stop: &AtomicBool,
) -> Option<Vec<PathBuf>> {
    let mut unique = HashSet::new();
    let mut files = Vec::with_capacity(names.len());
    for name in names {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        let path = Path::new(&name);
        let relative = path.strip_prefix(base).ok()?;
        let mut display = base.to_owned();
        let mut file = root.to_owned();
        for part in relative.components() {
            let Component::Normal(part) = part else {
                return None;
            };
            let text = part.to_str()?;
            if text.contains(':') || text.ends_with(['.', ' ']) {
                return None;
            }
            display.push(part);
            file.push(part);
        }
        // Reject alternate spelling before inspecting even one component on disk.
        if display.as_os_str() != path.as_os_str()
            || checked(root, &file, false).ok()? != file
            || !unique.insert(file.clone())
        {
            return None;
        }
        files.push(file);
    }
    (!files.is_empty()).then_some(files)
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetClipboardSequenceNumber() -> u32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, handle: isize) -> isize;
    fn OpenClipboard(owner: isize) -> i32;
    fn CloseClipboard() -> i32;
    fn GetClipboardData(format: u32) -> isize;
}
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> isize;
    fn GlobalFree(handle: isize) -> isize;
    fn GlobalSize(handle: isize) -> usize;
    fn GlobalLock(handle: isize) -> *mut u8;
    fn GlobalUnlock(handle: isize) -> i32;
}
#[cfg(windows)]
pub(super) fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

#[cfg(windows)]
fn snapshot(expected: u32) -> Result<Vec<u8>, &'static str> {
    unsafe {
        if expected == 0 || OpenClipboard(0) == 0 {
            return Err("Clipboard unavailable");
        }
        let result = (|| {
            // Delayed rendering can advance the sequence during GetClipboardData.
            if sequence() != expected {
                return Err("Clipboard changed");
            }
            let handle = GetClipboardData(15); // CF_HDROP
            if handle == 0 {
                return Err("Choose copied files");
            }
            let size = GlobalSize(handle);
            if !(20..=MAX_BYTES).contains(&size) {
                return Err("Check clipboard files");
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return Err("Clipboard unavailable");
            }
            let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
            GlobalUnlock(handle);
            Ok(bytes)
        })();
        CloseClipboard();
        result
    }
}

#[cfg(windows)]
pub(super) fn read(
    expected: u32,
    base: &Path,
    root: &Path,
    stop: &AtomicBool,
) -> Result<Vec<PathBuf>, &'static str> {
    if stop.load(Ordering::Acquire) {
        return Err("Stopped, 0 copied");
    }
    let bytes = snapshot(expected)?;
    let files = decode(&bytes).and_then(|names| validate(base, root, names, stop));
    if stop.load(Ordering::Acquire) {
        return Err("Stopped, 0 copied");
    }
    files.ok_or("Check clipboard files")
}

// CF_HDROP consumers need ordinary Windows paths, never the internal
// verbatim root. Bound the allocation before building the complete list.
fn encode(paths: &[PathBuf]) -> Option<Vec<u8>> {
    if paths.is_empty() || paths.len() > LIMIT {
        return None;
    }
    let mut bytes = vec![0u8; 20];
    bytes[0] = 20;
    bytes[16] = 1;
    for path in paths {
        let name = path.to_str()?;
        if name.is_empty() || name.contains('\0') {
            return None;
        }
        for (i, unit) in name.encode_utf16().enumerate() {
            // Leave room for the filename terminator and end-of-list.
            if i >= 32767 || bytes.len() + 6 > MAX_BYTES {
                return None;
            }
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
    }
    bytes.extend_from_slice(&[0, 0]);
    Some(bytes)
}

pub(super) fn prepare(
    base: &Path,
    root: &Path,
    paths: &[PathBuf],
    stop: &AtomicBool,
) -> Option<Vec<u8>> {
    let bytes = encode(paths)?;
    // Use exactly the import policy on the actual wire representation.
    validate(base, root, decode(&bytes)?, stop)?;
    Some(bytes)
}

#[cfg(windows)]
struct Block(isize);

#[cfg(windows)]
impl Block {
    fn new(bytes: &[u8]) -> Option<Self> {
        unsafe {
            let handle = GlobalAlloc(0x42, bytes.len()); // GMEM_MOVEABLE | GMEM_ZEROINIT
            if handle == 0 {
                return None;
            }
            let block = Self(handle);
            let dst = GlobalLock(handle);
            if dst.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
            GlobalUnlock(handle);
            Some(block)
        }
    }

    fn give(self, format: u32) -> bool {
        if unsafe { SetClipboardData(format, self.0) } == 0 {
            return false;
        }
        std::mem::forget(self); // The system now owns the HGLOBAL.
        true
    }
}

#[cfg(windows)]
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.0);
        }
    }
}

#[cfg(windows)]
pub(super) fn publish(frame: isize, expected: u32, bytes: &[u8]) -> &'static str {
    // Allocate everything before opening the clipboard. Only the UI thread
    // can commit an export, so worker completion after teardown is harmless.
    let failure = "Clipboard unavailable";
    let effect_name: Vec<_> = "Preferred DropEffect\0".encode_utf16().collect();
    let format = unsafe { RegisterClipboardFormatW(effect_name.as_ptr()) };
    let Some(effect) = Block::new(&1u32.to_le_bytes()) else {
        return failure;
    }; // DROPEFFECT_COPY
    let Some(files) = Block::new(bytes) else {
        return failure;
    };
    unsafe {
        if frame == 0 || expected == 0 || format == 0 || OpenClipboard(frame) == 0 {
            return failure;
        }
        let label = if sequence() != expected {
            "Clipboard changed"
        } else if EmptyClipboard() == 0 {
            failure
        } else if !effect.give(format) || !files.give(15) {
            // Avoid leaving a partial payload if either handoff fails.
            EmptyClipboard();
            "Clipboard cleared, retry"
        } else {
            "Files on clipboard"
        };
        CloseClipboard();
        label
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exports_unicode_in_order_with_double_terminator() {
        let fixture = super::super::tests::Fixture::new();
        let root = &fixture.0;
        let files = [root.join("資料 🦀.bin"), root.join("a.txt")];
        for f in &files {
            std::fs::write(f, b"data").unwrap();
        }
        let stop = AtomicBool::new(false);
        let bytes = prepare(root, root, &files, &stop).unwrap();
        assert_eq!(&bytes[..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes());
        assert!(bytes.ends_with(&[0; 4]));
        assert_eq!(
            validate(root, root, decode(&bytes).unwrap(), &stop).unwrap(),
            files
        );
        for bad in [
            root.join("out"),
            root.join("missing"),
            files[0].clone(),
            root.with_file_name("other"),
        ] {
            assert!(prepare(root, root, &[files[0].clone(), bad], &stop).is_none());
        }
        stop.store(true, Ordering::Release);
        assert!(prepare(root, root, &files, &stop).is_none());
    }
    #[test]
    fn export_rejects_truncation_injection_and_oversized_lists() {
        assert!(encode(&[]).is_none());
        assert!(encode(&[PathBuf::from("a\0b")]).is_none());
        assert!(encode(&vec![PathBuf::from("a"); LIMIT + 1]).is_none());
        assert!(encode(&[PathBuf::from("a".repeat(32768))]).is_none());
        let mut paths = vec![PathBuf::from("a".repeat(32767)); 15];
        paths.push(PathBuf::from("b".repeat(32756)));
        assert_eq!(encode(&paths).unwrap().len(), MAX_BYTES);
        paths.last_mut().unwrap().as_mut_os_string().push("c");
        assert!(encode(&paths).is_none());
    }
    fn block(names: &str) -> Vec<u8> {
        let mut data = vec![0; 24];
        data[0] = 24;
        data[16] = 1;
        data.extend(names.encode_utf16().flat_map(u16::to_le_bytes));
        data
    }
    #[test]
    fn unicode_list_requires_header_and_complete_terminator() {
        let names = block("資料\0a🚀\0\0");
        assert_eq!(decode(&names).unwrap(), ["資料", "a🚀"]);
        for end in 0..names.len() {
            assert!(decode(&names[..end]).is_none());
        }
        for offset in [0u32, 18, 25, u32::MAX - 1] {
            let mut bad = names.clone();
            bad[..4].copy_from_slice(&offset.to_le_bytes());
            assert!(decode(&bad).is_none());
        }
        let mut bad = names.clone();
        bad[16] = 0;
        assert!(decode(&bad).is_none());
        let mut bad = block("a\0\0");
        bad[25] = 0xd8;
        assert!(decode(&bad).is_none());
        assert!(decode(&block("\0\0")).is_none());
    }
    #[test]
    fn clipboard_limits_apply_before_copy() {
        assert_eq!(
            decode(&block(&("a\0".repeat(LIMIT) + "\0"))).unwrap().len(),
            LIMIT
        );
        assert!(decode(&block(&("a\0".repeat(LIMIT + 1) + "\0"))).is_none());
        assert!(decode(&block(&("a".repeat(32768) + "\0\0"))).is_none());
        let mut large = block("a\0\0");
        large.resize(MAX_BYTES + 1, 0);
        assert!(decode(&large).is_none());
    }
    #[test]
    fn reject_entire_mixed_or_cancelled_selection() {
        let fixture = super::super::tests::Fixture::new();
        let root = &fixture.0;
        let file = root.join("資料.bin");
        std::fs::write(&file, b"test").unwrap();
        let name = file.to_str().unwrap().to_owned();
        let stop = AtomicBool::new(false);
        let check = |names| validate(root, root, names, &stop);
        assert_eq!(check(vec![name.clone()]).unwrap(), [file.clone()]);
        for bad in [
            file,
            root.join("out"),
            root.join("missing"),
            root.join("out").join("..").join("資料.bin"),
            root.join("資料.bin:stream"),
            root.with_file_name("outside"),
            PathBuf::from("資料.bin"),
        ] {
            assert!(check(vec![name.clone(), bad.to_str().unwrap().to_owned()]).is_none());
        }
        stop.store(true, Ordering::Release);
        assert!(check(vec![name]).is_none());
    }
}
