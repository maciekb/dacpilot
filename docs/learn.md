# Learn

DacPilot answers two questions while you listen. What is your DAC doing now, and which of its settings can you change from your computer? Start with the [desktop or CLI Quick Start](../README.md#quick-start).

## Device State

The app and CLI show a snapshot of a connected Device called **Device State**. It includes the model, available telemetry, and current settings. **Overview** in the desktop app shows the fields your Device reports. The CLI exposes the snapshot through [`status`](reference/cli.md#status). When the desktop app loses the Device, it can mark the last snapshot stale while it looks for the Device again.

## USB and BLE

A **Transport** is a channel DacPilot uses to monitor and control a Device. The available Transport can change with the connection or the Device's hardware switch.

On the BTR17, BLE reads battery and Bluetooth telemetry and controls settings such as gain, volume, and display. With USB audio active, USB HID controls UAC PEQ and the operating system reports the audio format. Matching serial numbers enable BLE controls immediately. If either serial is missing on BTR17, the desktop app automatically reads a single same-model BLE companion. With multiple candidates, choose one by name and peripheral ID. A conflicting serial excludes that candidate. The [BTR17 protocol specification](btr17-protocol.md) records the verified firmware behavior.

The app labels a model match and shows its peripheral ID. On the first settings change, check the device and the requested action, then confirm to execute it. The tray, shortcuts and profiles use the same permission. A brief BLE disconnect keeps USB audio and PEQ available. Only the selected BLE source can resume this session's permission. Switching sources, reconnecting USB or restarting the app requires fresh confirmation.

If USB PEQ was applied and BLE control was unavailable, the companion panel names the profile and the skipped settings. Once BLE connects, choose **Apply gain**, **Apply DAC filter**, or **Apply gain and DAC filter**, as offered. This sends only those settings and preserves any USB EQ edits. Switching profiles or slots dismisses the previous action. Danger Actions retain their own confirmation.

The [`--transport`](reference/cli.md#--transport) option lets you choose how the CLI opens a connection. On Linux, USB HID access can require the [DacPilot udev rule](../README.md#linux-usb-hid-permissions-udev).

## Drivers and Capabilities

Two DACs can use the same Transport and expose different controls. DacPilot matches each supported Device to a **Driver**. The Driver selects the protocol and supplies a **Device Catalog** for options such as filter labels and preset names.

**Capabilities** describe the controls, telemetry, and EQ operations available through the active Transports. The app and tray use Capabilities to decide which controls to show. For example, on a USB-only BTR17 connection, the PEQ editor can remain available while gain and display controls require BLE. Use [`devices`](reference/cli.md#devices) to see the registered Drivers.

## PEQ and Headphone Profiles

**Parametric EQ (PEQ)** adjusts the frequency response. A band has a center frequency, gain, Q (which controls bandwidth), and filter type. Open **Equalizer** to see how the bands combine. The editor can import and export AutoEQ/EqualizerAPO text and compatible JSON. The JA11 has five bands and the BTR17 has ten. When a profile has more bands than the Device supports, DacPilot skips excess bands at 0 dB. Any excess band with gain or attenuation causes an error before the Device settings change.

On the BTR17, **Overview**, **Equalizer**, and the tray offer seven factory presets, USER1–USER10, and Bypass over USB. Use the EQ menu on the BTR17 to turn processing on or off. Selecting a preset while EQ is off changes the stored selection.

A **Headphone Profile** saves a set of PEQ bands, master gain, gain, and DAC filter settings locally for a pair of headphones. The desktop app can recall a saved profile from **Overview** and apply the settings available for the connected Device. Use **Save to DAC** in the equalizer when you want to store the current PEQ configuration on a Device that supports that operation.

On a BTR17 without a USB serial number, choose the locally named unit after connecting. Choose **Later** to listen, switch presets, or edit USER slots before identifying it. On first applying a profile, select a USER slot on that unit. An unassigned slot can already contain a curve. Check the slot before confirming that you want to replace the curve for listening.

If USB disconnects during application, some settings may already have reached the BTR17. Reconnect and identify the same unit to see the selected preset, preamp, and bands read from the device. An incomplete read leaves the active curve unconfirmed. Choose **Read device curve** to check again or **Reapply** to send the profile explicitly. The automatic USB profile waits while this interruption is unresolved.

To keep an edited curve on the BTR17, choose the save action for its slot, for example **Save to USER3**. DacPilot reads the slot, preamp, and bands before sending the request. If another controller changed the curve, you can load the device curve or reapply your draft. A matching readback confirms the active curve. The message **Persistence unconfirmed** means the device has yet to confirm that the curve survives power-off.

## Sessions and the system tray

The desktop **Session** tracks Device connections and updates Device State. With **Auto-Switch** enabled, the Session can reconnect after a Device disappears or changes Transport. For a connected BTR17, choose its **Automatic USB profile** in **Settings**, or select **Off**. On upgrade, DacPilot offers your previous USB-wide choice and asks you to confirm its USER slot. Other BTR17 units keep their own selections. If physical EQ is off when the unit connects, DacPilot explains the skip. After enabling EQ, apply the profile manually to hear it.

Updating a Headphone Profile keeps its slot assignments. Deleting it clears its assignments and automatic selections across units while preserving the curves on the Devices.

The system tray uses a **Tray Model** built from Device State and your preferences. Its controls let you change available settings, such as gain or EQ preset, without opening the main window.

Choose a name under **Headphone Profiles** in the tray, or use the **Cycle Profile** shortcut. On a BTR17 over USB, both use the same USER slot as **Overview**. If the profile needs a slot, DacPilot opens the picker. Choose **Cancel** to keep listening to the current curve.

## Device commands

A **Device Command** changes a setting available through the active Transport. For example, a Device with gain control accepts [`gain`](reference/cli.md#gain). Allowed values depend on the Device and its Capabilities.

A **Danger Action** can power off the Device, clear pairings, or restore factory settings. These actions require explicit confirmation in the desktop app.

## Diagnostics

Use a Device State snapshot to confirm what DacPilot reads from the DAC. The desktop **Protocol Inspector** records live protocol traffic and supports anonymized export. Use [`inspect-ble`](reference/cli.md#inspect-ble) to run read-only BLE diagnostics from the CLI.

Use the desktop firmware inspector or [`inspect-dfu`](reference/cli.md#inspect-dfu) to inspect a local Qualcomm/FiiO DFU image. Both read the file without flashing the Device.
