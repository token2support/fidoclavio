//! FIDO2 key via ctap-hid-fido2 (pure Rust, no fido2.dll).
//! Credential with hmac-secret; the PIN is always required (user-verified secret).

use anyhow::{anyhow, bail, Result};
use ctap_hid_fido2::fidokey::get_assertion::Extension as Gext;
use ctap_hid_fido2::fidokey::make_credential::Extension as Mext;
use ctap_hid_fido2::fidokey::{GetAssertionArgsBuilder, MakeCredentialArgsBuilder};
use ctap_hid_fido2::{verifier, Cfg, FidoKeyHidFactory};
use zeroize::Zeroizing;

/// Relying party ID. Never change it — existing bindings would stop working.
pub const RP_ID: &str = "bitlocker-fido2.local";

/// User-friendly message for a CTAP error text.
pub fn friendly(raw: &str) -> String {
    let u = raw.to_uppercase();
    let hint = if u.contains("PIN_AUTH_BLOCKED") || u.contains("0X34") {
        "Too many wrong PINs in a row. Unplug the key and plug it in again."
    } else if u.contains("PIN_BLOCKED") || u.contains("0X32") {
        "The PIN is blocked after too many wrong attempts. The key has to be reset."
    } else if u.contains("PIN_INVALID") || u.contains("0X31") {
        "Wrong PIN. The number of attempts is limited — be careful."
    } else if u.contains("PIN_NOT_SET") || u.contains("0X35") {
        "The key has no PIN. Set a PIN with the Token2 tool and try again."
    } else if u.contains("PIN_POLICY") || u.contains("0X37") {
        "The PIN doesn't meet the key's requirements."
    } else if u.contains("NO_CREDENTIALS") || u.contains("0X2E") {
        "This key isn't linked to the selected drive. Is it the right key?"
    } else if u.contains("ACTION_TIMEOUT") || u.contains("0X2F") {
        "The key wasn't touched in time."
    } else if u.contains("OPERATION_DENIED") || u.contains("0X27") {
        "The key refused the operation."
    } else if u.contains("UNSUPPORTED_EXTENSION") {
        "The key doesn't support the hmac-secret extension."
    } else {
        return format!("Security key error: {raw}");
    };
    format!("{hint}\n\n({raw})")
}

fn map_err<E: std::fmt::Display>(e: E) -> anyhow::Error {
    anyhow!(friendly(&e.to_string()))
}

/// Number of connected FIDO2 keys.
pub fn key_count() -> usize {
    ctap_hid_fido2::get_fidokey_devices().len()
}

/// Checks that exactly one FIDO2 key is connected. Returns its product name.
fn check_single() -> Result<String> {
    let devs = ctap_hid_fido2::get_fidokey_devices();
    if devs.is_empty() {
        bail!(
            "No security key found. Plug in your key.\n\n(FidoClavio must run as administrator.)"
        );
    }
    if devs.len() > 1 {
        bail!("More than one security key is connected. Leave only one plugged in.");
    }
    Ok(devs[0].product_string.clone())
}

/// Creates a credential with hmac-secret (PIN + touch). Returns (credential ID, key name).
pub fn make_credential(pin: &str) -> Result<(Vec<u8>, String)> {
    let desc = check_single()?;
    let device = FidoKeyHidFactory::create(&Cfg::init()).map_err(map_err)?;
    let challenge = verifier::create_challenge();
    let ext = Mext::HmacSecret(Some(true));
    let args = MakeCredentialArgsBuilder::new(RP_ID, &challenge)
        .pin(pin)
        .extensions(&[ext])
        .build();
    let attestation = device.make_credential_with_args(&args).map_err(map_err)?;
    let verify = verifier::verify_attestation(RP_ID, &challenge, &attestation);
    let cred_id = verify.credential_id;
    if cred_id.is_empty() {
        bail!("The key didn't return a credential ID.");
    }
    Ok((cred_id, desc))
}

/// Gets the 32-byte hmac-secret (PIN + touch). Always the same for the same credId + salt.
pub fn get_hmac_secret(pin: &str, cred_id: &[u8], salt: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>> {
    check_single()?;
    let device = FidoKeyHidFactory::create(&Cfg::init()).map_err(map_err)?;
    let challenge = verifier::create_challenge();
    let ext = Gext::HmacSecret(Some(*salt));
    let args = GetAssertionArgsBuilder::new(RP_ID, &challenge)
        .pin(pin)
        .credential_id(cred_id)
        .extensions(&[ext])
        .build();
    let assertions = device.get_assertion_with_args(&args).map_err(map_err)?;
    let assertion = assertions
        .first()
        .ok_or_else(|| anyhow!("The key didn't respond."))?;
    for e in &assertion.extensions {
        if let Gext::HmacSecret(Some(v)) = e {
            return Ok(Zeroizing::new(v.to_vec()));
        }
    }
    bail!("The key didn't return an hmac-secret.")
}

/// Information about the connected key (no PIN or touch needed).
#[derive(Clone, Debug)]
pub struct KeyInfo {
    pub product: String,
    pub versions: Vec<String>,
    pub firmware: Option<String>,
    pub hmac_secret: bool,
    pub pin_set: Option<bool>,
    pub pin_retries: Option<i32>,
}

pub fn key_info() -> Result<KeyInfo> {
    let product = check_single()?;
    let device = FidoKeyHidFactory::create(&Cfg::init()).map_err(map_err)?;
    let info = device.get_info().map_err(map_err)?;
    let hmac_secret = info.extensions.iter().any(|e| e == "hmac-secret");
    let pin_set = info
        .options
        .iter()
        .find(|(k, _)| k == "clientPin")
        .map(|(_, v)| *v);
    let firmware = if info.firmware_version > 0 {
        Some(format_firmware(info.firmware_version as u64))
    } else {
        None
    };
    let pin_retries = if pin_set == Some(true) {
        device.get_pin_retries().ok().map(|r| r as i32)
    } else {
        None
    };
    Ok(KeyInfo {
        product,
        versions: info.versions.clone(),
        firmware,
        hmac_secret,
        pin_set,
        pin_retries,
    })
}

/// Firmware number as reported by the key (often 0xMMmmpp → "MM.mm.pp").
fn format_firmware(v: u64) -> String {
    if v > 0xFFFF && v <= 0xFF_FFFF {
        format!(
            "{}.{}.{}  (0x{v:X})",
            (v >> 16) & 0xFF,
            (v >> 8) & 0xFF,
            v & 0xFF
        )
    } else {
        format!("{v}  (0x{v:X})")
    }
}
