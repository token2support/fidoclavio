//! BitLocker via the built-in Windows PowerShell BitLocker module.
//! Scripts are passed with -EncodedCommand; passwords only via stdin (never on the command line).

use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::Deserialize;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PsVolume {
    pub mount: String,
    pub device_id: Option<String>,
    pub persistent_id: Option<String>, // BitLocker volume ID, the same on every computer
    pub drive_type: Option<i32>,       // 2 = removable, 3 = fixed
    pub lock_status: Option<String>,
    pub volume_status: Option<String>,
    pub percent: Option<i32>,
    pub protectors: Option<i32>,
}

impl PsVolume {
    /// Volume GUID from DeviceID (\\?\Volume{GUID}\) — binding file name on this computer.
    pub fn volume_id(&self) -> String {
        if let Some(d) = &self.device_id {
            if let (Some(a), Some(b)) = (d.find('{'), d.find('}')) {
                if b > a {
                    return d[a + 1..b].to_lowercase();
                }
            }
            return d.replace(['\\', '?'], "_");
        }
        format!("drive-{}", self.mount.trim_end_matches(':'))
    }

    /// BitLocker ID without braces, lower case; None if the volume is not protected.
    pub fn bitlocker_id(&self) -> Option<String> {
        let s = self
            .persistent_id
            .as_deref()?
            .trim()
            .trim_matches(['{', '}'])
            .to_lowercase();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    pub fn is_locked(&self) -> bool {
        self.lock_status.as_deref() == Some("Locked")
    }
}

fn check_mount(mount: &str) -> Result<()> {
    let b = mount.as_bytes();
    if b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        Ok(())
    } else {
        bail!("Invalid drive letter: {mount}")
    }
}

