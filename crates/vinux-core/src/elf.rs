//! Just enough of the ELF format to ask a shared library what it needs in
//! order to load.
//!
//! A library that is on disk is not always one that loads: a system update
//! that moves a library it was built against (`libopencv_core.so.500` becoming
//! `.501`) leaves it in place and unusable. What it needs is written in its
//! dynamic section, which is a few small reads even in a file of hundreds of
//! megabytes.
//!
//! Only 64-bit little-endian objects are read, which is every machine vinux
//! runs on. Anything else, and any file that is cut short or does not add up,
//! gives `None` rather than a guess.

use std::io::{Read, Seek, SeekFrom};

/// What a shared object asks of the dynamic linker.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Needs {
    /// The sonames it cannot load without (`DT_NEEDED`), in its own order.
    pub libraries: Vec<String>,
    /// The directories it asks to have searched for them (`DT_RUNPATH` and
    /// the older `DT_RPATH`), as written: `$ORIGIN` is not expanded.
    pub search: Vec<String>,
}

/// Reads what the shared object in `file` needs.
pub fn needs(file: &mut (impl Read + Seek)) -> Option<Needs> {
    let header = read_at(file, 0, HEADER)?;
    let readable = header.starts_with(MAGIC) && header[CLASS] == CLASS_64 && header[DATA] == LITTLE_ENDIAN;
    let count = usize::from(u16_at(&header, SEGMENT_COUNT)?);
    let size = usize::from(u16_at(&header, SEGMENT_SIZE)?);
    if !readable || size < SEGMENT {
        return None;
    }
    let table = read_at(file, u64_at(&header, SEGMENTS_AT)?, count.checked_mul(size)?)?;
    let segments: Vec<Segment> = table.chunks_exact(size).filter_map(Segment::read).collect();

    let dynamic = segments.iter().find(|segment| segment.kind == PT_DYNAMIC)?;
    let entries = read_at(file, dynamic.offset, usize::try_from(dynamic.size.min(MOST_DYNAMIC)).ok()?)?;
    let entries: Vec<(u64, u64)> = entries
        .as_chunks::<ENTRY>()
        .0
        .iter()
        .filter_map(|entry| Some((u64_at(entry, 0)?, u64_at(entry, 8)?)))
        .take_while(|&(tag, _)| tag != DT_NULL)
        .collect();
    let value_of = |wanted: u64| entries.iter().find(|&&(tag, _)| tag == wanted).map(|&(_, value)| value);

    let mut needs = Needs::default();
    // An object with nothing to name has no table of names either.
    let names = Names {
        at: value_of(DT_STRTAB).map_or(Some(0), |address| file_offset(&segments, address))?,
        size: value_of(DT_STRSZ).unwrap_or(0),
    };
    for &(tag, at) in &entries {
        if let Some((_, keep)) = NAMED.iter().find(|(named, _)| *named == tag) {
            keep(&mut needs, names.read(file, at)?);
        }
    }
    Some(needs)
}

const MAGIC: &[u8] = b"\x7fELF";
const CLASS_64: u8 = 2;
const LITTLE_ENDIAN: u8 = 1;

// Where things are in the file header, and how long it and the records are.
const CLASS: usize = 4;
const DATA: usize = 5;
const SEGMENTS_AT: usize = 32;
const SEGMENT_SIZE: usize = 54;
const SEGMENT_COUNT: usize = 56;
const HEADER: usize = 64;
const SEGMENT: usize = 56;
const ENTRY: usize = 16;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;

const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_STRSZ: u64 = 10;
const DT_RPATH: u64 = 15;
const DT_RUNPATH: u64 = 29;

/// No dynamic section is this long, and no name either: a file that says
/// otherwise is not read to the end.
const MOST_DYNAMIC: u64 = 1 << 20;
const LONGEST_NAME: u64 = 4096;

/// Puts a name a dynamic entry gave where it belongs.
type Keep = fn(&mut Needs, String);

