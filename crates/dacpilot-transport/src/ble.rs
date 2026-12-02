use std::time::Duration;

use btleplug::api::{
    Central, CentralEvent, CharPropFlags, Characteristic, Manager as _, Peripheral as _,
    PeripheralProperties, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use dacpilot_protocol::codec::{
    apply_ble_response, ble_encode_command, ble_encode_danger_action, ble_full_state_plan,
    ble_live_telemetry_plan, ble_match_response, ble_reload_peq_plan, format_gaia_v3_cmd_hex,
    BleExchangeStep, BleFrameMatch, BleMatchKey, DecodedBleFrame, PostWriteSync, ProtocolError,
};
use dacpilot_protocol::command::{CommandOutcome, DangerAction, DeviceCommand, SyncedPeq};
use dacpilot_protocol::device::{BleCandidate, DeviceState, PeqBand, TransportKind};
use dacpilot_protocol::driver::{DeviceCapabilities, DeviceDriver, DriverRegistry, ProtocolFamily};
use dacpilot_protocol::fiio_gaia_v3::{
    cmd, decode_ble_peq_band, encode_ble_request, FiioGaiaFrame, BATTERY_LEVEL_CHAR_UUID,
    GAIA_BLE_COMMAND_UUID, GAIA_BLE_RESPONSE_UUID,
};
use futures::future::BoxFuture;
use futures::StreamExt;
use tokio::sync::{broadcast, watch, Mutex};
use tokio::time::timeout;
use uuid::Uuid;

use crate::trace::protocol_tracer;
use crate::{CompanionScan, CompanionTarget, DeviceIdentity, TransportError};

/// Internal Raw Link seam isolating BLE GATT byte I/O from protocol execution.
pub trait BleRawLink: Send + Sync {
    fn write(&self, data: Vec<u8>) -> BoxFuture<'_, Result<(), TransportError>>;
    fn subscribe_rx(&self) -> broadcast::Receiver<Vec<u8>>;
    fn subscribe_battery(&self) -> broadcast::Receiver<u8>;
    fn subscribe_disconnect(&self) -> watch::Receiver<bool>;
    fn read_standard_battery(&self) -> BoxFuture<'_, Option<u8>>;
    fn is_connected(&self) -> BoxFuture<'_, bool>;
    fn disconnect(&self) -> BoxFuture<'_, Result<(), TransportError>>;
}

struct BtleplugRawLink {
    peripheral: Peripheral,
    cmd_char: Characteristic,
    rsp_char: Characteristic,
    bat_char: Option<Characteristic>,
    rx_tx: broadcast::Sender<Vec<u8>>,
    battery_tx: broadcast::Sender<u8>,
    disconnect_rx: watch::Receiver<bool>,
    notif_task: tokio::task::JoinHandle<()>,
}

impl Drop for BtleplugRawLink {
    fn drop(&mut self) {
        self.notif_task.abort();
    }
}

impl BleRawLink for BtleplugRawLink {
    fn write(&self, data: Vec<u8>) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            self.peripheral
                .write(&self.cmd_char, &data, WriteType::WithResponse)
                .await
                .map_err(|e| TransportError::Ble(e.to_string()))
        })
    }

    fn subscribe_rx(&self) -> broadcast::Receiver<Vec<u8>> {
        self.rx_tx.subscribe()
    }

    fn subscribe_battery(&self) -> broadcast::Receiver<u8> {
        self.battery_tx.subscribe()
    }

    fn subscribe_disconnect(&self) -> watch::Receiver<bool> {
        self.disconnect_rx.clone()
    }

    fn read_standard_battery(&self) -> BoxFuture<'_, Option<u8>> {
        Box::pin(async move {
            let ch = self.bat_char.as_ref()?;
            self.peripheral
                .read(ch)
                .await
                .ok()
                .and_then(|v| v.first().copied())
        })
    }

    fn is_connected(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            if *self.disconnect_rx.borrow() {
                return false;
            }
            self.peripheral.is_connected().await.unwrap_or(false)
        })
    }

    fn disconnect(&self) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            self.notif_task.abort();
            let _ = timeout(Duration::from_millis(500), async {
                let _ = self.peripheral.unsubscribe(&self.rsp_char).await;
                if let Some(ref ch) = self.bat_char {
                    let _ = self.peripheral.unsubscribe(ch).await;
                }
                let _ = self.peripheral.disconnect().await;
            })
            .await;
            Ok(())
        })
    }
}

pub struct BleBtr17Transport {
    identity: Option<DeviceIdentity>,
    candidate: Option<BleCandidate>,
    driver: &'static dyn DeviceDriver,
    link: Box<dyn BleRawLink>,
    io_lock: Mutex<()>,
    enable_pacing: bool,
}

pub type BleTransport = BleBtr17Transport;

pub(crate) fn match_ble_driver(props: &PeripheralProperties) -> Option<&'static dyn DeviceDriver> {
    let services: Vec<String> = props.services.iter().map(|u| u.to_string()).collect();
    let service_refs: Vec<&str> = services.iter().map(String::as_str).collect();
    DriverRegistry::global().match_ble(
        props.local_name.as_deref(),
        &props.manufacturer_data,
        &service_refs,
    )
}