fn run_ps(script: &str, stdin_lines: &[&str]) -> Result<String> {
    let full = format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; \
         [Console]::OutputEncoding=[Text.Encoding]::UTF8; \
         try {{ {script} }} catch {{ [Console]::Error.WriteLine($_.Exception.Message); exit 1 }}"
    );
    let utf16: Vec<u8> = full.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let encoded = B64.encode(utf16);

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = cmd.spawn().context("Could not start PowerShell")?;
    if let Some(mut stdin) = child.stdin.take() {
        for line in stdin_lines {
            stdin.write_all(line.as_bytes())?;
            stdin.write_all(b"\n")?;
        }
        // stdin is closed when it goes out of scope
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "BitLocker: {}",
            if err.is_empty() {
                "unknown error".into()
            } else {
                err
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Drives with a letter, except the system drive.
pub fn list() -> Result<Vec<PsVolume>> {
    let script = r#"
$sys = $env:SystemDrive
$list = @(Get-BitLockerVolume -ErrorAction SilentlyContinue |
  Where-Object { $_.MountPoint -match '^[A-Za-z]:$' -and $_.MountPoint -ne $sys -and [string]$_.VolumeType -ne 'OperatingSystem' } |
  ForEach-Object {
    $m = $_.MountPoint
    $ev = Get-CimInstance -Namespace 'root\CIMV2\Security\MicrosoftVolumeEncryption' -ClassName Win32_EncryptableVolume -Filter "DriveLetter='$m'" -ErrorAction SilentlyContinue
    $ld = Get-CimInstance -ClassName Win32_LogicalDisk -Filter "DeviceID='$m'" -ErrorAction SilentlyContinue
    [pscustomobject]@{
      mount        = $m
      deviceId     = if ($ev) { [string]$ev.DeviceID } else { $null }
      persistentId = if ($ev) { [string]$ev.PersistentVolumeID } else { $null }
      driveType    = if ($ld) { [int]$ld.DriveType } else { $null }
      lockStatus   = [string]$_.LockStatus
      volumeStatus = [string]$_.VolumeStatus
      percent      = [int]$_.EncryptionPercentage
      protectors   = @($_.KeyProtector).Count
    }
  })
ConvertTo-Json -InputObject $list -Compress -Depth 3
"#;
    let out = run_ps(script, &[])?;
    let text = out.trim().trim_start_matches('\u{feff}');
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut v: Vec<PsVolume> = serde_json::from_str(text)
        .with_context(|| format!("Could not parse the drive list: {text}"))?;
    v.sort_by(|a, b| a.mount.cmp(&b.mount));
    Ok(v)
}

pub fn unlock(mount: &str, passphrase: &str) -> Result<()> {
    check_mount(mount)?;
    let script = format!(
        "$pw=[Console]::In.ReadLine(); $s=ConvertTo-SecureString -String $pw -AsPlainText -Force; \
         Unlock-BitLocker -MountPoint '{mount}' -Password $s | Out-Null"
    );
    run_ps(&script, &[passphrase]).map(|_| ())
}

/// Unlocks with the 48-digit BitLocker recovery key.
pub fn unlock_with_recovery(mount: &str, recovery: &str) -> Result<()> {
    check_mount(mount)?;
    let script = format!(
        "$rk=[Console]::In.ReadLine(); Unlock-BitLocker -MountPoint '{mount}' -RecoveryPassword $rk | Out-Null"
    );
    run_ps(&script, &[recovery]).map(|_| ())
}

pub fn lock(mount: &str) -> Result<()> {
    check_mount(mount)?;
    run_ps(
        &format!("Lock-BitLocker -MountPoint '{mount}' -ForceDismount | Out-Null"),
        &[],
    )
    .map(|_| ())
}

/// Locks the drive and asks Windows to safely eject it.
pub fn lock_and_eject(mount: &str) -> Result<()> {
    check_mount(mount)?;
    let script = format!(
        "Lock-BitLocker -MountPoint '{mount}' -ForceDismount | Out-Null; \
         Start-Sleep -Milliseconds 500; \
         $sh = New-Object -ComObject Shell.Application; \
         $it = $sh.Namespace(17).ParseName('{mount}'); \
         if ($it) {{ $it.InvokeVerb('Eject') }}"
    );
    run_ps(&script, &[]).map(|_| ())
}

/// Turns on BitLocker (XTS-AES-256, used space only) with a password and a recovery key.
/// Returns the recovery key (48 digits).
pub fn enable(mount: &str, passphrase: &str) -> Result<String> {
    check_mount(mount)?;
    let script = format!(
        "$pw=[Console]::In.ReadLine(); $s=ConvertTo-SecureString -String $pw -AsPlainText -Force; \
         Enable-BitLocker -MountPoint '{mount}' -EncryptionMethod XtsAes256 -UsedSpaceOnly -PasswordProtector -Password $s | Out-Null; \
         Add-BitLockerKeyProtector -MountPoint '{mount}' -RecoveryPasswordProtector | Out-Null; \
         $r = (Get-BitLockerVolume -MountPoint '{mount}').KeyProtector | Where-Object {{ [string]$_.KeyProtectorType -eq 'RecoveryPassword' }} | Select-Object -First 1; \
         [Console]::Out.WriteLine('RECOVERY=' + $r.RecoveryPassword)"
    );
    let out = run_ps(&script, &[passphrase])?;
    out.lines()
        .find_map(|l| l.trim().strip_prefix("RECOVERY=").map(str::to_string))
        .filter(|s| !s.is_empty())
        .context("BitLocker is on, but the recovery key could not be read. Run: manage-bde -protectors -get <drive>")
}

/// Replaces the password protector with a new password.
/// `old` unlocks a locked drive first (None = the drive is already unlocked).
/// If adding the new password fails, the old one is restored.
/// A drive that was locked is locked again afterwards.
pub fn replace_password(mount: &str, old: Option<&str>, new: &str) -> Result<()> {
    check_mount(mount)?;
    let script = format!(
        r#"
$old = [Console]::In.ReadLine(); $new = [Console]::In.ReadLine()
$v = Get-BitLockerVolume -MountPoint '{mount}'
$wasLocked = ([string]$v.LockStatus -eq 'Locked')
if ($wasLocked) {{
  if (-not $old) {{ throw 'The drive is locked.' }}
  Unlock-BitLocker -MountPoint '{mount}' -Password (ConvertTo-SecureString $old -AsPlainText -Force) | Out-Null
}}
$pw = @((Get-BitLockerVolume -MountPoint '{mount}').KeyProtector | Where-Object {{ [string]$_.KeyProtectorType -eq 'Password' }})
foreach ($p in $pw) {{ Remove-BitLockerKeyProtector -MountPoint '{mount}' -KeyProtectorId $p.KeyProtectorId | Out-Null }}
try {{
  Add-BitLockerKeyProtector -MountPoint '{mount}' -PasswordProtector -Password (ConvertTo-SecureString $new -AsPlainText -Force) | Out-Null
}} catch {{
  if ($old) {{ Add-BitLockerKeyProtector -MountPoint '{mount}' -PasswordProtector -Password (ConvertTo-SecureString $old -AsPlainText -Force) | Out-Null }}
  throw
}}
if ($wasLocked) {{ Lock-BitLocker -MountPoint '{mount}' -ForceDismount | Out-Null }}
"#
    );
    run_ps(&script, &[old.unwrap_or(""), new]).map(|_| ())
}

/// Turns BitLocker off: Windows decrypts the drive in the background.
pub fn disable(mount: &str) -> Result<()> {
    check_mount(mount)?;
    run_ps(
        &format!("Disable-BitLocker -MountPoint '{mount}' | Out-Null"),
        &[],
    )
    .map(|_| ())
}

/// BitLocker volume ID of a drive (to bind configs across computers).
pub fn bitlocker_id(mount: &str) -> Option<String> {
    list()
        .ok()?
        .into_iter()
        .find(|v| v.mount.eq_ignore_ascii_case(mount))
        .and_then(|v| v.bitlocker_id())
}
