use std::time::Duration;

use btleplug::api::{
    Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, PeripheralProperties,
    ScanFilter, WriteType,
};
use btleplug::platform::{Manager, Peripheral};
use dacpilot_protocol::device::*;
use dacpilot_protocol::driver::{DeviceCapabilities, DeviceDriver, DriverRegistry, ProtocolFamily};
use dacpilot_protocol::fiio_gaia_legacy::{self, cmd_legacy};
use dacpilot_protocol::fiio_gaia_v3::{
    self, cmd, decode_ble_peq_band, decode_ble_response, decode_device_name_frames, decode_field,
    encode_ble_peq_band, encode_ble_request, encode_channel_balance, encode_device_name,
    encode_distortion_comp, encode_master_gain_db, DecodedField, FiioGaiaFrame,
    BATTERY_LEVEL_CHAR_UUID, GAIA_BLE_COMMAND_UUID, GAIA_BLE_RESPONSE_UUID,
};
use dacpilot_protocol::fiio_gaia_v3_1::{self, cmd_v3_1};
use futures::StreamExt;
use tokio::sync::{broadcast, watch, Mutex};
use tokio::time::timeout;
use uuid::Uuid;

use crate::trace::protocol_tracer;
use crate::TransportError;

pub struct BleBtr17Transport {
    driver: &'static dyn DeviceDriver,
    peripheral: Peripheral,
    cmd_char: Characteristic,
    rsp_char: Characteristic,
    bat_char: Option<Characteristic>,
    rx_tx: broadcast::Sender<Vec<u8>>,
    battery_tx: broadcast::Sender<u8>,
    disconnect_rx: watch::Receiver<bool>,
    io_lock: Mutex<()>,
    notif_task: tokio::task::JoinHandle<()>,
}

pub type BleTransport = BleBtr17Transport;

