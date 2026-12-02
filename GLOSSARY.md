# DacPilot

DacPilot monitors and controls USB and Bluetooth DAC/AMP hardware from a desktop application, system tray, and command-line interface.

## Language

### Hardware & Protocol

**Device**:
A physical DAC/AMP unit that can communicate with the host over one or more **Transports**.
_Avoid_: Hardware, dongle, peripheral

**Transport**:
One channel for control or telemetry between the host and a **Device** (Bluetooth Low Energy or USB HID).
_Avoid_: Link, connection, mode

**BLE companion**:
A BLE source that supplies telemetry and settings alongside a **Device** using USB. A serial match identifies the same unit. A model match identifies a possible source of telemetry.
_Avoid_: Paired Device, verified Device for a model match

**Protocol Family**:
A wire framing dialect shared by one or more **Device** models over a given **Transport**.
_Avoid_: Codec, wire format, dialect

**Driver**:
The model-specific descriptor that identifies a **Device**, binds it to a **Protocol Family**, and supplies its **Capabilities** and **Device Catalog**.
_Avoid_: Model definition, descriptor, handler

**Capabilities**:
The controls, telemetry fields, and EQ operations available for a **Device** through its active **Transports**.
_Avoid_: Feature flags, permissions, support mask

**Device Catalog**:
The model-specific lookup tables of DAC filters, EQ presets, Bluetooth codec options, button mappings, and default PEQ frequencies provided by a **Driver**.
_Avoid_: Static catalog, lookup constants

**Raw Link**:
The low-level byte exchange channel for a **Transport**, responsible solely for sending frames and receiving replies without interpreting **Protocol Family** rules.
_Avoid_: Socket, handle, bus

### Control & State

**Device State**:
The snapshot of telemetry, active settings, **Capabilities**, and derived display labels representing the current condition of a connected **Device**.
_Avoid_: Telemetry, status payload

**Device Command**:
A single reversible control request targeting a **Device**, validated against **Capabilities** and normalized to legal hardware bounds before transmission.
_Avoid_: Setter, action, RPC

**Danger Action**:
An irreversible or disruptive hardware operation (power off, pairing clear, factory reset) that requires explicit confirmation separate from normal **Device Command** execution.
_Avoid_: Destructive command, admin action

**Headphone Profile**:
A locally saved set of gain, DAC filter, master gain, and parametric EQ settings for a specific pair of headphones, applicable to a **Device** within its **Capabilities**.
_Avoid_: Preset, EQ profile, config

**USER slot**:
A writable EQ preset on a **Device**, labelled USER1, USER2, and so on in its **Device Catalog**.

**Slot assignment**:
The user's choice of a **USER slot** for a **Headphone Profile** on a particular **Device**. On BTR17 over USB, each slot can belong to one profile at a time. An unassigned slot can still contain a curve.

**Automatic USB profile**:
The optional **Headphone Profile** chosen for automatic application when a particular BTR17 connects over USB. It uses that unit's **Slot assignment**.

**Apply profile**:
Use a **Headphone Profile** for listening. On BTR17 over USB, applying the profile selects its assigned **USER slot** and sets the active EQ curve.

**Save to DAC**:
An explicit request to store the current EQ settings in the selected **USER slot** for use after the **Device** is disconnected and reconnected.

### Desktop & Presentation

**Session**:
The desktop lifecycle coordinator that owns **Device** discovery, **Transport** auto-switching, telemetry polling, **Device Command** dispatch, and **Headphone Profile** application.
_Avoid_: Manager, controller, app state

**Tray Model**:
The pure, platform-independent representation of the system tray menu derived from **Device State** and user preferences, diffed so telemetry updates patch items in place without rebuilding an open menu.
_Avoid_: Tray state, menu handles
