use thiserror::Error;

use crate::command::{ButtonSlot, CommandError, DangerAction, DeviceCommand};
use crate::device::{DeviceState, GainLevel, PeqBand, UacMode};
use crate::driver::{DeviceCapabilities, ProtocolFamily};
use crate::fiio_gaia_legacy::{self, cmd_legacy, FiioGaiaLegacyFrame, GaiaLegacyError};
use crate::fiio_gaia_v3::{
    self, cmd as cmd_v3_4, decode_ble_peq_band, decode_ble_response, decode_device_name_frames,
    decode_field, encode_ble_peq_band, encode_ble_request, encode_brightness,
    encode_channel_balance, encode_device_name, encode_distortion_comp, encode_master_gain_db,
    encode_screen_timeout_sec, DecodedField, FiioGaiaFrame,
};
use crate::fiio_gaia_v3_1::{self, cmd_v3_1, FiioGaiaV31Frame};
use crate::fiio_usb_hid::{
    encode_get, encode_save_to_dac, encode_set, encode_set_band, encode_set_eq_preset,
    encode_set_master_gain, hid_cmd, UsbHidEvent, BTR17_HID_REPORT_LEN,
};
use crate::peq::default_flat_bands_for_count;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("protocol family {0:?} is not yet implemented")]
    UnsupportedProtocol(ProtocolFamily),
    #[error("command '{command}' is not supported on protocol {protocol:?}")]
    UnsupportedOnProtocol {
        command: &'static str,
        protocol: ProtocolFamily,
    },
    #[error(transparent)]
    Command(#[from] CommandError),
}

/// Identifies how a BLE response notification matches an outgoing request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleMatchKey {
    V3_4(u32),
    V3_1(u8),
    Legacy(u16),
}

/// A single BLE exchange step produced by the pure protocol planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BleExchangeStep {
    pub wire_tx: Vec<u8>,
    pub match_key: BleMatchKey,
    pub trace_label: String,
    pub timeout_ms: u64,
    pub idle_gap_ms: Option<u64>,
    pub max_frames: usize,
    pub pacing_ms: u64,
}

impl BleExchangeStep {
    fn single_v3_4(cmd_id: u32, payload: &[u8], timeout_ms: u64, pacing_ms: u64) -> Self {
        Self {
            wire_tx: encode_ble_request(cmd_id, payload),
            match_key: BleMatchKey::V3_4(cmd_id),
            trace_label: format!("GAIA_V3_4 0x{cmd_id:06x}"),
            timeout_ms,
            idle_gap_ms: None,
            max_frames: 1,
            pacing_ms,
        }
    }

    fn multi_v3_4(
        cmd_id: u32,
        payload: &[u8],
        first_timeout_ms: u64,
        idle_gap_ms: u64,
        max_frames: usize,
        pacing_ms: u64,
    ) -> Self {
        Self {
            wire_tx: encode_ble_request(cmd_id, payload),
            match_key: BleMatchKey::V3_4(cmd_id),
            trace_label: format!("GAIA_V3_4 0x{cmd_id:06x}"),
            timeout_ms: first_timeout_ms,
            idle_gap_ms: Some(idle_gap_ms),
            max_frames,
            pacing_ms,
        }
    }

    fn single_v3_1(cmd_id: u8, payload: &[u8], timeout_ms: u64, pacing_ms: u64) -> Self {
        Self {
            wire_tx: fiio_gaia_v3_1::encode_request(cmd_id, payload),
            match_key: BleMatchKey::V3_1(cmd_id),
            trace_label: format!("GAIA_V3_1 0x{cmd_id:02x}"),
            timeout_ms,
            idle_gap_ms: None,
            max_frames: 1,
            pacing_ms,
        }
    }

    fn single_legacy(cmd_id: u16, payload: &[u8], timeout_ms: u64, pacing_ms: u64) -> Self {
        Self {
            wire_tx: fiio_gaia_legacy::encode_request(cmd_id, payload),
            match_key: BleMatchKey::Legacy(cmd_id),
            trace_label: format!("GAIA_LEGACY 0x{cmd_id:04x}"),
            timeout_ms,
            idle_gap_ms: None,
            max_frames: 1,
            pacing_ms,
        }
    }

