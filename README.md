# DacPilot

Cross-platform desktop monitor, controller, and PEQ editor for USB/Bluetooth DAC/AMP hardware (Tauri v2 + Rust + React/TypeScript), live-verified on **FiiO BTR17 (FW v1.28)** with a multi-DAC driver registry covering 20 models across 5 protocol families.

## Features

- **Automatic BT ↔ USB switching**: background `DeviceWatcher` detects USB HID attach/detach and BLE advertisements, switches transports automatically when flipping the BTR17 mode switch (`BT` ↔ `PC`), marks telemetry `stale` on disconnect, and reconnects with exponential backoff.
- **Active Menu Bar / System Tray**: dynamic menu bar status (`BTR17 · LDAC · 78%`, `BTR17 USB · USER1 · 96 kHz`), quick actions for Volume, Gain, EQ Preset, and DAC Filter updated in-place without closing open menus, plus *Close to Tray* and *Launch at Login*.
- **Live telemetry**: real-time BLE Battery Service (`0x180F` / `0x2A19`) push notifications, configurable polling, and OS USB Audio stream format readout (macOS CoreAudio, Windows WASAPI, Linux ALSA/PipeWire).
- **Unified 10-band interactive PEQ editor (USB + BLE)**: draggable SVG frequency-response graph (20 Hz – 20 kHz, RBJ biquad math for `PK`/`LSC`/`HSC`, `⌘/Ctrl + scroll` or `⌥ + drag` for `Q`, 110 ms write debounce), focused single-band or full 10-band view, `Revert`/`Reset`/`Save to DAC`, **AutoEQ / EqualizerAPO (`.txt`)** & **`fiiocontrol-oss` JSON** import/export, and a local **Headphone Profiles** library (*PEQ + Master Gain + Gain + DAC Filter*).
- **Full BTR17 hardware controls**: ESS DAC filters, channel balance, volume limits/call/tip volumes, H2/H3 harmonic distortion compensation, BT codec mask, BT device rename, display/power settings, hardware button remapping, and a double-confirmed *Danger Zone* (Power Off, Clear Pairings, Factory Reset).
- **Multi-DAC architecture**: `DeviceDriver` trait, `DeviceCapabilities`, and `DriverRegistry` dynamically adapt both UI and tray controls across FiiO `BT_GAIA_V3_4` (BTR17, BTR25, UTWS17, BR15 R2R, BT11, Air Link), `BT_GAIA_V3_1` (BTR15, BTR13, BTR7, K19, Q15, Retro Nano), FiiO USB HID dongles (KA17, KA15, QX13, JA11), legacy GAIA v1/v2 (K9/K9 Pro, BTA30 Pro, BTR5), and Qudelix-5K.
- **Desktop integrations & automations**: host *Now Playing* widget (macOS / Windows SMTC / Linux MPRIS), opt-in global shortcuts (`Cmd/Ctrl+Shift+G` Toggle Gain, `Cmd/Ctrl+Shift+E` Cycle Profile), and automatic per-transport headphone profile rules (BT ↔ USB).
- **Developer diagnostics & packaging**: opt-in live TX/RX **Protocol Inspector** with anonymized log export, read-only Qualcomm/FiiO **DFU `APPUHDR5` Firmware Inspector** (GUI + `dacpilot inspect-dfu`), GitHub Actions CI & cross-platform release matrix, and Homebrew Cask / Winget templates.

## Workspace Layout

- `crates/dacpilot-protocol` — Pure, I/O-free Rust protocol codecs (`BT_GAIA_V3_4`, `BT_GAIA_V3_1`, GAIA Legacy, FiiO USB HID), RBJ biquad math, AutoEQ/JSON codecs, read-only `APPUHDR5` DFU inspector, trace log anonymizer, `DeviceState`, and `DriverRegistry`.
- `crates/dacpilot-transport` — Cross-platform BLE (`btleplug`), USB HID (`hidapi`), `DeviceWatcher`, OS Audio format readers (`os_audio`), host *Now Playing* (`now_playing`), and `ProtocolTracer`.
- `crates/dacpilot-cli` — Standalone CLI (`dacpilot status`, `dacpilot devices`, `dacpilot inspect-ble`, `dacpilot inspect-dfu <file.bin>`, and hardware setters).
- `app/` — Tauri v2 + React/TypeScript desktop app with a 4-tab layout (*Overview*, *Equalizer*, *Device*, *Settings*), active menu bar/tray, interactive SVG PEQ editor (focused single-band or full 10-band view), global shortcuts, diagnostics panel, and headphone profile storage.
- `docs/btr17-protocol.md` — Verified BTR17 v1.28 BLE GAIA v3 & USB HID protocol specification.
- `udev/99-dacpilot.rules` — Canonical Linux udev rules for non-root USB HID access (FiiO `2972:*` and Qudelix-5K `0a12:4007`; auto-bundled in `.deb`).
- `scripts/release.sh` — Single-command SemVer bump and tag helper (`patch` / `minor` / `major` / `X.Y.Z`).
- `.github/workflows/` & `packaging/` — Release-gated CI checks, cross-platform Tauri release matrix, Homebrew Cask, and Winget manifest templates.

## Quick Start

### CLI
```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cargo run --bin dacpilot -- devices      # list all registered DAC drivers
cargo run --bin dacpilot -- status       # read-only telemetry snapshot (auto USB/BLE)
cargo run --bin dacpilot -- --transport ble inspect-ble  # read-only BLE hex diagnostics
```

### Desktop App (Tauri v2)
```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
pnpm --dir app tauri dev
```

### Tests & Verification
```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
cargo test --workspace
cargo build --workspace
cargo clippy --workspace --all-targets -- -D warnings
pnpm --dir app build
```

### Linux USB HID Permissions (udev)
Install [udev/99-dacpilot.rules](udev/99-dacpilot.rules):
```sh
sudo cp udev/99-dacpilot.rules /etc/udev/rules.d/99-dacpilot.rules
sudo udevadm control --reload-rules && sudo udevadm trigger
```

## Versioning & Releases

`Cargo.toml` (`[workspace.package].version`) is the single source of truth for the application version across all Rust crates, the Tauri v2 bundle (`tauri.conf.json` intentionally omits `version`), and the GitHub Actions release pipeline.

DacPilot follows **SemVer 2.0.0** with **release-time bumping** (regular PRs do not touch the version; bump once on `main` when cutting a release):
- `patch` (`0.1.x`) — bugfixes and small improvements
- `minor` (`0.x.0`) — new features or larger changes
- `major` (`x.0.0`) — `1.0.0` or breaking changes

To cut a new release (after 1 or multiple merged PRs):
```sh
./scripts/release.sh patch --commit   # or: minor | major | 0.2.0
git push origin main --follow-tags
```

Pushing a `v*` tag triggers [release.yml](.github/workflows/release.yml), which verifies that the tag matches `Cargo.toml`, runs the full test/build/clippy suite ([ci.yml](.github/workflows/ci.yml) on Ubuntu & macOS, also runnable manually via `workflow_dispatch`), builds `.dmg` (macOS arm64/x64), `.msi`/`.exe` (Windows), and `.AppImage`/`.deb` (Linux with bundled `udev` rules), and uploads all artifacts to a **Draft GitHub Release** for review before publishing.
