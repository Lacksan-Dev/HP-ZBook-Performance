// Address input only selects a directory. Never pass edit text to ShellExecute.
use super::{wide, GetWindowTextW, SendMessageW, SetFocus, SetWindowTextW, H};
use std::{
    io,
    path::{Component, Path, PathBuf, Prefix},
};

const LIMIT: usize = 32766;

pub fn resolve(base: &Path, input: &str) -> io::Result<PathBuf> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let raw = input.trim();
    let value = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    if value.is_empty()
        || value.contains(['"', '*', '?', '<', '>', '|'])
        || value.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    let path = Path::new(value);
    // Drive-relative, root-relative and device paths depend on ambient OS state
    // or opt into special namespaces. Require an explicit disk or folder base.
    let joined = match path.components().next() {
        Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_))
                && path.is_absolute()
                && !value[2..].contains(':') =>
        {
            path.to_owned()
        }
        Some(Component::Normal(_) | Component::CurDir | Component::ParentDir)
            if !value.contains(':') =>
        {
            base.join(path)
        }
        _ => return Err(invalid()),
    };
    if !matches!(joined.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
    {
        return Err(invalid());
    }
    std::path::absolute(joined)
}

pub fn init(edit: H) {
    unsafe {
        SendMessageW(edit, 0xc5, LIMIT, 0); // EM_SETLIMITTEXT
        SendMessageW(edit, 0x1501, 1, wide("Folder path (Ctrl+L)").as_ptr() as H);
    }
}

pub fn set(edit: H, path: &Path) {
    unsafe {
        SetWindowTextW(edit, wide(path).as_ptr());
    }
}

pub fn select(edit: H) {
    unsafe {
        SetFocus(edit);
        SendMessageW(edit, 0xb1, 0, -1);
    }
}

pub fn read(edit: H) -> String {
    // An extra code unit distinguishes an oversized WM_SETTEXT from a valid path.
    let mut buf = vec![0u16; LIMIT + 2];
    let n = unsafe { GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32) } as usize;
    if n > LIMIT {
        return String::new();
    }
    String::from_utf16(&buf[..n]).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relative_and_quoted_addresses_use_the_visible_folder() {
        let base = Path::new(r"C:\Lab\Current");
        assert_eq!(
            resolve(base, r#" "..\東京 Files" "#).unwrap(),
            Path::new(r"C:\Lab\東京 Files")
        );
        assert_eq!(resolve(base, "Child/One").unwrap(), base.join(r"Child\One"));
        assert_eq!(resolve(base, r"D:\Other").unwrap(), Path::new(r"D:\Other"));
    }
    #[test]
    fn rejects_ambiguous_addresses_and_commands() {
        for value in [
            "",
            " ",
            r#"unclosed""#,
            r"C:child",
            r"\root",
            r"\\server\share",
            r"\\?\C:\path",
            r"\\.\C:\",
            "file:stream",
            "https://example.com",
            "shell:AppsFolder",
            "a\nb",
            "*.txt",
        ] {
            assert!(resolve(Path::new(r"C:\Lab"), value).is_err(), "{value}");
        }
    }
}
