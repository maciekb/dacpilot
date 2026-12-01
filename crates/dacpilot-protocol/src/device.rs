use serde::{Deserialize, Serialize};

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
    DacFilterInfo { id: 0, name: "Minimum phase" },
    DacFilterInfo { id: 1, name: "Apodizing fast" },
    DacFilterInfo { id: 2, name: "Fast-linear phase" },
    DacFilterInfo { id: 3, name: "Low ripple fast" },
    DacFilterInfo { id: 4, name: "Slow-linear phase" },
    DacFilterInfo { id: 5, name: "Fast-minimum" },
    DacFilterInfo { id: 6, name: "Slow-minimum" },
    DacFilterInfo { id: 7, name: "Low Dispersion S" },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EqPresetInfo {
    pub id: u8,
    pub label: &'static str,
    pub custom: bool,
}

pub const BTR17_EQ_PRESETS: &[EqPresetInfo] = &[
    EqPresetInfo { id: 0, label: "Jazz", custom: false },
    EqPresetInfo { id: 1, label: "Pop", custom: false },
    EqPresetInfo { id: 2, label: "Rock", custom: false },
    EqPresetInfo { id: 3, label: "Dance", custom: false },
    EqPresetInfo { id: 4, label: "R&B", custom: false },
    EqPresetInfo { id: 5, label: "Classic", custom: false },
    EqPresetInfo { id: 6, label: "Hip-Hop", custom: false },
    EqPresetInfo { id: 160, label: "USER1", custom: true },
    EqPresetInfo { id: 161, label: "USER2", custom: true },
    EqPresetInfo { id: 162, label: "USER3", custom: true },
    EqPresetInfo { id: 163, label: "USER4", custom: true },
    EqPresetInfo { id: 164, label: "USER5", custom: true },
    EqPresetInfo { id: 165, label: "USER6", custom: true },
    EqPresetInfo { id: 166, label: "USER7", custom: true },
    EqPresetInfo { id: 167, label: "USER8", custom: true },
    EqPresetInfo { id: 168, label: "USER9", custom: true },
    EqPresetInfo { id: 169, label: "USER10", custom: true },
    EqPresetInfo { id: 240, label: "Bypass", custom: false },
];

/// Device-agnostic snapshot of a connected DAC/AMP.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceState {
    pub connected: bool,
    pub transport: Option<TransportKind>,
    pub model: String,
    pub device_name: Option<String>,
    pub firmware_version: Option<String>,
    pub battery_percent: Option<u8>,
    pub active_codec: Option<BluetoothCodec>,
    pub volume: Option<u8>,
    pub volume_steps: Option<VolumeSteps>,
    pub volume_limit: Option<u8>,
    pub gain: Option<GainLevel>,
    pub dac_filter: Option<u8>,
    pub eq_enabled: Option<bool>,
    pub eq_preset: Option<u8>,
    pub master_gain_db: Option<f32>,
    pub peq_bands: Vec<PeqBand>,
    pub brightness: Option<u8>,
    pub screen_timeout_sec: Option<u8>,
    pub screen_rotation: Option<ScreenRotation>,
    pub charge_protection: Option<bool>,
    pub car_mode: Option<bool>,
    pub uac_mode: Option<UacMode>,
    pub bt_multipoint: Option<bool>,
    pub idle_power_off_min: Option<u8>,
    pub bt_codecs_mask: Option<u8>,
}
