use std::sync::Mutex;
use std::time::{Duration, Instant};

use dacpilot_protocol::device::{DeviceState, GainLevel, PeqBand, TransportKind, UacMode};
use dacpilot_protocol::driver::{DeviceCapabilities, DeviceDriver, DriverRegistry};
use dacpilot_protocol::fiio_usb_hid::{
    decode_input_report, encode_get, encode_save_to_dac, encode_set, encode_set_band,
    encode_set_eq_preset, encode_set_master_gain, hid_cmd, UsbHidEvent, BTR17_HID_REPORT_ID,
    BTR17_HID_REPORT_LEN,
};
use hidapi::{DeviceInfo, HidApi, HidDevice};

use crate::os_audio::query_usb_audio_format;
use crate::trace::protocol_tracer;
use crate::TransportError;

pub struct UsbBtr17Transport {
    driver: &'static dyn DeviceDriver,
    device: Mutex<HidDevice>,
}

pub type UsbHidTransport = UsbBtr17Transport;

fn match_usb_driver(info: &DeviceInfo) -> Option<&'static dyn DeviceDriver> {
    DriverRegistry::global().match_usb(
        info.vendor_id(),
        info.product_id(),
        info.usage_page(),
        info.usage(),
        info.interface_number(),
    )
}

impl UsbBtr17Transport {
    pub fn driver(&self) -> &'static dyn DeviceDriver {
        self.driver
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        self.driver.capabilities(TransportKind::UsbHid)
    }

    pub fn connect() -> Result<Self, TransportError> {
        let api = HidApi::new().map_err(|e| TransportError::Usb(e.to_string()))?;
        let (target, driver) = api
            .device_list()
            .find_map(|info| match_usb_driver(info).map(|drv| (info, drv)))
            .ok_or(TransportError::NotFound("Supported USB HID DAC"))?;

        let device = target
            .open_device(&api)
            .map_err(|e| TransportError::Usb(e.to_string()))?;
        Ok(Self {
            driver,
            device: Mutex::new(device),
        })
    }

    pub fn is_present() -> bool {
        HidApi::new()
            .map(|api| api.device_list().any(|info| match_usb_driver(info).is_some()))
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

        protocol_tracer().record(
            TransportKind::UsbHid,
            dacpilot_protocol::TraceDirection::Tx,
            format!("USB HID CMD 0x{:02x}", report[5]),
            report,
        );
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
                protocol_tracer().record(
                    TransportKind::UsbHid,
                    dacpilot_protocol::TraceDirection::Rx,
                    format!("USB HID RSP ({n}B)"),
                    &buf[..n],
                );
                return Ok(Some(ev));
            }
        }
        Ok(None)
    }

    pub fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        let caps = self.capabilities();
        let mut st = DeviceState {
            connected: true,
            stale: false,
            driver_id: Some(self.driver.id().into()),
            capabilities: Some(caps.clone()),
            transport: Some(TransportKind::UsbHid),
            model: self.driver.model_name().into(),
            usb_audio_format: query_usb_audio_format(self.driver.usb_audio_hints()),
            ..Default::default()
        };

        // Extended status queries only for pure USB dongles that support them (KA17/KA15/QX13).
        // Skipped on BTR17 where non-PEQ commands return zero stubs.
        if caps.has_gain {
            if let Ok(Some(UsbHidEvent::Gain(g))) =
                self.exchange(&encode_get(hid_cmd::GAIN, &[]), 200)
            {
                st.gain = GainLevel::try_from(g).ok();
            }
        }
        if caps.has_dac_filter {
            if let Ok(Some(UsbHidEvent::DacFilter(f))) =
                self.exchange(&encode_get(hid_cmd::DAC_FILTER, &[]), 200)
            {
                st.dac_filter = Some(f);
            }
        }
        if caps.has_volume {
            if let Ok(Some(UsbHidEvent::Volume(v))) =
                self.exchange(&encode_get(hid_cmd::VOLUME, &[]), 200)
            {
                st.volume = Some(v);
            }
        }
        if caps.has_display {
            if let Ok(Some(UsbHidEvent::Brightness(b))) =
                self.exchange(&encode_get(hid_cmd::BRIGHTNESS, &[]), 200)
            {
                st.brightness = Some(b.clamp(1, 5));
            }
        }
        if caps.has_channel_balance {
            if let Ok(Some(UsbHidEvent::ChannelBalance(bal))) =
                self.exchange(&encode_get(hid_cmd::CHANNEL_BALANCE, &[]), 200)
            {
                st.channel_balance_db = Some(bal.clamp(-12, 12));
            }
        }
        if caps.has_uac_mode {
            if let Ok(Some(UsbHidEvent::UacMode(m))) =
                self.exchange(&encode_get(hid_cmd::UAC_MODE, &[]), 200)
            {
                st.uac_mode = UacMode::try_from(m).ok();
            }
        }

        if caps.has_peq {
            let mut band_count: u8 = caps.peq_bands.max(1);
            if let Some(UsbHidEvent::BandCount(cnt)) =
                self.exchange(&encode_get(hid_cmd::BAND_COUNT, &[]), 300)?
            {
                if (1..=16).contains(&cnt) {
                    band_count = cnt;
                }
            }

            if let Some(UsbHidEvent::EqPreset(preset)) =
                self.exchange(&encode_get(hid_cmd::EQ_PRESET, &[]), 300)?
            {
                st.eq_preset = Some(preset);
                st.eq_enabled = Some(preset != 0 && preset != 240);
            }

            // Per BTR17 USB HID quirk: when UAC PEQ is OFF (preset == 0), CMD 21 & CMD 23 return no reply.
            if st.eq_preset != Some(0) {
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
            }
        }

        Ok(st)
    }

    /// Lightweight live poll for USB mode: checks HID liveness, OS audio format,
    /// active UAC PEQ preset, and dongle-specific live fields when supported.
    pub fn read_live_telemetry(&self, st: &mut DeviceState) -> Result<(), TransportError> {
        if !Self::is_present() {
            return Err(TransportError::Usb("USB HID DAC detached".into()));
        }
        let caps = self.capabilities();

        if caps.has_volume {
            if let Ok(Some(UsbHidEvent::Volume(v))) =
                self.exchange(&encode_get(hid_cmd::VOLUME, &[]), 180)
            {
                st.volume = Some(v);
            }
        }
        if caps.has_gain {
            if let Ok(Some(UsbHidEvent::Gain(g))) =
                self.exchange(&encode_get(hid_cmd::GAIN, &[]), 180)
            {
                st.gain = GainLevel::try_from(g).ok();
            }
        }

        if caps.has_peq {
            let prev_preset = st.eq_preset;
            if let Some(UsbHidEvent::EqPreset(preset)) =
                self.exchange(&encode_get(hid_cmd::EQ_PRESET, &[]), 250)?
            {
                st.eq_preset = Some(preset);
                st.eq_enabled = Some(preset != 0 && preset != 240);
                if prev_preset != Some(preset) {
                    if preset == 0 {
                        st.master_gain_db = None;
                        st.peq_bands.clear();
                    } else {
                        if let Ok(Some(UsbHidEvent::MasterGainDb(mg))) =
                            self.exchange(&encode_get(hid_cmd::MASTER_GAIN, &[]), 250)
                        {
                            st.master_gain_db = Some(mg);
                        }
                        st.peq_bands.clear();
                        for idx in 0..caps.peq_bands {
                            if let Ok(Some(UsbHidEvent::Band(b))) =
                                self.exchange(&encode_get(hid_cmd::PEQ_BAND, &[idx]), 200)
                            {
                                st.peq_bands.push(b);
                            }
                        }
                    }
                }
            }
        }

        st.usb_audio_format = query_usb_audio_format(self.driver.usb_audio_hints());
        st.connected = true;
        st.stale = false;
        Ok(())
    }

    pub fn set_volume(&self, vol: u8) -> Result<(), TransportError> {
        if !self.capabilities().has_volume {
            return Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid));
        }
        let _ = self.exchange(&encode_set(hid_cmd::VOLUME, &[vol.min(120)]), 250)?;
        Ok(())
    }

    pub fn set_gain(&self, gain: GainLevel) -> Result<(), TransportError> {
        if !self.capabilities().has_gain {
            return Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid));
        }
        let _ = self.exchange(&encode_set(hid_cmd::GAIN, &[gain as u8]), 250)?;
        Ok(())
    }

    pub fn set_dac_filter(&self, filter_id: u8) -> Result<(), TransportError> {
        if !self.capabilities().has_dac_filter {
            return Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid));
        }
        let _ = self.exchange(&encode_set(hid_cmd::DAC_FILTER, &[filter_id.min(7)]), 250)?;
        Ok(())
    }

    pub fn set_brightness(&self, level: u8) -> Result<(), TransportError> {
        if !self.capabilities().has_display {
            return Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid));
        }
        let _ = self.exchange(&encode_set(hid_cmd::BRIGHTNESS, &[level.clamp(1, 5)]), 250)?;
        Ok(())
    }

    pub fn set_channel_balance(&self, db: i8) -> Result<(), TransportError> {
        if !self.capabilities().has_channel_balance {
            return Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid));
        }
        let _ = self.exchange(
            &encode_set(hid_cmd::CHANNEL_BALANCE, &[db.clamp(-12, 12) as u8]),
            250,
        )?;
        Ok(())
    }

    pub fn set_uac_mode(&self, mode: UacMode) -> Result<(), TransportError> {
        if !self.capabilities().has_uac_mode {
            return Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid));
        }
        let _ = self.exchange(&encode_set(hid_cmd::UAC_MODE, &[mode as u8]), 250)?;
        Ok(())
    }

    pub fn set_eq_preset(&self, preset_id: u8) -> Result<(), TransportError> {
        let _ = self.exchange(&encode_set_eq_preset(preset_id), 250)?;
        Ok(())
    }

    pub fn set_eq_enabled(&self, enabled: bool) -> Result<(), TransportError> {
        let target = if enabled { 160 } else { 0 };
        self.set_eq_preset(target)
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
