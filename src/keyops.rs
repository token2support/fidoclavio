//! Key scenarios: link a key, get the volume password, collect secrets for re-wrapping.

use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

use crate::config::KeyEntry;
use crate::{crypto, fido};

/// Hint shown to the user from a background thread ("Touch your key…").
#[derive(Clone)]
pub struct Progress(pub Arc<Mutex<String>>);

impl Progress {
    pub fn report(&self, s: impl Into<String>) {
        if let Ok(mut g) = self.0.lock() {
            *g = s.into();
        }
    }
}

fn salt_of(entry: &KeyEntry) -> Result<[u8; 32]> {
    B64.decode(&entry.salt)?
        .try_into()
        .map_err(|_| anyhow!("The binding file is damaged (salt)."))
}

/// hmac-secret of the key for this entry (PIN + touch).
pub fn secret_for(entry: &KeyEntry, pin: &str) -> Result<Zeroizing<Vec<u8>>> {
    let cred = B64.decode(&entry.cred_id)?;
    fido::get_hmac_secret(pin, &cred, &salt_of(entry)?)
}

pub fn get_volume_password(entry: &KeyEntry, pin: &str) -> Result<Zeroizing<Vec<u8>>> {
    let secret = secret_for(entry, pin)?;
    crypto::unwrap(entry, &secret)
}

/// Re-wraps a new volume password for an existing key (same credential and salt).
pub fn rewrap(entry: &KeyEntry, secret: &[u8], volume_password: &[u8]) -> Result<KeyEntry> {
    let cred = B64.decode(&entry.cred_id)?;
    let salt = salt_of(entry)?;
    let mut e = crypto::wrap(&entry.name, &cred, &salt, secret, volume_password)?;
    e.created = entry.created.clone();
    Ok(e)
}

/// Creates a binding on the connected key and checks it right away (two touches).
pub fn enroll(name: &str, pin: &str, volume_password: &[u8], p: &Progress) -> Result<KeyEntry> {
    p.report("Touch your key (1 of 2): linking…");
    let (cred, desc) = fido::make_credential(pin)?;

    let mut salt = [0u8; 32];
    salt.copy_from_slice(&crypto::random_bytes(32));

    p.report(format!("Touch your key again (2 of 2): checking… [{desc}]"));
    let secret = fido::get_hmac_secret(pin, &cred, &salt)?;

    let entry = crypto::wrap(name, &cred, &salt, &secret, volume_password)?;
    let back = crypto::unwrap(&entry, &secret)?;
    if back.as_slice() != volume_password {
        bail!("The binding self-check failed.");
    }
    Ok(entry)
}
