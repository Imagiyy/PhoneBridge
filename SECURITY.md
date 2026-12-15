# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| `0.1.x` | Yes |

## Security Architecture Summary

- **Transport security:** Online traffic uses `iroh` QUIC authenticated by pinned Ed25519 endpoint IDs. Offline Bluetooth RFCOMM traffic uses `Noise_IK_25519_AESGCM_SHA256` with X25519 keys exchanged during QR pairing.
- **Pairing:** QR pairing tokens are single-use and expire after 120 seconds.
- **Secret storage:** Desktop identity keys are stored in the system Secret Service (`oo7`); Android stores its identity in app-private storage (`android:allowBackup="false"`).
- **Default-off sensitive capabilities:** `clipboard`, `remote_input`, `file_transfer`, `filesystem_mount`, `calls`, `sms`, and `remote_commands` start disabled for every newly paired device and must be explicitly enabled by the user.
- **No arbitrary shell execution:** Remote commands only execute entries defined locally in `~/.config/phonebridge/commands.json` by validated ID without spawning a shell.
- **Clipboard privacy:** Clipboard bytes are never logged, and entries tagged with `x-kde-passwordManagerHint` are ignored.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately via [GitHub Security Advisories](https://github.com/Imagiyy/PhoneBridge/security/advisories/new). Include:
- Affected component (`phoned`, `phonectl`, `phonebridge-core`, `phonebridge-sync`, `phonebridge-ffi`, or `android`)
- Steps to reproduce or proof of concept
- Potential impact and suggested mitigation if known

We will acknowledge reports promptly and coordinate a fix before public disclosure.

