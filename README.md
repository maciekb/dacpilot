# DacPilot

DacPilot monitors and controls USB and Bluetooth DAC/AMP devices from a desktop app, system tray, and CLI. DacPilot was verified on **FiiO BTR17 firmware v1.28**.

## Quick Start

Run the commands from the root of a local checkout. Use stable Rust with Cargo on your PATH. If you installed Rust through Homebrew on Apple Silicon, add it to your shell first.

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
```

### CLI

List the registered models without connecting a DAC. On Linux, install `libudev-dev` and `libdbus-1-dev` for the BLE and USB build (Debian and Ubuntu package names).

```sh
cargo run --bin dacpilot -- devices
```

The output starts with `Registered DacPilot drivers`. See [`devices`](docs/reference/cli.md#devices) for what the list represents and [`status`](docs/reference/cli.md#status) to read from a connected DAC.

### Desktop App (Tauri v2)

Install Node.js 22 and pnpm 10, the versions used by [CI](.github/workflows/ci.yml). Install the [Tauri platform prerequisites](https://v2.tauri.app/start/prerequisites/). On Linux, also install the HID and BLE development packages listed in the [CI workflow](.github/workflows/ci.yml).

```sh
pnpm --dir app install --frozen-lockfile
pnpm --dir app tauri dev
```

The DacPilot window opens on **Overview**. With a DAC connected, choose **Auto Connect** if the app shows **Disconnected**. For USB access on Linux, see [Linux USB HID Permissions](#linux-usb-hid-permissions-udev).

## Documentation

- [Learn](docs/learn.md) explains Device State, USB and BLE, available controls, and headphone profiles.
- [CLI Reference](docs/reference/cli.md) covers every command and top-level option.
- [BTR17 protocol specification](docs/btr17-protocol.md) records wire formats and firmware behavior.

## Features

- Monitor your DAC in the desktop app or in the system tray, with automatic reconnection and quick access to common controls. See [Device State](docs/learn.md#device-state) and [Sessions and the system tray](docs/learn.md#sessions-and-the-system-tray).
- Shape frequency response in the interactive PEQ editor and recall settings for a set of headphones. See [PEQ and Headphone Profiles](docs/learn.md#peq-and-headphone-profiles).
- Inspect protocol traffic or read a firmware image. See [Diagnostics](docs/learn.md#diagnostics).

## Workspace Layout

- [`crates/dacpilot-protocol`](crates/dacpilot-protocol/) contains wire formats, drivers, PEQ import and export, and firmware inspection. [ADR 0001](docs/adr/0001-frontend-owns-peq-biquad-math.md) describes where PEQ curve evaluation lives.
- [`crates/dacpilot-transport`](crates/dacpilot-transport/) handles USB and BLE communication, device discovery, and OS audio queries.
- [`crates/dacpilot-cli`](crates/dacpilot-cli/) provides the standalone command-line app.
- [`app/`](app/) contains the React UI, Tauri backend, and system tray integration.
- [`packaging/`](packaging/) contains Homebrew Cask and Winget templates.

### Tests & Verification

Install the frontend dependencies from the [desktop Quick Start](#desktop-app-tauri-v2), then run the checks from the repository root.

```sh
pnpm --dir app test
pnpm --dir app build
cargo test --workspace
cargo build --workspace
cargo clippy --workspace --all-targets -- -D warnings
python3 scripts/check-docs.py --cli target/debug/dacpilot
```

When adding a documentation page or heading, refresh [the published address list](docs/urls.txt) with `python3 scripts/check-docs.py --list-urls > docs/urls.txt`. Keep an old page as a pointer to its new location and retain renamed heading anchors with GitHub [custom anchors](https://docs.github.com/en/get-started/writing-on-github/getting-started-with-writing-and-formatting-on-github/basic-writing-and-formatting-syntax#custom-anchors).

### Linux USB HID Permissions (udev)

Install [the udev rule](udev/99-dacpilot.rules) if a source build or an AppImage cannot open your USB DAC as your user. The DacPilot `.deb` installs the rule for you.

```sh
sudo cp udev/99-dacpilot.rules /etc/udev/rules.d/99-dacpilot.rules
sudo udevadm control --reload-rules
sudo udevadm trigger
```

Reconnect the DAC and choose **USB** in the app, or run [`status`](docs/reference/cli.md#status) with [`--transport usb`](docs/reference/cli.md#--transport).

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

Pushing a `v*` tag triggers [the release workflow](.github/workflows/release.yml). It checks the tag against `Cargo.toml` and runs [CI](.github/workflows/ci.yml). It then builds `.dmg` (macOS arm64/x64), `.msi`/`.exe` (Windows), and `.AppImage`/`.deb` (Linux) and uploads them to a **Draft GitHub Release** for review.
