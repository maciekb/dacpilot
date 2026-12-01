use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use dacpilot_protocol::{
    CommandOutcome, DangerAction, DeviceCapabilities, DeviceCommand, DeviceState, GainLevel,
    HeadphoneProfile, TransportKind,
};
use dacpilot_transport::{protocol_tracer, DeviceWatcher, NowPlayingInfo, WatchEvent};
use tokio::sync::{broadcast, mpsc, watch, Mutex, Notify};

use crate::settings::AppSettings;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectMode {
    Auto,
    Ble,
    Usb,
}

impl ConnectMode {
    pub fn parse(mode: &str) -> Self {
        match mode {
            "ble" => Self::Ble,
            "usb" => Self::Usb,
            _ => Self::Auto,
        }
    }
}

/// Hardware transport seam consumed by `SessionManager` (production `ActiveTransport` or test fake).
pub trait DeviceConnection: Send + Sync {
    fn kind(&self) -> TransportKind;
    fn capabilities(&self) -> DeviceCapabilities;
    fn read_full_state(&self) -> BoxFuture<'_, Result<DeviceState, String>>;
    fn read_live_telemetry<'a>(
        &'a self,
        state: &'a mut DeviceState,
        include_settings: bool,
    ) -> BoxFuture<'a, Result<(), String>>;
    fn execute<'a>(
        &'a self,
        command: &'a DeviceCommand,
    ) -> BoxFuture<'a, Result<CommandOutcome, String>>;
    fn execute_danger(&self, action: DangerAction) -> BoxFuture<'_, Result<(), String>>;
    fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>>;
    fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>>;
    fn disconnect(&self) -> BoxFuture<'_, Result<(), String>>;
}

/// Factory seam opening a `DeviceConnection` for a requested `ConnectMode`.
pub trait DeviceConnector: Send + Sync {
    fn connect(&self, mode: ConnectMode) -> BoxFuture<'_, Result<Box<dyn DeviceConnection>, String>>;
}

/// Desktop runtime seam isolating Tauri events, tray updates, persistence, autostart, and shortcuts.
pub trait DesktopHost: Send + Sync {
    fn emit_device_state(&self, state: &DeviceState, settings: &AppSettings);
    fn emit_app_settings(&self, state: &DeviceState, settings: &AppSettings);
    fn emit_now_playing(&self, now_playing: &Option<NowPlayingInfo>);
    fn save_settings(&self, settings: &AppSettings);
    fn apply_autostart(&self, enabled: bool) -> Result<bool, String>;
    fn sync_shortcuts(&self, settings: &AppSettings) -> Result<(), String>;
    fn load_profiles(&self) -> Vec<HeadphoneProfile>;
    fn is_main_window_visible(&self) -> bool;
}

#[derive(Clone)]
enum ActiveLink {
    Single(Arc<dyn DeviceConnection>),
    Hybrid {
        usb: Arc<dyn DeviceConnection>,
        ble: Arc<dyn DeviceConnection>,
    },
}

enum PollOutcome {
    Ok(Box<DeviceState>),
    /// In Hybrid mode, USB HID is still healthy but the BLE GATT side-channel dropped.
    BleCompanionLost,
    /// Primary transport (standalone BLE, USB-only, or USB in Hybrid mode) failed.
    Disconnected,
}

impl ActiveLink {
    fn ptr_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Single(a), Self::Single(b)) => Arc::ptr_eq(a, b),
            (
                Self::Hybrid { usb: u1, ble: b1 },
                Self::Hybrid { usb: u2, ble: b2 },
            ) => Arc::ptr_eq(u1, u2) && Arc::ptr_eq(b1, b2),
            _ => false,
        }
    }

    fn kind(&self) -> TransportKind {
        match self {
            Self::Single(c) => c.kind(),
            Self::Hybrid { .. } => TransportKind::UsbHid,
        }
    }

    fn is_usb(&self) -> bool {
        self.kind() == TransportKind::UsbHid
    }

    fn is_hybrid(&self) -> bool {
        matches!(self, Self::Hybrid { .. })
    }

    fn ble_connection(&self) -> Option<&Arc<dyn DeviceConnection>> {
        match self {
            Self::Single(c) if c.kind() == TransportKind::Ble => Some(c),
            Self::Hybrid { ble, .. } => Some(ble),
            _ => None,
        }
    }

    fn capabilities(&self) -> DeviceCapabilities {
        match self {
            Self::Single(c) => c.capabilities(),
            Self::Hybrid { usb, ble } => {
                DeviceCapabilities::merge_hybrid_usb_ble(&usb.capabilities(), &ble.capabilities())
            }
        }
    }

    async fn read_full_state(&self) -> Result<DeviceState, String> {
        match self {
            Self::Single(c) => c.read_full_state().await,
            Self::Hybrid { usb, ble } => {
                let usb_st = usb.read_full_state().await?;
                let ble_st = ble.read_full_state().await?;
                Ok(DeviceState::merge_hybrid_usb_ble(&usb_st, &ble_st))
            }
        }
    }

    async fn poll_live(&self, current: &DeviceState, include_settings: bool) -> PollOutcome {
        match self {
            Self::Single(c) => {
                let mut draft = current.clone();
                match c.read_live_telemetry(&mut draft, include_settings).await {
                    Ok(()) => PollOutcome::Ok(Box::new(draft)),
                    Err(_) => PollOutcome::Disconnected,
                }
            }
            Self::Hybrid { usb, ble } => {
                let mut usb_draft = current.clone();
                if usb.read_live_telemetry(&mut usb_draft, false).await.is_err() {
                    return PollOutcome::Disconnected;
                }
                let mut ble_draft = current.clone();
                if ble
                    .read_live_telemetry(&mut ble_draft, include_settings)
                    .await
                    .is_err()
                {
                    return PollOutcome::BleCompanionLost;
                }
                PollOutcome::Ok(Box::new(DeviceState::merge_hybrid_usb_ble(
                    &usb_draft, &ble_draft,
                )))
            }
        }
    }

    async fn execute(&self, command: &DeviceCommand) -> Result<CommandOutcome, String> {
        match self {
            Self::Single(c) => c.execute(command).await,
            Self::Hybrid { usb, ble } => {
                if command.is_peq_command() {
                    usb.execute(command).await
                } else {
                    ble.execute(command).await
                }
            }
        }
    }

    async fn execute_danger(&self, action: DangerAction) -> Result<(), String> {
        match self {
            Self::Single(c) => c.execute_danger(action).await,
            Self::Hybrid { ble, .. } => ble.execute_danger(action).await,
        }
    }

    fn spawn_disconnect_all(self) {
        tokio::spawn(async move {
            match self {
                Self::Single(c) => {
                    let _ = c.disconnect().await;
                }
                Self::Hybrid { usb, ble } => {
                    let _ = usb.disconnect().await;
                    let _ = ble.disconnect().await;
                }
            }
        });
    }
}

/// Tauri-free desktop Session orchestrator.
///
/// Owns serialized connection transitions, BT ↔ USB auto-switch, concurrent `USB + BLE`
/// hybrid control, stale state handling, race-free telemetry + BLE battery push merging,
/// capability-gated headphone profile application, and confirmed danger actions.
pub struct SessionManager {
    host: Arc<dyn DesktopHost>,
    connector: Arc<dyn DeviceConnector>,
    connection: Mutex<Option<ActiveLink>>,
    connect_lock: Mutex<()>,
    device_state: Mutex<DeviceState>,
    now_playing: Mutex<Option<NowPlayingInfo>>,
    settings: Mutex<AppSettings>,
    watcher: DeviceWatcher,
    ble_listener: Mutex<Option<tokio::task::JoinHandle<()>>>,
    poll_notify: Notify,
    close_to_tray: AtomicBool,
    auto_switch: AtomicBool,
    manual_disconnect: AtomicBool,
    battery_push_gen: AtomicU64,
    last_profile_idx: Mutex<usize>,
    usb_settle_delay: Duration,
}

