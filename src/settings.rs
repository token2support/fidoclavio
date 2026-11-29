//! User settings (%APPDATA%\FidoClavio\settings.json) and start with Windows.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub lock_on_key_removal: bool,
    pub lock_on_session_lock: bool,
    /// 0 = off
    pub idle_lock_minutes: u32,
    pub start_with_windows: bool,
    pub close_to_tray: bool,
    pub prompt_on_insert: bool,
    pub notify_encryption_done: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lock_on_key_removal: true,
            lock_on_session_lock: true,
            idle_lock_minutes: 15,
            start_with_windows: false,
            close_to_tray: true,
            prompt_on_insert: true,
            notify_encryption_done: true,
        }
    }
}

fn path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("FidoClavio").join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) -> Result<()> {
    let p = path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&p, serde_json::to_string_pretty(s)?)
        .with_context(|| format!("Writing {}", p.display()))
}

const TASK_NAME: &str = "FidoClavio";

/// FidoClavio needs administrator rights, so it starts through Task Scheduler
/// ("Run with highest privileges" at logon) instead of the Run registry key.
pub fn apply_autostart(enabled: bool) -> Result<()> {
    let mut cmd = std::process::Command::new("schtasks.exe");
    if enabled {
        let exe = std::env::current_exe().context("Could not find the program path")?;
        let tr = format!("\"{}\" --tray", exe.display());
        cmd.args([
            "/Create", "/TN", TASK_NAME, "/TR", &tr, "/SC", "ONLOGON", "/RL", "HIGHEST", "/F",
        ]);
    } else {
        cmd.args(["/Delete", "/TN", TASK_NAME, "/F"]);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().context("Could not run schtasks")?;
    if enabled && !out.status.success() {
        bail!(
            "Could not set up start with Windows: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}
