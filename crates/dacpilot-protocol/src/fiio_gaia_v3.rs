use thiserror::Error;

use crate::device::{
    BluetoothCodec, GainLevel, PeqBand, PeqFilterType, ScreenRotation, UacMode, VolumeSteps,
};

/// Qualcomm GAIA over BLE service & characteristic UUIDs.
pub const GAIA_BLE_SERVICE_UUID: &str = "00001100-d102-11e1-9b23-00025b00a5a5";
pub const GAIA_BLE_COMMAND_UUID: &str = "00001101-d102-11e1-9b23-00025b00a5a5";
pub const GAIA_BLE_RESPONSE_UUID: &str = "00001102-d102-11e1-9b23-00025b00a5a5";
pub const GAIA_BLE_DATA_UUID: &str = "00001103-d102-11e1-9b23-00025b00a5a5";

/// Standard BLE Battery Service / Characteristic UUIDs.
pub const BATTERY_SERVICE_UUID: &str = "0000180f-0000-1000-8000-00805f9b34fb";
pub const BATTERY_LEVEL_CHAR_UUID: &str = "00002a19-0000-1000-8000-00805f9b34fb";

/// FiiO BLE manufacturer data company ID and BTR17 broadcast tag.
pub const FIIO_BLE_COMPANY_ID: u16 = 0x04A5;
pub const BTR17_BROADCAST_CODE: u8 = 0xF1;

/// GAIA v3 Vendor ID (QTIL) and FiiO Feature 0x66 request/response prefix bytes.
pub const GAIA_VENDOR_QTIL: [u8; 2] = [0x00, 0x1D];
pub const FIIO_REQ_PREFIX: [u8; 3] = [0x00, 0x1D, 0xCC];
pub const FIIO_RSP_PREFIX: [u8; 3] = [0x00, 0x1D, 0xCD];

/// Verified FiiO BTR17 v1.28 command IDs (`BT_GAIA_V3_4`, 24-bit Big-Endian).
pub mod cmd {
    pub const GET_VERSION: u32 = 0x000201;
    pub const GET_BATTERY: u32 = 0x000301;

    pub const GET_VOLUME: u32 = 0x020101;
    pub const SET_VOLUME: u32 = 0x120101;
    pub const GET_CALL_VOLUME: u32 = 0x020201;
    pub const SET_CALL_VOLUME: u32 = 0x120201;
    pub const GET_TIP_VOLUME: u32 = 0x020301;
    pub const SET_TIP_VOLUME: u32 = 0x120301;
    pub const GET_VOLUME_LIMIT: u32 = 0x020401;
    pub const SET_VOLUME_LIMIT: u32 = 0x120401;
    pub const GET_CHANNEL_BALANCE: u32 = 0x020601;
    pub const SET_CHANNEL_BALANCE: u32 = 0x120601;
    pub const GET_VOLUME_STEPS: u32 = 0x020B01;
    pub const SET_VOLUME_STEPS: u32 = 0x120B01;

    pub const GET_EQ_SWITCH: u32 = 0x030101;
    pub const SET_EQ_SWITCH: u32 = 0x130101;
    pub const GET_EQ_PRESET: u32 = 0x030401;
    pub const SET_EQ_PRESET: u32 = 0x130401;
    pub const GET_EQ_NAME: u32 = 0x030C01;
    pub const SET_EQ_NAME: u32 = 0x130C01;
    pub const GET_EQ_BAND: u32 = 0x030D01;
    pub const SET_EQ_BAND: u32 = 0x130D01;
    pub const GET_EQ_MASTER_GAIN: u32 = 0x030E01;
    pub const SET_EQ_MASTER_GAIN: u32 = 0x130E01;
    pub const RESET_EQ: u32 = 0x130F01;

    pub const GET_GAIN: u32 = 0x031001;
    pub const SET_GAIN: u32 = 0x131001;

