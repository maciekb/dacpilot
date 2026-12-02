# CLI Reference

From a local checkout, put the arguments below after `cargo run --bin dacpilot --`. For example, the [CLI Quick Start](../../README.md#cli) runs the [`devices`](#devices) command.

## Commands

### `status`

`dacpilot status`

Read the connected Device and print its [Device State](../learn.md#device-state). Connect over an available [Transport](../learn.md#usb-and-ble) first. Use [`--json`](#--json) for machine-readable output.

### `volume`

`dacpilot volume <VALUE>`

Set the volume to an unsigned integer. The Device's current volume-step setting determines the usable range. See [Device commands](../learn.md#device-commands).

### `gain`

`dacpilot gain <LEVEL>`

Set low gain with `low` or `0`, or high gain with `high` or `1`. See [Device commands](../learn.md#device-commands).

### `filter`

`dacpilot filter <ID>`

Select a DAC filter by numeric ID. See [Drivers and Capabilities](../learn.md#drivers-and-capabilities) for how available options vary by Device.

### `brightness`

`dacpilot brightness <LEVEL>`

Set display brightness on a Device that supports it. The BTR17 uses levels `1` through `5`. See [Device commands](../learn.md#device-commands).

### `eq`

`dacpilot eq <STATE>`

Turn EQ on or off on a supported Transport. For BTR17 USB, use the EQ switch on the Device and select a preset with `eq-preset`. On values are `on`, `1`, `true`, and `yes`. Off values are `off`, `0`, `false`, and `no`. See [PEQ and Headphone Profiles](../learn.md#peq-and-headphone-profiles).

### `eq-preset`

`dacpilot eq-preset <ID>`

Select an EQ preset by numeric ID. The active Transport and Device Catalog determine which IDs apply. See [Drivers and Capabilities](../learn.md#drivers-and-capabilities) and the [BTR17 USB HID preset table](../btr17-protocol.md#4-transport-usb--hid-report-id-0x07-uac-peq).

### `charge-protection`

`dacpilot charge-protection <STATE>`

Turn charge protection on or off using the values accepted by [`eq`](#eq). See [Device commands](../learn.md#device-commands).

### `multipoint`

`dacpilot multipoint <STATE>`

Turn Bluetooth Multipoint on or off using the values accepted by [`eq`](#eq). See [Device commands](../learn.md#device-commands).

### `uac`

`dacpilot uac <MODE>`

Choose USB Audio Class 1.0 with `1` or USB Audio Class 2.0 with `2`. This setting requires a Transport and Device that expose UAC selection. See [USB and BLE](../learn.md#usb-and-ble).

### `rotation`

`dacpilot rotation <DEGREES>`

Set the display rotation to `0`, `90`, `180`, or `270` degrees. See [Device commands](../learn.md#device-commands).

### `volume-steps`

`dacpilot volume-steps <STEPS>`

Select the `60`-step or `120`-step volume scale on a Device that supports it. See [Device commands](../learn.md#device-commands).

### `devices`

`dacpilot devices`

List registered Drivers regardless of what is connected. Each entry identifies the model and its registered BLE or USB protocols, plus a hardware-verification marker when set. Use [`--json`](#--json) for machine-readable output. See [Drivers and Capabilities](../learn.md#drivers-and-capabilities).

### `inspect-dfu`

`dacpilot inspect-dfu <PATH>`

Read a local Qualcomm/FiiO `APPUHDR5` DFU image and report available metadata, its SHA-256 hash, and its partition records. Invalid or unreadable files produce an error. Use [`--json`](#--json) for machine-readable output. See [Diagnostics](../learn.md#diagnostics).

### `inspect-ble`

`dacpilot inspect-ble`

Run read-only BTR17 BLE probes and print replies in hex, with errors shown per probe. Use [`--transport ble`](#--transport) to select BLE explicitly. See [Diagnostics](../learn.md#diagnostics).

### `help`

`dacpilot help [COMMAND]...`

Print general help or help for a command without opening a connection. See [USB and BLE](../learn.md#usb-and-ble) before selecting a connection option.

## Top-level options

Put these options before the command.

### `--transport`

`--transport <TRANSPORT>`

Choose how the CLI opens a connection. See [USB and BLE](../learn.md#usb-and-ble).

| Value | Behavior |
| --- | --- |
| `auto` (default) | Try USB HID first and fall back to BLE. |
| `ble` | Connect over BLE. |
| `usb` | Connect over USB HID. |
| `hybrid` | Open USB HID for audio and PEQ. Matching serials also enable BLE control. With a missing serial on BTR17, read telemetry from the only eligible BLE companion. With several candidates, `status` lists their names and IDs. Conflicting serials exclude a candidate. |

### `--ble-device`

`--ble-device <ID>`

Select the exact local peripheral ID printed by `dacpilot --transport hybrid status`. For example, `dacpilot --transport hybrid --ble-device <ID> status` reads that source. An unavailable or incompatible ID fails. See [USB and BLE](../learn.md#usb-and-ble).

### `--confirm-ble`

`--confirm-ble <ID>`

Select a BLE companion by its full ID and authorize a settings change for this invocation. For example, `dacpilot --transport hybrid --confirm-ble <ID> gain high` sets high gain. The desktop app and subsequent CLI commands have independent permissions. Both selection flags require hybrid mode and are mutually exclusive. See [USB and BLE](../learn.md#usb-and-ble).

### `--json`

`--json`

Emit JSON for [`status`](#status), [`devices`](#devices), and [`inspect-dfu`](#inspect-dfu). See [Device State](../learn.md#device-state) for what the status snapshot represents.

### `--help`

`--help`

Print available commands and options without opening a connection. The short form is `-h`. Use the [`help`](#help) command for details on a specific command. See [USB and BLE](../learn.md#usb-and-ble) for connection options.
