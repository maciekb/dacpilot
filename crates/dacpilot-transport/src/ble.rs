use std::time::Duration;

use btleplug::api::{
    Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, PeripheralProperties,
    ScanFilter, WriteType,
};
use btleplug::platform::{Manager, Peripheral};
use dacpilot_protocol::device::*;
use dacpilot_protocol::fiio_gaia_v3::{
    self, cmd, decode_ble_response, decode_field, encode_ble_request, DecodedField, FiioGaiaFrame,
    BATTERY_LEVEL_CHAR_UUID, BTR17_BROADCAST_CODE, FIIO_BLE_COMPANY_ID, GAIA_BLE_COMMAND_UUID,
    GAIA_BLE_RESPONSE_UUID,
};
use futures::StreamExt;
use tokio::sync::{broadcast, watch, Mutex};
use tokio::time::timeout;
use uuid::Uuid;

use crate::TransportError;

pub struct BleBtr17Transport {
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

impl Drop for BleBtr17Transport {
    fn drop(&mut self) {
        self.notif_task.abort();
    }
}

pub(crate) fn matches_btr17_props(props: &PeripheralProperties) -> bool {
    let name_match = props
        .local_name
        .as_deref()
        .map(|n| {
            let up = n.to_ascii_uppercase();
            up.contains("BTR17") || up.contains("FIIO")
        })
        .unwrap_or(false);
    let mfg_match = props
        .manufacturer_data
        .get(&FIIO_BLE_COMPANY_ID)
        .and_then(|v| v.first())
        .copied()
        == Some(BTR17_BROADCAST_CODE);
    name_match || mfg_match
}

impl BleBtr17Transport {
    /// Scan for a FiiO BTR17 BLE advertisement (`0x04A5` / `0xF1` or `BTR17`/`FIIO` local name).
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
                    if matches_btr17_props(&props) && p.is_connected().await.unwrap_or(false) {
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
                        if matches_btr17_props(&props) {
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
        let mut found: Option<Peripheral> = None;

        while tokio::time::Instant::now() < deadline {
            let peripherals = adapter
                .peripherals()
                .await
                .map_err(|e| TransportError::Ble(e.to_string()))?;

            for p in peripherals {
                if let Ok(Some(props)) = p.properties().await {
                    if matches_btr17_props(&props) {
                        found = Some(p);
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
        let peripheral = found.ok_or(TransportError::NotFound("FiiO BTR17 (BLE)"))?;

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
                    let _ = rx_tx_clone.send(notif.value);
                } else if Some(notif.uuid) == bat_notify_uuid {
                    if let Some(&pct) = notif.value.first() {
                        let _ = battery_tx_clone.send(pct.min(100));
                    }
                }
            }
            let _ = disconnect_tx.send(true);
        });

        Ok(Self {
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

    pub async fn read_standard_battery(&self) -> Option<u8> {
        let ch = self.bat_char.as_ref()?;
        self.peripheral
            .read(ch)
            .await
            .ok()
            .and_then(|v| v.first().copied())
    }

    /// Query all verified read-only fields from BTR17 over BLE GAIA v3.
    pub async fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        let mut st = DeviceState {
            connected: true,
            transport: Some(TransportKind::Ble),
            model: "FiiO BTR17".into(),
            ..Default::default()
        };

        let queries = [
            cmd::GET_VERSION,
            cmd::GET_BATTERY,
            cmd::GET_ACTIVE_CODEC,
            cmd::GET_VOLUME,
            cmd::GET_VOLUME_STEPS,
            cmd::GET_VOLUME_LIMIT,
            cmd::GET_GAIN,
            cmd::GET_DAC_FILTER,
            cmd::GET_EQ_SWITCH,
            cmd::GET_EQ_PRESET,
            cmd::GET_BRIGHTNESS,
            cmd::GET_SCREEN_TIMEOUT,
            cmd::GET_SCREEN_ROTATION,
            cmd::GET_CHARGE_PROTECTION,
            cmd::GET_CAR_MODE,
            cmd::GET_UAC_MODE,
            cmd::GET_BT_MULTIPOINT,
            cmd::GET_IDLE_POWER_OFF,
            cmd::GET_BT_CODECS_MASK,
        ];

        for q in queries {
            if let Ok(frame) = self.request(q, &[]).await {
                if let Ok(field) = decode_field(&frame) {
                    apply_decoded_field(&mut st, field);
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        if st.battery_percent.is_none() {
            st.battery_percent = self.read_standard_battery().await;
        }
        Ok(st)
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
        let query_iter = CORE_QUERIES
            .iter()
            .chain(if include_settings {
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
        self.set_u8(cmd::SET_VOLUME, vol.min(120)).await
    }

    pub async fn set_gain(&self, gain: GainLevel) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_GAIN, gain as u8).await
    }

    pub async fn set_dac_filter(&self, filter_id: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_DAC_FILTER, filter_id.min(7)).await
    }

    pub async fn set_eq_enabled(&self, enabled: bool) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_EQ_SWITCH, u8::from(enabled)).await
    }

    pub async fn set_eq_preset(&self, preset_id: u8) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_EQ_PRESET, preset_id).await
    }

    pub async fn set_brightness(&self, level: u8) -> Result<(), TransportError> {
        let idx = fiio_gaia_v3::encode_brightness(level);
        self.set_u8(cmd::SET_BRIGHTNESS, idx).await
    }

    pub async fn set_screen_timeout(&self, seconds: u8) -> Result<(), TransportError> {
        let step = fiio_gaia_v3::encode_screen_timeout_sec(seconds);
        self.set_u8(cmd::SET_SCREEN_TIMEOUT, step).await
    }

    pub async fn set_screen_rotation(&self, rot: ScreenRotation) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_SCREEN_ROTATION, rot as u8).await
    }

    pub async fn set_charge_protection(&self, enabled: bool) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_CHARGE_PROTECTION, u8::from(enabled))
            .await
    }

    pub async fn set_car_mode(&self, enabled: bool) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_CAR_MODE, u8::from(enabled)).await
    }

    pub async fn set_uac_mode(&self, mode: UacMode) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_UAC_MODE, mode as u8).await
    }

    pub async fn set_bt_multipoint(&self, enabled: bool) -> Result<(), TransportError> {
        self.set_u8(cmd::SET_BT_MULTIPOINT, u8::from(enabled)).await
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
        DecodedField::VolumeLimit(v) => st.volume_limit = Some(v),
        DecodedField::VolumeSteps(v) => st.volume_steps = Some(v),
        DecodedField::Gain(v) => st.gain = Some(v),
        DecodedField::DacFilter(v) => st.dac_filter = Some(v),
        DecodedField::EqEnabled(v) => st.eq_enabled = Some(v),
        DecodedField::EqPreset(v) => st.eq_preset = Some(v),
        DecodedField::Brightness(v) => st.brightness = Some(v),
        DecodedField::ScreenTimeoutSec(v) => st.screen_timeout_sec = Some(v),
        DecodedField::ScreenRotation(v) => st.screen_rotation = Some(v),
        DecodedField::IdlePowerOffMin(v) => st.idle_power_off_min = Some(v),
        DecodedField::ChargeProtection(v) => st.charge_protection = Some(v),
        DecodedField::CarMode(v) => st.car_mode = Some(v),
        DecodedField::UacMode(v) => st.uac_mode = Some(v),
        DecodedField::BtMultipoint(v) => st.bt_multipoint = Some(v),
        DecodedField::BtCodecsMask(v) => st.bt_codecs_mask = Some(v),
        DecodedField::Raw { .. } => {}
    }
}