    pub fn is_multi(&self) -> bool {
        self.idle_gap_ms.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodedBleFrame {
    V3_4(FiioGaiaFrame),
    V3_1(FiioGaiaV31Frame),
    Legacy(FiioGaiaLegacyFrame),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BleFrameMatch {
    Matched(DecodedBleFrame),
    DeviceError(String),
    Ignore,
}

/// Post-write synchronization policy owned by the protocol codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostWriteSync {
    None,
    ReloadPeq { delay_ms: u64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct BleCommandPlan {
    pub normalized: DeviceCommand,
    pub steps: Vec<BleExchangeStep>,
    pub post_sync: PostWriteSync,
}

/// Match an incoming raw BLE notification against the expected `BleMatchKey`.
pub fn ble_match_response(match_key: BleMatchKey, raw: &[u8]) -> BleFrameMatch {
    match match_key {
        BleMatchKey::V3_4(expected) => match decode_ble_response(raw) {
            Ok(frame) if frame.cmd_id == expected => {
                BleFrameMatch::Matched(DecodedBleFrame::V3_4(frame))
            }
            _ => BleFrameMatch::Ignore,
        },
        BleMatchKey::V3_1(expected) => match fiio_gaia_v3_1::decode_response(raw) {
            Ok(frame) if frame.cmd_id == expected => {
                BleFrameMatch::Matched(DecodedBleFrame::V3_1(frame))
            }
            _ => BleFrameMatch::Ignore,
        },
        BleMatchKey::Legacy(expected) => match fiio_gaia_legacy::decode_response(raw) {
            Ok(frame) if frame.cmd_id == expected => {
                BleFrameMatch::Matched(DecodedBleFrame::Legacy(frame))
            }
            Err(GaiaLegacyError::StatusError(code)) => BleFrameMatch::DeviceError(format!(
                "Legacy GAIA command 0x{expected:04x} status 0x{code:02x}"
            )),
            _ => BleFrameMatch::Ignore,
        },
    }
}

/// Apply one decoded `BT_GAIA_V3_4` field onto `DeviceState`.
pub fn apply_v3_4_field(st: &mut DeviceState, field: DecodedField) {
    match field {
        DecodedField::FirmwareVersion(v) => st.firmware_version = Some(v),
        DecodedField::BatteryPercent(v) => st.battery_percent = Some(v),
        DecodedField::ActiveCodec(v) => st.active_codec = Some(v),
        DecodedField::Volume(v) => st.volume = Some(v),
        DecodedField::CallVolume(v) => st.call_volume = Some(v),
        DecodedField::TipVolume(v) => st.tip_volume = Some(v),
        DecodedField::VolumeLimit(v) => st.volume_limit = Some(v),
        DecodedField::ChannelBalanceDb(v) => st.channel_balance_db = Some(v),
        DecodedField::VolumeSteps(v) => st.volume_steps = Some(v),
        DecodedField::Gain(v) => st.gain = Some(v),
        DecodedField::DacFilter(v) => st.dac_filter = Some(v),
        DecodedField::DistortionComp { h2, h3 } => {
            st.distortion_h2 = Some(h2);
            st.distortion_h3 = Some(h3);
        }
        DecodedField::EqEnabled(v) => st.eq_enabled = Some(v),
        DecodedField::EqPreset(v) => st.eq_preset = Some(v),
        DecodedField::EqMasterGainDb(v) => st.master_gain_db = Some(v),
        DecodedField::EqBand(band) => {
            if let Some(existing) = st.peq_bands.iter_mut().find(|b| b.index == band.index) {
                *existing = band;
            } else {
                st.peq_bands.push(band);
            }
        }
        DecodedField::Brightness(v) => st.brightness = Some(v),
        DecodedField::ScreenTimeoutSec(v) => st.screen_timeout_sec = Some(v),
        DecodedField::WakeScreenPowerOnly(v) => st.wake_screen_power_only = Some(v),
        DecodedField::ScreenRotation(v) => st.screen_rotation = Some(v),
        DecodedField::IdlePowerOffMin(v) => st.idle_power_off_min = Some(v),
        DecodedField::LockscreenButtons(v) => st.lockscreen_buttons = Some(v),
        DecodedField::PrevSingleAction(v) => st.prev_single_action = Some(v),
        DecodedField::PrevDoubleAction(v) => st.prev_double_action = Some(v),
        DecodedField::NextSingleAction(v) => st.next_single_action = Some(v),
        DecodedField::NextDoubleAction(v) => st.next_double_action = Some(v),
        DecodedField::WheelDoubleAction(v) => st.wheel_double_action = Some(v),
        DecodedField::ChargeProtection(v) => st.charge_protection = Some(v),
        DecodedField::CarMode(v) => st.car_mode = Some(v),
        DecodedField::UacMode(v) => st.uac_mode = Some(v),
        DecodedField::BtMultipoint(v) => st.bt_multipoint = Some(v),
        DecodedField::BtCodecsMask(v) => st.bt_codecs_mask = Some(v),
        DecodedField::BtCodecsSupportedMask(v) => st.bt_codecs_supported_mask = Some(v),
        DecodedField::Raw { .. } => {}
    }
}

/// Apply one or more matched BLE response frames for `match_key` onto `DeviceState`.
pub fn apply_ble_response(
    match_key: BleMatchKey,
    frames: &[DecodedBleFrame],
    st: &mut DeviceState,
) {
    match match_key {
        BleMatchKey::V3_4(cmd_v3_4::GET_DEVICE_NAME) => {
            let v3_frames: Vec<FiioGaiaFrame> = frames
                .iter()
                .filter_map(|f| match f {
                    DecodedBleFrame::V3_4(inner) => Some(inner.clone()),
                    _ => None,
                })
                .collect();
            if let Some(name) = decode_device_name_frames(&v3_frames) {
                st.device_name = Some(name);
            }
        }
        BleMatchKey::V3_4(cmd_v3_4::GET_EQ_BAND) => {
            let mut bands: Vec<PeqBand> = frames
                .iter()
                .filter_map(|f| match f {
                    DecodedBleFrame::V3_4(inner) => decode_ble_peq_band(&inner.payload).ok(),
                    _ => None,
                })
                .collect();
            bands.sort_by_key(|b| b.index);
            bands.dedup_by_key(|b| b.index);
            if !bands.is_empty() {
                st.peq_bands = bands;
            }
        }
        BleMatchKey::V3_4(_) => {
            for f in frames {
                if let DecodedBleFrame::V3_4(inner) = f {
                    if let Ok(field) = decode_field(inner) {
                        apply_v3_4_field(st, field);
                    }
                }
            }
        }
        BleMatchKey::V3_1(_) => {
            for f in frames {
                if let DecodedBleFrame::V3_1(inner) = f {
                    fiio_gaia_v3_1::apply_v3_1_frame(st, inner);
                }
            }
        }
        BleMatchKey::Legacy(_) => {
            for f in frames {
                if let DecodedBleFrame::Legacy(inner) = f {
                    fiio_gaia_legacy::apply_legacy_frame(st, inner);
                }
            }
        }
    }
}

/// Capability-gated full-state query plan for a BLE `ProtocolFamily`.
pub fn ble_full_state_plan(
    family: ProtocolFamily,
    caps: &DeviceCapabilities,
) -> Result<Vec<BleExchangeStep>, ProtocolError> {
    let mut steps = Vec::new();
    match family {
        ProtocolFamily::FiioGaiaV3_4 => {
            let mut single_cmds = vec![cmd_v3_4::GET_VERSION];
            if caps.has_battery {
                single_cmds.push(cmd_v3_4::GET_BATTERY);
            }
            if caps.has_bluetooth_codec {
                single_cmds.push(cmd_v3_4::GET_ACTIVE_CODEC);
            }
            if caps.has_volume {
                single_cmds.push(cmd_v3_4::GET_VOLUME);
                if caps.volume_scales.len() > 1 {
                    single_cmds.push(cmd_v3_4::GET_VOLUME_STEPS);
                }
            }
            if caps.has_call_tip_volume {
                single_cmds.push(cmd_v3_4::GET_CALL_VOLUME);
                single_cmds.push(cmd_v3_4::GET_TIP_VOLUME);
            }
            if caps.has_volume_limit {
                single_cmds.push(cmd_v3_4::GET_VOLUME_LIMIT);
            }
            if caps.has_channel_balance {
                single_cmds.push(cmd_v3_4::GET_CHANNEL_BALANCE);
            }
            if caps.has_gain {
                single_cmds.push(cmd_v3_4::GET_GAIN);
            }
            if caps.has_dac_filter {
                single_cmds.push(cmd_v3_4::GET_DAC_FILTER);
            }
            if caps.has_distortion_comp {
                single_cmds.push(cmd_v3_4::GET_DISTORTION_COMP);
            }
            if caps.has_eq_switch {
                single_cmds.push(cmd_v3_4::GET_EQ_SWITCH);
                single_cmds.push(cmd_v3_4::GET_EQ_PRESET);
            }
            if caps.has_peq {
                single_cmds.push(cmd_v3_4::GET_EQ_MASTER_GAIN);
            }
            if caps.has_display {
                single_cmds.push(cmd_v3_4::GET_BRIGHTNESS);
                single_cmds.push(cmd_v3_4::GET_SCREEN_TIMEOUT);
                single_cmds.push(cmd_v3_4::GET_WAKE_SCREEN);
            }
            if caps.has_screen_rotation {
                single_cmds.push(cmd_v3_4::GET_SCREEN_ROTATION);
            }
            if caps.has_charge_protection {
                single_cmds.push(cmd_v3_4::GET_CHARGE_PROTECTION);
            }
            if caps.has_car_mode {
                single_cmds.push(cmd_v3_4::GET_CAR_MODE);
            }
            if caps.has_uac_mode {
                single_cmds.push(cmd_v3_4::GET_UAC_MODE);
            }
            if caps.has_bt_multipoint {
                single_cmds.push(cmd_v3_4::GET_BT_MULTIPOINT);
            }
            if caps.has_idle_power_off {
                single_cmds.push(cmd_v3_4::GET_IDLE_POWER_OFF);
            }
            if caps.has_button_mapping {
                single_cmds.extend_from_slice(&[
                    cmd_v3_4::GET_LOCKSCREEN_BUTTONS,
                    cmd_v3_4::GET_PREV_SINGLE,
                    cmd_v3_4::GET_PREV_DOUBLE,
                    cmd_v3_4::GET_NEXT_SINGLE,
                    cmd_v3_4::GET_NEXT_DOUBLE,
                    cmd_v3_4::GET_WHEEL_DOUBLE,
                ]);
            }
            if caps.has_bt_codec_mask {
                single_cmds.push(cmd_v3_4::GET_BT_CODECS_MASK);
                single_cmds.push(cmd_v3_4::GET_BT_CODECS_SUPPORTED);
            }

            for c in single_cmds {
                steps.push(BleExchangeStep::single_v3_4(c, &[], 1500, 20));
            }
            if caps.has_device_rename {
                steps.push(BleExchangeStep::multi_v3_4(
                    cmd_v3_4::GET_DEVICE_NAME,
                    &[],
                    600,
                    120,
                    6,
                    0,
                ));
            }
            if caps.has_peq {
                let count = caps.peq_bands.max(1);
                steps.push(BleExchangeStep::multi_v3_4(
                    cmd_v3_4::GET_EQ_BAND,
                    &[0, count],
                    800,
                    150,
                    (count as usize) + 2,
                    0,
                ));
            }
        }
        ProtocolFamily::FiioGaiaV3_1 => {
            let mut single_cmds = vec![cmd_v3_1::GET_VERSION];
            if caps.has_battery {
                single_cmds.push(cmd_v3_1::GET_BATTERY);
            }
            if caps.has_bluetooth_codec {
                single_cmds.push(cmd_v3_1::GET_ACTIVE_CODEC);
            }
            if caps.has_volume {
                single_cmds.push(cmd_v3_1::GET_VOLUME);
                if caps.volume_scales.len() > 1 {
                    single_cmds.push(cmd_v3_1::GET_VOLUME_STEPS);
                }
            }
            if caps.has_gain {
                single_cmds.push(cmd_v3_1::GET_GAIN);
            }
            if caps.has_dac_filter {
                single_cmds.push(cmd_v3_1::GET_DAC_FILTER);
            }
            if caps.has_eq_switch || caps.has_peq {
                single_cmds.push(cmd_v3_1::GET_EQ_SWITCH);
                single_cmds.push(cmd_v3_1::GET_EQ_PRESET);
            }
            if caps.has_display {
                single_cmds.push(cmd_v3_1::GET_BRIGHTNESS);
                single_cmds.push(cmd_v3_1::GET_SCREEN_TIMEOUT);
            }
            if caps.has_screen_rotation {
                single_cmds.push(cmd_v3_1::GET_SCREEN_ROTATION);
            }
            if caps.has_charge_protection {
                single_cmds.push(cmd_v3_1::GET_CHARGE_PROTECTION);
            }
            if caps.has_car_mode {
                single_cmds.push(cmd_v3_1::GET_CAR_MODE);
            }
            if caps.has_uac_mode {
                single_cmds.push(cmd_v3_1::GET_UAC_MODE);
            }
            if caps.has_bt_multipoint {
                single_cmds.push(cmd_v3_1::GET_BT_MULTIPOINT);
            }
            for c in single_cmds {
                steps.push(BleExchangeStep::single_v3_1(c, &[], 1200, 20));
            }
        }
        ProtocolFamily::FiioGaiaLegacy => {
            let mut single_cmds = vec![cmd_legacy::GET_VERSION];
            if caps.has_battery {
                single_cmds.push(cmd_legacy::GET_BATTERY);
            }
            if caps.has_bluetooth_codec {
                single_cmds.push(cmd_legacy::GET_ACTIVE_CODEC);
            }
            if caps.has_volume {
                single_cmds.push(cmd_legacy::GET_VOLUME);
            }
            if caps.has_gain {
                single_cmds.push(cmd_legacy::GET_GAIN);
            }
            if caps.has_dac_filter {
                single_cmds.push(cmd_legacy::GET_DAC_FILTER);
            }
            if caps.has_eq_switch || caps.has_peq {
                single_cmds.push(cmd_legacy::GET_EQ_PRESET);
            }
            for c in single_cmds {
                steps.push(BleExchangeStep::single_legacy(c, &[], 1200, 25));
            }
        }
        other => return Err(ProtocolError::UnsupportedProtocol(other)),
    }
    Ok(steps)
}

/// Capability-gated live-telemetry query plan for a BLE `ProtocolFamily`.
pub fn ble_live_telemetry_plan(
    family: ProtocolFamily,
    caps: &DeviceCapabilities,
    include_settings: bool,
) -> Result<Vec<BleExchangeStep>, ProtocolError> {
    let mut steps = Vec::new();
    match family {
        ProtocolFamily::FiioGaiaV3_4 => {
            let mut cmds = Vec::new();
            if caps.has_bluetooth_codec {
                cmds.push(cmd_v3_4::GET_ACTIVE_CODEC);
            }
            if caps.has_volume {
                cmds.push(cmd_v3_4::GET_VOLUME);
            }
            if caps.has_gain {
                cmds.push(cmd_v3_4::GET_GAIN);
            }
            if caps.has_dac_filter {
                cmds.push(cmd_v3_4::GET_DAC_FILTER);
            }
            if caps.has_eq_switch {
                cmds.push(cmd_v3_4::GET_EQ_SWITCH);
                cmds.push(cmd_v3_4::GET_EQ_PRESET);
            }
            if include_settings {
                if caps.has_volume && caps.volume_scales.len() > 1 {
                    cmds.push(cmd_v3_4::GET_VOLUME_STEPS);
                }
                if caps.has_volume_limit {
                    cmds.push(cmd_v3_4::GET_VOLUME_LIMIT);
                }
                if caps.has_display {
                    cmds.push(cmd_v3_4::GET_BRIGHTNESS);
                    cmds.push(cmd_v3_4::GET_SCREEN_TIMEOUT);
                }
                if caps.has_screen_rotation {
                    cmds.push(cmd_v3_4::GET_SCREEN_ROTATION);
                }
                if caps.has_charge_protection {
                    cmds.push(cmd_v3_4::GET_CHARGE_PROTECTION);
                }
                if caps.has_car_mode {
                    cmds.push(cmd_v3_4::GET_CAR_MODE);
                }
                if caps.has_uac_mode {
                    cmds.push(cmd_v3_4::GET_UAC_MODE);
                }
                if caps.has_bt_multipoint {
                    cmds.push(cmd_v3_4::GET_BT_MULTIPOINT);
                }
                if caps.has_idle_power_off {
                    cmds.push(cmd_v3_4::GET_IDLE_POWER_OFF);
                }
            }
            if cmds.is_empty() {
                cmds.push(cmd_v3_4::GET_VERSION);
            }
            for c in cmds {
                steps.push(BleExchangeStep::single_v3_4(c, &[], 1500, 15));
            }
        }
        ProtocolFamily::FiioGaiaV3_1 => {
            let mut cmds = Vec::new();
            if caps.has_bluetooth_codec {
                cmds.push(cmd_v3_1::GET_ACTIVE_CODEC);
            }
            if caps.has_volume {
                cmds.push(cmd_v3_1::GET_VOLUME);
            }
            if caps.has_gain {
                cmds.push(cmd_v3_1::GET_GAIN);
            }
            if caps.has_dac_filter {
                cmds.push(cmd_v3_1::GET_DAC_FILTER);
            }
            if caps.has_eq_switch || caps.has_peq {
                cmds.push(cmd_v3_1::GET_EQ_SWITCH);
                cmds.push(cmd_v3_1::GET_EQ_PRESET);
            }
            if include_settings && caps.has_display {
                cmds.push(cmd_v3_1::GET_BRIGHTNESS);
                cmds.push(cmd_v3_1::GET_SCREEN_TIMEOUT);
            }
            if cmds.is_empty() {
                cmds.push(cmd_v3_1::GET_VERSION);
            }
            for c in cmds {
                steps.push(BleExchangeStep::single_v3_1(c, &[], 1200, 15));
            }
        }
        ProtocolFamily::FiioGaiaLegacy => {
            let mut cmds = Vec::new();
            if caps.has_bluetooth_codec {
                cmds.push(cmd_legacy::GET_ACTIVE_CODEC);
            }
            if caps.has_volume {
                cmds.push(cmd_legacy::GET_VOLUME);
            }
            if caps.has_gain {
                cmds.push(cmd_legacy::GET_GAIN);
            }
            if caps.has_dac_filter {
                cmds.push(cmd_legacy::GET_DAC_FILTER);
            }
            if caps.has_eq_switch || caps.has_peq {
                cmds.push(cmd_legacy::GET_EQ_PRESET);
            }
            if cmds.is_empty() {
                cmds.push(cmd_legacy::GET_VERSION);
            }
            for c in cmds {
                steps.push(BleExchangeStep::single_legacy(c, &[], 1200, 20));
            }
        }
        other => return Err(ProtocolError::UnsupportedProtocol(other)),
    }
    Ok(steps)
}

/// BLE query plan to reload PEQ master gain and bands after switching/resetting presets.
pub fn ble_reload_peq_plan(
    family: ProtocolFamily,
    caps: &DeviceCapabilities,
) -> Vec<BleExchangeStep> {
    if family != ProtocolFamily::FiioGaiaV3_4 || !caps.has_peq {
        return Vec::new();
    }
    let count = caps.peq_bands.max(1);
    vec![
        BleExchangeStep::single_v3_4(cmd_v3_4::GET_EQ_MASTER_GAIN, &[], 1500, 20),
        BleExchangeStep::multi_v3_4(
            cmd_v3_4::GET_EQ_BAND,
            &[0, count],
            800,
            150,
            (count as usize) + 2,
            0,
        ),
    ]
}

/// Encode a `DeviceCommand` into BLE wire steps after normalizing and verifying `caps` & `family`.
pub fn ble_encode_command(
    family: ProtocolFamily,
    caps: &DeviceCapabilities,
    cmd: DeviceCommand,
) -> Result<BleCommandPlan, ProtocolError> {
    if !matches!(
        family,
        ProtocolFamily::FiioGaiaV3_4
            | ProtocolFamily::FiioGaiaV3_1
            | ProtocolFamily::FiioGaiaLegacy
    ) {
        return Err(ProtocolError::UnsupportedProtocol(family));
    }
    let normalized = cmd.prepare(caps)?;
    let unsupported = |name: &'static str| ProtocolError::UnsupportedOnProtocol {
        command: name,
        protocol: family,
    };

    let mut post_sync = PostWriteSync::None;
    let steps = match family {
        ProtocolFamily::FiioGaiaV3_4 => match &normalized {
            DeviceCommand::SetVolume { value } => {
                vec![BleExchangeStep::single_v3_4(
                    cmd_v3_4::SET_VOLUME,
                    &[*value],
                    1500,
                    0,
                )]
            }
            DeviceCommand::SetVolumeLimit { limit } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_VOLUME_LIMIT,
                &[*limit],
                1500,
                0,
            )],
            DeviceCommand::SetCallVolume { value } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_CALL_VOLUME,
                &[*value],
                1500,
                0,
            )],
            DeviceCommand::SetTipVolume { value } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_TIP_VOLUME,
                &[*value],
                1500,
                0,
            )],
            DeviceCommand::SetChannelBalance { db } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_CHANNEL_BALANCE,
                &encode_channel_balance(*db),
                1500,
                0,
            )],
            DeviceCommand::SetVolumeSteps { steps } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_VOLUME_STEPS,
                &[*steps as u8],
                1500,
                0,
            )],
            DeviceCommand::SetGain { gain } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_GAIN,
                &[*gain as u8],
                1500,
                0,
            )],
            DeviceCommand::SetDacFilter { id } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_DAC_FILTER,
                &[*id],
                1500,
                0,
            )],
            DeviceCommand::SetDistortionComp { h2, h3 } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_DISTORTION_COMP,
                &encode_distortion_comp(*h2, *h3),
                1500,
                0,
            )],
            DeviceCommand::SetEqEnabled { enabled } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_EQ_SWITCH,
                &[u8::from(*enabled)],
                1500,
                0,
            )],
            DeviceCommand::SetEqPreset { id } => {
                if caps.has_peq {
                    post_sync = PostWriteSync::ReloadPeq { delay_ms: 80 };
                }
                vec![BleExchangeStep::single_v3_4(
                    cmd_v3_4::SET_EQ_PRESET,
                    &[*id],
                    1500,
                    0,
                )]
            }
            DeviceCommand::SetPeqBand { band } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_EQ_BAND,
                &encode_ble_peq_band(band),
                1500,
                0,
            )],
            DeviceCommand::SetMasterGain { gain_db } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_EQ_MASTER_GAIN,
                &encode_master_gain_db(*gain_db),
                1500,
                0,
            )],
            DeviceCommand::ApplyPeqBands {
                master_gain_db,
                bands,
            } => {
                let mut out = Vec::with_capacity(1 + bands.len());
                out.push(BleExchangeStep::single_v3_4(
                    cmd_v3_4::SET_EQ_MASTER_GAIN,
                    &encode_master_gain_db(*master_gain_db),
                    1500,
                    25,
                ));
                for band in bands {
                    out.push(BleExchangeStep::single_v3_4(
                        cmd_v3_4::SET_EQ_BAND,
                        &encode_ble_peq_band(band),
                        1500,
                        25,
                    ));
                }
                out
            }
            DeviceCommand::ResetEq => {
                post_sync = PostWriteSync::ReloadPeq { delay_ms: 120 };
                vec![BleExchangeStep::single_v3_4(
                    cmd_v3_4::RESET_EQ,
                    &[],
                    1500,
                    0,
                )]
            }
            DeviceCommand::SaveUsbPeq => return Err(unsupported(normalized.name())),
            DeviceCommand::SetBrightness { level } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_BRIGHTNESS,
                &[encode_brightness(*level)],
                1500,
                0,
            )],
            DeviceCommand::SetScreenTimeout { seconds } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_SCREEN_TIMEOUT,
                &[encode_screen_timeout_sec(*seconds)],
                1500,
                0,
            )],
            DeviceCommand::SetWakeScreenPowerOnly { power_only } => {
                vec![BleExchangeStep::single_v3_4(
                    cmd_v3_4::SET_WAKE_SCREEN,
                    &[u8::from(*power_only)],
                    1500,
                    0,
                )]
            }
            DeviceCommand::SetScreenRotation { rotation } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_SCREEN_ROTATION,
                &[*rotation as u8],
                1500,
                0,
            )],
            DeviceCommand::SetChargeProtection { enabled } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_CHARGE_PROTECTION,
                &[u8::from(*enabled)],
                1500,
                0,
            )],
            DeviceCommand::SetCarMode { enabled } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_CAR_MODE,
                &[u8::from(*enabled)],
                1500,
                0,
            )],
            DeviceCommand::SetUacMode { mode } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_UAC_MODE,
                &[*mode as u8],
                1500,
                0,
            )],
            DeviceCommand::SetBtMultipoint { enabled } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_BT_MULTIPOINT,
                &[u8::from(*enabled)],
                1500,
                0,
            )],
            DeviceCommand::SetBtCodecsMask { mask } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_BT_CODECS_MASK,
                &[*mask],
                1500,
                0,
            )],
            DeviceCommand::SetIdlePowerOff { minutes } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_IDLE_POWER_OFF,
                &[*minutes],
                1500,
                0,
            )],
            DeviceCommand::SetLockscreenButtons { enabled } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_LOCKSCREEN_BUTTONS,
                &[u8::from(*enabled)],
                1500,
                0,
            )],
            DeviceCommand::SetButtonMapping { slot, action } => {
                let id = match slot {
                    ButtonSlot::PrevSingle => cmd_v3_4::SET_PREV_SINGLE,
                    ButtonSlot::PrevDouble => cmd_v3_4::SET_PREV_DOUBLE,
                    ButtonSlot::NextSingle => cmd_v3_4::SET_NEXT_SINGLE,
                    ButtonSlot::NextDouble => cmd_v3_4::SET_NEXT_DOUBLE,
                    ButtonSlot::WheelDouble => cmd_v3_4::SET_WHEEL_DOUBLE,
                };
                vec![BleExchangeStep::single_v3_4(id, &[*action], 1500, 0)]
            }
            DeviceCommand::SetDeviceName { name } => vec![BleExchangeStep::single_v3_4(
                cmd_v3_4::SET_DEVICE_NAME,
                &encode_device_name(name),
                1500,
                0,
            )],
        },
        ProtocolFamily::FiioGaiaV3_1 => match &normalized {
            DeviceCommand::SetVolume { value } => {
                vec![BleExchangeStep::single_v3_1(
                    cmd_v3_1::SET_VOLUME,
                    &[*value],
                    1200,
                    0,
                )]
            }
            DeviceCommand::SetVolumeSteps { steps } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_VOLUME_STEPS,
                &[*steps as u8],
                1200,
                0,
            )],
            DeviceCommand::SetGain { gain } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_GAIN,
                &[*gain as u8],
                1200,
                0,
            )],
            DeviceCommand::SetDacFilter { id } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_DAC_FILTER,
                &[*id],
                1200,
                0,
            )],
            DeviceCommand::SetEqEnabled { enabled } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_EQ_SWITCH,
                &[u8::from(*enabled)],
                1200,
                0,
            )],
            DeviceCommand::SetEqPreset { id } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_EQ_PRESET,
                &[*id],
                1200,
                0,
            )],
            DeviceCommand::SetBrightness { level } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_BRIGHTNESS,
                &[encode_brightness(*level)],
                1200,
                0,
            )],
            DeviceCommand::SetScreenTimeout { seconds } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_SCREEN_TIMEOUT,
                &[encode_screen_timeout_sec(*seconds)],
                1200,
                0,
            )],
            DeviceCommand::SetScreenRotation { rotation } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_SCREEN_ROTATION,
                &[*rotation as u8],
                1200,
                0,
            )],
            DeviceCommand::SetChargeProtection { enabled } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_CHARGE_PROTECTION,
                &[u8::from(*enabled)],
                1200,
                0,
            )],
            DeviceCommand::SetCarMode { enabled } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_CAR_MODE,
                &[u8::from(*enabled)],
                1200,
                0,
            )],
            DeviceCommand::SetUacMode { mode } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_UAC_MODE,
                &[*mode as u8],
                1200,
                0,
            )],
            DeviceCommand::SetBtMultipoint { enabled } => vec![BleExchangeStep::single_v3_1(
                cmd_v3_1::SET_BT_MULTIPOINT,
                &[u8::from(*enabled)],
                1200,
                0,
            )],
            _ => return Err(unsupported(normalized.name())),
        },
        ProtocolFamily::FiioGaiaLegacy => match &normalized {
            DeviceCommand::SetVolume { value } => vec![BleExchangeStep::single_legacy(
                cmd_legacy::SET_VOLUME,
                &[*value],
                1200,
                0,
            )],
            DeviceCommand::SetGain { gain } => vec![BleExchangeStep::single_legacy(
                cmd_legacy::SET_GAIN,
                &[*gain as u8],
                1200,
                0,
            )],
            DeviceCommand::SetDacFilter { id } => vec![BleExchangeStep::single_legacy(
                cmd_legacy::SET_DAC_FILTER,
                &[*id],
                1200,
                0,
            )],
            DeviceCommand::SetEqEnabled { enabled } => {
                let target = if *enabled { 0 } else { 240 };
                vec![BleExchangeStep::single_legacy(
                    cmd_legacy::SET_EQ_PRESET,
                    &[target],
                    1200,
                    0,
                )]
            }
            DeviceCommand::SetEqPreset { id } => vec![BleExchangeStep::single_legacy(
                cmd_legacy::SET_EQ_PRESET,
                &[*id],
                1200,
                0,
            )],
            _ => return Err(unsupported(normalized.name())),
        },
        other => return Err(ProtocolError::UnsupportedProtocol(other)),
    };

    Ok(BleCommandPlan {
        normalized,
        steps,
        post_sync,
    })
}

