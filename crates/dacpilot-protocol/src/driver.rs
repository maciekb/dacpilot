use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::device::{
    BtCodecBitInfo, DacFilterInfo, EqPresetInfo, PeqBand, TransportKind, BTR17_BT_CODEC_BITS,
    BTR17_DAC_FILTERS, BTR17_EQ_PRESETS,
};
use crate::fiio_gaia_v3::{BTR17_BROADCAST_CODE, FIIO_BLE_COMPANY_ID, GAIA_BLE_SERVICE_UUID};
use crate::fiio_usb_hid::{BTR17_HID_INTERFACE, BTR17_USB_PID, FIIO_USB_VID};
use crate::peq::default_flat_bands_for_count;

pub const QUDELIX_USB_VID: u16 = 0x0A12;
pub const QUDELIX_5K_USB_PID: u16 = 0x4007;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolFamily {
    /// 3-byte BE `cmdId` on GAIA v3 Feature 0x66 (BTR17, BTR25, UTWS17, BR15 R2R, BT11, Air Link)
    FiioGaiaV3_4,
    /// 1-byte `cmdId` on GAIA v3 Feature 0x66 (BTR15, BTR13, BTR7, K19, Q15, Retro Nano)
    FiioGaiaV3_1,
    /// USB HID `0xBB 0x0B` / `0xAA 0x0A` (BTR17 UAC PEQ, KA17, KA15, QX13, JA11)
    FiioUsbHid,
    /// Legacy GAIA v1/v2 Vendor `0x000A` / `0x04xx` (K9, K9 Pro, BTA30 Pro, BTR5)
    FiioGaiaLegacy,
    /// Qudelix-5K HID / BLE protocol
    Qudelix,
}

/// Capabilities exposed by a specific DAC model on a specific active transport.
/// Drives dynamic UI rendering and tray menu construction so unsupported sections are hidden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    pub supports_ble: bool,
    pub supports_usb_hid: bool,
    pub has_battery: bool,
    pub has_bluetooth_codec: bool,
    pub has_usb_audio_stream: bool,
    pub has_volume: bool,
    pub volume_scales: Vec<u8>,
    pub has_volume_limit: bool,
    pub has_call_tip_volume: bool,
    pub has_channel_balance: bool,
    pub has_gain: bool,
    pub has_dac_filter: bool,
    pub has_distortion_comp: bool,
    pub has_eq_switch: bool,
    /// USB preset selection is independent of the physical EQ switch (BTR17).
    #[serde(default)]
    pub peq_switch_on_device: bool,
    pub has_peq: bool,
    pub peq_bands: u8,
    pub peq_needs_save_to_dac: bool,
    pub has_display: bool,
    pub has_screen_rotation: bool,
    pub has_charge_protection: bool,
    pub has_car_mode: bool,
    pub has_uac_mode: bool,
    pub has_bt_multipoint: bool,
    pub has_bt_codec_mask: bool,
    pub has_button_mapping: bool,
    pub has_device_rename: bool,
    pub has_idle_power_off: bool,
    pub has_danger_zone: bool,
}

/// Precomputed UI section visibility derived from `DeviceCapabilities`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSections {
    pub overview_audio: bool,
    pub quick_device_strip: bool,
    pub peq_tab: bool,
    pub device_tab: bool,
    pub display_power_card: bool,
    pub audio_card: bool,
    pub bt_buttons_card: bool,
    pub danger_zone: bool,
}

impl Default for DeviceCapabilities {
    fn default() -> Self {
        Self::none()
    }
}

impl DeviceCapabilities {
    /// Empty baseline with every capability disabled.
    pub fn none() -> Self {
        Self {
            supports_ble: false,
            supports_usb_hid: false,
            has_battery: false,
            has_bluetooth_codec: false,
            has_usb_audio_stream: false,
            has_volume: false,
            volume_scales: vec![],
            has_volume_limit: false,
            has_call_tip_volume: false,
            has_channel_balance: false,
            has_gain: false,
            has_dac_filter: false,
            has_distortion_comp: false,
            has_eq_switch: false,
            peq_switch_on_device: false,
            has_peq: false,
            peq_bands: 0,
            peq_needs_save_to_dac: false,
            has_display: false,
            has_screen_rotation: false,
            has_charge_protection: false,
            has_car_mode: false,
            has_uac_mode: false,
            has_bt_multipoint: false,
            has_bt_codec_mask: false,
            has_button_mapping: false,
            has_device_rename: false,
            has_idle_power_off: false,
            has_danger_zone: false,
        }
    }

