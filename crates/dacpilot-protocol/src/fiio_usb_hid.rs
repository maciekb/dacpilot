use crate::device::{PeqBand, PeqFilterType};

pub const FIIO_USB_VID: u16 = 0x2972;
pub const BTR17_USB_PID: u16 = 0x0088;
pub const BTR17_HID_INTERFACE: i32 = 4;
pub const BTR17_HID_REPORT_ID: u8 = 0x07;
pub const BTR17_HID_REPORT_LEN: usize = 33; // 1B report ID + 32B payload

pub mod hid_cmd {
    // Extended dongle status/control commands (KA17, KA15, QX13 — return zero stubs on BTR17)
    pub const GAIN: u8 = 0x02;
    pub const DAC_FILTER: u8 = 0x03;
    pub const VOLUME: u8 = 0x04;
    pub const BRIGHTNESS: u8 = 0x06;
    pub const CHANNEL_BALANCE: u8 = 0x08;
    pub const UAC_MODE: u8 = 0x0A;

    // UAC PEQ commands (verified live on BTR17 and shared across FiiO USB HID family)
    pub const PEQ_BAND: u8 = 21; // 0x15
    pub const EQ_PRESET: u8 = 22; // 0x16 (BTR17: 0..6=factory, 160..169=USER1..10, 240=Bypass)
    pub const MASTER_GAIN: u8 = 23; // 0x17
    pub const BAND_COUNT: u8 = 24; // 0x18 (returns 0x0a = 10 on BTR17)
    pub const SAVE_TO_DAC: u8 = 25; // 0x19
    pub const EQ_SWITCH: u8 = 26; // 0x1A
}

/// Build a 33-byte USB HID Output Report (Report ID `0x07` + 32B payload) for a GET command.
pub fn encode_get(cmd: u8, payload: &[u8]) -> [u8; BTR17_HID_REPORT_LEN] {
    let mut buf = [0u8; BTR17_HID_REPORT_LEN];
    buf[0] = BTR17_HID_REPORT_ID;
    buf[1] = 0xBB;
    buf[2] = 0x0B;
    buf[3] = 0x00;
    buf[4] = 0x00;
    buf[5] = cmd;
    buf[6] = payload.len() as u8;
    let end = (7 + payload.len()).min(BTR17_HID_REPORT_LEN - 2);
    buf[7..end].copy_from_slice(&payload[..end - 7]);
    buf[end] = 0x00;
    buf[end + 1] = 0xEE;
    buf
}

/// Build a 33-byte USB HID Output Report (Report ID `0x07` + 32B payload) for a SET command.
pub fn encode_set(cmd: u8, payload: &[u8]) -> [u8; BTR17_HID_REPORT_LEN] {
    let mut buf = [0u8; BTR17_HID_REPORT_LEN];
    buf[0] = BTR17_HID_REPORT_ID;
    buf[1] = 0xAA;
    buf[2] = 0x0A;
    buf[3] = 0x00;
    buf[4] = 0x00;
    buf[5] = cmd;
    buf[6] = payload.len() as u8;
    let end = (7 + payload.len()).min(BTR17_HID_REPORT_LEN - 2);
    buf[7..end].copy_from_slice(&payload[..end - 7]);
    buf[end] = 0x00;
    buf[end + 1] = 0xEE;
    buf
}

pub fn encode_set_band(band: &PeqBand) -> [u8; BTR17_HID_REPORT_LEN] {
    let gain_raw = (band.gain_db.clamp(-12.0, 12.0) * 10.0).round() as i16;
    let q_raw = (band.q.clamp(0.1, 20.0) * 100.0).round() as u16;
    let payload = [
        band.index,
        ((gain_raw >> 8) & 0xFF) as u8,
        (gain_raw & 0xFF) as u8,
        ((band.freq_hz >> 8) & 0xFF) as u8,
        (band.freq_hz & 0xFF) as u8,
        ((q_raw >> 8) & 0xFF) as u8,
        (q_raw & 0xFF) as u8,
        band.filter_type as u8,
    ];
    encode_set(hid_cmd::PEQ_BAND, &payload)
}

pub fn encode_set_master_gain(gain_db: f32) -> [u8; BTR17_HID_REPORT_LEN] {
    let raw = (gain_db.clamp(-24.0, 12.0) * 10.0).round() as i16;
    encode_set(
        hid_cmd::MASTER_GAIN,
        &[((raw >> 8) & 0xFF) as u8, (raw & 0xFF) as u8],
    )
}