/// Encode a confirmed destructive `DangerAction` for BLE.
pub fn ble_encode_danger_action(
    family: ProtocolFamily,
    caps: &DeviceCapabilities,
    action: DangerAction,
) -> Result<Vec<u8>, ProtocolError> {
    if !action.is_supported_by(caps) {
        return Err(CommandError::UnsupportedByCapabilities(action.name()).into());
    }
    if family != ProtocolFamily::FiioGaiaV3_4 {
        return Err(ProtocolError::UnsupportedOnProtocol {
            command: action.name(),
            protocol: family,
        });
    }
    let cmd_id = match action {
        DangerAction::PowerOff => cmd_v3_4::POWER_OFF,
        DangerAction::ClearPairing => cmd_v3_4::CLEAR_PAIRING,
        DangerAction::FactoryReset => cmd_v3_4::FACTORY_RESET,
    };
    Ok(encode_ble_request(cmd_id, &[]))
}

// ============================================================================
// USB HID Protocol Codec (`FiioUsbHid`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbExchangeStep {
    pub report: [u8; BTR17_HID_REPORT_LEN],
    pub timeout_ms: u64,
    pub pacing_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsbCommandPlan {
    pub normalized: DeviceCommand,
    pub steps: Vec<UsbExchangeStep>,
    pub post_sync: PostWriteSync,
}