    /// Derive UI section visibility once from active capabilities.
    pub fn sections(&self) -> DeviceSections {
        let display_power_card = self.has_display
            || self.has_screen_rotation
            || self.has_charge_protection
            || self.has_idle_power_off
            || self.has_car_mode;
        let audio_card = self.volume_scales.len() > 1
            || self.has_channel_balance
            || self.has_volume_limit
            || self.has_call_tip_volume
            || self.has_distortion_comp;
        let bt_buttons_card = self.has_device_rename
            || self.has_bt_codec_mask
            || self.has_bt_multipoint
            || self.has_uac_mode
            || self.has_button_mapping;
        let danger_zone = self.has_danger_zone;
        DeviceSections {
            overview_audio: self.has_volume
                || self.has_gain
                || self.has_dac_filter
                || self.has_eq_switch,
            quick_device_strip: self.has_display || self.has_charge_protection,
            peq_tab: self.has_peq,
            device_tab: display_power_card || audio_card || bt_buttons_card || danger_zone,
            display_power_card,
            audio_card,
            bt_buttons_card,
            danger_zone,
        }
    }

    /// True when a USB HID connection on a dual-transport DAC (e.g. BTR17) lacks settings
    /// that can be read and controlled concurrently via a BLE GATT side-channel.
    pub fn benefits_from_ble_companion(&self) -> bool {
        self.supports_ble
            && self.supports_usb_hid
            && (!self.has_volume || !self.has_dac_filter || !self.has_display || !self.has_battery)
    }

    /// Merge capabilities for a concurrent `USB + BLE` hybrid session:
    /// USB owns the active audio stream and UAC PEQ; BLE supplies all device settings,
    /// volume, gain, DAC filter, display, battery, and danger actions.
    pub fn merge_hybrid_usb_ble(usb: &Self, ble: &Self) -> Self {
        let volume_scales = if !usb.volume_scales.is_empty() {
            usb.volume_scales.clone()
        } else {
            ble.volume_scales.clone()
        };
        Self {
            supports_ble: usb.supports_ble || ble.supports_ble,
            supports_usb_hid: usb.supports_usb_hid || ble.supports_usb_hid,
            has_battery: usb.has_battery || ble.has_battery,
            has_bluetooth_codec: false,
            has_usb_audio_stream: usb.has_usb_audio_stream,
            has_volume: usb.has_volume || ble.has_volume,
            volume_scales,
            has_volume_limit: usb.has_volume_limit || ble.has_volume_limit,
            has_call_tip_volume: usb.has_call_tip_volume || ble.has_call_tip_volume,
            has_channel_balance: usb.has_channel_balance || ble.has_channel_balance,
            has_gain: usb.has_gain || ble.has_gain,
            has_dac_filter: usb.has_dac_filter || ble.has_dac_filter,
            has_distortion_comp: usb.has_distortion_comp || ble.has_distortion_comp,
            // USB owns the active audio path and its PEQ controls.
            has_eq_switch: usb.has_eq_switch,
            peq_switch_on_device: usb.peq_switch_on_device,
            has_peq: usb.has_peq,
            peq_bands: usb.peq_bands,
            peq_needs_save_to_dac: usb.peq_needs_save_to_dac,
            has_display: usb.has_display || ble.has_display,
            has_screen_rotation: usb.has_screen_rotation || ble.has_screen_rotation,
            has_charge_protection: usb.has_charge_protection || ble.has_charge_protection,
            has_car_mode: usb.has_car_mode || ble.has_car_mode,
            has_uac_mode: usb.has_uac_mode || ble.has_uac_mode,
            has_bt_multipoint: usb.has_bt_multipoint || ble.has_bt_multipoint,
            has_bt_codec_mask: usb.has_bt_codec_mask || ble.has_bt_codec_mask,
            has_button_mapping: usb.has_button_mapping || ble.has_button_mapping,
            has_device_rename: usb.has_device_rename || ble.has_device_rename,
            has_idle_power_off: usb.has_idle_power_off || ble.has_idle_power_off,
            has_danger_zone: usb.has_danger_zone || ble.has_danger_zone,
        }
    }

    pub fn btr17_ble() -> Self {
        Self {
            supports_ble: true,
            supports_usb_hid: true,
            has_battery: true,
            has_bluetooth_codec: true,
            has_volume: true,
            volume_scales: vec![60, 120],
            has_volume_limit: true,
            has_call_tip_volume: true,
            has_channel_balance: true,
            has_gain: true,
            has_dac_filter: true,
            has_distortion_comp: true,
            has_eq_switch: true,
            has_peq: true,
            peq_bands: 10,
            has_display: true,
            has_screen_rotation: true,
            has_charge_protection: true,
            has_car_mode: true,
            has_uac_mode: true,
            has_bt_multipoint: true,
            has_bt_codec_mask: true,
            has_button_mapping: true,
            has_device_rename: true,
            has_idle_power_off: true,
            has_danger_zone: true,
            ..Self::none()
        }
    }

    /// BTR17 USB HID exposes UAC PEQ + OS USB audio stream only (XMOS stubs non-PEQ commands).
    pub fn btr17_usb() -> Self {
        Self {
            supports_ble: true,
            supports_usb_hid: true,
            has_usb_audio_stream: true,
            peq_switch_on_device: true,
            has_peq: true,
            peq_bands: 10,
            peq_needs_save_to_dac: true,
            ..Self::none()
        }
    }

