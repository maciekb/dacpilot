use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use dacpilot_protocol::{
    DeviceState, GainLevel, HeadphoneProfile, PeqBand, ScreenRotation, TransportKind, UacMode,
    VolumeSteps,
};
use dacpilot_transport::{
    protocol_tracer, query_now_playing, ActiveTransport, BleBtr17Transport, DeviceWatcher,
    NowPlayingInfo, UsbBtr17Transport, WatchEvent,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{mpsc, Mutex, Notify};

use crate::profiles;
use crate::settings::{apply_autostart, load_settings, save_settings, AppSettings};
use crate::shortcuts::sync_global_shortcuts;
use crate::tray::update_tray;

pub const EVENT_DEVICE_STATE: &str = "device-state";
pub const EVENT_APP_SETTINGS: &str = "app-settings";
pub const EVENT_NOW_PLAYING: &str = "now-playing";
pub const EVENT_PROTOCOL_TRACE: &str = "protocol-trace";

pub struct AppState {
    transport: Mutex<Option<ActiveTransport>>,
    device_state: Mutex<DeviceState>,
    now_playing: Mutex<Option<NowPlayingInfo>>,
    settings: Mutex<AppSettings>,
    watcher: DeviceWatcher,
    ble_listener: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    poll_notify: Notify,
    close_to_tray: AtomicBool,
    auto_switch: AtomicBool,
    manual_disconnect: AtomicBool,
    last_profile_idx: Mutex<usize>,
}

impl AppState {
    pub fn new(initial_settings: AppSettings) -> (Arc<Self>, mpsc::Receiver<WatchEvent>) {
        let (watcher, watch_rx) = DeviceWatcher::start(initial_settings.auto_switch);
        let close_to_tray = AtomicBool::new(initial_settings.close_to_tray);
        let auto_switch = AtomicBool::new(initial_settings.auto_switch);
        protocol_tracer().set_enabled(initial_settings.protocol_inspector_enabled);

        let state = Arc::new(Self {
            transport: Mutex::new(None),
            device_state: Mutex::new(DeviceState::default()),
            now_playing: Mutex::new(None),
            settings: Mutex::new(initial_settings),
            watcher,
            ble_listener: Mutex::new(None),
            poll_notify: Notify::new(),
            close_to_tray,
            auto_switch,
            manual_disconnect: AtomicBool::new(false),
            last_profile_idx: Mutex::new(0),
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

    pub async fn get_now_playing(&self) -> Option<NowPlayingInfo> {
        self.now_playing.lock().await.clone()
    }

    pub async fn publish_state(&self, app: &AppHandle) -> DeviceState {
        let snapshot = self.device_state.lock().await.clone();
        let settings = self.settings.lock().await.clone();
        let _ = app.emit(EVENT_DEVICE_STATE, &snapshot);
        update_tray(app, &snapshot, &settings);
        snapshot
    }

    pub async fn update_settings(
        self: &Arc<Self>,
        app: &AppHandle,
        mut next: AppSettings,
    ) -> Result<AppSettings, String> {
        let prev = self.settings.lock().await.clone();
        if next.autostart != prev.autostart {
            next.autostart = apply_autostart(app, next.autostart)?;
        }

        // Clamp poll interval to sane range (0 = off, or 2..=60s)
        if next.poll_interval_sec > 0 {
            next.poll_interval_sec = next.poll_interval_sec.clamp(2, 60);
        }

        let shortcuts_changed = next.global_shortcuts_enabled != prev.global_shortcuts_enabled
            || next.shortcut_toggle_gain != prev.shortcut_toggle_gain
            || next.shortcut_cycle_profile != prev.shortcut_cycle_profile;
        if shortcuts_changed {
            sync_global_shortcuts(app, self, &next)?;
        }

        self.close_to_tray
            .store(next.close_to_tray, Ordering::Relaxed);
        self.auto_switch.store(next.auto_switch, Ordering::Relaxed);
        protocol_tracer().set_enabled(next.protocol_inspector_enabled);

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
        let app_poll = app.clone();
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

        // 3. Host Now Playing poller (only runs while main window is visible & widget enabled)
        let state_np = Arc::clone(self);
        let app_np = app.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                let enabled = state_np.settings.lock().await.show_now_playing;
                let visible = app_np
                    .get_webview_window("main")
                    .and_then(|w| w.is_visible().ok())
                    .unwrap_or(false);

                if enabled && visible {
                    let next = tokio::task::spawn_blocking(query_now_playing)
                        .await
                        .ok()
                        .flatten();
                    let changed = {
                        let mut cur = state_np.now_playing.lock().await;
                        if *cur != next {
                            *cur = next.clone();
                            true
                        } else {
                            false
                        }
                    };
                    if changed {
                        let _ = app_np.emit(EVENT_NOW_PLAYING, &next);
                    }
                }
                tokio::time::sleep(Duration::from_secs(4)).await;
            }
        });

        // 4. Live Protocol Inspector frame forwarder
        let app_trace = app;
        tauri::async_runtime::spawn(async move {
            let mut rx = protocol_tracer().subscribe();
            loop {
                match rx.recv().await {
                    Ok(entry) => {
                        let _ = app_trace.emit(EVENT_PROTOCOL_TRACE, &entry);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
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
        let published = self.publish_state(app).await;

        // Automation rule: auto-apply configured headphone profile for BLE / USB transport
        let auto_profile_id = {
            let s = self.settings.lock().await;
            if is_ble {
                s.auto_profile_ble_id.clone()
            } else {
                s.auto_profile_usb_id.clone()
            }
        };
        if let Some(pid) = auto_profile_id {
            if let Some(profile) = profiles::load_profiles(app)
                .into_iter()
                .find(|p| p.id == pid)
            {
                if let Ok(after_profile) = self.apply_headphone_profile(app, profile).await {
                    return Ok(after_profile);
                }
            }
        }

        Ok(published)
    }

    /// Toggle Low ↔ High gain (used by global keyboard shortcut).
    pub async fn toggle_gain(&self, app: &AppHandle) -> Result<DeviceState, String> {
        let next_high = {
            let ds = self.device_state.lock().await;
            ds.gain != Some(GainLevel::High)
        };
        self.set_gain(app, next_high).await
    }

    /// Cycle through saved headphone profiles (used by global keyboard shortcut).
    pub async fn cycle_next_profile(&self, app: &AppHandle) -> Result<DeviceState, String> {
        let list = profiles::load_profiles(app);
        if list.is_empty() {
            return Err("No saved headphone profiles to cycle".into());
        }
        let chosen = {
            let mut idx = self.last_profile_idx.lock().await;
            let pos = *idx % list.len();
            *idx = (pos + 1) % list.len();
            list[pos].clone()
        };
        self.apply_headphone_profile(app, chosen).await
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
        let kind = {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_eq_preset(id).await.map_err(|e| e.to_string())?;
            t.kind()
        };
        if kind == TransportKind::UsbHid {
            // Re-read USB state so bands & master gain reflect the newly selected preset
            return self.refresh_full(app).await;
        }
        {
            let mut ds = self.device_state.lock().await;
            ds.eq_preset = Some(id);
        }
        // Reload BLE PEQ bands & master gain for the newly selected preset
        let reloaded = {
            let guard = self.transport.lock().await;
            if let Some(t) = guard.as_ref() {
                tokio::time::sleep(Duration::from_millis(80)).await;
                t.reload_ble_peq().await.ok()
            } else {
                None
            }
        };
        if let Some((mg, bands)) = reloaded {
            let mut ds = self.device_state.lock().await;
            if mg.is_some() {
                ds.master_gain_db = mg;
            }
            if !bands.is_empty() {
                ds.peq_bands = bands;
            }
        }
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
        self.set_peq_band(app, band).await
    }

    pub async fn set_usb_master_gain(
        &self,
        app: &AppHandle,
        gain_db: f32,
    ) -> Result<DeviceState, String> {
        self.set_master_gain(app, gain_db).await
    }

    /// Unified PEQ band write for both BLE (`0x130D01`) and USB HID (`CMD 21`).
    pub async fn set_peq_band(
        &self,
        app: &AppHandle,
        band: PeqBand,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_peq_band(&band).await.map_err(|e| e.to_string())?;
        }
        {
            let mut ds = self.device_state.lock().await;
            if let Some(existing) = ds.peq_bands.iter_mut().find(|b| b.index == band.index) {
                *existing = band;
            } else {
                ds.peq_bands.push(band);
                ds.peq_bands.sort_by_key(|b| b.index);
            }
        }
        Ok(self.publish_state(app).await)
    }

    /// Unified PEQ master gain write for both BLE (`0x130E01`) and USB HID (`CMD 23`).
    pub async fn set_master_gain(
        &self,
        app: &AppHandle,
        gain_db: f32,
    ) -> Result<DeviceState, String> {
        let rounded = (gain_db.clamp(-24.0, 12.0) * 10.0).round() / 10.0;
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_master_gain(rounded)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.master_gain_db = Some(rounded);
        Ok(self.publish_state(app).await)
    }

    /// Apply a full set of PEQ bands + master gain (used by Flat, Revert, AutoEQ/JSON import, Profiles).
    pub async fn apply_peq_bands(
        &self,
        app: &AppHandle,
        master_gain_db: f32,
        bands: Vec<PeqBand>,
    ) -> Result<DeviceState, String> {
        let rounded_mg = (master_gain_db.clamp(-24.0, 12.0) * 10.0).round() / 10.0;
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_master_gain(rounded_mg)
                .await
                .map_err(|e| e.to_string())?;
            for band in &bands {
                t.set_peq_band(band).await.map_err(|e| e.to_string())?;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
        {
            let mut ds = self.device_state.lock().await;
            ds.master_gain_db = Some(rounded_mg);
            ds.peq_bands = bands;
            ds.peq_bands.sort_by_key(|b| b.index);
        }
        Ok(self.publish_state(app).await)
    }

    /// Reset current EQ preset (BLE `0x130F01` or USB flat reset) and reload bands.
    pub async fn reset_eq(&self, app: &AppHandle) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.reset_eq().await.map_err(|e| e.to_string())?;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        self.refresh_full(app).await
    }

    /// Apply a saved headphone profile (PEQ + master gain on both transports; Gain + DAC filter on BLE).
    pub async fn apply_headphone_profile(
        &self,
        app: &AppHandle,
        profile: HeadphoneProfile,
    ) -> Result<DeviceState, String> {
        let is_ble = {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.kind() == TransportKind::Ble
        };

        if is_ble {
            if let Some(gain) = profile.gain {
                let _ = self.set_gain(app, gain == GainLevel::High).await;
            }
            if let Some(filter_id) = profile.dac_filter {
                let _ = self.set_dac_filter(app, filter_id).await;
            }
        }

        self.apply_peq_bands(app, profile.master_gain_db, profile.bands)
            .await
    }

    pub async fn save_usb_peq(&self) -> Result<(), String> {
        let guard = self.transport.lock().await;
        let t = guard.as_ref().ok_or("Not connected")?;
        t.save_usb_peq().map_err(|e| e.to_string())
    }

    pub async fn set_volume_limit(
        &self,
        app: &AppHandle,
        limit: u8,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_volume_limit(limit).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.volume_limit = Some(limit);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_call_volume(&self, app: &AppHandle, vol: u8) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_call_volume(vol).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.call_volume = Some(vol);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_tip_volume(&self, app: &AppHandle, vol: u8) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_tip_volume(vol).await.map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.tip_volume = Some(vol);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_channel_balance(
        &self,
        app: &AppHandle,
        db: i8,
    ) -> Result<DeviceState, String> {
        let clamped = db.clamp(-12, 12);
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_channel_balance(clamped)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.channel_balance_db = Some(clamped);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_distortion_comp(
        &self,
        app: &AppHandle,
        h2: u8,
        h3: u8,
    ) -> Result<DeviceState, String> {
        let h2 = h2.min(5);
        let h3 = h3.min(5);
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_distortion_comp(h2, h3)
                .await
                .map_err(|e| e.to_string())?;
        }
        {
            let mut ds = self.device_state.lock().await;
            ds.distortion_h2 = Some(h2);
            ds.distortion_h3 = Some(h3);
        }
        Ok(self.publish_state(app).await)
    }

    pub async fn set_bt_codecs_mask(
        &self,
        app: &AppHandle,
        mask: u8,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_bt_codecs_mask(mask)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.bt_codecs_mask = Some(mask);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_wake_screen(
        &self,
        app: &AppHandle,
        power_only: bool,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_wake_screen_power_only(power_only)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.wake_screen_power_only = Some(power_only);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_lockscreen_buttons(
        &self,
        app: &AppHandle,
        enabled: bool,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_lockscreen_buttons(enabled)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.lockscreen_buttons = Some(enabled);
        Ok(self.publish_state(app).await)
    }

    pub async fn set_button_mapping(
        &self,
        app: &AppHandle,
        slot: &str,
        action: u8,
    ) -> Result<DeviceState, String> {
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            match slot {
                "prev_single" => t.set_prev_single_action(action).await,
                "prev_double" => t.set_prev_double_action(action).await,
                "next_single" => t.set_next_single_action(action).await,
                "next_double" => t.set_next_double_action(action).await,
                "wheel_double" => t.set_wheel_double_action(action).await,
                _ => return Err(format!("Unknown button slot: {slot}")),
            }
            .map_err(|e| e.to_string())?;
        }
        {
            let mut ds = self.device_state.lock().await;
            match slot {
                "prev_single" => ds.prev_single_action = Some(action),
                "prev_double" => ds.prev_double_action = Some(action),
                "next_single" => ds.next_single_action = Some(action),
                "next_double" => ds.next_double_action = Some(action),
                "wheel_double" => ds.wheel_double_action = Some(action),
                _ => {}
            }
        }
        Ok(self.publish_state(app).await)
    }

    pub async fn set_device_name(
        &self,
        app: &AppHandle,
        name: String,
    ) -> Result<DeviceState, String> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err("Bluetooth device name cannot be empty".into());
        }
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            t.set_device_name(&trimmed)
                .await
                .map_err(|e| e.to_string())?;
        }
        self.device_state.lock().await.device_name = Some(trimmed);
        Ok(self.publish_state(app).await)
    }

    pub async fn danger_action(
        &self,
        app: &AppHandle,
        action: &str,
        confirm_token: &str,
    ) -> Result<DeviceState, String> {
        if confirm_token != "CONFIRM" {
            return Err("Confirmation required for destructive action".into());
        }
        {
            let guard = self.transport.lock().await;
            let t = guard.as_ref().ok_or("Not connected")?;
            match action {
                "power_off" => t.power_off().await,
                "clear_pairing" => t.clear_pairing().await,
                "factory_reset" => t.factory_reset().await,
                _ => return Err(format!("Unknown danger action: {action}")),
            }
            .map_err(|e| e.to_string())?;
        }
        if matches!(action, "power_off" | "factory_reset") {
            return self.disconnect_manual(app).await;
        }
        Ok(self.publish_state(app).await)
    }
}
