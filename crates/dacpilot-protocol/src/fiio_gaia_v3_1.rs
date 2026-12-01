use thiserror::Error;

use crate::device::{BluetoothCodec, GainLevel, ScreenRotation, UacMode, VolumeSteps};
use crate::fiio_gaia_v3::{
    decode_brightness, decode_screen_timeout_sec, encode_brightness, encode_screen_timeout_sec,
    FIIO_REQ_PREFIX, FIIO_RSP_PREFIX,
};

/// Verified command IDs for FiiO `BT_GAIA_V3_1` devices (1-byte `cmdId` on GAIA v3 Feature `0x66`):
/// FiiO BTR15, BTR13, BTR7, K19, Q15, Retro Nano.
pub mod cmd_v3_1 {
    pub const GET_VERSION: u8 = 0x02;
    pub const GET_BATTERY: u8 = 0x03;
    pub const GET_VOLUME: u8 = 0x10;
    pub const SET_VOLUME: u8 = 0x11;
    pub const GET_GAIN: u8 = 0x14;
    pub const SET_GAIN: u8 = 0x15;
    pub const GET_DAC_FILTER: u8 = 0x18;
    pub const SET_DAC_FILTER: u8 = 0x19;
    pub const GET_EQ_SWITCH: u8 = 0x20;
    pub const SET_EQ_SWITCH: u8 = 0x21;
    pub const GET_EQ_PRESET: u8 = 0x22;
    pub const SET_EQ_PRESET: u8 = 0x23;
    pub const GET_BRIGHTNESS: u8 = 0x30;
    pub const SET_BRIGHTNESS: u8 = 0x31;
    pub const GET_SCREEN_TIMEOUT: u8 = 0x32;
    pub const SET_SCREEN_TIMEOUT: u8 = 0x33;
    pub const GET_SCREEN_ROTATION: u8 = 0x34;
    pub const SET_SCREEN_ROTATION: u8 = 0x35;
    pub const GET_CHARGE_PROTECTION: u8 = 0x40;
    pub const SET_CHARGE_PROTECTION: u8 = 0x41;
    pub const GET_CAR_MODE: u8 = 0x42;
    pub const SET_CAR_MODE: u8 = 0x43;
    pub const GET_UAC_MODE: u8 = 0x44;
    pub const SET_UAC_MODE: u8 = 0x45;
    pub const GET_ACTIVE_CODEC: u8 = 0x50;
    pub const GET_BT_MULTIPOINT: u8 = 0x54;
    pub const SET_BT_MULTIPOINT: u8 = 0x55;
    pub const GET_VOLUME_STEPS: u8 = 0x56;
    pub const SET_VOLUME_STEPS: u8 = 0x57;
}

#[derive(Debug, Error)]
pub enum GaiaV31Error {
    #[error("BT_GAIA_V3_1 packet too short ({0} bytes)")]
    TooShort(usize),
    #[error("unexpected BT_GAIA_V3_1 prefix: {0:02x?}")]
    UnexpectedPrefix([u8; 3]),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiioGaiaV31Frame {
    pub cmd_id: u8,
    pub payload: Vec<u8>,
}

/// Build a BLE `BT_GAIA_V3_1` request packet (`00 1D CC <cmd1> <payload>`).
pub fn encode_request(cmd_id: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&FIIO_REQ_PREFIX);
    out.push(cmd_id);
    out.extend_from_slice(payload);
    out
}

/// Parse a BLE `BT_GAIA_V3_1` response packet (`00 1D CD <cmd1> <data...>`).
pub fn decode_response(raw: &[u8]) -> Result<FiioGaiaV31Frame, GaiaV31Error> {
    if raw.len() < 4 {
        return Err(GaiaV31Error::TooShort(raw.len()));
    }
    let prefix = [raw[0], raw[1], raw[2]];
    if prefix != FIIO_RSP_PREFIX {
        return Err(GaiaV31Error::UnexpectedPrefix(prefix));
    }
    Ok(FiioGaiaV31Frame {
        cmd_id: raw[3],
        payload: raw[4..].to_vec(),
    })
}

