use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dacpilot_protocol::codec::{
    apply_usb_event, usb_encode_command, usb_full_state_status_plan, usb_live_status_plan,
    usb_peq_detail_plan, PostWriteSync, ProtocolError,
};
use dacpilot_protocol::command::{CommandOutcome, DeviceCommand, SyncedPeq};
use dacpilot_protocol::device::{DeviceState, TransportKind, UsbAudioFormat};
use dacpilot_protocol::driver::{DeviceCapabilities, DeviceDriver, DriverRegistry, ProtocolFamily};
use dacpilot_protocol::fiio_usb_hid::{
    decode_input_report, encode_get, hid_cmd, UsbHidEvent, BTR17_HID_REPORT_ID,
    BTR17_HID_REPORT_LEN,
};
use hidapi::{DeviceInfo, HidApi, HidDevice};

use crate::os_audio::query_usb_audio_format_for_driver;
use crate::trace::protocol_tracer;
use crate::TransportError;

/// Internal Raw Link seam isolating USB HID report I/O from protocol execution.
pub trait UsbRawLink: Send + Sync {
    fn write_report(&self, report: &[u8]) -> Result<(), TransportError>;
    fn read_report_timeout(&self, buf: &mut [u8], timeout_ms: i32)
        -> Result<usize, TransportError>;
    fn is_present(&self) -> bool;
}

struct HidapiRawLink {
    device: Mutex<HidDevice>,
    path: std::ffi::CString,
}

impl UsbRawLink for HidapiRawLink {
    fn write_report(&self, report: &[u8]) -> Result<(), TransportError> {
        let dev = self
            .device
            .lock()
            .map_err(|_| TransportError::Usb("HID device mutex poisoned".into()))?;
        dev.write(report)
            .map(|_| ())
            .map_err(|e| TransportError::Usb(e.to_string()))
    }

    fn read_report_timeout(
        &self,
        buf: &mut [u8],
        timeout_ms: i32,
    ) -> Result<usize, TransportError> {
        let dev = self
            .device
            .lock()
            .map_err(|_| TransportError::Usb("HID device mutex poisoned".into()))?;
        dev.read_timeout(buf, timeout_ms)
            .map_err(|e| TransportError::Usb(e.to_string()))
    }

    fn is_present(&self) -> bool {
        HidApi::new().is_ok_and(|api| {
            api.device_list()
                .any(|info| info.path() == self.path.as_c_str())
        })
    }
}

type AudioFormatReader = Box<dyn Fn(&dyn DeviceDriver) -> Option<UsbAudioFormat> + Send + Sync>;

pub struct UsbBtr17Transport {
    identity: Option<crate::DeviceIdentity>,
    ambiguous_serial: bool,
    driver: &'static dyn DeviceDriver,
    link: Box<dyn UsbRawLink>,
    io_lock: Mutex<()>,
    audio_reader: AudioFormatReader,
    detected_band_count: AtomicU8,
    enable_pacing: bool,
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
    pub fn from_raw_link(
        driver: &'static dyn DeviceDriver,
        link: Box<dyn UsbRawLink>,
        audio_reader: AudioFormatReader,
        enable_pacing: bool,
    ) -> Self {
        let initial_bands = driver.capabilities(TransportKind::UsbHid).peq_bands.max(1);
        Self {
            driver,
            link,
            io_lock: Mutex::new(()),
            audio_reader,
            identity: None,
            ambiguous_serial: false,
            detected_band_count: AtomicU8::new(initial_bands),
            enable_pacing,
        }
    }

