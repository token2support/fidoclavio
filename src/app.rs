//! Main window (egui). Left: drives. Right: the selected drive. Long operations (key, BitLocker)
//! run in background threads with a "Touch your key" card on top.

use eframe::egui::{self, vec2, Margin, RichText, Stroke};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zeroize::Zeroizing;

use crate::config::{self, VolumeConfig};
use crate::keyops::{self, Progress};
use crate::monitor::{self, MonitorEvent};
use crate::settings::{self, Settings};
use crate::theme::{self, Tone};
use crate::{bitlocker, crypto, fido, tray};

// ---------------------------------------------------------------- data

#[derive(Clone)]
struct VolRow {
    mount: String,
    volume_id: String,
    bitlocker_id: Option<String>,
    type_name: &'static str,
    removable: bool,
    locked: bool,
    not_encrypted: bool,
    protected: bool,
    /// BitLocker is being turned off (decryption running or paused)
    decrypting: bool,
    state: String,
    progress: Option<i32>,
    config: Option<VolumeConfig>,
}

impl VolRow {
    fn has_config(&self) -> bool {
        self.config.as_ref().is_some_and(|c| !c.keys.is_empty())
    }
    fn key_names(&self) -> Vec<String> {
        self.config
            .as_ref()
            .map(|c| c.keys.iter().map(|k| k.name.clone()).collect())
            .unwrap_or_default()
    }
    fn key_name(&self, idx: usize) -> String {
        self.key_names().get(idx).cloned().unwrap_or_default()
    }
    fn encrypted_open(&self) -> bool {
        !self.locked && !self.not_encrypted && !self.decrypting
    }
    fn tone(&self) -> Tone {
        if self.locked {
            theme::INFO
        } else if self.not_encrypted {
            theme::NEUTRAL
        } else if self.decrypting || self.progress.is_some() {
            theme::WARNING
        } else {
            theme::GOOD
        }
    }
    fn short_state(&self) -> &'static str {
        if self.locked {
            "Locked"
        } else if self.not_encrypted {
            "Not encrypted"
        } else if self.decrypting {
            "Decrypting"
        } else if self.progress.is_some() {
            "Encrypting"
        } else {
            "Unlocked"
        }
    }
}

fn load_rows() -> anyhow::Result<Vec<VolRow>> {
    let mut rows = Vec::new();
    for v in bitlocker::list()? {
        let volume_id = v.volume_id();
        let bitlocker_id = v.bitlocker_id();
        let locked = v.is_locked();
        let status = v.volume_status.clone().unwrap_or_default();
        let protectors = v.protectors.unwrap_or(0);
        let pct = v.percent.unwrap_or(0);
        let not_encrypted = !locked && status == "FullyDecrypted" && protectors == 0;
        let mut progress = None;
        let decrypting = matches!(
            status.as_str(),
            "DecryptionInProgress" | "DecryptionSuspended"
        );
        let state = if locked {
            "Locked — data is not accessible".to_string()
        } else if not_encrypted {
            "Not encrypted".to_string()
        } else {
            match status.as_str() {
                "FullyEncrypted" => "Unlocked".to_string(),
                "EncryptionInProgress" => {
                    progress = Some(pct);
                    format!("Encrypting… {pct}%")
                }
                "DecryptionInProgress" => {
                    progress = Some(pct);
                    format!("Removing protection: decrypting ({pct}% still encrypted)")
                }
                "EncryptionSuspended" => format!("Encryption paused ({pct}%)"),
                "DecryptionSuspended" => format!("Decryption paused ({pct}%)"),
                "FullyDecrypted" => "Unlocked (protection off)".to_string(),
                other => other.to_string(),
            }
        };
        let (type_name, removable) = match v.drive_type {
            Some(2) => ("Removable drive", true),
            Some(3) => ("Fixed drive", false),
            _ => ("Drive", false),
        };
        let config = config::load_for(&volume_id, bitlocker_id.as_deref());
        rows.push(VolRow {
            mount: v.mount,
            volume_id,
            bitlocker_id,
            type_name,
            removable,
            locked,
            not_encrypted,
            protected: locked || protectors > 0,
            decrypting,
            state,
            progress,
            config,
        });
    }
    Ok(rows)
}

// ---------------------------------------------------------------- dialog steps

#[derive(Clone, Copy, PartialEq)]
enum NamePurpose {
    Encrypt,
    AddKey,
    Relink,
    Rename,
}

struct RevokeState {
    remove_idx: usize,
    remaining: Vec<usize>,
    pos: usize,
    collected: Vec<(usize, Zeroizing<Vec<u8>>)>,
    old_vp: Option<Zeroizing<Vec<u8>>>,
}

enum PinAction {
    Open,
    Encrypt {
        name: String,
    },
    AddCurrent {
        name: String,
    },
    AddNew {
        name: String,
        vp: Zeroizing<Vec<u8>>,
    },
    Relink {
        name: String,
        recovery: Option<Zeroizing<String>>,
    },
    Revoke(Box<RevokeState>),
}

enum Step {
    None,
    Message {
        title: String,
        text: String,
        error: bool,
    },
    ConfirmEncrypt {
        vol: VolRow,
    },
    AskName {
        vol: VolRow,
        purpose: NamePurpose,
        name: String,
        key_idx: usize,
    },
    AskPin {
        vol: VolRow,
        action: PinAction,
        title: String,
        prompt: String,
        pin: String,
        key_idx: usize,
    },
    AskRecovery {
        vol: VolRow,
        name: String,
        code: String,
    },
    SwapKey {
        vol: VolRow,
        name: String,
        vp: Zeroizing<Vec<u8>>,
    },
    Recovery {
        drive: String,
        key: String,
        confirmed: bool,
        note: Option<String>,
    },
    ConfirmRevoke {
        vol: VolRow,
        remove_idx: usize,
    },
    ConfirmRemoveProtection {
        vol: VolRow,
    },
    KeyInfo(fido::KeyInfo),
    Settings {
        draft: Settings,
    },
}

enum JobResult {
    Rows(Result<Vec<VolRow>, String>),
    Done {
        status: String,
        next: Option<Step>,
        refresh: bool,
    },
    Failed(String),
}

enum Action {
    Open,
    Close,
    LockEject,
    Encrypt,
    AddKey,
    Relink,
    Export,
    Import,
    RemoveProtection,
    RenameKey(usize),
    RemoveKey(usize),
    CheckKey,
    Settings,
    Refresh,
}

// ---------------------------------------------------------------- app

pub struct FidoApp {
    rows: Vec<VolRow>,
    selected: Option<String>, // volume_id
    status: String,
    hint: Arc<Mutex<String>>,
    busy: bool,
    step: Step,
    focus_pending: bool,
    tx: Sender<JobResult>,
    rx: Receiver<JobResult>,
    mon_rx: Receiver<MonitorEvent>,
    settings: Arc<Mutex<Settings>>,
    encrypting: Arc<Mutex<HashSet<String>>>,
    pending_open: Option<String>,
    last_refresh: std::time::Instant,
    quit: Arc<AtomicBool>,
    tray: Option<tray::Tray>,
    ctx: egui::Context,
}