/// The dynamic entries that name something, and where each name is kept.
const NAMED: &[(u64, Keep)] =
    &[(DT_NEEDED, |needs, soname| needs.libraries.push(soname)), (DT_RUNPATH, search), (DT_RPATH, search)];

fn search(needs: &mut Needs, directories: String) {
    needs.search.extend(directories.split(':').filter(|directory| !directory.is_empty()).map(str::to_owned));
}

/// A part of the file and the addresses it is mapped at.
struct Segment {
    kind: u32,
    offset: u64,
    address: u64,
    size: u64,
}

impl Segment {
    fn read(header: &[u8]) -> Option<Self> {
        Some(Self {
            kind: u32::from_le_bytes(header.get(..4)?.try_into().ok()?),
            offset: u64_at(header, 8)?,
            address: u64_at(header, 16)?,
            size: u64_at(header, 32)?,
        })
    }
}

/// Where in the file the byte mapped at `address` is.
fn file_offset(segments: &[Segment], address: u64) -> Option<u64> {
    segments.iter().filter(|segment| segment.kind == PT_LOAD).find_map(|segment| {
        let into = address.checked_sub(segment.address).filter(|&into| into < segment.size)?;
        segment.offset.checked_add(into)
    })
}

/// The table the dynamic entries take their names from.
struct Names {
    at: u64,
    size: u64,
}

impl Names {
    /// The name that starts `at` bytes into the table and ends at its zero byte.
    fn read(&self, file: &mut (impl Read + Seek), at: u64) -> Option<String> {
        let left = self.size.checked_sub(at)?;
        let bytes = read_at(file, self.at.checked_add(at)?, usize::try_from(left.min(LONGEST_NAME)).ok()?)?;
        let end = bytes.iter().position(|&byte| byte == 0)?;
        String::from_utf8(bytes[..end].to_vec()).ok()
    }
}

