use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use dacpilot_protocol::UsbSlotCurve;
use dacpilot_protocol::{
    CommandOutcome, DangerAction, DeviceCapabilities, DeviceCommand, DeviceState, HeadphoneProfile,
    TransportKind,
};
use dacpilot_transport::usb::{UsbSlotAction, UsbSlotResult};
use dacpilot_transport::{
    protocol_tracer, query_now_playing, ActiveTransport, BleBtr17Transport, DeviceWatcher,
    NowPlayingInfo, UsbBtr17Transport, WatchEvent,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{broadcast, mpsc, watch};

use crate::profiles;
use crate::session::{
    BoxFuture, ConnectMode, DesktopHost, DeviceConnection, DeviceConnector, SessionManager,
};
use crate::settings::{apply_autostart, load_settings, save_settings, AppSettings};
use crate::shortcuts::sync_global_shortcuts;
use crate::tray::TrayController;

pub const EVENT_DEVICE_STATE: &str = "device-state";
pub const EVENT_APP_SETTINGS: &str = "app-settings";
pub const EVENT_NOW_PLAYING: &str = "now-playing";
pub const EVENT_PROTOCOL_TRACE: &str = "protocol-trace";

/// Production `DeviceConnection` adapter over `dacpilot_transport::ActiveTransport`.
struct ActiveTransportConnection(ActiveTransport);

impl DeviceConnection for ActiveTransportConnection {
    fn identity(&self) -> Option<&dacpilot_transport::DeviceIdentity> {
        self.0.identity()
    }

    fn usb_present(&self) -> bool {
        matches!(&self.0, ActiveTransport::Usb(usb) if usb.companion_usb_is_live())
    }

    fn driver_id(&self) -> &str {
        self.0.driver().id()
    }

    fn companion_target(&self) -> Option<dacpilot_transport::CompanionTarget> {
        match &self.0 {
            ActiveTransport::Usb(usb) => usb.companion_target(),
            _ => None,
        }
    }

    fn candidate(&self) -> Option<dacpilot_protocol::BleCandidate> {
        match &self.0 {
            ActiveTransport::Ble(ble) => ble.candidate().cloned(),
            _ => None,
        }
    }

    fn kind(&self) -> TransportKind {
        self.0.kind()
    }

    fn capabilities(&self) -> DeviceCapabilities {
        self.0.capabilities()
    }

    fn read_full_state(&self) -> BoxFuture<'_, Result<DeviceState, String>> {
        Box::pin(async { self.0.read_full_state().await.map_err(|e| e.to_string()) })
    }

    fn read_live_telemetry<'a>(
        &'a self,
        state: &'a mut DeviceState,
        include_settings: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.0
                .read_live_telemetry(state, include_settings)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn execute<'a>(
        &'a self,
        command: &'a DeviceCommand,
    ) -> BoxFuture<'a, Result<CommandOutcome, String>> {
        Box::pin(async move { self.0.execute(command).await.map_err(|e| e.to_string()) })
    }

    fn apply_profile_curve<'a>(
        &'a self,
        curve: &'a UsbSlotCurve,
    ) -> BoxFuture<'a, Result<UsbSlotCurve, dacpilot_transport::TransportError>> {
        Box::pin(async move {
            let ActiveTransport::Usb(usb) = &self.0 else {
                return Err(dacpilot_transport::TransportError::Usb(
                    "Connect the BTR17 over USB.".into(),
                ));
            };
            usb.apply_profile_curve(curve)
        })
    }

    fn active_usb_preset(&self) -> BoxFuture<'_, Result<u8, String>> {
        Box::pin(async move {
            let ActiveTransport::Usb(usb) = &self.0 else {
                return Err("Connect the BTR17 over USB.".into());
            };
            usb.active_preset().map_err(|e| e.to_string())
        })
    }

    fn check_user_slot(&self, slot: u8) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let ActiveTransport::Usb(usb) = &self.0 else {
                return Err("Connect the BTR17 over USB.".into());
            };
            usb.check_user_slot(slot).map_err(|e| e.to_string())
        })
    }

    fn edit_usb_slot<'a>(
        &'a self,
        curve: &'a UsbSlotCurve,
        action: UsbSlotAction,
    ) -> BoxFuture<'a, Result<UsbSlotResult, String>> {
        Box::pin(async move {
            let ActiveTransport::Usb(usb) = &self.0 else {
                return Err("Connect the BTR17 over USB.".into());
            };
            usb.edit_user_slot(curve, action).map_err(|e| e.to_string())
        })
    }

    fn execute_danger(&self, action: DangerAction) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.0
                .execute_danger(action)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>> {
        self.0.subscribe_ble_battery()
    }

    fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>> {
        self.0.subscribe_ble_disconnect()
    }

    fn disconnect(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async {
            if let ActiveTransport::Ble(b) | ActiveTransport::Hybrid { ble: b, .. } = &self.0 {
                let _ = b.disconnect().await;
            }
            Ok(())
        })
    }
}

/// Production `DeviceConnector` adapter probing real BLE/USB HID hardware.
pub(crate) struct HardwareDeviceConnector;