fn ensure_fiio_usb(family: ProtocolFamily) -> Result<(), ProtocolError> {
    if family == ProtocolFamily::FiioUsbHid {
        Ok(())
    } else {
        Err(ProtocolError::UnsupportedProtocol(family))
    }
}

/// Apply one decoded `UsbHidEvent` onto `DeviceState` (single source of truth for full & live poll).
pub fn apply_usb_event(st: &mut DeviceState, ev: UsbHidEvent) {
    match ev {
        UsbHidEvent::Gain(g) => st.gain = GainLevel::try_from(g).ok(),
        UsbHidEvent::DacFilter(f) => st.dac_filter = Some(f),
        UsbHidEvent::Volume(v) => st.volume = Some(v),
        UsbHidEvent::Brightness(b) => st.brightness = Some(b.clamp(1, 5)),
        UsbHidEvent::ChannelBalance(bal) => st.channel_balance_db = Some(bal.clamp(-12, 12)),
        UsbHidEvent::UacMode(m) => st.uac_mode = UacMode::try_from(m).ok(),
        UsbHidEvent::EqPreset(preset) => {
            st.eq_preset = Some(preset);
            if st
                .capabilities
                .as_ref()
                .is_some_and(|c| c.peq_switch_on_device)
            {
                return; // The transport probes the DSP independently of the selected slot.
            }
            st.eq_enabled = Some(preset != 0 && preset != 240);
            if preset == 0 {
                st.master_gain_db = None;
                st.peq_bands.clear();
            }
        }
        UsbHidEvent::MasterGainDb(mg) => st.master_gain_db = Some(mg),
        UsbHidEvent::Band(band) => {
            if let Some(existing) = st.peq_bands.iter_mut().find(|b| b.index == band.index) {
                *existing = band;
            } else {
                st.peq_bands.push(band);
                st.peq_bands.sort_by_key(|b| b.index);
            }
        }
        UsbHidEvent::BandCount(_) | UsbHidEvent::EqEnabled(_) | UsbHidEvent::Raw(_) => {}
    }
}

