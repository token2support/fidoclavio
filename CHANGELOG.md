# Changelog

## 0.2.1

- Progress of encryption and decryption refreshes automatically every 5 seconds.
- Decryption ("Remove protection") is shown as its own state; actions that don't apply are hidden.
- Notification when decryption finishes.
- App and installer icon.

## 0.2.0

- English interface; installer in English, German, French, Spanish, Italian, Polish and Dutch.
- Remove (revoke) a key with a new drive password and re-linking of the remaining keys.
- Re-link a key with the BitLocker recovery key.
- Export and import bindings; bindings copied from another computer are matched by BitLocker ID.
- Key check: model, firmware, FIDO versions, hmac-secret, PIN attempts left.
- Auto-lock: key unplugged, Windows locked or resumed, idle timeout.
- Tray icon, start with Windows, unlock prompt when a protected drive is plugged in.
- Lock and eject; remove protection; rename keys.
- Renamed from FidoLocker to FidoClavio; old bindings are still read.

## 0.1.0

- First prototype: encrypt a drive with BitLocker, unlock with a FIDO2 key (hmac-secret), add a backup key.
