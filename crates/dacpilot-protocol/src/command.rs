use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::device::{
    DeviceState, GainLevel, PeqBand, ScreenRotation, TransportKind, UacMode, VolumeSteps,
};
use crate::driver::DeviceCapabilities;
use crate::fiio_gaia_v3::{
    decode_screen_timeout_sec, encode_device_name, encode_screen_timeout_sec,
};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CommandError {
    #[error("Bluetooth device name cannot be empty")]
    EmptyDeviceName,
    #[error("PEQ band index {index} exceeds the device layout ({slots} slots)")]
    BandOutsideLayout { index: u8, slots: u8 },
    #[error("duplicate PEQ band index {0}")]
    DuplicateBand(u8),
    #[error("command '{0}' is not supported by active device capabilities")]
    UnsupportedByCapabilities(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonSlot {
    PrevSingle,
    PrevDouble,
    NextSingle,
    NextDouble,
    WheelDouble,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DangerAction {
    PowerOff,
    ClearPairing,
    FactoryReset,
}

impl DangerAction {
    pub fn name(self) -> &'static str {
        match self {
            Self::PowerOff => "power_off",
            Self::ClearPairing => "clear_pairing",
            Self::FactoryReset => "factory_reset",
        }
    }

    pub fn is_supported_by(self, caps: &DeviceCapabilities) -> bool {
        caps.has_danger_zone
    }

    pub fn disconnects_device(self) -> bool {
        matches!(self, Self::PowerOff | Self::FactoryReset)
    }
}

/// Canonical reversible control request targeting a connected DAC/AMP.
///
/// Owns input normalization (clamping/rounding), capability validation, and
/// optimistic `DeviceState` updates so CLI, tray, and desktop UI never drift
/// from wire-level ranges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeviceCommand {
    SetVolume {
        value: u8,
    },
    SetVolumeLimit {
        limit: u8,
    },
    SetCallVolume {
        value: u8,
    },
    SetTipVolume {
        value: u8,
    },
    SetChannelBalance {
        db: i8,
    },
    SetVolumeSteps {
        steps: VolumeSteps,
    },
    SetGain {
        gain: GainLevel,
    },
    SetDacFilter {
        id: u8,
    },
    SetDistortionComp {
        h2: u8,
        h3: u8,
    },
    SetEqEnabled {
        enabled: bool,
    },
    SetEqPreset {
        id: u8,
    },
    SetPeqBand {
        band: PeqBand,
    },
    SetMasterGain {
        gain_db: f32,
    },
    ApplyPeqBands {
        master_gain_db: f32,
        bands: Vec<PeqBand>,
    },
    ResetEq,
    SaveUsbPeq,
    SetBrightness {
        level: u8,
    },
    SetScreenTimeout {
        seconds: u8,
    },
    SetWakeScreenPowerOnly {
        power_only: bool,
    },
    SetScreenRotation {
        rotation: ScreenRotation,
    },
    SetChargeProtection {
        enabled: bool,
    },
    SetCarMode {
        enabled: bool,
    },
    SetUacMode {
        mode: UacMode,
    },
    SetBtMultipoint {
        enabled: bool,
    },
    SetBtCodecsMask {
        mask: u8,
    },
    SetIdlePowerOff {
        minutes: u8,
    },
    SetLockscreenButtons {
        enabled: bool,
    },
    SetButtonMapping {
        slot: ButtonSlot,
        action: u8,
    },
    SetDeviceName {
        name: String,
    },
}

fn normalize_master_gain(gain_db: f32) -> f32 {
    let finite = if gain_db.is_finite() { gain_db } else { 0.0 };
    (finite.clamp(-24.0, 12.0) * 10.0).round() / 10.0
}

pub fn normalize_peq_band(band: &PeqBand) -> PeqBand {
    let gain = if band.gain_db.is_finite() {
        band.gain_db
    } else {
        0.0
    };
    let q = if band.q.is_finite() { band.q } else { 1.0 };
    PeqBand {
        index: band.index,
        freq_hz: band.freq_hz.clamp(20, 20_000),
        gain_db: (gain.clamp(-12.0, 12.0) * 10.0).round() / 10.0,
        q: (q.clamp(0.1, 20.0) * 100.0).round() / 100.0,
        filter_type: band.filter_type,
    }
}

impl DeviceCommand {
    pub fn name(&self) -> &'static str {
        match self {
            Self::SetVolume { .. } => "set_volume",
            Self::SetVolumeLimit { .. } => "set_volume_limit",
            Self::SetCallVolume { .. } => "set_call_volume",
            Self::SetTipVolume { .. } => "set_tip_volume",
            Self::SetChannelBalance { .. } => "set_channel_balance",
            Self::SetVolumeSteps { .. } => "set_volume_steps",
            Self::SetGain { .. } => "set_gain",
            Self::SetDacFilter { .. } => "set_dac_filter",
            Self::SetDistortionComp { .. } => "set_distortion_comp",
            Self::SetEqEnabled { .. } => "set_eq_enabled",
            Self::SetEqPreset { .. } => "set_eq_preset",
            Self::SetPeqBand { .. } => "set_peq_band",
            Self::SetMasterGain { .. } => "set_master_gain",
            Self::ApplyPeqBands { .. } => "apply_peq_bands",
            Self::ResetEq => "reset_eq",
            Self::SaveUsbPeq => "save_usb_peq",
            Self::SetBrightness { .. } => "set_brightness",
            Self::SetScreenTimeout { .. } => "set_screen_timeout",
            Self::SetWakeScreenPowerOnly { .. } => "set_wake_screen_power_only",
            Self::SetScreenRotation { .. } => "set_screen_rotation",
            Self::SetChargeProtection { .. } => "set_charge_protection",
            Self::SetCarMode { .. } => "set_car_mode",
            Self::SetUacMode { .. } => "set_uac_mode",
            Self::SetBtMultipoint { .. } => "set_bt_multipoint",
            Self::SetBtCodecsMask { .. } => "set_bt_codecs_mask",
            Self::SetIdlePowerOff { .. } => "set_idle_power_off",
            Self::SetLockscreenButtons { .. } => "set_lockscreen_buttons",
            Self::SetButtonMapping { .. } => "set_button_mapping",
            Self::SetDeviceName { .. } => "set_device_name",
        }
    }

    /// True when this command targets PEQ / EQ preset state (routed to USB HID UAC PEQ in hybrid mode).
    pub fn is_peq_command(&self) -> bool {
        matches!(
            self,
            Self::SetEqEnabled { .. }
                | Self::SetEqPreset { .. }
                | Self::SetPeqBand { .. }
                | Self::SetMasterGain { .. }
                | Self::ApplyPeqBands { .. }
                | Self::ResetEq
                | Self::SaveUsbPeq
        )
    }

    /// Clamp and validate all parameters to exact wire-legal bounds.
    pub fn normalize(self) -> Result<Self, CommandError> {
        Ok(match self {
            Self::SetVolume { value } => Self::SetVolume {
                value: value.min(120),
            },
            Self::SetVolumeLimit { limit } => Self::SetVolumeLimit {
                limit: limit.clamp(20, 120),
            },
            Self::SetCallVolume { value } => Self::SetCallVolume {
                value: value.min(120),
            },
            Self::SetTipVolume { value } => Self::SetTipVolume {
                value: value.min(120),
            },
            Self::SetChannelBalance { db } => Self::SetChannelBalance {
                db: db.clamp(-12, 12),
            },
            Self::SetVolumeSteps { steps } => Self::SetVolumeSteps { steps },
            Self::SetGain { gain } => Self::SetGain { gain },
            Self::SetDacFilter { id } => Self::SetDacFilter { id: id.min(7) },
            Self::SetDistortionComp { h2, h3 } => Self::SetDistortionComp {
                h2: h2.min(5),
                h3: h3.min(5),
            },
            Self::SetEqEnabled { enabled } => Self::SetEqEnabled { enabled },
            Self::SetEqPreset { id } => Self::SetEqPreset { id },
            Self::SetPeqBand { band } => Self::SetPeqBand {
                band: normalize_peq_band(&band),
            },
            Self::SetMasterGain { gain_db } => Self::SetMasterGain {
                gain_db: normalize_master_gain(gain_db),
            },
            Self::ApplyPeqBands {
                master_gain_db,
                bands,
            } => {
                let mut normalized: Vec<PeqBand> = bands.iter().map(normalize_peq_band).collect();
                normalized.sort_by_key(|b| b.index);
                Self::ApplyPeqBands {
                    master_gain_db: normalize_master_gain(master_gain_db),
                    bands: normalized,
                }
            }
            Self::ResetEq => Self::ResetEq,
            Self::SaveUsbPeq => Self::SaveUsbPeq,
            Self::SetBrightness { level } => Self::SetBrightness {
                level: level.clamp(1, 5),
            },
            Self::SetScreenTimeout { seconds } => Self::SetScreenTimeout {
                seconds: decode_screen_timeout_sec(encode_screen_timeout_sec(seconds)),
            },
            Self::SetWakeScreenPowerOnly { power_only } => {
                Self::SetWakeScreenPowerOnly { power_only }
            }
            Self::SetScreenRotation { rotation } => Self::SetScreenRotation { rotation },
            Self::SetChargeProtection { enabled } => Self::SetChargeProtection { enabled },
            Self::SetCarMode { enabled } => Self::SetCarMode { enabled },
            Self::SetUacMode { mode } => Self::SetUacMode { mode },
            Self::SetBtMultipoint { enabled } => Self::SetBtMultipoint { enabled },
            Self::SetBtCodecsMask { mask } => Self::SetBtCodecsMask { mask },
            Self::SetIdlePowerOff { minutes } => Self::SetIdlePowerOff {
                minutes: minutes.min(30),
            },
            Self::SetLockscreenButtons { enabled } => Self::SetLockscreenButtons { enabled },
            Self::SetButtonMapping { slot, action } => Self::SetButtonMapping { slot, action },
            Self::SetDeviceName { name } => {
                let bytes = encode_device_name(&name);
                if bytes.is_empty() {
                    return Err(CommandError::EmptyDeviceName);
                }
                let clean = String::from_utf8(bytes).unwrap_or_default();
                Self::SetDeviceName { name: clean }
            }
        })
    }

    pub fn is_supported_by(&self, caps: &DeviceCapabilities) -> bool {
        match self {
            Self::SetVolume { .. } => caps.has_volume,
            Self::SetVolumeLimit { .. } => caps.has_volume_limit,
            Self::SetCallVolume { .. } | Self::SetTipVolume { .. } => caps.has_call_tip_volume,
            Self::SetChannelBalance { .. } => caps.has_channel_balance,
            Self::SetVolumeSteps { .. } => caps.has_volume && caps.volume_scales.len() > 1,
            Self::SetGain { .. } => caps.has_gain,
            Self::SetDacFilter { .. } => caps.has_dac_filter,
            Self::SetDistortionComp { .. } => caps.has_distortion_comp,
            Self::SetEqEnabled { .. } => {
                caps.has_eq_switch || (caps.has_peq && !caps.peq_switch_on_device)
            }
            Self::SetEqPreset { .. } => caps.has_eq_switch || caps.has_peq,
            Self::SetPeqBand { .. }
            | Self::SetMasterGain { .. }
            | Self::ApplyPeqBands { .. }
            | Self::ResetEq => caps.has_peq && caps.peq_bands > 0,
            // BTR17 uses the verified, slot-addressed save operation.
            Self::SaveUsbPeq => {
                caps.has_peq && caps.peq_needs_save_to_dac && !caps.peq_switch_on_device
            }
            Self::SetBrightness { .. }
            | Self::SetScreenTimeout { .. }
            | Self::SetWakeScreenPowerOnly { .. } => caps.has_display,
            Self::SetScreenRotation { .. } => caps.has_screen_rotation,
            Self::SetChargeProtection { .. } => caps.has_charge_protection,
            Self::SetCarMode { .. } => caps.has_car_mode,
            Self::SetUacMode { .. } => caps.has_uac_mode,
            Self::SetBtMultipoint { .. } => caps.has_bt_multipoint,
            Self::SetBtCodecsMask { .. } => caps.has_bt_codec_mask,
            Self::SetIdlePowerOff { .. } => caps.has_idle_power_off,
            Self::SetLockscreenButtons { .. } | Self::SetButtonMapping { .. } => {
                caps.has_button_mapping
            }
            Self::SetDeviceName { .. } => caps.has_device_rename,
        }
    }

    /// Validate against `caps` and normalize in one step before sending to hardware.
    pub fn prepare(self, caps: &DeviceCapabilities) -> Result<Self, CommandError> {
        if !self.is_supported_by(caps) {
            return Err(CommandError::UnsupportedByCapabilities(self.name()));
        }
        let mut command = self.normalize()?;
        let slots = caps.peq_bands;
        match &mut command {
            Self::SetPeqBand { band } if band.index >= slots => {
                return Err(CommandError::BandOutsideLayout {
                    index: band.index,
                    slots,
                });
            }
            Self::ApplyPeqBands { bands, .. } => {
                let mut layout = crate::peq::default_flat_bands_for_count(slots);
                let mut previous = None;
                for band in bands.drain(..) {
                    let index = band.index;
                    if previous == Some(index) {
                        return Err(CommandError::DuplicateBand(index));
                    }
                    previous = Some(index);
                    if let Some(slot) = layout.get_mut(usize::from(index)) {
                        *slot = band;
                    } else if band.gain_db != 0.0 {
                        return Err(CommandError::BandOutsideLayout { index, slots });
                    }
                }
                *bands = layout;
            }
            _ => {}
        }
        Ok(command)
    }

    /// Apply this (already normalized) command optimistically to `DeviceState`.
    pub fn apply_optimistic(&self, st: &mut DeviceState) {
        match self {
            Self::SetVolume { value } => st.volume = Some(*value),
            Self::SetVolumeLimit { limit } => st.volume_limit = Some(*limit),
            Self::SetCallVolume { value } => st.call_volume = Some(*value),
            Self::SetTipVolume { value } => st.tip_volume = Some(*value),
            Self::SetChannelBalance { db } => st.channel_balance_db = Some(*db),
            Self::SetVolumeSteps { steps } => st.volume_steps = Some(*steps),
            Self::SetGain { gain } => st.gain = Some(*gain),
            Self::SetDacFilter { id } => st.dac_filter = Some(*id),
            Self::SetDistortionComp { h2, h3 } => {
                st.distortion_h2 = Some(*h2);
                st.distortion_h3 = Some(*h3);
            }
            Self::SetEqEnabled { enabled } => {
                st.eq_enabled = Some(*enabled);
                if st.transport == Some(TransportKind::UsbHid) {
                    st.eq_preset = Some(if *enabled { 160 } else { 0 });
                    if !*enabled {
                        st.master_gain_db = None;
                        st.peq_bands.clear();
                    }
                }
            }
            Self::SetEqPreset { id } => {
                st.eq_preset = Some(*id);
                if st.transport == Some(TransportKind::UsbHid)
                    && !st
                        .capabilities
                        .as_ref()
                        .is_some_and(|c| c.peq_switch_on_device)
                {
                    st.eq_enabled = Some(*id != 0 && *id != 240);
                    if *id == 0 {
                        st.master_gain_db = None;
                        st.peq_bands.clear();
                    }
                }
            }
            Self::SetPeqBand { band } => {
                if let Some(existing) = st.peq_bands.iter_mut().find(|b| b.index == band.index) {
                    *existing = band.clone();
                } else {
                    st.peq_bands.push(band.clone());
                    st.peq_bands.sort_by_key(|b| b.index);
                }
            }
            Self::SetMasterGain { gain_db } => st.master_gain_db = Some(*gain_db),
            Self::ApplyPeqBands {
                master_gain_db,
                bands,
            } => {
                st.master_gain_db = Some(*master_gain_db);
                st.peq_bands = bands.clone();
                st.peq_bands.sort_by_key(|b| b.index);
            }
            Self::ResetEq | Self::SaveUsbPeq => {}
            Self::SetBrightness { level } => st.brightness = Some(*level),
            Self::SetScreenTimeout { seconds } => st.screen_timeout_sec = Some(*seconds),
            Self::SetWakeScreenPowerOnly { power_only } => {
                st.wake_screen_power_only = Some(*power_only)
            }
            Self::SetScreenRotation { rotation } => st.screen_rotation = Some(*rotation),
            Self::SetChargeProtection { enabled } => st.charge_protection = Some(*enabled),
            Self::SetCarMode { enabled } => st.car_mode = Some(*enabled),
            Self::SetUacMode { mode } => st.uac_mode = Some(*mode),
            Self::SetBtMultipoint { enabled } => st.bt_multipoint = Some(*enabled),
            Self::SetBtCodecsMask { mask } => st.bt_codecs_mask = Some(*mask),
            Self::SetIdlePowerOff { minutes } => st.idle_power_off_min = Some(*minutes),
            Self::SetLockscreenButtons { enabled } => st.lockscreen_buttons = Some(*enabled),
            Self::SetButtonMapping { slot, action } => match slot {
                ButtonSlot::PrevSingle => st.prev_single_action = Some(*action),
                ButtonSlot::PrevDouble => st.prev_double_action = Some(*action),
                ButtonSlot::NextSingle => st.next_single_action = Some(*action),
                ButtonSlot::NextDouble => st.next_double_action = Some(*action),
                ButtonSlot::WheelDouble => st.wheel_double_action = Some(*action),
            },
            Self::SetDeviceName { name } => st.device_name = Some(name.clone()),
        }
    }
}

