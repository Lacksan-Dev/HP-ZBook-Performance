// Versioned intent for one same-volume move. Names are individual components.
// The checksum detects torn records in a trusted fixture, without authenticating them.
use super::{FileId, Identity, Item, Path, PathBuf};
use crate::rename::valid;

pub(super) const NAME: &str = ".lacksan-move-v1";
pub(super) const MAX: usize = 65536;
const HEADER: &[u8] = b"LSMOVE\x01";

pub(super) struct Record {
    pub from: PathBuf,
    pub to: PathBuf,
    pub source: Vec<FileId>,
    pub target: Vec<FileId>,
    pub items: Vec<Item>,
}

fn checksum(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325, |v, b| {
        (v ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}
fn put_id(buf: &mut Vec<u8>, id: FileId) {
    buf.extend_from_slice(&id.volume.to_le_bytes());
    buf.extend_from_slice(&id.id);
}
fn put_name(buf: &mut Vec<u8>, name: &str) -> Option<()> {
    if !valid(name) || name.eq_ignore_ascii_case(NAME) {
        return None;
    }
    buf.extend_from_slice(&u16::try_from(name.len()).ok()?.to_le_bytes());
    buf.extend_from_slice(name.as_bytes());
    Some(())
}

pub(super) fn encode(
    journal: FileId,
    folders: [(&Path, &[FileId]); 2],
    items: &[Item],
) -> Option<Vec<u8>> {
    let mut buf = HEADER.to_vec();
    put_id(&mut buf, journal);
    for (relative, ids) in folders {
        if !(1..=17).contains(&ids.len()) || relative.components().count() + 1 != ids.len() {
            return None;
        }
        buf.push(ids.len() as u8);
        put_id(&mut buf, ids[0]);
        for (part, id) in relative.components().zip(&ids[1..]) {
            put_name(&mut buf, part.as_os_str().to_str()?)?;
            put_id(&mut buf, *id);
        }
    }
    if !(1..=32).contains(&items.len()) {
        return None;
    }
    buf.push(items.len() as u8);
    for item in items {
        put_name(&mut buf, &item.leaf)?;
        buf.push(item.directory as u8);
        put_id(&mut buf, item.id.file);
        buf.extend_from_slice(&item.id.created.to_le_bytes());
    }
    buf.extend_from_slice(&checksum(&buf).to_le_bytes());
    (buf.len() <= MAX).then_some(buf)
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_at_checked(N)?;
        self.0 = rest;
        head.try_into().ok()
    }
    fn byte(&mut self) -> Option<u8> {
        Some(self.take::<1>()?[0])
    }
    fn id(&mut self) -> Option<FileId> {
        Some(FileId {
            volume: u64::from_le_bytes(self.take()?),
            id: self.take()?,
        })
    }
    fn name(&mut self) -> Option<String> {
        let length = u16::from_le_bytes(self.take()?) as usize;
        let (name, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        let name = std::str::from_utf8(name).ok()?;
        (valid(name) && !name.eq_ignore_ascii_case(NAME)).then(|| name.to_owned())
    }
    fn folder(&mut self, base: &Path) -> Option<(PathBuf, Vec<FileId>)> {
        let n = self.byte()?;
        if !(1..=17).contains(&n) {
            return None;
        }
        let mut path = base.to_owned();
        let mut ids = vec![self.id()?];
        for _ in 1..n {
            path.push(self.name()?);
            ids.push(self.id()?);
        }
        Some((path, ids))
    }
}

pub(super) fn decode(data: &[u8], journal: FileId, base: &Path) -> Option<Record> {
    if data.len() > MAX {
        return None;
    }
    let (body, tail) = data.split_at_checked(data.len().checked_sub(8)?)?;
    if tail != checksum(body).to_le_bytes() {
        return None;
    }
    let mut r = Reader(body.strip_prefix(HEADER)?);
    if r.id()? != journal {
        return None;
    }
    let (from, source) = r.folder(base)?;
    let (to, target) = r.folder(base)?;
    if source[0] != target[0] || source.last() == target.last() {
        return None;
    }
    let count = r.byte()?;
    if !(1..=32).contains(&count) {
        return None;
    }
    let mut items: Vec<Item> = Vec::new();
    for _ in 0..count {
        let leaf = r.name()?;
        let directory = match r.byte()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let id = Identity {
            file: r.id()?,
            created: u64::from_le_bytes(r.take()?),
        };
        if id.file == journal
            || source.contains(&id.file)
            || target.contains(&id.file)
            || items.iter().any(|i| i.id.file == id.file || i.leaf == leaf)
        {
            return None;
        }
        items.push(Item {
            leaf,
            directory,
            id,
        });
    }
    r.0.is_empty().then_some(Record {
        from,
        to,
        source,
        target,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(n: u8) -> FileId {
        FileId {
            volume: 11,
            id: [n; 16],
        }
    }
    fn sample(leaf: &str) -> Option<Vec<u8>> {
        let item = Item {
            leaf: leaf.into(),
            directory: true,
            id: Identity {
                file: id(3),
                created: 45,
            },
        };
        encode(
            id(4),
            [
                (Path::new(""), &[id(1)]),
                (Path::new("資料"), &[id(1), id(2)]),
            ],
            &[item],
        )
    }
    #[test]
    fn journal_round_trip_checks_root_relative_components_and_identity() {
        let bytes = sample("分割 🗂").unwrap();
        let base = Path::new("base");
        let r = decode(&bytes, id(4), base).unwrap();
        assert_eq!(r.from, base);
        assert_eq!(r.to, base.join("資料"));
        assert_eq!(r.items[0].leaf, "分割 🗂");
        assert!(r.items[0].directory);
        assert_eq!(r.items[0].id.created, 45);
        assert_eq!(r.source, vec![id(1)]);
        assert_eq!(r.target, vec![id(1), id(2)]);
        assert!(decode(&bytes, id(9), base).is_none());
    }
    #[test]
    fn journal_rejects_truncation_bit_flips_trailing_bytes_and_unsafe_names() {
        let base = Path::new("base");
        let mut bytes = sample("Pack").unwrap();
        for i in 0..bytes.len() {
            assert!(decode(&bytes[..i], id(4), base).is_none());
            bytes[i] ^= 1;
            assert!(decode(&bytes, id(4), base).is_none());
            bytes[i] ^= 1;
        }
        bytes.push(0);
        assert!(decode(&bytes, id(4), base).is_none());
        for name in [
            "..",
            "a/b",
            r"a\b",
            "NUL",
            "C:foo",
            NAME,
            ".LACKSAN-MOVE-V1",
        ] {
            assert!(sample(name).is_none());
        }
    }
    #[test]
    fn journal_rejects_duplicate_id_and_excess_count() {
        let item = Item {
            leaf: "one".into(),
            directory: false,
            id: Identity {
                file: id(3),
                created: 0,
            },
        };
        let mut other = item.clone();
        other.leaf = "two".into();
        let a = [id(1)];
        let b = [id(1), id(2)];
        let folders = [
            (Path::new(""), a.as_slice()),
            (Path::new("sub"), b.as_slice()),
        ];
        let data = encode(id(4), folders, &[item.clone(), other]).unwrap();
        assert!(decode(&data, id(4), Path::new("base")).is_none());
        assert!(encode(id(4), folders, &vec![item; 33]).is_none());
    }
}
