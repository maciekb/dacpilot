# DacPilot

Cross-platform desktop monitor and controller for FiiO DAC/AMP devices (starting with **FiiO BTR17**, FW v1.28) over **Bluetooth LE (GAIA v3)** and **USB HID (Report ID `0x07`)**.

## Workspace Layout

* `crates/dacpilot-protocol` — Pure Rust protocol codecs (`BT_GAIA_V3_4` + USB HID Report `0x07`) and device-agnostic `DeviceState`.
* `crates/dacpilot-transport` — Cross-platform BLE (`btleplug`) and USB HID (`hidapi`) transports with auto-detection.
* `crates/dacpilot-cli` — Standalone CLI (`dacpilot status`, `dacpilot gain`, `dacpilot filter`, `dacpilot volume`, etc.).
* `app/` — Tauri v2 + React/TypeScript desktop app with System Tray / Menu Bar support.
* `docs/btr17-protocol.md` — Verified BTR17 v1.28 BLE GAIA v3 & USB HID protocol specification.
* `udev/99-fiio-btr17.rules` — Linux udev rule for non-root USB HID access.

## Quick Start

### CLI (read-only status check)
```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cargo run --bin dacpilot -- status
```

### Desktop App (Tauri v2)
```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cd app
pnpm tauri dev
```

### Linux USB HID Permissions (udev)
Create `/etc/udev/rules.d/99-fiio-btr17.rules`:
```udev
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="2972", ATTRS{idProduct}=="0088", MODE="0666"
```
Then reload: `sudo udevadm control --reload-rules && sudo udevadm trigger`.
