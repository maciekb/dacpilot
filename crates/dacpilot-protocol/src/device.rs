use serde::{Deserialize, Serialize};

use crate::driver::{DeviceCapabilities, DeviceSections, DriverRegistry};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    Ble,
    UsbHid,
    Spp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BluetoothCodec {
    None,
    Sbc,
    Aac,
    AptX,
    AptXLL,
    AptXHD,
    AptXAdaptive,
    Ldac,
    Lhdc,
    AptXLossless,
    Lc3,
    AptXLite,
    Unknown(u8),
}

impl BluetoothCodec {
    pub fn from_btr17_byte(v: u8) -> Self {
        match v {
            0 => Self::None,
            1 => Self::Sbc,
            2 => Self::Aac,
            3 => Self::AptX,
            4 => Self::AptXLL,
            5 => Self::AptXHD,
            6 => Self::AptXAdaptive,
            7 => Self::Ldac,
            8 => Self::Lhdc,
            9 => Self::AptXLossless,
            10 => Self::Lc3,
            11 => Self::AptXLite,
            other => Self::Unknown(other),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "N/A",
            Self::Sbc => "SBC",
            Self::Aac => "AAC",
            Self::AptX => "aptX",
            Self::AptXLL => "aptX-LL",
            Self::AptXHD => "aptX-HD",
            Self::AptXAdaptive => "aptX Adaptive",
            Self::Ldac => "LDAC",
            Self::Lhdc => "LHDC",
            Self::AptXLossless => "aptX Lossless",
            Self::Lc3 => "LC3",
            Self::AptXLite => "aptX Lite",
            Self::Unknown(_) => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GainLevel {
    Low = 0,
    High = 1,
}

impl TryFrom<u8> for GainLevel {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Self::Low),
            1 => Ok(Self::High),
            other => Err(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeSteps {
    Steps60 = 0,
    Steps120 = 1,
}

impl VolumeSteps {
    pub fn max_volume(self) -> u8 {
        match self {
            Self::Steps60 => 60,
            Self::Steps120 => 120,
        }
    }
}

impl TryFrom<u8> for VolumeSteps {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Self::Steps60),
            1 => Ok(Self::Steps120),
            other => Err(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UacMode {
    Uac1 = 0,
    Uac2 = 1,
}

impl TryFrom<u8> for UacMode {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Self::Uac1),
            1 => Ok(Self::Uac2),
            other => Err(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenRotation {
    Deg0 = 0,
    Deg90 = 1,
    Deg180 = 2,
    Deg270 = 3,
}

impl TryFrom<u8> for ScreenRotation {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Self::Deg0),
            1 => Ok(Self::Deg90),
            2 => Ok(Self::Deg180),
            3 => Ok(Self::Deg270),
            other => Err(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeqFilterType {
    Pk = 0,
    Lsc = 1,
    Hsc = 2,
}

impl TryFrom<u8> for PeqFilterType {
    type Error = u8;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(Self::Pk),
            1 => Ok(Self::Lsc),
            2 => Ok(Self::Hsc),
            other => Err(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeqBand {
    pub index: u8,
    pub freq_hz: u16,
    pub gain_db: f32,
    pub q: f32,
    pub filter_type: PeqFilterType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DacFilterInfo {
    pub id: u8,
    pub name: &'static str,
}

pub const BTR17_DAC_FILTERS: &[DacFilterInfo] = &[
    DacFilterInfo {
        id: 0,
        name: "Minimum phase",
    },
    DacFilterInfo {
        id: 1,
        name: "Apodizing fast",
    },
    DacFilterInfo {
        id: 2,
        name: "Fast-linear phase",
    },
    DacFilterInfo {
        id: 3,
        name: "Low ripple fast",
    },
    DacFilterInfo {
        id: 4,
        name: "Slow-linear phase",
    },
    DacFilterInfo {
        id: 5,
        name: "Fast-minimum",
    },
    DacFilterInfo {
        id: 6,
        name: "Slow-minimum",
    },
    DacFilterInfo {
        id: 7,
        name: "Low Dispersion S",
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EqPresetInfo {
    pub id: u8,
    pub label: &'static str,
    pub custom: bool,
}

pub const BTR17_EQ_PRESETS: &[EqPresetInfo] = &[
    EqPresetInfo {
        id: 0,
        label: "Jazz",
        custom: false,
    },
    EqPresetInfo {
        id: 1,
        label: "Pop",
        custom: false,
    },
    EqPresetInfo {
        id: 2,
        label: "Rock",
        custom: false,
    },
    EqPresetInfo {
        id: 3,
        label: "Dance",
        custom: false,
    },
    EqPresetInfo {
        id: 4,
        label: "R&B",
        custom: false,
    },
    EqPresetInfo {
        id: 5,
        label: "Classic",
        custom: false,
    },
    EqPresetInfo {
        id: 6,
        label: "Hip-Hop",
        custom: false,
    },
    EqPresetInfo {
        id: 160,
        label: "USER1",
        custom: true,
    },
    EqPresetInfo {
        id: 161,
        label: "USER2",
        custom: true,
    },
    EqPresetInfo {
        id: 162,
        label: "USER3",
        custom: true,
    },
    EqPresetInfo {
        id: 163,
        label: "USER4",
        custom: true,
    },
    EqPresetInfo {
        id: 164,
        label: "USER5",
        custom: true,
    },
    EqPresetInfo {
        id: 165,
        label: "USER6",
        custom: true,
    },
    EqPresetInfo {
        id: 166,
        label: "USER7",
        custom: true,
    },
    EqPresetInfo {
        id: 167,
        label: "USER8",
        custom: true,
    },
    EqPresetInfo {
        id: 168,
        label: "USER9",
        custom: true,
    },
    EqPresetInfo {
        id: 169,
        label: "USER10",
        custom: true,
    },
    EqPresetInfo {
        id: 240,
        label: "Bypass",
        custom: false,
    },
];

pub fn btr17_user_slot(id: u8) -> Option<&'static EqPresetInfo> {
    BTR17_EQ_PRESETS
        .iter()
        .find(|preset| preset.custom && preset.id == id)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BtCodecBitInfo {
    pub bit: u8,
    pub label: &'static str,
}

/// Bitmask mapping for `0x080301` (enabled BT codecs) and `0x080401` (supported BT codecs).
pub const BTR17_BT_CODEC_BITS: &[BtCodecBitInfo] = &[
    BtCodecBitInfo {
        bit: 1,
        label: "aptX Adaptive",
    },
    BtCodecBitInfo {
        bit: 2,
        label: "AAC",
    },
    BtCodecBitInfo {
        bit: 4,
        label: "LDAC",
    },
    BtCodecBitInfo {
        bit: 8,
        label: "aptX",
    },
    BtCodecBitInfo {
        bit: 16,
        label: "aptX-LL",
    },
    BtCodecBitInfo {
        bit: 32,
        label: "aptX-HD",
    },
    BtCodecBitInfo {
        bit: 64,
        label: "LHDC",
    },
];

/// Saved local headphone profile combining PEQ, Master Gain, Gain level, and ESS DAC filter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadphoneProfile {
    pub id: String,
    pub name: String,
    pub master_gain_db: f32,
    pub bands: Vec<PeqBand>,
    pub gain: Option<GainLevel>,
    pub dac_filter: Option<u8>,
}

/// OS-reported USB audio stream parameters for a connected USB DAC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbAudioFormat {
    pub device_name: String,
    pub sample_rate_hz: u32,
    pub bit_depth: Option<u16>,
    pub channels: Option<u16>,
}

impl UsbAudioFormat {
    /// Human-readable sample rate (e.g. `44.1 kHz`, `96 kHz`, `384 kHz`).
    pub fn sample_rate_label(&self) -> String {
        if self.sample_rate_hz.is_multiple_of(1000) {
            format!("{} kHz", self.sample_rate_hz / 1000)
        } else {
            let khz = (self.sample_rate_hz as f64) / 1000.0;
            format!("{khz:.1} kHz")
        }
    }

    /// Compact summary for UI & tray (e.g. `96 kHz / 24-bit`).
    pub fn compact_label(&self) -> String {
        match self.bit_depth {
            Some(bits) if bits > 0 => format!("{} / {bits}-bit", self.sample_rate_label()),
            _ => self.sample_rate_label(),
        }
    }
}

/// Canonical presentation labels & section visibility derived from `DeviceState` and its active driver.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceDisplay {
    pub codec_label: String,
    pub usb_stream_label: String,
    pub active_eq_preset_label: Option<String>,
    pub dac_filter_name: Option<String>,
    pub sections: DeviceSections,
}

/// OS peripheral ID is stable within a host and identifies a BLE source, not a USB device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BleCandidate {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BleWritePrompt {
    pub token: u64,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartialProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub slot: Option<u8>,
    pub id: String,
    pub name: String,
    pub gain: Option<GainLevel>,
    pub dac_filter: Option<u8>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BleCompanion {
    pub candidates: Vec<BleCandidate>,
    pub selected: Option<BleCandidate>,
    pub verified: bool,
    pub write_confirmed: bool,
    pub prompt: Option<BleWritePrompt>,
    pub partial_profile: Option<PartialProfile>,
}

impl BleCompanion {
    pub fn allows_writes(&self) -> bool {
        self.selected.is_some() && (self.verified || self.write_confirmed)
    }
}

/// Desktop identification of one physical BTR17 USB connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbUnitSession {
    /// Stable while a BLE companion joins or leaves the same USB connection.
    pub connection: u64,
    /// Advances after a verified profile replaces the active curve, including on the same slot.
    #[serde(default)]
    pub profile_revision: u64,
    pub id: Option<String>,
    pub deferred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic_notice: Option<String>,
}

/// An interrupted application awaiting an explicit profile choice for its physical USB unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterruptedUsbProfile {
    pub profile_id: String,
    pub name: String,
    pub slot: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsbCurveReadback {
    pub slot: Option<u8>,
    pub master_gain_db: Option<f32>,
    pub bands: Vec<PeqBand>,
}

impl From<&DeviceState> for UsbCurveReadback {
    fn from(state: &DeviceState) -> Self {
        Self {
            slot: state.eq_preset,
            master_gain_db: state.master_gain_db,
            bands: state.peq_bands.clone(),
        }
    }
}

/// Device-agnostic snapshot of a connected DAC/AMP.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceState {
    /// Desktop Session connection generation, used to invalidate pending PEQ edits.
    #[serde(default)]
    pub session_generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_unit: Option<UsbUnitSession>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub usb_profile_recoveries: std::collections::BTreeMap<String, InterruptedUsbProfile>,
    /// Latest full read from this USB connection following an interrupted application.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_profile_readback: Option<UsbCurveReadback>,
    pub connected: bool,
    /// True when the transport disconnected and the displayed fields are the last known values.
    #[serde(default)]
    pub stale: bool,
    /// Registry ID of the matched `DeviceDriver` (e.g. `"fiio-btr17"`, `"fiio-ka17"`).
    #[serde(default)]
    pub driver_id: Option<String>,
    /// Active capabilities for the detected model + transport (drives dynamic UI & tray).
    #[serde(default)]
    pub capabilities: Option<DeviceCapabilities>,
    pub transport: Option<TransportKind>,
    /// True when a USB HID session also has an active BLE GATT control side-channel (`USB + BLE`).
    #[serde(default)]
    pub ble_control_linked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ble_companion: Option<BleCompanion>,
    pub model: String,
    pub device_name: Option<String>,
    pub firmware_version: Option<String>,
    pub battery_percent: Option<u8>,
    pub active_codec: Option<BluetoothCodec>,
    #[serde(default)]
    pub usb_audio_format: Option<UsbAudioFormat>,
    pub volume: Option<u8>,
    pub volume_steps: Option<VolumeSteps>,
    pub volume_limit: Option<u8>,
    #[serde(default)]
    pub call_volume: Option<u8>,
    #[serde(default)]
    pub tip_volume: Option<u8>,
    #[serde(default)]
    pub channel_balance_db: Option<i8>,
    pub gain: Option<GainLevel>,
    pub dac_filter: Option<u8>,
    #[serde(default)]
    pub distortion_h2: Option<u8>,
    #[serde(default)]
    pub distortion_h3: Option<u8>,
    pub eq_enabled: Option<bool>,
    pub eq_preset: Option<u8>,
    pub master_gain_db: Option<f32>,
    pub peq_bands: Vec<PeqBand>,
    pub brightness: Option<u8>,
    pub screen_timeout_sec: Option<u8>,
    #[serde(default)]
    pub wake_screen_power_only: Option<bool>,
    pub screen_rotation: Option<ScreenRotation>,
    pub charge_protection: Option<bool>,
    pub car_mode: Option<bool>,
    pub uac_mode: Option<UacMode>,
    pub bt_multipoint: Option<bool>,
    pub idle_power_off_min: Option<u8>,
    #[serde(default)]
    pub lockscreen_buttons: Option<bool>,
    #[serde(default)]
    pub prev_single_action: Option<u8>,
    #[serde(default)]
    pub prev_double_action: Option<u8>,
    #[serde(default)]
    pub next_single_action: Option<u8>,
    #[serde(default)]
    pub next_double_action: Option<u8>,
    #[serde(default)]
    pub wheel_double_action: Option<u8>,
    pub bt_codecs_mask: Option<u8>,
    #[serde(default)]
    pub bt_codecs_supported_mask: Option<u8>,
    /// Canonical derived presentation labels and section visibility flags.
    #[serde(default)]
    pub display: DeviceDisplay,
}

impl DeviceState {
    /// Merge a USB HID snapshot (audio format + UAC PEQ) with a concurrent BLE GATT
    /// control snapshot (firmware, battery, volume, gain, DAC filter, display, device settings).
    pub fn merge_hybrid_usb_ble(usb: &DeviceState, ble: &DeviceState) -> DeviceState {
        let mut merged = ble.clone();
        merged.connected = usb.connected;
        merged.stale = false;
        merged.transport = Some(TransportKind::UsbHid);
        merged.ble_control_linked = true;
        merged.driver_id = usb.driver_id.clone().or_else(|| ble.driver_id.clone());
        if !usb.model.is_empty() {
            merged.model = usb.model.clone();
        }
        merged.usb_audio_format = usb.usb_audio_format.clone();
        merged.active_codec = None;
        merged.eq_enabled = usb.eq_enabled;
        merged.eq_preset = usb.eq_preset;
        merged.master_gain_db = usb.master_gain_db;
        merged.peq_bands = usb.peq_bands.clone();
        merged.capabilities = match (&usb.capabilities, &ble.capabilities) {
            (Some(u), Some(b)) => Some(DeviceCapabilities::merge_hybrid_usb_ble(u, b)),
            (Some(u), None) => Some(u.clone()),
            (None, Some(b)) => Some(b.clone()),
            (None, None) => None,
        };
        merged.sync_derived();
        merged
    }

    /// Resolve the active EQ preset label via the active driver, honoring transport semantics.
    pub fn eq_preset_label(&self) -> Option<&'static str> {
        let id = self.eq_preset?;
        if self.transport == Some(TransportKind::UsbHid) {
            if self
                .capabilities
                .as_ref()
                .is_some_and(|c| c.peq_switch_on_device)
            {
                match self.eq_enabled {
                    Some(false) => return Some("OFF"),
                    None => return None,
                    Some(true) => {}
                }
            } else if id == 0 {
                return Some("OFF");
            }
        }
        let driver = DriverRegistry::global().resolve_or_default(self.driver_id.as_deref());
        driver
            .eq_presets()
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.label)
    }

    pub fn dac_filter_name(&self) -> Option<&'static str> {
        let id = self.dac_filter?;
        let driver = DriverRegistry::global().resolve_or_default(self.driver_id.as_deref());
        driver
            .dac_filters()
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.name)
    }

    /// Recompute `display` labels & capability section visibility from current state fields.
    pub fn sync_derived(&mut self) {
        let codec_label = match self.active_codec {
            None => "—".to_string(),
            Some(BluetoothCodec::None) => "Idle".to_string(),
            Some(BluetoothCodec::Unknown(code)) => format!("#{code}"),
            Some(other) => other.label().to_string(),
        };
        let usb_stream_label = self
            .usb_audio_format
            .as_ref()
            .map(UsbAudioFormat::compact_label)
            .unwrap_or_else(|| "USB Audio".to_string());
        let active_eq_preset_label = self
            .eq_preset_label()
            .map(str::to_string)
            .or_else(|| self.eq_preset.map(|id| format!("#{id}")));
        let dac_filter_name = self.dac_filter_name().map(str::to_string);
        let sections = if !self.connected {
            DeviceSections {
                overview_audio: true,
                quick_device_strip: false,
                peq_tab: true,
                device_tab: true,
                display_power_card: true,
                audio_card: true,
                bt_buttons_card: true,
                danger_zone: true,
            }
        } else {
            self.capabilities
                .as_ref()
                .map(DeviceCapabilities::sections)
                .unwrap_or(DeviceSections {
                    overview_audio: true,
                    quick_device_strip: false,
                    peq_tab: true,
                    device_tab: true,
                    display_power_card: true,
                    audio_card: true,
                    bt_buttons_card: true,
                    danger_zone: true,
                })
        };
        self.display = DeviceDisplay {
            codec_label,
            usb_stream_label,
            active_eq_preset_label,
            dac_filter_name,
            sections,
        };
    }

    /// Short device identifier for menu bar title (e.g. `BTR17`).
    pub fn short_model(&self) -> &str {
        if self.model.is_empty() {
            "DacPilot"
        } else {
            self.model.strip_prefix("FiiO ").unwrap_or(&self.model)
        }
    }

    /// Compact menu bar label, e.g. `BTR17 · LDAC · 78%` or `BTR17 USB · USER1`.
    pub fn tray_title(&self) -> String {
        if !self.connected {
            return if self.stale && !self.model.is_empty() {
                format!("{} · Offline", self.short_model())
            } else {
                String::new()
            };
        }

        let short = self.short_model();
        match self.transport {
            Some(TransportKind::UsbHid) => {
                let mut parts = vec![format!("{short} USB")];
                if let Some(preset) = self.eq_preset_label() {
                    if preset != "OFF" {
                        parts.push(preset.to_string());
                    }
                }
                if let Some(fmt) = &self.usb_audio_format {
                    parts.push(fmt.sample_rate_label());
                } else if parts.len() == 1 {
                    if let Some(preset) = self.eq_preset_label() {
                        parts.push(format!("EQ {preset}"));
                    }
                }
                parts.join(" · ")
            }
            Some(TransportKind::Ble) | Some(TransportKind::Spp) => {
                let mut parts = vec![short.to_string()];
                if let Some(codec) = self.active_codec {
                    if codec != BluetoothCodec::None {
                        parts.push(codec.label().to_string());
                    }
                }
                if let Some(bat) = self.battery_percent {
                    parts.push(format!("{bat}%"));
                }
                parts.join(" · ")
            }
            None => short.to_string(),
        }
    }

    /// Richer hover tooltip for the system tray icon.
    pub fn tray_tooltip(&self) -> String {
        if !self.connected {
            return if self.stale && !self.model.is_empty() {
                format!("DacPilot — {} disconnected (reconnecting…)", self.model)
            } else {
                "DacPilot — No DAC connected".into()
            };
        }

        let mut parts = vec![self.model.clone()];
        match self.transport {
            Some(TransportKind::UsbHid) => {
                parts.push(if self.ble_control_linked {
                    "USB + BLE".into()
                } else {
                    "USB HID".into()
                });
                if let Some(info) = &self.ble_companion {
                    if self.ble_control_linked && !info.verified {
                        let access = if info.allows_writes() {
                            "control enabled"
                        } else {
                            "read only"
                        };
                        parts.push(format!("BLE matched by model ({access})"));
                    } else if !self.ble_control_linked && info.selected.is_some() {
                        parts.push("BLE connection lost".into());
                    }
                }
                if let Some(fmt) = &self.usb_audio_format {
                    parts.push(fmt.compact_label());
                }
                if let Some(bat) = self.battery_percent {
                    parts.push(format!("Battery {bat}%"));
                }
                if let Some(preset) = self.eq_preset_label() {
                    parts.push(format!("PEQ: {preset}"));
                }
            }
            Some(TransportKind::Ble) | Some(TransportKind::Spp) => {
                parts.push("BLE".into());
                if let Some(codec) = self.active_codec {
                    if codec != BluetoothCodec::None {
                        parts.push(codec.label().into());
                    }
                }
                if let Some(bat) = self.battery_percent {
                    parts.push(format!("Battery {bat}%"));
                }
                if let Some(vol) = self.volume {
                    let max_v = self.volume_steps.map(|s| s.max_volume()).unwrap_or(60);
                    parts.push(format!("Vol {vol}/{max_v}"));
                }
            }
            None => {}
        }
        parts.join(" · ")
    }

    /// Mark this snapshot as disconnected while preserving the last telemetry as stale.
    pub fn mark_stale(&mut self) {
        self.connected = false;
        self.ble_control_linked = false;
        self.ble_companion = None;
        self.stale = !self.model.is_empty();
        self.sync_derived();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_audio_format_labels() {
        let f44 = UsbAudioFormat {
            device_name: "FIIO BTR17".into(),
            sample_rate_hz: 44_100,
            bit_depth: Some(24),
            channels: Some(2),
        };
        assert_eq!(f44.sample_rate_label(), "44.1 kHz");
        assert_eq!(f44.compact_label(), "44.1 kHz / 24-bit");

        let f96 = UsbAudioFormat {
            device_name: "FIIO BTR17".into(),
            sample_rate_hz: 96_000,
            bit_depth: Some(32),
            channels: Some(2),
        };
        assert_eq!(f96.sample_rate_label(), "96 kHz");
        assert_eq!(f96.compact_label(), "96 kHz / 32-bit");
    }

    #[test]
    fn tray_title_formats_ble_usb_and_stale() {
        let mut st = DeviceState {
            connected: true,
            transport: Some(TransportKind::Ble),
            model: "FiiO BTR17".into(),
            active_codec: Some(BluetoothCodec::Ldac),
            battery_percent: Some(78),
            volume: Some(42),
            volume_steps: Some(VolumeSteps::Steps60),
            ..Default::default()
        };
        assert_eq!(st.tray_title(), "BTR17 · LDAC · 78%");
        assert_eq!(
            st.tray_tooltip(),
            "FiiO BTR17 · BLE · LDAC · Battery 78% · Vol 42/60"
        );

        st.mark_stale();
        assert!(!st.connected);
        assert!(st.stale);
        assert_eq!(st.tray_title(), "BTR17 · Offline");

        let usb = DeviceState {
            connected: true,
            transport: Some(TransportKind::UsbHid),
            model: "FiiO BTR17".into(),
            eq_preset: Some(160),
            eq_enabled: Some(true),
            usb_audio_format: Some(UsbAudioFormat {
                device_name: "FIIO BTR17".into(),
                sample_rate_hz: 96_000,
                bit_depth: Some(24),
                channels: Some(2),
            }),
            ..Default::default()
        };
        assert_eq!(usb.eq_preset_label(), Some("USER1"));
        assert_eq!(usb.tray_title(), "BTR17 USB · USER1 · 96 kHz");

        let mut usb_off = DeviceState {
            connected: true,
            transport: Some(TransportKind::UsbHid),
            model: "FiiO BTR17".into(),
            capabilities: Some(crate::DeviceCapabilities::btr17_usb()),
            eq_preset: Some(0),
            eq_enabled: Some(false),
            ..Default::default()
        };
        usb_off.sync_derived();
        assert_eq!(usb_off.eq_preset_label(), Some("OFF"));
        assert_eq!(
            usb_off.display.active_eq_preset_label.as_deref(),
            Some("OFF")
        );
        assert!(!usb_off.display.sections.device_tab);
        assert!(usb_off.display.sections.peq_tab);
        assert_eq!(usb_off.tray_title(), "BTR17 USB · EQ OFF");

        let mut ble_jazz = DeviceState {
            connected: true,
            transport: Some(TransportKind::Ble),
            model: "FiiO BTR17".into(),
            capabilities: Some(crate::DeviceCapabilities::btr17_ble()),
            eq_preset: Some(0),
            eq_enabled: Some(true),
            active_codec: Some(BluetoothCodec::AptXHD),
            ..Default::default()
        };
        ble_jazz.sync_derived();
        assert_eq!(
            ble_jazz.display.active_eq_preset_label.as_deref(),
            Some("Jazz")
        );
        assert_eq!(ble_jazz.display.codec_label, "aptX-HD");
        assert!(ble_jazz.display.sections.device_tab);
    }

    #[test]
    fn merge_hybrid_usb_ble_combines_usb_peq_and_ble_settings() {
        let usb = DeviceState {
            connected: true,
            driver_id: Some("fiio-btr17".into()),
            capabilities: Some(DeviceCapabilities::btr17_usb()),
            transport: Some(TransportKind::UsbHid),
            model: "FiiO BTR17".into(),
            usb_audio_format: Some(UsbAudioFormat {
                device_name: "FIIO BTR17".into(),
                sample_rate_hz: 96_000,
                bit_depth: Some(16),
                channels: Some(2),
            }),
            eq_enabled: Some(false),
            eq_preset: Some(0),
            ..Default::default()
        };
        let ble = DeviceState {
            connected: true,
            driver_id: Some("fiio-btr17".into()),
            capabilities: Some(DeviceCapabilities::btr17_ble()),
            transport: Some(TransportKind::Ble),
            model: "FiiO BTR17".into(),
            firmware_version: Some("1.28".into()),
            battery_percent: Some(80),
            active_codec: Some(BluetoothCodec::None),
            volume: Some(54),
            volume_steps: Some(VolumeSteps::Steps120),
            gain: Some(GainLevel::Low),
            dac_filter: Some(2),
            brightness: Some(5),
            eq_enabled: Some(true),
            eq_preset: Some(160),
            ..Default::default()
        };

        let merged = DeviceState::merge_hybrid_usb_ble(&usb, &ble);
        assert!(merged.connected);
        assert!(merged.ble_control_linked);
        assert_eq!(merged.transport, Some(TransportKind::UsbHid));
        assert_eq!(merged.active_codec, None);
        // USB owns UAC PEQ & audio format
        assert_eq!(merged.eq_enabled, Some(false));
        assert_eq!(merged.eq_preset, Some(0));
        assert_eq!(
            merged.display.active_eq_preset_label.as_deref(),
            Some("OFF")
        );
        assert_eq!(merged.display.usb_stream_label, "96 kHz / 16-bit");
        // BLE supplies volume, gain, DAC filter, display, battery, firmware
        assert_eq!(merged.firmware_version.as_deref(), Some("1.28"));
        assert_eq!(merged.battery_percent, Some(80));
        assert_eq!(merged.volume, Some(54));
        assert_eq!(merged.gain, Some(GainLevel::Low));
        assert_eq!(merged.dac_filter, Some(2));
        assert_eq!(merged.brightness, Some(5));
        let caps = merged.capabilities.as_ref().unwrap();
        assert!(caps.has_usb_audio_stream);
        assert!(!caps.has_bluetooth_codec);
        assert!(caps.has_peq && caps.peq_needs_save_to_dac && !caps.has_eq_switch);
        assert!(caps.has_volume && caps.has_gain && caps.has_dac_filter && caps.has_display);
        assert!(merged.display.sections.device_tab);
        assert!(merged.display.sections.overview_audio);
        assert!(merged.tray_tooltip().contains("USB + BLE"));
    }
}