/// Extended status queries for USB HID full state (before PEQ preset/bands).
pub fn usb_full_state_status_plan(
    family: ProtocolFamily,
    caps: &DeviceCapabilities,
) -> Result<Vec<UsbExchangeStep>, ProtocolError> {
    ensure_fiio_usb(family)?;
    let mut steps = Vec::new();
    let mut push = |cmd: u8| {
        steps.push(UsbExchangeStep {
            report: encode_get(cmd, &[]),
            timeout_ms: 200,
            pacing_ms: 0,
        });
    };
    if caps.has_gain {
        push(hid_cmd::GAIN);
    }
    if caps.has_dac_filter {
        push(hid_cmd::DAC_FILTER);
    }
    if caps.has_volume {
        push(hid_cmd::VOLUME);
    }
    if caps.has_display {
        push(hid_cmd::BRIGHTNESS);
    }
    if caps.has_channel_balance {
        push(hid_cmd::CHANNEL_BALANCE);
    }
    if caps.has_uac_mode {
        push(hid_cmd::UAC_MODE);
    }
    Ok(steps)
}

/// Lightweight live status queries for USB HID (volume/gain when supported).
pub fn usb_live_status_plan(
    family: ProtocolFamily,
    caps: &DeviceCapabilities,
) -> Result<Vec<UsbExchangeStep>, ProtocolError> {
    ensure_fiio_usb(family)?;
    let mut steps = Vec::new();
    if caps.has_volume {
        steps.push(UsbExchangeStep {
            report: encode_get(hid_cmd::VOLUME, &[]),
            timeout_ms: 180,
            pacing_ms: 0,
        });
    }
    if caps.has_gain {
        steps.push(UsbExchangeStep {
            report: encode_get(hid_cmd::GAIN, &[]),
            timeout_ms: 180,
            pacing_ms: 0,
        });
    }
    Ok(steps)
}

