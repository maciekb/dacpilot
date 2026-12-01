# DacPilot — Agent Guide

Cross-platform desktop monitor and controller (Tauri v2 + Rust + React/TS) for USB/Bluetooth DAC/AMP hardware (20 registered models across 5 protocol families, live-verified on **FiiO BTR17 FW v1.28**).

## Context pointers

- **Protocol spec**: Read `docs/btr17-protocol.md` before adding or editing BLE GAIA v3 commands (`BT_GAIA_V3_4`), USB HID Report `0x07` frames, codec/filter/EQ tables, or onboarding a new FiiO device.
- **Linux permissions**: `udev/99-dacpilot.rules` is the single canonical non-root `hidraw` rules file for all supported USB HID DACs (FiiO `2972:*`, Qudelix `0a12:4007`).

## Architecture & invariants

- **Single canonical files.** When generalizing a device-specific config, rule, or doc, replace the old file and update all references rather than keeping legacy duplicates.
- **Single source of truth for version & release-time bumping.** Declare the app version only in root `Cargo.toml` (`[workspace.package].version`); keep `"version"` omitted from `app/src-tauri/tauri.conf.json` and `app/package.json` so Rust crates, Tauri bundles, and `release.yml` inherit it without drift. Do **not** bump the version in regular PRs; bump only at release time on `main` via `./scripts/release.sh <patch|minor|major|X.Y.Z> [--commit]` (`patch` for bugfixes/small changes, `minor` for new features, `major` for `1.0.0`/breaking changes).
- **`crates/dacpilot-protocol` stays pure and I/O-free.** Protocol codecs (`codec`, `command`, `fiio_gaia_v3`, `fiio_gaia_v3_1`, `fiio_gaia_legacy`, `fiio_usb_hid`), PEQ band types & AutoEQ/JSON codecs (`peq`; real-time RBJ biquad curve math lives solely in `app/src/peqMath.ts` per `docs/adr/0001-frontend-owns-peq-biquad-math.md`), read-only `APPUHDR5` DFU inspection (`dfu`), trace anonymization (`trace`), and the multi-DAC driver registry & catalog (`driver`: `DeviceDriver`, `DeviceCapabilities`, `DeviceCatalog`, `DriverRegistry`) live here with unit tests anchored to captured hardware hex vectors.
- **`crates/dacpilot-transport` stays `Send + Sync`.** Keep `hidapi::HidDevice` wrapped in `std::sync::Mutex` so `ActiveTransport` and `DeviceWatcher` work inside Tauri async IPC handlers. Enforce with the compile-time `transport_types_are_send_sync` test.
- **Transport separation.** Keep framing (`dacpilot-protocol`), hardware I/O & OS audio (`dacpilot-transport`), CLI (`dacpilot-cli`), and Tauri IPC/tray (`app/src-tauri`) decoupled.
- **Capability-driven UI & tray.** Gate React sections (`App.tsx`, `PeqEditor.tsx`, `AdvancedSettings.tsx`) and native tray items (`tray.rs`) on `DeviceState.capabilities`. In `tray.rs`, mutate existing items in-place (`set_text` / `set_checked`) on telemetry ticks and call `tray.set_menu(...)` only when `TrayLayoutKey` changes so an open macOS menu never loses focus.
- **Tauri `setup()` async context.** `DeviceWatcher::start` calls `tokio::spawn`; initialize it inside `tauri::async_runtime::block_on` when called from Tauri's synchronous `setup` hook.

## Hardware & protocol gotchas

- **Hybrid `USB + BLE` mode on BTR17**: The physical mode switch (`BT` / `PC` / `PHONE`) switches the audio path between A2DP and UAC 2.0, **but BLE GATT (`BT_GAIA_V3_4`) remains active and writable in `PC` (USB) mode** (verified live on FW v1.28). `SessionManager` runs dual `USB + BLE` (`ActiveLink::Hybrid`) when a dual-transport USB DAC benefits from a BLE side-channel: USB HID owns OS audio format + UAC PEQ (`DeviceCommand::is_peq_command`), while BLE GATT supplies volume, gain, DAC filter, battery, display, power, buttons, and danger actions — gracefully downgrading to USB-only if BLE drops and seamlessly returning to BLE on `UsbDetached`.
- **Transport capability split**:
  - **BLE GATT** (`00001100-d102-11e1-9b23-00025b00a5a5`, `1101` write / `1102` notify) carries full telemetry, settings, and 10-band PEQ via FiiO `BT_GAIA_V3_4` (`00 1D CC <3B-BE-cmdId>` / `00 1D CD`). Subscribe to standard BLE Battery Service (`0x180F` / `0x2A19`) for push battery updates.
  - **USB HID** (`VID=0x2972`, `PID=0x0088`, Interface 4, Report ID `0x07`) exposes **UAC PEQ only** on BTR17 (non-PEQ commands `0x01..0x10` return zero stubs on XMOS; USB-only dongles like KA17/KA15/QX13 enable them via `DeviceCapabilities`). USB sample rate & bit depth come from OS audio APIs (`os_audio.rs`: CoreAudio / WASAPI / ALSA).
