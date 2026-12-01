use thiserror::Error;

use crate::device::{BluetoothCodec, GainLevel, ScreenRotation, UacMode, VolumeSteps};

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
    VolumeLimit(u8),
    VolumeSteps(VolumeSteps),
    Gain(GainLevel),
    DacFilter(u8),
    EqEnabled(bool),
    EqPreset(u8),
    Brightness(u8),
    ScreenTimeoutSec(u8),
    ScreenRotation(ScreenRotation),
    IdlePowerOffMin(u8),
    ChargeProtection(bool),
    CarMode(bool),
    UacMode(UacMode),
    BtMultipoint(bool),
    BtCodecsMask(u8),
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
    ((seconds.clamp(5, 30) + 2) / 5)
        .saturating_sub(1)
        .min(5)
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
            Ok(DecodedField::ActiveCodec(BluetoothCodec::from_btr17_byte(p[0])))
        }
        cmd::GET_VOLUME => {
            need(1)?;
            Ok(DecodedField::Volume(p[0]))
        }
        cmd::GET_VOLUME_LIMIT => {
            need(1)?;
            Ok(DecodedField::VolumeLimit(p[0]))
        }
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
        cmd::GET_EQ_SWITCH => {
            need(1)?;
            Ok(DecodedField::EqEnabled(p[0] != 0))
        }
        cmd::GET_EQ_PRESET => {
            need(1)?;
            Ok(DecodedField::EqPreset(p[0]))
        }
        cmd::GET_BRIGHTNESS => {
            need(1)?;
            Ok(DecodedField::Brightness(decode_brightness(p[0])))
        }
        cmd::GET_SCREEN_TIMEOUT => {
            need(1)?;
            Ok(DecodedField::ScreenTimeoutSec(decode_screen_timeout_sec(p[0])))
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
        assert_eq!(encode_ble_request(cmd::GET_VERSION, &[]), vec![0x00, 0x1d, 0xcc, 0x00, 0x02, 0x01]);
        assert_eq!(encode_ble_request(cmd::GET_BATTERY, &[]), vec![0x00, 0x1d, 0xcc, 0x00, 0x03, 0x01]);
        assert_eq!(encode_ble_request(cmd::GET_ACTIVE_CODEC, &[]), vec![0x00, 0x1d, 0xcc, 0x08, 0x02, 0x01]);
        assert_eq!(encode_ble_request(cmd::SET_GAIN, &[1]), vec![0x00, 0x1d, 0xcc, 0x13, 0x10, 0x01, 0x01]);
        assert_eq!(
            encode_spp_request(cmd::GET_VERSION, &[]),
            vec![0xff, 0x03, 0x00, 0x02, 0x00, 0x1d, 0xcc, 0x00, 0x02, 0x01]
        );
    }

    #[test]
    fn decode_live_btr17_test_vectors() {
        let ver = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x00, 0x02, 0x01, 0x01, 0x1c]).unwrap();
        assert_eq!(decode_field(&ver).unwrap(), DecodedField::FirmwareVersion("1.28".into()));

        let bat = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x00, 0x03, 0x01, 0x50]).unwrap();
        assert_eq!(decode_field(&bat).unwrap(), DecodedField::BatteryPercent(80));

        let codec = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x08, 0x02, 0x01, 0x02]).unwrap();
        assert_eq!(decode_field(&codec).unwrap(), DecodedField::ActiveCodec(BluetoothCodec::Aac));

        let vol = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x02, 0x01, 0x01, 0x4d]).unwrap();
        assert_eq!(decode_field(&vol).unwrap(), DecodedField::Volume(77));

        let gain = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x03, 0x10, 0x01, 0x00]).unwrap();
        assert_eq!(decode_field(&gain).unwrap(), DecodedField::Gain(GainLevel::Low));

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
        assert_eq!(decode_field(&timeout_min).unwrap(), DecodedField::ScreenTimeoutSec(5));
        let timeout_max = decode_ble_response(&[0x00, 0x1d, 0xcd, 0x05, 0x06, 0x01, 0x05]).unwrap();
        assert_eq!(decode_field(&timeout_max).unwrap(), DecodedField::ScreenTimeoutSec(30));
        assert_eq!(encode_screen_timeout_sec(5), 0);
        assert_eq!(encode_screen_timeout_sec(15), 2);
        assert_eq!(encode_screen_timeout_sec(30), 5);
    }
}