/// Query steps to fetch USB PEQ master gain and `band_count` bands.
pub fn usb_peq_detail_plan(band_count: u8) -> Vec<UsbExchangeStep> {
    let mut steps = Vec::with_capacity(1 + band_count as usize);
    steps.push(UsbExchangeStep {
        report: encode_get(hid_cmd::MASTER_GAIN, &[]),
        timeout_ms: 250,
        pacing_ms: 0,
    });
    for idx in 0..band_count {
        steps.push(UsbExchangeStep {
            report: encode_get(hid_cmd::PEQ_BAND, &[idx]),
            timeout_ms: 200,
            pacing_ms: 0,
        });
    }
    steps
}

/// Encode a `DeviceCommand` into FiiO USB HID output reports after verifying `family` & `caps`.
pub fn usb_encode_command(
    family: ProtocolFamily,
    caps: &DeviceCapabilities,
    cmd: DeviceCommand,
) -> Result<UsbCommandPlan, ProtocolError> {
    ensure_fiio_usb(family)?;
    let normalized = cmd.prepare(caps)?;
    let unsupported = |name: &'static str| ProtocolError::UnsupportedOnProtocol {
        command: name,
        protocol: family,
    };

    let mut post_sync = PostWriteSync::None;
    let step =
        |report: [u8; BTR17_HID_REPORT_LEN], timeout_ms: u64, pacing_ms: u64| UsbExchangeStep {
            report,
            timeout_ms,
            pacing_ms,
        };

    let steps = match &normalized {
        DeviceCommand::SetVolume { value } => {
            vec![step(encode_set(hid_cmd::VOLUME, &[*value]), 250, 0)]
        }
        DeviceCommand::SetGain { gain } => {
            vec![step(encode_set(hid_cmd::GAIN, &[*gain as u8]), 250, 0)]
        }
        DeviceCommand::SetDacFilter { id } => {
            vec![step(encode_set(hid_cmd::DAC_FILTER, &[*id]), 250, 0)]
        }
        DeviceCommand::SetBrightness { level } => {
            vec![step(encode_set(hid_cmd::BRIGHTNESS, &[*level]), 250, 0)]
        }
        DeviceCommand::SetChannelBalance { db } => vec![step(
            encode_set(hid_cmd::CHANNEL_BALANCE, &[*db as u8]),
            250,
            0,
        )],
        DeviceCommand::SetUacMode { mode } => {
            vec![step(encode_set(hid_cmd::UAC_MODE, &[*mode as u8]), 250, 0)]
        }
        DeviceCommand::SetEqEnabled { enabled } => {
            let target = if *enabled { 160 } else { 0 };
            post_sync = PostWriteSync::ReloadPeq { delay_ms: 40 };
            vec![step(encode_set_eq_preset(target), 250, 0)]
        }
        DeviceCommand::SetEqPreset { id } => {
            post_sync = PostWriteSync::ReloadPeq { delay_ms: 40 };
            vec![step(encode_set_eq_preset(*id), 250, 0)]
        }
        DeviceCommand::SetPeqBand { band } => vec![step(encode_set_band(band), 250, 0)],
        DeviceCommand::SetMasterGain { gain_db } => {
            vec![step(encode_set_master_gain(*gain_db), 250, 0)]
        }
        DeviceCommand::ApplyPeqBands {
            master_gain_db,
            bands,
        } => {
            let mut out = Vec::with_capacity(1 + bands.len());
            out.push(step(encode_set_master_gain(*master_gain_db), 250, 25));
            for band in bands {
                out.push(step(encode_set_band(band), 250, 25));
            }
            out
        }
        DeviceCommand::ResetEq => {
            let flat = default_flat_bands_for_count(caps.peq_bands.max(1));
            let mut out = Vec::with_capacity(1 + flat.len());
            out.push(step(encode_set_master_gain(0.0), 250, 20));
            for band in &flat {
                out.push(step(encode_set_band(band), 250, 20));
            }
            post_sync = PostWriteSync::ReloadPeq { delay_ms: 80 };
            out
        }
        // Standalone dongles retain their original save contract. BTR17 requires
        // a complete physical readback and an explicitly addressed USER slot.
        DeviceCommand::SaveUsbPeq if !caps.peq_switch_on_device => {
            vec![step(encode_save_to_dac(0xA1), 300, 0)]
        }
        _ => return Err(unsupported(normalized.name())),
    };

    Ok(UsbCommandPlan {
        normalized,
        steps,
        post_sync,
    })
}