impl Drop for BleBtr17Transport {
    fn drop(&mut self) {
        self.notif_task.abort();
    }
}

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
    pub fn driver(&self) -> &'static dyn DeviceDriver {
        self.driver
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        self.driver.capabilities(TransportKind::Ble)
    }

    fn protocol(&self) -> ProtocolFamily {
        self.driver
            .ble_protocol()
            .unwrap_or(ProtocolFamily::FiioGaiaV3_4)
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

        // Check already-known peripherals before starting an active scan
        if let Ok(peripherals) = adapter.peripherals().await {
            for p in peripherals {
                if let Ok(Some(props)) = p.properties().await {
                    if match_ble_driver(&props).is_some()
                        && p.is_connected().await.unwrap_or(false)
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

    pub async fn connect(scan_timeout: Duration) -> Result<Self, TransportError> {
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

        tokio::time::sleep(Duration::from_millis(250)).await;
        adapter
            .start_scan(ScanFilter::default())
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let deadline = tokio::time::Instant::now() + scan_timeout;
        let mut found: Option<(Peripheral, &'static dyn DeviceDriver)> = None;

        while tokio::time::Instant::now() < deadline {
            let peripherals = adapter
                .peripherals()
                .await
                .map_err(|e| TransportError::Ble(e.to_string()))?;

            for p in peripherals {
                if let Ok(Some(props)) = p.properties().await {
                    if let Some(driver) = match_ble_driver(&props) {
                        found = Some((p, driver));
                        break;
                    }
                }
            }
            if found.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        let _ = adapter.stop_scan().await;
        let (peripheral, driver) = found.ok_or(TransportError::NotFound("Supported BLE DAC"))?;

        if !peripheral
            .is_connected()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?
        {
            peripheral
                .connect()
                .await
                .map_err(|e| TransportError::Ble(e.to_string()))?;
        }

        peripheral
            .discover_services()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let cmd_uuid = Uuid::parse_str(GAIA_BLE_COMMAND_UUID).unwrap();
        let rsp_uuid = Uuid::parse_str(GAIA_BLE_RESPONSE_UUID).unwrap();
        let bat_uuid = Uuid::parse_str(BATTERY_LEVEL_CHAR_UUID).unwrap();

        let chars = peripheral.characteristics();
        let cmd_char = chars
            .iter()
            .find(|c| c.uuid == cmd_uuid)
            .cloned()
            .ok_or_else(|| TransportError::Ble("GAIA Command characteristic 1101 missing".into()))?;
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

        // Subscribe to standard BLE Battery Service (0x180F / 0x2A19) for instant battery pushes.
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

        Ok(Self {
            driver,
            peripheral,
            cmd_char,
            rsp_char,
            bat_char,
            rx_tx,
            battery_tx,
            disconnect_rx,
            io_lock: Mutex::new(()),
            notif_task,
        })
    }

    /// Receive real-time battery percentage pushes from BLE Battery Service (`0x180F / 0x2A19`).
    pub fn subscribe_battery(&self) -> broadcast::Receiver<u8> {
        self.battery_tx.subscribe()
    }

    /// Receive notification when the BLE notification stream closes (peripheral disconnected).
    pub fn subscribe_disconnect(&self) -> watch::Receiver<bool> {
        self.disconnect_rx.clone()
    }

    pub async fn is_connected(&self) -> bool {
        if *self.disconnect_rx.borrow() {
            return false;
        }
        self.peripheral.is_connected().await.unwrap_or(false)
    }

    pub async fn disconnect(&self) -> Result<(), TransportError> {
        let _ = self.peripheral.unsubscribe(&self.rsp_char).await;
        if let Some(ref ch) = self.bat_char {
            let _ = self.peripheral.unsubscribe(ch).await;
        }
        self.notif_task.abort();
        self.peripheral
            .disconnect()
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))
    }

    pub async fn request(
        &self,
        cmd_id: u32,
        payload: &[u8],
    ) -> Result<FiioGaiaFrame, TransportError> {
        let _guard = self.io_lock.lock().await;
        let mut rx = self.rx_tx.subscribe();
        let pkt = encode_ble_request(cmd_id, payload);
        protocol_tracer().record(
            TransportKind::Ble,
            dacpilot_protocol::TraceDirection::Tx,
            format!("GAIA_V3_4 0x{cmd_id:06x}"),
            &pkt,
        );

        self.peripheral
            .write(&self.cmd_char, &pkt, WriteType::WithResponse)
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let fut = async {
            loop {
                match rx.recv().await {
                    Ok(raw) => {
                        if let Ok(frame) = decode_ble_response(&raw) {
                            if frame.cmd_id == cmd_id {
                                return Ok(frame);
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => {
                        return Err(TransportError::Ble("BLE notification stream closed".into()));
                    }
                }
            }
        };

        timeout(Duration::from_millis(1500), fut)
            .await
            .map_err(|_| TransportError::Timeout(cmd_id))?
    }

    /// Send a BLE GAIA v3 request and collect all matching response frames arriving within `collect_window`.
    /// Used for multi-frame / batch GET responses (`GET_DEVICE_NAME`, `GET_EQ_BAND`, `GET_EQ_NAME`).
    pub async fn request_multi(
        &self,
        cmd_id: u32,
        payload: &[u8],
        first_timeout: Duration,
        idle_gap: Duration,
        max_frames: usize,
    ) -> Result<Vec<FiioGaiaFrame>, TransportError> {
        let _guard = self.io_lock.lock().await;
        let mut rx = self.rx_tx.subscribe();
        let pkt = encode_ble_request(cmd_id, payload);
        protocol_tracer().record(
            TransportKind::Ble,
            dacpilot_protocol::TraceDirection::Tx,
            format!("GAIA_V3_4 0x{cmd_id:06x}"),
            &pkt,
        );

        self.peripheral
            .write(&self.cmd_char, &pkt, WriteType::WithResponse)
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let mut frames = Vec::new();
        let mut wait_dur = first_timeout;

        while frames.len() < max_frames {
            match timeout(wait_dur, rx.recv()).await {
                Ok(Ok(raw)) => {
                    if let Ok(frame) = decode_ble_response(&raw) {
                        if frame.cmd_id == cmd_id {
                            frames.push(frame);
                            wait_dur = idle_gap;
                        }
                    }
                }
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(broadcast::error::RecvError::Closed)) => {
                    return Err(TransportError::Ble("BLE notification stream closed".into()));
                }
                Err(_) => break,
            }
        }

        if frames.is_empty() {
            Err(TransportError::Timeout(cmd_id))
        } else {
            Ok(frames)
        }
    }

    /// Send a `BT_GAIA_V3_1` (1-byte `cmdId`) request and wait for its matching response.
    pub async fn request_v3_1(
        &self,
        cmd_id: u8,
        payload: &[u8],
    ) -> Result<fiio_gaia_v3_1::FiioGaiaV31Frame, TransportError> {
        let _guard = self.io_lock.lock().await;
        let mut rx = self.rx_tx.subscribe();
        let pkt = fiio_gaia_v3_1::encode_request(cmd_id, payload);
        protocol_tracer().record(
            TransportKind::Ble,
            dacpilot_protocol::TraceDirection::Tx,
            format!("GAIA_V3_1 0x{cmd_id:02x}"),
            &pkt,
        );

        self.peripheral
            .write(&self.cmd_char, &pkt, WriteType::WithResponse)
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let fut = async {
            loop {
                match rx.recv().await {
                    Ok(raw) => {
                        if let Ok(frame) = fiio_gaia_v3_1::decode_response(&raw) {
                            if frame.cmd_id == cmd_id {
                                return Ok(frame);
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => {
                        return Err(TransportError::Ble("BLE notification stream closed".into()));
                    }
                }
            }
        };

        timeout(Duration::from_millis(1200), fut)
            .await
            .map_err(|_| TransportError::Timeout(cmd_id as u32))?
    }

    /// Send a legacy GAIA v1/v2 (`Vendor 0x000A`, `0x04xx`) request and wait for ACK.
    pub async fn request_legacy(
        &self,
        cmd_id: u16,
        payload: &[u8],
    ) -> Result<fiio_gaia_legacy::FiioGaiaLegacyFrame, TransportError> {
        let _guard = self.io_lock.lock().await;
        let mut rx = self.rx_tx.subscribe();
        let pkt = fiio_gaia_legacy::encode_request(cmd_id, payload);
        protocol_tracer().record(
            TransportKind::Ble,
            dacpilot_protocol::TraceDirection::Tx,
            format!("GAIA_LEGACY 0x{cmd_id:04x}"),
            &pkt,
        );

        self.peripheral
            .write(&self.cmd_char, &pkt, WriteType::WithResponse)
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))?;

        let fut = async {
            loop {
                match rx.recv().await {
                    Ok(raw) => match fiio_gaia_legacy::decode_response(&raw) {
                        Ok(frame) if frame.cmd_id == cmd_id => return Ok(frame),
                        Err(fiio_gaia_legacy::GaiaLegacyError::StatusError(code)) => {
                            return Err(TransportError::Ble(format!(
                                "Legacy GAIA command 0x{cmd_id:04x} status 0x{code:02x}"
                            )));
                        }
                        _ => {}
                    },
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => {
                        return Err(TransportError::Ble("BLE notification stream closed".into()));
                    }
                }
            }
        };

        timeout(Duration::from_millis(1200), fut)
            .await
            .map_err(|_| TransportError::Timeout(cmd_id as u32))?
    }

    pub async fn read_standard_battery(&self) -> Option<u8> {
        let ch = self.bat_char.as_ref()?;
        self.peripheral
            .read(ch)
            .await
            .ok()
            .and_then(|v| v.first().copied())
    }

    /// Query full read-only state from the connected BLE DAC according to its `DeviceDriver`
    /// protocol family (`FiioGaiaV3_4`, `FiioGaiaV3_1`, or `FiioGaiaLegacy`).
    pub async fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        let caps = self.capabilities();
        let mut st = DeviceState {
            connected: true,
            stale: false,
            driver_id: Some(self.driver.id().into()),
            capabilities: Some(caps.clone()),
            transport: Some(TransportKind::Ble),
            model: self.driver.model_name().into(),
            ..Default::default()
        };

        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_4 => {
                let mut queries: Vec<u32> = vec![cmd::GET_VERSION];
                if caps.has_battery {
                    queries.push(cmd::GET_BATTERY);
                }
                if caps.has_bluetooth_codec {
                    queries.push(cmd::GET_ACTIVE_CODEC);
                }
                if caps.has_volume {
                    queries.push(cmd::GET_VOLUME);
                    if caps.volume_scales.len() > 1 {
                        queries.push(cmd::GET_VOLUME_STEPS);
                    }
                }
                if caps.has_call_tip_volume {
                    queries.push(cmd::GET_CALL_VOLUME);
                    queries.push(cmd::GET_TIP_VOLUME);
                }
                if caps.has_volume_limit {
                    queries.push(cmd::GET_VOLUME_LIMIT);
                }
                if caps.has_channel_balance {
                    queries.push(cmd::GET_CHANNEL_BALANCE);
                }
                if caps.has_gain {
                    queries.push(cmd::GET_GAIN);
                }
                if caps.has_dac_filter {
                    queries.push(cmd::GET_DAC_FILTER);
                }
                if caps.has_distortion_comp {
                    queries.push(cmd::GET_DISTORTION_COMP);
                }
                if caps.has_eq_switch {
                    queries.push(cmd::GET_EQ_SWITCH);
                    queries.push(cmd::GET_EQ_PRESET);
                }
                if caps.has_peq {
                    queries.push(cmd::GET_EQ_MASTER_GAIN);
                }
                if caps.has_display {
                    queries.push(cmd::GET_BRIGHTNESS);
                    queries.push(cmd::GET_SCREEN_TIMEOUT);
                    queries.push(cmd::GET_WAKE_SCREEN);
                }
                if caps.has_screen_rotation {
                    queries.push(cmd::GET_SCREEN_ROTATION);
                }
                if caps.has_charge_protection {
                    queries.push(cmd::GET_CHARGE_PROTECTION);
                }
                if caps.has_car_mode {
                    queries.push(cmd::GET_CAR_MODE);
                }
                if caps.has_uac_mode {
                    queries.push(cmd::GET_UAC_MODE);
                }
                if caps.has_bt_multipoint {
                    queries.push(cmd::GET_BT_MULTIPOINT);
                }
                if caps.has_idle_power_off {
                    queries.push(cmd::GET_IDLE_POWER_OFF);
                }
                if caps.has_button_mapping {
                    queries.extend_from_slice(&[
                        cmd::GET_LOCKSCREEN_BUTTONS,
                        cmd::GET_PREV_SINGLE,
                        cmd::GET_PREV_DOUBLE,
                        cmd::GET_NEXT_SINGLE,
                        cmd::GET_NEXT_DOUBLE,
                        cmd::GET_WHEEL_DOUBLE,
                    ]);
                }
                if caps.has_bt_codec_mask {
                    queries.push(cmd::GET_BT_CODECS_MASK);
                    queries.push(cmd::GET_BT_CODECS_SUPPORTED);
                }

                for q in queries {
                    if let Ok(frame) = self.request(q, &[]).await {
                        if let Ok(field) = decode_field(&frame) {
                            apply_decoded_field(&mut st, field);
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }

                if caps.has_device_rename {
                    if let Ok(name_frames) = self
                        .request_multi(
                            cmd::GET_DEVICE_NAME,
                            &[],
                            Duration::from_millis(600),
                            Duration::from_millis(120),
                            6,
                        )
                        .await
                    {
                        st.device_name = decode_device_name_frames(&name_frames);
                    }
                }

                if caps.has_peq {
                    if let Ok(bands) = self.read_peq_bands().await {
                        st.peq_bands = bands;
                    }
                }
            }
            ProtocolFamily::FiioGaiaV3_1 => {
                let queries = [
                    cmd_v3_1::GET_VERSION,
                    cmd_v3_1::GET_BATTERY,
                    cmd_v3_1::GET_ACTIVE_CODEC,
                    cmd_v3_1::GET_VOLUME,
                    cmd_v3_1::GET_VOLUME_STEPS,
                    cmd_v3_1::GET_GAIN,
                    cmd_v3_1::GET_DAC_FILTER,
                    cmd_v3_1::GET_EQ_SWITCH,
                    cmd_v3_1::GET_EQ_PRESET,
                    cmd_v3_1::GET_BRIGHTNESS,
                    cmd_v3_1::GET_SCREEN_TIMEOUT,
                    cmd_v3_1::GET_SCREEN_ROTATION,
                    cmd_v3_1::GET_CHARGE_PROTECTION,
                    cmd_v3_1::GET_CAR_MODE,
                    cmd_v3_1::GET_UAC_MODE,
                    cmd_v3_1::GET_BT_MULTIPOINT,
                ];
                for q in queries {
                    if let Ok(frame) = self.request_v3_1(q, &[]).await {
                        fiio_gaia_v3_1::apply_v3_1_frame(&mut st, &frame);
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
            ProtocolFamily::FiioGaiaLegacy => {
                let queries = [
                    cmd_legacy::GET_VERSION,
                    cmd_legacy::GET_BATTERY,
                    cmd_legacy::GET_ACTIVE_CODEC,
                    cmd_legacy::GET_VOLUME,
                    cmd_legacy::GET_GAIN,
                    cmd_legacy::GET_DAC_FILTER,
                    cmd_legacy::GET_EQ_PRESET,
                ];
                for q in queries {
                    if let Ok(frame) = self.request_legacy(q, &[]).await {
                        fiio_gaia_legacy::apply_legacy_frame(&mut st, &frame);
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            }
            _ => {}
        }

        if caps.has_battery && st.battery_percent.is_none() {
            st.battery_percent = self.read_standard_battery().await;
        }
        Ok(st)
    }

    /// Read all 10 PEQ bands for the currently active Bluetooth EQ preset (`GET_EQ_BAND [0, 10]`).
    pub async fn read_peq_bands(&self) -> Result<Vec<PeqBand>, TransportError> {
        let frames = self
            .request_multi(
                cmd::GET_EQ_BAND,
                &[0, 10],
                Duration::from_millis(800),
                Duration::from_millis(150),
                12,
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

    /// Read BLE PEQ master gain (`GET_EQ_MASTER_GAIN 0x030E01`).
    pub async fn read_master_gain_db(&self) -> Result<f32, TransportError> {
        let frame = self.request(cmd::GET_EQ_MASTER_GAIN, &[]).await?;
        if let Ok(DecodedField::EqMasterGainDb(db)) = decode_field(&frame) {
            Ok(db)
        } else {
            Err(TransportError::Ble("invalid master gain response".into()))
        }
    }

    /// Lightweight live telemetry poll: always refreshes core audio fields (codec, volume,
    /// gain, DAC filter, EQ switch/preset). When `include_settings` is true (e.g. main window
    /// is visible), also polls mutable display & system settings (brightness, screen timeout,
    /// rotation, volume steps/limit, charge protection, car mode, UAC mode, multipoint, idle off).
    /// Battery updates arrive asynchronously via BLE Battery Service `0x2A19` notifications.
    pub async fn read_live_telemetry(
        &self,
        st: &mut DeviceState,
        include_settings: bool,
    ) -> Result<(), TransportError> {
        if !self.is_connected().await {
            return Err(TransportError::Ble("BLE peripheral disconnected".into()));
        }

        const CORE_QUERIES: &[u32] = &[
            cmd::GET_ACTIVE_CODEC,
            cmd::GET_VOLUME,
            cmd::GET_GAIN,
            cmd::GET_DAC_FILTER,
            cmd::GET_EQ_SWITCH,
            cmd::GET_EQ_PRESET,
        ];

        const SETTINGS_QUERIES: &[u32] = &[
            cmd::GET_VOLUME_STEPS,
            cmd::GET_VOLUME_LIMIT,
            cmd::GET_BRIGHTNESS,
            cmd::GET_SCREEN_TIMEOUT,
            cmd::GET_SCREEN_ROTATION,
            cmd::GET_CHARGE_PROTECTION,
            cmd::GET_CAR_MODE,
            cmd::GET_UAC_MODE,
            cmd::GET_BT_MULTIPOINT,
            cmd::GET_IDLE_POWER_OFF,
        ];

        let mut ok_count = 0usize;
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_4 => {
                let query_iter = CORE_QUERIES.iter().chain(if include_settings {
                    SETTINGS_QUERIES.iter()
                } else {
                    [].iter()
                });

                for &q in query_iter {
                    match self.request(q, &[]).await {
                        Ok(frame) => {
                            ok_count += 1;
                            if let Ok(field) = decode_field(&frame) {
                                apply_decoded_field(st, field);
                            }
                        }
                        Err(TransportError::Ble(msg)) => {
                            return Err(TransportError::Ble(msg));
                        }
                        Err(_) => {}
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            }
            ProtocolFamily::FiioGaiaV3_1 => {
                let queries: &[u8] = if include_settings {
                    &[
                        cmd_v3_1::GET_ACTIVE_CODEC,
                        cmd_v3_1::GET_VOLUME,
                        cmd_v3_1::GET_GAIN,
                        cmd_v3_1::GET_DAC_FILTER,
                        cmd_v3_1::GET_EQ_SWITCH,
                        cmd_v3_1::GET_EQ_PRESET,
                        cmd_v3_1::GET_BRIGHTNESS,
                        cmd_v3_1::GET_SCREEN_TIMEOUT,
                    ]
                } else {
                    &[
                        cmd_v3_1::GET_ACTIVE_CODEC,
                        cmd_v3_1::GET_VOLUME,
                        cmd_v3_1::GET_GAIN,
                        cmd_v3_1::GET_DAC_FILTER,
                        cmd_v3_1::GET_EQ_SWITCH,
                        cmd_v3_1::GET_EQ_PRESET,
                    ]
                };
                for &q in queries {
                    match self.request_v3_1(q, &[]).await {
                        Ok(frame) => {
                            ok_count += 1;
                            fiio_gaia_v3_1::apply_v3_1_frame(st, &frame);
                        }
                        Err(TransportError::Ble(msg)) => return Err(TransportError::Ble(msg)),
                        Err(_) => {}
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            }
            ProtocolFamily::FiioGaiaLegacy => {
                for q in [
                    cmd_legacy::GET_ACTIVE_CODEC,
                    cmd_legacy::GET_VOLUME,
                    cmd_legacy::GET_GAIN,
                    cmd_legacy::GET_DAC_FILTER,
                    cmd_legacy::GET_EQ_PRESET,
                ] {
                    match self.request_legacy(q, &[]).await {
                        Ok(frame) => {
                            ok_count += 1;
                            fiio_gaia_legacy::apply_legacy_frame(st, &frame);
                        }
                        Err(TransportError::Ble(msg)) => return Err(TransportError::Ble(msg)),
                        Err(_) => {}
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
            _ => {}
        }

        if ok_count == 0 {
            return Err(TransportError::Ble(
                "BLE telemetry poll got no responses".into(),
            ));
        }

        if st.battery_percent.is_none() {
            st.battery_percent = self.read_standard_battery().await;
        }
        st.connected = true;
        st.stale = false;
        Ok(())
    }

    pub async fn set_u8(&self, set_cmd: u32, value: u8) -> Result<(), TransportError> {
        let _ = self.request(set_cmd, &[value]).await?;
        Ok(())
    }

    pub async fn set_volume(&self, vol: u8) -> Result<(), TransportError> {
        let v = vol.min(120);
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self.request_v3_1(cmd_v3_1::SET_VOLUME, &[v]).await?;
                Ok(())
            }
            ProtocolFamily::FiioGaiaLegacy => {
                let _ = self.request_legacy(cmd_legacy::SET_VOLUME, &[v]).await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_VOLUME, v).await,
        }
    }

    pub async fn set_gain(&self, gain: GainLevel) -> Result<(), TransportError> {
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_GAIN, &[gain as u8])
                    .await?;
                Ok(())
            }
            ProtocolFamily::FiioGaiaLegacy => {
                let _ = self
                    .request_legacy(cmd_legacy::SET_GAIN, &[gain as u8])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_GAIN, gain as u8).await,
        }
    }

    pub async fn set_dac_filter(&self, filter_id: u8) -> Result<(), TransportError> {
        let id = filter_id.min(7);
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self.request_v3_1(cmd_v3_1::SET_DAC_FILTER, &[id]).await?;
                Ok(())
            }
            ProtocolFamily::FiioGaiaLegacy => {
                let _ = self
                    .request_legacy(cmd_legacy::SET_DAC_FILTER, &[id])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_DAC_FILTER, id).await,
        }
    }

    pub async fn set_eq_enabled(&self, enabled: bool) -> Result<(), TransportError> {
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_EQ_SWITCH, &[u8::from(enabled)])
                    .await?;
                Ok(())
            }
            ProtocolFamily::FiioGaiaLegacy => {
                let target = if enabled { 0 } else { 240 };
                let _ = self
                    .request_legacy(cmd_legacy::SET_EQ_PRESET, &[target])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_EQ_SWITCH, u8::from(enabled)).await,
        }
    }

    pub async fn set_eq_preset(&self, preset_id: u8) -> Result<(), TransportError> {
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_EQ_PRESET, &[preset_id])
                    .await?;
                Ok(())
            }
            ProtocolFamily::FiioGaiaLegacy => {
                let _ = self
                    .request_legacy(cmd_legacy::SET_EQ_PRESET, &[preset_id])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_EQ_PRESET, preset_id).await,
        }
    }

    pub async fn set_brightness(&self, level: u8) -> Result<(), TransportError> {
        let idx = fiio_gaia_v3::encode_brightness(level);
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_BRIGHTNESS, &[idx])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_BRIGHTNESS, idx).await,
        }
    }

    pub async fn set_screen_timeout(&self, seconds: u8) -> Result<(), TransportError> {
        let step = fiio_gaia_v3::encode_screen_timeout_sec(seconds);
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_SCREEN_TIMEOUT, &[step])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_SCREEN_TIMEOUT, step).await,
        }
    }

    pub async fn set_screen_rotation(&self, rot: ScreenRotation) -> Result<(), TransportError> {
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_SCREEN_ROTATION, &[rot as u8])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_SCREEN_ROTATION, rot as u8).await,
        }
    }

    pub async fn set_charge_protection(&self, enabled: bool) -> Result<(), TransportError> {
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_CHARGE_PROTECTION, &[u8::from(enabled)])
                    .await?;
                Ok(())
            }
            _ => {
                self.set_u8(cmd::SET_CHARGE_PROTECTION, u8::from(enabled))
                    .await
            }
        }
    }

    pub async fn set_car_mode(&self, enabled: bool) -> Result<(), TransportError> {
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_CAR_MODE, &[u8::from(enabled)])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_CAR_MODE, u8::from(enabled)).await,
        }
    }

    pub async fn set_uac_mode(&self, mode: UacMode) -> Result<(), TransportError> {
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_UAC_MODE, &[mode as u8])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_UAC_MODE, mode as u8).await,
        }
    }

    pub async fn set_bt_multipoint(&self, enabled: bool) -> Result<(), TransportError> {
        match self.protocol() {
            ProtocolFamily::FiioGaiaV3_1 => {
                let _ = self
                    .request_v3_1(cmd_v3_1::SET_BT_MULTIPOINT, &[u8::from(enabled)])
                    .await?;
                Ok(())
            }
            _ => self.set_u8(cmd::SET_BT_MULTIPOINT, u8::from(enabled)).await,
        }
    }

    pub async fn set_idle_power_off(&self, minutes: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_IDLE_POWER_OFF, minutes.min(30)).await
    }

    pub async fn set_volume_steps(&self, steps: VolumeSteps) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_VOLUME_STEPS, steps as u8).await
    }

    pub async fn set_volume_limit(&self, limit: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_VOLUME_LIMIT, limit.clamp(20, 120))
            .await
    }

    pub async fn set_call_volume(&self, vol: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_CALL_VOLUME, vol.min(120)).await
    }

    pub async fn set_tip_volume(&self, vol: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_TIP_VOLUME, vol.min(120)).await
    }

    pub async fn set_channel_balance(&self, db: i8) -> Result<(), TransportError> {
        let payload = encode_channel_balance(db);
        let _ = self.request(cmd::SET_CHANNEL_BALANCE, &payload).await?;
        Ok(())
    }

    pub async fn set_distortion_comp(&self, h2: u8, h3: u8) -> Result<(), TransportError> {
        let payload = encode_distortion_comp(h2, h3);
        let _ = self.request(cmd::SET_DISTORTION_COMP, &payload).await?;
        Ok(())
    }

    pub async fn set_peq_band(&self, band: &PeqBand) -> Result<(), TransportError> {
        let payload = encode_ble_peq_band(band);
        let _ = self.request(cmd::SET_EQ_BAND, &payload).await?;
        Ok(())
    }

    pub async fn set_master_gain(&self, gain_db: f32) -> Result<(), TransportError> {
        let payload = encode_master_gain_db(gain_db);
        let _ = self.request(cmd::SET_EQ_MASTER_GAIN, &payload).await?;
        Ok(())
    }

    pub async fn reset_eq(&self) -> Result<(), TransportError> {
        let _ = self.request(cmd::RESET_EQ, &[]).await?;
        Ok(())
    }

    pub async fn set_bt_codecs_mask(&self, mask: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_BT_CODECS_MASK, mask).await
    }

    pub async fn set_wake_screen_power_only(&self, power_only: bool) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_WAKE_SCREEN, u8::from(power_only)).await
    }

    pub async fn set_lockscreen_buttons(&self, enabled: bool) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_LOCKSCREEN_BUTTONS, u8::from(enabled))
            .await
    }

    pub async fn set_prev_single_action(&self, action: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_PREV_SINGLE, action).await
    }

    pub async fn set_prev_double_action(&self, action: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_PREV_DOUBLE, action).await
    }

    pub async fn set_next_single_action(&self, action: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_NEXT_SINGLE, action).await
    }

    pub async fn set_next_double_action(&self, action: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_NEXT_DOUBLE, action).await
    }

    pub async fn set_wheel_double_action(&self, action: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_WHEEL_DOUBLE, action).await
    }

    pub async fn set_device_name(&self, name: &str) -> Result<(), TransportError> {
        let bytes = encode_device_name(name);
        if bytes.is_empty() {
            return Err(TransportError::Ble("Device name cannot be empty".into()));
        }
        let _ = self.request(cmd::SET_DEVICE_NAME, &bytes).await?;
        Ok(())
    }

    /// Send an executable action command (e.g. POWER_OFF, CLEAR_PAIRING, FACTORY_RESET)
    /// without failing if the device disconnects immediately before replying.
    async fn send_action_best_effort(&self, cmd_id: u32) -> Result<(), TransportError> {
        let _guard = self.io_lock.lock().await;
        let pkt = encode_ble_request(cmd_id, &[]);
        self.peripheral
            .write(&self.cmd_char, &pkt, WriteType::WithResponse)
            .await
            .map_err(|e| TransportError::Ble(e.to_string()))
    }

    pub async fn power_off(&self) -> Result<(), TransportError> {
        self.send_action_best_effort(cmd::POWER_OFF).await
    }

    pub async fn clear_pairing(&self) -> Result<(), TransportError> {
        self.send_action_best_effort(cmd::CLEAR_PAIRING).await
    }

    pub async fn factory_reset(&self) -> Result<(), TransportError> {
        self.send_action_best_effort(cmd::FACTORY_RESET).await
    }

    pub fn format_gaia_v3_cmd_hex(cmd_id: u32, payload: &[u8]) -> String {
        fiio_gaia_v3::encode_ble_request(cmd_id, payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn apply_decoded_field(st: &mut DeviceState, field: DecodedField) {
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