    pub fn driver(&self) -> &'static dyn DeviceDriver {
        self.driver
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = self.driver.capabilities(TransportKind::UsbHid);
        if caps.has_peq {
            caps.peq_bands = self.detected_band_count.load(Ordering::Relaxed);
        }
        caps
    }

    fn protocol(&self) -> Result<ProtocolFamily, TransportError> {
        self.driver
            .usb_protocol()
            .ok_or(TransportError::UnsupportedOnTransport(
                TransportKind::UsbHid,
            ))
    }

    fn pace(&self, ms: u64) {
        if self.enable_pacing && ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }

    pub fn connect() -> Result<Self, TransportError> {
        let api = HidApi::new().map_err(|e| TransportError::Usb(e.to_string()))?;
        let (target, driver) = api
            .device_list()
            .find_map(|info| match_usb_driver(info).map(|drv| (info, drv)))
            .ok_or(TransportError::NotFound("Supported USB HID DAC"))?;

        // Fail fast before opening/writing if the driver's USB protocol is not implemented.
        let protocol = driver
            .usb_protocol()
            .ok_or(TransportError::UnsupportedOnTransport(
                TransportKind::UsbHid,
            ))?;
        let caps = driver.capabilities(TransportKind::UsbHid);
        usb_full_state_status_plan(protocol, &caps)?;

        let device = target
            .open_device(&api)
            .map_err(|e| TransportError::Usb(e.to_string()))?;
        let mut transport = Self::from_raw_link(
            driver,
            Box::new(HidapiRawLink {
                device: Mutex::new(device),
                path: target.path().to_owned(),
            }),
            Box::new(query_usb_audio_format_for_driver),
            true,
        );
        if caps.benefits_from_ble_companion() {
            if let Some(serial) = target.serial_number() {
                let matches = api
                    .device_list()
                    .filter(|info| {
                        match_usb_driver(info).is_some_and(|other| other.id() == driver.id())
                            && info.serial_number().map(str::trim) == Some(serial.trim())
                    })
                    .count();
                transport.identity = crate::DeviceIdentity::from_serial(driver.id(), serial);
                transport.ambiguous_serial = matches > 1 && transport.identity.is_some();
            }
        }
        Ok(transport)
    }

    pub fn companion_target(&self) -> Option<crate::CompanionTarget> {
        if self.ambiguous_serial || !self.capabilities().benefits_from_ble_companion() {
            return None;
        }
        crate::CompanionTarget::new(self.driver.id(), self.identity.as_ref())
    }

    pub fn companion_identity(&self) -> Option<&crate::DeviceIdentity> {
        self.identity.as_ref()
    }

    pub fn is_present() -> bool {
        HidApi::new()
            .map(|api| {
                api.device_list()
                    .any(|info| match_usb_driver(info).is_some())
            })
            .unwrap_or(false)
    }

    pub fn is_link_present(&self) -> bool {
        self.link.is_present()
    }

    /// Reused HID paths can outlive a physical attachment. Check the original
    /// BTR17 handle with a read-only query before using its BLE companion.
    pub fn companion_usb_is_live(&self) -> bool {
        if self.driver.id() != "fiio-btr17" {
            return self.is_link_present();
        }
        matches!(
            self.exchange(&encode_get(hid_cmd::EQ_PRESET, &[]), 250),
            Ok(Some(UsbHidEvent::EqPreset(_)))
        )
    }

    pub fn exchange(
        &self,
        report: &[u8; BTR17_HID_REPORT_LEN],
        timeout_ms: u64,
    ) -> Result<Option<UsbHidEvent>, TransportError> {
        let _guard = self
            .io_lock
            .lock()
            .map_err(|_| TransportError::Usb("USB HID I/O lock poisoned".into()))?;
        let mut buf = [0u8; 64];

        // Drain stale queued reports
        while self.link.read_report_timeout(&mut buf, 5).unwrap_or(0) > 0 {}

        protocol_tracer().record(
            TransportKind::UsbHid,
            dacpilot_protocol::TraceDirection::Tx,
            format!("USB HID CMD 0x{:02x}", report[5]),
            report,
        );
        self.link.write_report(report)?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let n = self.link.read_report_timeout(&mut buf, 60)?;
            if n == 0 {
                continue;
            }
            // Skip all-zero dummy/ack reports (`07 00 00 ...`)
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

    fn read_peq_details_into(&self, st: &mut DeviceState, band_count: u8) {
        st.peq_bands.clear();
        for step in usb_peq_detail_plan(band_count) {
            if let Ok(Some(ev)) = self.exchange(&step.report, step.timeout_ms) {
                apply_usb_event(st, ev);
            }
        }
    }

    fn reload_usb_peq(&self, caps: &DeviceCapabilities) -> Result<SyncedPeq, TransportError> {
        let mut tmp = DeviceState {
            transport: Some(TransportKind::UsbHid),
            ..Default::default()
        };
        if let Some(ev @ UsbHidEvent::EqPreset(preset)) =
            self.exchange(&encode_get(hid_cmd::EQ_PRESET, &[]), 300)?
        {
            apply_usb_event(&mut tmp, ev);
            if preset != 0 {
                let count = caps.peq_bands;
                self.read_peq_details_into(&mut tmp, count);
            }
        }
        Ok(SyncedPeq {
            eq_enabled: tmp.eq_enabled,
            eq_preset: tmp.eq_preset,
            master_gain_db: tmp.master_gain_db,
            peq_bands: Some(tmp.peq_bands),
        })
    }

    pub fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        let protocol = self.protocol()?;
        let caps = self.capabilities();
        let status_steps = usb_full_state_status_plan(protocol, &caps)?;

        let mut st = DeviceState {
            connected: true,
            stale: false,
            driver_id: Some(self.driver.id().into()),
            capabilities: Some(caps.clone()),
            transport: Some(TransportKind::UsbHid),
            model: self.driver.model_name().into(),
            usb_audio_format: (self.audio_reader)(self.driver),
            ..Default::default()
        };

        for step in &status_steps {
            if let Ok(Some(ev)) = self.exchange(&step.report, step.timeout_ms) {
                apply_usb_event(&mut st, ev);
            }
        }

        if caps.has_peq {
            let mut band_count = caps.peq_bands.max(1);
            if let Some(UsbHidEvent::BandCount(cnt)) =
                self.exchange(&encode_get(hid_cmd::BAND_COUNT, &[]), 300)?
            {
                if (1..=16).contains(&cnt) {
                    band_count = cnt;
                    self.detected_band_count.store(cnt, Ordering::Relaxed);
                    st.capabilities = Some(self.capabilities());
                }
            }

            if let Some(ev @ UsbHidEvent::EqPreset(preset)) =
                self.exchange(&encode_get(hid_cmd::EQ_PRESET, &[]), 300)?
            {
                apply_usb_event(&mut st, ev);
                // BTR17 USB HID quirk: when preset == 0 (OFF), CMD 21 & CMD 23 send no reply.
                if preset != 0 {
                    self.read_peq_details_into(&mut st, band_count);
                }
            }
        }

        st.sync_derived();
        Ok(st)
    }

    /// Lightweight live poll for USB mode: checks HID liveness, OS audio format,
    /// active UAC PEQ preset, and dongle-specific live fields when supported.
    pub fn read_live_telemetry(&self, st: &mut DeviceState) -> Result<(), TransportError> {
        if !self.link.is_present() {
            return Err(TransportError::Usb("USB HID DAC detached".into()));
        }
        let protocol = self.protocol()?;
        let caps = self.capabilities();
        let live_steps = usb_live_status_plan(protocol, &caps)?;

        for step in &live_steps {
            if let Ok(Some(ev)) = self.exchange(&step.report, step.timeout_ms) {
                apply_usb_event(st, ev);
            }
        }

        if caps.has_peq {
            let prev_preset = st.eq_preset;
            if let Some(ev @ UsbHidEvent::EqPreset(preset)) =
                self.exchange(&encode_get(hid_cmd::EQ_PRESET, &[]), 250)?
            {
                apply_usb_event(st, ev);
                if prev_preset != Some(preset) && preset != 0 {
                    let band_count = self.detected_band_count.load(Ordering::Relaxed);
                    self.read_peq_details_into(st, band_count);
                }
            }
        }

        st.usb_audio_format = (self.audio_reader)(self.driver);
        st.connected = true;
        st.stale = false;
        st.sync_derived();
        Ok(())
    }

    /// Execute any reversible `DeviceCommand` supported over FiiO USB HID.
    pub fn execute(&self, command: &DeviceCommand) -> Result<CommandOutcome, TransportError> {
        let protocol = self.protocol()?;
        let caps = self.capabilities();
        let plan = usb_encode_command(protocol, &caps, command.clone())?;

        for step in &plan.steps {
            let _ = self.exchange(&step.report, step.timeout_ms)?;
            self.pace(step.pacing_ms);
        }

        let synced_peq = match plan.post_sync {
            PostWriteSync::None => None,
            PostWriteSync::ReloadPeq { delay_ms } => {
                self.pace(delay_ms);
                self.reload_usb_peq(&caps).ok()
            }
        };

        Ok(CommandOutcome {
            normalized: plan.normalized,
            synced_peq,
        })
    }
}

