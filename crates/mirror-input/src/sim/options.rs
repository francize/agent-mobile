//! What a test wants of the simulated phone, as words with commas between them.

use std::str::FromStr;

use crate::orientation::Orientation;
use crate::tree::EyesError;
use crate::types::Platform;

/// Parsed from text like `platform=android,tree=cut`. Nothing is an iPhone without faults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimOptions {
    pub(super) android: bool,
    /// The answer of its eyes, whatever they are asked.
    pub(super) blind: Option<EyesError>,
    pub(super) cut: bool,
    /// Its Runner takes a while to start.
    pub(super) slow: bool,
    /// Where its top edge points, for a phone that is held sideways from the beginning.
    pub(super) side: Option<Orientation>,
    pub(super) install_asks: bool,
    pub(super) drops_after: Option<u32>,
}

impl SimOptions {
    pub fn platform(&self) -> Platform {
        match self.android {
            true => Platform::Android,
            false => Platform::Ios,
        }
    }

    fn add(&mut self, word: &str) -> Result<(), String> {
        match word {
            "platform=android" => self.android = true,
            "tree=busy" => self.blind = Some(EyesError::Busy),
            "tree=cut" => self.cut = true,
            "runner=slow" => self.slow = true,
            "turned=left" => self.side = Some(Orientation::Left),
            "turned=right" => self.side = Some(Orientation::Right),
            "runner=missing" => self.blind = Some(EyesError::RunnerRequired),
            "runner=outdated" => self.blind = Some(EyesError::RunnerOutdated),
            "runner=failed" => {
                let why = "its signature has expired".into();
                self.blind = Some(EyesError::RunnerFailed(why));
            }
            "install=ask" => self.install_asks = true,
            _ => {
                let count = word.strip_prefix("link=drops_after:");
                let count = count.and_then(|count| count.parse().ok());
                self.drops_after = Some(count.ok_or(format!("unknown word {word:?}"))?);
            }
        }
        Ok(())
    }
}

impl FromStr for SimOptions {
    type Err = String;

    fn from_str(words: &str) -> Result<Self, String> {
        let mut options = Self::default();
        for word in words.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            options.add(word)?;
        }
        if options.android && words.contains("runner=") {
            return Err("an Android phone has no Runner".into());
        }
        Ok(options)
    }
}
