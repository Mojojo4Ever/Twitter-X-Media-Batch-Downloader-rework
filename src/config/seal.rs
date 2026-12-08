//! Keeps auth tokens out of config.json when the system has a credential
//! store. The file keeps everything else about a token (when it was saved, what
//! its last check found) and a short reference in place of the token; the store
//! keeps the token under that reference.
//!
//! In memory the settings always hold the tokens themselves: only the file is
//! sealed. A file written before this, with the tokens in it, still loads, and
//! is sealed the first time it is saved.

use std::{collections::BTreeSet, sync::Arc};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::platform::vault::Vault;

/// Names the store entries of one config.json, so two copies of the app on
/// one computer never remove each other's tokens.
const VAULT_ID: &str = "token_vault";
const ACTIVE: (&str, &str) = ("auth_token", "auth_token_ref");
const HISTORY: &str = "auth_token_history";
const SAVED: (&str, &str) = ("token", "token_ref");

pub(super) struct Seal {
    vault: Arc<dyn Vault>,
    id: String,
    /// References the file on disk points at, all of them in the store.
    stored: BTreeSet<String>,
}

/// What opening a file found.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Opened {
    /// Tokens the file refers to that the store does not have.
    pub missing: usize,
    /// The file has tokens in it, so it should be sealed now.
    pub plaintext: bool,
}

impl Seal {
    pub fn new(vault: Arc<dyn Vault>) -> Self {
        Self {
            vault,
            id: String::new(),
            stored: BTreeSet::new(),
        }
    }

    fn name(&self, reference: &str) -> String {
        format!("TwitterXMediaBatchDownloader/{}/{reference}", self.id)
    }

    /// A token's name in the store: the start of its SHA-256, which says
    /// nothing about the token.
    fn reference(token: &str) -> String {
        hex::encode(&Sha256::digest(token.as_bytes())[..8])
    }

    /// Puts the stored tokens back into a file read from disk. Saved tokens the
    /// store no longer has are left out, and counted. An error means the store
    /// could not be read: tokens may then be missing from `file`, and it must
    /// not be saved, or the ones not read would be lost.
    pub fn open(&mut self, file: &mut Value) -> Result<Opened, String> {
        let Some(root) = file.as_object_mut() else {
            return Ok(Opened::default());
        };
        let id = match root.remove(VAULT_ID) {
            Some(Value::String(id)) if !id.is_empty() => id,
            _ => format!("{:016x}", rand::random::<u64>()),
        };
        let mut resolved = Vec::new();
        let mut opened = Opened::default();
        let mut seal = Seal {
            vault: self.vault.clone(),
            id,
            stored: BTreeSet::new(),
        };
        for_each_slot(
            root,
            &mut |slot: &mut Map<String, Value>, (token_key, ref_key)| {
                let reference = match slot.remove(ref_key) {
                    Some(Value::String(reference)) => reference,
                    _ => String::new(),
                };
                if !text(slot, token_key).is_empty() {
                    opened.plaintext = true;
                } else if !reference.is_empty() {
                    match seal.vault.read(&seal.name(&reference))? {
                        Some(token) => {
                            slot.insert(token_key.into(), Value::String(token));
                            resolved.push(reference);
                        }
                        None => opened.missing += 1,
                    }
                }
                Ok(())
            },
        )?;
        if let Some(Value::Array(history)) = root.get_mut(HISTORY) {
            history.retain(|entry| {
                entry
                    .as_object()
                    .is_none_or(|entry| !text(entry, SAVED.0).is_empty())
            });
        }
        seal.stored = resolved.into_iter().collect();
        *self = seal;
        Ok(opened)
    }

    /// Stores the file's tokens and replaces them with references. Returns the
    /// references the file now uses, for [`Seal::saved`]. On an error the
    /// store could not be written, and `file` must not be saved.
    pub fn close(&mut self, file: &mut Value) -> Result<BTreeSet<String>, String> {
        let Some(root) = file.as_object_mut() else {
            return Ok(BTreeSet::new());
        };
        if self.id.is_empty() {
            self.id = format!("{:016x}", rand::random::<u64>());
        }
        root.insert(VAULT_ID.into(), Value::String(self.id.clone()));
        let mut kept = BTreeSet::new();
        for_each_slot(
            root,
            &mut |slot: &mut Map<String, Value>, (token_key, ref_key)| {
                let token = text(slot, token_key).to_owned();
                if token.is_empty() {
                    return Ok(());
                }
                let reference = Self::reference(&token);
                if !self.stored.contains(&reference) && !kept.contains(&reference) {
                    self.vault.write(&self.name(&reference), &token)?;
                }
                slot.insert(token_key.into(), Value::String(String::new()));
                slot.insert(ref_key.into(), Value::String(reference.clone()));
                kept.insert(reference);
                Ok(())
            },
        )?;
        Ok(kept)
    }

    /// Called once the file sealed by [`Seal::close`] is on disk: removes the
    /// tokens it no longer uses from the store.
    pub fn saved(&mut self, kept: BTreeSet<String>) {
        for reference in self.stored.difference(&kept) {
            if let Err(error) = self.vault.delete(&self.name(reference)) {
                crate::platform::logging::error(format!(
                    "Could not remove an old auth_token from {}: {error}",
                    crate::platform::vault::SYSTEM_NAME
                ));
            }
        }
        self.stored = kept;
    }
}

fn text<'a>(object: &'a Map<String, Value>, key: &str) -> &'a str {
    object.get(key).and_then(Value::as_str).unwrap_or_default()
}

type Slot<'a> = dyn FnMut(&mut Map<String, Value>, (&str, &str)) -> Result<(), String> + 'a;

/// Calls `visit` with the active token's object (the file itself) and each
/// saved token's object, with the token's key and its reference's key.
fn for_each_slot(root: &mut Map<String, Value>, visit: &mut Slot) -> Result<(), String> {
    visit(root, ACTIVE)?;
    if let Some(Value::Array(history)) = root.get_mut(HISTORY) {
        for entry in history.iter_mut().filter_map(Value::as_object_mut) {
            visit(entry, SAVED)?;
        }
    }
    Ok(())
}
