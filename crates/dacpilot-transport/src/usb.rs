use std::sync::Mutex;
use std::time::{Duration, Instant};

use dacpilot_protocol::device::{DeviceState, PeqBand, TransportKind};
use dacpilot_protocol::fiio_usb_hid::{
    decode_input_report, encode_get, encode_save_to_dac, encode_set_band, encode_set_master_gain,
    hid_cmd, UsbHidEvent, BTR17_HID_INTERFACE, BTR17_HID_REPORT_ID, BTR17_HID_REPORT_LEN,
    BTR17_USB_PID, FIIO_USB_VID,
};
use hidapi::{DeviceInfo, HidApi, HidDevice};

use crate::TransportError;

pub struct UsbBtr17Transport {
    device: Mutex<HidDevice>,
}

fn is_btr17_control_hid(info: &DeviceInfo) -> bool {
    if info.vendor_id() != FIIO_USB_VID || info.product_id() != BTR17_USB_PID {
        return false;
    }
    // Prefer exact UsagePage 0x0001 / Usage 0x0000 (Report ID 0x07 collection on macOS/Windows),
    // fallback to interface 4 when usage_page is unavailable (e.g. Linux hidraw).
    if info.usage_page() != 0 {
        info.usage_page() == 0x0001 && info.usage() == 0x0000
    } else {
        info.interface_number() == BTR17_HID_INTERFACE
    }
}

impl UsbBtr17Transport {
    pub fn connect() -> Result<Self, TransportError> {
        let api = HidApi::new().map_err(|e| TransportError::Usb(e.to_string()))?;
        let target = api
            .device_list()
            .find(|info| is_btr17_control_hid(info))
            .ok_or(TransportError::NotFound("FiiO BTR17 (USB HID iface 4)"))?;

        let device = target
            .open_device(&api)
            .map_err(|e| TransportError::Usb(e.to_string()))?;
        Ok(Self {
            device: Mutex::new(device),
        })
    }

    pub fn is_present() -> bool {
        HidApi::new()
            .map(|api| api.device_list().any(is_btr17_control_hid))
            .unwrap_or(false)
    }

    pub fn exchange(
        &self,
        report: &[u8; BTR17_HID_REPORT_LEN],
        timeout_ms: u64,
    ) -> Result<Option<UsbHidEvent>, TransportError> {
        let dev = self
            .device
            .lock()
            .map_err(|_| TransportError::Usb("HID device mutex poisoned".into()))?;
        let mut buf = [0u8; 64];
        // Drain stale queued reports
        while dev.read_timeout(&mut buf, 5).unwrap_or(0) > 0 {}

        dev.write(report)
            .map_err(|e| TransportError::Usb(e.to_string()))?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let n = dev
                .read_timeout(&mut buf, 60)
                .map_err(|e| TransportError::Usb(e.to_string()))?;
            if n == 0 {
                continue;
            }
            // Skip all-zero dummy/ack reports (07 00 00 ...)
            if buf[0] == BTR17_HID_REPORT_ID && buf[1..n].iter().all(|&b| b == 0) {
                continue;
            }
            if let Some(ev) = decode_input_report(&buf[..n]) {
                return Ok(Some(ev));
            }
        }
        Ok(None)
    }

    pub fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        let mut st = DeviceState {
            connected: true,
            transport: Some(TransportKind::UsbHid),
            model: "FiiO BTR17".into(),
            ..Default::default()
        };

        let mut band_count: u8 = 10;
        if let Ok(Some(UsbHidEvent::BandCount(cnt))) =
            self.exchange(&encode_get(hid_cmd::BAND_COUNT, &[]), 300)
        {
            if (1..=16).contains(&cnt) {
                band_count = cnt;
            }
        }

        if let Ok(Some(UsbHidEvent::EqPreset(preset))) =
            self.exchange(&encode_get(hid_cmd::EQ_PRESET, &[]), 300)
        {
            st.eq_preset = Some(preset);
            st.eq_enabled = Some(preset != 0 && preset != 240);
        }

        if let Ok(Some(UsbHidEvent::MasterGainDb(mg))) =
            self.exchange(&encode_get(hid_cmd::MASTER_GAIN, &[]), 250)
        {
            st.master_gain_db = Some(mg);
        }

        for idx in 0..band_count {
            if let Ok(Some(UsbHidEvent::Band(b))) =
                self.exchange(&encode_get(hid_cmd::PEQ_BAND, &[idx]), 200)
            {
                st.peq_bands.push(b);
            }
        }

        Ok(st)
    }

    pub fn set_band(&self, band: &PeqBand) -> Result<(), TransportError> {
        let _ = self.exchange(&encode_set_band(band), 250)?;
        Ok(())
    }

    pub fn set_master_gain(&self, gain_db: f32) -> Result<(), TransportError> {
        let _ = self.exchange(&encode_set_master_gain(gain_db), 250)?;
        Ok(())
    }

    pub fn save_to_dac(&self) -> Result<(), TransportError> {
        let _ = self.exchange(&encode_save_to_dac(), 300)?;
        Ok(())
    }
}