    /// Full-featured USB-only FiiO dongles (KA17, KA15, QX13): volume, gain, filter, display & PEQ over HID.
    pub fn usb_dongle_full(peq_bands: u8, has_display: bool) -> Self {
        Self {
            supports_usb_hid: true,
            has_usb_audio_stream: true,
            has_volume: true,
            volume_scales: vec![60, 120],
            has_channel_balance: true,
            has_gain: true,
            has_dac_filter: true,
            has_eq_switch: true,
            has_peq: true,
            peq_bands,
            peq_needs_save_to_dac: true,
            has_display,
            has_uac_mode: true,
            ..Self::none()
        }
    }

    /// Compact USB dongle (JA11): USB Audio stream + 5-band PEQ.
    pub fn usb_dongle_compact(peq_bands: u8) -> Self {
        Self {
            supports_usb_hid: true,
            has_usb_audio_stream: true,
            has_volume: true,
            volume_scales: vec![60],
            has_eq_switch: true,
            has_peq: true,
            peq_bands,
            peq_needs_save_to_dac: true,
            ..Self::none()
        }
    }

    /// Portable Bluetooth DAC/AMP on `BT_GAIA_V3_1` (BTR15, BTR13, BTR7, Q15, Retro Nano).
    pub fn portable_bt_v3_1(has_display: bool, has_battery: bool) -> Self {
        Self {
            supports_ble: true,
            has_battery,
            has_bluetooth_codec: true,
            has_volume: true,
            volume_scales: vec![60],
            has_gain: true,
            has_dac_filter: true,
            has_eq_switch: true,
            has_peq: true,
            peq_bands: 10,
            has_display,
            has_screen_rotation: has_display,
            has_charge_protection: has_battery,
            has_car_mode: has_battery,
            has_uac_mode: true,
            has_bt_multipoint: true,
            ..Self::none()
        }
    }

    /// Pure Bluetooth transmitters (`BT11`, `Air Link`) — codec & multipoint without DAC filter/display.
    pub fn bt_transmitter_v3_4() -> Self {
        Self {
            supports_ble: true,
            has_bluetooth_codec: true,
            has_volume: true,
            volume_scales: vec![60],
            has_bt_multipoint: true,
            has_bt_codec_mask: true,
            has_device_rename: true,
            has_danger_zone: true,
            ..Self::none()
        }
    }