#[allow(dead_code)]
fn _assert_protocol_error_maps(_e: ProtocolError) -> TransportError {
    _e.into()
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    use dacpilot_protocol::device::PeqFilterType;
    use dacpilot_protocol::fiio_usb_hid::encode_set_band;

    use super::*;

    type UsbResponder = Box<dyn Fn(&[u8]) -> Vec<Vec<u8>> + Send + Sync>;
    type WrittenLog = Arc<Mutex<Vec<Vec<u8>>>>;

    struct FakeUsbRawLink {
        written: WrittenLog,
        rx_queue: Mutex<VecDeque<Vec<u8>>>,
        responder: UsbResponder,
        present: Arc<AtomicBool>,
    }

    impl FakeUsbRawLink {
        fn new(
            responder: impl Fn(&[u8]) -> Vec<Vec<u8>> + Send + Sync + 'static,
        ) -> (Self, WrittenLog, Arc<AtomicBool>) {
            let written = Arc::new(Mutex::new(Vec::new()));
            let present = Arc::new(AtomicBool::new(true));
            let link = Self {
                written: Arc::clone(&written),
                rx_queue: Mutex::new(VecDeque::new()),
                responder: Box::new(responder),
                present: Arc::clone(&present),
            };
            (link, written, present)
        }
    }

    impl UsbRawLink for FakeUsbRawLink {
        fn write_report(&self, report: &[u8]) -> Result<(), TransportError> {
            self.written.lock().unwrap().push(report.to_vec());
            let replies = (self.responder)(report);
            let mut q = self.rx_queue.lock().unwrap();
            for r in replies {
                q.push_back(r);
            }
            Ok(())
        }

        fn read_report_timeout(
            &self,
            buf: &mut [u8],
            _timeout_ms: i32,
        ) -> Result<usize, TransportError> {
            if let Some(pkt) = self.rx_queue.lock().unwrap().pop_front() {
                let n = pkt.len().min(buf.len());
                buf[..n].copy_from_slice(&pkt[..n]);
                Ok(n)
            } else {
                Ok(0)
            }
        }

        fn is_present(&self) -> bool {
            self.present.load(Ordering::Relaxed)
        }
    }

    fn usb_rsp(cmd: u8, payload: &[u8]) -> Vec<u8> {
        encode_get(cmd, payload).to_vec()
    }

    #[test]
    fn usb_skips_dummy_zero_reports_and_skips_bands_when_preset_zero() {
        let driver = DriverRegistry::global().by_id("fiio-btr17").unwrap();
        let (link, written, _) = FakeUsbRawLink::new(|req| {
            let cmd = req[5];
            match cmd {
                hid_cmd::BAND_COUNT => vec![
                    vec![0x07, 0, 0, 0, 0, 0, 0, 0], // dummy all-zero report must be skipped
                    usb_rsp(hid_cmd::BAND_COUNT, &[10]),
                ],
                hid_cmd::EQ_PRESET => vec![usb_rsp(hid_cmd::EQ_PRESET, &[0])],
                _ => vec![],
            }
        });
        let usb =
            UsbBtr17Transport::from_raw_link(driver, Box::new(link), Box::new(|_| None), false);
        let st = usb.read_full_state().unwrap();

        assert_eq!(st.eq_preset, Some(0));
        assert_eq!(st.eq_enabled, Some(false));
        assert!(st.peq_bands.is_empty());
        assert_eq!(st.master_gain_db, None);

        // Must NOT have queried MASTER_GAIN (23) or PEQ_BAND (21) when preset == 0
        let cmds: Vec<u8> = written.lock().unwrap().iter().map(|r| r[5]).collect();
        assert_eq!(cmds, vec![hid_cmd::BAND_COUNT, hid_cmd::EQ_PRESET]);
    }

    #[test]
    fn usb_live_telemetry_uses_detected_band_count_and_detects_detach() {
        let driver = DriverRegistry::global().by_id("fiio-btr17").unwrap();
        let preset_state = Arc::new(AtomicU8::new(0));
        let preset_for_cb = Arc::clone(&preset_state);

        let (link, _, present) = FakeUsbRawLink::new(move |req| {
            let cmd = req[5];
            match cmd {
                hid_cmd::BAND_COUNT => vec![usb_rsp(hid_cmd::BAND_COUNT, &[3])],
                hid_cmd::EQ_PRESET => vec![usb_rsp(
                    hid_cmd::EQ_PRESET,
                    &[preset_for_cb.load(Ordering::Relaxed)],
                )],
                hid_cmd::MASTER_GAIN => {
                    vec![usb_rsp(hid_cmd::MASTER_GAIN, &(-15i16).to_be_bytes())]
                }
                hid_cmd::PEQ_BAND => {
                    let idx = req[7];
                    let band = dacpilot_protocol::PeqBand {
                        index: idx,
                        freq_hz: 100 * (idx as u16 + 1),
                        gain_db: 1.5,
                        q: 1.0,
                        filter_type: PeqFilterType::Pk,
                    };
                    vec![encode_set_band(&band).to_vec()]
                }
                _ => vec![],
            }
        });
        let usb =
            UsbBtr17Transport::from_raw_link(driver, Box::new(link), Box::new(|_| None), false);

        // Initial full state detects 3 bands, preset 0 -> OFF
        let mut st = usb.read_full_state().unwrap();
        assert_eq!(st.eq_preset, Some(0));

        assert_eq!(usb.capabilities().peq_bands, 3);
        assert_eq!(st.capabilities.as_ref().unwrap().peq_bands, 3);

        // Hardware preset switches to USER1 (160) -> live poll fetches exact detected 3 bands
        preset_state.store(160, Ordering::Relaxed);
        usb.read_live_telemetry(&mut st).unwrap();
        assert_eq!(st.eq_preset, Some(160));
        assert_eq!(st.eq_enabled, Some(true));
        assert_eq!(st.master_gain_db, Some(-1.5));
        assert_eq!(st.peq_bands.len(), 3);

        // Detach returns error
        present.store(false, Ordering::Relaxed);
        assert!(usb.read_live_telemetry(&mut st).is_err());
    }

    #[test]
    fn usb_qudelix_fails_fast_and_btr17_rejects_unsupported_usb_volume() {
        let q5k = DriverRegistry::global().by_id("qudelix-5k").unwrap();
        let (qlink, qwritten, _) = FakeUsbRawLink::new(|_| vec![]);
        let qusb =
            UsbBtr17Transport::from_raw_link(q5k, Box::new(qlink), Box::new(|_| None), false);
        assert!(matches!(
            qusb.read_full_state(),
            Err(TransportError::Protocol(
                ProtocolError::UnsupportedProtocol(ProtocolFamily::Qudelix)
            ))
        ));
        assert!(qwritten.lock().unwrap().is_empty());

        let btr17 = DriverRegistry::global().by_id("fiio-btr17").unwrap();
        let (blink, bwritten, _) = FakeUsbRawLink::new(|_| vec![]);
        let busb =
            UsbBtr17Transport::from_raw_link(btr17, Box::new(blink), Box::new(|_| None), false);
        assert!(busb
            .execute(&DeviceCommand::SetVolume { value: 30 })
            .is_err());
        assert!(bwritten.lock().unwrap().is_empty());
    }
}
