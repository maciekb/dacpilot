# DacPilot — Agent Guide

Cross-platform desktop monitor and controller (Tauri v2 + Rust + React/TS) for USB/Bluetooth DAC/AMP hardware, starting with **FiiO BTR17** (FW v1.28).

## Context pointers

- **Protocol spec**: Read `docs/btr17-protocol.md` before adding/editing BLE GAIA v3 commands (`BT_GAIA_V3_4`), USB HID Report `0x07` frames, codec/filter/EQ preset tables, or onboarding a new FiiO device.
- **Linux permissions**: `udev/99-fiio-btr17.rules` holds the non-root `hidraw` rule for `2972:0088`.

## Architecture & invariants

- **`crates/dacpilot-protocol` stays pure and I/O-free.** Encode/decode logic lives here with unit tests anchored to captured hardware hex vectors. Add new device models as separate protocol modules feeding the device-agnostic `DeviceState`.
- **`crates/dacpilot-transport` stays `Send + Sync`.** `hidapi::HidDevice` is `!Sync`; keep it wrapped in `std::sync::Mutex` so `ActiveTransport` works inside Tauri async IPC handlers.
- **Transport separation.** Keep framing (`dacpilot-protocol`), hardware I/O (`dacpilot-transport`), CLI (`dacpilot-cli`), and Tauri IPC/tray (`app/src-tauri`) decoupled.

## Hardware & protocol gotchas

- **Exclusive modes on BTR17**: Bluetooth and USB are mutually exclusive via the physical mode switch (`BT` / `PC` / `PHONE`). `ActiveTransport::connect_auto()` probes USB HID first, then BLE.
- **Transport capability split**:
  - **BLE GATT** (`00001100-d102-11e1-9b23-00025b00a5a5`, `1101` write / `1102` notify) carries full telemetry & device settings via FiiO `BT_GAIA_V3_4` (`00 1D CC <3B-BE-cmdId>` / `00 1D CD`). Do not fall back to Classic RFCOMM/SPP unless a future device requires it.
  - **USB HID** (`VID=0x2972`, `PID=0x0088`, Interface 4, Report ID `0x07`) exposes **UAC PEQ only**. Non-PEQ commands (`0x01..0x10`) return zero stubs on BTR17's XMOS bridge.
- **USB HID quirks**:
  - macOS splits Interface 4 into two HID collections; always match `usage_page == 0x0001 && usage == 0x0000` (fall back to `interface_number == 4` when `usage_page == 0` on Linux `hidraw`).
  - The device emits all-zero dummy reports (`07 00 00 ...`) between real `07 bb 0b ...` frames; always drain stale reports and skip zero reports until a valid `0xBB 0x0B` frame arrives.
  - `CMD 22 (0x16)` is the active UAC PEQ preset (`0` = OFF, `160..169` = `USER1..10`, `240` = Bypass). `CMD 26` returns `0x00` regardless of EQ state; derive USB EQ enabled from `CMD 22`. When UAC PEQ is OFF (`0x00`), `CMD 21` (bands) and `CMD 23` (master gain) return no reply.

## Hardware safety

- Default all live-device checks to strictly **read-only** operations (`dacpilot status`, GET commands `0x0X..01` / `0xBB 0x0B`).
- Send SET commands, `SAVE_TO_DAC`, or destructive actions (`POWER_OFF 0x110201`, `FACTORY_RESET 0x110301`, `CLEAR_PAIRING 0x110401`) only on explicit user request, and verify reversible changes by reading state back.
- Never probe or fuzz unverified command IDs against physical hardware; derive new opcodes from firmware/protocol docs first.

## Build & verification

- **macOS Homebrew Rust**: `rustup`/`cargo`/`rustc` are keg-only at `/opt/homebrew/opt/rustup/bin`. Prepend it to `PATH` when invoking `cargo` or `pnpm tauri`.
- **pnpm build scripts**: `app/pnpm-workspace.yaml` uses `allowBuilds` for `esbuild`.
- **Done criteria** — every code change must leave all three green:
  1. `PATH="/opt/homebrew/opt/rustup/bin:$PATH" cargo test --workspace`
  2. `PATH="/opt/homebrew/opt/rustup/bin:$PATH" cargo build --workspace`
  3. `pnpm --dir app build`

## Frontend styling (`app/src/styles.css`)

- Write colors in `oklch()` (hue `none` for grays/white/black) with `light-dark()` tokens and `color-mix(in oklch, ...)`.
- Use CSS logical properties (`inline`/`block`), fluid `clamp()` tokens, `:focus-visible` outlines, `:active` feedback, and gate `:hover` inside `@media (hover: hover) and (pointer: fine)`.