    /// Legacy GAIA v1/v2 devices (K9, K9 Pro, BTA30 Pro, BTR5).
    pub fn legacy_gaia(has_battery: bool) -> Self {
        Self {
            supports_ble: true,
            has_battery,
            has_bluetooth_codec: true,
            has_volume: true,
            volume_scales: vec![60],
            has_gain: true,
            has_dac_filter: true,
            has_eq_switch: true,
            ..Self::none()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbMatchRule {
    pub vid: u16,
    pub pid: u16,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
    pub interface_number: Option<i32>,
}

impl UsbMatchRule {
    pub fn matches(
        &self,
        vid: u16,
        pid: u16,
        usage_page: u16,
        usage: u16,
        interface_number: i32,
    ) -> bool {
        if self.vid != vid || self.pid != pid {
            return false;
        }
        // Match exact HID usage collection when platform reports usage_page (macOS/Windows),
        // fallback to interface_number on Linux hidraw where usage_page == 0.
        if usage_page != 0 {
            if let Some(expected_up) = self.usage_page {
                if usage_page != expected_up {
                    return false;
                }
            }
            if let Some(expected_u) = self.usage {
                if usage != expected_u {
                    return false;
                }
            }
            true
        } else if let Some(expected_iface) = self.interface_number {
            interface_number == expected_iface
        } else {
            true
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BleMatchRule {
    pub company_id: Option<u16>,
    pub broadcast_code: Option<u8>,
    pub name_patterns: &'static [&'static str],
    pub service_uuid: Option<&'static str>,
}

impl BleMatchRule {
    pub fn matches(
        &self,
        local_name: Option<&str>,
        manufacturer_data: &HashMap<u16, Vec<u8>>,
        services: &[&str],
    ) -> bool {
        if let (Some(cid), Some(code)) = (self.company_id, self.broadcast_code) {
            if manufacturer_data.get(&cid).and_then(|v| v.first()).copied() == Some(code) {
                return true;
            }
        }
        if let Some(name) = local_name {
            let up = name.to_ascii_uppercase();
            if self
                .name_patterns
                .iter()
                .any(|pat| up.contains(&pat.to_ascii_uppercase()))
            {
                return true;
            }
        }
        if let Some(svc) = self.service_uuid {
            if self.name_patterns.is_empty() && services.iter().any(|s| s.eq_ignore_ascii_case(svc))
            {
                return true;
            }
        }
        false
    }
}

/// Serializable metadata describing a registered DAC driver for UI/CLI discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportedDeviceInfo {
    pub id: &'static str,
    pub vendor: &'static str,
    pub model: &'static str,
    pub ble_protocol: Option<ProtocolFamily>,
    pub usb_protocol: Option<ProtocolFamily>,
    pub usb_vid: Option<u16>,
    pub usb_pid: Option<u16>,
    pub verified_on_hardware: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ButtonOption {
    pub id: u8,
    pub label: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ButtonMappingCatalog {
    pub prev_single: &'static [ButtonOption],
    pub prev_double: &'static [ButtonOption],
    pub next: &'static [ButtonOption],
    pub wheel_double: &'static [ButtonOption],
}

pub const BTR17_PREV_SINGLE_OPTS: &[ButtonOption] = &[
    ButtonOption {
        id: 0,
        label: "Volume +",
    },
    ButtonOption {
        id: 1,
        label: "Previous Track",
    },
    ButtonOption {
        id: 3,
        label: "Switch EQ",
    },
];

pub const BTR17_PREV_DOUBLE_OPTS: &[ButtonOption] = &[
    ButtonOption {
        id: 0,
        label: "Volume +",
    },
    ButtonOption {
        id: 1,
        label: "Previous Track",
    },
    ButtonOption {
        id: 2,
        label: "Switch EQ",
    },
];

pub const BTR17_NEXT_OPTS: &[ButtonOption] = &[
    ButtonOption {
        id: 0,
        label: "Volume −",
    },
    ButtonOption {
        id: 1,
        label: "Next Track",
    },
    ButtonOption {
        id: 2,
        label: "Switch EQ",
    },
];

pub const BTR17_WHEEL_DOUBLE_OPTS: &[ButtonOption] = &[
    ButtonOption {
        id: 0,
        label: "Default",
    },
    ButtonOption {
        id: 1,
        label: "Next Track",
    },
];

pub const BTR17_BUTTON_OPTIONS: ButtonMappingCatalog = ButtonMappingCatalog {
    prev_single: BTR17_PREV_SINGLE_OPTS,
    prev_double: BTR17_PREV_DOUBLE_OPTS,
    next: BTR17_NEXT_OPTS,
    wheel_double: BTR17_WHEEL_DOUBLE_OPTS,
};

/// Active driver lookup tables & defaults served to UI, tray, and CLI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceCatalog {
    pub driver_id: &'static str,
    pub dac_filters: &'static [DacFilterInfo],
    pub eq_presets: &'static [EqPresetInfo],
    pub bt_codec_bits: &'static [BtCodecBitInfo],
    pub button_options: ButtonMappingCatalog,
    pub default_flat_bands: Vec<PeqBand>,
    pub supported_devices: Vec<SupportedDeviceInfo>,
}

/// Device driver abstraction implemented for each supported DAC/AMP model.
pub trait DeviceDriver: Send + Sync {
    fn id(&self) -> &'static str;
    fn vendor(&self) -> &'static str;
    fn model_name(&self) -> &'static str;
    fn verified_on_hardware(&self) -> bool {
        false
    }
    fn ble_protocol(&self) -> Option<ProtocolFamily>;
    fn usb_protocol(&self) -> Option<ProtocolFamily>;
    fn usb_match(&self) -> Option<UsbMatchRule>;
    fn ble_match(&self) -> Option<BleMatchRule>;
    fn capabilities(&self, transport: TransportKind) -> DeviceCapabilities;
    fn dac_filters(&self) -> &'static [DacFilterInfo] {
        BTR17_DAC_FILTERS
    }
    fn eq_presets(&self) -> &'static [EqPresetInfo] {
        BTR17_EQ_PRESETS
    }
    fn bt_codec_bits(&self) -> &'static [BtCodecBitInfo] {
        BTR17_BT_CODEC_BITS
    }
    fn button_options(&self) -> ButtonMappingCatalog {
        BTR17_BUTTON_OPTIONS
    }
    fn usb_audio_hints(&self) -> &'static [&'static str];

    fn usb_vid_pid(&self) -> Option<(u16, u16)> {
        self.usb_match().map(|r| (r.vid, r.pid))
    }

    fn catalog(&self, transport: Option<TransportKind>) -> DeviceCatalog {
        let preferred_transport = transport
            .or_else(|| self.ble_protocol().map(|_| TransportKind::Ble))
            .unwrap_or(TransportKind::UsbHid);
        let peq_bands = self.capabilities(preferred_transport).peq_bands.max(1);
        DeviceCatalog {
            driver_id: self.id(),
            dac_filters: self.dac_filters(),
            eq_presets: self.eq_presets(),
            bt_codec_bits: self.bt_codec_bits(),
            button_options: self.button_options(),
            default_flat_bands: default_flat_bands_for_count(peq_bands),
            supported_devices: DriverRegistry::global().supported_info(),
        }
    }

    fn info(&self) -> SupportedDeviceInfo {
        let usb = self.usb_match();
        SupportedDeviceInfo {
            id: self.id(),
            vendor: self.vendor(),
            model: self.model_name(),
            ble_protocol: self.ble_protocol(),
            usb_protocol: self.usb_protocol(),
            usb_vid: usb.map(|u| u.vid),
            usb_pid: usb.map(|u| u.pid),
            verified_on_hardware: self.verified_on_hardware(),
        }
    }
}

#[derive(Clone, Copy)]
enum CapsPreset {
    Btr17,
    GaiaV34Desktop,
    GaiaV34Portable,
    GaiaV34Tws,
    GaiaV34Transmitter,
    GaiaV31Portable {
        has_display: bool,
        has_battery: bool,
    },
    UsbDongleFull {
        peq_bands: u8,
        has_display: bool,
    },
    UsbDongleCompact {
        peq_bands: u8,
    },
    LegacyGaia {
        has_battery: bool,
    },
    Qudelix5k,
}

struct StaticDeviceDriver {
    id: &'static str,
    vendor: &'static str,
    model_name: &'static str,
    verified: bool,
    ble_protocol: Option<ProtocolFamily>,
    usb_protocol: Option<ProtocolFamily>,
    usb_match: Option<UsbMatchRule>,
    ble_match: Option<BleMatchRule>,
    audio_hints: &'static [&'static str],
    caps_preset: CapsPreset,
}