    pub const GET_DAC_FILTER: u32 = 0x040101;
    pub const SET_DAC_FILTER: u32 = 0x140101;
    pub const GET_DISTORTION_COMP: u32 = 0x040301;
    pub const SET_DISTORTION_COMP: u32 = 0x140301;

    pub const GET_BRIGHTNESS: u32 = 0x050501;
    pub const SET_BRIGHTNESS: u32 = 0x150501;
    pub const GET_SCREEN_TIMEOUT: u32 = 0x050601;
    pub const SET_SCREEN_TIMEOUT: u32 = 0x150601;
    pub const GET_WAKE_SCREEN: u32 = 0x050701;
    pub const SET_WAKE_SCREEN: u32 = 0x150701;
    pub const GET_SCREEN_ROTATION: u32 = 0x050901;
    pub const SET_SCREEN_ROTATION: u32 = 0x150901;

    pub const GET_IDLE_POWER_OFF: u32 = 0x060101;
    pub const SET_IDLE_POWER_OFF: u32 = 0x160101;
    pub const GET_LOCKSCREEN_BUTTONS: u32 = 0x060901;
    pub const SET_LOCKSCREEN_BUTTONS: u32 = 0x160901;
    pub const GET_PREV_SINGLE: u32 = 0x060A01;
    pub const SET_PREV_SINGLE: u32 = 0x160A01;
    pub const GET_PREV_DOUBLE: u32 = 0x060B01;
    pub const SET_PREV_DOUBLE: u32 = 0x160B01;
    pub const GET_NEXT_SINGLE: u32 = 0x060C01;
    pub const SET_NEXT_SINGLE: u32 = 0x160C01;
    pub const GET_NEXT_DOUBLE: u32 = 0x060D01;
    pub const SET_NEXT_DOUBLE: u32 = 0x160D01;
    pub const GET_WHEEL_DOUBLE: u32 = 0x060E01;
    pub const SET_WHEEL_DOUBLE: u32 = 0x160E01;

    pub const GET_CHARGE_PROTECTION: u32 = 0x070301;
    pub const SET_CHARGE_PROTECTION: u32 = 0x170301;

    pub const GET_DEVICE_NAME: u32 = 0x080101;
    pub const SET_DEVICE_NAME: u32 = 0x180101;
    pub const GET_ACTIVE_CODEC: u32 = 0x080201;
    pub const GET_BT_CODECS_MASK: u32 = 0x080301;
    pub const SET_BT_CODECS_MASK: u32 = 0x180301;
    pub const GET_BT_CODECS_SUPPORTED: u32 = 0x080401;
    pub const GET_BT_MULTIPOINT: u32 = 0x080A01;
    pub const SET_BT_MULTIPOINT: u32 = 0x180A01;

    pub const GET_CAR_MODE: u32 = 0x0A0101;
    pub const SET_CAR_MODE: u32 = 0x1A0101;
    pub const GET_UAC_MODE: u32 = 0x0A0201;
    pub const SET_UAC_MODE: u32 = 0x1A0201;

    pub const POWER_OFF: u32 = 0x110201;
    pub const FACTORY_RESET: u32 = 0x110301;
    pub const CLEAR_PAIRING: u32 = 0x110401;
}

