//! Version two adds correction records to the sealed log. The relay and
//! existing put/delete envelopes keep their original wire format.

use crate::envelope::{Key, decrypt, encrypt};
use crate::record::Record;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub source: String,
    pub replacement: Option<String>,
    /// A revision of this source's relation, independent of wall clocks.
    pub revision: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind")]
enum Versioned {
    #[serde(rename = "correction-v2")]
    Correction(Correction),
}

pub enum Operation {
    Memory(Record),
    Correction(Correction),
}

impl Correction {
    pub fn id(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(b"synapse.correction.v2");
        hash.update(self.source.as_bytes());
        hash.update(self.replacement.as_deref().unwrap_or_default().as_bytes());
        hash.update(self.revision.to_le_bytes());
        crate::op::digest(hash)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.revision > 0
                && self.revision < i64::MAX
                && digest(&self.source)
                && self.replacement.as_deref().is_none_or(digest)
                && self.replacement.as_ref() != Some(&self.source),
            "invalid correction record"
        );
        Ok(())
    }

    pub fn seal(&self, key: &Key) -> Result<Vec<u8>> {
        self.validate()?;
        let json = serde_json::to_vec(&Versioned::Correction(self.clone()))?;
        encrypt(key, &self.id(), &json)
    }
}

pub fn open(key: &Key, id: &str, envelope: &[u8]) -> Result<Operation> {
    let plain = decrypt(key, id, envelope)?;
    if let Ok(record) = serde_json::from_slice::<Record>(&plain) {
        return Ok(Operation::Memory(record));
    }
    let Versioned::Correction(correction) =
        serde_json::from_slice(&plain).context("the envelope did not hold a record")?;
    correction.validate()?;
    ensure!(correction.id() == id, "correction identity mismatch");
    Ok(Operation::Correction(correction))
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}