impl DeviceDriver for StaticDeviceDriver {
    fn id(&self) -> &'static str {
        self.id
    }
    fn vendor(&self) -> &'static str {
        self.vendor
    }
    fn model_name(&self) -> &'static str {
        self.model_name
    }
    fn verified_on_hardware(&self) -> bool {
        self.verified
    }
    fn ble_protocol(&self) -> Option<ProtocolFamily> {
        self.ble_protocol
    }
    fn usb_protocol(&self) -> Option<ProtocolFamily> {
        self.usb_protocol
    }
    fn usb_match(&self) -> Option<UsbMatchRule> {
        self.usb_match
    }
    fn ble_match(&self) -> Option<BleMatchRule> {
        self.ble_match
    }
    fn usb_audio_hints(&self) -> &'static [&'static str] {
        self.audio_hints
    }

    fn capabilities(&self, transport: TransportKind) -> DeviceCapabilities {
        match (self.caps_preset, transport) {
            (CapsPreset::Btr17, TransportKind::UsbHid) => DeviceCapabilities::btr17_usb(),
            (CapsPreset::Btr17, _) => DeviceCapabilities::btr17_ble(),
            (CapsPreset::GaiaV34Portable, TransportKind::UsbHid) => DeviceCapabilities {
                peq_switch_on_device: false,
                ..DeviceCapabilities::btr17_usb()
            },
            (CapsPreset::GaiaV34Portable, _) => DeviceCapabilities::btr17_ble(),
            (CapsPreset::GaiaV34Desktop, _) => {
                let mut c = DeviceCapabilities::btr17_ble();
                c.has_battery = false;
                c.has_charge_protection = false;
                c.has_car_mode = false;
                c.supports_usb_hid = false;
                c
            }
            (CapsPreset::GaiaV34Tws, _) => {
                let mut c = DeviceCapabilities::btr17_ble();
                c.has_display = false;
                c.has_screen_rotation = false;
                c.has_car_mode = false;
                c.has_uac_mode = false;
                c.supports_usb_hid = false;
                c
            }
            (CapsPreset::GaiaV34Transmitter, _) => DeviceCapabilities::bt_transmitter_v3_4(),
            (
                CapsPreset::GaiaV31Portable {
                    has_display,
                    has_battery,
                },
                _,
            ) => DeviceCapabilities::portable_bt_v3_1(has_display, has_battery),
            (
                CapsPreset::UsbDongleFull {
                    peq_bands,
                    has_display,
                },
                _,
            ) => DeviceCapabilities::usb_dongle_full(peq_bands, has_display),
            (CapsPreset::UsbDongleCompact { peq_bands }, _) => {
                DeviceCapabilities::usb_dongle_compact(peq_bands)
            }
            (CapsPreset::LegacyGaia { has_battery }, _) => {
                DeviceCapabilities::legacy_gaia(has_battery)
            }
            (CapsPreset::Qudelix5k, TransportKind::UsbHid) => {
                let mut c = DeviceCapabilities::usb_dongle_full(20, false);
                c.supports_ble = true;
                c.has_battery = true;
                c
            }
            (CapsPreset::Qudelix5k, _) => {
                let mut c = DeviceCapabilities::portable_bt_v3_1(false, true);
                c.supports_usb_hid = true;
                c.peq_bands = 20;
                c
            }
        }
    }
}

// --- Registered Drivers across 5 protocol families ---