impl FidoApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_hidden: bool) -> Self {
        theme::apply(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = channel();
        let (mon_tx, mon_rx) = channel();
        let settings = Arc::new(Mutex::new(settings::load()));
        let encrypting = Arc::new(Mutex::new(HashSet::new()));
        let quit = Arc::new(AtomicBool::new(false));

        monitor::start(
            ctx.clone(),
            mon_tx.clone(),
            settings.clone(),
            encrypting.clone(),
        );

        let lock_ctx = ctx.clone();
        let lock_tx = mon_tx.clone();
        let tray = tray::create(ctx.clone(), quit.clone(), move || {
            let (c, t) = (lock_ctx.clone(), lock_tx.clone());
            std::thread::spawn(move || monitor::run_lock("from the tray menu", &t, &c));
        });
        if tray.is_none() || !start_hidden {
            tray::show_window(&ctx);
        }

        let mut app = Self {
            rows: Vec::new(),
            selected: None,
            status: "Reading drives…".into(),
            hint: Arc::new(Mutex::new(String::new())),
            busy: false,
            step: Step::None,
            focus_pending: false,
            tx,
            rx,
            mon_rx,
            settings,
            encrypting,
            pending_open: None,
            last_refresh: std::time::Instant::now(),
            quit,
            tray,
            ctx,
        };
        app.refresh();
        app
    }

    fn selected_row(&self) -> Option<&VolRow> {
        let id = self.selected.as_ref()?;
        self.rows.iter().find(|r| &r.volume_id == id)
    }