fn read_at(file: &mut (impl Read + Seek), offset: u64, length: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; length];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::fixture::{SharedLibrary, shared_library};

    fn read(bytes: &[u8]) -> Option<Needs> {
        needs(&mut Cursor::new(bytes))
    }

    fn library(needs: &[&str]) -> Vec<u8> {
        shared_library(&SharedLibrary { needs, ..SharedLibrary::default() })
    }

    #[test]
    fn a_library_says_what_it_needs_in_its_own_order() {
        let bytes = library(&["libopencv_core.so.500", "libc.so.6", "libfmt.so.11"]);

        let needs = read(&bytes).unwrap();

        assert_eq!(needs.libraries, ["libopencv_core.so.500", "libc.so.6", "libfmt.so.11"]);
        assert_eq!(needs.search, Vec::<String>::new());
    }

    #[test]
    fn a_library_that_needs_nothing_says_so() {
        assert_eq!(read(&library(&[])), Some(Needs::default()));
    }

    #[test]
    fn it_says_where_it_asks_for_them_to_be_looked_for() {
        let modern = SharedLibrary {
            needs: &["libfoo.so.1"],
            runpath: Some("$ORIGIN/../private:/opt/vr/lib"),
            rpath: None,
        };
        let old = SharedLibrary { rpath: Some("/opt/old/lib"), ..modern };
        let both = SharedLibrary { rpath: Some("/opt/old/lib::"), ..modern };

        assert_eq!(read(&shared_library(&modern)).unwrap().search, ["$ORIGIN/../private", "/opt/vr/lib"]);
        assert_eq!(
            read(&shared_library(&SharedLibrary { runpath: None, ..old })).unwrap().search,
            ["/opt/old/lib"]
        );
        // Empty entries name no directory.
        assert_eq!(
            read(&shared_library(&both)).unwrap().search,
            ["$ORIGIN/../private", "/opt/vr/lib", "/opt/old/lib"]
        );
        assert_eq!(read(&shared_library(&both)).unwrap().libraries, ["libfoo.so.1"]);
    }

    #[test]
    fn what_is_not_a_library_it_can_read_is_not_judged() {
        let good = library(&["libc.so.6"]);
        let with = |at: usize, byte: u8| {
            let mut bytes = good.clone();
            bytes[at] = byte;
            bytes
        };

        assert_eq!(read(b""), None);
        assert_eq!(read(b"#!/bin/sh\necho not a library\n"), None);
        assert_eq!(read(&with(0, b'X')), None, "no ELF magic");
        assert_eq!(read(&with(3, b'G')), None, "no ELF magic");
        assert_eq!(read(&with(4, 1)), None, "32-bit");
        assert_eq!(read(&with(5, 2)), None, "big-endian");
        assert_eq!(read(&with(54, 0)), None, "segment records of no size");
        assert_eq!(read(&with(54, 55)), None, "segment records too short to be any");
        assert!(read(&good).is_some());
    }

    #[test]
    fn a_file_that_claims_to_be_enormous_is_not_read_to_the_end() {
        let mut bytes = library(&["libc.so.6"]);
        // The size of the dynamic section, in its segment record: the second one.
        let size = 64 + 56 + 32;
        assert_eq!(u64::from_le_bytes(bytes[size..size + 8].try_into().unwrap()), 3 * 16 + 16);
        bytes[size..size + 8].copy_from_slice(&(u64::MAX / 2).to_le_bytes());

        assert_eq!(read(&bytes), None);
    }

    #[test]
    fn what_follows_the_end_of_the_list_is_not_part_of_it() {
        let mut bytes = library(&["libfirst.so.1", "libsecond.so.2"]);
        let second = SharedLibrary::FIRST_ENTRY + 16;
        assert_eq!(read(&bytes).unwrap().libraries, ["libfirst.so.1", "libsecond.so.2"]);

        // The list ends at its first empty entry, whatever the bytes after it say.
        bytes[second..second + 8].copy_from_slice(&0u64.to_le_bytes());

        assert_eq!(read(&bytes), None, "the entry that names the table came after the end");
        let first = SharedLibrary::FIRST_ENTRY;
        bytes[first..first + 8].copy_from_slice(&5u64.to_le_bytes());
        let table =
            SharedLibrary::MAPPED_AT + bytes.len() as u64 - "\0libfirst.so.1\0libsecond.so.2\0".len() as u64;
        bytes[first + 8..first + 16].copy_from_slice(&table.to_le_bytes());
        assert_eq!(read(&bytes), Some(Needs::default()), "a table and nothing that needs it");
    }

    #[test]
    fn a_file_cut_short_anywhere_is_not_judged() {
        let bytes = library(&["libopencv_core.so.500", "libc.so.6"]);

        let judged: Vec<usize> =
            (0..bytes.len()).filter(|&length| read(&bytes[..length]).is_some()).collect();

        assert_eq!(judged, Vec::<usize>::new());
    }

    #[test]
    fn a_name_that_is_not_in_the_table_is_not_judged() {
        let bytes = library(&["libc.so.6"]);
        let entry = SharedLibrary::FIRST_ENTRY;
        assert_eq!(
            u64::from_le_bytes(bytes[entry..entry + 8].try_into().unwrap()),
            1,
            "the first entry is DT_NEEDED"
        );
        let pointing_at = |offset: u64| {
            let mut bytes = bytes.clone();
            bytes[entry + 8..entry + 16].copy_from_slice(&offset.to_le_bytes());
            bytes
        };
        let table_size = "\0libc.so.6\0".len() as u64;

        assert_eq!(read(&pointing_at(1)).unwrap().libraries, ["libc.so.6"]);
        assert_eq!(read(&pointing_at(4)).unwrap().libraries, ["c.so.6"]);
        assert_eq!(read(&pointing_at(table_size)), None, "just past the table");
        assert_eq!(read(&pointing_at(u64::MAX)), None);
    }

    #[test]
    fn a_table_that_is_not_in_the_file_is_not_judged() {
        let bytes = library(&["libc.so.6"]);
        let with_table_at = |address: u64| {
            let mut bytes = bytes.clone();
            let entry = SharedLibrary::FIRST_ENTRY + 16;
            assert_eq!(
                u64::from_le_bytes(bytes[entry..entry + 8].try_into().unwrap()),
                5,
                "DT_STRTAB follows"
            );
            bytes[entry + 8..entry + 16].copy_from_slice(&address.to_le_bytes());
            bytes
        };

        // Addresses are where the file is mapped, not where it is on disk.
        assert_eq!(read(&with_table_at(0)), None, "below what is mapped");
        assert_eq!(
            read(&with_table_at(SharedLibrary::MAPPED_AT + bytes.len() as u64)),
            None,
            "past what is mapped"
        );
        assert_eq!(read(&with_table_at(u64::MAX)), None);
    }

    #[test]
    fn a_name_that_runs_past_the_end_of_the_table_is_not_judged() {
        let bytes = library(&["libc.so.6"]);
        let size = SharedLibrary::FIRST_ENTRY + 2 * 16;
        assert_eq!(
            u64::from_le_bytes(bytes[size..size + 8].try_into().unwrap()),
            10,
            "DT_STRSZ is the third entry"
        );
        let with_table_of = |length: u64| {
            let mut bytes = bytes.clone();
            bytes[size + 8..size + 16].copy_from_slice(&length.to_le_bytes());
            bytes
        };

        assert_eq!(read(&with_table_of(11)).unwrap().libraries, ["libc.so.6"]);
        assert_eq!(read(&with_table_of(10)), None, "the name's end is outside the table");
        assert_eq!(read(&with_table_of(6)), None);
    }

    #[test]
    fn what_is_loaded_from_further_into_the_file_is_read_from_there() {
        // Addresses follow the file, but not from its first byte: a segment
        // says which part of the file it is and where that part is mapped.
        let mut bytes = library(&["libc.so.6"]);
        let (offset, address) = (64 + 8, 64 + 16);
        assert_eq!(u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap()), 0);
        bytes[offset..offset + 8].copy_from_slice(&16u64.to_le_bytes());
        bytes[address..address + 8].copy_from_slice(&(SharedLibrary::MAPPED_AT + 16).to_le_bytes());

        assert_eq!(read(&bytes).unwrap().libraries, ["libc.so.6"]);
    }

    #[test]
    fn only_what_is_loaded_has_an_address() {
        let bytes = library(&["libc.so.6"]);
        let (loaded_size, dynamic_size) = (64 + 32, 64 + 56 + 32);
        let resized = |at: usize, size: u64, mut bytes: Vec<u8>| {
            bytes[at..at + 8].copy_from_slice(&size.to_le_bytes());
            bytes
        };

        // Only the header is loaded: the table of names is in the file, and nowhere in memory.
        let header_only = resized(loaded_size, 64, bytes.clone());
        assert_eq!(read(&header_only), None);
        // Loaded up to the table and not a byte of it: the same.
        let names_at = (bytes.len() - "\0libc.so.6\0".len()) as u64;
        assert_eq!(read(&resized(loaded_size, names_at, bytes.clone())), None);
        assert!(read(&resized(loaded_size, names_at + 11, bytes.clone())).is_some());

        // A segment of another kind that spans it does not load it either.
        let spanned = resized(dynamic_size, (bytes.len() - SharedLibrary::FIRST_ENTRY) as u64, header_only);
        assert_eq!(read(&spanned), None);
        assert!(
            read(&resized(dynamic_size, (bytes.len() - SharedLibrary::FIRST_ENTRY) as u64, bytes)).is_some()
        );
    }

    #[test]
    fn a_name_that_is_not_text_is_not_judged() {
        let mut bytes = library(&["libc.so.6"]);
        let name = bytes.len() - "libc.so.6\0".len();
        bytes[name] = 0xff;

        assert_eq!(read(&bytes), None);
    }

    #[test]
    fn reading_starts_at_the_beginning_wherever_the_file_was_left() {
        let mut file = Cursor::new(library(&["libc.so.6"]));
        file.set_position(40);

        assert_eq!(needs(&mut file).unwrap().libraries, ["libc.so.6"]);
    }
}