#[derive(Debug, Error)]
pub enum GaiaError {
    #[error("packet too short ({0} bytes)")]
    TooShort(usize),
    #[error("unexpected prefix: {0:02x?}")]
    UnexpectedPrefix([u8; 3]),
    #[error("invalid payload length for cmd 0x{cmd_id:06x}: got {len}")]
    InvalidPayload { cmd_id: u32, len: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiioGaiaFrame {
    pub cmd_id: u32,
    pub payload: Vec<u8>,
}

/// Build a BLE `BT_GAIA_V3_4` request packet (`00 1D CC <cmd3_BE> <payload>`).
pub fn encode_ble_request(cmd_id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + payload.len());
    out.extend_from_slice(&FIIO_REQ_PREFIX);
    out.push(((cmd_id >> 16) & 0xFF) as u8);
    out.push(((cmd_id >> 8) & 0xFF) as u8);
    out.push((cmd_id & 0xFF) as u8);
    out.extend_from_slice(payload);
    out
}

/// Build an SPP `BT_GAIA_V3_4` request packet (`FF 03 00 <len+2> 00 1D CC <cmd3_BE> <payload>`).
pub fn encode_spp_request(cmd_id: u32, payload: &[u8]) -> Vec<u8> {
    let core = encode_ble_request(cmd_id, payload);
    let mut out = Vec::with_capacity(4 + core.len());
    out.push(0xFF);
    out.push(0x03);
    out.push(0x00);
    out.push((payload.len() + 2) as u8);
    out.extend_from_slice(&core);
    out
}

/// Parse a BLE `BT_GAIA_V3_4` response packet (`00 1D CD <cmd3_BE> <data...>`).
pub fn decode_ble_response(raw: &[u8]) -> Result<FiioGaiaFrame, GaiaError> {
    if raw.len() < 6 {
        return Err(GaiaError::TooShort(raw.len()));
    }
    let prefix = [raw[0], raw[1], raw[2]];
    if prefix != FIIO_RSP_PREFIX {
        return Err(GaiaError::UnexpectedPrefix(prefix));
    }
    let cmd_id = ((raw[3] as u32) << 16) | ((raw[4] as u32) << 8) | (raw[5] as u32);
    Ok(FiioGaiaFrame {
        cmd_id,
        payload: raw[6..].to_vec(),
    })
}

/// Decoded high-level value from a FiiO GAIA v3 response frame.
#[derive(Debug, Clone, PartialEq)]
pub enum DecodedField {
    FirmwareVersion(String),
    BatteryPercent(u8),
    ActiveCodec(BluetoothCodec),
    Volume(u8),
    CallVolume(u8),
    TipVolume(u8),
    VolumeLimit(u8),
    ChannelBalanceDb(i8),
    VolumeSteps(VolumeSteps),
    Gain(GainLevel),
    DacFilter(u8),
    DistortionComp { h2: u8, h3: u8 },
    EqEnabled(bool),
    EqPreset(u8),
    EqMasterGainDb(f32),
    EqBand(PeqBand),
    Brightness(u8),
    ScreenTimeoutSec(u8),
    WakeScreenPowerOnly(bool),
    ScreenRotation(ScreenRotation),
    IdlePowerOffMin(u8),
    LockscreenButtons(bool),
    PrevSingleAction(u8),
    PrevDoubleAction(u8),
    NextSingleAction(u8),
    NextDoubleAction(u8),
    WheelDoubleAction(u8),
    ChargeProtection(bool),
    CarMode(bool),
    UacMode(UacMode),
    BtMultipoint(bool),
    BtCodecsMask(u8),
    BtCodecsSupportedMask(u8),
    Raw { cmd_id: u32, payload: Vec<u8> },
}

/// Decode BTR17 screen brightness wire value (`0x050501`): 0-based index `0..=4` → UI level `1..=5`.
pub fn decode_brightness(raw: u8) -> u8 {
    raw.min(4) + 1
}

/// Encode screen brightness UI level (`1..=5`) into BTR17 wire index (`0..=4`) for `0x150501`.
pub fn encode_brightness(level: u8) -> u8 {
    level.clamp(1, 5) - 1
}

/// Decode BTR17 `auto_screen_off_time` wire value (`0x050601`): 0-based index `0..=5` → `5..=30s` (5s step).
pub fn decode_screen_timeout_sec(raw: u8) -> u8 {
    raw.saturating_add(1).saturating_mul(5)
}

/// Encode screen timeout seconds (`5..=30s`) into BTR17 wire index (`0..=5`) for `0x150601`.
pub fn encode_screen_timeout_sec(seconds: u8) -> u8 {
    ((seconds.clamp(5, 30) + 2) / 5).saturating_sub(1).min(5)
}

/// Decode a single 9-byte BTR17 BLE PEQ band frame (`0x030D01`):
/// `[seq_idx, band_idx, gain_i16_BE, freq_u16_BE, q_u16_BE, filter_type]`.
pub fn decode_ble_peq_band(payload: &[u8]) -> Result<PeqBand, GaiaError> {
    if payload.len() < 9 {
        return Err(GaiaError::InvalidPayload {
            cmd_id: cmd::GET_EQ_BAND,
            len: payload.len(),
        });
    }
    let index = payload[1];
    let gain_raw = i16::from_be_bytes([payload[2], payload[3]]);
    let freq_hz = u16::from_be_bytes([payload[4], payload[5]]);
    let q_raw = u16::from_be_bytes([payload[6], payload[7]]);
    let filter_type = PeqFilterType::try_from(payload[8]).unwrap_or(PeqFilterType::Pk);
    Ok(PeqBand {
        index,
        freq_hz,
        gain_db: (gain_raw as f32) / 10.0,
        q: (q_raw as f32) / 100.0,
        filter_type,
    })
}

/// Encode a single BTR17 BLE PEQ band SET payload (`0x130D01`), mirroring the 9-byte GET layout:
/// `[band_idx, band_idx, gain_i16_BE, freq_u16_BE, q_u16_BE, filter_type]`.
pub fn encode_ble_peq_band(band: &PeqBand) -> [u8; 9] {
    let gain_raw = (band.gain_db.clamp(-12.0, 12.0) * 10.0).round() as i16;
    let q_raw = (band.q.clamp(0.1, 20.0) * 100.0).round() as u16;
    let freq_hz = band.freq_hz.clamp(20, 20_000);
    [
        band.index,
        band.index,
        ((gain_raw >> 8) & 0xFF) as u8,
        (gain_raw & 0xFF) as u8,
        ((freq_hz >> 8) & 0xFF) as u8,
        (freq_hz & 0xFF) as u8,
        ((q_raw >> 8) & 0xFF) as u8,
        (q_raw & 0xFF) as u8,
        band.filter_type as u8,
    ]
}

/// Decode 2-byte Big-Endian PEQ master gain (`0x030E01`, `i16 / 10.0` dB).
pub fn decode_master_gain_db(payload: &[u8]) -> Result<f32, GaiaError> {
    if payload.len() < 2 {
        return Err(GaiaError::InvalidPayload {
            cmd_id: cmd::GET_EQ_MASTER_GAIN,
            len: payload.len(),
        });
    }
    let raw = i16::from_be_bytes([payload[0], payload[1]]);
    Ok((raw as f32) / 10.0)
}

/// Encode 2-byte Big-Endian PEQ master gain (`0x130E01`, `-24.0..=+12.0 dB`).
pub fn encode_master_gain_db(gain_db: f32) -> [u8; 2] {
    let raw = (gain_db.clamp(-24.0, 12.0) * 10.0).round() as i16;
    raw.to_be_bytes()
}

/// Decode 2-byte channel balance (`0x020601`): `[side (0=L/center, 1=R), magnitude (0..12)]`.
pub fn decode_channel_balance(payload: &[u8]) -> Result<i8, GaiaError> {
    if payload.len() < 2 {
        return Err(GaiaError::InvalidPayload {
            cmd_id: cmd::GET_CHANNEL_BALANCE,
            len: payload.len(),
        });
    }
    let side = payload[0];
    let mag = payload[1].min(12) as i8;
    if mag == 0 {
        Ok(0)
    } else if side == 0 {
        Ok(-mag)
    } else {
        Ok(mag)
    }
}

/// Encode signed channel balance (`-12..=+12 dB`) to 2-byte `[side, magnitude]` (`0x120601`).
pub fn encode_channel_balance(db: i8) -> [u8; 2] {
    let clamped = db.clamp(-12, 12);
    if clamped < 0 {
        [0, clamped.unsigned_abs()]
    } else if clamped > 0 {
        [1, clamped as u8]
    } else {
        [0, 0]
    }
}

/// Decode 3-byte H2/H3 harmonic distortion compensation (`0x040301`: `[active, h2, h3]`).
pub fn decode_distortion_comp(payload: &[u8]) -> Result<(u8, u8), GaiaError> {
    if payload.len() < 3 {
        return Err(GaiaError::InvalidPayload {
            cmd_id: cmd::GET_DISTORTION_COMP,
            len: payload.len(),
        });
    }
    Ok((payload[1].min(5), payload[2].min(5)))
}

/// Encode 3-byte H2/H3 harmonic distortion compensation (`0x140301`: `[active, h2, h3]`).
pub fn encode_distortion_comp(h2: u8, h3: u8) -> [u8; 3] {
    let h2 = h2.min(5);
    let h3 = h3.min(5);
    let active = u8::from(h2 > 0 || h3 > 0);
    [active, h2, h3]
}

/// Reassemble multi-frame UTF-8 Bluetooth device name (`0x080101`).
///
/// Verified live capture on BTR17 v1.28:
/// - Frame 0: `ff 0a 46 49 49 4f 20 42 54 52` (`0xff`, total_len=10, `"FIIO BTR"`)
/// - Frame 1: `31 37 ff` (`"17"`, trailing `0xff`)
pub fn decode_device_name_frames(frames: &[FiioGaiaFrame]) -> Option<String> {
    let first = frames.first()?;
    if first.payload.is_empty() {
        return None;
    }

    let mut raw_bytes = Vec::new();
    let expected_len: Option<usize>;

    if first.payload.len() >= 2 && first.payload[0] == 0xFF {
        expected_len = Some(first.payload[1] as usize);
        raw_bytes.extend_from_slice(&first.payload[2..]);
        for frame in &frames[1..] {
            let slice = frame.payload.as_slice();
            if slice.last() == Some(&0xFF) {
                raw_bytes.extend_from_slice(&slice[..slice.len() - 1]);
            } else {
                raw_bytes.extend_from_slice(slice);
            }
        }
    } else {
        expected_len = None;
        for frame in frames {
            raw_bytes.extend_from_slice(&frame.payload);
        }
    }

    if let Some(len) = expected_len {
        raw_bytes.truncate(len);
    }
    let name = String::from_utf8_lossy(&raw_bytes)
        .trim_end_matches('\0')
        .trim()
        .to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Encode Bluetooth device name (UTF-8, max 24 bytes) for `SET_DEVICE_NAME` (`0x180101`).
pub fn encode_device_name(name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for ch in name.trim().chars() {
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf).as_bytes();
        if bytes.len() + encoded.len() > 24 {
            break;
        }
        bytes.extend_from_slice(encoded);
    }
    bytes
}

pub fn decode_field(frame: &FiioGaiaFrame) -> Result<DecodedField, GaiaError> {
    let p = &frame.payload;
    let need = |n: usize| -> Result<(), GaiaError> {
        if p.len() < n {
            Err(GaiaError::InvalidPayload {
                cmd_id: frame.cmd_id,
                len: p.len(),
            })
        } else {
            Ok(())
        }
    };

    match frame.cmd_id {
        cmd::GET_VERSION => {
            need(2)?;
            Ok(DecodedField::FirmwareVersion(format!("{}.{}", p[0], p[1])))
        }
        cmd::GET_BATTERY => {
            need(1)?;
            Ok(DecodedField::BatteryPercent(p[0].min(100)))
        }
        cmd::GET_ACTIVE_CODEC => {
            need(1)?;
            Ok(DecodedField::ActiveCodec(BluetoothCodec::from_btr17_byte(
                p[0],
            )))
        }
        cmd::GET_VOLUME => {
            need(1)?;
            Ok(DecodedField::Volume(p[0]))
        }
        cmd::GET_CALL_VOLUME => {
            need(1)?;
            Ok(DecodedField::CallVolume(p[0]))
        }
        cmd::GET_TIP_VOLUME => {
            need(1)?;
            Ok(DecodedField::TipVolume(p[0]))
        }
        cmd::GET_VOLUME_LIMIT => {
            need(1)?;
            Ok(DecodedField::VolumeLimit(p[0]))
        }
        cmd::GET_CHANNEL_BALANCE => Ok(DecodedField::ChannelBalanceDb(decode_channel_balance(p)?)),
        cmd::GET_VOLUME_STEPS => {
            need(1)?;
            Ok(VolumeSteps::try_from(p[0])
                .map(DecodedField::VolumeSteps)
                .unwrap_or_else(|_| DecodedField::Raw {
                    cmd_id: frame.cmd_id,
                    payload: p.clone(),
                }))
        }
        cmd::GET_GAIN => {
            need(1)?;
            Ok(GainLevel::try_from(p[0])
                .map(DecodedField::Gain)
                .unwrap_or_else(|_| DecodedField::Raw {
                    cmd_id: frame.cmd_id,
                    payload: p.clone(),
                }))
        }
        cmd::GET_DAC_FILTER => {
            need(1)?;
            Ok(DecodedField::DacFilter(p[0]))
        }
        cmd::GET_DISTORTION_COMP => {
            let (h2, h3) = decode_distortion_comp(p)?;
            Ok(DecodedField::DistortionComp { h2, h3 })
        }
        cmd::GET_EQ_SWITCH => {
            need(1)?;
            Ok(DecodedField::EqEnabled(p[0] != 0))
        }
        cmd::GET_EQ_PRESET => {
            need(1)?;
            Ok(DecodedField::EqPreset(p[0]))
        }
        cmd::GET_EQ_MASTER_GAIN => Ok(DecodedField::EqMasterGainDb(decode_master_gain_db(p)?)),
        cmd::GET_EQ_BAND => Ok(DecodedField::EqBand(decode_ble_peq_band(p)?)),
        cmd::GET_BRIGHTNESS => {
            need(1)?;
            Ok(DecodedField::Brightness(decode_brightness(p[0])))
        }
        cmd::GET_SCREEN_TIMEOUT => {
            need(1)?;
            Ok(DecodedField::ScreenTimeoutSec(decode_screen_timeout_sec(
                p[0],
            )))
        }
        cmd::GET_WAKE_SCREEN => {
            need(1)?;
            Ok(DecodedField::WakeScreenPowerOnly(p[0] != 0))
        }
        cmd::GET_SCREEN_ROTATION => {
            need(1)?;
            Ok(ScreenRotation::try_from(p[0])
                .map(DecodedField::ScreenRotation)
                .unwrap_or_else(|_| DecodedField::Raw {
                    cmd_id: frame.cmd_id,
                    payload: p.clone(),
                }))
        }
        cmd::GET_IDLE_POWER_OFF => {
            need(1)?;
            Ok(DecodedField::IdlePowerOffMin(p[0]))
        }
        cmd::GET_LOCKSCREEN_BUTTONS => {
            need(1)?;
            Ok(DecodedField::LockscreenButtons(p[0] != 0))
        }
        cmd::GET_PREV_SINGLE => {
            need(1)?;
            Ok(DecodedField::PrevSingleAction(p[0]))
        }
        cmd::GET_PREV_DOUBLE => {
            need(1)?;
            Ok(DecodedField::PrevDoubleAction(p[0]))
        }
        cmd::GET_NEXT_SINGLE => {
            need(1)?;
            Ok(DecodedField::NextSingleAction(p[0]))
        }
        cmd::GET_NEXT_DOUBLE => {
            need(1)?;
            Ok(DecodedField::NextDoubleAction(p[0]))
        }
        cmd::GET_WHEEL_DOUBLE => {
            need(1)?;
            Ok(DecodedField::WheelDoubleAction(p[0]))
        }
        cmd::GET_CHARGE_PROTECTION => {
            need(1)?;
            Ok(DecodedField::ChargeProtection(p[0] != 0))
        }
        cmd::GET_CAR_MODE => {
            need(1)?;
            Ok(DecodedField::CarMode(p[0] != 0))
        }
        cmd::GET_UAC_MODE => {
            need(1)?;
            Ok(UacMode::try_from(p[0])
                .map(DecodedField::UacMode)
                .unwrap_or_else(|_| DecodedField::Raw {
                    cmd_id: frame.cmd_id,
                    payload: p.clone(),
                }))
        }
        cmd::GET_BT_MULTIPOINT => {
            need(1)?;
            Ok(DecodedField::BtMultipoint(p[0] != 0))
        }
        cmd::GET_BT_CODECS_MASK => {
            need(1)?;
            Ok(DecodedField::BtCodecsMask(p[0]))
        }
        cmd::GET_BT_CODECS_SUPPORTED => {
            need(1)?;
            Ok(DecodedField::BtCodecsSupportedMask(p[0]))
        }
        _ => Ok(DecodedField::Raw {
            cmd_id: frame.cmd_id,
            payload: p.clone(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_matches_live_btr17_requests() {
        assert_eq!(
            encode_ble_request(cmd::GET_VERSION, &[]),
            vec![0x00, 0x1d, 0xcc, 0x00, 0x02, 0x01]
        );
        assert_eq!(
            encode_ble_request(cmd::GET_BATTERY, &[]),
            vec![0x00, 0x1d, 0xcc, 0x00, 0x03, 0x01]
        );
        assert_eq!(
            encode_ble_request(cmd::GET_ACTIVE_CODEC, &[]),
            vec![0x00, 0x1d, 0xcc, 0x08, 0x02, 0x01]
        );
        assert_eq!(
            encode_ble_request(cmd::SET_GAIN, &[1]),
            vec![0x00, 0x1d, 0xcc, 0x13, 0x10, 0x01, 0x01]
        );
        assert_eq!(
            encode_spp_request(cmd::GET_VERSION, &[]),
            vec![0xff, 0x03, 0x00, 0x02, 0x00, 0x1d, 0xcc, 0x00, 0x02, 0x01]
        );
    }

    #[test]
    fn decode_live_btr17_test_vectors() {
        let ver = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x00, 0x02, 0x01, 0x01, 0x1c]).unwrap();
        assert_eq!(
            decode_field(&ver).unwrap(),
            DecodedField::FirmwareVersion("1.28".into())
        );

        let bat = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x00, 0x03, 0x01, 0x50]).unwrap();
        assert_eq!(
            decode_field(&bat).unwrap(),
            DecodedField::BatteryPercent(80)
        );

        let codec = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x08, 0x02, 0x01, 0x02]).unwrap();
        assert_eq!(
            decode_field(&codec).unwrap(),
            DecodedField::ActiveCodec(BluetoothCodec::Aac)
        );