- **Verified BTR17 BLE quirks**:
  - **0-based indexing**: `brightness` (`0x050501`/`0x150501`) encodes levels `1..5` as `0..4`; `auto_screen_off_time` (`0x050601`/`0x150601`) encodes `5..30s` (5s step) as `0..5`.
  - **Multi-frame / batch GETs**: `GET_DEVICE_NAME (0x080101)` streams `0xFF <total_len> <chunk0>` + `<chunk1> 0xFF`; `GET_EQ_BAND (0x030D01)` requires payload `[start, count]` (e.g. `[0, 10]`) and returns 9-byte frames `[seq, idx, gain_i16_BE, freq_u16_BE, q_u16_BE, type]`. `GET_EQ_NAME (0x030C01)` times out on BTR17 v1.28.
- **USB HID quirks**:
  - macOS splits Interface 4 into two HID collections; match `usage_page == 0x0001 && usage == 0x0000` (fall back to `interface_number == 4` when `usage_page == 0` on Linux `hidraw`).
  - Drain stale queued reports and skip all-zero dummy reports (`07 00 00 ...`) until a valid `0xBB 0x0B` frame arrives.
  - `CMD 22 (0x16)` is the active UAC PEQ preset (`0` = OFF, `160..169` = `USER1..10`, `240` = Bypass). `CMD 26` always returns `0x00`; derive USB EQ enabled from `CMD 22`. Skip `CMD 21` (bands) and `CMD 23` (master gain) when `preset == 0` (device sends no reply).

## Hardware safety

- Default all live-device checks to strictly **read-only** operations (`dacpilot status`, `dacpilot inspect-ble`, GET commands `0x0X..01` / `0xBB 0x0B`).
- Send SET commands, `SAVE_TO_DAC`, or destructive actions (`POWER_OFF 0x110201`, `FACTORY_RESET 0x110301`, `CLEAR_PAIRING 0x110401`) only on explicit user request, and verify reversible changes by reading state back. Keep destructive IPC calls gated by UI double-confirmation and the backend `"CONFIRM"` token.
- Derive new opcodes from firmware/protocol docs before sending them to physical hardware.

## Build & verification

- **macOS Homebrew Rust**: `rustup`/`cargo`/`rustc` are keg-only at `/opt/homebrew/opt/rustup/bin`. Prepend it to `PATH` when invoking `cargo` or `pnpm tauri`.
- **pnpm build scripts**: `app/pnpm-workspace.yaml` uses `allowBuilds` for `esbuild`.
- **Done criteria** — every code change must leave all five green:
  1. `PATH="/opt/homebrew/opt/rustup/bin:$PATH" cargo test --workspace`
  2. `PATH="/opt/homebrew/opt/rustup/bin:$PATH" cargo build --workspace`
  3. `PATH="/opt/homebrew/opt/rustup/bin:$PATH" cargo clippy --workspace --all-targets -- -D warnings`
  4. `pnpm --dir app test`
  5. `pnpm --dir app build`

## Frontend styling (`app/src/styles.css`)

- Write colors in `oklch()` (hue `none` for grays/white/black) with `light-dark()` tokens and `color-mix(in oklch, ...)`.
- Use CSS logical properties (`inline`/`block`), fluid `clamp()` tokens, `:focus-visible` outlines, `:active` feedback, `overflow: clip`, and gate `:hover` inside `@media (hover: hover) and (pointer: fine)`.
- Use `ToggleSwitch` (`role="switch"`) for binary ON/OFF settings; reserve `.segmented` controls for multi-option choices (e.g., Gain, Volume Steps, Screen Rotation, UAC Mode).

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues for `maciekb/dacpilot`. See [issue-tracker.md](docs/agents/issue-tracker.md) when working with tickets.

### Triage labels

DacPilot uses the five default Matt Pocock triage labels. See [triage-labels.md](docs/agents/triage-labels.md) when assigning triage labels.

### Domain docs

DacPilot uses a single-context layout with a root `GLOSSARY.md` and `docs/adr/`. See [domain.md](docs/agents/domain.md) before exploring the domain.