static DRIVER_BTR17: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-btr17",
    vendor: "FiiO",
    model_name: "FiiO BTR17",
    verified: true,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_4),
    usb_protocol: Some(ProtocolFamily::FiioUsbHid),
    usb_match: Some(UsbMatchRule {
        vid: FIIO_USB_VID,
        pid: BTR17_USB_PID,
        usage_page: Some(0x0001),
        usage: Some(0x0000),
        interface_number: Some(BTR17_HID_INTERFACE),
    }),
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: Some(BTR17_BROADCAST_CODE),
        name_patterns: &["BTR17"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["BTR17", "FIIO"],
    caps_preset: CapsPreset::Btr17,
};

static DRIVER_BTR25: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-btr25",
    vendor: "FiiO",
    model_name: "FiiO BTR25",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_4),
    usb_protocol: Some(ProtocolFamily::FiioUsbHid),
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["BTR25"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["BTR25", "FIIO"],
    caps_preset: CapsPreset::GaiaV34Portable,
};

static DRIVER_UTWS17: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-utws17",
    vendor: "FiiO",
    model_name: "FiiO UTWS17",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_4),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["UTWS17"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["UTWS17"],
    caps_preset: CapsPreset::GaiaV34Tws,
};

static DRIVER_BR15_R2R: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-br15-r2r",
    vendor: "FiiO",
    model_name: "FiiO BR15 R2R",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_4),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["BR15"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["BR15"],
    caps_preset: CapsPreset::GaiaV34Desktop,
};

static DRIVER_BT11: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-bt11",
    vendor: "FiiO",
    model_name: "FiiO BT11",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_4),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["BT11"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["BT11"],
    caps_preset: CapsPreset::GaiaV34Transmitter,
};

static DRIVER_AIR_LINK: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-air-link",
    vendor: "FiiO",
    model_name: "FiiO Air Link",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_4),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["AIR LINK", "AIRLINK"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["AIR LINK"],
    caps_preset: CapsPreset::GaiaV34Transmitter,
};

// --- BT_GAIA_V3_1 family ---

static DRIVER_BTR15: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-btr15",
    vendor: "FiiO",
    model_name: "FiiO BTR15",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_1),
    usb_protocol: Some(ProtocolFamily::FiioUsbHid),
    usb_match: Some(UsbMatchRule {
        vid: FIIO_USB_VID,
        pid: 0x0080,
        usage_page: Some(0x0001),
        usage: Some(0x0000),
        interface_number: Some(4),
    }),
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["BTR15"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["BTR15", "FIIO"],
    caps_preset: CapsPreset::GaiaV31Portable {
        has_display: true,
        has_battery: true,
    },
};

static DRIVER_BTR13: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-btr13",
    vendor: "FiiO",
    model_name: "FiiO BTR13",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_1),
    usb_protocol: Some(ProtocolFamily::FiioUsbHid),
    usb_match: Some(UsbMatchRule {
        vid: FIIO_USB_VID,
        pid: 0x0089,
        usage_page: Some(0x0001),
        usage: Some(0x0000),
        interface_number: Some(4),
    }),
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["BTR13"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["BTR13", "FIIO"],
    caps_preset: CapsPreset::GaiaV31Portable {
        has_display: true,
        has_battery: true,
    },
};

static DRIVER_BTR7: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-btr7",
    vendor: "FiiO",
    model_name: "FiiO BTR7",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_1),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["BTR7"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["BTR7", "FIIO"],
    caps_preset: CapsPreset::GaiaV31Portable {
        has_display: true,
        has_battery: true,
    },
};

static DRIVER_K19: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-k19",
    vendor: "FiiO",
    model_name: "FiiO K19",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_1),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["K19"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["K19", "FIIO"],
    caps_preset: CapsPreset::GaiaV31Portable {
        has_display: true,
        has_battery: false,
    },
};

static DRIVER_Q15: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-q15",
    vendor: "FiiO",
    model_name: "FiiO Q15",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_1),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["Q15"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["Q15", "FIIO"],
    caps_preset: CapsPreset::GaiaV31Portable {
        has_display: true,
        has_battery: true,
    },
};

static DRIVER_RETRO_NANO: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-retro-nano",
    vendor: "FiiO",
    model_name: "FiiO Retro Nano",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaV3_1),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: Some(FIIO_BLE_COMPANY_ID),
        broadcast_code: None,
        name_patterns: &["RETRO NANO", "RETRONANO"],
        service_uuid: Some(GAIA_BLE_SERVICE_UUID),
    }),
    audio_hints: &["RETRO NANO", "FIIO"],
    caps_preset: CapsPreset::GaiaV31Portable {
        has_display: true,
        has_battery: true,
    },
};

// --- FiiO USB HID Dongle family ---

static DRIVER_KA17: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-ka17",
    vendor: "FiiO",
    model_name: "FiiO KA17",
    verified: false,
    ble_protocol: None,
    usb_protocol: Some(ProtocolFamily::FiioUsbHid),
    usb_match: Some(UsbMatchRule {
        vid: FIIO_USB_VID,
        pid: 0x0085,
        usage_page: None,
        usage: None,
        interface_number: None,
    }),
    ble_match: None,
    audio_hints: &["KA17", "FIIO"],
    caps_preset: CapsPreset::UsbDongleFull {
        peq_bands: 10,
        has_display: true,
    },
};