pub fn encode_set_eq_preset(preset_id: u8) -> [u8; BTR17_HID_REPORT_LEN] {
    encode_set(hid_cmd::EQ_PRESET, &[preset_id])
}

pub fn encode_save_to_dac(slot: u8) -> [u8; BTR17_HID_REPORT_LEN] {
    encode_set(hid_cmd::SAVE_TO_DAC, &[slot])
}

#[derive(Debug, Clone, PartialEq)]
pub enum UsbHidEvent {
    Gain(u8),
    DacFilter(u8),
    Volume(u8),
    Brightness(u8),
    ChannelBalance(i8),
    UacMode(u8),
    Band(PeqBand),
    EqPreset(u8),
    MasterGainDb(f32),
    BandCount(u8),
    EqEnabled(bool),
    Raw(Vec<u8>),
}

/// Correlate a FiiO reply with its request. BTR17 GETs can be interleaved with
/// SET echoes and late replies for other band indices.
pub fn decode_exchange_reply(
    request: &[u8; BTR17_HID_REPORT_LEN],
    raw: &[u8],
    btr17: bool,
) -> Option<UsbHidEvent> {
    let data = raw.strip_prefix(&[BTR17_HID_REPORT_ID]).unwrap_or(raw);
    let command = request[5];
    if *data.get(4)? != command {
        return None;
    }
    if btr17 && request[1] == 0xbb {
        let len = usize::from(*data.get(5)?);
        if !data.starts_with(&[0xbb, 0x0b, 0, 0]) || data.get(6 + len..8 + len)? != [0, 0xee] {
            return None;
        }
        let expected_len = match command {
            hid_cmd::PEQ_BAND => {
                if data.get(6)? != &request[7] || PeqFilterType::try_from(*data.get(13)?).is_err() {
                    return None;
                }
                8
            }
            hid_cmd::MASTER_GAIN => 2,
            hid_cmd::EQ_PRESET | hid_cmd::BAND_COUNT | hid_cmd::EQ_SWITCH => 1,
            _ => len,
        };
        if len != expected_len {
            return None;
        }
    }
    decode_input_report(data)
}