    /// Background job. An error opens a message dialog.
    fn spawn<F>(&mut self, hint: &str, f: F)
    where
        F: FnOnce(&Progress) -> anyhow::Result<JobResult> + Send + 'static,
    {
        self.busy = true;
        if let Ok(mut h) = self.hint.lock() {
            *h = hint.to_string();
        }
        let tx = self.tx.clone();
        let progress = Progress(self.hint.clone());
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&progress)));
            let msg = match result {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => JobResult::Failed(format!("{e:#}")),
                Err(_) => JobResult::Failed("Internal error.".into()),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn refresh(&mut self) {
        self.last_refresh = std::time::Instant::now();
        self.spawn("", |_| {
            Ok(JobResult::Rows(load_rows().map_err(|e| format!("{e:#}"))))
        });
    }

    fn message(&mut self, title: &str, text: impl Into<String>, error: bool) {
        self.step = Step::Message {
            title: title.into(),
            text: text.into(),
            error,
        };
    }

    fn poll(&mut self) {
        while let Ok(ev) = self.mon_rx.try_recv() {
            match ev {
                MonitorEvent::DriveArrived(target) => {
                    if target.is_some() {
                        self.pending_open = target;
                    }
                    self.refresh();
                }
                MonitorEvent::AutoLocked(msg) => {
                    self.status = msg;
                    self.refresh();
                }
                MonitorEvent::EncryptionDone(m) => {
                    self.status = format!("Drive {m}: done.");
                    self.refresh();
                }
            }
        }

        while let Ok(r) = self.rx.try_recv() {
            self.busy = false;
            match r {
                JobResult::Rows(Ok(rows)) => {
                    self.rows = rows;
                    if self.selected_row().is_none() {
                        self.selected = self.rows.first().map(|r| r.volume_id.clone());
                    }
                    if let Ok(mut set) = self.encrypting.lock() {
                        set.clear();
                        for r in self
                            .rows
                            .iter()
                            .filter(|r| r.progress.is_some() || r.decrypting)
                        {
                            set.insert(r.mount.clone());
                        }
                    }
                    self.status = if self.rows.is_empty() {
                        "No drives found. Plug in a USB drive — the system drive isn't shown."
                            .into()
                    } else {
                        format!(
                            "{} drive(s)  ·  bindings: {}",
                            self.rows.len(),
                            config::dir().display()
                        )
                    };
                    if let Some(m) = self.pending_open.take() {
                        let found = self
                            .rows
                            .iter()
                            .find(|r| {
                                r.mount.eq_ignore_ascii_case(&m) && r.locked && r.has_config()
                            })
                            .cloned();
                        if let Some(row) = found {
                            if matches!(self.step, Step::None) {
                                self.selected = Some(row.volume_id.clone());
                                self.ask_open(row);
                            }
                        }
                    }
                }
                JobResult::Rows(Err(e)) => {
                    self.status = "Could not read drives".into();
                    self.message("Error", e, true);
                }
                JobResult::Done {
                    status,
                    next,
                    refresh,
                } => {
                    self.status = status;
                    if let Some(s) = next {
                        self.step = s;
                        self.focus_pending = true;
                    }
                    if refresh {
                        self.refresh();
                    }
                }
                JobResult::Failed(e) => {
                    self.message("Something went wrong", e, true);
                    self.refresh();
                }
            }
        }
    }

    fn ask_open(&mut self, row: VolRow) {
        self.step = Step::AskPin {
            title: format!("Unlock drive {}", row.mount),
            prompt: "Plug in your security key and enter its PIN. Then touch the key.".into(),
            vol: row,
            action: PinAction::Open,
            pin: String::new(),
            key_idx: 0,
        };
        self.focus_pending = true;
    }

    fn handle_action(&mut self, action: Action) {
        match action {
            Action::Refresh => return self.refresh(),
            Action::CheckKey => {
                return self.spawn("Reading the security key…", |_| {
                    let info = fido::key_info()?;
                    Ok(JobResult::Done {
                        status: format!("Key: {}", info.product),
                        next: Some(Step::KeyInfo(info)),
                        refresh: false,
                    })
                })
            }
            Action::Settings => {
                let draft = self.settings.lock().map(|s| s.clone()).unwrap_or_default();
                self.step = Step::Settings { draft };
                return;
            }
            _ => {}
        }

        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        match action {
            Action::Open => self.ask_open(row),
            Action::Close => {
                let mount = row.mount.clone();
                self.spawn(&format!("Locking {mount}…"), move |_| {
                    bitlocker::lock(&mount)?;
                    Ok(JobResult::Done {
                        status: format!("{mount} locked."),
                        next: None,
                        refresh: true,
                    })
                });
            }
            Action::LockEject => {
                let mount = row.mount.clone();
                self.spawn(&format!("Locking and ejecting {mount}…"), move |_| {
                    bitlocker::lock_and_eject(&mount)?;
                    Ok(JobResult::Done {
                        status: format!("{mount} locked and ejected. You can unplug it."),
                        next: None,
                        refresh: true,
                    })
                });
            }
            Action::Encrypt => self.step = Step::ConfirmEncrypt { vol: row },
            Action::AddKey => {
                self.step = Step::AskName {
                    vol: row,
                    purpose: NamePurpose::AddKey,
                    name: "Backup".into(),
                    key_idx: 0,
                };
                self.focus_pending = true;
            }
            Action::Relink => {
                self.step = Step::AskName {
                    vol: row,
                    purpose: NamePurpose::Relink,
                    name: "Primary".into(),
                    key_idx: 0,
                };
                self.focus_pending = true;
            }
            Action::RenameKey(idx) => {
                self.step = Step::AskName {
                    name: row.key_name(idx),
                    vol: row,
                    purpose: NamePurpose::Rename,
                    key_idx: idx,
                };
                self.focus_pending = true;
            }
            Action::RemoveKey(idx) => {
                if row.key_names().len() <= 1 {
                    self.message(
                        "Remove key",
                        "You can't remove the only linked key. Add another key first, \
                         or use \"Remove protection\" to decrypt the drive.",
                        true,
                    );
                } else {
                    self.step = Step::ConfirmRevoke {
                        vol: row,
                        remove_idx: idx,
                    };
                }
            }
            Action::RemoveProtection => self.step = Step::ConfirmRemoveProtection { vol: row },
            Action::Export => self.export_binding(row),
            Action::Import => self.import_binding(row),
            Action::Refresh | Action::CheckKey | Action::Settings => {}
        }
    }

    fn export_binding(&mut self, row: VolRow) {
        let Some(mut cfg) = row.config.clone() else {
            return;
        };
        if cfg.bitlocker_id.is_none() {
            cfg.bitlocker_id = row.bitlocker_id.clone();
        }
        let file = format!(
            "FidoClavio-{}-binding.json",
            row.mount.trim_end_matches(':')
        );
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export binding")
            .set_file_name(file.as_str())
            .add_filter("FidoClavio binding", &["json"])
            .save_file()
        else {
            return;
        };
        match config::export_to(&cfg, &path) {
            Ok(()) => self.message(
                "Binding exported",
                format!(
                    "Saved to {}.\n\nThe file is useless without your security key, PIN and touch, \
                     so it's safe to keep a copy elsewhere.\n\nOn another computer: select the drive \
                     and click \"Import binding\".",
                    path.display()
                ),
                false,
            ),
            Err(e) => self.message("Export failed", format!("{e:#}"), true),
        }
    }

    fn import_binding(&mut self, row: VolRow) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Import binding")
            .add_filter("FidoClavio binding", &["json"])
            .pick_file()
        else {
            return;
        };
        let result = (|| -> anyhow::Result<()> {
            let mut cfg = config::import_from(&path)?;
            if let (Some(a), Some(b)) = (cfg.bitlocker_id.as_deref(), row.bitlocker_id.as_deref()) {
                if a != b {
                    anyhow::bail!("This binding belongs to a different drive.");
                }
            }
            cfg.volume_id = row.volume_id.clone();
            if cfg.bitlocker_id.is_none() {
                cfg.bitlocker_id = row.bitlocker_id.clone();
            }
            config::save(&cfg)
        })();
        match result {
            Ok(()) => {
                self.message(
                    "Binding imported",
                    format!(
                        "You can now unlock drive {} with your security key.",
                        row.mount
                    ),
                    false,
                );
                self.refresh();
            }
            Err(e) => self.message("Import failed", format!("{e:#}"), true),
        }
    }

    fn rename_key(&mut self, vol: &VolRow, idx: usize, name: &str) {
        let result = (|| -> anyhow::Result<()> {
            let mut cfg = config::load_for(&vol.volume_id, vol.bitlocker_id.as_deref())
                .ok_or_else(|| anyhow::anyhow!("Binding file not found."))?;
            if cfg
                .keys
                .iter()
                .enumerate()
                .any(|(i, k)| i != idx && k.name.eq_ignore_ascii_case(name))
            {
                anyhow::bail!("A key named \"{name}\" already exists.");
            }
            let k = cfg
                .keys
                .get_mut(idx)
                .ok_or_else(|| anyhow::anyhow!("Key not found."))?;
            k.name = name.to_string();
            config::save(&cfg)
        })();
        match result {
            Ok(()) => {
                self.status = format!("Key renamed to \"{name}\".");
                self.refresh();
            }
            Err(e) => self.message("Rename failed", format!("{e:#}"), true),
        }
    }

    // ------------------------------------------------------------ background jobs

    fn job_open(&mut self, vol: VolRow, key_idx: usize, pin: String) {
        let Some(entry) = vol
            .config
            .as_ref()
            .and_then(|c| c.keys.get(key_idx))
            .cloned()
        else {
            return;
        };
        self.spawn("Touch your key", move |_| {
            let pin = Zeroizing::new(pin);
            let vp = keyops::get_volume_password(&entry, &pin)?;
            bitlocker::unlock(&vol.mount, &crypto::to_passphrase(&vp))?;
            // Older bindings: remember the BitLocker ID so the file also works on other computers.
            if let (Some(mut cfg), Some(bid)) = (vol.config.clone(), vol.bitlocker_id.clone()) {
                if cfg.bitlocker_id.is_none() {
                    cfg.bitlocker_id = Some(bid);
                    let _ = config::save(&cfg);
                }
            }
            Ok(JobResult::Done {
                status: format!("{} unlocked.", vol.mount),
                next: None,
                refresh: true,
            })
        });
    }

    fn job_encrypt(&mut self, vol: VolRow, name: String, pin: String) {
        self.spawn("Touch your key", move |p| {
            let pin = Zeroizing::new(pin);
            let vp = Zeroizing::new(crypto::random_bytes(32));
            let entry = keyops::enroll(&name, &pin, &vp, p)?;
            let mut cfg = VolumeConfig {
                version: 1,
                volume_id: vol.volume_id.clone(),
                bitlocker_id: None,
                created: config::now(),
                keys: vec![entry],
            };
            config::save(&cfg)?; // saved BEFORE BitLocker is turned on

            p.report("Turning on BitLocker…");
            let recovery = bitlocker::enable(&vol.mount, &crypto::to_passphrase(&vp))?;
            cfg.bitlocker_id = bitlocker::bitlocker_id(&vol.mount);
            let _ = config::save(&cfg);
            Ok(JobResult::Done {
                status: format!("Encryption of {} started.", vol.mount),
                next: Some(Step::Recovery {
                    drive: vol.mount.clone(),
                    key: recovery,
                    confirmed: false,
                    note: None,
                }),
                refresh: true,
            })
        });
    }

    fn job_get_current(&mut self, vol: VolRow, name: String, key_idx: usize, pin: String) {
        let Some(entry) = vol
            .config
            .as_ref()
            .and_then(|c| c.keys.get(key_idx))
            .cloned()
        else {
            return;
        };
        self.spawn("Touch your current key", move |_| {
            let pin = Zeroizing::new(pin);
            let vp = keyops::get_volume_password(&entry, &pin)?;
            Ok(JobResult::Done {
                status: "Current key confirmed.".into(),
                next: Some(Step::SwapKey { vol, name, vp }),
                refresh: false,
            })
        });
    }

    fn job_add_new(&mut self, vol: VolRow, name: String, vp: Zeroizing<Vec<u8>>, pin: String) {
        self.spawn("Touch your new key", move |p| {
            let pin = Zeroizing::new(pin);
            let entry = keyops::enroll(&name, &pin, &vp, p)?;
            let mut cfg = config::load_for(&vol.volume_id, vol.bitlocker_id.as_deref())
                .or(vol.config.clone())
                .ok_or_else(|| anyhow::anyhow!("Binding file not found."))?;
            cfg.keys.push(entry);
            config::save(&cfg)?;
            Ok(JobResult::Done {
                status: format!("Key \"{name}\" added."),
                next: Some(Step::Message {
                    title: "Key added".into(),
                    text: format!(
                        "\"{name}\" is now linked to drive {}. Linked keys: {}.",
                        vol.mount,
                        cfg.keys.len()
                    ),
                    error: false,
                }),
                refresh: true,
            })
        });
    }

    fn job_relink(
        &mut self,
        vol: VolRow,
        name: String,
        recovery: Option<Zeroizing<String>>,
        pin: String,
    ) {
        self.spawn("Touch your key", move |p| {
            let pin = Zeroizing::new(pin);
            if let Some(code) = &recovery {
                p.report("Unlocking with the recovery key…");
                bitlocker::unlock_with_recovery(&vol.mount, code)?;
            }
            let vp = Zeroizing::new(crypto::random_bytes(32));
            let entry = keyops::enroll(&name, &pin, &vp, p)?;
            let cfg = VolumeConfig {
                version: 1,
                volume_id: vol.volume_id.clone(),
                bitlocker_id: vol
                    .bitlocker_id
                    .clone()
                    .or_else(|| bitlocker::bitlocker_id(&vol.mount)),
                created: config::now(),
                keys: vec![entry],
            };
            config::save_pending(&cfg)?;
            p.report("Setting a new drive password…");
            if let Err(e) =
                bitlocker::replace_password(&vol.mount, None, &crypto::to_passphrase(&vp))
            {
                config::discard_pending(&vol.volume_id);
                return Err(e);
            }
            config::commit_pending(&vol.volume_id)?;
            Ok(JobResult::Done {
                status: format!("\"{name}\" linked to {}.", vol.mount),
                next: Some(Step::Message {
                    title: "Key linked".into(),
                    text: format!(
                        "\"{name}\" now unlocks drive {}. The drive is unlocked.\n\n\
                         Add a backup key too, so you don't depend on a single key.",
                        vol.mount
                    ),
                    error: false,
                }),
                refresh: true,
            })
        });
    }

    fn revoke_pin_step(vol: VolRow, st: Box<RevokeState>) -> Step {
        let idx = st.remaining[st.pos];
        let name = vol.key_name(idx);
        let total = st.remaining.len();
        let title = if total > 1 {
            format!(
                "Remove key · confirm \"{name}\" ({} of {total})",
                st.pos + 1
            )
        } else {
            format!("Remove key · confirm \"{name}\"")
        };
        let prompt = if st.pos == 0 {
            format!("Plug in \"{name}\" (a key you're keeping) and enter its PIN.")
        } else {
            format!("Unplug the previous key, plug in \"{name}\" and enter its PIN.")
        };
        Step::AskPin {
            vol,
            action: PinAction::Revoke(st),
            title,
            prompt,
            pin: String::new(),
            key_idx: idx,
        }
    }

    fn job_revoke(&mut self, vol: VolRow, mut st: Box<RevokeState>, pin: String) {
        self.spawn("Touch your key", move |p| {
            let pin = Zeroizing::new(pin);
            let cfg = vol
                .config
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Binding file not found."))?;
            let idx = st.remaining[st.pos];
            let entry = cfg
                .keys
                .get(idx)
                .ok_or_else(|| anyhow::anyhow!("Key not found."))?;
            let secret = keyops::secret_for(entry, &pin)?;
            let vp = crypto::unwrap(entry, &secret)?;
            let mismatch = st.old_vp.as_ref().map(|o| o.as_slice() != vp.as_slice());
            match mismatch {
                None => st.old_vp = Some(vp),
                Some(false) => {}
                Some(true) => anyhow::bail!("This key belongs to a different drive password."),
            }
            st.collected.push((idx, secret));
            st.pos += 1;

            if st.pos < st.remaining.len() {
                return Ok(JobResult::Done {
                    status: "Key confirmed.".into(),
                    next: Some(Self::revoke_pin_step(vol, st)),
                    refresh: false,
                });
            }

            // All remaining keys confirmed: new password, re-wrap, swap on the drive.
            p.report("Setting a new drive password…");
            let old_vp = st.old_vp.take().expect("set above");
            let new_vp = Zeroizing::new(crypto::random_bytes(32));
            let mut keys = Vec::new();
            for (i, secret) in &st.collected {
                keys.push(keyops::rewrap(&cfg.keys[*i], secret, &new_vp)?);
            }
            let removed = cfg.keys[st.remove_idx].name.clone();
            let new_cfg = VolumeConfig {
                version: cfg.version,
                volume_id: vol.volume_id.clone(),
                bitlocker_id: cfg.bitlocker_id.clone().or(vol.bitlocker_id.clone()),
                created: cfg.created.clone(),
                keys,
            };
            config::save_pending(&new_cfg)?;
            let old_pass = crypto::to_passphrase(&old_vp);
            if let Err(e) = bitlocker::replace_password(
                &vol.mount,
                Some(old_pass.as_str()),
                &crypto::to_passphrase(&new_vp),
            ) {
                config::discard_pending(&vol.volume_id);
                return Err(e);
            }
            config::commit_pending(&vol.volume_id)?;
            Ok(JobResult::Done {
                status: format!("Key \"{removed}\" removed."),
                next: Some(Step::Message {
                    title: "Key removed".into(),
                    text: format!(
                        "\"{removed}\" can no longer unlock drive {} — even with an old copy of \
                         the binding file. The drive got a new password and the remaining keys \
                         were re-linked.\n\nYour BitLocker recovery key still works.",
                        vol.mount
                    ),
                    error: false,
                }),
                refresh: true,
            })
        });
    }

    fn job_remove_protection(&mut self, vol: VolRow) {
        self.spawn(
            &format!("Turning off BitLocker on {}…", vol.mount),
            move |_| {
                bitlocker::disable(&vol.mount)?;
                config::delete(&vol.volume_id);
                Ok(JobResult::Done {
                    status: format!("Decrypting {}…", vol.mount),
                    next: Some(Step::Message {
                        title: "Protection removed".into(),
                        text: format!(
                        "Windows is decrypting drive {} in the background — you can keep using it. \
                         The FidoClavio binding was deleted.",
                        vol.mount
                    ),
                        error: false,
                    }),
                    refresh: true,
                })
            },
        );
    }

    fn job_save_settings(&mut self, draft: Settings) {
        let before = self.settings.lock().map(|s| s.clone()).unwrap_or_default();
        if let Ok(mut s) = self.settings.lock() {
            *s = draft.clone();
        }
        self.spawn("Saving settings…", move |_| {
            settings::save(&draft)?;
            if draft.start_with_windows != before.start_with_windows {
                settings::apply_autostart(draft.start_with_windows)?;
            }
            Ok(JobResult::Done {
                status: "Settings saved.".into(),
                next: None,
                refresh: false,
            })
        });
    }

    // ------------------------------------------------------------ layout

    fn ui_header(&self, ctx: &egui::Context, enabled: bool, action: &mut Option<Action>) {
        egui::TopBottomPanel::top("menubar")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(18.0, 12.0))
                    .stroke(Stroke::new(1.0, theme::BORDER)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    theme::mark(ui, 30.0);
                    ui.add_space(4.0);
                    theme::wordmark(ui, 19.0);
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("BitLocker + FIDO2")
                            .size(13.0)
                            .color(theme::INK_SOFT),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::ghost(ui, "⚙  Settings", enabled).clicked() {
                            *action = Some(Action::Settings);
                        }
                        if theme::ghost(ui, "🔑  Check key", enabled).clicked() {
                            *action = Some(Action::CheckKey);
                        }
                        if theme::ghost(ui, "⟳  Refresh", enabled).clicked() {
                            *action = Some(Action::Refresh);
                        }
                    });
                });
            });
    }

    fn ui_status(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(18.0, 8.0))
                    .stroke(Stroke::new(1.0, theme::BORDER)),
            )
            .show(ctx, |ui| theme::hint(ui, &self.status));
    }

    fn ui_sidebar(&mut self, ctx: &egui::Context, enabled: bool, action: &mut Option<Action>) {
        let mut clicked: Option<String> = None;
        let mut open_now = false;
        egui::SidePanel::left("side")
            .exact_width(280.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_SOFT)
                    .inner_margin(Margin::same(16.0))
                    .stroke(Stroke::new(1.0, theme::BORDER)),
            )
            .show(ctx, |ui| {
                theme::section_title(ui, "Drives");
                ui.add_space(4.0);
                ui.add_enabled_ui(enabled, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for r in &self.rows {
                            let selected = self.selected.as_deref() == Some(r.volume_id.as_str());
                            let resp = egui::Frame::none()
                                .fill(if selected {
                                    theme::BG
                                } else {
                                    egui::Color32::TRANSPARENT
                                })
                                .stroke(Stroke::new(
                                    1.0,
                                    if selected {
                                        theme::BRAND
                                    } else {
                                        theme::BORDER
                                    },
                                ))
                                .rounding(8.0)
                                .shadow(if selected {
                                    theme::shadow_sm()
                                } else {
                                    Default::default()
                                })
                                .inner_margin(Margin::same(12.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        theme::drive_badge(ui, &r.mount, 40.0, r.tone());
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            ui.label(
                                                RichText::new(format!("Drive {}", r.mount))
                                                    .size(15.5)
                                                    .strong(),
                                            );
                                            ui.label(
                                                RichText::new(r.type_name)
                                                    .size(12.5)
                                                    .color(theme::INK_SOFT),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| theme::chip(ui, r.short_state(), r.tone()),
                                        );
                                    });
                                })
                                .response
                                .interact(egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.clicked() {
                                clicked = Some(r.volume_id.clone());
                            }
                            if resp.double_clicked() && r.locked && r.has_config() {
                                clicked = Some(r.volume_id.clone());
                                open_now = true;
                            }
                            ui.add_space(6.0);
                        }
                        if self.rows.is_empty() && !self.busy {
                            ui.add_space(12.0);
                            theme::hint(ui, "Plug in a USB drive and click Refresh.");
                        }
                    });
                });
            });
        if let Some(id) = clicked {
            self.selected = Some(id);
            if open_now {
                *action = Some(Action::Open);
            }
        }
    }

    fn ui_details(&self, ctx: &egui::Context, enabled: bool, action: &mut Option<Action>) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(28.0, 24.0)),
            )
            .show(ctx, |ui| {
                let Some(r) = self.selected_row() else {
                    ui.add_space(60.0);
                    ui.vertical_centered(|ui| {
                        theme::mark(ui, 56.0);
                        ui.add_space(12.0);
                        ui.label(RichText::new("No drive selected").size(17.0).strong());
                        theme::hint(ui, "Plug in a USB drive — it will appear on the left.");
                    });
                    return;
                };

                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        self.ui_drive(ui, r, action);
                    });
                });
            });
    }

    fn ui_drive(&self, ui: &mut egui::Ui, r: &VolRow, action: &mut Option<Action>) {
        // Title
        ui.horizontal(|ui| {
            theme::drive_badge(ui, &r.mount, 56.0, r.tone());
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(
                    RichText::new(format!("Drive {}", r.mount))
                        .size(24.0)
                        .strong(),
                );
                ui.horizontal(|ui| {
                    theme::chip(ui, r.short_state(), r.tone());
                    ui.label(RichText::new(r.type_name).size(13.0).color(theme::INK_SOFT));
                });
            });
        });
        ui.add_space(16.0);

        // Banners
        if r.decrypting {
            theme::banner(
                ui,
                "Windows is decrypting this drive and turning BitLocker off. You can keep using \
                 it — the progress updates automatically.",
                theme::INFO,
            );
            ui.add_space(8.0);
        } else if r.not_encrypted {
            theme::banner(
                ui,
                "This drive isn't encrypted. Click \"Encrypt\" to protect it with your security key.",
                theme::INFO,
            );
            ui.add_space(8.0);
        } else if r.protected && !r.has_config() {
            theme::banner(
                ui,
                "This drive is protected by BitLocker, but there's no FidoClavio binding on this \
                 computer. Import a binding you exported earlier, or re-link a key using your \
                 BitLocker recovery key.",
                theme::WARNING,
            );
            ui.add_space(8.0);
        } else if r.config.as_ref().is_some_and(|c| c.keys.len() == 1) {
            theme::banner(
                ui,
                "Only one key is linked. Add a backup key — otherwise, if you lose this key, only \
                 the recovery key can unlock the drive.",
                theme::WARNING,
            );
            ui.add_space(8.0);
        }

        // Status
        theme::card(ui, |ui| {
            theme::section_title(ui, "Status");
            ui.add_space(2.0);
            ui.label(RichText::new(&r.state).size(15.0));
            if let Some(p) = r.progress {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let done = if r.decrypting { 100 - p } else { p };
                    theme::meter(ui, done as f32 / 100.0, 260.0, theme::SUCCESS);
                    ui.label(
                        RichText::new(format!("{done}% done"))
                            .size(13.0)
                            .color(theme::INK_SOFT),
                    );
                });
                theme::hint(
                    ui,
                    if r.decrypting {
                        "Decryption runs in the background — you can keep using the drive."
                    } else {
                        "Encryption runs in the background — you can keep using the drive."
                    },
                );
            }
        });
        ui.add_space(10.0);

        // Keys
        if r.has_config() {
            theme::card(ui, |ui| {
                theme::section_title(ui, "Linked security keys");
                ui.add_space(4.0);
                if let Some(cfg) = &r.config {
                    for (i, k) in cfg.keys.iter().enumerate() {
                        ui.horizontal(|ui| {
                            theme::key_icon(ui);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(RichText::new(&k.name).strong());
                                ui.label(
                                    RichText::new(format!("added {}", k.created.replace('T', " ")))
                                        .size(12.5)
                                        .color(theme::INK_SOFT),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::ghost(ui, "Remove", true).clicked() {
                                        *action = Some(Action::RemoveKey(i));
                                    }
                                    if theme::ghost(ui, "Rename", true).clicked() {
                                        *action = Some(Action::RenameKey(i));
                                    }
                                },
                            );
                        });
                    }
                }
            });
            ui.add_space(18.0);
        }

        // Actions
        ui.horizontal_wrapped(|ui| {
            if r.locked && r.has_config() && theme::primary(ui, "🔓  Unlock", true).clicked() {
                *action = Some(Action::Open);
            }
            if r.not_encrypted && theme::primary(ui, "Encrypt…", true).clicked() {
                *action = Some(Action::Encrypt);
            }
            if r.protected && !r.has_config() && !r.decrypting {
                if theme::primary(ui, "Re-link key…", true).clicked() {
                    *action = Some(Action::Relink);
                }
                if theme::secondary(ui, "Import binding…", true).clicked() {
                    *action = Some(Action::Import);
                }
            }
            if r.encrypted_open() {
                if theme::secondary(ui, "🔒  Lock", true).clicked() {
                    *action = Some(Action::Close);
                }
                if r.removable && theme::secondary(ui, "⏏  Lock and eject", true).clicked() {
                    *action = Some(Action::LockEject);
                }
            }
            if r.has_config() {
                if theme::secondary(ui, "+  Add key", true).clicked() {
                    *action = Some(Action::AddKey);
                }
                if theme::secondary(ui, "Export binding…", true).clicked() {
                    *action = Some(Action::Export);
                }
            }
        });

        // Danger zone
        if r.protected && !r.decrypting {
            ui.add_space(22.0);
            theme::card(ui, |ui| {
                theme::section_title(ui, "Danger zone");
                ui.add_space(2.0);
                theme::hint(
                    ui,
                    "Decrypt the drive and delete its binding — for example before you give the \
                     drive away.",
                );
                ui.add_space(4.0);
                let can = r.encrypted_open();
                if theme::danger(ui, "Remove protection…", can).clicked() {
                    *action = Some(Action::RemoveProtection);
                }
                if !can {
                    theme::hint(ui, "Unlock the drive first.");
                }
            });
        }
    }

    // ------------------------------------------------------------ dialogs

    fn show_modal(&mut self, ctx: &egui::Context) {
        let step = std::mem::replace(&mut self.step, Step::None);
        let busy = self.busy;
        let focus = std::mem::take(&mut self.focus_pending);
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let mut next = Step::None;

        match step {
            Step::None => {}

            Step::Message { title, text, error } => {
                let mut close = false;
                modal(ctx, &title, |ui| {
                    if error {
                        theme::banner(ui, &text, theme::BAD);
                    } else {
                        ui.label(text.as_str());
                    }
                    let (ok, _) = dialog_buttons(ui, "OK", true, None);
                    if ok || enter {
                        close = true;
                    }
                });
                if !close {
                    next = Step::Message { title, text, error };
                }
            }

            Step::ConfirmEncrypt { vol } => {
                let mut choice = None;
                modal(ctx, &format!("Encrypt drive {}?", vol.mount), |ui| {
                    ui.label(
                        "The drive will be encrypted with BitLocker (XTS-AES-256) and linked to your \
                         security key. It can then be unlocked only with the key (PIN + touch) or \
                         the BitLocker recovery key.",
                    );
                    ui.add_space(6.0);
                    theme::banner(
                        ui,
                        "Your files stay on the drive, but back up anything important first.",
                        theme::INFO,
                    );
                    let (ok, cancel) = dialog_buttons(ui, "Continue", true, Some("Cancel"));
                    if ok {
                        choice = Some(true);
                    } else if cancel {
                        choice = Some(false);
                    }
                });
                next = match choice {
                    Some(true) => {
                        self.focus_pending = true;
                        Step::AskName {
                            vol,
                            purpose: NamePurpose::Encrypt,
                            name: "Primary".into(),
                            key_idx: 0,
                        }
                    }
                    Some(false) => Step::None,
                    None => Step::ConfirmEncrypt { vol },
                };
            }

            Step::AskName {
                vol,
                purpose,
                mut name,
                key_idx,
            } => {
                let mut choice = None;
                let (title, prompt, ok_text) = match purpose {
                    NamePurpose::Encrypt => ("Key name", "What should this key be called?", "Next"),
                    NamePurpose::AddKey => {
                        ("New key", "What should the new key be called?", "Next")
                    }
                    NamePurpose::Relink => {
                        ("Re-link key", "What should this key be called?", "Next")
                    }
                    NamePurpose::Rename => ("Rename key", "New name for this key:", "Save"),
                };
                modal(ctx, title, |ui| {
                    theme::hint(ui, prompt);
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut name)
                            .desired_width(f32::INFINITY)
                            .margin(vec2(12.0, 10.0)),
                    );
                    if focus {
                        r.request_focus();
                    }
                    let valid = !name.trim().is_empty();
                    let (ok, cancel) = dialog_buttons(ui, ok_text, valid, Some("Cancel"));
                    if ok || (enter && valid) {
                        choice = Some(true);
                    } else if cancel {
                        choice = Some(false);
                    }
                });
                next = match choice {
                    Some(false) => Step::None,
                    None => Step::AskName {
                        vol,
                        purpose,
                        name,
                        key_idx,
                    },
                    Some(true) => {
                        let name = name.trim().to_string();
                        self.focus_pending = true;
                        let duplicate = vol.key_names().iter().enumerate().any(|(i, k)| {
                            k.eq_ignore_ascii_case(&name)
                                && !(purpose == NamePurpose::Rename && i == key_idx)
                        });
                        match purpose {
                            _ if duplicate && purpose != NamePurpose::Encrypt && purpose != NamePurpose::Relink => Step::Message {
                                title: title.into(),
                                text: format!("A key named \"{name}\" already exists."),
                                error: true,
                            },
                            NamePurpose::Rename => {
                                self.rename_key(&vol, key_idx, &name);
                                std::mem::replace(&mut self.step, Step::None)
                            }
                            NamePurpose::Encrypt => Step::AskPin {
                                title: "Key PIN".into(),
                                prompt: format!(
                                    "Plug in \"{name}\" and enter its PIN. You'll touch the key twice."
                                ),
                                vol,
                                action: PinAction::Encrypt { name },
                                pin: String::new(),
                                key_idx: 0,
                            },
                            NamePurpose::AddKey => Step::AskPin {
                                title: "Step 1 of 2 · current key".into(),
                                prompt: "Plug in a key that's already linked and enter its PIN.".into(),
                                vol,
                                action: PinAction::AddCurrent { name },
                                pin: String::new(),
                                key_idx: 0,
                            },
                            NamePurpose::Relink => {
                                if vol.locked {
                                    Step::AskRecovery {
                                        vol,
                                        name,
                                        code: String::new(),
                                    }
                                } else {
                                    Step::AskPin {
                                        title: "Re-link key".into(),
                                        prompt: format!(
                                            "Plug in \"{name}\" and enter its PIN. You'll touch the key twice."
                                        ),
                                        vol,
                                        action: PinAction::Relink {
                                            name,
                                            recovery: None,
                                        },
                                        pin: String::new(),
                                        key_idx: 0,
                                    }
                                }
                            }
                        }
                    }
                };
            }

            Step::AskRecovery {
                vol,
                name,
                mut code,
            } => {
                let mut choice = None;
                modal(ctx, "BitLocker recovery key", |ui| {
                    theme::hint(
                        ui,
                        "Enter the 48-digit recovery key you saved when the drive was encrypted.",
                    );
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut code)
                            .hint_text("000000-000000-000000-000000-000000-000000-000000-000000")
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .margin(vec2(12.0, 10.0)),
                    );
                    if focus {
                        r.request_focus();
                    }
                    let digits = code.chars().filter(|c| c.is_ascii_digit()).count();
                    if digits > 0 && digits != 48 {
                        theme::hint(ui, &format!("{digits} of 48 digits"));
                    }
                    let valid = digits == 48;
                    let (ok, cancel) = dialog_buttons(ui, "Next", valid, Some("Cancel"));
                    if ok || (enter && valid) {
                        choice = Some(true);
                    } else if cancel {
                        choice = Some(false);
                    }
                });
                next = match choice {
                    None => Step::AskRecovery { vol, name, code },
                    Some(false) => Step::None,
                    Some(true) => {
                        let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
                        let formatted = digits
                            .as_bytes()
                            .chunks(6)
                            .map(|c| String::from_utf8_lossy(c).into_owned())
                            .collect::<Vec<_>>()
                            .join("-");
                        let _ = Zeroizing::new(code);
                        self.focus_pending = true;
                        Step::AskPin {
                            title: "Re-link key".into(),
                            prompt: format!(
                                "Plug in \"{name}\" and enter its PIN. You'll touch the key twice."
                            ),
                            vol,
                            action: PinAction::Relink {
                                name,
                                recovery: Some(Zeroizing::new(formatted)),
                            },
                            pin: String::new(),
                            key_idx: 0,
                        }
                    }
                };
            }

            Step::AskPin {
                vol,
                action,
                title,
                prompt,
                mut pin,
                mut key_idx,
            } => {
                let mut choice = None;
                let names = vol.key_names();
                let choose_key = matches!(action, PinAction::Open | PinAction::AddCurrent { .. })
                    && names.len() > 1;
                let ok_text = match &action {
                    PinAction::Open => "Unlock",
                    PinAction::Revoke(_) => "Confirm",
                    _ => "Continue",
                };
                modal(ctx, &title, |ui| {
                    if choose_key {
                        theme::section_title(ui, "Which key is plugged in");
                        egui::ComboBox::from_id_salt("key_select")
                            .width(ui.available_width())
                            .selected_text(names.get(key_idx).cloned().unwrap_or_default())
                            .show_ui(ui, |ui| {
                                for (i, n) in names.iter().enumerate() {
                                    ui.selectable_value(&mut key_idx, i, n.as_str());
                                }
                            });
                        ui.add_space(6.0);
                    }
                    theme::hint(ui, &prompt);
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut pin)
                            .password(true)
                            .hint_text("PIN")
                            .desired_width(f32::INFINITY)
                            .margin(vec2(12.0, 10.0)),
                    );
                    if focus {
                        r.request_focus();
                    }
                    let valid = pin.chars().count() >= 4 && !busy;
                    let (ok, cancel) = dialog_buttons(ui, ok_text, valid, Some("Cancel"));
                    if ok || (enter && valid) {
                        choice = Some(true);
                    } else if cancel {
                        choice = Some(false);
                    }
                });
                match choice {
                    None => {
                        next = Step::AskPin {
                            vol,
                            action,
                            title,
                            prompt,
                            pin,
                            key_idx,
                        }
                    }
                    Some(false) => {
                        let _ = Zeroizing::new(pin);
                    }
                    Some(true) => match action {
                        PinAction::Open => self.job_open(vol, key_idx, pin),
                        PinAction::Encrypt { name } => self.job_encrypt(vol, name, pin),
                        PinAction::AddCurrent { name } => {
                            self.job_get_current(vol, name, key_idx, pin)
                        }
                        PinAction::AddNew { name, vp } => self.job_add_new(vol, name, vp, pin),
                        PinAction::Relink { name, recovery } => {
                            self.job_relink(vol, name, recovery, pin)
                        }
                        PinAction::Revoke(st) => self.job_revoke(vol, st, pin),
                    },
                }
            }

            Step::SwapKey { vol, name, vp } => {
                let mut choice = None;
                modal(ctx, "Step 2 of 2 · new key", |ui| {
                    ui.horizontal(|ui| {
                        theme::key_icon(ui);
                        ui.label(format!(
                            "Unplug the current key and plug in the new one — \"{name}\"."
                        ));
                    });
                    let (ok, cancel) = dialog_buttons(ui, "Next", true, Some("Cancel"));
                    if ok || enter {
                        choice = Some(true);
                    } else if cancel {
                        choice = Some(false);
                    }
                });
                next = match choice {
                    None => Step::SwapKey { vol, name, vp },
                    Some(false) => Step::None,
                    Some(true) => {
                        self.focus_pending = true;
                        Step::AskPin {
                            title: "Step 2 of 2 · new key".into(),
                            prompt: format!(
                                "PIN of the new key \"{name}\". You'll touch the key twice."
                            ),
                            vol,
                            action: PinAction::AddNew { name, vp },
                            pin: String::new(),
                            key_idx: 0,
                        }
                    }
                };
            }

            Step::ConfirmRevoke { vol, remove_idx } => {
                let mut choice = None;
                let removed = vol.key_name(remove_idx);
                let remaining: Vec<usize> = (0..vol.key_names().len())
                    .filter(|i| *i != remove_idx)
                    .collect();
                let keep_names: Vec<String> = remaining.iter().map(|i| vol.key_name(*i)).collect();
                modal(ctx, &format!("Remove \"{removed}\"?"), |ui| {
                    ui.label(format!(
                        "FidoClavio will set a new password on drive {} and re-link the keys you \
                         keep. After that, \"{removed}\" can't unlock the drive — even if someone \
                         has a copy of the binding file.",
                        vol.mount
                    ));
                    ui.add_space(6.0);
                    theme::banner(
                        ui,
                        &format!(
                            "You'll need to plug in and confirm each key you keep: {}.",
                            keep_names.join(", ")
                        ),
                        theme::INFO,
                    );
                    ui.add_space(14.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::danger(ui, "Remove key", true).clicked() {
                            choice = Some(true);
                        }
                        if theme::secondary(ui, "Cancel", true).clicked() {
                            choice = Some(false);
                        }
                    });
                });
                next = match choice {
                    None => Step::ConfirmRevoke { vol, remove_idx },
                    Some(false) => Step::None,
                    Some(true) => {
                        self.focus_pending = true;
                        Self::revoke_pin_step(
                            vol,
                            Box::new(RevokeState {
                                remove_idx,
                                remaining,
                                pos: 0,
                                collected: Vec::new(),
                                old_vp: None,
                            }),
                        )
                    }
                };
            }

            Step::ConfirmRemoveProtection { vol } => {
                let mut choice = None;
                modal(
                    ctx,
                    &format!("Remove protection from {}?", vol.mount),
                    |ui| {
                        ui.label(
                        "BitLocker will be turned off and Windows will decrypt the drive. Its \
                         FidoClavio binding will be deleted. Anyone will be able to read the drive.",
                    );
                        ui.add_space(14.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::danger(ui, "Remove protection", true).clicked() {
                                choice = Some(true);
                            }
                            if theme::secondary(ui, "Cancel", true).clicked() {
                                choice = Some(false);
                            }
                        });
                    },
                );
                next = match choice {
                    None => Step::ConfirmRemoveProtection { vol },
                    Some(false) => Step::None,
                    Some(true) => {
                        self.job_remove_protection(vol);
                        Step::None
                    }
                };
            }

            Step::KeyInfo(info) => {
                let mut close = false;
                modal(ctx, "Security key", |ui| {
                    if info.pin_retries.is_some_and(|r| r <= 3) {
                        theme::banner(
                            ui,
                            &format!(
                                "Only {} PIN attempt(s) left. After that the key locks and has to \
                                 be reset — and every drive linked only to it can be unlocked \
                                 only with its recovery key.",
                                info.pin_retries.unwrap_or(0)
                            ),
                            theme::BAD,
                        );
                        ui.add_space(6.0);
                    }
                    if !info.hmac_secret {
                        theme::banner(
                            ui,
                            "This key doesn't support hmac-secret, so it can't be used with FidoClavio.",
                            theme::BAD,
                        );
                        ui.add_space(6.0);
                    } else if info.pin_set == Some(false) {
                        theme::banner(
                            ui,
                            "This key has no PIN. Set one with the Token2 tool before using it.",
                            theme::WARNING,
                        );
                        ui.add_space(6.0);
                    }
                    theme::card(ui, |ui| {
                        egui::Grid::new("keyinfo")
                            .num_columns(2)
                            .spacing([24.0, 8.0])
                            .show(ui, |ui| {
                                let row = |ui: &mut egui::Ui, k: &str, v: String| {
                                    ui.label(RichText::new(k).color(theme::INK_SOFT));
                                    ui.label(RichText::new(v).strong());
                                    ui.end_row();
                                };
                                let yes_no =
                                    |b: bool| (if b { "✓ Yes" } else { "✕ No" }).to_string();
                                row(ui, "Model", info.product.clone());
                                row(
                                    ui,
                                    "Firmware",
                                    info.firmware.clone().unwrap_or_else(|| "—".into()),
                                );
                                row(ui, "FIDO versions", info.versions.join(", "));
                                row(ui, "hmac-secret", yes_no(info.hmac_secret));
                                row(
                                    ui,
                                    "PIN set",
                                    info.pin_set.map(yes_no).unwrap_or_else(|| "—".into()),
                                );
                                row(
                                    ui,
                                    "PIN attempts left",
                                    info.pin_retries
                                        .map(|r| r.to_string())
                                        .unwrap_or_else(|| "—".into()),
                                );
                            });
                    });
                    let (ok, _) = dialog_buttons(ui, "Close", true, None);
                    if ok || enter {
                        close = true;
                    }
                });
                if !close {
                    next = Step::KeyInfo(info);
                }
            }

            Step::Settings { mut draft } => {
                let mut choice = None;
                modal(ctx, "Settings", |ui| {
                    theme::section_title(ui, "Lock drives automatically");
                    ui.checkbox(
                        &mut draft.lock_on_key_removal,
                        "When the security key is unplugged",
                    );
                    ui.checkbox(
                        &mut draft.lock_on_session_lock,
                        "When Windows is locked (Win+L) or wakes from sleep",
                    );
                    ui.horizontal(|ui| {
                        ui.label("After");
                        ui.add(egui::DragValue::new(&mut draft.idle_lock_minutes).range(0..=240));
                        ui.label("minutes without activity (0 = off)");
                    });
                    theme::hint(
                        ui,
                        "Unsaved changes in files that are open from the drive may be lost.",
                    );
                    ui.add_space(8.0);
                    theme::section_title(ui, "Background");
                    ui.checkbox(
                        &mut draft.start_with_windows,
                        "Start with Windows (in the tray)",
                    );
                    ui.checkbox(
                        &mut draft.close_to_tray,
                        "Keep running in the tray when the window is closed",
                    );
                    ui.checkbox(
                        &mut draft.prompt_on_insert,
                        "Ask to unlock when a protected drive is plugged in",
                    );
                    ui.checkbox(
                        &mut draft.notify_encryption_done,
                        "Notify when encryption or decryption finishes",
                    );
                    let (ok, cancel) = dialog_buttons(ui, "Save", !busy, Some("Cancel"));
                    if ok {
                        choice = Some(true);
                    } else if cancel {
                        choice = Some(false);
                    }
                });
                match choice {
                    None => next = Step::Settings { draft },
                    Some(false) => {}
                    Some(true) => self.job_save_settings(draft),
                }
            }

            Step::Recovery {
                drive,
                key,
                mut confirmed,
                mut note,
            } => {
                let mut done = false;
                modal(ctx, &format!("Recovery key · {drive}"), |ui| {
                    theme::banner(
                        ui,
                        "Write this key down and keep it somewhere safe. It unlocks the drive if \
                         your security keys are lost or the binding file is deleted. Without it — \
                         and without your keys — the data can't be recovered.",
                        theme::WARNING,
                    );
                    ui.add_space(8.0);
                    egui::Frame::none()
                        .fill(theme::BG_SOFT)
                        .stroke(Stroke::new(1.0, theme::BORDER))
                        .rounding(8.0)
                        .inner_margin(Margin::symmetric(14.0, 14.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new(&key).monospace().size(17.0).strong());
                            });
                        });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if theme::secondary(ui, "Copy", true).clicked() {
                            ui.output_mut(|o| o.copied_text = key.clone());
                            note = Some("Copied to the clipboard.".into());
                        }
                        if theme::secondary(ui, "Save to desktop", true).clicked() {
                            note = Some(save_recovery_file(&drive, &key));
                        }
                    });
                    if let Some(n) = &note {
                        theme::hint(ui, n);
                    }
                    theme::hint(ui, "Don't keep the file on this computer or on this drive.");
                    ui.add_space(4.0);
                    ui.checkbox(&mut confirmed, "I've saved the recovery key");
                    let (ok, _) = dialog_buttons(ui, "Done", confirmed, None);
                    if ok {
                        done = true;
                    }
                });
                next = if done {
                    Step::Message {
                        title: "Encryption started".into(),
                        text: format!(
                            "Drive {drive} is being encrypted in the background — you can keep \
                             using it.\n\nAdd a backup key now: \"Add key\"."
                        ),
                        error: false,
                    }
                } else {
                    Step::Recovery {
                        drive,
                        key,
                        confirmed,
                        note,
                    }
                };
            }
        }

        // Unless a job or action has already set a new step this frame, use the computed one.
        if matches!(self.step, Step::None) {
            self.step = next;
        }
    }
}