/// Optional PEQ state read back by a transport immediately after an EQ preset/reset command.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncedPeq {
    pub eq_enabled: Option<bool>,
    pub eq_preset: Option<u8>,
    pub master_gain_db: Option<f32>,
    pub peq_bands: Option<Vec<PeqBand>>,
}

/// Outcome of executing a `DeviceCommand` over a transport.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandOutcome {
    pub normalized: DeviceCommand,
    pub synced_peq: Option<SyncedPeq>,
}

impl CommandOutcome {
    pub fn apply_to(&self, st: &mut DeviceState) {
        self.normalized.apply_optimistic(st);
        if let Some(synced) = &self.synced_peq {
            if let Some(en) = synced.eq_enabled {
                st.eq_enabled = Some(en);
            }
            if let Some(preset) = synced.eq_preset {
                st.eq_preset = Some(preset);
            }
            if synced.master_gain_db.is_some()
                || st.eq_preset == Some(0)
                || (st
                    .capabilities
                    .as_ref()
                    .is_some_and(|c| c.peq_switch_on_device)
                    && synced.eq_enabled == Some(false))
            {
                st.master_gain_db = synced.master_gain_db;
            }
            if let Some(bands) = &synced.peq_bands {
                st.peq_bands = bands.clone();
            }
        }
        st.sync_derived();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::PeqFilterType;
    use crate::driver::DriverRegistry;

    #[test]
    fn normalize_clamps_every_bounded_setting_to_wire_range() {
        assert_eq!(
            DeviceCommand::SetVolume { value: 250 }.normalize().unwrap(),
            DeviceCommand::SetVolume { value: 120 }
        );
        assert_eq!(
            DeviceCommand::SetVolumeLimit { limit: 5 }
                .normalize()
                .unwrap(),
            DeviceCommand::SetVolumeLimit { limit: 20 }
        );
        assert_eq!(
            DeviceCommand::SetChannelBalance { db: -30 }
                .normalize()
                .unwrap(),
            DeviceCommand::SetChannelBalance { db: -12 }
        );
        assert_eq!(
            DeviceCommand::SetDistortionComp { h2: 9, h3: 7 }
                .normalize()
                .unwrap(),
            DeviceCommand::SetDistortionComp { h2: 5, h3: 5 }
        );
        assert_eq!(
            DeviceCommand::SetBrightness { level: 0 }
                .normalize()
                .unwrap(),
            DeviceCommand::SetBrightness { level: 1 }
        );
        assert_eq!(
            DeviceCommand::SetScreenTimeout { seconds: 17 }
                .normalize()
                .unwrap(),
            DeviceCommand::SetScreenTimeout { seconds: 15 }
        );
        assert_eq!(
            DeviceCommand::SetIdlePowerOff { minutes: 90 }
                .normalize()
                .unwrap(),
            DeviceCommand::SetIdlePowerOff { minutes: 30 }
        );
        assert_eq!(
            DeviceCommand::SetMasterGain { gain_db: -30.0 }
                .normalize()
                .unwrap(),
            DeviceCommand::SetMasterGain { gain_db: -24.0 }
        );
        assert_eq!(
            DeviceCommand::SetDacFilter { id: 99 }.normalize().unwrap(),
            DeviceCommand::SetDacFilter { id: 7 }
        );
        assert_eq!(
            DeviceCommand::SetPeqBand {
                band: PeqBand {
                    index: 1,
                    freq_hz: 5,
                    gain_db: 18.24,
                    q: 99.9,
                    filter_type: PeqFilterType::Pk,
                }
            }
            .normalize()
            .unwrap(),
            DeviceCommand::SetPeqBand {
                band: PeqBand {
                    index: 1,
                    freq_hz: 20,
                    gain_db: 12.0,
                    q: 20.0,
                    filter_type: PeqFilterType::Pk,
                }
            }
        );
        assert_eq!(
            DeviceCommand::SetDeviceName { name: "   ".into() }.normalize(),
            Err(CommandError::EmptyDeviceName)
        );
        assert_eq!(
            DeviceCommand::SetDeviceName {
                name: "  FiiO BTR17 Custom Name Longer Than 24 Bytes  ".into()
            }
            .normalize()
            .unwrap(),
            DeviceCommand::SetDeviceName {
                name: "FiiO BTR17 Custom Name L".into()
            }
        );
    }

    #[test]
    fn capability_gating_matches_btr17_ble_vs_usb_and_all_drivers() {
        let ble_caps = DeviceCapabilities::btr17_ble();
        let usb_caps = DeviceCapabilities::btr17_usb();
        let ka17_caps = DeviceCapabilities::usb_dongle_full(10, true);

        assert!(DeviceCommand::SetVolume { value: 40 }.is_supported_by(&ble_caps));
        assert!(!DeviceCommand::SetVolume { value: 40 }.is_supported_by(&usb_caps));
        assert!(DeviceCommand::SetVolume { value: 40 }.is_supported_by(&ka17_caps));

        assert!(!DeviceCommand::SaveUsbPeq.is_supported_by(&ble_caps));
        assert!(!DeviceCommand::SaveUsbPeq.is_supported_by(&usb_caps));
        assert!(DeviceCommand::SaveUsbPeq.is_supported_by(&ka17_caps));

        assert!(DeviceCommand::SetEqPreset { id: 160 }.is_supported_by(&usb_caps));
        assert!(!DeviceCommand::SetEqEnabled { enabled: true }.is_supported_by(&usb_caps));

        // BT transmitter (BT11) rejects gain/dac_filter/display, accepts BT codec mask & volume
        let bt11 = DriverRegistry::global().by_id("fiio-bt11").unwrap();
        let bt11_caps = bt11.capabilities(TransportKind::Ble);
        assert!(!DeviceCommand::SetGain {
            gain: GainLevel::High
        }
        .is_supported_by(&bt11_caps));
        assert!(!DeviceCommand::SetDacFilter { id: 0 }.is_supported_by(&bt11_caps));
        assert!(DeviceCommand::SetBtCodecsMask { mask: 0x0f }.is_supported_by(&bt11_caps));
    }

    #[test]
    fn serde_roundtrip_for_tagged_commands_and_danger_actions() {
        let cmd = DeviceCommand::SetButtonMapping {
            slot: ButtonSlot::WheelDouble,
            action: 2,
        };
        let json = serde_json::to_string(&cmd).unwrap();
        assert_eq!(
            json,
            r#"{"type":"set_button_mapping","slot":"wheel_double","action":2}"#
        );
        assert_eq!(serde_json::from_str::<DeviceCommand>(&json).unwrap(), cmd);

        let danger = DangerAction::FactoryReset;
        let djson = serde_json::to_string(&danger).unwrap();
        assert_eq!(djson, r#""factory_reset""#);
        assert_eq!(
            serde_json::from_str::<DangerAction>(&djson).unwrap(),
            danger
        );
        assert!(danger.disconnects_device());
        assert!(!DangerAction::ClearPairing.disconnects_device());
    }

    #[test]
    fn optimistic_usb_eq_preset_zero_clears_bands_and_disables_eq() {
        let mut st = DeviceState {
            transport: Some(TransportKind::UsbHid),
            eq_enabled: Some(true),
            eq_preset: Some(160),
            master_gain_db: Some(-2.0),
            peq_bands: vec![PeqBand {
                index: 0,
                freq_hz: 100,
                gain_db: 2.0,
                q: 1.0,
                filter_type: PeqFilterType::Pk,
            }],
            ..Default::default()
        };
        DeviceCommand::SetEqPreset { id: 0 }.apply_optimistic(&mut st);
        assert_eq!(st.eq_preset, Some(0));
        assert_eq!(st.eq_enabled, Some(false));
        assert_eq!(st.master_gain_db, None);
        assert!(st.peq_bands.is_empty());
    }
}