/// Format a V3.4 command as space-separated hex for CLI diagnostics.
pub fn format_gaia_v3_cmd_hex(cmd_id: u32, payload: &[u8]) -> String {
    fiio_gaia_v3::encode_ble_request(cmd_id, payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::DriverRegistry;

    #[test]
    fn imported_profiles_fit_the_active_usb_plan_and_state() {
        let input = "Filter 1: ON PK Fc 100 Hz Gain 2 dB Q 1.0\n".repeat(5);
        let profile = crate::parse_autoeq_txt(&input, "Five filters").unwrap();
        let json = crate::export_peq_json(&profile).unwrap();
        for parsed in [
            profile,
            crate::parse_peq_json(&json, "Five filters").unwrap(),
        ] {
            for (driver_id, slots) in [("fiio-ja11", 5), ("fiio-btr17", 10)] {
                let driver = DriverRegistry::global().by_id(driver_id).unwrap();
                let caps = driver.capabilities(crate::TransportKind::UsbHid);
                let plan = usb_encode_command(
                    ProtocolFamily::FiioUsbHid,
                    &caps,
                    DeviceCommand::ApplyPeqBands {
                        master_gain_db: -2.0,
                        bands: parsed.bands.clone(),
                    },
                )
                .unwrap();
                assert_eq!(plan.steps.len(), slots + 1);
                let mut state = DeviceState::default();
                plan.normalized.apply_optimistic(&mut state);
                assert_eq!(state.peq_bands.len(), slots);
                assert_eq!(state.peq_bands[..5], parsed.bands);
                assert!(state.peq_bands[5..].iter().all(|band| band.gain_db == 0.0));
            }
        }
    }

    #[test]
    fn reject_unsupported_active_filters_and_accept_legacy_flat_padding() {
        let caps = DriverRegistry::global()
            .by_id("fiio-ja11")
            .unwrap()
            .capabilities(crate::TransportKind::UsbHid);
        let apply = |bands| {
            DeviceCommand::ApplyPeqBands {
                master_gain_db: -2.0,
                bands,
            }
            .prepare(&caps)
        };
        let legacy = crate::default_flat_bands();
        assert!(apply(legacy.clone()).is_ok());
        assert!(DeviceCommand::SetPeqBand {
            band: legacy[5].clone()
        }
        .prepare(&caps)
        .is_err());
        assert!(apply(vec![legacy[0].clone(), legacy[0].clone()]).is_err());
        let mut input = "Filter 1: ON PK Fc 100 Hz Gain 0 dB Q 1.0\n".repeat(10);
        input.push_str("Filter 11: ON PK Fc 900 Hz Gain -4 dB Q 1.0");
        let eleven = crate::parse_autoeq_txt(&input, "Active eleventh filter").unwrap();
        assert_eq!(eleven.bands.len(), 11);
        assert!(apply(eleven.bands).is_err());
    }

    #[test]
    fn v3_1_and_legacy_plans_respect_desktop_capabilities() {
        // K19 is a desktop V3.1 unit without battery or car mode
        let k19 = DriverRegistry::global().by_id("fiio-k19").unwrap();
        let k19_caps = k19.capabilities(crate::TransportKind::Ble);
        let plan = ble_full_state_plan(ProtocolFamily::FiioGaiaV3_1, &k19_caps).unwrap();
        assert!(plan
            .iter()
            .all(|s| s.match_key != BleMatchKey::V3_1(cmd_v3_1::GET_BATTERY)));
        assert!(plan
            .iter()
            .all(|s| s.match_key != BleMatchKey::V3_1(cmd_v3_1::GET_CAR_MODE)));

        // K9 is a desktop Legacy unit without battery
        let k9 = DriverRegistry::global().by_id("fiio-k9").unwrap();
        let k9_caps = k9.capabilities(crate::TransportKind::Ble);
        let k9_plan = ble_full_state_plan(ProtocolFamily::FiioGaiaLegacy, &k9_caps).unwrap();
        assert!(k9_plan
            .iter()
            .all(|s| s.match_key != BleMatchKey::Legacy(cmd_legacy::GET_BATTERY)));
    }

    #[test]
    fn v3_4_live_telemetry_respects_transmitter_capabilities() {
        let bt11 = DriverRegistry::global().by_id("fiio-bt11").unwrap();
        let caps = bt11.capabilities(crate::TransportKind::Ble);
        let plan = ble_live_telemetry_plan(ProtocolFamily::FiioGaiaV3_4, &caps, true).unwrap();
        assert!(plan
            .iter()
            .all(|s| s.match_key != BleMatchKey::V3_4(cmd_v3_4::GET_GAIN)));
        assert!(plan
            .iter()
            .all(|s| s.match_key != BleMatchKey::V3_4(cmd_v3_4::GET_DAC_FILTER)));
        assert!(plan
            .iter()
            .any(|s| s.match_key == BleMatchKey::V3_4(cmd_v3_4::GET_ACTIVE_CODEC)));
    }

    #[test]
    fn unimplemented_qudelix_protocol_fails_fast_on_ble_and_usb() {
        let q5k = DriverRegistry::global().by_id("qudelix-5k").unwrap();
        let ble_caps = q5k.capabilities(crate::TransportKind::Ble);
        let usb_caps = q5k.capabilities(crate::TransportKind::UsbHid);

        assert_eq!(
            ble_full_state_plan(ProtocolFamily::Qudelix, &ble_caps),
            Err(ProtocolError::UnsupportedProtocol(ProtocolFamily::Qudelix))
        );
        assert_eq!(
            ble_encode_command(
                ProtocolFamily::Qudelix,
                &ble_caps,
                DeviceCommand::SetVolume { value: 10 },
            ),
            Err(ProtocolError::UnsupportedProtocol(ProtocolFamily::Qudelix))
        );
        assert_eq!(
            usb_full_state_status_plan(ProtocolFamily::Qudelix, &usb_caps),
            Err(ProtocolError::UnsupportedProtocol(ProtocolFamily::Qudelix))
        );
        assert_eq!(
            usb_encode_command(
                ProtocolFamily::Qudelix,
                &usb_caps,
                DeviceCommand::SetEqPreset { id: 160 },
            ),
            Err(ProtocolError::UnsupportedProtocol(ProtocolFamily::Qudelix))
        );
    }

    #[test]
    fn v3_1_and_legacy_reject_v3_4_only_commands_before_wire() {
        let mut caps = DeviceCapabilities::btr17_ble();
        caps.has_button_mapping = true;
        assert_eq!(
            ble_encode_command(
                ProtocolFamily::FiioGaiaV3_1,
                &caps,
                DeviceCommand::SetLockscreenButtons { enabled: true },
            ),
            Err(ProtocolError::UnsupportedOnProtocol {
                command: "set_lockscreen_buttons",
                protocol: ProtocolFamily::FiioGaiaV3_1,
            })
        );
        assert_eq!(
            ble_encode_command(
                ProtocolFamily::FiioGaiaLegacy,
                &caps,
                DeviceCommand::SetBrightness { level: 3 },
            ),
            Err(ProtocolError::UnsupportedOnProtocol {
                command: "set_brightness",
                protocol: ProtocolFamily::FiioGaiaLegacy,
            })
        );
        assert_eq!(
            ble_encode_danger_action(ProtocolFamily::FiioGaiaV3_1, &caps, DangerAction::PowerOff),
            Err(ProtocolError::UnsupportedOnProtocol {
                command: "power_off",
                protocol: ProtocolFamily::FiioGaiaV3_1,
            })
        );
    }

    #[test]
    fn eq_preset_sets_post_write_peq_reload_on_ble_and_usb() {
        let ble_plan = ble_encode_command(
            ProtocolFamily::FiioGaiaV3_4,
            &DeviceCapabilities::btr17_ble(),
            DeviceCommand::SetEqPreset { id: 160 },
        )
        .unwrap();
        assert_eq!(
            ble_plan.post_sync,
            PostWriteSync::ReloadPeq { delay_ms: 80 }
        );

        let usb_plan = usb_encode_command(
            ProtocolFamily::FiioUsbHid,
            &DeviceCapabilities::btr17_usb(),
            DeviceCommand::SetEqPreset { id: 160 },
        )
        .unwrap();
        assert_eq!(
            usb_plan.post_sync,
            PostWriteSync::ReloadPeq { delay_ms: 40 }
        );
    }
}