static DRIVER_KA15: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-ka15",
    vendor: "FiiO",
    model_name: "FiiO KA15",
    verified: false,
    ble_protocol: None,
    usb_protocol: Some(ProtocolFamily::FiioUsbHid),
    usb_match: Some(UsbMatchRule {
        vid: FIIO_USB_VID,
        pid: 0x008A,
        usage_page: None,
        usage: None,
        interface_number: None,
    }),
    ble_match: None,
    audio_hints: &["KA15", "FIIO"],
    caps_preset: CapsPreset::UsbDongleFull {
        peq_bands: 10,
        has_display: true,
    },
};

static DRIVER_QX13: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-qx13",
    vendor: "FiiO",
    model_name: "FiiO QX13",
    verified: false,
    ble_protocol: None,
    usb_protocol: Some(ProtocolFamily::FiioUsbHid),
    usb_match: Some(UsbMatchRule {
        vid: FIIO_USB_VID,
        pid: 0x0090,
        usage_page: None,
        usage: None,
        interface_number: None,
    }),
    ble_match: None,
    audio_hints: &["QX13", "FIIO"],
    caps_preset: CapsPreset::UsbDongleFull {
        peq_bands: 10,
        has_display: true,
    },
};

static DRIVER_JA11: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-ja11",
    vendor: "FiiO",
    model_name: "FiiO JA11",
    verified: false,
    ble_protocol: None,
    usb_protocol: Some(ProtocolFamily::FiioUsbHid),
    usb_match: Some(UsbMatchRule {
        vid: FIIO_USB_VID,
        pid: 0x0086,
        usage_page: None,
        usage: None,
        interface_number: None,
    }),
    ble_match: None,
    audio_hints: &["JA11", "FIIO"],
    caps_preset: CapsPreset::UsbDongleCompact { peq_bands: 5 },
};

// --- Legacy FiiO GAIA v1/v2 family ---

static DRIVER_K9: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-k9",
    vendor: "FiiO",
    model_name: "FiiO K9 / K9 Pro",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaLegacy),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: None,
        broadcast_code: None,
        name_patterns: &["FIIO K9", "K9 PRO"],
        service_uuid: None,
    }),
    audio_hints: &["K9", "FIIO"],
    caps_preset: CapsPreset::LegacyGaia { has_battery: false },
};

static DRIVER_BTA30_PRO: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-bta30-pro",
    vendor: "FiiO",
    model_name: "FiiO BTA30 Pro",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaLegacy),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: None,
        broadcast_code: None,
        name_patterns: &["BTA30"],
        service_uuid: None,
    }),
    audio_hints: &["BTA30", "FIIO"],
    caps_preset: CapsPreset::LegacyGaia { has_battery: false },
};

static DRIVER_BTR5: StaticDeviceDriver = StaticDeviceDriver {
    id: "fiio-btr5",
    vendor: "FiiO",
    model_name: "FiiO BTR5",
    verified: false,
    ble_protocol: Some(ProtocolFamily::FiioGaiaLegacy),
    usb_protocol: None,
    usb_match: None,
    ble_match: Some(BleMatchRule {
        company_id: None,
        broadcast_code: None,
        name_patterns: &["BTR5"],
        service_uuid: None,
    }),
    audio_hints: &["BTR5", "FIIO"],
    caps_preset: CapsPreset::LegacyGaia { has_battery: true },
};

// --- Third-party extensible driver entry (Qudelix-5K) ---

static DRIVER_QUDELIX_5K: StaticDeviceDriver = StaticDeviceDriver {
    id: "qudelix-5k",
    vendor: "Qudelix",
    model_name: "Qudelix-5K",
    verified: false,
    ble_protocol: Some(ProtocolFamily::Qudelix),
    usb_protocol: Some(ProtocolFamily::Qudelix),
    usb_match: Some(UsbMatchRule {
        vid: QUDELIX_USB_VID,
        pid: QUDELIX_5K_USB_PID,
        usage_page: None,
        usage: None,
        interface_number: None,
    }),
    ble_match: Some(BleMatchRule {
        company_id: None,
        broadcast_code: None,
        name_patterns: &["QUDELIX-5K", "QUDELIX"],
        service_uuid: None,
    }),
    audio_hints: &["QUDELIX"],
    caps_preset: CapsPreset::Qudelix5k,
};

/// Central registry of all supported DAC/AMP drivers and hardware matchers.
pub struct DriverRegistry {
    drivers: Vec<&'static dyn DeviceDriver>,
}