/// Parse an Input Report payload (with or without leading Report ID `0x07`).
pub fn decode_input_report(raw: &[u8]) -> Option<UsbHidEvent> {
    let data = if raw.first() == Some(&BTR17_HID_REPORT_ID) {
        &raw[1..]
    } else {
        raw
    };
    if data.len() < 7 {
        return None;
    }
    // Verify FiiO frame header (0xBB 0x0B or 0xAA 0x0A)
    if !((data[0] == 0xBB && data[1] == 0x0B) || (data[0] == 0xAA && data[1] == 0x0A)) {
        return None;
    }
    let cmd = data[4];
    let len = data[5];
    match (cmd, len) {
        (hid_cmd::GAIN, 1) => Some(UsbHidEvent::Gain(data[6])),
        (hid_cmd::DAC_FILTER, 1) => Some(UsbHidEvent::DacFilter(data[6])),
        (hid_cmd::VOLUME, 1) => Some(UsbHidEvent::Volume(data[6])),
        (hid_cmd::BRIGHTNESS, 1) => Some(UsbHidEvent::Brightness(data[6])),
        (hid_cmd::CHANNEL_BALANCE, 1) => Some(UsbHidEvent::ChannelBalance(data[6] as i8)),
        (hid_cmd::UAC_MODE, 1) => Some(UsbHidEvent::UacMode(data[6])),
        (hid_cmd::PEQ_BAND, 8) if data.len() >= 14 => {
            let index = data[6];
            let gain_raw = i16::from_be_bytes([data[7], data[8]]);
            let freq_hz = u16::from_be_bytes([data[9], data[10]]);
            let q_raw = u16::from_be_bytes([data[11], data[12]]);
            let filter_type = PeqFilterType::try_from(data[13]).unwrap_or(PeqFilterType::Pk);
            Some(UsbHidEvent::Band(PeqBand {
                index,
                freq_hz,
                gain_db: (gain_raw as f32) / 10.0,
                q: (q_raw as f32) / 100.0,
                filter_type,
            }))
        }
        (hid_cmd::EQ_PRESET, 1) => Some(UsbHidEvent::EqPreset(data[6])),
        (hid_cmd::MASTER_GAIN, 2) if data.len() >= 8 => {
            let raw_gain = i16::from_be_bytes([data[6], data[7]]);
            Some(UsbHidEvent::MasterGainDb((raw_gain as f32) / 10.0))
        }
        (hid_cmd::BAND_COUNT, 1) => Some(UsbHidEvent::BandCount(data[6])),
        (hid_cmd::EQ_SWITCH, 1) => Some(UsbHidEvent::EqEnabled(data[6] != 0)),
        _ => Some(UsbHidEvent::Raw(data.to_vec())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn btr17_get_correlates_only_complete_replies_for_the_requested_band() {
        let request = encode_get(hid_cmd::PEQ_BAND, &[5]);
        let valid = [
            7, 0xbb, 0x0b, 0, 0, 21, 8, 5, 0, 0, 3, 0xe8, 0, 71, 0, 0, 0xee,
        ];
        for reply in [&valid[..], &valid[1..]] {
            assert!(
                matches!(decode_exchange_reply(&request, reply, true), Some(UsbHidEvent::Band(b)) if b.index == 5 && b.freq_hz == 1000)
            );
        }
        for (byte, value) in [
            (1, 0xaa),
            (2, 0x0a),
            (5, 22),
            (6, 9),
            (7, 4),
            (14, 3),
            (16, 0),
        ] {
            let mut invalid = valid;
            invalid[byte] = value;
            assert_eq!(decode_exchange_reply(&request, &invalid, true), None);
        }
        assert_eq!(decode_exchange_reply(&request, &valid[..15], true), None);
        let mut set_echo = valid;
        set_echo[1..3].copy_from_slice(&[0xaa, 0x0a]);
        assert_eq!(decode_exchange_reply(&request, &set_echo, true), None);
        assert!(decode_exchange_reply(&request, &set_echo, false).is_some());
        // A truthful trailer does not make a short band payload valid.
        assert_eq!(
            decode_exchange_reply(&request, &[7, 0xbb, 0x0b, 0, 0, 21, 1, 5, 0, 0xee], true),
            None
        );
    }

    #[test]
    fn usb_hid_frame_encoding_and_decoding() {
        let get_cnt = encode_get(hid_cmd::BAND_COUNT, &[]);
        assert_eq!(
            &get_cnt[..9],
            &[0x07, 0xBB, 0x0B, 0x00, 0x00, 24, 0, 0, 0xEE]
        );

        // Live BTR17 USB capture: 07 bb 0b 00 00 18 01 0a 00 ee
        assert_eq!(
            decode_input_report(&[0x07, 0xbb, 0x0b, 0x00, 0x00, 0x18, 0x01, 0x0a, 0x00, 0xee]),
            Some(UsbHidEvent::BandCount(10))
        );
        // Live BTR17 USB capture: 07 bb 0b 00 00 16 01 00 00 ee
        assert_eq!(
            decode_input_report(&[0x07, 0xbb, 0x0b, 0x00, 0x00, 0x16, 0x01, 0x00, 0x00, 0xee]),
            Some(UsbHidEvent::EqPreset(0))
        );
        // Dummy zero report ignored
        assert_eq!(decode_input_report(&[0x07, 0, 0, 0, 0, 0, 0, 0]), None);

        let band = PeqBand {
            index: 2,
            freq_hz: 1000,
            gain_db: -3.5,
            q: 1.41,
            filter_type: PeqFilterType::Pk,
        };
        let pkt = encode_set_band(&band);
        assert_eq!(pkt[0], 0x07);
        assert_eq!(&pkt[1..7], &[0xAA, 0x0A, 0x00, 0x00, 21, 8]);
        assert_eq!(decode_input_report(&pkt), Some(UsbHidEvent::Band(band)));

        let set_preset = encode_set_eq_preset(160);
        assert_eq!(
            &set_preset[..10],
            &[0x07, 0xAA, 0x0A, 0x00, 0x00, 22, 1, 160, 0x00, 0xEE]
        );
        assert_eq!(
            decode_input_report(&set_preset),
            Some(UsbHidEvent::EqPreset(160))
        );
    }
}
