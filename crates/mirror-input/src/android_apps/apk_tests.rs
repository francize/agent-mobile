use std::io::Cursor;

use super::*;

/// Both were made for these tests with aapt2 36.0.0, from a manifest and one or two short
/// lists of texts. The label of the first leads to another text, which is also there in
/// Chinese. The second has its table in the short forms (`--enable-compact-entries
/// --enable-sparse-encoding`).
const NOTES: &[u8] = include_bytes!("samples/notes.apk");
const SHORT: &[u8] = include_bytes!("samples/short.apk");
/// `<manifest package="com.example.real" x:package="com.example.shown" ...>`, without a table.
const TWICE: &[u8] = include_bytes!("samples/twice.apk");

fn unpacked(apk: &[u8], name: &str) -> Vec<u8> {
    let mut file = Cursor::new(apk);
    let entries = directory(&mut file).unwrap();
    part(&mut file, &entries, name.as_bytes()).unwrap()
}

#[test]
fn a_file_tells_its_name_id_and_version() {
    for (apk, name) in [(NOTES, "Sample Notes"), (SHORT, "Short Notes")] {
        let package = read(Cursor::new(apk)).unwrap();
        assert_eq!(package.name, name);
        assert_eq!(package.id, "com.example.notes");
        assert_eq!(package.version.as_deref(), Some("1.2"));
    }
}

#[test]
fn a_text_that_is_not_there_is_none() {
    let table = unpacked(NOTES, "resources.arsc");
    assert_eq!(lookup(&table, 0x7F01_0002).as_deref(), Some("z"));
    for id in [
        0,
        0x7F01_0003,
        0x7F01_FFFF,
        0x7F02_0000,
        0x0101_0001,
        u32::MAX,
    ] {
        assert_eq!(lookup(&table, id), None, "{id:#x}");
    }
    let table = unpacked(SHORT, "resources.arsc");
    assert_eq!(lookup(&table, 0x7F01_0000), None);
}

#[test]
fn other_files_are_not_apps() {
    assert!(read(Cursor::new([])).is_none());
    assert!(read(Cursor::new(b"PK\x05\x06")).is_none());
    assert!(read(Cursor::new(vec![0; 100_000])).is_none());
    // A zip file without a manifest.
    let renamed = replaced(NOTES, b"AndroidManifest.xml", b"AndroidManifest.txt");
    assert!(read(Cursor::new(renamed)).is_none());
}

/// The id decides which app a person agrees to replace.
#[test]
fn a_file_never_shows_another_id_than_android_takes() {
    assert!(read(Cursor::new(TWICE)).is_none());

    let manifest = unpacked(NOTES, "AndroidManifest.xml");
    // No namespace, the word `package`, and the id, each as the number of a string.
    let package = [u32::MAX, 14, 11].map(u32::to_le_bytes).concat();
    let at = position(&manifest, &package);
    let id_with = |offset: usize, number: u32| {
        let mut manifest = manifest.clone();
        manifest[at + offset..][..4].copy_from_slice(&number.to_le_bytes());
        Manifest::read(&manifest).map(|manifest| manifest.id)
    };
    assert_eq!(id_with(0, u32::MAX).as_deref(), Some("com.example.notes"));
    assert_eq!(id_with(0, 12), None, "in a namespace");
    assert_eq!(id_with(0, 99), None, "in one that is not there");
    // The number of the text is there twice. Android reads the first.
    assert_eq!(id_with(8, 9).as_deref(), Some("android"));
    assert_eq!(id_with(16, 9).as_deref(), Some("com.example.notes"));

    let other_root = replaced(&manifest, b"f\0e\0s\0t", b"f\0e\0s\0T");
    assert!(Manifest::read(&other_root).is_none());
}

fn position(data: &[u8], part: &[u8]) -> usize {
    let found = data.windows(part.len()).position(|found| found == part);
    found.unwrap()
}

/// Android takes the last list of strings, and no file with two manifests.
#[test]
fn what_is_there_twice_is_not_read() {
    let manifest = unpacked(NOTES, "AndroidManifest.xml");
    let strings = Chunk::first(&manifest[8..]).unwrap().data;
    let mut two = [&manifest[..8], strings, &manifest[8..]].concat();
    let length = two.len() as u32;
    two[4..8].copy_from_slice(&length.to_le_bytes());
    assert!(Manifest::read(&two).is_none());

    let mut file = Cursor::new(NOTES);
    let mut entries = directory(&mut file).unwrap();
    entries.extend(directory(&mut file).unwrap());
    assert!(part(&mut file, &entries, b"AndroidManifest.xml").is_none());
}

#[test]
fn a_part_that_is_packed_in_another_way_is_not_read() {
    let mut apk = NOTES.to_vec();
    let first = position(&apk, b"PK\x01\x02");
    assert_eq!(apk[first + 10], 8);
    apk[first + 10] = 99;
    assert!(read(Cursor::new(apk)).is_none());
}

fn replaced(data: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut data = data.to_vec();
    for at in 0..data.len() - old.len() {
        if data[at..].starts_with(old) {
            data[at..at + old.len()].copy_from_slice(new);
        }
    }
    data
}

/// The helper ends when anything panics, and with it the picture of the phone.
#[test]
fn no_broken_file_ends_the_helper() {
    for apk in [NOTES, SHORT] {
        let manifest = unpacked(apk, "AndroidManifest.xml");
        let table = unpacked(apk, "resources.arsc");
        broken(apk, |data| drop(read(Cursor::new(data))));
        broken(&manifest, |data| drop(Manifest::read(data)));
        broken(&table, |data| {
            for id in [0x7F01_0000, 0x7F01_0001, 0x7F01_0030] {
                drop(lookup(data, id));
            }
        });
    }
}

fn broken(data: &[u8], read: impl Fn(&[u8])) {
    for at in 0..data.len() {
        read(&data[..at]);
        for byte in [0, 1, 0x7F, 0x80, 0xFF] {
            let mut data = data.to_vec();
            data[at] = byte;
            read(&data);
        }
    }
}