        let vol = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x02, 0x01, 0x01, 0x4d]).unwrap();
        assert_eq!(decode_field(&vol).unwrap(), DecodedField::Volume(77));

        let gain = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x03, 0x10, 0x01, 0x00]).unwrap();
        assert_eq!(
            decode_field(&gain).unwrap(),
            DecodedField::Gain(GainLevel::Low)
        );

        let flt = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x04, 0x01, 0x01, 0x00]).unwrap();
        assert_eq!(decode_field(&flt).unwrap(), DecodedField::DacFilter(0));

        // Live BTR17 capture: brightness levels 1..=5 are 0-indexed (0..=4)
        let br_min = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x05, 0x05, 0x01, 0x00]).unwrap();
        assert_eq!(decode_field(&br_min).unwrap(), DecodedField::Brightness(1));
        let br_max = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x05, 0x05, 0x01, 0x04]).unwrap();
        assert_eq!(decode_field(&br_max).unwrap(), DecodedField::Brightness(5));
        assert_eq!(encode_brightness(1), 0);
        assert_eq!(encode_brightness(5), 4);

        // Live BTR17 capture: screen timeout 5s..=30s is 0-indexed (0..=5 in 5s steps)
        let timeout_min = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x05, 0x06, 0x01, 0x00]).unwrap();
        assert_eq!(
            decode_field(&timeout_min).unwrap(),
            DecodedField::ScreenTimeoutSec(5)
        );
        let timeout_max = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x05, 0x06, 0x01, 0x05]).unwrap();
        assert_eq!(
            decode_field(&timeout_max).unwrap(),
            DecodedField::ScreenTimeoutSec(30)
        );
        assert_eq!(encode_screen_timeout_sec(5), 0);
        assert_eq!(encode_screen_timeout_sec(15), 2);
        assert_eq!(encode_screen_timeout_sec(30), 5);

        // Live BTR17 capture: BLE PEQ band 5 (1000 Hz, 0.0 dB, Q=0.71, PK)
        let band_frame = decode_ble_response(&[
            0x00, 0x1d, 0xcd, 0x03, 0x0d, 0x01, 0x05, 0x05, 0x00, 0x00, 0x03, 0xe8, 0x00, 0x47,
            0x00,
        ])
        .unwrap();
        let expected_band = PeqBand {
            index: 5,
            freq_hz: 1000,
            gain_db: 0.0,
            q: 0.71,
            filter_type: PeqFilterType::Pk,
        };
        assert_eq!(
            decode_field(&band_frame).unwrap(),
            DecodedField::EqBand(expected_band.clone())
        );
        assert_eq!(
            encode_ble_peq_band(&expected_band),
            [0x05, 0x05, 0x00, 0x00, 0x03, 0xe8, 0x00, 0x47, 0x00]
        );

        // Live BTR17 capture: multi-frame device name "FIIO BTR17"
        let f0 = decode_ble_response(&[
            0x00, 0x1d, 0xcd, 0x08, 0x01, 0x01, 0xff, 0x0a, 0x46, 0x49, 0x49, 0x4f, 0x20, 0x42,
            0x54, 0x52,
        ])
        .unwrap();
        let f1 =
            decode_ble_response(&[0x00, 0x1d, 0xcd, 0x08, 0x01, 0x01, 0x31, 0x37, 0xff]).unwrap();
        assert_eq!(
            decode_device_name_frames(&[f0, f1]).as_deref(),
            Some("FIIO BTR17")
        );

        // Live BTR17 capture: channel balance, distortion comp, master gain, supported codecs
        let bal = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x02, 0x06, 0x01, 0x00, 0x00]).unwrap();
        assert_eq!(
            decode_field(&bal).unwrap(),
            DecodedField::ChannelBalanceDb(0)
        );
        assert_eq!(encode_channel_balance(-4), [0, 4]);
        assert_eq!(encode_channel_balance(3), [1, 3]);
        assert_eq!(
            decode_channel_balance(&encode_channel_balance(-4)).unwrap(),
            -4
        );
        assert_eq!(
            decode_channel_balance(&encode_channel_balance(3)).unwrap(),
            3
        );

        let dist =
            decode_ble_response(&[0x00, 0x1d, 0xcd, 0x04, 0x03, 0x01, 0x00, 0x00, 0x00]).unwrap();
        assert_eq!(
            decode_field(&dist).unwrap(),
            DecodedField::DistortionComp { h2: 0, h3: 0 }
        );
        assert_eq!(encode_distortion_comp(2, 3), [1, 2, 3]);
        assert_eq!(encode_distortion_comp(0, 0), [0, 0, 0]);

        let mg = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x03, 0x0e, 0x01, 0x00, 0x00]).unwrap();
        assert_eq!(
            decode_field(&mg).unwrap(),
            DecodedField::EqMasterGainDb(0.0)
        );
        assert_eq!(encode_master_gain_db(-3.5), (-35i16).to_be_bytes());

        let sup = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x08, 0x04, 0x01, 0x2f]).unwrap();
        assert_eq!(
            decode_field(&sup).unwrap(),
            DecodedField::BtCodecsSupportedMask(0x2f)
        );
    }
}