impl eframe::App for FidoApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Exit from the tray menu / close to tray
        if self.quit.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if ctx.input(|i| i.viewport().close_requested()) {
            let to_tray = self
                .settings
                .lock()
                .map(|s| s.close_to_tray)
                .unwrap_or(false);
            if to_tray && self.tray.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }

        self.poll();
        // While a drive is encrypting or decrypting, re-read its progress every 5 s.
        let in_progress = self
            .rows
            .iter()
            .any(|r| r.progress.is_some() || r.decrypting);
        if self.busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if in_progress {
            if matches!(self.step, Step::None)
                && self.last_refresh.elapsed() >= Duration::from_secs(5)
            {
                self.refresh();
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        let modal_open = !matches!(self.step, Step::None);
        let enabled = !self.busy && !modal_open;
        let mut action: Option<Action> = None;

        self.ui_header(ctx, enabled, &mut action);
        self.ui_status(ctx);
        self.ui_sidebar(ctx, enabled, &mut action);
        self.ui_details(ctx, enabled, &mut action);

        if let Some(a) = action {
            self.handle_action(a);
        }
        self.show_modal(ctx);

        let hint = self.hint.lock().map(|h| h.clone()).unwrap_or_default();
        if self.busy && !hint.is_empty() {
            theme::busy_overlay(ctx, &hint);
        }
    }
}

