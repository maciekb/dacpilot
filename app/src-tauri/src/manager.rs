use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use dacpilot_protocol::{
    DeviceState, GainLevel, PeqBand, ScreenRotation, TransportKind, UacMode, VolumeSteps,
};
use dacpilot_transport::{
    ActiveTransport, BleBtr17Transport, DeviceWatcher, UsbBtr17Transport, WatchEvent,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{mpsc, Mutex, Notify};

use crate::settings::{apply_autostart, load_settings, save_settings, AppSettings};
use crate::tray::update_tray;

pub const EVENT_DEVICE_STATE: &str = "device-state";
pub const EVENT_APP_SETTINGS: &str = "app-settings";

pub struct AppState {
    transport: Mutex<Option<ActiveTransport>>,
    device_state: Mutex<DeviceState>,
    settings: Mutex<AppSettings>,
    watcher: DeviceWatcher,
    ble_listener: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    poll_notify: Notify,
    close_to_tray: AtomicBool,
    auto_switch: AtomicBool,
    manual_disconnect: AtomicBool,
}

impl AppState {
    pub fn new(initial_settings: AppSettings) -> (Arc<Self>, mpsc::Receiver<WatchEvent>) {
        let (watcher, watch_rx) = DeviceWatcher::start(initial_settings.auto_switch);
        let close_to_tray = AtomicBool::new(initial_settings.close_to_tray);
        let auto_switch = AtomicBool::new(initial_settings.auto_switch);

        let state = Arc::new(Self {
            transport: Mutex::new(None),
            device_state: Mutex::new(DeviceState::default()),
            settings: Mutex::new(initial_settings),
            watcher,
            ble_listener: Mutex::new(None),
            poll_notify: Notify::new(),
            close_to_tray,
            auto_switch,
            manual_disconnect: AtomicBool::new(false),
        });
        (state, watch_rx)
    }

    pub fn init_from_disk(app: &AppHandle) -> (Arc<Self>, mpsc::Receiver<WatchEvent>) {
        let settings = load_settings(app);
        Self::new(settings)
    }

    pub fn close_to_tray_enabled(&self) -> bool {
        self.close_to_tray.load(Ordering::Relaxed)
    }

    pub fn settings_snapshot_blocking(&self) -> AppSettings {
        self.settings
            .try_lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub async fn get_state(&self) -> DeviceState {
        self.device_state.lock().await.clone()
    }

    pub async fn get_settings(&self) -> AppSettings {
        self.settings.lock().await.clone()
    }

    pub async fn publish_state(&self, app: &AppHandle) -> DeviceState {
        let snapshot = self.device_state.lock().await.clone();
        let settings = self.settings.lock().await.clone();
        let _ = app.emit(EVENT_DEVICE_STATE, &snapshot);
        update_tray(app, &snapshot, &settings);
        snapshot
    }

    pub async fn update_settings(
        &self,
        app: &AppHandle,
        mut next: AppSettings,
    ) -> Result<AppSettings, String> {
        let prev_autostart = self.settings.lock().await.autostart;
        if next.autostart != prev_autostart {
            next.autostart = apply_autostart(app, next.autostart)?;
        }

        // Clamp poll interval to sane range (0 = off, or 2..=60s)
        if next.poll_interval_sec > 0 {
            next.poll_interval_sec = next.poll_interval_sec.clamp(2, 60);
        }

        self.close_to_tray
            .store(next.close_to_tray, Ordering::Relaxed);
        self.auto_switch.store(next.auto_switch, Ordering::Relaxed);

        if next.auto_switch {
            self.manual_disconnect.store(false, Ordering::Relaxed);
        }
        self.watcher.set_enabled(next.auto_switch);

        {
            let mut guard = self.settings.lock().await;
            *guard = next.clone();
        }
        save_settings(app, &next);

        let snapshot = self.device_state.lock().await.clone();
        let _ = app.emit(EVENT_APP_SETTINGS, &next);
        update_tray(app, &snapshot, &next);
        self.poll_notify.notify_one();

        Ok(next)
    }

    /// Spawn the background watcher consumer and configurable live-telemetry polling loop.
    pub fn start_background_tasks(
        self: &Arc<Self>,
        app: AppHandle,
        mut watch_rx: mpsc::Receiver<WatchEvent>,
    ) {
        // 1. Hardware watcher loop (BT ↔ USB auto-switch & auto-reconnect)
        let state_watch = Arc::clone(self);
        let app_watch = app.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(ev) = watch_rx.recv().await {
                if !state_watch.auto_switch.load(Ordering::Relaxed)
                    || state_watch.manual_disconnect.load(Ordering::Relaxed)
                {
                    // Still detect USB removal so stale state is accurate even if auto-switch is off.
                    if ev == WatchEvent::UsbDetached {
                        let is_usb = state_watch
                            .transport
                            .lock()
                            .await
                            .as_ref()
                            .map(|t| t.kind() == TransportKind::UsbHid)
                            .unwrap_or(false);
                        if is_usb {
                            state_watch.handle_unexpected_disconnect(&app_watch).await;
                        }
                    }
                    continue;
                }

                match ev {
                    WatchEvent::UsbAttached => {
                        let already_usb = state_watch
                            .transport
                            .lock()
                            .await
                            .as_ref()
                            .map(|t| t.kind() == TransportKind::UsbHid)
                            .unwrap_or(false);
                        if !already_usb {
                            // Give XMOS HID interface a short settle delay after physical mode switch
                            tokio::time::sleep(Duration::from_millis(350)).await;
                            let _ = state_watch.connect_mode(&app_watch, "usb").await;
                        }
                    }
                    WatchEvent::UsbDetached => {
                        let was_usb = state_watch
                            .transport
                            .lock()
                            .await
                            .as_ref()
                            .map(|t| t.kind() == TransportKind::UsbHid)
                            .unwrap_or(false);
                        if was_usb {
                            state_watch.handle_unexpected_disconnect(&app_watch).await;
                        }
                    }
                    WatchEvent::BleAvailable => {
                        let connected = state_watch.transport.lock().await.is_some();
                        if !connected {
                            let _ = state_watch.connect_mode(&app_watch, "ble").await;
                        }
                    }
                }
            }
        });

        // 2. Configurable lightweight live telemetry polling loop
        let state_poll = Arc::clone(self);
        let app_poll = app;
        tauri::async_runtime::spawn(async move {
            loop {
                let interval_sec = state_poll.settings.lock().await.poll_interval_sec;
                if interval_sec == 0 {
                    state_poll.poll_notify.notified().await;
                    continue;
                }

                let window_visible = app_poll
                    .get_webview_window("main")
                    .and_then(|w| w.is_visible().ok())
                    .unwrap_or(false);
                let effective_sec = if window_visible {
                    interval_sec
                } else {
                    (interval_sec * 3).max(12)
                };

                tokio::select! {
                    _ = state_poll.poll_notify.notified() => {
                        continue;
                    }
                    _ = tokio::time::sleep(Duration::from_secs(effective_sec)) => {}
                }

                let poll_res = {
                    let guard = state_poll.transport.lock().await;
                    let Some(t) = guard.as_ref() else {
                        continue;
                    };
                    let mut draft = state_poll.device_state.lock().await.clone();
                    match t.read_live_telemetry(&mut draft, window_visible).await {
                        Ok(()) => Ok(draft),
                        Err(e) => Err(e),
                    }
                };

                match poll_res {
                    Ok(mut updated) => {
                        let changed = {
                            let mut current = state_poll.device_state.lock().await;
                            // Preserve newer asynchronous BLE Battery 0x2A19 notification if present
                            if updated.battery_percent.is_none() {
                                updated.battery_percent = current.battery_percent;
                            }
                            if *current != updated {
                                *current = updated;
                                true
                            } else {
                                false
                            }
                        };
                        if changed {
                            let _ = state_poll.publish_state(&app_poll).await;
                        }
                    }
                    Err(_) => {
                        state_poll.handle_unexpected_disconnect(&app_poll).await;
                    }
                }
            }
        });
    }

    async fn abort_ble_listener(&self) {
        if let Some(handle) = self.ble_listener.lock().await.take() {
            handle.abort();
        }
    }

    async fn attach_transport(
        self: &Arc<Self>,
        app: &AppHandle,
        transport: ActiveTransport,
    ) -> Result<DeviceState, String> {
        let snapshot = transport
            .read_full_state()
            .await
            .map_err(|e| e.to_string())?;

        self.abort_ble_listener().await;

        let is_ble = transport.kind() == TransportKind::Ble;
        let bat_rx = transport.subscribe_ble_battery();
        let disc_rx = transport.subscribe_ble_disconnect();

        // Replace existing transport and cleanly close old BLE connection if switching BLE -> USB
        let prev = {
            let mut guard = self.transport.lock().await;
            guard.replace(transport)
        };
        if let Some(ActiveTransport::Ble(old_ble)) = prev {
            let _ = old_ble.disconnect().await;
        }

        self.manual_disconnect.store(false, Ordering::Relaxed);
        self.watcher.set_ble_connected(is_ble);

        {
            let mut ds = self.device_state.lock().await;
            *ds = snapshot;
        }

        // Subscribe to real-time BLE Battery Service (0x2A19) notifications & disconnect signal
        if let (Some(mut bat_rx), Some(mut disc_rx)) = (bat_rx, disc_rx) {
            let state_bg = Arc::clone(self);
            let app_bg = app.clone();
            let handle = tauri::async_runtime::spawn(async move {
                loop {
                    tokio::select! {
                        recv = bat_rx.recv() => {
                            match recv {
                                Ok(pct) => {
                                    let changed = {
                                        let mut ds = state_bg.device_state.lock().await;
                                        if ds.battery_percent != Some(pct) {
                                            ds.battery_percent = Some(pct);
                                            true
                                        } else {
                                            false
                                        }
                                    };
                                    if changed {
                                        let _ = state_bg.publish_state(&app_bg).await;
                                    }
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                        changed = disc_rx.changed() => {
                            if changed.is_err() || *disc_rx.borrow() {
                                state_bg.handle_unexpected_disconnect(&app_bg).await;
                                break;
                            }
                        }
                    }
                }
            });
            *self.ble_listener.lock().await = Some(handle);
        }

        self.poll_notify.notify_one();
        Ok(self.publish_state(app).await)
    }

    pub async fn handle_unexpected_disconnect(&self, app: &AppHandle) {
        self.abort_ble_listener().await;
        let prev = self.transport.lock().await.take();
        if let Some(ActiveTransport::Ble(b)) = prev {
            let _ = b.disconnect().await;
        }
        self.watcher.set_ble_connected(false);

        {
            let mut ds = self.device_state.lock().await;
            ds.mark_stale();
        }
        let _ = self.publish_state(app).await;

        if self.auto_switch.load(Ordering::Relaxed)
            && !self.manual_disconnect.load(Ordering::Relaxed)
        {
            self.watcher.trigger_immediate_scan();
        }
    }

    pub async fn connect_mode(
        self: &Arc<Self>,
        app: &AppHandle,
        mode: &str,
    ) -> Result<DeviceState, String> {
        self.manual_disconnect.store(false, Ordering::Relaxed);
        let t = match mode {
            "ble" => ActiveTransport::Ble(Box::new(
                BleBtr17Transport::connect(Duration::from_secs(6))
                    .await
                    .map_err(|e| e.to_string())?,
            )),
            "usb" => {
                let usb = tokio::task::spawn_blocking(UsbBtr17Transport::connect)
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                ActiveTransport::Usb(usb)
            }
            _ => ActiveTransport::connect_auto(Duration::from_secs(6))
                .await
                .map_err(|e| e.to_string())?,
        };
        self.attach_transport(app, t).await
    }

    pub async fn disconnect_manual(&self, app: &AppHandle) -> Result<DeviceState, String> {
        self.manual_disconnect.store(true, Ordering::Relaxed);
        self.abort_ble_listener().await;
        let prev = self.transport.lock().await.take();
        if let Some(ActiveTransport::Ble(b)) = prev {
            let _ = b.disconnect().await;
        }
        self.watcher.set_ble_connected(false);

        {
            let mut ds = self.device_state.lock().await;
            *ds = DeviceState::default();
        }
        Ok(self.publish_state(app).await)
    }

    pub async fn refresh_full(&self, app: &AppHandle) -> Result<DeviceState, String> {
        let res = {
            let guard = self.transport.lock().await;
            let Some(t) = guard.as_ref() else {
                return Ok(self.get_state().await);
            };
            t.read_full_state().await
        };

        match res {
            Ok(snapshot) => {
                *self.device_state.lock().await = snapshot;
                Ok(self.publish_state(app).await)
            }
            Err(e) => {
                self.handle_unexpected_disconnect(app).await;
                Err(e.to_string())
            }
        }
    }

    pub async fn set_volume(&self, app: &AppHandle, value: u8) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_volume(value).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.volume = Some(value);
        Ok(self.publish_state(app).await)
    }

    pub async fn step_volume(&self, app: &AppHandle, delta: i16) -> Result<DeviceState, String> {
        let (current, max_v) = {
            let ds = self.device_state.lock().await;
            let max_v = ds.volume_steps.map(|s| s.max_volume()).unwrap_or(60) as i16;
            (ds.volume.unwrap_or(0) as i16, max_v)
        };
        let next = (current + delta).clamp(0, max_v) as u8;
        self.set_volume(app, next).await
    }

    pub async fn set_gain(&self, app: &AppHandle, high: bool) -> Result<DeviceState, String> {
        let g = if high { GainLevel::High } else { GainLevel::Low };
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_gain(g).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.gain = Some(g);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_dac_filter(&self, app: &AppHandle, id: u8) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_dac_filter(id).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.dac_filter = Some(id);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_eq_enabled(
        &self,
        app: &AppHandle,
        enabled: bool,
    ) -> Result<DeviceState, String> {
        let is_usb = {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_eq_enabled(enabled)
                .await
                .map_err(|e| e.to_string())?;
            t.kind() == TransportKind::UsbHid
        };
        if is_usb {
            return self.refresh_full(app).await;
        }
        self.device_state.lock().await.eq_enabled = Some(enabled);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_eq_preset(&self, app: &AppHandle, id: u8) -> Result<DeviceState, String> {
        let is_usb = {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_eq_preset(id).await.map_err(|e| e.to_string())?;
            t.kind() == TransportKind::UsbHid
        };
        if is_usb {
            // Re-read USB state so bands & master gain reflect the newly selected preset
            return self.refresh_full(app).await;
        }
        self.device_state.lock().await.eq_preset = Some(id);
        Ok(self.publish_state(app).await)
    }

    /// Selecting a preset from the tray also turns EQ ON on BLE if it was OFF.
    pub async fn select_eq_preset_from_tray(
        &self,
        app: &AppHandle,
        preset_id: u8,
    ) -> Result<DeviceState, String> {
        let (is_ble, eq_was_off) = {
            let ds = self.device_state.lock().await;
            (
                ds.transport == Some(TransportKind::Ble),
                ds.eq_enabled == Some(false),
            )
        };
        if is_ble && eq_was_off {
            let _ = self.set_eq_enabled(app, true).await;
        }
        self.set_eq_preset(app, preset_id).await
    }

    pub async fn set_brightness(
        &self,
        app: &AppHandle,
        level: u8,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_brightness(level).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.brightness = Some(level);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_screen_timeout(
        &self,
        app: &AppHandle,
        seconds: u8,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_screen_timeout(seconds)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.screen_timeout_sec = Some(seconds);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_screen_rotation(
        &self,
        app: &AppHandle,
        code: u8,
    ) -> Result<DeviceState, String> {
        let rot = ScreenRotation::try_from(code).map_err(|_| "Invalid rotation")?;
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_screen_rotation(rot)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.screen_rotation = Some(rot);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_charge_protection(
        &self,
        app: &AppHandle,
        enabled: bool,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_charge_protection(enabled)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.charge_protection = Some(enabled);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_car_mode(
        &self,
        app: &AppHandle,
        enabled: bool,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_car_mode(enabled).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.car_mode = Some(enabled);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_uac_mode(&self, app: &AppHandle, uac2: bool) -> Result<DeviceState, String> {
        let m = if uac2 { UacMode::Uac2 } else { UacMode::Uac1 };
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_uac_mode(m).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.uac_mode = Some(m);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_bt_multipoint(
        &self,
        app: &AppHandle,
        enabled: bool,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_bt_multipoint(enabled)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.bt_multipoint = Some(enabled);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_idle_power_off(
        &self,
        app: &AppHandle,
        minutes: u8,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_idle_power_off(minutes)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.idle_power_off_min = Some(minutes);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_volume_steps(
        &self,
        app: &AppHandle,
        steps120: bool,
    ) -> Result<DeviceState, String> {
        let s = if steps120 {
            VolumeSteps::Steps120
        } else {
            VolumeSteps::Steps60
        };
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_volume_steps(s).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.volume_steps = Some(s);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_usb_peq_band(
        &self,
        app: &AppHandle,
        band: PeqBand,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_usb_peq_band(&band).map_err(|e| e.to_string())?;
        }
        {
            let mut ds = self.device_state.lock().await;
            if let Some(existing) = ds.peq_bands.iter_mut().find(|b| b.index == band.index) {
                *existing = band;
            } else {
                ds.peq_bands.push(band);
            }
        }
        Ok(self.publish_state(app).await)
    }

    pub async fn set_usb_master_gain(
        &self,
        app: &AppHandle,
        gain_db: f32,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_usb_master_gain(gain_db).map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.master_gain_db = Some(gain_db);
        Ok(self.publish_state(app).await)
    }

    pub async fn save_usb_peq(&self) -> Result<(), String> {
        let guard = self.transport.lock().await;
        let t = guard.as_ref().ok_or("Not connected")?;
        t.save_usb_peq().map_err(|e| e.to_string())
    }
}