/// Apply a decoded `BT_GAIA_V3_1` response frame onto a device-agnostic `DeviceState`.
pub fn apply_v3_1_frame(st: &mut crate::DeviceState, frame: &FiioGaiaV31Frame) {
    let p = &frame.payload;
    match frame.cmd_id {
        cmd_v3_1::GET_VERSION if p.len() >= 2 => {
            st.firmware_version = Some(format!("{}.{}", p[0], p[1]));
        }
        cmd_v3_1::GET_BATTERY if !p.is_empty() => {
            st.battery_percent = Some(p[0].min(100));
        }
        cmd_v3_1::GET_ACTIVE_CODEC if !p.is_empty() => {
            st.active_codec = Some(BluetoothCodec::from_btr17_byte(p[0]));
        }
        cmd_v3_1::GET_VOLUME if !p.is_empty() => {
            st.volume = Some(p[0]);
        }
        cmd_v3_1::GET_VOLUME_STEPS if !p.is_empty() => {
            st.volume_steps = VolumeSteps::try_from(p[0]).ok();
        }
        cmd_v3_1::GET_GAIN if !p.is_empty() => {
            st.gain = GainLevel::try_from(p[0]).ok();
        }
        cmd_v3_1::GET_DAC_FILTER if !p.is_empty() => {
            st.dac_filter = Some(p[0]);
        }
        cmd_v3_1::GET_EQ_SWITCH if !p.is_empty() => {
            st.eq_enabled = Some(p[0] != 0);
        }
        cmd_v3_1::GET_EQ_PRESET if !p.is_empty() => {
            st.eq_preset = Some(p[0]);
        }
        cmd_v3_1::GET_BRIGHTNESS if !p.is_empty() => {
            st.brightness = Some(decode_brightness(p[0]));
        }
        cmd_v3_1::GET_SCREEN_TIMEOUT if !p.is_empty() => {
            st.screen_timeout_sec = Some(decode_screen_timeout_sec(p[0]));
        }
        cmd_v3_1::GET_SCREEN_ROTATION if !p.is_empty() => {
            st.screen_rotation = ScreenRotation::try_from(p[0]).ok();
        }
        cmd_v3_1::GET_CHARGE_PROTECTION if !p.is_empty() => {
            st.charge_protection = Some(p[0] != 0);
        }
        cmd_v3_1::GET_CAR_MODE if !p.is_empty() => {
            st.car_mode = Some(p[0] != 0);
        }
        cmd_v3_1::GET_UAC_MODE if !p.is_empty() => {
            st.uac_mode = UacMode::try_from(p[0]).ok();
        }
        cmd_v3_1::GET_BT_MULTIPOINT if !p.is_empty() => {
            st.bt_multipoint = Some(p[0] != 0);
        }
        _ => {}
    }
}

pub fn encode_set_brightness(level: u8) -> Vec<u8> {
    encode_request(cmd_v3_1::SET_BRIGHTNESS, &[encode_brightness(level)])
}

pub fn encode_set_screen_timeout(seconds: u8) -> Vec<u8> {
    encode_request(
        cmd_v3_1::SET_SCREEN_TIMEOUT,
        &[encode_screen_timeout_sec(seconds)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceState;

    #[test]
    fn encodes_and_decodes_v3_1_frames() {
        assert_eq!(
            encode_request(cmd_v3_1::GET_VERSION, &[]),
            vec![0x00, 0x1d, 0xcc, 0x02]
        );
        assert_eq!(
            encode_request(cmd_v3_1::SET_GAIN, &[1]),
            vec![0x00, 0x1d, 0xcc, 0x15, 0x01]
        );

        let ver = decode_response(&[0x00, 0x1d, 0xcd, 0x02, 0x03, 0x04]).unwrap();
        let bat = decode_response(&[0x00, 0x1d, 0xcd, 0x03, 0x5a]).unwrap();
        let codec = decode_response(&[0x00, 0x1d, 0xcd, 0x50, 0x07]).unwrap();

        let mut st = DeviceState::default();
        apply_v3_1_frame(&mut st, &ver);
        apply_v3_1_frame(&mut st, &bat);
        apply_v3_1_frame(&mut st, &codec);

        assert_eq!(st.firmware_version.as_deref(), Some("3.4"));
        assert_eq!(st.battery_percent, Some(90));
        assert_eq!(st.active_codec, Some(BluetoothCodec::Ldac));
    }
}
