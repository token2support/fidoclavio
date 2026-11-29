//! Background watcher: auto-lock (key removed, Windows locked or resumed, idle),
//! protected drive inserted, encryption finished. Runs even while the window is hidden.

use eframe::egui;
use std::collections::HashSet;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::settings::Settings;
use crate::{bitlocker, config, fido, win};

pub enum MonitorEvent {
    /// A drive letter appeared; Some(mount) if it is a locked drive with a binding.
    DriveArrived(Option<String>),
    AutoLocked(String),
    EncryptionDone(String),
}

pub fn notify(title: &str, body: &str) {
    let _ = notify_rust::Notification::new()
        .appname("FidoClavio")
        .summary(title)
        .body(body)
        .show();
}

/// Locks every unlocked drive that has a FidoClavio binding. Returns the locked mounts.
pub fn lock_bound_drives() -> Vec<String> {
    let Ok(vols) = bitlocker::list() else {
        return Vec::new();
    };
    let mut locked = Vec::new();
    for v in vols {
        let status = v.volume_status.clone().unwrap_or_default();
        if v.is_locked() || status == "FullyDecrypted" {
            continue;
        }
        let bid = v.bitlocker_id();
        if config::load_for(&v.volume_id(), bid.as_deref()).is_none() {
            continue;
        }
        if bitlocker::lock(&v.mount).is_ok() {
            locked.push(v.mount.clone());
        }
    }
    locked
}

pub fn run_lock(reason: &str, tx: &Sender<MonitorEvent>, ctx: &egui::Context) {
    let locked = lock_bound_drives();
    if locked.is_empty() {
        return;
    }
    let msg = format!("{} locked: {}", locked.join(", "), reason);
    notify("Drives locked", &msg);
    let _ = tx.send(MonitorEvent::AutoLocked(msg));
    ctx.request_repaint();
}

pub fn start(
    ctx: egui::Context,
    tx: Sender<MonitorEvent>,
    settings: Arc<Mutex<Settings>>,
    encrypting: Arc<Mutex<HashSet<String>>>,
) {
    std::thread::spawn(move || {
        let mut prev_keys = fido::key_count();
        let mut prev_session_locked = win::session_locked();
        let mut prev_drives = win::logical_drives();
        let mut last_wall = SystemTime::now();
        let mut idle_fired = false;
        let mut last_enc_check = Instant::now();

        loop {
            std::thread::sleep(Duration::from_secs(2));
            let s = settings.lock().map(|g| g.clone()).unwrap_or_default();

            // 1. Security key removed
            let keys = fido::key_count();
            if s.lock_on_key_removal && prev_keys > 0 && keys == 0 {
                run_lock("security key removed", &tx, &ctx);
            }
            prev_keys = keys;

            // 2. Windows locked (Win+L) or resumed from sleep (wall clock jumped)
            let session_locked = win::session_locked();
            let now_wall = SystemTime::now();
            let resumed = now_wall
                .duration_since(last_wall)
                .map(|d| d > Duration::from_secs(60))
                .unwrap_or(false);
            last_wall = now_wall;
            if s.lock_on_session_lock {
                if session_locked && !prev_session_locked {
                    run_lock("Windows was locked", &tx, &ctx);
                } else if resumed {
                    run_lock("computer woke from sleep", &tx, &ctx);
                }
            }
            prev_session_locked = session_locked;

            // 3. No activity
            if s.idle_lock_minutes > 0 {
                let limit = s.idle_lock_minutes as u64 * 60_000;
                if win::idle_ms() >= limit {
                    if !idle_fired {
                        run_lock(
                            &format!("no activity for {} min", s.idle_lock_minutes),
                            &tx,
                            &ctx,
                        );
                        idle_fired = true;
                    }
                } else {
                    idle_fired = false;
                }
            }

            // 4. New drive letter
            let drives = win::logical_drives();
            let added = drives & !prev_drives;
            prev_drives = drives;
            if added != 0 {
                std::thread::sleep(Duration::from_millis(800)); // let Windows mount it
                let mut target = None;
                if let Ok(vols) = bitlocker::list() {
                    for bit in 0..26u32 {
                        if added & (1 << bit) == 0 {
                            continue;
                        }
                        let mount = format!("{}:", (b'A' + bit as u8) as char);
                        if let Some(v) = vols.iter().find(|v| v.mount.eq_ignore_ascii_case(&mount))
                        {
                            let bid = v.bitlocker_id();
                            if v.is_locked()
                                && config::load_for(&v.volume_id(), bid.as_deref()).is_some()
                            {
                                target = Some(v.mount.clone());
                                break;
                            }
                        }
                    }
                }
                if target.is_some() && s.prompt_on_insert {
                    crate::tray::show_window(&ctx);
                }
                let _ = tx.send(MonitorEvent::DriveArrived(if s.prompt_on_insert {
                    target
                } else {
                    None
                }));
                ctx.request_repaint();
            }

            // 5. Encryption finished (checked every 15 s while something is encrypting)
            if last_enc_check.elapsed() >= Duration::from_secs(15) {
                last_enc_check = Instant::now();
                let watching: Vec<String> = encrypting
                    .lock()
                    .map(|g| g.iter().cloned().collect())
                    .unwrap_or_default();
                if !watching.is_empty() {
                    if let Ok(vols) = bitlocker::list() {
                        for m in watching {
                            let status = vols
                                .iter()
                                .find(|v| v.mount.eq_ignore_ascii_case(&m))
                                .and_then(|v| v.volume_status.clone())
                                .unwrap_or_default();
                            let done = match status.as_str() {
                                "FullyEncrypted" => Some((
                                    "Encryption finished",
                                    format!("Drive {m} is fully encrypted."),
                                )),
                                "FullyDecrypted" => Some((
                                    "Protection removed",
                                    format!("Drive {m} is decrypted. BitLocker is off."),
                                )),
                                _ => None,
                            };
                            if let Some((title, body)) = done {
                                if let Ok(mut g) = encrypting.lock() {
                                    g.remove(&m);
                                }
                                if s.notify_encryption_done {
                                    notify(title, &body);
                                }
                                let _ = tx.send(MonitorEvent::EncryptionDone(m));
                                ctx.request_repaint();
                            }
                        }
                    }
                }
            }
        }
    });
}
