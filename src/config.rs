//! Binding files: C:\ProgramData\FidoClavio\{volume GUID}.json (Administrators and SYSTEM only).
//! Bindings of the previous version (C:\ProgramData\FidoLocker) are read too; when changed,
//! they are saved to the new folder. A binding copied from another computer is found by its
//! BitLocker volume ID and adopted automatically.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyEntry {
    pub name: String,
    pub created: String,
    pub cred_id: String, // base64
    pub salt: String,    // base64, 32 bytes
    pub nonce: String,   // base64, 12 bytes
    pub tag: String,     // base64, 16 bytes
    pub wrapped: String, // base64
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeConfig {
    pub version: u32,
    pub volume_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitlocker_id: Option<String>,
    pub created: String,
    pub keys: Vec<KeyEntry>,
}

pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn program_data() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

pub fn dir() -> PathBuf {
    program_data().join("FidoClavio")
}

fn legacy_dir() -> PathBuf {
    program_data().join("FidoLocker")
}

fn path_for(volume_id: &str) -> PathBuf {
    dir().join(format!("{volume_id}.json"))
}

fn pending_path(volume_id: &str) -> PathBuf {
    dir().join(format!("{volume_id}.json.pending"))
}

fn read_file(p: &Path) -> Result<VolumeConfig> {
    let text = std::fs::read_to_string(p).with_context(|| format!("Reading {}", p.display()))?;
    let text = text.trim_start_matches('\u{feff}'); // the C# version may write a BOM
    serde_json::from_str(text).with_context(|| format!("Parsing {}", p.display()))
}

pub fn load(volume_id: &str) -> Result<Option<VolumeConfig>> {
    for p in [
        path_for(volume_id),
        legacy_dir().join(format!("{volume_id}.json")),
    ] {
        if p.exists() {
            return read_file(&p).map(Some);
        }
    }
    Ok(None)
}

/// Finds the binding of a drive: by volume GUID, otherwise by BitLocker ID among all files
/// (a file copied from another computer); a match is re-saved under this computer's GUID.
pub fn load_for(volume_id: &str, bitlocker_id: Option<&str>) -> Option<VolumeConfig> {
    if let Ok(Some(c)) = load(volume_id) {
        return Some(c);
    }
    let bid = bitlocker_id?;
    for d in [dir(), legacy_dir()] {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Ok(mut c) = read_file(&p) {
                if c.bitlocker_id.as_deref() == Some(bid) {
                    c.volume_id = volume_id.to_string();
                    let _ = save(&c);
                    return Some(c);
                }
            }
        }
    }
    None
}

pub fn save(cfg: &VolumeConfig) -> Result<()> {
    ensure_dir()?;
    let p = path_for(&cfg.volume_id);
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(cfg)?)
        .with_context(|| format!("Writing {}", tmp.display()))?;
    std::fs::rename(&tmp, &p).with_context(|| format!("Writing {}", p.display()))?;
    Ok(())
}

/// Two-phase save for password rotation: write the new binding next to the old one first...
pub fn save_pending(cfg: &VolumeConfig) -> Result<()> {
    ensure_dir()?;
    let p = pending_path(&cfg.volume_id);
    std::fs::write(&p, serde_json::to_string_pretty(cfg)?)
        .with_context(|| format!("Writing {}", p.display()))
}

/// ...then, once BitLocker has the new password, make it the current one.
pub fn commit_pending(volume_id: &str) -> Result<()> {
    let from = pending_path(volume_id);
    let to = path_for(volume_id);
    std::fs::rename(&from, &to).with_context(|| {
        format!(
            "BitLocker has the new password, but the binding could not be saved. \
             Copy {} to {} manually.",
            from.display(),
            to.display()
        )
    })?;
    let _ = std::fs::remove_file(legacy_dir().join(format!("{volume_id}.json")));
    Ok(())
}

pub fn discard_pending(volume_id: &str) {
    let _ = std::fs::remove_file(pending_path(volume_id));
}

/// Removes every binding file of a drive (new and old folder).
pub fn delete(volume_id: &str) {
    let _ = std::fs::remove_file(path_for(volume_id));
    let _ = std::fs::remove_file(legacy_dir().join(format!("{volume_id}.json")));
}

pub fn export_to(cfg: &VolumeConfig, path: &Path) -> Result<()> {
    std::fs::write(path, serde_json::to_string_pretty(cfg)?)
        .with_context(|| format!("Writing {}", path.display()))
}

pub fn import_from(path: &Path) -> Result<VolumeConfig> {
    let cfg = read_file(path)?;
    if cfg.keys.is_empty() {
        bail!("The file has no linked keys.");
    }
    Ok(cfg)
}

fn ensure_dir() -> Result<()> {
    let d = dir();
    if d.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&d).with_context(|| format!("Creating {}", d.display()))?;

    // Administrators (S-1-5-32-544) and SYSTEM (S-1-5-18) only, no inheritance.
    let mut cmd = std::process::Command::new("icacls.exe");
    cmd.arg(&d).args([
        "/inheritance:r",
        "/grant:r",
        "*S-1-5-32-544:(OI)(CI)F",
        "*S-1-5-18:(OI)(CI)F",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = cmd.status();
    Ok(())
}