impl DriverRegistry {
    pub fn global() -> &'static Self {
        static REGISTRY: OnceLock<DriverRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| DriverRegistry {
            drivers: vec![
                &DRIVER_BTR17,
                &DRIVER_BTR25,
                &DRIVER_UTWS17,
                &DRIVER_BR15_R2R,
                &DRIVER_BT11,
                &DRIVER_AIR_LINK,
                &DRIVER_BTR15,
                &DRIVER_BTR13,
                &DRIVER_BTR7,
                &DRIVER_K19,
                &DRIVER_Q15,
                &DRIVER_RETRO_NANO,
                &DRIVER_KA17,
                &DRIVER_KA15,
                &DRIVER_QX13,
                &DRIVER_JA11,
                &DRIVER_K9,
                &DRIVER_BTA30_PRO,
                &DRIVER_BTR5,
                &DRIVER_QUDELIX_5K,
            ],
        })
    }

    pub fn all(&self) -> &[&'static dyn DeviceDriver] {
        &self.drivers
    }

    pub fn supported_info(&self) -> Vec<SupportedDeviceInfo> {
        self.drivers.iter().map(|d| d.info()).collect()
    }

    pub fn by_id(&self, id: &str) -> Option<&'static dyn DeviceDriver> {
        self.drivers.iter().copied().find(|d| d.id() == id)
    }

    pub fn default_driver(&self) -> &'static dyn DeviceDriver {
        &DRIVER_BTR17
    }

    pub fn resolve_or_default(&self, driver_id: Option<&str>) -> &'static dyn DeviceDriver {
        driver_id
            .and_then(|id| self.by_id(id))
            .unwrap_or_else(|| self.default_driver())
    }

    pub fn match_usb(
        &self,
        vid: u16,
        pid: u16,
        usage_page: u16,
        usage: u16,
        interface_number: i32,
    ) -> Option<&'static dyn DeviceDriver> {
        self.drivers.iter().copied().find(|d| {
            d.usb_match()
                .map(|r| r.matches(vid, pid, usage_page, usage, interface_number))
                .unwrap_or(false)
        })
    }

    pub fn match_ble(
        &self,
        local_name: Option<&str>,
        manufacturer_data: &HashMap<u16, Vec<u8>>,
        services: &[&str],
    ) -> Option<&'static dyn DeviceDriver> {
        self.drivers.iter().copied().find(|d| {
            d.ble_match()
                .map(|r| r.matches(local_name, manufacturer_data, services))
                .unwrap_or(false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_btr17_and_other_families_accurately() {
        let reg = DriverRegistry::global();

        // BTR17 USB HID macOS usage_page/usage vs Linux hidraw fallback
        let mac_btr17 = reg.match_usb(0x2972, 0x0088, 0x0001, 0x0000, 4).unwrap();
        assert_eq!(mac_btr17.id(), "fiio-btr17");
        assert!(reg.match_usb(0x2972, 0x0088, 0x000C, 0x0001, 4).is_none()); // Consumer Control collection ignored
        let linux_btr17 = reg.match_usb(0x2972, 0x0088, 0, 0, 4).unwrap();
        assert_eq!(linux_btr17.id(), "fiio-btr17");

        // KA17 USB dongle
        let ka17 = reg.match_usb(0x2972, 0x0085, 0xFF00, 0x0001, 3).unwrap();
        assert_eq!(ka17.id(), "fiio-ka17");
        let ka17_caps = ka17.capabilities(TransportKind::UsbHid);
        assert!(ka17_caps.has_gain);
        assert!(ka17_caps.has_dac_filter);
        assert!(!ka17_caps.has_battery);
        assert_eq!(ka17_caps.peq_bands, 10);

        // BTR17 USB vs BLE capabilities split
        let btr17_usb = mac_btr17.capabilities(TransportKind::UsbHid);
        let btr17_ble = mac_btr17.capabilities(TransportKind::Ble);
        assert!(!btr17_usb.has_gain);
        assert!(btr17_usb.has_peq);
        assert!(btr17_usb.has_usb_audio_stream);
        assert!(btr17_ble.has_gain);
        assert!(btr17_ble.has_battery);
        assert!(btr17_ble.has_danger_zone);

        // BLE advertisement matching by manufacturer_data (0x04A5 / 0xF1)
        let mut mfg = HashMap::new();
        mfg.insert(0x04A5, vec![0xF1, 0x11, 0x22, 0x33]);
        let ble_btr17 = reg.match_ble(None, &mfg, &[]).unwrap();
        assert_eq!(ble_btr17.id(), "fiio-btr17");

        // BLE matching across other families
        let empty = HashMap::new();
        assert_eq!(
            reg.match_ble(Some("FIIO BTR15"), &empty, &[]).unwrap().id(),
            "fiio-btr15"
        );
        assert_eq!(
            reg.match_ble(Some("FIIO K9 Pro"), &empty, &[])
                .unwrap()
                .id(),
            "fiio-k9"
        );
        assert_eq!(
            reg.match_ble(Some("Qudelix-5K"), &empty, &[]).unwrap().id(),
            "qudelix-5k"
        );
    }
}
