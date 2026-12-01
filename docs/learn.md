# Learn

DacPilot answers two questions while you listen. What is your DAC doing now, and which of its settings can you change from your computer? Start with the [desktop or CLI Quick Start](../README.md#quick-start).

## Device State

The app and CLI show a snapshot of a connected Device called **Device State**. It includes the model, available telemetry, and current settings. **Overview** in the desktop app shows the fields your Device reports. The CLI exposes the snapshot through [`status`](reference/cli.md#status). When the desktop app loses the Device, it can mark the last snapshot stale while it looks for the Device again.

## USB and BLE

A **Transport** is a channel DacPilot uses to monitor and control a Device. The available Transport can change with the connection or the Device's hardware switch.

On the BTR17, BLE reads battery and Bluetooth telemetry and controls settings such as gain, volume, and display. With USB audio active, USB HID controls UAC PEQ and the operating system reports the audio format. DacPilot adds BLE controls to a USB connection when both transports identify the same physical unit. If the match is missing or ambiguous, the Device stays on USB. The [BTR17 protocol specification](btr17-protocol.md) records the verified firmware behavior.

The [`--transport`](reference/cli.md#--transport) option lets you choose how the CLI opens a connection. On Linux, USB HID access can require the [DacPilot udev rule](../README.md#linux-usb-hid-permissions-udev).

## Drivers and Capabilities

Two DACs can use the same Transport and expose different controls. DacPilot matches each supported Device to a **Driver**. The Driver selects the protocol and supplies a **Device Catalog** for options such as filter labels and preset names.

**Capabilities** describe the controls, telemetry, and EQ operations available through the active Transports. The app and tray use Capabilities to decide which controls to show. For example, on a USB-only BTR17 connection, the PEQ editor can remain available while gain and display controls require BLE. Use [`devices`](reference/cli.md#devices) to see the registered Drivers.

## PEQ and Headphone Profiles

**Parametric EQ (PEQ)** adjusts the frequency response. A band has a center frequency, gain, Q (which controls bandwidth), and filter type. Open **Equalizer** to see how the bands combine. The editor can import and export AutoEQ/EqualizerAPO text and compatible JSON. The JA11 has five bands and the BTR17 has ten. When a profile has more bands than the Device supports, DacPilot skips excess bands at 0 dB. Any excess band with gain or attenuation causes an error before the Device settings change.

A **Headphone Profile** saves a set of PEQ bands, master gain, gain, and DAC filter settings locally for a pair of headphones. The desktop app can recall a saved profile from **Overview** and apply the settings available for the connected Device. Use **Save to DAC** in the equalizer when you want to store the current PEQ configuration on a Device that supports that operation.

## Sessions and the system tray

The desktop **Session** tracks Device connections and updates Device State. With **Auto-Switch** enabled, the Session can reconnect after a Device disappears or changes Transport. **Settings** also lets you choose a Headphone Profile to apply automatically on a BLE or USB connection.

The system tray uses a **Tray Model** built from Device State and your preferences. Its controls let you change available settings, such as gain or EQ preset, without opening the main window.

## Device commands

A **Device Command** changes a setting available through the active Transport. For example, a Device with gain control accepts [`gain`](reference/cli.md#gain). Allowed values depend on the Device and its Capabilities.

A **Danger Action** can power off the Device, clear pairings, or restore factory settings. These actions require explicit confirmation in the desktop app.

## Diagnostics

Use a Device State snapshot to confirm what DacPilot reads from the DAC. The desktop **Protocol Inspector** records live protocol traffic and supports anonymized export. Use [`inspect-ble`](reference/cli.md#inspect-ble) to run read-only BLE diagnostics from the CLI.

Use the desktop firmware inspector or [`inspect-dfu`](reference/cli.md#inspect-dfu) to inspect a local Qualcomm/FiiO DFU image. Both read the file without flashing the Device.