impl SessionManager {
    pub fn new(
        initial_settings: AppSettings,
        host: Arc<dyn DesktopHost>,
        connector: Arc<dyn DeviceConnector>,
        watcher: DeviceWatcher,
        usb_settle_delay: Duration,
    ) -> Arc<Self> {
        let close_to_tray = AtomicBool::new(initial_settings.close_to_tray);
        let auto_switch = AtomicBool::new(initial_settings.auto_switch);
        protocol_tracer().set_enabled(initial_settings.protocol_inspector_enabled);

        let mut initial_state = DeviceState::default();
        initial_state.sync_derived();

        Arc::new(Self {
            host,
            connector,
            connection: Mutex::new(None),
            connect_lock: Mutex::new(()),
            device_state: Mutex::new(initial_state),
            now_playing: Mutex::new(None),
            settings: Mutex::new(initial_settings),
            watcher,
            ble_listener: Mutex::new(None),
            poll_notify: Notify::new(),
            close_to_tray,
            auto_switch,
            manual_disconnect: AtomicBool::new(false),
            battery_push_gen: AtomicU64::new(0),
            last_profile_idx: Mutex::new(0),
            usb_settle_delay,
        })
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
        let mut st = self.device_state.lock().await.clone();
        st.sync_derived();
        st
    }

    pub async fn get_settings(&self) -> AppSettings {
        self.settings.lock().await.clone()
    }

    pub async fn get_now_playing(&self) -> Option<NowPlayingInfo> {
        self.now_playing.lock().await.clone()
    }

    pub async fn publish_state(&self) -> DeviceState {
        let snapshot = {
            let mut ds = self.device_state.lock().await;
            ds.sync_derived();
            ds.clone()
        };
        let settings = self.settings.lock().await.clone();
        self.host.emit_device_state(&snapshot, &settings);
        snapshot
    }

    pub async fn update_settings(&self, mut next: AppSettings) -> Result<AppSettings, String> {
        let prev = self.settings.lock().await.clone();
        if next.autostart != prev.autostart {
            next.autostart = self.host.apply_autostart(next.autostart)?;
        }

        if next.poll_interval_sec > 0 {
            next.poll_interval_sec = next.poll_interval_sec.clamp(2, 60);
        }

        let shortcuts_changed = next.global_shortcuts_enabled != prev.global_shortcuts_enabled
            || next.shortcut_toggle_gain != prev.shortcut_toggle_gain
            || next.shortcut_cycle_profile != prev.shortcut_cycle_profile;
        if shortcuts_changed {
            self.host.sync_shortcuts(&next)?;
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
        self.host.save_settings(&next);

        let snapshot = self.get_state().await;
        self.host.emit_app_settings(&snapshot, &next);
        self.poll_notify.notify_one();

        Ok(next)
    }

    /// Process a single hardware discovery event from `DeviceWatcher`.
    pub async fn handle_watch_event(self: &Arc<Self>, ev: WatchEvent) {
        if !self.auto_switch.load(Ordering::Relaxed)
            || self.manual_disconnect.load(Ordering::Relaxed)
        {
            if ev == WatchEvent::UsbDetached {
                let usb_link = {
                    let guard = self.connection.lock().await;
                    guard.as_ref().filter(|l| l.is_usb()).cloned()
                };
                if let Some(link) = usb_link {
                    self.handle_usb_detached(&link).await;
                }
            }
            return;
        }

        match ev {
            WatchEvent::UsbAttached => {
                let already_usb = self
                    .connection
                    .lock()
                    .await
                    .as_ref()
                    .map(ActiveLink::is_usb)
                    .unwrap_or(false);
                if !already_usb {
                    if !self.usb_settle_delay.is_zero() {
                        tokio::time::sleep(self.usb_settle_delay).await;
                    }
                    let _ = self.connect_mode(ConnectMode::Usb).await;
                }
            }
            WatchEvent::UsbDetached => {
                let usb_link = {
                    let guard = self.connection.lock().await;
                    guard.as_ref().filter(|l| l.is_usb()).cloned()
                };
                if let Some(link) = usb_link {
                    self.handle_usb_detached(&link).await;
                }
            }
            WatchEvent::BleAvailable => {
                let action = {
                    let guard = self.connection.lock().await;
                    match guard.as_ref() {
                        None => Some(false),
                        Some(ActiveLink::Single(c))
                            if c.kind() == TransportKind::UsbHid
                                && c.capabilities().benefits_from_ble_companion() =>
                        {
                            Some(true)
                        }
                        _ => None,
                    }
                };
                match action {
                    Some(false) => {
                        let _ = self.connect_mode(ConnectMode::Ble).await;
                    }
                    Some(true) => {
                        let _ = self.upgrade_usb_with_ble_companion().await;
                    }
                    None => {}
                }
            }
        }
    }

    /// Run one lightweight live-telemetry poll, preserving any newer asynchronous BLE
    /// battery push that arrived while the poll was in flight.
    pub async fn poll_once(&self, include_settings: bool) {
        let gen_before = self.battery_push_gen.load(Ordering::Acquire);

        let Some(link) = self.connection.lock().await.clone() else {
            return;
        };
        let draft = self.device_state.lock().await.clone();
        match link.poll_live(&draft, include_settings).await {
            PollOutcome::Ok(updated) => {
                let mut updated = *updated;
                let still_current = {
                    let guard = self.connection.lock().await;
                    guard.as_ref().is_some_and(|cur| cur.ptr_eq(&link))
                };
                if !still_current {
                    return;
                }
                let changed = {
                    let mut current = self.device_state.lock().await;
                    let battery_pushed_mid_poll =
                        self.battery_push_gen.load(Ordering::Acquire) != gen_before;
                    if battery_pushed_mid_poll || updated.battery_percent.is_none() {
                        updated.battery_percent = current.battery_percent;
                    }
                    updated.sync_derived();
                    if *current != updated {
                        *current = updated;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    let _ = self.publish_state().await;
                }
            }
            PollOutcome::BleCompanionLost => {
                self.handle_ble_companion_lost(&link, false).await;
            }
            PollOutcome::Disconnected => {
                self.handle_disconnect_for(Some(&link), false).await;
            }
        }
    }

    /// Spawn background watcher consumer, telemetry poller, and Now Playing poller.
    pub fn start_background_tasks(
        self: &Arc<Self>,
        mut watch_rx: mpsc::Receiver<WatchEvent>,
        now_playing_reader: Arc<dyn Fn() -> Option<NowPlayingInfo> + Send + Sync>,
    ) {
        let session_watch = Arc::clone(self);
        tokio::spawn(async move {
            while let Some(ev) = watch_rx.recv().await {
                session_watch.handle_watch_event(ev).await;
            }
        });

        let session_poll = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let interval_sec = session_poll.settings.lock().await.poll_interval_sec;
                if interval_sec == 0 {
                    session_poll.poll_notify.notified().await;
                    continue;
                }

                let window_visible = session_poll.host.is_main_window_visible();
                let effective_sec = if window_visible {
                    interval_sec
                } else {
                    (interval_sec * 3).max(12)
                };

                tokio::select! {
                    _ = session_poll.poll_notify.notified() => continue,
                    _ = tokio::time::sleep(Duration::from_secs(effective_sec)) => {}
                }

                let include_settings = session_poll.host.is_main_window_visible();
                session_poll.poll_once(include_settings).await;
            }
        });

        let session_np = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let enabled = session_np.settings.lock().await.show_now_playing;
                let visible = session_np.host.is_main_window_visible();

