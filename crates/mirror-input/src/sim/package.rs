//! Installer files for the simulated phone: a few lines like `name=Basil`, in a file whose
//! name ends like a real one.

use std::io::Read;
use std::path::Path;

use crate::apps::{AppsError, Package};

/// A real package is no text and may be huge.
const MAX_SIZE: u64 = 4096;

pub(super) struct Contents {
    pub package: Package,
    pub signed: bool,
    pub quits: bool,
}

pub(super) fn open(file: &Path, android: bool) -> Result<Contents, AppsError> {
    let refused = |why: &str| AppsError::Refused(why.into());
    let mut text = String::new();
    let source = std::fs::File::open(file).map_err(|_| refused("there is no such file"))?;
    let read = source.take(MAX_SIZE).read_to_string(&mut text);
    let (ending, kind) = match android {
        true => ("apk", "this is not a package for Android"),
        false => ("ipa", "this is not a package for an iPhone"),
    };
    if file.extension().is_none_or(|found| found != ending) {
        return Err(refused(kind));
    }
    let value = |key: &str| {
        let mut pairs = text.lines().filter_map(|line| line.split_once('='));
        pairs.find(|pair| pair.0 == key).map(|pair| pair.1.trim())
    };
    let (Ok(_), Some(name), Some(id)) = (read, value("name"), value("id")) else {
        return Err(refused("the package cannot be read"));
    };
    Ok(Contents {
        package: Package {
            name: name.into(),
            id: id.into(),
            version: value("version").map(Into::into),
        },
        signed: value("signed") != Some("no"),
        quits: value("quits") == Some("yes"),
    })
}