impl BleBtr17Transport {
    pub fn from_raw_link(
        driver: &'static dyn DeviceDriver,
        link: Box<dyn BleRawLink>,
        enable_pacing: bool,
    ) -> Self {
        Self {
            identity: None,
            candidate: None,
            driver,
            link,
            io_lock: Mutex::new(()),
            enable_pacing,
        }
    }

    pub fn driver(&self) -> &'static dyn DeviceDriver {
        self.driver
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        self.driver.capabilities(TransportKind::Ble)
    }

    fn protocol(&self) -> Result<ProtocolFamily, TransportError> {
        self.driver
            .ble_protocol()
            .ok_or(TransportError::UnsupportedOnTransport(TransportKind::Ble))
    }

    async fn pace(&self, ms: u64) {
        if self.enable_pacing && ms > 0 {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
    }

    /// Scan for any registered BLE DAC advertisement in `DriverRegistry`.
    pub async fn probe_present(scan_timeout: Duration) -> Result<bool, TransportError> {
        let manager = Manager::new()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;
        let adapters = manager
            .adapters()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;
        let adapter = adapters
            .into_iter()
            .next()
            .ok_or_else(|| TransportError::Ble("No Bluetooth adapter found".into()))?;

        if let Ok(peripherals) = adapter.peripherals().await {
            for p in peripherals {
                if let Ok(Some(props)) = p.properties().await {
                    if match_ble_driver(&props).is_some() && p.is_connected().await.unwrap_or(false)
                    {
                        return Ok(true);
                    }
                }
            }
        }

        adapter
            .start_scan(ScanFilter::default())
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let deadline = tokio::time::Instant::now() + scan_timeout;
        let mut found = false;

        while tokio::time::Instant::now() < deadline {
            if let Ok(peripherals) = adapter.peripherals().await {
                for p in peripherals {
                    if let Ok(Some(props)) = p.properties().await {
                        if match_ble_driver(&props).is_some() {
                            found = true;
                            break;
                        }
                    }
                }
            }
            if found {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        let _ = adapter.stop_scan().await;
        Ok(found)
    }

    pub fn identity(&self) -> Option<&crate::DeviceIdentity> {
        self.identity.as_ref()
    }

    pub fn candidate(&self) -> Option<&BleCandidate> {
        self.candidate.as_ref()
    }

    async fn adapter() -> Result<Adapter, TransportError> {
        let manager = Manager::new()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;
        manager
            .adapters()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?
            .into_iter()
            .next()
            .ok_or_else(|| TransportError::Ble("No Bluetooth adapter found".into()))
    }

    pub async fn connect(scan_timeout: Duration) -> Result<Self, TransportError> {
        let adapter = Self::adapter().await?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        adapter
            .start_scan(ScanFilter::default())
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;
        let found = timeout(scan_timeout, async {
            loop {
                for p in adapter
                    .peripherals()
                    .await
                    .map_err(|error| TransportError::Ble(error.to_string()))?
                {
                    if let Ok(Some(props)) = p.properties().await {
                        if let Some(driver) = match_ble_driver(&props) {
                            let name = props
                                .local_name
                                .unwrap_or_else(|| driver.model_name().into());
                            return Ok::<_, TransportError>((p, driver, name));
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await;
        let _ = adapter.stop_scan().await;
        let (p, driver, name) =
            found.map_err(|_| TransportError::NotFound("Supported BLE DAC"))??;
        Self::open(p, driver, name, None).await
    }

    /// Collect a whole advertisement window. Cached, disconnected peripherals do not count.
    pub async fn discover_companion(
        scan_timeout: Duration,
        target: &CompanionTarget,
        pinned: Option<&str>,
        connect: bool,
    ) -> Result<CompanionScan<Self>, TransportError> {
        let adapter = Self::adapter().await?;
        let mut events = adapter
            .events()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        adapter
            .start_scan(ScanFilter::default())
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;
        let mut seen = std::collections::HashSet::new();
        let _ = timeout(scan_timeout, async {
            while let Some(event) = events.next().await {
                match event {
                    CentralEvent::DeviceDiscovered(id)
                    | CentralEvent::DeviceUpdated(id)
                    | CentralEvent::DeviceConnected(id)
                    | CentralEvent::ManufacturerDataAdvertisement { id, .. }
                    | CentralEvent::ServiceDataAdvertisement { id, .. }
                    | CentralEvent::ServicesAdvertisement { id, .. } => {
                        seen.insert(id);
                    }
                    CentralEvent::DeviceDisconnected(id) => {
                        seen.remove(&id);
                    }
                    _ => {}
                }
            }
        })
        .await;
        let _ = adapter.stop_scan().await;
        let mut candidates = Vec::new();
        let mut devices = std::collections::HashMap::new();
        for p in adapter
            .peripherals()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?
        {
            let Ok(Some(props)) = p.properties().await else {
                continue;
            };
            let Some(driver) = match_ble_driver(&props) else {
                continue;
            };
            if driver.id() != target.driver
                || (!seen.contains(&p.id()) && !p.is_connected().await.unwrap_or(false))
            {
                continue;
            }
            // With a USB serial, exclude known conflicting BLE serials before offering a choice.
            if target.identity.is_some() {
                let Ok(already_connected) = p.is_connected().await else {
                    continue;
                };
                let identity = timeout(Duration::from_secs(8), async {
                    if !already_connected {
                        p.connect()
                            .await
                            .map_err(|error| TransportError::Ble(error.to_string()))?;
                    }
                    p.discover_services()
                        .await
                        .map_err(|error| TransportError::Ble(error.to_string()))?;
                    Self::read_identity(&p, driver.id()).await
                })
                .await;
                if !already_connected {
                    let _ = timeout(Duration::from_secs(2), p.disconnect()).await;
                }
                let Ok(Ok(identity)) = identity else { continue };
                if target.match_unit(driver.id(), identity.as_ref()).is_none() {
                    continue;
                }
            }
            let candidate = BleCandidate {
                id: p.id().to_string(),
                name: props
                    .local_name
                    .unwrap_or_else(|| driver.model_name().into()),
            };
            devices.insert(candidate.id.clone(), (p, driver));
            candidates.push(candidate);
        }
        candidates.sort_by(|a, b| a.id.cmp(&b.id));
        let connection = if connect {
            if let Some(selected) = CompanionTarget::select(&candidates, pinned) {
                let (p, driver) = devices
                    .remove(&selected.id)
                    .expect("candidate came from scan");
                Some(Self::open(p, driver, selected.name.clone(), Some(target)).await?)
            } else {
                None
            }
        } else {
            None
        };
        Ok(CompanionScan {
            candidates,
            connection,
        })
    }

    async fn read_identity(
        peripheral: &Peripheral,
        driver: &'static str,
    ) -> Result<Option<DeviceIdentity>, TransportError> {
        let dis = btleplug::api::bleuuid::uuid_from_u16(0x180a);
        let serial = btleplug::api::bleuuid::uuid_from_u16(0x2a25);
        let chars = peripheral.characteristics();
        let Some(ch) = chars.iter().find(|c| {
            c.service_uuid == dis && c.uuid == serial && c.properties.contains(CharPropFlags::READ)
        }) else {
            return Ok(None);
        };
        let bytes = timeout(Duration::from_secs(1), peripheral.read(ch))
            .await
            .map_err(|_| TransportError::Ble("Reading the BLE serial timed out".into()))?
            .map_err(|error| TransportError::Ble(error.to_string()))?;
        Ok(std::str::from_utf8(&bytes)
            .ok()
            .and_then(|serial| DeviceIdentity::from_serial(driver, serial)))
    }

    async fn open(
        peripheral: Peripheral,
        driver: &'static dyn DeviceDriver,
        name: String,
        expected: Option<&CompanionTarget>,
    ) -> Result<Self, TransportError> {
        let candidate = BleCandidate {
            id: peripheral.id().to_string(),
            name,
        };
        // Fail fast before touching GATT if the matched driver's BLE protocol is unimplemented.
        if let Some(protocol) = driver.ble_protocol() {
            let caps = driver.capabilities(TransportKind::Ble);
            ble_full_state_plan(protocol, &caps)?;
        } else {
            return Err(TransportError::UnsupportedOnTransport(TransportKind::Ble));
        }

        let was_connected = peripheral
            .is_connected()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;
        let result = timeout(Duration::from_secs(10), async {
            if !was_connected {
                peripheral
                    .connect()
                    .await
                    .map_err(|e| TransportError::Ble(e.to_string()))?;
            }
            peripheral
                .discover_services()
                .await
                .map_err(|e| TransportError::Ble(e.to_string()))?;
            Self::open_services(peripheral.clone(), driver, candidate, expected).await
        })
        .await
        .unwrap_or_else(|_| Err(TransportError::Ble("Opening BLE services timed out".into())));
        if result.is_err() && !was_connected {
            let _ = timeout(Duration::from_secs(2), peripheral.disconnect()).await;
        }
        result
    }

    async fn open_services(
        peripheral: Peripheral,
        driver: &'static dyn DeviceDriver,
        candidate: BleCandidate,
        expected: Option<&CompanionTarget>,
    ) -> Result<Self, TransportError> {
        let cmd_uuid = Uuid::parse_str(GAIA_BLE_COMMAND_UUID).unwrap();
        let rsp_uuid = Uuid::parse_str(GAIA_BLE_RESPONSE_UUID).unwrap();
        let bat_uuid = Uuid::parse_str(BATTERY_LEVEL_CHAR_UUID).unwrap();

        let chars = peripheral.characteristics();
        let identity = match Self::read_identity(&peripheral, driver.id()).await {
            Err(error) if expected.is_some_and(|target| target.identity.is_some()) => {
                return Err(error)
            }
            result => result.unwrap_or_default(),
        };
        if expected
            .is_some_and(|target| target.match_unit(driver.id(), identity.as_ref()).is_none())
        {
            return Err(TransportError::NotFound("Matching BLE companion"));
        }
        let cmd_char = chars
            .iter()
            .find(|c| c.uuid == cmd_uuid)
            .cloned()
            .ok_or_else(|| {
                TransportError::Ble("GAIA Command characteristic 1101 missing".into())
            })?;
        let rsp_char = chars
            .iter()
            .find(|c| c.uuid == rsp_uuid)
            .cloned()
            .ok_or_else(|| {
                TransportError::Ble("GAIA Response characteristic 1102 missing".into())
            })?;
        let bat_char = chars.iter().find(|c| c.uuid == bat_uuid).cloned();

        peripheral
            .subscribe(&rsp_char)
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let mut bat_notify_uuid = None;
        if let Some(ref ch) = bat_char {
            if ch.properties.contains(CharPropFlags::NOTIFY)
                && peripheral.subscribe(ch).await.is_ok()
            {
                bat_notify_uuid = Some(ch.uuid);
            }
        }

        let mut notif_stream = peripheral
            .notifications()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let (rx_tx, _) = broadcast::channel::<Vec<u8>>(64);
        let (battery_tx, _) = broadcast::channel::<u8>(16);
        let (disconnect_tx, disconnect_rx) = watch::channel(false);

        let rx_tx_clone = rx_tx.clone();
        let battery_tx_clone = battery_tx.clone();
        let rsp_uuid_copy = rsp_char.uuid;

        let notif_task = tokio::spawn(async move {
            while let Some(notif) = notif_stream.next().await {
                if notif.uuid == rsp_uuid_copy {
                    protocol_tracer().record(
                        TransportKind::Ble,
                        dacpilot_protocol::TraceDirection::Rx,
                        "BLE GATT 1102 NOTIFY",
                        &notif.value,
                    );
                    let _ = rx_tx_clone.send(notif.value);
                } else if Some(notif.uuid) == bat_notify_uuid {
                    protocol_tracer().record(
                        TransportKind::Ble,
                        dacpilot_protocol::TraceDirection::Rx,
                        "BLE BAT 2A19 NOTIFY",
                        &notif.value,
                    );
                    if let Some(&pct) = notif.value.first() {
                        let _ = battery_tx_clone.send(pct.min(100));
                    }
                }
            }
            let _ = disconnect_tx.send(true);
        });

        let link = BtleplugRawLink {
            peripheral,
            cmd_char,
            rsp_char,
            bat_char,
            rx_tx,
            battery_tx,
            disconnect_rx,
            notif_task,
        };
        let mut transport = Self::from_raw_link(driver, Box::new(link), true);
        transport.identity = identity;
        transport.candidate = Some(candidate);
        Ok(transport)
    }

    pub fn subscribe_battery(&self) -> broadcast::Receiver<u8> {
        self.link.subscribe_battery()
    }

    pub fn subscribe_disconnect(&self) -> watch::Receiver<bool> {
        self.link.subscribe_disconnect()
    }

    pub async fn is_connected(&self) -> bool {
        self.link.is_connected().await
    }

    pub async fn disconnect(&self) -> Result<(), TransportError> {
        self.link.disconnect().await
    }

    pub async fn read_standard_battery(&self) -> Option<u8> {
        self.link.read_standard_battery().await
    }

    /// Unified GATT write + response-matching engine for all BLE protocol families
    /// (`BT_GAIA_V3_4` single & multi-frame, `BT_GAIA_V3_1`, `BT_GAIA_LEGACY`).
    async fn exchange_step(
        &self,
        step: &BleExchangeStep,
    ) -> Result<Vec<DecodedBleFrame>, TransportError> {
        let _guard = self.io_lock.lock().await;
        let mut rx = self.link.subscribe_rx();
        protocol_tracer().record(
            TransportKind::Ble,
            dacpilot_protocol::TraceDirection::Tx,
            step.trace_label.clone(),
            &step.wire_tx,
        );
        let timeout_code = match step.match_key {
            BleMatchKey::V3_4(id) => id,
            BleMatchKey::V3_1(id) => id as u32,
            BleMatchKey::Legacy(id) => id as u32,
        };
        let write_timeout = Duration::from_millis(step.timeout_ms.max(1500));
        timeout(write_timeout, self.link.write(step.wire_tx.clone()))
            .await
            .map_err(|_| TransportError::Timeout(timeout_code))??;

        if let Some(idle_gap_ms) = step.idle_gap_ms {
            let mut frames = Vec::new();
            let mut wait_dur = Duration::from_millis(step.timeout_ms);
            let idle_dur = Duration::from_millis(idle_gap_ms);

            while frames.len() < step.max_frames {
                match timeout(wait_dur, rx.recv()).await {
                    Ok(Ok(raw)) => match ble_match_response(step.match_key, &raw) {
                        BleFrameMatch::Matched(frame) => {
                            frames.push(frame);
                            wait_dur = idle_dur;
                        }
                        BleFrameMatch::DeviceError(msg) => return Err(TransportError::Ble(msg)),
                        BleFrameMatch::Ignore => {}
                    },
                    Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                    Ok(Err(broadcast::error::RecvError::Closed)) => {
                        return Err(TransportError::Ble("BLE notification stream closed".into()));
                    }
                    Err(_) => break,
                }
            }
            if frames.is_empty() {
                Err(TransportError::Timeout(timeout_code))
            } else {
                Ok(frames)
            }
        } else {
            let fut = async {
                loop {
                    match rx.recv().await {
                        Ok(raw) => match ble_match_response(step.match_key, &raw) {
                            BleFrameMatch::Matched(frame) => return Ok(vec![frame]),
                            BleFrameMatch::DeviceError(msg) => {
                                return Err(TransportError::Ble(msg))
                            }
                            BleFrameMatch::Ignore => {}
                        },
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => {
                            return Err(TransportError::Ble(
                                "BLE notification stream closed".into(),
                            ));
                        }
                    }
                }
            };
            timeout(Duration::from_millis(step.timeout_ms), fut)
                .await
                .map_err(|_| TransportError::Timeout(timeout_code))?
        }
    }

    /// Low-level V3.4 single-frame diagnostic helper (used by `dacpilot inspect-ble`).
    pub async fn request(
        &self,
        cmd_id: u32,
        payload: &[u8],
    ) -> Result<FiioGaiaFrame, TransportError> {
        let step = BleExchangeStep {
            wire_tx: encode_ble_request(cmd_id, payload),
            match_key: BleMatchKey::V3_4(cmd_id),
            trace_label: format!("GAIA_V3_4 0x{cmd_id:06x}"),
            timeout_ms: 1500,
            idle_gap_ms: None,
            max_frames: 1,
            pacing_ms: 0,
        };
        let mut frames = self.exchange_step(&step).await?;
        match frames.pop() {
            Some(DecodedBleFrame::V3_4(frame)) => Ok(frame),
            _ => Err(TransportError::Timeout(cmd_id)),
        }
    }

    /// Low-level V3.4 multi-frame diagnostic helper (used by `dacpilot inspect-ble`).
    pub async fn request_multi(
        &self,
        cmd_id: u32,
        payload: &[u8],
        first_timeout: Duration,
        idle_gap: Duration,
        max_frames: usize,
    ) -> Result<Vec<FiioGaiaFrame>, TransportError> {
        let step = BleExchangeStep {
            wire_tx: encode_ble_request(cmd_id, payload),
            match_key: BleMatchKey::V3_4(cmd_id),
            trace_label: format!("GAIA_V3_4 0x{cmd_id:06x}"),
            timeout_ms: first_timeout.as_millis() as u64,
            idle_gap_ms: Some(idle_gap.as_millis() as u64),
            max_frames,
            pacing_ms: 0,
        };
        let frames = self.exchange_step(&step).await?;
        Ok(frames
            .into_iter()
            .filter_map(|f| match f {
                DecodedBleFrame::V3_4(inner) => Some(inner),
                _ => None,
            })
            .collect())
    }

    /// Query full read-only state from the connected BLE DAC according to its `DeviceDriver`
    /// protocol family and `DeviceCapabilities`.
    pub async fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        let protocol = self.protocol()?;
        let caps = self.capabilities();
        let plan = ble_full_state_plan(protocol, &caps)?;

        let mut st = DeviceState {
            connected: true,
            stale: false,
            driver_id: Some(self.driver.id().into()),
            capabilities: Some(caps.clone()),
            transport: Some(TransportKind::Ble),
            model: self.driver.model_name().into(),
            ..Default::default()
        };

        for step in &plan {
            if let Ok(frames) = self.exchange_step(step).await {
                apply_ble_response(step.match_key, &frames, &mut st);
            }
            self.pace(step.pacing_ms).await;
        }

        if caps.has_battery && st.battery_percent.is_none() {
            st.battery_percent = self.read_standard_battery().await;
        }
        st.sync_derived();
        Ok(st)
    }

    /// Read all PEQ bands for the currently active Bluetooth EQ preset.
    pub async fn read_peq_bands(&self) -> Result<Vec<PeqBand>, TransportError> {
        let count = self.capabilities().peq_bands.max(1);
        let frames = self
            .request_multi(
                cmd::GET_EQ_BAND,
                &[0, count],
                Duration::from_millis(800),
                Duration::from_millis(150),
                (count as usize) + 2,
            )
            .await?;
        let mut bands: Vec<PeqBand> = frames
            .iter()
            .filter_map(|f| decode_ble_peq_band(&f.payload).ok())
            .collect();
        bands.sort_by_key(|b| b.index);
        bands.dedup_by_key(|b| b.index);
        Ok(bands)
    }

    /// Lightweight live telemetry poll, strictly gated on `DeviceCapabilities`.
    pub async fn read_live_telemetry(
        &self,
        st: &mut DeviceState,
        include_settings: bool,
    ) -> Result<(), TransportError> {
        if !self.is_connected().await {
            return Err(TransportError::Ble("BLE peripheral disconnected".into()));
        }
        let protocol = self.protocol()?;
        let caps = self.capabilities();
        let plan = ble_live_telemetry_plan(protocol, &caps, include_settings)?;

        let mut ok_count = 0usize;
        for step in &plan {
            if !self.is_connected().await {
                return Err(TransportError::Ble("BLE peripheral disconnected".into()));
            }
            match self.exchange_step(step).await {
                Ok(frames) => {
                    ok_count += 1;
                    apply_ble_response(step.match_key, &frames, st);
                }
                Err(TransportError::Ble(msg)) => return Err(TransportError::Ble(msg)),
                Err(_) => {}
            }
            self.pace(step.pacing_ms).await;
        }

        if ok_count == 0 {
            return Err(TransportError::Ble(
                "BLE telemetry poll got no responses".into(),
            ));
        }

        if caps.has_battery && st.battery_percent.is_none() {
            st.battery_percent = self.read_standard_battery().await;
        }
        st.connected = true;
        st.stale = false;
        st.sync_derived();
        Ok(())
    }

    /// Execute any reversible `DeviceCommand` over BLE, applying protocol + capability guards
    /// and running any post-write PEQ synchronization required by the protocol.
    pub async fn execute(&self, command: &DeviceCommand) -> Result<CommandOutcome, TransportError> {
        let protocol = self.protocol()?;
        let caps = self.capabilities();
        let plan = ble_encode_command(protocol, &caps, command.clone())?;

        for step in &plan.steps {
            let _ = self.exchange_step(step).await?;
            self.pace(step.pacing_ms).await;
        }

        let synced_peq = match plan.post_sync {
            PostWriteSync::None => None,
            PostWriteSync::ReloadPeq { delay_ms } => {
                self.pace(delay_ms).await;
                let reload_steps = ble_reload_peq_plan(protocol, &caps);
                if reload_steps.is_empty() {
                    None
                } else {
                    let mut tmp = DeviceState::default();
                    for step in &reload_steps {
                        if let Ok(frames) = self.exchange_step(step).await {
                            apply_ble_response(step.match_key, &frames, &mut tmp);
                        }
                        self.pace(step.pacing_ms).await;
                    }
                    Some(SyncedPeq {
                        eq_enabled: None,
                        eq_preset: None,
                        master_gain_db: tmp.master_gain_db,
                        peq_bands: if tmp.peq_bands.is_empty() {
                            None
                        } else {
                            Some(tmp.peq_bands)
                        },
                    })
                }
            }
        };

        Ok(CommandOutcome {
            normalized: plan.normalized,
            synced_peq,
        })
    }

    /// Execute a confirmed destructive `DangerAction` without waiting for a reply that may
    /// never arrive if the device powers off immediately.
    pub async fn execute_danger(&self, action: DangerAction) -> Result<(), TransportError> {
        let protocol = self.protocol()?;
        let caps = self.capabilities();
        let pkt = ble_encode_danger_action(protocol, &caps, action)?;
        let _guard = self.io_lock.lock().await;
        protocol_tracer().record(
            TransportKind::Ble,
            dacpilot_protocol::TraceDirection::Tx,
            format!("GAIA_V3_4 DANGER {}", action.name()),
            &pkt,
        );
        self.link.write(pkt).await
    }

    pub fn format_gaia_v3_cmd_hex(cmd_id: u32, payload: &[u8]) -> String {
        format_gaia_v3_cmd_hex(cmd_id, payload)
    }
}

#[allow(dead_code)]
fn _assert_protocol_error_maps(_e: ProtocolError) -> TransportError {
    _e.into()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex as StdMutex};

    use dacpilot_protocol::device::{BluetoothCodec, GainLevel, PeqFilterType};
    use dacpilot_protocol::driver::DriverRegistry;
    use dacpilot_protocol::fiio_gaia_legacy::cmd_legacy;
    use dacpilot_protocol::fiio_gaia_v3::{cmd, FIIO_RSP_PREFIX};
    use dacpilot_protocol::fiio_gaia_v3_1::cmd_v3_1;

    use super::*;

    type Responder = Box<dyn Fn(&[u8]) -> Vec<Vec<u8>> + Send + Sync>;

    struct FakeBleRawLink {
        tx_log: Arc<StdMutex<Vec<Vec<u8>>>>,
        responder: Responder,
        rx_tx: broadcast::Sender<Vec<u8>>,
        battery_tx: broadcast::Sender<u8>,
        disconnect_tx: watch::Sender<bool>,
        disconnect_rx: watch::Receiver<bool>,
        standard_battery: Option<u8>,
        connected: Arc<std::sync::atomic::AtomicBool>,
    }

    impl FakeBleRawLink {
        fn new(
            responder: impl Fn(&[u8]) -> Vec<Vec<u8>> + Send + Sync + 'static,
            standard_battery: Option<u8>,
        ) -> (Self, Arc<StdMutex<Vec<Vec<u8>>>>) {
            let tx_log = Arc::new(StdMutex::new(Vec::new()));
            let (rx_tx, _) = broadcast::channel(64);
            let (battery_tx, _) = broadcast::channel(16);
            let (disconnect_tx, disconnect_rx) = watch::channel(false);
            let link = Self {
                tx_log: Arc::clone(&tx_log),
                responder: Box::new(responder),
                rx_tx,
                battery_tx,
                disconnect_tx,
                disconnect_rx,
                standard_battery,
                connected: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            };
            (link, tx_log)
        }
    }

    impl BleRawLink for FakeBleRawLink {
        fn write(&self, data: Vec<u8>) -> BoxFuture<'_, Result<(), TransportError>> {
            self.tx_log.lock().unwrap().push(data.clone());
            let replies = (self.responder)(&data);
            let rx_tx = self.rx_tx.clone();
            Box::pin(async move {
                for r in replies {
                    let _ = rx_tx.send(r);
                }
                Ok(())
            })
        }

        fn subscribe_rx(&self) -> broadcast::Receiver<Vec<u8>> {
            self.rx_tx.subscribe()
        }

        fn subscribe_battery(&self) -> broadcast::Receiver<u8> {
            self.battery_tx.subscribe()
        }

        fn subscribe_disconnect(&self) -> watch::Receiver<bool> {
            self.disconnect_rx.clone()
        }

        fn read_standard_battery(&self) -> BoxFuture<'_, Option<u8>> {
            let bat = self.standard_battery;
            Box::pin(async move { bat })
        }

        fn is_connected(&self) -> BoxFuture<'_, bool> {
            let ok = self.connected.load(std::sync::atomic::Ordering::Relaxed)
                && !*self.disconnect_rx.borrow();
            Box::pin(async move { ok })
        }

        fn disconnect(&self) -> BoxFuture<'_, Result<(), TransportError>> {
            self.connected
                .store(false, std::sync::atomic::Ordering::Relaxed);
            let _ = self.disconnect_tx.send(true);
            Box::pin(async { Ok(()) })
        }
    }

    fn v3_4_rsp(cmd_id: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + payload.len());
        out.extend_from_slice(&FIIO_RSP_PREFIX);
        out.push(((cmd_id >> 16) & 0xFF) as u8);
        out.push(((cmd_id >> 8) & 0xFF) as u8);
        out.push((cmd_id & 0xFF) as u8);
        out.extend_from_slice(payload);
        out
    }

    #[tokio::test]
    async fn btr17_full_state_reassembles_multiframe_name_and_peq_bands() {
        let driver = DriverRegistry::global().by_id("fiio-btr17").unwrap();
        let (link, _) = FakeBleRawLink::new(
            |tx| {
                if tx.len() < 6 {
                    return vec![];
                }
                let cmd_id = ((tx[3] as u32) << 16) | ((tx[4] as u32) << 8) | (tx[5] as u32);
                match cmd_id {
                    cmd::GET_VERSION => vec![v3_4_rsp(cmd_id, &[1, 28])],
                    cmd::GET_BATTERY => vec![v3_4_rsp(cmd_id, &[82])],
                    cmd::GET_ACTIVE_CODEC => vec![v3_4_rsp(cmd_id, &[7])], // LDAC
                    cmd::GET_VOLUME => vec![v3_4_rsp(cmd_id, &[44])],
                    cmd::GET_GAIN => vec![v3_4_rsp(cmd_id, &[1])],
                    cmd::GET_BRIGHTNESS => vec![v3_4_rsp(cmd_id, &[4])], // 0-based -> level 5
                    cmd::GET_SCREEN_TIMEOUT => vec![v3_4_rsp(cmd_id, &[2])], // 0-based -> 15s
                    cmd::GET_EQ_MASTER_GAIN => vec![v3_4_rsp(cmd_id, &(-25i16).to_be_bytes())],
                    cmd::GET_DEVICE_NAME => vec![
                        v3_4_rsp(
                            cmd_id,
                            &[0xff, 0x0a, b'F', b'I', b'I', b'O', b' ', b'B', b'T', b'R'],
                        ),
                        v3_4_rsp(cmd_id, &[b'1', b'7', 0xff]),
                    ],
                    cmd::GET_EQ_BAND => vec![
                        v3_4_rsp(cmd_id, &[0, 0, 0x00, 0x14, 0x00, 0x64, 0x00, 0x64, 0x00]),
                        v3_4_rsp(cmd_id, &[1, 1, 0xff, 0xec, 0x03, 0xe8, 0x00, 0x8d, 0x02]),
                    ],
                    _ => vec![v3_4_rsp(cmd_id, &[0])],
                }
            },
            None,
        );

        let ble = BleBtr17Transport::from_raw_link(driver, Box::new(link), false);
        let st = ble.read_full_state().await.unwrap();
        assert_eq!(st.firmware_version.as_deref(), Some("1.28"));
        assert_eq!(st.battery_percent, Some(82));
        assert_eq!(st.active_codec, Some(BluetoothCodec::Ldac));
        assert_eq!(st.volume, Some(44));
        assert_eq!(st.gain, Some(GainLevel::High));
        assert_eq!(st.brightness, Some(5));
        assert_eq!(st.screen_timeout_sec, Some(15));
        assert_eq!(st.device_name.as_deref(), Some("FIIO BTR17"));
        assert_eq!(st.master_gain_db, Some(-2.5));
        assert_eq!(st.peq_bands.len(), 2);
        assert_eq!(st.peq_bands[0].freq_hz, 100);
        assert_eq!(st.peq_bands[0].gain_db, 2.0);
        assert_eq!(st.peq_bands[1].filter_type, PeqFilterType::Hsc);
    }

    #[tokio::test]
    async fn set_eq_preset_reloads_peq_bands_and_master_gain_in_transport() {
        let driver = DriverRegistry::global().by_id("fiio-btr17").unwrap();
        let (link, tx_log) = FakeBleRawLink::new(
            |tx| {
                let cmd_id = ((tx[3] as u32) << 16) | ((tx[4] as u32) << 8) | (tx[5] as u32);
                match cmd_id {
                    cmd::SET_EQ_PRESET => vec![v3_4_rsp(cmd_id, &[160])],
                    cmd::GET_EQ_MASTER_GAIN => vec![v3_4_rsp(cmd_id, &(-30i16).to_be_bytes())],
                    cmd::GET_EQ_BAND => vec![v3_4_rsp(
                        cmd_id,
                        &[0, 0, 0x00, 0x1e, 0x00, 0x3c, 0x00, 0x47, 0x01],
                    )],
                    _ => vec![],
                }
            },
            None,
        );
        let ble = BleBtr17Transport::from_raw_link(driver, Box::new(link), false);
        let outcome = ble
            .execute(&DeviceCommand::SetEqPreset { id: 160 })
            .await
            .unwrap();

        let mut st = DeviceState {
            transport: Some(TransportKind::Ble),
            ..Default::default()
        };
        outcome.apply_to(&mut st);

        assert_eq!(st.eq_preset, Some(160));
        assert_eq!(st.master_gain_db, Some(-3.0));
        assert_eq!(st.peq_bands.len(), 1);
        assert_eq!(st.peq_bands[0].gain_db, 3.0);
        assert_eq!(tx_log.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn v3_1_and_legacy_reject_unsupported_commands_without_sending_bytes() {
        let btr15 = DriverRegistry::global().by_id("fiio-btr15").unwrap();
        let (link, tx_log) = FakeBleRawLink::new(|_| vec![], None);
        let ble = BleBtr17Transport::from_raw_link(btr15, Box::new(link), false);

        let err = ble
            .execute(&DeviceCommand::SetLockscreenButtons { enabled: true })
            .await
            .unwrap_err();
        assert!(matches!(err, TransportError::Protocol(_)));
        assert!(
            tx_log.lock().unwrap().is_empty(),
            "no bytes should be written for unsupported commands"
        );

        // V3.1 supported setter emits 1-byte cmdId frame (00 1D CC 15 01)
        let (link2, tx_log2) = FakeBleRawLink::new(
            |tx| {
                if tx.len() >= 4 && tx[3] == cmd_v3_1::SET_GAIN {
                    vec![vec![0x00, 0x1d, 0xcd, cmd_v3_1::SET_GAIN, 0x01]]
                } else {
                    vec![]
                }
            },
            None,
        );
        let ble2 = BleBtr17Transport::from_raw_link(btr15, Box::new(link2), false);
        ble2.execute(&DeviceCommand::SetGain {
            gain: GainLevel::High,
        })
        .await
        .unwrap();
        assert_eq!(
            tx_log2.lock().unwrap()[0],
            vec![0x00, 0x1d, 0xcc, 0x15, 0x01]
        );

        // Legacy GAIA ACK error surfaces cleanly
        let btr5 = DriverRegistry::global().by_id("fiio-btr5").unwrap();
        let (link3, _) = FakeBleRawLink::new(
            |_| vec![vec![0x00, 0x0a, 0x84, 0x06, 0x01]], // status 0x01 error
            None,
        );
        let ble3 = BleBtr17Transport::from_raw_link(btr5, Box::new(link3), false);
        let legacy_err = ble3
            .execute(&DeviceCommand::SetGain {
                gain: GainLevel::High,
            })
            .await
            .unwrap_err();
        assert!(matches!(legacy_err, TransportError::Ble(ref m) if m.contains("0x01")));
        let _ = cmd_legacy::SET_GAIN;
    }

    #[tokio::test]
    async fn qudelix_ble_fails_fast_without_sending_bytes() {
        let q5k = DriverRegistry::global().by_id("qudelix-5k").unwrap();
        let (link, tx_log) = FakeBleRawLink::new(|_| vec![], None);
        let ble = BleBtr17Transport::from_raw_link(q5k, Box::new(link), false);
        let err = ble.read_full_state().await.unwrap_err();
        assert!(matches!(
            err,
            TransportError::Protocol(ProtocolError::UnsupportedProtocol(ProtocolFamily::Qudelix))
        ));
        assert!(tx_log.lock().unwrap().is_empty());
    }
}