impl DeviceConnector for HardwareDeviceConnector {
    fn connect(
        &self,
        mode: ConnectMode,
    ) -> BoxFuture<'_, Result<Box<dyn DeviceConnection>, String>> {
        Box::pin(async move {
            let t = match mode {
                ConnectMode::Ble => ActiveTransport::Ble(Box::new(
                    BleBtr17Transport::connect(Duration::from_secs(6))
                        .await
                        .map_err(|e| e.to_string())?,
                )),
                ConnectMode::Usb => {
                    let usb = tokio::task::spawn_blocking(UsbBtr17Transport::connect)
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())?;
                    ActiveTransport::Usb(usb)
                }
                ConnectMode::Auto => ActiveTransport::connect_auto(Duration::from_secs(6))
                    .await
                    .map_err(|e| e.to_string())?,
            };
            Ok(Box::new(ActiveTransportConnection(t)) as Box<dyn DeviceConnection>)
        })
    }
    fn discover_companion<'a>(
        &'a self,
        target: &'a dacpilot_transport::CompanionTarget,
        pinned: Option<&'a str>,
        connect: bool,
    ) -> BoxFuture<'a, Result<dacpilot_transport::CompanionScan<Box<dyn DeviceConnection>>, String>>
    {
        Box::pin(async move {
            let scan = BleBtr17Transport::discover_companion(
                Duration::from_secs(3),
                target,
                pinned,
                connect,
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(dacpilot_transport::CompanionScan {
                candidates: scan.candidates,
                connection: scan.connection.map(|ble| {
                    Box::new(ActiveTransportConnection(ActiveTransport::Ble(Box::new(
                        ble,
                    )))) as Box<dyn DeviceConnection>
                }),
            })
        })
    }
}

/// Production `DesktopHost` adapter wiring `SessionManager` into Tauri events, tray, disk, and OS hooks.
struct TauriDesktopHost {
    app: AppHandle,
    tray: Arc<TrayController>,
    session: OnceLock<Weak<SessionManager>>,
}

impl DesktopHost for TauriDesktopHost {
    fn emit_device_state(&self, state: &DeviceState, settings: &AppSettings) {
        let _ = self.app.emit(EVENT_DEVICE_STATE, state);
        self.tray.sync(&self.app, state, settings);
    }

    fn emit_app_settings(&self, state: &DeviceState, settings: &AppSettings) {
        let _ = self.app.emit(EVENT_APP_SETTINGS, settings);
        self.tray.sync(&self.app, state, settings);
    }

    fn emit_now_playing(&self, now_playing: &Option<NowPlayingInfo>) {
        let _ = self.app.emit(EVENT_NOW_PLAYING, now_playing);
    }

    fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        save_settings(&self.app, settings)
    }

    fn apply_autostart(&self, enabled: bool) -> Result<bool, String> {
        apply_autostart(&self.app, enabled)
    }

    fn sync_shortcuts(&self, settings: &AppSettings) -> Result<(), String> {
        if let Some(session) = self.session.get().and_then(Weak::upgrade) {
            sync_global_shortcuts(&self.app, &session, settings)
        } else {
            Ok(())
        }
    }

    fn load_profiles(&self) -> Vec<HeadphoneProfile> {
        profiles::load_profiles(&self.app)
    }

    fn save_profile(&self, profile: HeadphoneProfile) -> Result<Vec<HeadphoneProfile>, String> {
        profiles::save_profile(&self.app, profile)
    }

    fn delete_profile(&self, id: &str) -> Result<Vec<HeadphoneProfile>, String> {
        profiles::delete_profile(&self.app, id)
    }

    fn show_ble_prompt(&self) {
        crate::tray::show_main_window(&self.app);
    }

    fn notify_profile_feedback(&self, needs_attention: bool) {
        if needs_attention {
            crate::tray::show_main_window(&self.app);
        }
        let _ = self.app.emit_to("main", "profile-feedback", ());
    }

    fn is_main_window_visible(&self) -> bool {
        self.app
            .get_webview_window("main")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false)
    }
}

/// Build the production `SessionManager` wired to Tauri, `TrayController`, and hardware adapters.
pub fn init_tauri_session(
    app: &AppHandle,
    tray: Arc<TrayController>,
) -> (Arc<SessionManager>, mpsc::Receiver<WatchEvent>) {
    let settings = load_settings(app);
    let (watcher, watch_rx) = DeviceWatcher::start(settings.auto_switch);
    let host = Arc::new(TauriDesktopHost {
        app: app.clone(),
        tray,
        session: OnceLock::new(),
    });
    let connector: Arc<dyn DeviceConnector> = Arc::new(HardwareDeviceConnector);
    let session = SessionManager::new(
        settings,
        Arc::clone(&host) as Arc<dyn DesktopHost>,
        connector,
        watcher,
        Duration::from_millis(350),
    );
    let _ = host.session.set(Arc::downgrade(&session));
    (session, watch_rx)
}

/// Start session background loops plus the Tauri Protocol Inspector event forwarder.
pub fn start_tauri_background_tasks(
    session: &Arc<SessionManager>,
    app: AppHandle,
    watch_rx: mpsc::Receiver<WatchEvent>,
) {
    // Tauri's `setup()` hook runs on the synchronous main thread (outside Tokio),
    // while `SessionManager::start_background_tasks` spawns Tokio tasks directly.
    tauri::async_runtime::block_on(async {
        session.start_background_tasks(watch_rx, Arc::new(query_now_playing));
    });

    tauri::async_runtime::spawn(async move {
        let mut rx = protocol_tracer().subscribe();
        loop {
            match rx.recv().await {
                Ok(entry) => {
                    let _ = app.emit(EVENT_PROTOCOL_TRACE, &entry);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}