                if enabled && visible {
                    let reader = Arc::clone(&now_playing_reader);
                    let next = tokio::task::spawn_blocking(move || reader())
                        .await
                        .ok()
                        .flatten();
                    let changed = {
                        let mut cur = session_np.now_playing.lock().await;
                        if *cur != next {
                            *cur = next.clone();
                            true
                        } else {
                            false
                        }
                    };
                    if changed {
                        session_np.host.emit_now_playing(&next);
                    }
                }
                tokio::time::sleep(Duration::from_secs(4)).await;
            }
        });
    }

    async fn abort_ble_listener(&self) {
        if let Some(handle) = self.ble_listener.lock().await.take() {
            handle.abort();
        }
    }

    fn sync_watcher_flags(&self, link: Option<&ActiveLink>) {
        match link {
            None => {
                self.watcher.set_ble_connected(false);
                self.watcher.set_usb_connected(false);
                self.watcher.set_wants_ble_companion(false);
            }
            Some(ActiveLink::Single(c)) => {
                let is_ble = c.kind() == TransportKind::Ble;
                let wants_ble = !is_ble && c.capabilities().benefits_from_ble_companion();
                self.watcher.set_ble_connected(is_ble);
                self.watcher.set_usb_connected(!is_ble);
                self.watcher.set_wants_ble_companion(wants_ble);
            }
            Some(ActiveLink::Hybrid { .. }) => {
                self.watcher.set_ble_connected(true);
                self.watcher.set_usb_connected(true);
                self.watcher.set_wants_ble_companion(false);
            }
        }
    }

    async fn spawn_ble_listener_for(self: &Arc<Self>, link: &ActiveLink) {
        self.abort_ble_listener().await;
        let Some(ble_conn) = link.ble_connection() else {
            return;
        };
        let (Some(mut bat_rx), Some(mut disc_rx)) = (
            ble_conn.subscribe_ble_battery(),
            ble_conn.subscribe_ble_disconnect(),
        ) else {
            return;
        };

        let session_bg = Arc::clone(self);
        let link_for_listener = link.clone();
        let is_hybrid = link.is_hybrid();
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    recv = bat_rx.recv() => {
                        match recv {
                            Ok(pct) => {
                                session_bg.apply_battery_push(pct).await;
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    changed = disc_rx.changed() => {
                        if changed.is_err() || *disc_rx.borrow() {
                            if is_hybrid {
                                session_bg
                                    .handle_ble_companion_lost(&link_for_listener, true)
                                    .await;
                            } else {
                                session_bg
                                    .handle_disconnect_for(Some(&link_for_listener), true)
                                    .await;
                            }
                            break;
                        }
                    }
                }
            }
        });
        *self.ble_listener.lock().await = Some(handle);
    }

    async fn attach_connection(
        self: &Arc<Self>,
        conn: Box<dyn DeviceConnection>,
    ) -> Result<DeviceState, String> {
        let conn: Arc<dyn DeviceConnection> = Arc::from(conn);
        let mut snapshot = conn.read_full_state().await?;
        snapshot.sync_derived();

        // If switching BT -> USB on a dual-transport DAC (e.g. BTR17) and the existing BLE
        // link is still alive, immediately promote to Hybrid (`USB + BLE`) without dropping BLE.
        let (new_link, final_snapshot, reused_ble) = if conn.kind() == TransportKind::UsbHid
            && conn.capabilities().benefits_from_ble_companion()
        {
            let existing_ble = {
                let guard = self.connection.lock().await;
                match guard.as_ref() {
                    Some(ActiveLink::Single(prev)) if prev.kind() == TransportKind::Ble => {
                        let ble_alive = prev
                            .subscribe_ble_disconnect()
                            .map(|rx| !*rx.borrow())
                            .unwrap_or(true);
                        ble_alive.then(|| Arc::clone(prev))
                    }
                    _ => None,
                }
            };
            if let Some(ble) = existing_ble {
                let ble_snapshot = self.device_state.lock().await.clone();
                let merged = DeviceState::merge_hybrid_usb_ble(&snapshot, &ble_snapshot);
                (
                    ActiveLink::Hybrid {
                        usb: Arc::clone(&conn),
                        ble,
                    },
                    merged,
                    true,
                )
            } else {
                (ActiveLink::Single(Arc::clone(&conn)), snapshot, false)
            }
        } else {
            (ActiveLink::Single(Arc::clone(&conn)), snapshot, false)
        };

        self.install_link(new_link, final_snapshot, reused_ble, true)
            .await
    }

    async fn install_link(
        self: &Arc<Self>,
        link: ActiveLink,
        mut snapshot: DeviceState,
        skip_prev_disconnect: bool,
        apply_auto_profile: bool,
    ) -> Result<DeviceState, String> {
        snapshot.sync_derived();

        let prev = {
            let mut guard = self.connection.lock().await;
            guard.replace(link.clone())
        };
        if !skip_prev_disconnect {
            if let Some(old_link) = prev {
                // Detach teardown so a vanished BLE radio can never block switching to USB or publishing state.
                old_link.spawn_disconnect_all();
            }
        }

        self.manual_disconnect.store(false, Ordering::Relaxed);
        self.sync_watcher_flags(Some(&link));

        {
            let mut ds = self.device_state.lock().await;
            *ds = snapshot;
        }

        self.spawn_ble_listener_for(&link).await;
        self.poll_notify.notify_one();
        let published = self.publish_state().await;

        if apply_auto_profile {
            let is_ble_only = link.kind() == TransportKind::Ble;
            let auto_profile_id = {
                let s = self.settings.lock().await;
                if is_ble_only {
                    s.auto_profile_ble_id.clone()
                } else {
                    s.auto_profile_usb_id.clone()
                }
            };
            if let Some(pid) = auto_profile_id {
                if let Some(profile) = self
                    .host
                    .load_profiles()
                    .into_iter()
                    .find(|p| p.id == pid)
                {
                    if let Ok(after_profile) = self.apply_headphone_profile(profile).await {
                        return Ok(after_profile);
                    }
                }
            }
        }

        Ok(published)
    }

    /// Link a concurrent BLE GATT control channel onto an already-active USB HID session.
    pub async fn upgrade_usb_with_ble_companion(
        self: &Arc<Self>,
    ) -> Result<DeviceState, String> {
        let _connect_guard = self.connect_lock.lock().await;
        let usb = {
            let guard = self.connection.lock().await;
            match guard.as_ref() {
                Some(ActiveLink::Single(c))
                    if c.kind() == TransportKind::UsbHid
                        && c.capabilities().benefits_from_ble_companion() =>
                {
                    Arc::clone(c)
                }
                _ => return Ok(self.get_state().await),
            }
        };

        let ble: Arc<dyn DeviceConnection> =
            Arc::from(self.connector.connect(ConnectMode::Ble).await?);
        let ble_snapshot = match ble.read_full_state().await {
            Ok(st) => st,
            Err(e) => {
                tokio::spawn(async move {
                    let _ = ble.disconnect().await;
                });
                return Err(e);
            }
        };

        // Confirm USB link did not change while BLE was connecting.
        let still_same_usb = {
            let guard = self.connection.lock().await;
            matches!(guard.as_ref(), Some(ActiveLink::Single(cur)) if Arc::ptr_eq(cur, &usb))
        };
        if !still_same_usb {
            tokio::spawn(async move {
                let _ = ble.disconnect().await;
            });
            return Ok(self.get_state().await);
        }

        let usb_snapshot = self.device_state.lock().await.clone();
        let merged = DeviceState::merge_hybrid_usb_ble(&usb_snapshot, &ble_snapshot);
        let hybrid = ActiveLink::Hybrid { usb, ble };
        // Keep USB open (`skip_prev_disconnect = true`) and skip re-applying USB auto-profile.
        self.install_link(hybrid, merged, true, false).await
    }

    /// Apply an asynchronous BLE Battery Service (`0x2A19`) push safely without racing polls.
    pub async fn apply_battery_push(&self, pct: u8) {
        let clamped = pct.min(100);
        self.battery_push_gen.fetch_add(1, Ordering::Release);
        let changed = {
            let mut ds = self.device_state.lock().await;
            if ds.battery_percent != Some(clamped) {
                ds.battery_percent = Some(clamped);
                ds.sync_derived();
                true
            } else {
                false
            }
        };
        if changed {
            let _ = self.publish_state().await;
        }
    }

    /// Gracefully downgrade `Hybrid (USB + BLE)` -> `Single(USB)` when only BLE drops.
    async fn handle_ble_companion_lost(&self, expected: &ActiveLink, from_ble_listener: bool) {
        let (usb, old_ble) = {
            let mut guard = self.connection.lock().await;
            if !guard.as_ref().is_some_and(|cur| cur.ptr_eq(expected)) {
                return;
            }
            match guard.take() {
                Some(ActiveLink::Hybrid { usb, ble }) => {
                    *guard = Some(ActiveLink::Single(Arc::clone(&usb)));
                    (usb, ble)
                }
                other => {
                    *guard = other;
                    return;
                }
            }
        };

        if !from_ble_listener {
            self.abort_ble_listener().await;
        }

        tokio::spawn(async move {
            let _ = old_ble.disconnect().await;
        });

        let usb_only_link = ActiveLink::Single(Arc::clone(&usb));
        self.sync_watcher_flags(Some(&usb_only_link));

        // Refresh USB-only snapshot (or downgrade capabilities immediately if read fails).
        let downgraded = match usb.read_full_state().await {
            Ok(mut st) => {
                st.sync_derived();
                st
            }
            Err(_) => {
                let mut ds = self.device_state.lock().await.clone();
                ds.ble_control_linked = false;
                ds.capabilities = Some(usb.capabilities());
                ds.sync_derived();
                ds
            }
        };
        {
            let mut ds = self.device_state.lock().await;
            *ds = downgraded;
        }
        let _ = self.publish_state().await;
    }

    /// Handle USB detachment: for `Hybrid (USB + BLE)` promote the surviving BLE link if alive;
    /// otherwise mark disconnected/stale and trigger immediate discovery.
    async fn handle_usb_detached(self: &Arc<Self>, expected: &ActiveLink) {
        if let ActiveLink::Hybrid { usb, ble } = expected {
            let _connect_guard = self.connect_lock.lock().await;
            let still_current = {
                let guard = self.connection.lock().await;
                guard.as_ref().is_some_and(|cur| cur.ptr_eq(expected))
            };
            if !still_current {
                return;
            }

            let usb_to_drop = Arc::clone(usb);
            tokio::spawn(async move {
                let _ = usb_to_drop.disconnect().await;
            });

            if self.auto_switch.load(Ordering::Relaxed)
                && !self.manual_disconnect.load(Ordering::Relaxed)
            {
                if let Ok(ble_snapshot) = ble.read_full_state().await {
                    let ble_only = ActiveLink::Single(Arc::clone(ble));
                    let _ = self
                        .install_link(ble_only, ble_snapshot, true, true)
                        .await;
                    return;
                }
            }
        }

        self.handle_disconnect_for(Some(expected), false).await;
    }

    async fn handle_disconnect_for(&self, expected: Option<&ActiveLink>, from_ble_listener: bool) {
        let prev = {
            let mut guard = self.connection.lock().await;
            if let Some(exp) = expected {
                if !guard.as_ref().is_some_and(|cur| cur.ptr_eq(exp)) {
                    // Connection already replaced (e.g., BLE -> USB switch) or already cleared.
                    return;
                }
            }
            guard.take()
        };

        if !from_ble_listener {
            // Never abort ourselves when invoked from the ble_listener task itself.
            self.abort_ble_listener().await;
        }

        self.sync_watcher_flags(None);

        {
            let mut ds = self.device_state.lock().await;
            ds.mark_stale();
        }
        let _ = self.publish_state().await;

        if self.auto_switch.load(Ordering::Relaxed)
            && !self.manual_disconnect.load(Ordering::Relaxed)
        {
            self.watcher.trigger_immediate_scan();
        }

        if let Some(old_link) = prev {
            old_link.spawn_disconnect_all();
        }
    }

    /// Connect (serialized via `connect_lock` so watcher + manual connect cannot race).
    pub async fn connect_mode(self: &Arc<Self>, mode: ConnectMode) -> Result<DeviceState, String> {
        let _connect_guard = self.connect_lock.lock().await;
        self.manual_disconnect.store(false, Ordering::Relaxed);
        let conn = self.connector.connect(mode).await?;
        self.attach_connection(conn).await
    }

    pub async fn disconnect_manual(&self) -> Result<DeviceState, String> {
        let _connect_guard = self.connect_lock.lock().await;
        self.manual_disconnect.store(true, Ordering::Relaxed);
        self.abort_ble_listener().await;
        let prev = self.connection.lock().await.take();
        self.sync_watcher_flags(None);

        {
            let mut ds = self.device_state.lock().await;
            *ds = DeviceState::default();
            ds.sync_derived();
        }
        if let Some(old_link) = prev {
            old_link.spawn_disconnect_all();
        }
        Ok(self.publish_state().await)
    }

    pub async fn refresh_full(&self) -> Result<DeviceState, String> {
        let Some(link) = self.connection.lock().await.clone() else {
            return Ok(self.get_state().await);
        };
        let res = link.read_full_state().await;

        match res {
            Ok(mut snapshot) => {
                let still_current = {
                    let guard = self.connection.lock().await;
                    guard.as_ref().is_some_and(|cur| cur.ptr_eq(&link))
                };
                if !still_current {
                    return Ok(self.get_state().await);
                }
                snapshot.sync_derived();
                *self.device_state.lock().await = snapshot;
                Ok(self.publish_state().await)
            }
            Err(e) => {
                if link.is_hybrid() {
                    // If BLE side-channel failed during refresh while USB is still alive, downgrade.
                    if let ActiveLink::Hybrid { usb, .. } = &link {
                        if usb.read_full_state().await.is_ok() {
                            self.handle_ble_companion_lost(&link, false).await;
                            return Ok(self.get_state().await);
                        }
                    }
                }
                self.handle_disconnect_for(Some(&link), false).await;
                Err(e)
            }
        }
    }

    pub async fn execute_command(&self, command: DeviceCommand) -> Result<DeviceState, String> {
        let link = self
            .connection
            .lock()
            .await
            .clone()
            .ok_or("Not connected")?;
        let outcome = link.execute(&command).await?;
        let still_current = {
            let guard = self.connection.lock().await;
            guard.as_ref().is_some_and(|cur| cur.ptr_eq(&link))
        };
        if still_current {
            let mut ds = self.device_state.lock().await;
            outcome.apply_to(&mut ds);
        }
        Ok(self.publish_state().await)
    }

    pub async fn step_volume(&self, delta: i16) -> Result<DeviceState, String> {
        let (current, max_v) = {
            let ds = self.device_state.lock().await;
            let max_v = ds.volume_steps.map(|s| s.max_volume()).unwrap_or(60) as i16;
            (ds.volume.unwrap_or(0) as i16, max_v)
        };
        let next = (current + delta).clamp(0, max_v) as u8;
        self.execute_command(DeviceCommand::SetVolume { value: next })
            .await
    }

    pub async fn toggle_gain(&self) -> Result<DeviceState, String> {
        let next = {
            let ds = self.device_state.lock().await;
            if ds.gain == Some(GainLevel::High) {
                GainLevel::Low
            } else {
                GainLevel::High
            }
        };
        self.execute_command(DeviceCommand::SetGain { gain: next })
            .await
    }

    pub async fn select_eq_preset_from_tray(&self, preset_id: u8) -> Result<DeviceState, String> {
        let (has_eq_switch, eq_was_off) = {
            let ds = self.device_state.lock().await;
            (
                ds.capabilities.as_ref().is_some_and(|c| c.has_eq_switch),
                ds.eq_enabled == Some(false),
            )
        };
        if has_eq_switch && eq_was_off {
            let _ = self
                .execute_command(DeviceCommand::SetEqEnabled { enabled: true })
                .await;
        }
        self.execute_command(DeviceCommand::SetEqPreset { id: preset_id })
            .await
    }

    /// Apply a saved headphone profile gated strictly on active `DeviceCapabilities`.
    pub async fn apply_headphone_profile(
        &self,
        profile: HeadphoneProfile,
    ) -> Result<DeviceState, String> {
        let caps = {
            let guard = self.connection.lock().await;
            let conn = guard.as_ref().ok_or("Not connected")?;
            conn.capabilities()
        };

        if caps.has_gain {
            if let Some(gain) = profile.gain {
                let _ = self.execute_command(DeviceCommand::SetGain { gain }).await;
            }
        }
        if caps.has_dac_filter {
            if let Some(filter_id) = profile.dac_filter {
                let _ = self
                    .execute_command(DeviceCommand::SetDacFilter { id: filter_id })
                    .await;
            }
        }

        self.execute_command(DeviceCommand::ApplyPeqBands {
            master_gain_db: profile.master_gain_db,
            bands: profile.bands,
        })
        .await
    }

    pub async fn cycle_next_profile(&self) -> Result<DeviceState, String> {
        let list = self.host.load_profiles();
        if list.is_empty() {
            return Err("No saved headphone profiles to cycle".into());
        }
        let chosen = {
            let mut idx = self.last_profile_idx.lock().await;
            let pos = *idx % list.len();
            *idx = (pos + 1) % list.len();
            list[pos].clone()
        };
        self.apply_headphone_profile(chosen).await
    }

    pub async fn danger_action(
        &self,
        action: DangerAction,
        confirm_token: &str,
    ) -> Result<DeviceState, String> {
        if confirm_token != "CONFIRM" {
            return Err("Confirmation required for destructive action".into());
        }
        let conn = self
            .connection
            .lock()
            .await
            .clone()
            .ok_or("Not connected")?;
        conn.execute_danger(action).await?;
        if action.disconnects_device() {
            return self.disconnect_manual().await;
        }
        Ok(self.publish_state().await)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use dacpilot_protocol::default_flat_bands;
    use dacpilot_transport::{PresenceProbe, TransportError, WatcherTiming};

    use super::*;

    struct NoopProbe;
    impl PresenceProbe for NoopProbe {
        fn is_usb_present(&self) -> BoxFuture<'_, bool> {
            Box::pin(async { false })
        }
        fn probe_ble(&self, _: Duration) -> BoxFuture<'_, Result<bool, TransportError>> {
            Box::pin(async { Ok(false) })
        }
    }

    struct FakeHost {
        emitted_states: StdMutex<Vec<DeviceState>>,
        profiles: StdMutex<Vec<HeadphoneProfile>>,
        saved_settings: StdMutex<Vec<AppSettings>>,
    }

    impl FakeHost {
        fn new(profiles: Vec<HeadphoneProfile>) -> Arc<Self> {
            Arc::new(Self {
                emitted_states: StdMutex::new(Vec::new()),
                profiles: StdMutex::new(profiles),
                saved_settings: StdMutex::new(Vec::new()),
            })
        }
    }

    impl DesktopHost for FakeHost {
        fn emit_device_state(&self, state: &DeviceState, _settings: &AppSettings) {
            self.emitted_states.lock().unwrap().push(state.clone());
        }
        fn emit_app_settings(&self, _state: &DeviceState, _settings: &AppSettings) {}
        fn emit_now_playing(&self, _now_playing: &Option<NowPlayingInfo>) {}
        fn save_settings(&self, settings: &AppSettings) {
            self.saved_settings.lock().unwrap().push(settings.clone());
        }
        fn apply_autostart(&self, enabled: bool) -> Result<bool, String> {
            Ok(enabled)
        }
        fn sync_shortcuts(&self, _settings: &AppSettings) -> Result<(), String> {
            Ok(())
        }
        fn load_profiles(&self) -> Vec<HeadphoneProfile> {
            self.profiles.lock().unwrap().clone()
        }
        fn is_main_window_visible(&self) -> bool {
            true
        }
    }

    type PollHook = Arc<dyn Fn(&mut DeviceState) + Send + Sync>;

    struct FakeConnection {
        kind: TransportKind,
        caps: DeviceCapabilities,
        initial: DeviceState,
        executed: Arc<StdMutex<Vec<DeviceCommand>>>,
        dangers: Arc<StdMutex<Vec<DangerAction>>>,
        bat_tx: broadcast::Sender<u8>,
        _disc_tx: watch::Sender<bool>,
        disc_rx: watch::Receiver<bool>,
        poll_hook: Option<PollHook>,
    }

    impl DeviceConnection for FakeConnection {
        fn kind(&self) -> TransportKind {
            self.kind
        }
        fn capabilities(&self) -> DeviceCapabilities {
            self.caps.clone()
        }
        fn read_full_state(&self) -> BoxFuture<'_, Result<DeviceState, String>> {
            let st = self.initial.clone();
            Box::pin(async move { Ok(st) })
        }
        fn read_live_telemetry<'a>(
            &'a self,
            state: &'a mut DeviceState,
            _include_settings: bool,
        ) -> BoxFuture<'a, Result<(), String>> {
            let hook = self.poll_hook.clone();
            Box::pin(async move {
                if let Some(cb) = hook {
                    cb(state);
                }
                Ok(())
            })
        }
        fn execute<'a>(
            &'a self,
            command: &'a DeviceCommand,
        ) -> BoxFuture<'a, Result<CommandOutcome, String>> {
            let normalized = command
                .clone()
                .prepare(&self.caps)
                .map_err(|e| e.to_string());
            let executed = Arc::clone(&self.executed);
            Box::pin(async move {
                let normalized = normalized?;
                executed.lock().unwrap().push(normalized.clone());
                Ok(CommandOutcome {
                    normalized,
                    synced_peq: None,
                })
            })
        }
        fn execute_danger(&self, action: DangerAction) -> BoxFuture<'_, Result<(), String>> {
            self.dangers.lock().unwrap().push(action);
            Box::pin(async { Ok(()) })
        }
        fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>> {
            (self.kind == TransportKind::Ble).then(|| self.bat_tx.subscribe())
        }
        fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>> {
            (self.kind == TransportKind::Ble).then(|| self.disc_rx.clone())
        }
        fn disconnect(&self) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    type ConnFactory = Box<dyn Fn(ConnectMode) -> Result<Box<dyn DeviceConnection>, String> + Send + Sync>;

    struct FakeConnector {
        connect_calls: StdMutex<Vec<ConnectMode>>,
        factory: ConnFactory,
    }

    impl FakeConnector {
        fn new(
            factory: impl Fn(ConnectMode) -> Result<Box<dyn DeviceConnection>, String>
                + Send
                + Sync
                + 'static,
        ) -> Arc<Self> {
            Arc::new(Self {
                connect_calls: StdMutex::new(Vec::new()),
                factory: Box::new(factory),
            })
        }
    }

    impl DeviceConnector for FakeConnector {
        fn connect(
            &self,
            mode: ConnectMode,
        ) -> BoxFuture<'_, Result<Box<dyn DeviceConnection>, String>> {
            self.connect_calls.lock().unwrap().push(mode);
            let res = (self.factory)(mode);
            Box::pin(async move { res })
        }
    }

    fn test_watcher() -> DeviceWatcher {
        let (watcher, _rx) = DeviceWatcher::start_with_probe(
            false,
            Arc::new(NoopProbe),
            WatcherTiming::default(),
        );
        watcher
    }

    #[tokio::test]
    async fn poll_once_never_clobbers_mid_poll_ble_battery_push() {
        let (bat_tx, _) = broadcast::channel(8);
        let (_disc_tx, disc_rx) = watch::channel(false);

        let host = FakeHost::new(vec![]);
        let poll_notify_start = Arc::new(Notify::new());
        let poll_resume = Arc::new(Notify::new());
        let p_start = Arc::clone(&poll_notify_start);
        let p_resume = Arc::clone(&poll_resume);

        // Custom connection whose read_live_telemetry pauses mid-poll so a battery push arrives
        struct SlowPollConn {
            bat_tx: broadcast::Sender<u8>,
            disc_rx: watch::Receiver<bool>,
            start: Arc<Notify>,
            resume: Arc<Notify>,
        }
        impl DeviceConnection for SlowPollConn {
            fn kind(&self) -> TransportKind {
                TransportKind::Ble
            }
            fn capabilities(&self) -> DeviceCapabilities {
                DeviceCapabilities::btr17_ble()
            }
            fn read_full_state(&self) -> BoxFuture<'_, Result<DeviceState, String>> {
                Box::pin(async {
                    Ok(DeviceState {
                        connected: true,
                        transport: Some(TransportKind::Ble),
                        model: "FiiO BTR17".into(),
                        battery_percent: Some(80),
                        volume: Some(30),
                        capabilities: Some(DeviceCapabilities::btr17_ble()),
                        ..Default::default()
                    })
                })
            }
            fn read_live_telemetry<'a>(
                &'a self,
                state: &'a mut DeviceState,
                _include_settings: bool,
            ) -> BoxFuture<'a, Result<(), String>> {
                Box::pin(async move {
                    self.start.notify_one();
                    self.resume.notified().await;
                    // Poll only updates volume; draft still holds stale battery_percent = Some(80)!
                    state.volume = Some(35);
                    Ok(())
                })
            }
            fn execute<'a>(
                &'a self,
                _: &'a DeviceCommand,
            ) -> BoxFuture<'a, Result<CommandOutcome, String>> {
                Box::pin(async { Err("unused".into()) })
            }
            fn execute_danger(&self, _: DangerAction) -> BoxFuture<'_, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
            fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>> {
                Some(self.bat_tx.subscribe())
            }
            fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>> {
                Some(self.disc_rx.clone())
            }
            fn disconnect(&self) -> BoxFuture<'_, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
        }

        let connector = FakeConnector::new(move |_| {
            Ok(Box::new(SlowPollConn {
                bat_tx: bat_tx.clone(),
                disc_rx: disc_rx.clone(),
                start: Arc::clone(&p_start),
                resume: Arc::clone(&p_resume),
            }))
        });

        let session = SessionManager::new(
            AppSettings::default(),
            host,
            connector,
            test_watcher(),
            Duration::ZERO,
        );
        session.connect_mode(ConnectMode::Ble).await.unwrap();

        let s_poll = Arc::clone(&session);
        let poll_task = tokio::spawn(async move {
            s_poll.poll_once(true).await;
        });

        poll_notify_start.notified().await;
        // Mid-poll BLE 0x2A19 push updates battery to 79%
        session.apply_battery_push(79).await;
        poll_resume.notify_one();
        poll_task.await.unwrap();

        let final_state = session.get_state().await;
        assert_eq!(final_state.volume, Some(35));
        assert_eq!(
            final_state.battery_percent,
            Some(79),
            "stale poll draft must never clobber fresher BLE battery push"
        );
    }

    #[tokio::test]
    async fn bt_to_usb_switch_usb_detach_stale_and_manual_disconnect_suppression() {
        let executed = Arc::new(StdMutex::new(Vec::new()));
        let dangers = Arc::new(StdMutex::new(Vec::new()));
        let host = FakeHost::new(vec![]);
        let exec_c = Arc::clone(&executed);
        let dang_c = Arc::clone(&dangers);

        let connector = FakeConnector::new(move |mode| {
            let (bat_tx, _) = broadcast::channel(4);
            let (disc_tx, disc_rx) = watch::channel(false);
            let is_usb = mode == ConnectMode::Usb;
            let caps = if is_usb {
                DeviceCapabilities::btr17_usb()
            } else {
                DeviceCapabilities::btr17_ble()
            };
            Ok(Box::new(FakeConnection {
                kind: if is_usb {
                    TransportKind::UsbHid
                } else {
                    TransportKind::Ble
                },
                caps: caps.clone(),
                initial: DeviceState {
                    connected: true,
                    transport: Some(if is_usb {
                        TransportKind::UsbHid
                    } else {
                        TransportKind::Ble
                    }),
                    model: "FiiO BTR17".into(),
                    capabilities: Some(caps),
                    ..Default::default()
                },
                executed: Arc::clone(&exec_c),
                dangers: Arc::clone(&dang_c),
                bat_tx,
                _disc_tx: disc_tx,
                disc_rx,
                poll_hook: None,
            }))
        });

        let session = SessionManager::new(
            AppSettings::default(),
            host,
            connector.clone(),
            test_watcher(),
            Duration::ZERO,
        );

        // Start on BLE
        let st = session.connect_mode(ConnectMode::Ble).await.unwrap();
        assert_eq!(st.transport, Some(TransportKind::Ble));

        // Physical switch moves to USB while BLE stays alive -> promotes directly to Hybrid USB + BLE
        session.handle_watch_event(WatchEvent::UsbAttached).await;
        let hybrid = session.get_state().await;
        assert_eq!(hybrid.transport, Some(TransportKind::UsbHid));
        assert!(hybrid.ble_control_linked);

        // USB detached from Hybrid while BLE is alive -> seamlessly falls back to BLE
        session.handle_watch_event(WatchEvent::UsbDetached).await;
        let back_to_ble = session.get_state().await;
        assert!(back_to_ble.connected);
        assert_eq!(back_to_ble.transport, Some(TransportKind::Ble));
        assert!(!back_to_ble.ble_control_linked);

        // Disconnect manually then connect standalone USB -> UsbDetached marks stale -> BleAvailable reconnects
        session.disconnect_manual().await.unwrap();
        session.connect_mode(ConnectMode::Usb).await.unwrap();
        session.handle_watch_event(WatchEvent::UsbDetached).await;
        let stale = session.get_state().await;
        assert!(!stale.connected);
        assert!(stale.stale);

        session.handle_watch_event(WatchEvent::BleAvailable).await;
        assert_eq!(session.get_state().await.transport, Some(TransportKind::Ble));

        // Manual disconnect suppresses subsequent auto-switch events
        let after_disc = session.disconnect_manual().await.unwrap();
        assert!(!after_disc.connected);
        assert!(!after_disc.stale);

        let calls_before = connector.connect_calls.lock().unwrap().len();
        session.handle_watch_event(WatchEvent::BleAvailable).await;
        session.handle_watch_event(WatchEvent::UsbAttached).await;
        assert_eq!(connector.connect_calls.lock().unwrap().len(), calls_before);
    }

    #[tokio::test]
    async fn apply_profile_respects_usb_dongle_capabilities_and_danger_requires_confirm() {
        let executed = Arc::new(StdMutex::new(Vec::new()));
        let dangers = Arc::new(StdMutex::new(Vec::new()));
        let profile = HeadphoneProfile {
            id: "hd600".into(),
            name: "HD600".into(),
            master_gain_db: -2.0,
            bands: default_flat_bands(),
            gain: Some(GainLevel::High),
            dac_filter: Some(3),
        };
        let host = FakeHost::new(vec![profile.clone()]);
        let exec_c = Arc::clone(&executed);
        let dang_c = Arc::clone(&dangers);

        // Simulate KA17 USB-only dongle with gain + dac_filter + peq
        let connector = FakeConnector::new(move |_| {
            let (bat_tx, _) = broadcast::channel(4);
            let (disc_tx, disc_rx) = watch::channel(false);
            let caps = DeviceCapabilities::usb_dongle_full(10, true);
            Ok(Box::new(FakeConnection {
                kind: TransportKind::UsbHid,
                caps: caps.clone(),
                initial: DeviceState {
                    connected: true,
                    driver_id: Some("fiio-ka17".into()),
                    transport: Some(TransportKind::UsbHid),
                    model: "FiiO KA17".into(),
                    capabilities: Some(caps),
                    ..Default::default()
                },
                executed: Arc::clone(&exec_c),
                dangers: Arc::clone(&dang_c),
                bat_tx,
                _disc_tx: disc_tx,
                disc_rx,
                poll_hook: None,
            }))
        });

        let session = SessionManager::new(
            AppSettings::default(),
            host,
            connector,
            test_watcher(),
            Duration::ZERO,
        );
        session.connect_mode(ConnectMode::Usb).await.unwrap();

        let updated = session.apply_headphone_profile(profile).await.unwrap();
        assert_eq!(updated.gain, Some(GainLevel::High));
        assert_eq!(updated.dac_filter, Some(3));
        assert_eq!(updated.master_gain_db, Some(-2.0));

        // Danger action without CONFIRM is rejected
        assert!(session
            .danger_action(DangerAction::PowerOff, "NOPE")
            .await
            .is_err());
        assert!(dangers.lock().unwrap().is_empty());

        // Confirmed PowerOff executes and disconnects
        let after_off = session
            .danger_action(DangerAction::PowerOff, "CONFIRM")
            .await
            .unwrap();
        assert_eq!(*dangers.lock().unwrap(), vec![DangerAction::PowerOff]);
        assert!(!after_off.connected);
    }

    #[tokio::test]
    async fn ble_listener_disconnect_marks_stale_without_self_abort() {
        let host = FakeHost::new(vec![]);
        let (bat_tx, _) = broadcast::channel(4);
        let (disc_tx, disc_rx) = watch::channel(false);
        let hang_disconnect = Arc::new(Notify::new());
        let hang_c = Arc::clone(&hang_disconnect);

        struct HangingDisconnectBle {
            bat_tx: broadcast::Sender<u8>,
            disc_rx: watch::Receiver<bool>,
            hang: Arc<Notify>,
        }
        impl DeviceConnection for HangingDisconnectBle {
            fn kind(&self) -> TransportKind {
                TransportKind::Ble
            }
            fn capabilities(&self) -> DeviceCapabilities {
                DeviceCapabilities::btr17_ble()
            }
            fn read_full_state(&self) -> BoxFuture<'_, Result<DeviceState, String>> {
                Box::pin(async {
                    Ok(DeviceState {
                        connected: true,
                        transport: Some(TransportKind::Ble),
                        model: "FiiO BTR17".into(),
                        capabilities: Some(DeviceCapabilities::btr17_ble()),
                        ..Default::default()
                    })
                })
            }
            fn read_live_telemetry<'a>(
                &'a self,
                _: &'a mut DeviceState,
                _: bool,
            ) -> BoxFuture<'a, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
            fn execute<'a>(
                &'a self,
                _: &'a DeviceCommand,
            ) -> BoxFuture<'a, Result<CommandOutcome, String>> {
                Box::pin(async { Err("unused".into()) })
            }
            fn execute_danger(&self, _: DangerAction) -> BoxFuture<'_, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
            fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>> {
                Some(self.bat_tx.subscribe())
            }
            fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>> {
                Some(self.disc_rx.clone())
            }
            fn disconnect(&self) -> BoxFuture<'_, Result<(), String>> {
                let hang = Arc::clone(&self.hang);
                Box::pin(async move {
                    hang.notified().await;
                    Ok(())
                })
            }
        }

        let connector = FakeConnector::new(move |_| {
            Ok(Box::new(HangingDisconnectBle {
                bat_tx: bat_tx.clone(),
                disc_rx: disc_rx.clone(),
                hang: Arc::clone(&hang_c),
            }))
        });

        let session = SessionManager::new(
            AppSettings::default(),
            host.clone(),
            connector,
            test_watcher(),
            Duration::ZERO,
        );
        session.connect_mode(ConnectMode::Ble).await.unwrap();

        // Simulate BTR17 BLE GATT notification stream closing when switched to PC/USB
        disc_tx.send(true).unwrap();

        // Poll until the ble_listener task finishes marking state stale & publishing
        let became_stale = tokio::time::timeout(Duration::from_millis(300), async {
            loop {
                let st = session.get_state().await;
                if !st.connected && st.stale {
                    return st;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("ble_listener must mark state stale without self-aborting or blocking on disconnect()");

        assert!(!became_stale.connected);
        assert!(became_stale.stale);
        let emitted = host.emitted_states.lock().unwrap();
        assert!(emitted.last().is_some_and(|s| !s.connected && s.stale));
    }

    #[tokio::test]
    async fn bt_to_usb_switch_succeeds_during_in_flight_ble_poll_and_hanging_disconnect() {
        let host = FakeHost::new(vec![]);
        let poll_started = Arc::new(Notify::new());
        let poll_fail = Arc::new(Notify::new());
        let hang_disconnect = Arc::new(Notify::new());

        let p_start = Arc::clone(&poll_started);
        let p_fail = Arc::clone(&poll_fail);
        let h_disc = Arc::clone(&hang_disconnect);

        struct StallingBleConn {
            bat_tx: broadcast::Sender<u8>,
            _disc_tx: watch::Sender<bool>,
            disc_rx: watch::Receiver<bool>,
            poll_started: Arc<Notify>,
            poll_fail: Arc<Notify>,
            hang_disconnect: Arc<Notify>,
        }
        impl DeviceConnection for StallingBleConn {
            fn kind(&self) -> TransportKind {
                TransportKind::Ble
            }
            fn capabilities(&self) -> DeviceCapabilities {
                DeviceCapabilities::btr17_ble()
            }
            fn read_full_state(&self) -> BoxFuture<'_, Result<DeviceState, String>> {
                Box::pin(async {
                    Ok(DeviceState {
                        connected: true,
                        transport: Some(TransportKind::Ble),
                        model: "FiiO BTR17".into(),
                        capabilities: Some(DeviceCapabilities::btr17_ble()),
                        ..Default::default()
                    })
                })
            }
            fn read_live_telemetry<'a>(
                &'a self,
                _: &'a mut DeviceState,
                _: bool,
            ) -> BoxFuture<'a, Result<(), String>> {
                Box::pin(async move {
                    self.poll_started.notify_one();
                    self.poll_fail.notified().await;
                    Err("BLE peripheral disconnected".into())
                })
            }
            fn execute<'a>(
                &'a self,
                _: &'a DeviceCommand,
            ) -> BoxFuture<'a, Result<CommandOutcome, String>> {
                Box::pin(async { Err("unused".into()) })
            }
            fn execute_danger(&self, _: DangerAction) -> BoxFuture<'_, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
            fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>> {
                Some(self.bat_tx.subscribe())
            }
            fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>> {
                Some(self.disc_rx.clone())
            }
            fn disconnect(&self) -> BoxFuture<'_, Result<(), String>> {
                let hang = Arc::clone(&self.hang_disconnect);
                Box::pin(async move {
                    hang.notified().await;
                    Ok(())
                })
            }
        }

        let connector = FakeConnector::new(move |mode| {
            let (bat_tx, _) = broadcast::channel(4);
            let (disc_tx, disc_rx) = watch::channel(false);
            if mode == ConnectMode::Usb {
                let caps = DeviceCapabilities::btr17_usb();
                Ok(Box::new(FakeConnection {
                    kind: TransportKind::UsbHid,
                    caps: caps.clone(),
                    initial: DeviceState {
                        connected: true,
                        transport: Some(TransportKind::UsbHid),
                        model: "FiiO BTR17".into(),
                        capabilities: Some(caps),
                        ..Default::default()
                    },
                    executed: Arc::new(StdMutex::new(Vec::new())),
                    dangers: Arc::new(StdMutex::new(Vec::new())),
                    bat_tx,
                    _disc_tx: disc_tx,
                    disc_rx,
                    poll_hook: None,
                }))
            } else {
                Ok(Box::new(StallingBleConn {
                    bat_tx,
                    _disc_tx: disc_tx,
                    disc_rx,
                    poll_started: Arc::clone(&p_start),
                    poll_fail: Arc::clone(&p_fail),
                    hang_disconnect: Arc::clone(&h_disc),
                }))
            }
        });

        let session = SessionManager::new(
            AppSettings::default(),
            host.clone(),
            connector,
            test_watcher(),
            Duration::ZERO,
        );
        session.connect_mode(ConnectMode::Ble).await.unwrap();

        // Start a BLE telemetry poll that blocks mid-flight while physical switch moves BT -> PC
        let s_poll = Arc::clone(&session);
        let poll_task = tokio::spawn(async move {
            s_poll.poll_once(true).await;
        });
        poll_started.notified().await;

        // UsbAttached must switch to USB immediately without waiting for the dead BLE poll or disconnect()
        tokio::time::timeout(
            Duration::from_millis(300),
            session.handle_watch_event(WatchEvent::UsbAttached),
        )
        .await
        .expect("BT -> USB switch must not block on in-flight BLE poll or hanging BLE disconnect()");

        let usb_state = session.get_state().await;
        assert!(usb_state.connected);
        assert_eq!(usb_state.transport, Some(TransportKind::UsbHid));

        // Now let the stale BLE poll fail; it must NOT tear down the newly attached USB connection
        poll_fail.notify_one();
        poll_task.await.unwrap();

        let after_stale_poll = session.get_state().await;
        assert!(
            after_stale_poll.connected && after_stale_poll.transport == Some(TransportKind::UsbHid),
            "stale BLE poll failure must not clobber or disconnect the new USB session"
        );
    }

    #[tokio::test]
    async fn hybrid_usb_ble_upgrades_routes_commands_and_handles_ble_downgrade() {
        let usb_exec = Arc::new(StdMutex::new(Vec::new()));
        let ble_exec = Arc::new(StdMutex::new(Vec::new()));
        let ble_disc_tx_slot: Arc<StdMutex<Option<watch::Sender<bool>>>> =
            Arc::new(StdMutex::new(None));

        let host = FakeHost::new(vec![]);
        let usb_exec_c = Arc::clone(&usb_exec);
        let ble_exec_c = Arc::clone(&ble_exec);
        let disc_slot_c = Arc::clone(&ble_disc_tx_slot);

        let connector = FakeConnector::new(move |mode| {
            let (bat_tx, _) = broadcast::channel(4);
            let (disc_tx, disc_rx) = watch::channel(false);
            if mode == ConnectMode::Usb {
                let caps = DeviceCapabilities::btr17_usb();
                Ok(Box::new(FakeConnection {
                    kind: TransportKind::UsbHid,
                    caps: caps.clone(),
                    initial: DeviceState {
                        connected: true,
                        driver_id: Some("fiio-btr17".into()),
                        transport: Some(TransportKind::UsbHid),
                        model: "FiiO BTR17".into(),
                        eq_enabled: Some(false),
                        eq_preset: Some(0),
                        capabilities: Some(caps),
                        ..Default::default()
                    },
                    executed: Arc::clone(&usb_exec_c),
                    dangers: Arc::new(StdMutex::new(Vec::new())),
                    bat_tx,
                    _disc_tx: disc_tx,
                    disc_rx,
                    poll_hook: None,
                }))
            } else {
                *disc_slot_c.lock().unwrap() = Some(disc_tx.clone());
                let caps = DeviceCapabilities::btr17_ble();
                Ok(Box::new(FakeConnection {
                    kind: TransportKind::Ble,
                    caps: caps.clone(),
                    initial: DeviceState {
                        connected: true,
                        driver_id: Some("fiio-btr17".into()),
                        transport: Some(TransportKind::Ble),
                        model: "FiiO BTR17".into(),
                        firmware_version: Some("1.28".into()),
                        battery_percent: Some(80),
                        volume: Some(54),
                        dac_filter: Some(0),
                        brightness: Some(5),
                        eq_enabled: Some(true),
                        eq_preset: Some(160),
                        capabilities: Some(caps),
                        ..Default::default()
                    },
                    executed: Arc::clone(&ble_exec_c),
                    dangers: Arc::new(StdMutex::new(Vec::new())),
                    bat_tx,
                    _disc_tx: disc_tx,
                    disc_rx,
                    poll_hook: None,
                }))
            }
        });

        let session = SessionManager::new(
            AppSettings::default(),
            host,
            connector,
            test_watcher(),
            Duration::ZERO,
        );

        // 1. Start in standalone USB mode
        let usb_only = session.connect_mode(ConnectMode::Usb).await.unwrap();
        assert_eq!(usb_only.transport, Some(TransportKind::UsbHid));
        assert!(!usb_only.ble_control_linked);
        assert!(!usb_only.display.sections.device_tab);

        // 2. BleAvailable upgrades the active USB session to Hybrid (`USB + BLE`)
        session.handle_watch_event(WatchEvent::BleAvailable).await;
        let hybrid = session.get_state().await;
        assert_eq!(hybrid.transport, Some(TransportKind::UsbHid));
        assert!(hybrid.ble_control_linked);
        assert_eq!(hybrid.battery_percent, Some(80));
        assert_eq!(hybrid.volume, Some(54));
        assert_eq!(hybrid.eq_preset, Some(0), "USB owns UAC PEQ preset");
        assert!(hybrid.display.sections.device_tab);

        // 3. Command routing: DAC Filter & Brightness -> BLE; UAC PEQ Preset & Save -> USB
        session
            .execute_command(DeviceCommand::SetDacFilter { id: 3 })
            .await
            .unwrap();
        session
            .execute_command(DeviceCommand::SetEqPreset { id: 160 })
            .await
            .unwrap();
        session
            .execute_command(DeviceCommand::SaveUsbPeq)
            .await
            .unwrap();

        let profile = HeadphoneProfile {
            id: "hd600".into(),
            name: "HD600".into(),
            master_gain_db: -1.5,
            bands: default_flat_bands(),
            gain: Some(GainLevel::High),
            dac_filter: Some(2),
        };
        session.apply_headphone_profile(profile).await.unwrap();

        {
            let ble_cmds = ble_exec.lock().unwrap();
            let usb_cmds = usb_exec.lock().unwrap();
            assert!(ble_cmds.iter().any(|c| matches!(c, DeviceCommand::SetDacFilter { id: 3 })));
            assert!(ble_cmds.iter().any(|c| matches!(c, DeviceCommand::SetGain { gain: GainLevel::High })));
            assert!(ble_cmds.iter().any(|c| matches!(c, DeviceCommand::SetDacFilter { id: 2 })));
            assert!(usb_cmds.iter().any(|c| matches!(c, DeviceCommand::SetEqPreset { id: 160 })));
            assert!(usb_cmds.iter().any(|c| matches!(c, DeviceCommand::SaveUsbPeq)));
            assert!(usb_cmds.iter().any(|c| matches!(c, DeviceCommand::ApplyPeqBands { .. })));
        }

        // 4. BLE companion drops -> gracefully downgrades to USB-only (stays connected, NOT stale)
        ble_disc_tx_slot
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .send(true)
            .unwrap();

        let downgraded = tokio::time::timeout(Duration::from_millis(300), async {
            loop {
                let st = session.get_state().await;
                if st.connected && !st.ble_control_linked {
                    return st;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("BLE companion drop must downgrade cleanly to USB-only");

        assert!(downgraded.connected);
        assert!(!downgraded.stale);
        assert_eq!(downgraded.transport, Some(TransportKind::UsbHid));
        assert!(!downgraded.ble_control_linked);
        assert!(!downgraded.display.sections.device_tab);
    }
}
