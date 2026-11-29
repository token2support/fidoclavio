<p align="center">
  <img src="assets/logo/wordmark.svg" alt="FidoClavio" width="420">
</p>

# FidoClavio

**Your BitLocker drives, unlocked by your FIDO2 security key.**

FidoClavio encrypts USB drives and data drives with Windows BitLocker and unlocks them with a
FIDO2 security key — your PIN and a touch, instead of a long password. It's a single Windows
program written in Rust: one `.exe`, no .NET runtime, no extra DLLs.

The name joins **FIDO** (the security-key standard) and **clavis**, Latin for "key".

> [!WARNING]
> This is an experimental proof of concept, NOT a replacement for enterprise disk-encryption suites!
> Test it on a spare drive first, keep a backup key and your BitLocker recovery key.
> Use this tool at your own risk.

## Contents

- [What it does](#what-it-does)
- [What you need](#what-you-need)
- [Getting started](#getting-started)
- [Everyday use](#everyday-use)
- [Backups and moving to another computer](#backups-and-moving-to-another-computer)
- [Several keys at once](#several-keys-at-once)
- [Security model](#security-model)
- [How it works (technical)](#how-it-works-technical)
- [Troubleshooting](#troubleshooting)
- [Building from source](#building-from-source)
- [Project layout](#project-layout)
- [Limits](#limits)

## What it does

- **Encrypts** a USB drive or a data drive with BitLocker (XTS-AES-256) and links it to your security key.
- **Unlocks** it with your key's PIN and a touch. **Locks** it with one click, or **locks and ejects** it.
- **Several keys per drive** — a primary and a backup — which you can rename.
- **Real revocation:** removing a lost key gives the drive a new password, so the lost key is useless
  even next to an old copy of the binding file.
- **Re-link** a key with the BitLocker recovery key if the binding file is gone — no decryption.
- **Export / import** a binding to use the drive on another computer.
- **Key check:** model, firmware, FIDO versions, hmac-secret support, PIN attempts left.
- **Auto-lock** when the key is unplugged, when Windows is locked or wakes from sleep, or after N idle minutes.
- **Tray:** starts with Windows, asks for your PIN when a protected drive is plugged in, and notifies you
  when encryption or decryption finishes.
- **Remove protection:** decrypts a drive and deletes its binding before you hand it over.

The system drive (C:) is never touched.

## What you need

- **Windows 10 or 11, Pro or Enterprise.** BitLocker can't be turned on in the Home edition.
- **A FIDO2 security key** that supports the **hmac-secret** extension (most current keys, for example
  Token2 PIN+), with a **PIN already set**.
- **Administrator rights.** BitLocker and direct access to the key require them; FidoClavio asks for
  elevation when it starts.
- Ideally **a second key** as a backup, and a safe place for the 48-digit recovery key.

## Getting started

1. Download `FidoClavio-Setup-<version>.exe` from [Releases](../../releases) and install it, or use the
   portable `FidoClavio.exe`. The installer isn't code-signed yet, so Windows SmartScreen may warn you:
   **More info → Run anyway**.
2. Start FidoClavio and plug in the drive you want to protect. It appears on the left.
3. Select it and click **Encrypt…**. Name the key, enter its PIN and **touch the key twice**
   (once to link it, once to check the link).
4. **Save the recovery key** that appears — write it down and keep it away from this computer and this drive.
   FidoClavio won't continue until you confirm.
5. Click **Add key** and link a backup key right away.

Encryption runs in the background; you can keep using the drive.

## Everyday use

- **Unlock:** select the drive (or double-click it) → **Unlock** → PIN → touch the key.
- **Lock:** **Lock**, or **Lock and eject** for removable drives.
- **Tray:** closing the window keeps FidoClavio in the tray. Plugging in a protected drive brings up the
  PIN prompt.
- **Auto-lock** and start-up options are in **Settings**.

### Screenshots

![Main window: a locked drive with two linked keys](docs/screenshots/01-drives.png)

| Unlock | Touch your key | Check key |
|---|---|---|
| <img src="docs/screenshots/02-unlock.png" alt="Unlock dialog" width="260"> | <img src="docs/screenshots/03-touch.png" alt="Touch your key" width="260"> | <img src="docs/screenshots/04-key-check.png" alt="Key check" width="260"> |

## Backups and moving to another computer

### The binding file

For each drive, FidoClavio keeps a small binding file in `C:\ProgramData\FidoClavio`. It holds the
drive password, wrapped with your key's secret. It's useless without the physical key, its PIN and a touch,
so it's safe to keep a copy elsewhere.

### Export and import

- **Export binding…** saves the file anywhere you like.
- On another computer, select the drive and click **Import binding…**. Or simply copy the file into
  `C:\ProgramData\FidoClavio` — FidoClavio matches it to the drive by its BitLocker ID.

### If the binding file is lost

Select the drive → **Re-link key…** → enter the 48-digit recovery key → link a key again.
The drive is not decrypted and no data is copied.

## Several keys at once

- **Add key** links another key: plug in an already linked key first, then the new one.
- **Rename** changes a key's label.
- **Remove** revokes a key. FidoClavio asks you to confirm each key you keep, sets a **new drive password**
  and re-links the remaining keys. The removed key can no longer unlock the drive, even with an old copy
  of the binding file. Your recovery key keeps working.

You can't remove the only linked key — add another first, or use **Remove protection**.

## Security model

### Protected against

- **A lost or stolen drive.** Without your key, its PIN and a touch, the drive can't be unlocked —
  in this computer or any other.
- **Guessing.** The drive password is 256 random bits, and the key limits PIN attempts in hardware.
- **A copied binding file.** On its own, it unlocks nothing.
- **A lost key** — after you remove it, it's useless even with an old binding file.

### Not protected against

- **Anything that happens while a drive is unlocked.** Its files are readable by every program on the
  computer, including malware.
- **Malware with administrator rights** on the computer where you unlock the drive.
- **Someone who has your key and knows its PIN.**
- **Someone who finds your recovery key** — it unlocks the drive without any security key.

### Inside the app

- Secrets (the drive password, the key's secret, the PIN) are wiped from memory after use (`zeroize`).
- The drive password is passed to BitLocker through PowerShell's standard input, never on a command line.
- Changing the password is two-phase: the new binding is written first and becomes current only after
  BitLocker accepts the new password, so a failure in between doesn't lock you out.

## How it works (technical)

1. When a drive is encrypted, FidoClavio generates a random 32-byte **volume password** and sets it as the
   drive's BitLocker password protector (as 64 hex characters). Windows adds a **recovery password**.
2. For each security key, FidoClavio creates a credential (`rp.id = bitlocker-fido2.local`) with the
   **hmac-secret** extension and a random 32-byte salt. The key returns the same 32-byte secret for that
   credential and salt — only after **user verification (PIN)** and **user presence (touch)**.
3. That secret → **HKDF-SHA256** → a key that wraps the volume password with **AES-256-GCM**
   (the credential ID is the associated data).
4. Unlocking reverses it: PIN + touch → secret → unwrap → `Unlock-BitLocker`.

A binding file looks like this:

```json
{
  "version": 1,
  "volumeId": "279282c8-0000-0000-0000-a06737000000",
  "bitlockerId": "…",
  "created": "2026-11-28T13:11:04",
  "keys": [
    {
      "name": "Primary",
      "created": "2026-11-28T13:11:04",
      "credId": "<base64>",
      "salt": "<base64, 32 bytes>",
      "nonce": "<base64, 12 bytes>",
      "tag": "<base64, 16 bytes>",
      "wrapped": "<base64, the encrypted volume password>"
    }
  ]
}
```

BitLocker is driven through the built-in PowerShell BitLocker module; the FIDO2 key through
[`ctap-hid-fido2`](https://crates.io/crates/ctap-hid-fido2) (pure Rust); the window through `egui`.

## Troubleshooting

| Problem | What to do |
|---|---|
| "No security key found" | Plug in the key. FidoClavio must run as administrator (it asks for it at start). |
| "Wrong PIN" | Attempts are limited. **Check key** shows how many are left. |
| "Too many wrong PINs in a row" | Unplug the key and plug it in again. |
| "The key doesn't support hmac-secret" | Use a FIDO2 key with hmac-secret support. |
| "This key isn't linked to the selected drive" | Plug in a key that's listed under the drive, or pick the right key in the PIN dialog. |
| Can't turn on BitLocker | You're on Windows Home, or the drive is already encrypted. |
| "Protected by BitLocker, but there's no binding" | Import an exported binding, or **Re-link key…** with the recovery key. |
| A drive isn't listed | The system drive is never shown. Click **Refresh** after plugging a drive in. |
| SmartScreen blocks the installer | **More info → Run anyway**. |

## Building from source

Requirements: [Rust](https://rustup.rs) (MSVC toolchain), Visual Studio Build Tools with the C++ workload,
and [Inno Setup 6](https://jrsoftware.org/isinfo.php) for the installer.

```powershell
winget install Rustlang.Rustup Microsoft.VisualStudio.2022.BuildTools JRSoftware.InnoSetup
```

Then:

```powershell
.\build.cmd                # portable folder: dist\FidoClavio
.\build.cmd -Installer     # + installer\Output\FidoClavio-Setup-<version>.exe
.\build.cmd -Dev           # debug build with a console window
```

`build.ps1` takes the same switches. Pushing to GitHub builds the installer automatically
(`.github/workflows/build.yml`); a `v*` tag attaches it to a release.

## Project layout

```
assets/logo/        mark.svg, wordmark.svg (+ dark), PNG exports, fidoclavio.ico
src/
  main.rs           start-up: single instance, tray start (--tray), window
  app.rs            window and dialogs (egui)
  theme.rs          colours, buttons, cards, drawn icons
  bitlocker.rs      BitLocker through PowerShell
  fido.rs           FIDO2 key: credential, hmac-secret, key info
  keyops.rs         link a key, unwrap and re-wrap the volume password
  crypto.rs         HKDF-SHA256 + AES-256-GCM
  config.rs         binding files, export/import, two-phase save
  monitor.rs        auto-lock, drive insertion, encryption finished
  tray.rs           tray icon and menu
  settings.rs       settings, start with Windows (Task Scheduler)
  win.rs            Win32 helpers
installer/          Inno Setup script and build script
docs/screenshots/   README screenshots
build.rs            exe icon, version info, administrator manifest
build.cmd, build.ps1
```

## Limits

- **Windows only**, and only data drives — not the system drive.
- **BitLocker can't be turned on in Windows Home.**
- **A binding is per computer** unless you export/import it or copy the file.
- **Auto-lock forces the drive closed**: unsaved changes in files open from the drive can be lost.
- **"Wakes from sleep"** is detected after resume, so drives lock right after the computer wakes.
- **USB keys only** — NFC and Bluetooth aren't used.
- **Not code-signed yet** — SmartScreen shows a warning.
- **"FIDO" is a trademark of the FIDO Alliance.** FidoClavio is not affiliated with or certified by it.
