//! Wrapping the volume password with the FIDO2 key secret.
//! Compatible with the C# version: HKDF-SHA256 (empty salt, info "bitlocker-fido2 kek v1"),
//! AES-256-GCM, AAD = base64 credId, 12-byte nonce, 16-byte tag stored separately.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::config::KeyEntry;

const KEK_INFO: &[u8] = b"bitlocker-fido2 kek v1";
const TAG_LEN: usize = 16;

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    rand::rngs::OsRng.fill_bytes(&mut v);
    v
}

/// BitLocker password: 32 bytes -> 64 hex characters (upper case, as in the C# version).
pub fn to_passphrase(volume_password: &[u8]) -> Zeroizing<String> {
    Zeroizing::new(hex::encode_upper(volume_password))
}

fn derive_kek(secret: &[u8]) -> Zeroizing<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(None, secret);
    let mut okm = Zeroizing::new([0u8; 32]);
    hk.expand(KEK_INFO, &mut okm[..])
        .expect("HKDF: 32-byte output is valid");
    okm
}

pub fn wrap(
    name: &str,
    cred_id: &[u8],
    salt: &[u8],
    secret: &[u8],
    volume_password: &[u8],
) -> Result<KeyEntry> {
    let cred_b64 = B64.encode(cred_id);
    let kek = derive_kek(secret);
    let cipher = Aes256Gcm::new_from_slice(&kek[..]).map_err(|_| anyhow!("AES: invalid key"))?;
    let nonce = random_bytes(12);
    let mut out = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: volume_password,
                aad: cred_b64.as_bytes(),
            },
        )
        .map_err(|_| anyhow!("Encryption failed"))?;
    // aes-gcm returns ciphertext || tag
    let tag = out.split_off(out.len() - TAG_LEN);

    Ok(KeyEntry {
        name: name.to_string(),
        created: crate::config::now(),
        cred_id: cred_b64,
        salt: B64.encode(salt),
        nonce: B64.encode(&nonce),
        tag: B64.encode(&tag),
        wrapped: B64.encode(&out),
    })
}

pub fn unwrap(entry: &KeyEntry, secret: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let kek = derive_kek(secret);
    let cipher = Aes256Gcm::new_from_slice(&kek[..]).map_err(|_| anyhow!("AES: invalid key"))?;
    let nonce = B64.decode(&entry.nonce)?;
    if nonce.len() != 12 {
        return Err(anyhow!("The binding file is damaged (nonce)."));
    }
    let mut data = B64.decode(&entry.wrapped)?;
    data.extend_from_slice(&B64.decode(&entry.tag)?);

    let pt = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &data,
                aad: entry.cred_id.as_bytes(),
            },
        )
        .map_err(|_| {
            anyhow!("The key responded, but the drive password could not be decrypted. The binding file may be damaged.")
        })?;
    Ok(Zeroizing::new(pt))
}
