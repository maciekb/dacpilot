use thiserror::Error;

use crate::device::{BluetoothCodec, GainLevel};

/// Legacy FiiO GAIA v1/v2 Vendor ID (`0x000A`, commands `0x04xx`),
/// used on older FiiO Bluetooth DAC/AMPs: K9 / K9 Pro, BTA30 Pro, BTR5.
pub const FIIO_LEGACY_VENDOR: [u8; 2] = [0x00, 0x0A];

pub mod cmd_legacy {
    pub const GET_VERSION: u16 = 0x0401;
    pub const GET_BATTERY: u16 = 0x0402;
    pub const GET_VOLUME: u16 = 0x0403;
    pub const SET_VOLUME: u16 = 0x0404;
    pub const GET_GAIN: u16 = 0x0405;
    pub const SET_GAIN: u16 = 0x0406;
    pub const GET_DAC_FILTER: u16 = 0x0407;
    pub const SET_DAC_FILTER: u16 = 0x0408;
    pub const GET_EQ_PRESET: u16 = 0x0409;
    pub const SET_EQ_PRESET: u16 = 0x040A;
    pub const GET_ACTIVE_CODEC: u16 = 0x040B;
}

/// GAIA v1/v2 ACK flag set on command responses (`cmd_id | 0x8000`).
pub const GAIA_LEGACY_ACK_BIT: u16 = 0x8000;

#[derive(Debug, Error)]
pub enum GaiaLegacyError {
    #[error("legacy GAIA packet too short ({0} bytes)")]
    TooShort(usize),
    #[error("unexpected legacy GAIA vendor: {0:02x?}")]
    UnexpectedVendor([u8; 2]),
    #[error("command rejected by device (status 0x{0:02x})")]
    StatusError(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiioGaiaLegacyFrame {
    pub cmd_id: u16,
    pub is_ack: bool,
    pub payload: Vec<u8>,
}

/// Build a legacy FiiO GAIA v1/v2 BLE request (`00 0A <cmd_hi> <cmd_lo> <payload...>`).
pub fn encode_request(cmd_id: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&FIIO_LEGACY_VENDOR);
    out.extend_from_slice(&cmd_id.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// Parse a legacy FiiO GAIA v1/v2 BLE response (`00 0A <cmd_hi|0x80> <cmd_lo> <status> <data...>`).
pub fn decode_response(raw: &[u8]) -> Result<FiioGaiaLegacyFrame, GaiaLegacyError> {
    if raw.len() < 5 {
        return Err(GaiaLegacyError::TooShort(raw.len()));
    }
    let vendor = [raw[0], raw[1]];
    if vendor != FIIO_LEGACY_VENDOR {
        return Err(GaiaLegacyError::UnexpectedVendor(vendor));
    }
    let raw_cmd = u16::from_be_bytes([raw[2], raw[3]]);
    let is_ack = (raw_cmd & GAIA_LEGACY_ACK_BIT) != 0;
    let cmd_id = raw_cmd & !GAIA_LEGACY_ACK_BIT;
    let status = raw[4];
    if is_ack && status != 0x00 {
        return Err(GaiaLegacyError::StatusError(status));
    }
    let payload = if is_ack {
        raw[5..].to_vec()
    } else {
        raw[4..].to_vec()
    };
    Ok(FiioGaiaLegacyFrame {
        cmd_id,
        is_ack,
        payload,
    })
}

pub fn apply_legacy_frame(st: &mut crate::DeviceState, frame: &FiioGaiaLegacyFrame) {
    let p = &frame.payload;
    match frame.cmd_id {
        cmd_legacy::GET_VERSION if p.len() >= 2 => {
            st.firmware_version = Some(format!("{}.{}", p[0], p[1]));
        }
        cmd_legacy::GET_BATTERY if !p.is_empty() => {
            st.battery_percent = Some(p[0].min(100));
        }
        cmd_legacy::GET_VOLUME if !p.is_empty() => {
            st.volume = Some(p[0]);
        }
        cmd_legacy::GET_GAIN if !p.is_empty() => {
            st.gain = GainLevel::try_from(p[0]).ok();
        }
        cmd_legacy::GET_DAC_FILTER if !p.is_empty() => {
            st.dac_filter = Some(p[0]);
        }
        cmd_legacy::GET_EQ_PRESET if !p.is_empty() => {
            st.eq_preset = Some(p[0]);
            st.eq_enabled = Some(p[0] != 240);
        }
        cmd_legacy::GET_ACTIVE_CODEC if !p.is_empty() => {
            st.active_codec = Some(BluetoothCodec::from_btr17_byte(p[0]));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceState;

    #[test]
    fn encodes_and_decodes_legacy_gaia_frames() {
        assert_eq!(
            encode_request(cmd_legacy::GET_BATTERY, &[]),
            vec![0x00, 0x0a, 0x04, 0x02]
        );
        // ACK success (0x8402, status 0x00, battery 75%)
        let ok = decode_response(&[0x00, 0x0a, 0x84, 0x02, 0x00, 0x4b]).unwrap();
        assert!(ok.is_ack);
        assert_eq!(ok.cmd_id, cmd_legacy::GET_BATTERY);

        let mut st = DeviceState::default();
        apply_legacy_frame(&mut st, &ok);
        assert_eq!(st.battery_percent, Some(75));

        // NOT_SUPPORTED (status 0x01, as observed on BTR17 rejecting legacy GAIA)
        let err = decode_response(&[0x00, 0x0a, 0x84, 0x02, 0x01]).unwrap_err();
        assert!(matches!(err, GaiaLegacyError::StatusError(0x01)));
    }
}