// ---------------------------------------------------------------- helpers

fn modal(ctx: &egui::Context, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    theme::dim_panels(ctx);
    egui::Window::new(title)
        .id(egui::Id::new("fidoclavio_modal"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .frame(
            egui::Frame::none()
                .fill(theme::BG)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .rounding(12.0)
                .shadow(theme::shadow_dialog())
                .inner_margin(Margin::same(24.0)),
        )
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(title).size(17.0).strong().color(theme::INK));
            ui.add_space(8.0);
            add(ui);
        });
}

/// Dialog buttons on the right: primary (pink) and cancel. Returns (ok, cancel).
fn dialog_buttons(
    ui: &mut egui::Ui,
    ok_text: &str,
    ok_enabled: bool,
    cancel: Option<&str>,
) -> (bool, bool) {
    let mut ok = false;
    let mut c = false;
    ui.add_space(14.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if theme::primary(ui, ok_text, ok_enabled).clicked() {
            ok = true;
        }
        if let Some(t) = cancel {
            if theme::secondary(ui, t, true).clicked() {
                c = true;
            }
        }
    });
    (ok, c)
}

fn save_recovery_file(drive: &str, key: &str) -> String {
    let desktop = std::env::var_os("USERPROFILE")
        .map(|p| std::path::PathBuf::from(p).join("Desktop"))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let date = chrono::Local::now().format("%Y%m%d");
    let path = desktop.join(format!(
        "BitLocker-recovery-{}-{date}.txt",
        drive.trim_end_matches(':')
    ));
    let text = format!(
        "BitLocker recovery key for drive {drive}\r\nCreated: {}\r\n\r\n{key}\r\n",
        config::now()
    );
    match std::fs::write(&path, text) {
        Ok(_) => format!("Saved: {}", path.display()),
        Err(e) => format!("Could not save: {e}"),
    }
}
