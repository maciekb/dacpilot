use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use dacpilot_protocol::{
    BleCandidate, BleCompanion, BleWritePrompt, CommandOutcome, DangerAction, DeviceCapabilities,
    DeviceCommand, DeviceState, GainLevel, HeadphoneProfile, TransportKind, UsbUnitSession,
};
use dacpilot_protocol::{InterruptedUsbProfile, PartialProfile, UsbCurveReadback, UsbSlotCurve};
use dacpilot_transport::usb::{UsbSlotAction, UsbSlotResult};
use dacpilot_transport::{
    protocol_tracer, CompanionScan, CompanionTarget, DeviceIdentity, DeviceWatcher, NowPlayingInfo,
    TransportError, WatchEvent,
};
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex, Notify};

use crate::settings::{AppSettings, NamedUsbUnit};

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
    fn identity(&self) -> Option<&DeviceIdentity> {
        None
    }
    fn driver_id(&self) -> &str {
        ""
    }
    fn usb_present(&self) -> bool {
        true
    }
    fn candidate(&self) -> Option<BleCandidate> {
        None
    }
    fn kind(&self) -> TransportKind;
    fn capabilities(&self) -> DeviceCapabilities;
    fn companion_target(&self) -> Option<CompanionTarget> {
        if self.kind() == TransportKind::UsbHid && self.capabilities().benefits_from_ble_companion()
        {
            CompanionTarget::new(self.driver_id(), self.identity())
        } else {
            None
        }
    }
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
    fn apply_profile_curve<'a>(
        &'a self,
        _curve: &'a UsbSlotCurve,
    ) -> BoxFuture<'a, Result<UsbSlotCurve, TransportError>> {
        Box::pin(async {
            Err(TransportError::Usb(
                "BTR17 USB profile application is unavailable.".into(),
            ))
        })
    }
    fn active_usb_preset(&self) -> BoxFuture<'_, Result<u8, String>> {
        Box::pin(async { Err("USB preset verification is unavailable.".into()) })
    }
    fn check_user_slot(&self, _slot: u8) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Err("BTR17 USER slot verification is unavailable.".into()) })
    }
    fn edit_usb_slot<'a>(
        &'a self,
        _curve: &'a UsbSlotCurve,
        _action: UsbSlotAction,
    ) -> BoxFuture<'a, Result<UsbSlotResult, String>> {
        Box::pin(async { Err("BTR17 USER slot editing is unavailable.".into()) })
    }
    fn execute_danger(&self, action: DangerAction) -> BoxFuture<'_, Result<(), String>>;
    fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>>;
    fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>>;
    fn disconnect(&self) -> BoxFuture<'_, Result<(), String>>;
}

/// Factory seam opening a `DeviceConnection` for a requested `ConnectMode`.
pub trait DeviceConnector: Send + Sync {
    fn connect(
        &self,
        mode: ConnectMode,
    ) -> BoxFuture<'_, Result<Box<dyn DeviceConnection>, String>>;
    fn discover_companion<'a>(
        &'a self,
        target: &'a CompanionTarget,
        pinned: Option<&'a str>,
        connect: bool,
    ) -> BoxFuture<'a, Result<CompanionScan<Box<dyn DeviceConnection>>, String>>;
}

/// Desktop runtime seam isolating Tauri events, tray updates, persistence, autostart, and shortcuts.
pub trait DesktopHost: Send + Sync {
    fn emit_device_state(&self, state: &DeviceState, settings: &AppSettings);
    fn emit_app_settings(&self, state: &DeviceState, settings: &AppSettings);
    fn emit_now_playing(&self, now_playing: &Option<NowPlayingInfo>);
    fn save_settings(&self, settings: &AppSettings) -> Result<(), String>;
    fn apply_autostart(&self, enabled: bool) -> Result<bool, String>;
    fn sync_shortcuts(&self, settings: &AppSettings) -> Result<(), String>;
    fn load_profiles(&self) -> Vec<HeadphoneProfile>;
    fn save_profile(&self, profile: HeadphoneProfile) -> Result<Vec<HeadphoneProfile>, String>;
    fn delete_profile(&self, id: &str) -> Result<Vec<HeadphoneProfile>, String>;
    fn is_main_window_visible(&self) -> bool;
    fn show_ble_prompt(&self) {}
    fn notify_profile_feedback(&self, needs_attention: bool);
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
    fn usb(&self) -> Option<&Arc<dyn DeviceConnection>> {
        match self {
            Self::Single(c) if c.kind() == TransportKind::UsbHid => Some(c),
            Self::Hybrid { usb, .. } => Some(usb),
            _ => None,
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
                if usb
                    .read_live_telemetry(&mut usb_draft, false)
                    .await
                    .is_err()
                {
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
                if !command.is_peq_command() && !usb.usb_present() {
                    return Err("USB disconnected".into());
                }
                dacpilot_transport::execute_hybrid(
                    command,
                    async { usb.execute(command).await },
                    async { ble.execute(command).await },
                )
                .await
            }
        }
    }

    async fn execute_danger(&self, action: DangerAction) -> Result<(), String> {
        match self {
            Self::Single(c) => c.execute_danger(action).await,
            Self::Hybrid { usb, ble } => {
                if !usb.usb_present() {
                    return Err("USB disconnected".into());
                }
                ble.execute_danger(action).await
            }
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

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UsbUnitChoice {
    Later,
    Select {
        id: String,
        profile_id: Option<String>,
    },
    Add {
        name: String,
    },
}

#[derive(serde::Deserialize)]
pub struct UsbSlotChoice {
    connection: u64,
    unit_id: String,
    slot: u8,
    previous_profile_id: Option<String>,
    #[serde(default)]
    automatic: bool,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct PeqTarget {
    generation: u64,
    preset: Option<u8>,
    profile_revision: Option<u64>,
}

impl PeqTarget {
    fn from_state(state: &DeviceState) -> Self {
        Self {
            generation: state.session_generation,
            preset: state.eq_preset,
            profile_revision: state.usb_unit.as_ref().map(|unit| unit.profile_revision),
        }
    }
}

#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProfileFeedback {
    ChooseSlot {
        profile: HeadphoneProfile,
        connection: u64,
        unit_id: String,
        target: PeqTarget,
    },
    Applied {
        profile: HeadphoneProfile,
        state: Box<DeviceState>,
    },
    Failed {
        message: String,
    },
}

#[derive(Clone, Copy)]
struct ReadStamp {
    generation: u64,
    revision: u64,
    battery_revision: u64,
}

#[derive(Clone, Copy)]
enum LinkLoss {
    Read(ReadStamp),
    BleNotification(u64),
    UsbDetached(u64),
}

impl LinkLoss {
    fn applies_to(self, device: &SessionDevice) -> bool {
        match self {
            Self::Read(stamp) => device.can_accept_read(stamp),
            Self::BleNotification(generation) | Self::UsbDetached(generation) => {
                device.state.session_generation == generation
            }
        }
    }
}

#[derive(Default)]
struct SessionDevice {
    prompt_reply: Option<oneshot::Sender<bool>>,
    prompt_token: u64,
    last_applied_profile: Option<String>,
    link: Option<ActiveLink>,
    state: DeviceState,
    /// Retain the last full USB observation even if an old write reports its interruption
    /// after a new connection has already finished reading this unit.
    last_usb_read: Option<UsbCurveReadback>,
    revision: u64,
    committed_revision: u64,
    battery_revision: u64,
}

fn dismiss_settings_after_slot_change(state: &mut DeviceState, previous_slot: Option<u8>) {
    if state.eq_preset != previous_slot {
        if let Some(companion) = state.ble_companion.as_mut() {
            companion.partial_profile = None;
        }
    }
}

impl SessionDevice {
    fn replace(&mut self, link: Option<ActiveLink>, mut state: DeviceState) -> Option<ActiveLink> {
        self.prompt_reply.take();
        let usb = link.as_ref().and_then(ActiveLink::usb);
        let same_usb = usb
            .zip(self.link.as_ref().and_then(ActiveLink::usb))
            .is_some_and(|(next, previous)| Arc::ptr_eq(next, previous));
        if !same_usb {
            self.last_applied_profile = None;
        }
        state.session_generation = self.state.session_generation + 1;
        state.usb_unit = if same_usb {
            self.state.usb_unit.clone()
        } else {
            usb.filter(|usb| usb.driver_id() == "fiio-btr17")
                .map(|usb| UsbUnitSession {
                    connection: state.session_generation,
                    profile_revision: 0,
                    id: usb
                        .companion_target()
                        .and_then(|target| target.identity)
                        .map(|identity| format!("serial:{}", identity.serial())),
                    deferred: false,
                    automatic_notice: None,
                })
        };
        if !same_usb {
            self.last_usb_read = state
                .usb_unit
                .as_ref()
                .map(|_| UsbCurveReadback::from(&state));
        }
        state.usb_profile_recoveries = std::mem::take(&mut self.state.usb_profile_recoveries);
        state.usb_profile_readback = if same_usb {
            self.state.usb_profile_readback.take()
        } else if state.usb_unit.is_some() && !state.usb_profile_recoveries.is_empty() {
            self.last_usb_read.clone()
        } else {
            None
        };
        state.ble_companion = link.as_ref().and_then(|next| {
            let target = usb?.companion_target()?;
            let mut info = if same_usb {
                self.state.ble_companion.clone().unwrap_or_default()
            } else {
                BleCompanion::default()
            };
            info.prompt = None;
            if let ActiveLink::Hybrid { ble, .. } = next {
                let peer = ble.candidate();
                if peer.as_ref().map(|p| &p.id) != info.selected.as_ref().map(|p| &p.id) {
                    info.write_confirmed = false;
                }
                info.selected = peer;
                info.verified = info.candidates.len() <= 1
                    && target.match_unit(ble.driver_id(), ble.identity()) == Some(true);
            }
            Some(info)
        });
        state.sync_derived();
        self.state = state;
        std::mem::replace(&mut self.link, link)
    }

    fn keep_usb(&mut self, link: ActiveLink) {
        let current = &self.state;
        let snapshot = DeviceState {
            connected: true,
            transport: Some(TransportKind::UsbHid),
            driver_id: current.driver_id.clone(),
            model: current.model.clone(),
            capabilities: Some(link.capabilities()),
            usb_audio_format: current.usb_audio_format.clone(),
            eq_enabled: current.eq_enabled,
            eq_preset: current.eq_preset,
            master_gain_db: current.master_gain_db,
            peq_bands: current.peq_bands.clone(),
            ..Default::default()
        };
        self.replace(Some(link), snapshot);
    }

    fn begin_read(&mut self) -> ReadStamp {
        self.revision += 1;
        ReadStamp {
            generation: self.state.session_generation,
            revision: self.revision,
            battery_revision: self.battery_revision,
        }
    }

    fn can_accept_read(&self, stamp: ReadStamp) -> bool {
        stamp.generation == self.state.session_generation
            && stamp.revision >= self.committed_revision
    }

    fn accept_read(&mut self, stamp: ReadStamp, mut next: DeviceState, full: bool) -> bool {
        if !self.can_accept_read(stamp) {
            return false;
        }
        self.committed_revision = stamp.revision;
        next.session_generation = stamp.generation;
        next.usb_unit.clone_from(&self.state.usb_unit);
        next.usb_profile_recoveries
            .clone_from(&self.state.usb_profile_recoveries);
        if full && next.usb_unit.is_some() {
            self.last_usb_read = Some(UsbCurveReadback::from(&next));
            if !next.usb_profile_recoveries.is_empty() {
                next.usb_profile_readback.clone_from(&self.last_usb_read);
            }
        } else {
            next.usb_profile_readback
                .clone_from(&self.state.usb_profile_readback);
        }
        next.ble_companion.clone_from(&self.state.ble_companion);
        dismiss_settings_after_slot_change(&mut next, self.state.eq_preset);
        if stamp.battery_revision != self.battery_revision || next.battery_percent.is_none() {
            next.battery_percent = self.state.battery_percent;
        }
        next.sync_derived();
        if self.state == next {
            return false;
        }
        self.state = next;
        true
    }
}

fn describe_ble_change(command: &DeviceCommand) -> String {
    use DeviceCommand::*;
    let setting = command.name().trim_start_matches("set_").replace('_', " ");
    let value = match command {
        SetVolume { value } | SetTipVolume { value } | SetCallVolume { value } => value.to_string(),
        SetVolumeLimit { limit } => limit.to_string(),
        SetChannelBalance { db } => format!("{db} dB"),
        SetVolumeSteps { steps } => steps.max_volume().to_string(),
        SetGain { gain } => format!("{gain:?}"),
        SetDacFilter { id } => return format!("set DAC filter to {id}"),
        SetDistortionComp { h2, h3 } => format!("H2 {h2}, H3 {h3}"),
        SetBrightness { level } => level.to_string(),
        SetScreenTimeout { seconds } => format!("{seconds} s"),
        SetIdlePowerOff { minutes } => format!("{minutes} min"),
        SetWakeScreenPowerOnly {
            power_only: enabled,
        }
        | SetChargeProtection { enabled }
        | SetCarMode { enabled }
        | SetBtMultipoint { enabled }
        | SetLockscreenButtons { enabled } => {
            if *enabled {
                "on".into()
            } else {
                "off".into()
            }
        }
        SetScreenRotation { rotation } => format!("{}°", *rotation as u16 * 90),
        SetUacMode { mode } => format!("UAC {}", *mode as u8 + 1),
        SetBtCodecsMask { mask } => format!("0x{mask:02X}"),
        SetButtonMapping { slot, action } => return format!("map {slot:?} to action {action}"),
        SetDeviceName { name } => name.clone(),
        _ => return setting,
    };
    format!("set {setting} to {value}")
}

/// Tauri-free desktop Session orchestrator.
///
/// Owns serialized connection transitions, BT ↔ USB auto-switch, concurrent `USB + BLE`
/// hybrid control, stale state handling, race-free telemetry + BLE battery push merging,
/// capability-gated headphone profile application, and confirmed danger actions.
pub struct SessionManager {
    host: Arc<dyn DesktopHost>,
    connector: Arc<dyn DeviceConnector>,
    device: Mutex<SessionDevice>,
    connect_lock: Mutex<()>,
    command_lock: Mutex<()>,
    scan_lock: Mutex<()>,
    now_playing: Mutex<Option<NowPlayingInfo>>,
    settings: Mutex<AppSettings>,
    watcher: DeviceWatcher,
    ble_listener: Mutex<Option<tokio::task::JoinHandle<()>>>,
    poll_notify: Notify,
    close_to_tray: AtomicBool,
    auto_switch: AtomicBool,
    manual_disconnect: AtomicBool,
    profile_feedback: Mutex<Vec<ProfileFeedback>>,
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

        let mut initial_state = DeviceState {
            usb_profile_recoveries: initial_settings.usb_profile_recoveries.clone(),
            ..Default::default()
        };
        initial_state.sync_derived();

        Arc::new(Self {
            host,
            connector,
            device: Mutex::new(SessionDevice {
                state: initial_state,
                ..Default::default()
            }),
            connect_lock: Mutex::new(()),
            command_lock: Mutex::new(()),
            scan_lock: Mutex::new(()),
            now_playing: Mutex::new(None),
            settings: Mutex::new(initial_settings),
            watcher,
            ble_listener: Mutex::new(None),
            poll_notify: Notify::new(),
            close_to_tray,
            auto_switch,
            manual_disconnect: AtomicBool::new(false),
            profile_feedback: Mutex::new(Vec::new()),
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
        self.device.lock().await.state.clone()
    }

    pub async fn get_settings(&self) -> AppSettings {
        self.settings.lock().await.clone()
    }

    pub async fn save_library_profile(
        &self,
        profile: HeadphoneProfile,
    ) -> Result<Vec<HeadphoneProfile>, String> {
        let _commands = self.command_lock.lock().await;
        self.host.save_profile(profile)
    }

    pub async fn delete_library_profile(&self, id: &str) -> Result<Vec<HeadphoneProfile>, String> {
        let _commands = self.command_lock.lock().await;
        let mut settings = self.settings.lock().await;
        let mut next = settings.clone();
        for slots in next.usb_profile_slots.values_mut() {
            slots.remove(id);
        }
        next.usb_profile_slots.retain(|_, slots| !slots.is_empty());
        next.usb_profile_recoveries
            .retain(|_, failed| failed.profile_id != id);
        next.automatic_usb_profiles
            .retain(|_, profile| profile != id);
        for preference in [
            &mut next.usb_profile_suggestion,
            &mut next.auto_profile_usb_id,
            &mut next.auto_profile_ble_id,
        ] {
            if preference.as_deref() == Some(id) {
                *preference = None;
            }
        }
        // Save references first. A crash between the two files can leave a profile
        // unassigned, but cannot leave an automatic selection pointing to a deleted item.
        let changed = next != *settings;
        if changed {
            self.host.save_settings(&next)?;
        }
        let library = match self.host.delete_profile(id) {
            Ok(library) => library,
            Err(error) => {
                if changed {
                    if let Err(restore) = self.host.save_settings(&settings) {
                        *settings = next;
                        self.host
                            .emit_app_settings(&self.get_state().await, &settings);
                        return Err(format!(
                            "{error}. Could not restore the profile assignments: {restore}"
                        ));
                    }
                }
                return Err(error);
            }
        };
        if changed {
            *settings = next;
            self.host
                .emit_app_settings(&self.get_state().await, &settings);
        }
        let mut device = self.device.lock().await;
        device
            .state
            .usb_profile_recoveries
            .retain(|_, interrupted| interrupted.profile_id != id);
        if device.state.usb_profile_recoveries.is_empty() {
            device.state.usb_profile_readback = None;
        }
        if let Some(companion) = &mut device.state.ble_companion {
            if companion
                .partial_profile
                .as_ref()
                .is_some_and(|p| p.id == id)
            {
                companion.partial_profile = None;
            }
        }
        self.host.emit_device_state(&device.state, &settings);
        Ok(library)
    }

    pub async fn set_automatic_usb_profile(
        &self,
        connection: u64,
        unit_id: &str,
        profile_id: Option<String>,
    ) -> Result<AppSettings, String> {
        let _commands = self.command_lock.lock().await;
        let mut settings = self.settings.lock().await;
        let device = self.device.lock().await;
        if !device.state.usb_unit.as_ref().is_some_and(|unit| {
            unit.connection == connection && unit.id.as_deref() == Some(unit_id)
        }) {
            return Err("The BTR17 unit choice has expired.".into());
        }
        let mut next = settings.clone();
        if let Some(id) = profile_id {
            if settings.assigned_slot(unit_id, &id).is_none()
                || !self
                    .host
                    .load_profiles()
                    .iter()
                    .any(|profile| profile.id == id)
            {
                return Err("Choose an assigned headphone profile for this unit.".into());
            }
            next.automatic_usb_profiles.insert(unit_id.into(), id);
        } else {
            next.automatic_usb_profiles.remove(unit_id);
        }
        next.usb_profile_suggestion = None;
        self.host.save_settings(&next)?;
        *settings = next;
        self.host.emit_app_settings(&device.state, &settings);
        Ok(settings.clone())
    }

    pub async fn choose_usb_unit(
        &self,
        connection: u64,
        choice: UsbUnitChoice,
    ) -> Result<DeviceState, String> {
        let mut settings = self.settings.lock().await;
        let mut device = self.device.lock().await;
        let state = &mut device.state;
        let unit = state
            .usb_unit
            .as_mut()
            .filter(|unit| unit.connection == connection && unit.id.is_none())
            .ok_or("The BTR17 unit choice has expired")?;
        let mut automatic_profile = None;
        match choice {
            UsbUnitChoice::Later => unit.deferred = true,
            UsbUnitChoice::Select { id, profile_id } => {
                if !settings.named_usb_units.iter().any(|entry| entry.id == id) {
                    return Err("Unknown BTR17 unit".into());
                }
                let configured = settings
                    .automatic_usb_profile(&id)
                    .filter(|_| !state.usb_profile_recoveries.contains_key(&id))
                    .filter(|id| {
                        self.host
                            .load_profiles()
                            .iter()
                            .any(|entry| entry.id == *id)
                    });
                if profile_id.as_deref() != configured {
                    return Err("The automatic profile changed. Choose the unit again.".into());
                }
                automatic_profile = profile_id;
                unit.id = Some(id);
                unit.deferred = false;
            }
            UsbUnitChoice::Add { name } => {
                let name = name.trim();
                if name.is_empty() || name.chars().any(char::is_control) {
                    return Err("Enter a name for this BTR17".into());
                }
                if settings
                    .named_usb_units
                    .iter()
                    .any(|entry| entry.name.eq_ignore_ascii_case(name))
                {
                    return Err("A BTR17 with that name already exists".into());
                }
                let mut index = settings.named_usb_units.len() + 1;
                let id = loop {
                    let id = format!("local:{index}");
                    if !settings.named_usb_units.iter().any(|entry| entry.id == id) {
                        break id;
                    }
                    index += 1;
                };
                let mut next = settings.clone();
                next.named_usb_units.push(NamedUsbUnit {
                    id: id.clone(),
                    name: name.into(),
                });
                self.host.save_settings(&next)?;
                *settings = next;
                unit.id = Some(id);
                unit.deferred = false;
                self.host.emit_app_settings(&device.state, &settings);
            }
        }
        self.host.emit_device_state(&device.state, &settings);
        let state = device.state.clone();
        drop(device);
        drop(settings);
        Ok(self.apply_automatic_profile(state, automatic_profile).await)
    }

    pub async fn get_now_playing(&self) -> Option<NowPlayingInfo> {
        self.now_playing.lock().await.clone()
    }

    pub async fn publish_state(&self) -> DeviceState {
        let settings = self.settings.lock().await.clone();
        let device = self.device.lock().await;
        self.host.emit_device_state(&device.state, &settings);
        device.state.clone()
    }

    pub async fn update_settings(&self, mut next: AppSettings) -> Result<AppSettings, String> {
        let mut guard = self.settings.lock().await;
        if next.poll_interval_sec > 0 {
            next.poll_interval_sec = next.poll_interval_sec.clamp(2, 60);
        }
        // The picker owns these entries; an older preferences form may not contain them.
        next.usb_profile_recoveries
            .clone_from(&guard.usb_profile_recoveries);
        next.named_usb_units.clone_from(&guard.named_usb_units);
        next.usb_profile_slots.clone_from(&guard.usb_profile_slots);
        next.automatic_usb_profiles
            .clone_from(&guard.automatic_usb_profiles);
        next.usb_profile_suggestion
            .clone_from(&guard.usb_profile_suggestion);
        for (id, current) in [
            (&mut next.auto_profile_ble_id, &guard.auto_profile_ble_id),
            (&mut next.auto_profile_usb_id, &guard.auto_profile_usb_id),
        ] {
            if id != current
                && id
                    .as_ref()
                    .is_some_and(|id| !self.host.load_profiles().iter().any(|p| &p.id == id))
            {
                *id = None;
            }
        }
        let autostart_changed = next.autostart != guard.autostart;
        let shortcuts_changed = next.global_shortcuts_enabled != guard.global_shortcuts_enabled
            || next.shortcut_toggle_gain != guard.shortcut_toggle_gain
            || next.shortcut_cycle_profile != guard.shortcut_cycle_profile;
        if autostart_changed {
            next.autostart = self.host.apply_autostart(next.autostart)?;
        }
        let result = if shortcuts_changed {
            self.host.sync_shortcuts(&next)
        } else {
            Ok(())
        }
        .and_then(|()| self.host.save_settings(&next));
        if let Err(mut error) = result {
            // Registration can fail after installing the first shortcut.
            if shortcuts_changed {
                if let Err(restore) = self.host.sync_shortcuts(&guard) {
                    error.push_str(&format!(". Could not restore shortcuts: {restore}"));
                }
            }
            if autostart_changed {
                match self.host.apply_autostart(guard.autostart) {
                    Ok(actual) if actual == guard.autostart => {}
                    Ok(_) => error.push_str(". Could not restore launch at login"),
                    Err(restore) => {
                        error.push_str(&format!(". Could not restore launch at login: {restore}"))
                    }
                }
            }
            return Err(error);
        }
        *guard = next.clone();
        self.close_to_tray
            .store(next.close_to_tray, Ordering::Relaxed);
        self.auto_switch.store(next.auto_switch, Ordering::Relaxed);
        protocol_tracer().set_enabled(next.protocol_inspector_enabled);
        if next.auto_switch {
            self.manual_disconnect.store(false, Ordering::Relaxed);
        }
        self.watcher.set_enabled(next.auto_switch);
        drop(guard);

        let snapshot = self.get_state().await;
        self.host.emit_app_settings(&snapshot, &next);
        self.poll_notify.notify_one();

        Ok(next)
    }

    /// Process a single hardware discovery event from `DeviceWatcher`.
    pub async fn handle_watch_event(self: &Arc<Self>, ev: WatchEvent) {
        match ev {
            WatchEvent::UsbDetached => {
                let device = self.device.lock().await;
                if let Some(link) = device.link.as_ref().filter(|link| link.is_usb()).cloned() {
                    let generation = device.state.session_generation;
                    drop(device);
                    self.handle_usb_detached(&link, generation).await;
                }
            }
            WatchEvent::UsbAttached if !self.discovery_enabled() => {}
            WatchEvent::UsbAttached => {
                let generation = {
                    let device = self.device.lock().await;
                    if device.link.as_ref().is_some_and(ActiveLink::is_usb) {
                        return;
                    }
                    device.state.session_generation
                };
                if !self.usb_settle_delay.is_zero() {
                    tokio::time::sleep(self.usb_settle_delay).await;
                }
                let _ = self.connect_discovered(ConnectMode::Usb, generation).await;
            }
            WatchEvent::BleAvailable => {
                let device = self.device.lock().await;
                let generation = device.state.session_generation;
                match &device.link {
                    None if self.discovery_enabled() => {
                        drop(device);
                        let _ = self.connect_discovered(ConnectMode::Ble, generation).await;
                    }
                    Some(ActiveLink::Single(usb)) if usb.companion_target().is_some() => {
                        drop(device);
                        let _ = self.upgrade_usb_with_ble_companion(generation).await;
                    }
                    _ => {}
                }
            }
        }
    }

    fn discovery_enabled(&self) -> bool {
        self.auto_switch.load(Ordering::Relaxed) && !self.manual_disconnect.load(Ordering::Relaxed)
    }

    /// Run one lightweight live-telemetry poll, preserving any newer asynchronous BLE
    /// battery push that arrived while the poll was in flight.
    pub async fn poll_once(&self, include_settings: bool) {
        let (link, draft, stamp) = {
            let mut device = self.device.lock().await;
            let Some(link) = device.link.clone() else {
                return;
            };
            (link, device.state.clone(), device.begin_read())
        };
        match link.poll_live(&draft, include_settings).await {
            PollOutcome::Ok(updated) => {
                if self.device.lock().await.accept_read(stamp, *updated, false) {
                    self.publish_state().await;
                }
            }
            PollOutcome::BleCompanionLost => {
                self.handle_ble_companion_lost(LinkLoss::Read(stamp)).await;
            }
            PollOutcome::Disconnected => {
                self.handle_disconnect_for(LinkLoss::Read(stamp)).await;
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
                let wants_ble = c.companion_target().is_some();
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

    async fn spawn_ble_listener_for(self: &Arc<Self>, link: &ActiveLink, generation: u64) {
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
        let is_hybrid = link.is_hybrid();
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    recv = bat_rx.recv() => {
                        match recv {
                            Ok(pct) => {
                                session_bg.battery_push_for(Some(generation), pct).await;
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    changed = disc_rx.changed() => {
                        if changed.is_err() || *disc_rx.borrow() {
                            if is_hybrid {
                                session_bg
                                    .handle_ble_companion_lost(LinkLoss::BleNotification(generation))
                                    .await;
                            } else {
                                session_bg
                                    .handle_disconnect_for(LinkLoss::BleNotification(generation))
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
        let snapshot = conn.read_full_state().await?;
        // A live BLE connection can be reused only for the same physical unit.
        if let Some(target) = conn.companion_target() {
            let device = self.device.lock().await;
            if let Some(ActiveLink::Single(ble)) = &device.link {
                let alive = ble.kind() == TransportKind::Ble
                    && target.match_unit(ble.driver_id(), ble.identity()) == Some(true)
                    && ble
                        .subscribe_ble_disconnect()
                        .is_none_or(|rx| !*rx.borrow());
                if alive {
                    let hybrid = ActiveLink::Hybrid {
                        usb: conn,
                        ble: Arc::clone(ble),
                    };
                    drop(device);
                    return self.install_link(hybrid, snapshot, true, true).await;
                }
            }
        }
        self.install_link(ActiveLink::Single(conn), snapshot, false, true)
            .await
    }

    async fn install_link(
        self: &Arc<Self>,
        link: ActiveLink,
        snapshot: DeviceState,
        skip_prev_disconnect: bool,
        apply_auto_profile: bool,
    ) -> Result<DeviceState, String> {
        let (prev, generation) = {
            let mut device = self.device.lock().await;
            // Combine the newly read transport with the latest published state of the
            // surviving transport, including commands completed during discovery.
            let snapshot = match (&link, &device.link) {
                (ActiveLink::Hybrid { .. }, Some(previous)) => {
                    if previous.kind() == TransportKind::Ble {
                        DeviceState::merge_hybrid_usb_ble(&snapshot, &device.state)
                    } else {
                        DeviceState::merge_hybrid_usb_ble(&device.state, &snapshot)
                    }
                }
                _ => snapshot,
            };
            let prev = device.replace(Some(link.clone()), snapshot);
            (prev, device.state.session_generation)
        };
        if !skip_prev_disconnect {
            if let Some(old_link) = prev {
                // Detach teardown so a vanished BLE radio can never block switching to USB or publishing state.
                old_link.spawn_disconnect_all();
            }
        }

        self.manual_disconnect.store(false, Ordering::Relaxed);
        self.sync_watcher_flags(Some(&link));

        self.spawn_ble_listener_for(&link, generation).await;
        self.poll_notify.notify_one();
        let published = self.publish_state().await;

        if apply_auto_profile
            && published
                .usb_unit
                .as_ref()
                .is_none_or(|unit| unit.id.is_some())
        {
            let is_ble_only = link.kind() == TransportKind::Ble;
            let auto_profile_id = {
                let s = self.settings.lock().await;
                if let Some(unit) = &published.usb_unit {
                    unit.id
                        .as_deref()
                        .and_then(|id| s.automatic_usb_profile(id))
                        .map(str::to_owned)
                } else if is_ble_only {
                    s.auto_profile_ble_id.clone()
                } else {
                    s.auto_profile_usb_id.clone()
                }
            };
            return Ok(self
                .apply_automatic_profile(published, auto_profile_id)
                .await);
        }

        Ok(published)
    }

    async fn apply_automatic_profile(
        &self,
        published: DeviceState,
        id: Option<String>,
    ) -> DeviceState {
        let Some(profile) =
            id.and_then(|id| self.host.load_profiles().into_iter().find(|p| p.id == id))
        else {
            return published;
        };
        let name = profile.name.clone();
        let target = PeqTarget::from_state(&published);
        let error = match self.apply_profile(profile, Some(target), None, true).await {
            Ok(state) => return state,
            Err(error) => error,
        };
        let settings = self.settings.lock().await;
        let mut device = self.device.lock().await;
        if device.state.session_generation == published.session_generation {
            if let Some(unit) = &mut device.state.usb_unit {
                unit.automatic_notice = Some(if error.contains("Enable EQ") {
                    format!("Automatic profile {name} skipped because physical EQ is off.")
                } else {
                    format!("Could not apply automatic profile {name}. {error}")
                });
                self.host.emit_device_state(&device.state, &settings);
            }
        }
        device.state.clone()
    }

    /// Link a concurrent BLE GATT control channel onto an already-active USB HID session.
    async fn upgrade_usb_with_ble_companion(
        self: &Arc<Self>,
        generation: u64,
    ) -> Result<DeviceState, String> {
        self.discover_ble(generation, None).await
    }

    pub async fn discover_ble(
        self: &Arc<Self>,
        generation: u64,
        selection: Option<String>,
    ) -> Result<DeviceState, String> {
        let _scan = self.scan_lock.lock().await;
        let (usb, target, pinned, connect, generation) = {
            let _transition = self.connect_lock.lock().await;
            let mut device = self.device.lock().await;
            if device.state.session_generation != generation {
                return Err("The USB session changed".into());
            }
            let link = device.link.as_ref().ok_or("USB disconnected")?.clone();
            let usb = link.usb().cloned().ok_or("USB disconnected")?;
            let target = usb
                .companion_target()
                .ok_or("This USB device does not support a BLE companion")?;
            let info = device
                .state
                .ble_companion
                .as_ref()
                .ok_or("No BLE companion available")?;
            let mut pinned = info.selected.clone();
            let requested = match &selection {
                Some(id) => Some(
                    info.candidates
                        .iter()
                        .find(|peer| &peer.id == id)
                        .ok_or("Select a detected BLE device")?
                        .clone(),
                ),
                None => None,
            };
            let mut connect = !link.is_hybrid();
            if let Some(selected) =
                requested.filter(|peer| pinned.as_ref().is_none_or(|old| old.id != peer.id))
            {
                let usb_only = ActiveLink::Single(Arc::clone(&usb));
                device.keep_usb(usb_only.clone());
                let info = device.state.ble_companion.as_mut().unwrap();
                info.selected = Some(selected.clone());
                info.verified = false;
                info.write_confirmed = false;
                pinned = Some(selected);
                connect = true;
                drop(device);
                self.abort_ble_listener().await;
                self.sync_watcher_flags(Some(&usb_only));
                let switched = self.publish_state().await;
                if let Some(previous) = link.ble_connection() {
                    let _ = previous.disconnect().await;
                }
                (usb, target, pinned, connect, switched.session_generation)
            } else {
                (usb, target, pinned, connect, generation)
            }
        };
        let requested = pinned.as_ref().map(|p| p.id.as_str());
        let scan = self
            .connector
            .discover_companion(&target, requested, connect)
            .await?;
        let mut connected = None;
        if let Some(connection) = scan.connection {
            let ble: Arc<dyn DeviceConnection> = Arc::from(connection);
            let peer = ble.candidate();
            let matched = target.match_unit(ble.driver_id(), ble.identity());
            let expected = CompanionTarget::select(&scan.candidates, requested);
            if matched.is_some() && peer.is_some() && peer == expected.cloned() {
                match ble.read_full_state().await {
                    Ok(snapshot) => connected = Some((ble, snapshot)),
                    Err(error) => {
                        let _ = ble.disconnect().await;
                        return Err(error);
                    }
                }
            } else {
                let _ = ble.disconnect().await;
            }
        }
        let _transition = self.connect_lock.lock().await;
        let mut device = self.device.lock().await;
        if device.state.session_generation != generation || !usb.usb_present() {
            drop(device);
            if let Some((ble, _)) = connected {
                let _ = ble.disconnect().await;
            }
            return Err("The USB session changed during BLE discovery".into());
        }
        if let Some(info) = device.state.ble_companion.as_mut() {
            info.candidates = scan.candidates;
        }
        drop(device);
        if let Some((ble, snapshot)) = connected {
            self.install_link(ActiveLink::Hybrid { usb, ble }, snapshot, true, false)
                .await
        } else {
            let state = self.publish_state().await;
            if selection.is_some() && connect {
                return Err("Selected BLE device is unavailable".into());
            }
            Ok(state)
        }
    }

    /// Apply an asynchronous BLE Battery Service (`0x2A19`) push safely without racing polls.
    #[cfg(test)]
    pub async fn apply_battery_push(&self, pct: u8) {
        self.battery_push_for(None, pct).await;
    }

    async fn battery_push_for(&self, source: Option<u64>, pct: u8) {
        let clamped = pct.min(100);
        let changed = {
            let mut device = self.device.lock().await;
            if device.link.is_none()
                || source.is_some_and(|generation| generation != device.state.session_generation)
            {
                return;
            }
            device.battery_revision += 1;
            let ds = &mut device.state;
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
    async fn handle_ble_companion_lost(&self, loss: LinkLoss) {
        let (usb, stamp) = {
            let _transition = self.connect_lock.lock().await;
            let (usb, old_ble, usb_link, stamp) = {
                let mut device = self.device.lock().await;
                if !loss.applies_to(&device) {
                    return;
                }
                let Some(ActiveLink::Hybrid { usb, ble }) = device.link.clone() else {
                    return;
                };
                let usb_link = ActiveLink::Single(Arc::clone(&usb));
                device.keep_usb(usb_link.clone());
                (usb, ble, usb_link, device.begin_read())
            };
            if !matches!(loss, LinkLoss::BleNotification(_)) {
                self.abort_ble_listener().await;
            }
            tokio::spawn(async move {
                let _ = old_ble.disconnect().await;
            });
            self.sync_watcher_flags(Some(&usb_link));
            self.publish_state().await;
            (usb, stamp)
        };
        if let Ok(snapshot) = usb.read_full_state().await {
            if self.device.lock().await.accept_read(stamp, snapshot, true) {
                self.publish_state().await;
            }
        }
    }

    /// Handle USB detachment: for `Hybrid (USB + BLE)` promote the surviving BLE link if alive;
    /// otherwise mark disconnected/stale and trigger immediate discovery.
    async fn handle_usb_detached(self: &Arc<Self>, expected: &ActiveLink, generation: u64) {
        if let ActiveLink::Hybrid { usb, ble } = expected {
            let verified = self
                .device
                .lock()
                .await
                .state
                .ble_companion
                .as_ref()
                .is_some_and(|info| info.verified);
            if self.discovery_enabled() && verified {
                if let Ok(snapshot) = ble.read_full_state().await {
                    let _transition = self.connect_lock.lock().await;
                    if self.device.lock().await.state.session_generation != generation {
                        return;
                    }
                    if self.discovery_enabled() {
                        let usb = Arc::clone(usb);
                        tokio::spawn(async move {
                            let _ = usb.disconnect().await;
                        });
                        let ble_only = ActiveLink::Single(Arc::clone(ble));
                        let _ = self.install_link(ble_only, snapshot, true, true).await;
                        return;
                    }
                }
            }
        }
        self.handle_disconnect_for(LinkLoss::UsbDetached(generation))
            .await;
    }

    async fn handle_disconnect_for(&self, loss: LinkLoss) -> bool {
        let _transition = self.connect_lock.lock().await;
        let prev = {
            let mut device = self.device.lock().await;
            if !loss.applies_to(&device) {
                return false;
            }
            let mut snapshot = device.state.clone();
            snapshot.mark_stale();
            device.replace(None, snapshot)
        };

        if !matches!(loss, LinkLoss::BleNotification(_)) {
            // Never abort ourselves when invoked from the ble_listener task itself.
            self.abort_ble_listener().await;
        }

        self.sync_watcher_flags(None);

        let _ = self.publish_state().await;

        if self.auto_switch.load(Ordering::Relaxed)
            && !self.manual_disconnect.load(Ordering::Relaxed)
        {
            self.watcher.trigger_immediate_scan();
        }

        if let Some(old_link) = prev {
            old_link.spawn_disconnect_all();
        }
        true
    }

    async fn connect_discovered(
        self: &Arc<Self>,
        mode: ConnectMode,
        generation: u64,
    ) -> Result<(), String> {
        let _transition = self.connect_lock.lock().await;
        if !self.discovery_enabled()
            || self.device.lock().await.state.session_generation != generation
        {
            return Ok(());
        }
        let conn = self.connector.connect(mode).await?;
        self.attach_connection(conn).await?;
        Ok(())
    }

    /// Connect (serialized via `connect_lock` so watcher + manual connect cannot race).
    pub async fn connect_mode(self: &Arc<Self>, mode: ConnectMode) -> Result<DeviceState, String> {
        let _connect_guard = self.connect_lock.lock().await;
        self.manual_disconnect.store(false, Ordering::Relaxed);
        let conn = self.connector.connect(mode).await?;
        self.attach_connection(conn).await
    }

    pub async fn disconnect_manual(&self) -> Result<DeviceState, String> {
        self.disconnect_manual_for(None).await
    }

    async fn disconnect_manual_for(&self, generation: Option<u64>) -> Result<DeviceState, String> {
        let _connect_guard = self.connect_lock.lock().await;
        {
            let device = self.device.lock().await;
            if generation.is_some_and(|g| g != device.state.session_generation) {
                return Ok(device.state.clone());
            }
        }
        self.manual_disconnect.store(true, Ordering::Relaxed);
        self.abort_ble_listener().await;
        let prev = self
            .device
            .lock()
            .await
            .replace(None, DeviceState::default());
        self.sync_watcher_flags(None);
        if let Some(old_link) = prev {
            old_link.spawn_disconnect_all();
        }
        Ok(self.publish_state().await)
    }

    pub async fn refresh_full(&self) -> Result<DeviceState, String> {
        let (link, stamp) = {
            let mut device = self.device.lock().await;
            let Some(link) = device.link.clone() else {
                return Ok(device.state.clone());
            };
            (link, device.begin_read())
        };
        match link.read_full_state().await {
            Ok(snapshot) => {
                if self.device.lock().await.accept_read(stamp, snapshot, true) {
                    Ok(self.publish_state().await)
                } else {
                    Ok(self.get_state().await)
                }
            }
            Err(e) => {
                if link.is_hybrid() {
                    // If BLE side-channel failed during refresh while USB is still alive, downgrade.
                    if let ActiveLink::Hybrid { usb, .. } = &link {
                        if usb.read_full_state().await.is_ok() {
                            self.handle_ble_companion_lost(LinkLoss::Read(stamp)).await;
                            return Ok(self.get_state().await);
                        }
                    }
                }
                if self.handle_disconnect_for(LinkLoss::Read(stamp)).await {
                    Err(e)
                } else {
                    Ok(self.get_state().await)
                }
            }
        }
    }

    /// All interactive writers (including tray and shortcuts) wait for the same
    /// session-bound reply. The original intent continues against its captured link.
    async fn authorize_ble_write(&self, generation: u64, action: String) -> Result<(), String> {
        let reply = {
            let mut device = self.device.lock().await;
            if device.state.session_generation != generation {
                return Err("The active device changed".into());
            }
            if !device.state.ble_control_linked {
                return Ok(());
            }
            let info = device
                .state
                .ble_companion
                .as_ref()
                .ok_or("Missing BLE source")?;
            if info.allows_writes() {
                return Ok(());
            }
            if info.selected.is_none() {
                return Err("Select a BLE device first".into());
            }
            device.prompt_token += 1;
            let token = device.prompt_token;
            let (send, receive) = oneshot::channel();
            device.prompt_reply = Some(send);
            device.state.ble_companion.as_mut().unwrap().prompt =
                Some(BleWritePrompt { token, action });
            receive
        };
        self.publish_state().await;
        self.host.show_ble_prompt();
        match reply.await {
            Ok(true) => Ok(()),
            Ok(false) => Err("BLE change cancelled".into()),
            Err(_) => Err("The BLE connection changed".into()),
        }
    }

    pub async fn answer_ble_prompt(
        &self,
        generation: u64,
        token: u64,
        id: &str,
        allow: bool,
    ) -> Result<(), String> {
        let mut device = self.device.lock().await;
        if device.state.session_generation != generation || !device.state.ble_control_linked {
            return Err("The BLE connection changed".into());
        }
        let info = device
            .state
            .ble_companion
            .as_ref()
            .ok_or("No pending BLE change")?;
        if info.selected.as_ref().is_none_or(|peer| peer.id != id)
            || info
                .prompt
                .as_ref()
                .is_none_or(|prompt| prompt.token != token)
        {
            return Err("The BLE confirmation expired".into());
        }
        let delivered = device
            .prompt_reply
            .take()
            .is_some_and(|reply| reply.send(allow).is_ok());
        let info = device.state.ble_companion.as_mut().unwrap();
        info.prompt = None;
        info.write_confirmed = allow && delivered;
        drop(device);
        self.publish_state().await;
        if !delivered {
            return Err("The BLE confirmation expired".into());
        }
        Ok(())
    }

    pub async fn execute_command(&self, command: DeviceCommand) -> Result<DeviceState, String> {
        self.execute_checked(command, None).await
    }

    pub async fn edit_usb_slot(
        &self,
        target: PeqTarget,
        curve: UsbSlotCurve,
        action: UsbSlotAction,
    ) -> Result<UsbSlotResult, String> {
        if target.preset != Some(curve.slot) {
            return Err("The draft belongs to a different USER slot.".into());
        }
        let (_commands, link, generation) = self.command_target(Some(target)).await?;
        let usb = link.usb().ok_or("Connect the BTR17 over USB.")?;
        let result = usb.edit_usb_slot(&curve, action).await?;
        let active = match &result {
            UsbSlotResult::CurveChanged { curve } => curve,
            UsbSlotResult::SaveSent | UsbSlotResult::Reapplied => &curve,
        };
        let mut device = self.device.lock().await;
        if device.state.session_generation == generation
            && device.state.eq_preset == Some(active.slot)
        {
            let cmd = DeviceCommand::ApplyPeqBands {
                master_gain_db: active.master_gain_db,
                bands: active.bands.clone(),
            }
            .normalize()
            .map_err(|e| e.to_string())?;
            cmd.apply_optimistic(&mut device.state);
            device.revision += 1;
            device.committed_revision = device.revision;
            drop(device);
            self.publish_state().await;
        }
        Ok(result)
    }

    pub async fn execute_checked(
        &self,
        command: DeviceCommand,
        target: Option<PeqTarget>,
    ) -> Result<DeviceState, String> {
        let edit_slot = target.as_ref().and_then(|t| t.preset);
        let (_commands, link, generation) = self.command_target(target).await?;
        if let (Some(slot), Some(usb)) = (edit_slot, link.usb()) {
            if usb.driver_id() == "fiio-btr17"
                && matches!(
                    command,
                    DeviceCommand::SetMasterGain { .. }
                        | DeviceCommand::SetPeqBand { .. }
                        | DeviceCommand::ApplyPeqBands { .. }
                )
            {
                usb.check_user_slot(slot).await?;
            }
        }
        if link.is_hybrid() && !command.is_peq_command() {
            let command = command
                .clone()
                .prepare(&link.capabilities())
                .map_err(|error| error.to_string())?;
            let label = describe_ble_change(&command);
            self.authorize_ble_write(generation, label).await?;
        }
        self.execute_on(&link, generation, &command).await
    }

    async fn command_target(
        &self,
        target: Option<PeqTarget>,
    ) -> Result<(tokio::sync::MutexGuard<'_, ()>, ActiveLink, u64), String> {
        let generation = self.device.lock().await.state.session_generation;
        let commands = self.command_lock.lock().await;
        let device = self.device.lock().await;
        if let Some(revision) = target.and_then(|t| t.profile_revision) {
            if device
                .state
                .usb_unit
                .as_ref()
                .map(|unit| unit.profile_revision)
                != Some(revision)
            {
                return Err("The active headphone profile changed.".into());
            }
        }
        if target.is_some_and(|target| {
            target.generation != device.state.session_generation
                || target.preset != device.state.eq_preset
        }) {
            return Err("The active PEQ device or preset changed".into());
        }
        if device.state.session_generation != generation {
            return Err("The active device changed".into());
        }
        Ok((
            commands,
            device.link.clone().ok_or("Not connected")?,
            generation,
        ))
    }

    async fn execute_on(
        &self,
        link: &ActiveLink,
        generation: u64,
        command: &DeviceCommand,
    ) -> Result<DeviceState, String> {
        self.execute_on_for_profile(link, generation, command, None)
            .await
    }

    async fn execute_on_for_profile(
        &self,
        link: &ActiveLink,
        generation: u64,
        command: &DeviceCommand,
        completing_profile: Option<&PartialProfile>,
    ) -> Result<DeviceState, String> {
        if let Some(slot) = completing_profile.and_then(|pending| pending.slot) {
            let usb = link.usb().ok_or("The USB connection changed")?;
            if usb.active_usb_preset().await? != slot {
                let mut device = self.device.lock().await;
                if device
                    .link
                    .as_ref()
                    .and_then(ActiveLink::usb)
                    .is_some_and(|active| Arc::ptr_eq(active, usb))
                {
                    if let Some(info) = device.state.ble_companion.as_mut() {
                        info.partial_profile = None;
                    }
                }
                drop(device);
                self.publish_state().await;
                return Err("The active USER slot changed. Remaining settings dismissed.".into());
            }
        }
        {
            let device = self.device.lock().await;
            if device.state.session_generation != generation {
                return Err("The active device changed".into());
            }
            if let Some(expected) = completing_profile {
                let info = device
                    .state
                    .ble_companion
                    .as_ref()
                    .ok_or("Missing BLE source")?;
                if !info.allows_writes()
                    || info
                        .partial_profile
                        .as_ref()
                        .is_none_or(|p| p.id != expected.id || p.slot != expected.slot)
                {
                    return Err("The pending profile settings changed".into());
                }
            }
        }
        let outcome = if completing_profile.is_some_and(|profile| profile.slot.is_some()) {
            link.ble_connection()
                .ok_or("The BLE connection changed")?
                .execute(command)
                .await?
        } else {
            link.execute(command).await?
        };
        {
            let mut device = self.device.lock().await;
            if device.state.session_generation == generation {
                let previous_slot = device.state.eq_preset;
                outcome.apply_to(&mut device.state);
                dismiss_settings_after_slot_change(&mut device.state, previous_slot);
            } else if completing_profile.is_none()
                || !device
                    .link
                    .as_ref()
                    .and_then(ActiveLink::usb)
                    .zip(link.usb())
                    .is_some_and(|(active, original)| Arc::ptr_eq(active, original))
            {
                return Err("The active device changed during the command".into());
            }
            // A successful write still completed if only its companion disconnected.
            if let Some(expected) = completing_profile {
                if let Some(info) = device.state.ble_companion.as_mut() {
                    if let Some(pending) = info
                        .partial_profile
                        .as_mut()
                        .filter(|p| p.id == expected.id && p.slot == expected.slot)
                    {
                        match command {
                            DeviceCommand::SetGain { .. } => pending.gain = None,
                            DeviceCommand::SetDacFilter { .. } => pending.dac_filter = None,
                            _ => unreachable!("only gain and DAC filter can be deferred"),
                        }
                        if pending.gain.is_none() && pending.dac_filter.is_none() {
                            info.partial_profile = None;
                        }
                    }
                }
            }
            device.revision += 1;
            device.committed_revision = device.revision;
        }
        Ok(self.publish_state().await)
    }

    pub async fn step_volume(&self, delta: i16) -> Result<DeviceState, String> {
        let (current, max_v) = {
            let guard = self.device.lock().await;
            let ds = &guard.state;
            let max_v = ds.volume_steps.map(|s| s.max_volume()).unwrap_or(60) as i16;
            (ds.volume.unwrap_or(0) as i16, max_v)
        };
        let next = (current + delta).clamp(0, max_v) as u8;
        self.execute_command(DeviceCommand::SetVolume { value: next })
            .await
    }

    pub async fn toggle_gain(&self) -> Result<DeviceState, String> {
        let next = {
            let guard = self.device.lock().await;
            let ds = &guard.state;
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
            let guard = self.device.lock().await;
            let ds = &guard.state;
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
    #[cfg(test)]
    pub async fn apply_headphone_profile(
        &self,
        profile: HeadphoneProfile,
    ) -> Result<DeviceState, String> {
        self.assign_and_apply_profile(profile, None, None).await
    }

    pub async fn assign_and_apply_profile(
        &self,
        profile: HeadphoneProfile,
        target: Option<PeqTarget>,
        choice: Option<UsbSlotChoice>,
    ) -> Result<DeviceState, String> {
        self.apply_profile(profile, target, choice, false).await
    }

    async fn resolve_profile_slot(
        &self,
        generation: u64,
        profile: &HeadphoneProfile,
        choice: Option<UsbSlotChoice>,
        automatic: bool,
    ) -> Result<Option<u8>, String> {
        let mut settings = self.settings.lock().await;
        let device = self.device.lock().await;
        if device.state.session_generation != generation {
            return Err("The active device changed".into());
        }
        let Some(unit) = &device.state.usb_unit else {
            return if choice.is_none() {
                Ok(None)
            } else {
                Err("The BTR17 connection changed.".into())
            };
        };
        let unit_id = unit
            .id
            .as_deref()
            .ok_or("Choose the connected BTR17 before applying a headphone profile")?;
        if automatic && settings.automatic_usb_profile(unit_id) != Some(profile.id.as_str()) {
            return Err("The automatic profile changed.".into());
        }
        let assigned = settings.assigned_slot(unit_id, &profile.id);
        let Some(choice) = choice else {
            return assigned
                .map(Some)
                .ok_or_else(|| format!("Choose a USER slot for {} on this BTR17.", profile.name));
        };
        if choice.connection != unit.connection
            || choice.unit_id != unit_id
            || dacpilot_protocol::device::btr17_user_slot(choice.slot).is_none()
        {
            return Err("The BTR17 connection or slot choice changed.".into());
        }
        if !self
            .host
            .load_profiles()
            .iter()
            .any(|entry| entry.id == profile.id)
        {
            return Err("This headphone profile is no longer in the library.".into());
        }
        let mut next = settings.clone();
        let assignments = next.usb_profile_slots.entry(unit_id.into()).or_default();
        let previous = assignments
            .iter()
            .find(|(_, slot)| **slot == choice.slot)
            .map(|(id, _)| id);
        if assigned.is_some_and(|slot| !choice.automatic || slot != choice.slot)
            || previous != choice.previous_profile_id.as_ref()
        {
            return Err("The slot assignment changed. Choose the profile again.".into());
        }
        assignments.retain(|_, slot| *slot != choice.slot);
        assignments.insert(profile.id.clone(), choice.slot);
        if choice.automatic {
            next.automatic_usb_profiles
                .insert(unit_id.into(), profile.id.clone());
            next.usb_profile_suggestion = None;
        } else if choice.previous_profile_id.is_some()
            && next.automatic_usb_profiles.get(unit_id) == choice.previous_profile_id.as_ref()
        {
            next.automatic_usb_profiles.remove(unit_id);
        }
        self.host.save_settings(&next)?;
        *settings = next;
        self.host.emit_app_settings(&device.state, &settings);
        Ok(Some(choice.slot))
    }

    /// Persist before the first USB write. A process exit between writing and
    /// readback must leave the next connection waiting for explicit recovery.
    fn persist_usb_profile_recovery(
        &self,
        settings: &mut AppSettings,
        unit: &str,
        recovery: Option<InterruptedUsbProfile>,
    ) -> Result<(), String> {
        if settings.usb_profile_recoveries.get(unit) == recovery.as_ref() {
            return Ok(());
        }
        let mut next = settings.clone();
        if let Some(record) = recovery {
            next.usb_profile_recoveries.insert(unit.to_owned(), record);
        } else {
            next.usb_profile_recoveries.remove(unit);
        }
        self.host.save_settings(&next)?;
        *settings = next;
        Ok(())
    }

    async fn apply_profile(
        &self,
        profile: HeadphoneProfile,
        target: Option<PeqTarget>,
        choice: Option<UsbSlotChoice>,
        automatic: bool,
    ) -> Result<DeviceState, String> {
        let (_commands, link, generation) = self.command_target(target).await?;
        let slot = self
            .resolve_profile_slot(generation, &profile, choice, automatic)
            .await?;
        let caps = link.capabilities();
        let peq = DeviceCommand::ApplyPeqBands {
            master_gain_db: profile.master_gain_db,
            bands: profile.bands,
        }
        .prepare(&caps)
        .map_err(|error| error.to_string())?;
        let has_ble_settings = profile.gain.is_some() || profile.dac_filter.is_some();
        let defer_ble = has_ble_settings && {
            let device = self.device.lock().await;
            device.state.ble_companion.as_ref().is_some_and(|info| {
                !device.state.ble_control_linked || automatic && !info.allows_writes()
            })
        };
        if !automatic && link.is_hybrid() && has_ble_settings {
            self.authorize_ble_write(generation, format!("apply profile {}", profile.name))
                .await?;
        }
        if let Some(slot) = slot {
            let DeviceCommand::ApplyPeqBands {
                master_gain_db,
                bands,
            } = &peq
            else {
                unreachable!()
            };
            let usb = link.usb().ok_or("The BTR17 USB connection changed.")?;
            let unit = {
                let device = self.device.lock().await;
                if device.state.session_generation != generation {
                    return Err("The active device changed.".into());
                }
                let unit = device
                    .state
                    .usb_unit
                    .as_ref()
                    .and_then(|unit| unit.id.clone())
                    .ok_or("Choose the connected BTR17 before applying a headphone profile")?;
                if automatic && device.state.usb_profile_recoveries.contains_key(&unit) {
                    return Ok(device.state.clone());
                }
                unit
            };
            let recovery = InterruptedUsbProfile {
                profile_id: profile.id.clone(),
                name: profile.name.clone(),
                slot,
            };
            let previous = {
                let mut settings = self.settings.lock().await;
                let previous = settings.usb_profile_recoveries.get(&unit).cloned();
                self.persist_usb_profile_recovery(&mut settings, &unit, Some(recovery.clone()))?;
                previous
            };
            let result = usb
                .apply_profile_curve(&UsbSlotCurve {
                    slot,
                    master_gain_db: *master_gain_db,
                    bands: bands.clone(),
                })
                .await;
            let mut settings = self.settings.lock().await;
            let mut device = self.device.lock().await;
            let same_usb = device
                .link
                .as_ref()
                .and_then(ActiveLink::usb)
                .is_some_and(|active| Arc::ptr_eq(active, usb));
            let result = match result {
                Ok(_) if !same_usb => Err(TransportError::UsbProfileInterrupted(
                    "The USB connection changed.".into(),
                )),
                other => other,
            };
            let actual = match result {
                Ok(actual) => actual,
                Err(error @ TransportError::UsbProfileInterrupted(_)) => {
                    device.state.usb_profile_recoveries.insert(unit, recovery);
                    if same_usb {
                        device.last_applied_profile = None;
                        if let Some(unit) = &mut device.state.usb_unit {
                            unit.profile_revision += 1;
                            unit.automatic_notice = None;
                        }
                        device.state.usb_profile_readback = None;
                        device.state.eq_preset = None;
                        device.state.eq_enabled = None;
                        device.state.master_gain_db = None;
                        device.state.peq_bands.clear();
                        if let Some(companion) = device.state.ble_companion.as_mut() {
                            companion.partial_profile = None;
                        }
                        device.state.sync_derived();
                        device.revision += 1;
                        device.committed_revision = device.revision;
                    } else if device.state.usb_unit.is_some()
                        && device.state.usb_profile_readback.is_none()
                    {
                        device.state.usb_profile_readback = device.last_usb_read.clone();
                    }
                    drop(device);
                    drop(settings);
                    self.publish_state().await;
                    return Err(error.to_string());
                }
                Err(error) => {
                    if let Err(save_error) =
                        self.persist_usb_profile_recovery(&mut settings, &unit, previous)
                    {
                        device.state.usb_profile_recoveries.insert(unit, recovery);
                        self.host.emit_device_state(&device.state, &settings);
                        return Err(format!("{error}. Could not update recovery: {save_error}"));
                    }
                    return Err(error.to_string());
                }
            };
            let cleared = self.persist_usb_profile_recovery(&mut settings, &unit, None);
            if cleared.is_ok() {
                device.state.usb_profile_recoveries.remove(&unit);
            } else {
                device.state.usb_profile_recoveries.insert(unit, recovery);
            }
            drop(settings);
            device.state.usb_profile_readback = None;
            if let Some(unit) = &mut device.state.usb_unit {
                unit.automatic_notice = None;
            }
            device.state.eq_enabled = Some(true);
            if let Some(unit) = &mut device.state.usb_unit {
                unit.profile_revision += 1;
            }
            device.state.eq_preset = Some(actual.slot);
            device.state.master_gain_db = Some(actual.master_gain_db);
            device.state.peq_bands = actual.bands;
            device.last_applied_profile = Some(profile.id.clone());
            let mut send_ble = false;
            if let Some(companion) = device.state.ble_companion.as_mut() {
                companion.partial_profile = has_ble_settings.then(|| PartialProfile {
                    error: None,
                    slot: Some(slot),
                    id: profile.id.clone(),
                    name: profile.name.clone(),
                    gain: profile.gain,
                    dac_filter: profile.dac_filter,
                });
                send_ble = companion.allows_writes() && !defer_ble;
            }
            // Consent belongs to the captured peer. A companion transition does not
            // invalidate the verified curve on the surviving USB connection.
            send_ble &=
                device.state.session_generation == generation && device.state.ble_control_linked;
            device.state.sync_derived();
            device.revision += 1;
            device.committed_revision = device.revision;
            drop(device);
            let state = self.publish_state().await;
            cleared.map_err(|error| {
                format!("USB curve verified. Could not clear recovery: {error}")
            })?;
            if send_ble {
                if let Some(pending) = state
                    .ble_companion
                    .as_ref()
                    .and_then(|info| info.partial_profile.as_ref())
                {
                    match self
                        .send_pending_profile_settings(&link, generation, pending)
                        .await
                    {
                        Ok(state) => return Ok(state),
                        Err(error) => {
                            // USB already verified the curve. Preserve that result while
                            // reporting the BLE failure only against its original unit and slot.
                            let mut device = self.device.lock().await;
                            let same_usb = device
                                .link
                                .as_ref()
                                .and_then(ActiveLink::usb)
                                .is_some_and(|active| Arc::ptr_eq(active, usb));
                            let remaining = device
                                .state
                                .ble_companion
                                .as_mut()
                                .and_then(|info| info.partial_profile.as_mut())
                                .filter(|p| p.id == pending.id && p.slot == pending.slot);
                            match remaining {
                                Some(remaining) if same_usb => remaining.error = Some(error),
                                _ => return Err(error),
                            }
                            drop(device);
                            return Ok(self.publish_state().await);
                        }
                    }
                }
            }
            return Ok(state);
        }
        if caps.has_gain && !defer_ble {
            if let Some(gain) = profile.gain {
                self.execute_on(&link, generation, &DeviceCommand::SetGain { gain })
                    .await?;
            }
        }
        if caps.has_dac_filter && !defer_ble {
            if let Some(id) = profile.dac_filter {
                self.execute_on(&link, generation, &DeviceCommand::SetDacFilter { id })
                    .await?;
            }
        }
        self.execute_on(&link, generation, &peq).await?;
        let settings = self.settings.lock().await;
        let mut device = self.device.lock().await;
        if device.state.session_generation != generation {
            return Err("The connection changed while applying the profile.".into());
        }
        device.last_applied_profile = Some(profile.id.clone());
        if let Some(info) = device.state.ble_companion.as_mut() {
            info.partial_profile = defer_ble.then_some(PartialProfile {
                error: None,
                slot,
                id: profile.id,
                name: profile.name,
                gain: profile.gain,
                dac_filter: profile.dac_filter,
            });
        }
        self.host.emit_device_state(&device.state, &settings);
        Ok(device.state.clone())
    }

    pub async fn complete_profile_settings(
        &self,
        target: PeqTarget,
        profile_id: &str,
    ) -> Result<DeviceState, String> {
        let (_commands, link, generation) = self.command_target(Some(target)).await?;
        if !link.is_hybrid() {
            return Err("Connect the BLE companion to apply the remaining settings".into());
        }
        let pending = self
            .get_state()
            .await
            .ble_companion
            .and_then(|info| info.partial_profile)
            .filter(|profile| profile.id == profile_id)
            .ok_or("The pending profile settings changed")?;
        self.authorize_ble_write(
            generation,
            format!("apply remaining settings for {}", pending.name),
        )
        .await?;
        self.send_pending_profile_settings(&link, generation, &pending)
            .await
    }

    async fn send_pending_profile_settings(
        &self,
        link: &ActiveLink,
        generation: u64,
        pending: &PartialProfile,
    ) -> Result<DeviceState, String> {
        for command in [
            pending.gain.map(|gain| DeviceCommand::SetGain { gain }),
            pending
                .dac_filter
                .map(|id| DeviceCommand::SetDacFilter { id }),
        ]
        .into_iter()
        .flatten()
        {
            self.execute_on_for_profile(link, generation, &command, Some(pending))
                .await?;
        }
        Ok(self.get_state().await)
    }

    pub async fn cycle_next_profile(&self) {
        self.request_native_profile(None).await;
    }

    pub async fn request_native_profile(&self, id: Option<&str>) {
        let outcome = self
            .native_profile_outcome(id)
            .await
            .unwrap_or_else(|message| ProfileFeedback::Failed { message });
        let needs_attention = match &outcome {
            ProfileFeedback::Applied { state, .. } => state
                .ble_companion
                .as_ref()
                .and_then(|info| info.partial_profile.as_ref())
                .is_some_and(|pending| pending.error.is_some()),
            _ => true,
        };
        self.profile_feedback.lock().await.push(outcome);
        self.host.notify_profile_feedback(needs_attention);
    }

    pub async fn take_profile_feedback(&self) -> Vec<ProfileFeedback> {
        std::mem::take(&mut *self.profile_feedback.lock().await)
    }

    async fn native_profile_outcome(&self, id: Option<&str>) -> Result<ProfileFeedback, String> {
        let profiles = self.host.load_profiles();
        if profiles.is_empty() {
            return Err("No saved headphone profiles.".into());
        }
        let device = self.device.lock().await;
        let profile = match id {
            Some(id) => profiles
                .iter()
                .find(|p| p.id == id)
                .ok_or("This headphone profile is no longer in the library.")?,
            None => {
                let last = profiles
                    .iter()
                    .position(|p| Some(&p.id) == device.last_applied_profile.as_ref());
                &profiles[last.map_or(0, |i| (i + 1) % profiles.len())]
            }
        };
        let target = PeqTarget::from_state(&device.state);
        let unit = device.state.usb_unit.clone();
        let eq_enabled = device.state.eq_enabled;
        drop(device);
        if let Some(unit) = unit {
            let unit_id = unit
                .id
                .ok_or("Choose the connected BTR17 before applying a headphone profile.")?;
            if self
                .settings
                .lock()
                .await
                .assigned_slot(&unit_id, &profile.id)
                .is_none()
            {
                if eq_enabled == Some(false) {
                    return Err("Enable EQ on the BTR17 and retry.".into());
                }
                return Ok(ProfileFeedback::ChooseSlot {
                    profile: profile.clone(),
                    connection: unit.connection,
                    unit_id,
                    target,
                });
            }
        }
        let state = self
            .assign_and_apply_profile(profile.clone(), Some(target), None)
            .await?;
        Ok(ProfileFeedback::Applied {
            profile: profile.clone(),
            state: Box::new(state),
        })
    }

    pub async fn danger_action(
        &self,
        action: DangerAction,
        confirm_token: &str,
    ) -> Result<DeviceState, String> {
        if confirm_token != "CONFIRM" {
            return Err("Confirmation required for destructive action".into());
        }
        let (commands, conn, generation) = self.command_target(None).await?;
        self.authorize_ble_write(generation, action.name().replace('_', " "))
            .await?;
        if self.device.lock().await.state.session_generation != generation {
            return Err("The device changed".into());
        }
        conn.execute_danger(action).await?;
        drop(commands);
        if action.disconnects_device() {
            return self.disconnect_manual_for(Some(generation)).await;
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
        reject_settings: AtomicBool,
        autostart: AtomicBool,
        shortcuts: AtomicBool,
        profile_needs_attention: AtomicBool,
        emitted_states: StdMutex<Vec<DeviceState>>,
        profiles: StdMutex<Vec<HeadphoneProfile>>,
        saved_settings: StdMutex<Vec<AppSettings>>,
    }

    impl FakeHost {
        fn new(profiles: Vec<HeadphoneProfile>) -> Arc<Self> {
            Arc::new(Self {
                reject_settings: AtomicBool::new(false),
                autostart: AtomicBool::new(false),
                shortcuts: AtomicBool::new(false),
                profile_needs_attention: AtomicBool::new(false),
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
        fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
            if self.reject_settings.load(Ordering::SeqCst) {
                return Err("Settings file is read-only".into());
            }
            self.saved_settings.lock().unwrap().push(settings.clone());
            Ok(())
        }
        fn apply_autostart(&self, enabled: bool) -> Result<bool, String> {
            self.autostart.store(enabled, Ordering::SeqCst);
            Ok(enabled)
        }
        fn sync_shortcuts(&self, settings: &AppSettings) -> Result<(), String> {
            self.shortcuts
                .store(settings.global_shortcuts_enabled, Ordering::SeqCst);
            Ok(())
        }
        fn load_profiles(&self) -> Vec<HeadphoneProfile> {
            self.profiles.lock().unwrap().clone()
        }
        fn notify_profile_feedback(&self, needs_attention: bool) {
            self.profile_needs_attention
                .store(needs_attention, Ordering::Relaxed);
        }
        fn save_profile(&self, profile: HeadphoneProfile) -> Result<Vec<HeadphoneProfile>, String> {
            let mut profiles = self.profiles.lock().unwrap();
            crate::profiles::upsert_profile_in_list(&mut profiles, profile);
            Ok(profiles.clone())
        }
        fn delete_profile(&self, id: &str) -> Result<Vec<HeadphoneProfile>, String> {
            let mut profiles = self.profiles.lock().unwrap();
            profiles.retain(|p| p.id != id);
            Ok(profiles.clone())
        }
        fn is_main_window_visible(&self) -> bool {
            true
        }
    }

    type PollHook = Arc<dyn Fn(&mut DeviceState) + Send + Sync>;

    #[derive(Default)]
    struct Btr17Scenario {
        physical_slot: StdMutex<Option<u8>>,
        fail_next_filter: AtomicBool,
        apply_gate: ReadGate,
        gain_gate: ReadGate,
        mismatch: AtomicBool,
    }

    struct FakeConnection {
        scenario: Option<Arc<Btr17Scenario>>,
        identity: Option<DeviceIdentity>,
        read_gate: Option<Arc<ReadGate>>,
        profile_interruption: Option<Arc<ReadGate>>,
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

    #[derive(Default)]
    struct ReadGate {
        armed: AtomicBool,
        started: Notify,
        resume: Notify,
    }

    impl DeviceConnection for FakeConnection {
        fn driver_id(&self) -> &str {
            self.initial.driver_id.as_deref().unwrap_or("fiio-btr17")
        }
        fn candidate(&self) -> Option<BleCandidate> {
            (self.kind == TransportKind::Ble).then(|| BleCandidate {
                id: self
                    .initial
                    .device_name
                    .clone()
                    .unwrap_or_else(|| "ble-one".into()),
                name: self.initial.model.clone(),
            })
        }
        fn identity(&self) -> Option<&DeviceIdentity> {
            self.identity.as_ref()
        }
        fn kind(&self) -> TransportKind {
            self.kind
        }
        fn capabilities(&self) -> DeviceCapabilities {
            self.caps.clone()
        }
        fn read_full_state(&self) -> BoxFuture<'_, Result<DeviceState, String>> {
            let st = self.initial.clone();
            Box::pin(async move {
                if let Some(gate) = &self.read_gate {
                    if gate.armed.swap(false, Ordering::SeqCst) {
                        gate.started.notify_one();
                        gate.resume.notified().await;
                    }
                }
                Ok(st)
            })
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
                if let Some(scenario) = &self.scenario {
                    if matches!(normalized, DeviceCommand::SetGain { .. })
                        && scenario.gain_gate.armed.swap(false, Ordering::SeqCst)
                    {
                        scenario.gain_gate.started.notify_one();
                        scenario.gain_gate.resume.notified().await;
                    }
                    if matches!(normalized, DeviceCommand::SetDacFilter { .. })
                        && scenario.fail_next_filter.swap(false, Ordering::SeqCst)
                    {
                        return Err("Filter write failed".into());
                    }
                    if let DeviceCommand::SetEqPreset { id } = normalized {
                        *scenario.physical_slot.lock().unwrap() = Some(id);
                    }
                }
                executed.lock().unwrap().push(normalized.clone());
                Ok(CommandOutcome {
                    normalized,
                    synced_peq: None,
                })
            })
        }
        fn active_usb_preset(&self) -> BoxFuture<'_, Result<u8, String>> {
            Box::pin(async move {
                if let Some(slot) = self
                    .scenario
                    .as_ref()
                    .and_then(|s| *s.physical_slot.lock().unwrap())
                {
                    return Ok(slot);
                }
                self.executed
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .find_map(|command| match command {
                        DeviceCommand::SetEqPreset { id } => Some(*id),
                        _ => None,
                    })
                    .or(self.initial.eq_preset)
                    .ok_or_else(|| "No USB preset".into())
            })
        }
        fn apply_profile_curve<'a>(
            &'a self,
            curve: &'a UsbSlotCurve,
        ) -> BoxFuture<'a, Result<UsbSlotCurve, TransportError>> {
            Box::pin(async move {
                let mut live = self.initial.clone();
                self.read_live_telemetry(&mut live, true)
                    .await
                    .map_err(TransportError::Usb)?;
                if live.eq_enabled == Some(false) {
                    return Err(TransportError::Usb(
                        "Enable EQ on the BTR17 and retry.".into(),
                    ));
                }
                self.execute(&DeviceCommand::SetEqPreset { id: curve.slot })
                    .await
                    .map_err(TransportError::Usb)?;
                if let Some(gate) = &self.profile_interruption {
                    self.execute(&DeviceCommand::SetMasterGain {
                        gain_db: curve.master_gain_db,
                    })
                    .await
                    .map_err(TransportError::Usb)?;
                    self.execute(&DeviceCommand::SetPeqBand {
                        band: curve.bands[0].clone(),
                    })
                    .await
                    .map_err(TransportError::Usb)?;
                    gate.started.notify_one();
                    gate.resume.notified().await;
                    return Err(TransportError::UsbProfileInterrupted(
                        "USB disconnected".into(),
                    ));
                }
                self.execute(&DeviceCommand::ApplyPeqBands {
                    master_gain_db: curve.master_gain_db,
                    bands: curve.bands.clone(),
                })
                .await
                .map_err(TransportError::Usb)?;
                if let Some(scenario) = &self.scenario {
                    if scenario.apply_gate.armed.swap(false, Ordering::SeqCst) {
                        scenario.apply_gate.started.notify_one();
                        scenario.apply_gate.resume.notified().await;
                    }
                    if scenario.mismatch.load(Ordering::SeqCst) {
                        return Err(TransportError::UsbProfileInterrupted(
                            "Curve readback differs".into(),
                        ));
                    }
                }
                Ok(curve.clone())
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

    type ConnFactory =
        Box<dyn Fn(ConnectMode, &str) -> Result<Box<dyn DeviceConnection>, String> + Send + Sync>;
    type AvailableIds = Arc<StdMutex<Vec<String>>>;

    struct FakeConnector {
        connect_calls: StdMutex<Vec<ConnectMode>>,
        factory: ConnFactory,
        ids: AvailableIds,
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
                factory: Box::new(move |mode, _| factory(mode)),
                ids: Arc::new(StdMutex::new(vec!["ble-one".into()])),
            })
        }
    }

    impl DeviceConnector for FakeConnector {
        fn connect(
            &self,
            mode: ConnectMode,
        ) -> BoxFuture<'_, Result<Box<dyn DeviceConnection>, String>> {
            self.connect_calls.lock().unwrap().push(mode);
            let res = (self.factory)(mode, "ble-one");
            Box::pin(async move { res })
        }

        fn discover_companion<'a>(
            &'a self,
            target: &'a CompanionTarget,
            pinned: Option<&'a str>,
            connect: bool,
        ) -> BoxFuture<'a, Result<CompanionScan<Box<dyn DeviceConnection>>, String>> {
            Box::pin(async move {
                let mut candidates = Vec::new();
                let mut devices = std::collections::HashMap::new();
                self.connect_calls.lock().unwrap().push(ConnectMode::Ble);
                for id in self.ids.lock().unwrap().iter() {
                    let ble = (self.factory)(ConnectMode::Ble, id)?;
                    if target.match_unit(ble.driver_id(), ble.identity()).is_some() {
                        if let Some(peer) = ble.candidate() {
                            devices.insert(peer.id.clone(), ble);
                            candidates.push(peer);
                        }
                    }
                }
                let selected = CompanionTarget::select(&candidates, pinned);
                let connection = selected
                    .filter(|_| connect)
                    .and_then(|c| devices.remove(&c.id));
                Ok(CompanionScan {
                    candidates,
                    connection,
                })
            })
        }
    }

    fn test_watcher() -> DeviceWatcher {
        let (watcher, _rx) =
            DeviceWatcher::start_with_probe(false, Arc::new(NoopProbe), WatcherTiming::default());
        watcher
    }

    type Btr17Fixture = (
        Arc<SessionManager>,
        Arc<FakeHost>,
        Arc<StdMutex<Vec<DeviceCommand>>>,
        Arc<StdMutex<Vec<DeviceCommand>>>,
    );

    fn btr17_session(
        usb_identity: Option<DeviceIdentity>,
        ble_identity: Option<DeviceIdentity>,
        usb_gate: Option<Arc<ReadGate>>,
    ) -> Btr17Fixture {
        btr17_with_candidates(
            usb_identity,
            ble_identity,
            usb_gate,
            Arc::new(StdMutex::new(vec!["ble-one".into()])),
            None,
        )
    }

    fn btr17_with_candidates(
        usb_identity: Option<DeviceIdentity>,
        ble_identity: Option<DeviceIdentity>,
        usb_gate: Option<Arc<ReadGate>>,
        ids: AvailableIds,
        physical_eq: Option<Arc<AtomicBool>>,
    ) -> Btr17Fixture {
        btr17_scenario(usb_identity, ble_identity, usb_gate, ids, physical_eq, None)
    }

    fn btr17_scenario(
        usb_identity: Option<DeviceIdentity>,
        ble_identity: Option<DeviceIdentity>,
        usb_gate: Option<Arc<ReadGate>>,
        ids: AvailableIds,
        physical_eq: Option<Arc<AtomicBool>>,
        scenario: Option<Arc<Btr17Scenario>>,
    ) -> Btr17Fixture {
        let host = FakeHost::new(vec![]);
        let ble_commands = Arc::new(StdMutex::new(Vec::new()));
        let usb_commands = Arc::new(StdMutex::new(Vec::new()));
        let usb_recorder = Arc::clone(&usb_commands);
        let recorder = Arc::clone(&ble_commands);
        let connector = Arc::new(FakeConnector {
            ids,
            connect_calls: StdMutex::new(Vec::new()),
            factory: Box::new(move |mode, id| {
                let (kind, caps, identity, gate, executed) = match mode {
                    ConnectMode::Usb => (
                        TransportKind::UsbHid,
                        DeviceCapabilities::btr17_usb(),
                        usb_identity.clone(),
                        usb_gate.clone(),
                        usb_recorder.clone(),
                    ),
                    _ => (
                        TransportKind::Ble,
                        DeviceCapabilities::btr17_ble(),
                        ble_identity.clone(),
                        None,
                        Arc::clone(&recorder),
                    ),
                };
                let (bat_tx, _) = broadcast::channel(4);
                let (disc_tx, disc_rx) = watch::channel(false);
                Ok(Box::new(FakeConnection {
                    scenario: scenario.clone(),
                    identity,
                    read_gate: gate,
                    profile_interruption: None,
                    kind,
                    caps: caps.clone(),
                    initial: DeviceState {
                        connected: true,
                        model: "FiiO BTR17".into(),
                        driver_id: Some("fiio-btr17".into()),
                        device_name: (kind == TransportKind::Ble).then(|| id.to_owned()),
                        transport: Some(kind),
                        capabilities: Some(caps),
                        eq_preset: Some(160),
                        ..Default::default()
                    },
                    executed,
                    dangers: Arc::new(StdMutex::new(Vec::new())),
                    bat_tx,
                    _disc_tx: disc_tx,
                    disc_rx,
                    poll_hook: physical_eq.clone().map(|switch| {
                        Arc::new(move |state: &mut DeviceState| {
                            state.eq_enabled = Some(switch.load(Ordering::Relaxed));
                        }) as PollHook
                    }),
                }))
            }),
        });
        (
            SessionManager::new(
                AppSettings::default(),
                host.clone(),
                connector,
                test_watcher(),
                Duration::ZERO,
            ),
            host,
            ble_commands,
            usb_commands,
        )
    }

    async fn remember_assignment(
        session: &SessionManager,
        unit_id: &str,
        profile_id: &str,
        slot: u8,
    ) {
        session
            .settings
            .lock()
            .await
            .usb_profile_slots
            .entry(unit_id.into())
            .or_default()
            .insert(profile_id.into(), slot);
    }

    async fn pending_prompt(session: &SessionManager) -> (u64, BleWritePrompt) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let state = session.get_state().await;
                if let Some(prompt) = state.ble_companion.and_then(|info| info.prompt) {
                    return (state.session_generation, prompt);
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("expected a BLE write prompt")
    }

    #[tokio::test]
    async fn preview_confirms_only_the_requested_action_and_expires_on_source_or_session_change() {
        let ids = Arc::new(StdMutex::new(vec!["first".into(), "second".into()]));
        let (session, _, writes, _) = btr17_with_candidates(None, None, None, ids.clone(), None);
        let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
        let ambiguous = session
            .discover_ble(usb.session_generation, None)
            .await
            .unwrap();
        assert!(!ambiguous.ble_control_linked);
        assert_eq!(ambiguous.ble_companion.unwrap().candidates.len(), 2);
        let selected = session
            .discover_ble(usb.session_generation, Some("first".into()))
            .await
            .unwrap();
        assert!(selected.ble_control_linked);
        assert!(!selected.ble_companion.unwrap().write_confirmed);

        for allow in [false, true] {
            let runner = session.clone();
            let requested = tokio::spawn(async move { runner.toggle_gain().await });
            let (generation, prompt) = pending_prompt(&session).await;
            assert!(prompt.action.contains("gain"));
            assert!(session
                .answer_ble_prompt(generation, prompt.token, "second", true)
                .await
                .is_err());
            assert!(writes.lock().unwrap().is_empty());
            session
                .answer_ble_prompt(generation, prompt.token, "first", allow)
                .await
                .unwrap();
            assert_eq!(requested.await.unwrap().is_ok(), allow);
            assert!(session
                .answer_ble_prompt(generation, prompt.token, "first", allow)
                .await
                .is_err());
        }
        assert_eq!(
            *writes.lock().unwrap(),
            [DeviceCommand::SetGain {
                gain: GainLevel::High
            }]
        );
        let updated = session.step_volume(1).await.unwrap();
        assert_eq!(writes.lock().unwrap().len(), 2);
        session
            .handle_ble_companion_lost(LinkLoss::BleNotification(updated.session_generation))
            .await;
        *ids.lock().unwrap() = vec!["second".into()];
        let disconnected = session.get_state().await;
        let lost = session
            .discover_ble(disconnected.session_generation, None)
            .await
            .unwrap();
        assert!(!lost.ble_control_linked);
        assert_eq!(lost.ble_companion.unwrap().selected.unwrap().id, "first");
        ids.lock().unwrap().push("first".into());
        let restored = session
            .discover_ble(lost.session_generation, None)
            .await
            .unwrap();
        assert!(restored.ble_control_linked);
        assert!(restored.ble_companion.unwrap().write_confirmed);
        let switched = session
            .discover_ble(restored.session_generation, Some("second".into()))
            .await
            .unwrap();
        assert!(!switched.ble_companion.unwrap().write_confirmed);
        assert!(session
            .danger_action(DangerAction::FactoryReset, "")
            .await
            .is_err());
        let runner = session.clone();
        let danger = tokio::spawn(async move {
            runner
                .danger_action(DangerAction::FactoryReset, "CONFIRM")
                .await
        });
        let (generation, prompt) = pending_prompt(&session).await;
        assert_eq!(prompt.action, "factory reset");
        session.disconnect_manual().await.unwrap();
        assert!(danger.await.unwrap().is_err());
        assert!(session
            .answer_ble_prompt(generation, prompt.token, "second", true)
            .await
            .is_err());
        *ids.lock().unwrap() = vec!["first".into()];
        let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
        let fresh = session
            .discover_ble(usb.session_generation, None)
            .await
            .unwrap();
        assert!(!fresh.ble_companion.unwrap().write_confirmed);
    }

    #[tokio::test]
    async fn defer_and_choose_on_the_same_usb_connection_without_granting_ble_writes() {
        let (session, _, ble_commands, _) = btr17_session(None, None, None);
        let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
        let connection = usb.usb_unit.unwrap().connection;
        let deferred = session
            .choose_usb_unit(connection, UsbUnitChoice::Later)
            .await
            .unwrap();
        assert!(deferred.usb_unit.unwrap().deferred);
        let manual = session
            .execute_command(DeviceCommand::SetEqPreset { id: 161 })
            .await
            .unwrap();
        assert_eq!(manual.eq_preset, Some(161));
        let edited = session
            .execute_command(DeviceCommand::SetMasterGain { gain_db: -3.0 })
            .await
            .unwrap();
        assert_eq!(edited.master_gain_db, Some(-3.0));
        session.handle_watch_event(WatchEvent::BleAvailable).await;
        assert!(session.get_state().await.usb_unit.unwrap().deferred);
        let selected = session
            .choose_usb_unit(
                connection,
                UsbUnitChoice::Add {
                    name: "Home BTR17".into(),
                },
            )
            .await
            .unwrap();
        let unit = selected.usb_unit.unwrap();
        assert!(!unit.deferred);
        assert!(unit.id.is_some());
        assert!(!selected.ble_companion.unwrap().allows_writes());
        assert!(ble_commands.lock().unwrap().is_empty());
        session
            .handle_ble_companion_lost(LinkLoss::BleNotification(selected.session_generation))
            .await;
        assert_eq!(session.get_state().await.usb_unit.as_ref(), Some(&unit));
        session.handle_watch_event(WatchEvent::BleAvailable).await;
        assert_eq!(
            session.refresh_full().await.unwrap().usb_unit.as_ref(),
            Some(&unit)
        );
        session.disconnect_manual().await.unwrap();
        let fresh = session
            .connect_mode(ConnectMode::Usb)
            .await
            .unwrap()
            .usb_unit
            .unwrap();
        assert_ne!(fresh.connection, connection);
        assert!(fresh.id.is_none() && !fresh.deferred);
        assert!(session
            .choose_usb_unit(connection, UsbUnitChoice::Later)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn two_named_btr17_units_survive_restart_and_require_a_fresh_choice() {
        let (session, host, _, _) = btr17_session(None, None, None);
        let mut ids = Vec::new();
        for name in ["Home BTR17", "Office BTR17"] {
            let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
            let unit = usb.usb_unit.unwrap();
            assert!(unit.id.is_none());
            let state = session
                .choose_usb_unit(unit.connection, UsbUnitChoice::Add { name: name.into() })
                .await
                .unwrap();
            ids.push(state.usb_unit.unwrap().id.unwrap());
            session.disconnect_manual().await.unwrap();
        }
        assert_ne!(ids[0], ids[1]);
        let saved =
            serde_json::to_string(host.saved_settings.lock().unwrap().last().unwrap()).unwrap();
        let restarted = SessionManager::new(
            serde_json::from_str(&saved).unwrap(),
            host,
            session.connector.clone(),
            test_watcher(),
            Duration::ZERO,
        );
        let units = restarted.get_settings().await.named_usb_units;
        assert_eq!(
            units
                .iter()
                .map(|unit| unit.name.as_str())
                .collect::<Vec<_>>(),
            ["Home BTR17", "Office BTR17"]
        );
        assert_eq!(units[0].id, ids[0]);
        assert_eq!(units[1].id, ids[1]);
        let usb = restarted
            .connect_mode(ConnectMode::Usb)
            .await
            .unwrap()
            .usb_unit
            .unwrap();
        assert!(usb.id.is_none());
        let chosen = restarted
            .choose_usb_unit(
                usb.connection,
                UsbUnitChoice::Select {
                    id: ids[1].clone(),
                    profile_id: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(chosen.usb_unit.unwrap().id.as_ref(), Some(&ids[1]));
    }

    fn ie_600_profile() -> HeadphoneProfile {
        HeadphoneProfile {
            id: "ie".into(),
            name: "IE 600".into(),
            master_gain_db: -2.0,
            bands: default_flat_bands(),
            gain: None,
            dac_filter: None,
        }
    }

    #[tokio::test]
    async fn tray_and_shortcut_apply_the_same_assigned_curve_as_the_window() {
        let serial = DeviceIdentity::from_serial("fiio-btr17", "home");
        let (session, host, _, writes) = btr17_session(serial, None, None);
        let profile = ie_600_profile();
        host.profiles.lock().unwrap().push(profile.clone());
        remember_assignment(&session, "serial:home", "ie", 162).await;
        session.connect_mode(ConnectMode::Usb).await.unwrap();
        let window = session
            .apply_headphone_profile(profile.clone())
            .await
            .unwrap();
        let expected = vec![
            DeviceCommand::SetEqPreset { id: 162 },
            DeviceCommand::ApplyPeqBands {
                master_gain_db: -2.0,
                bands: profile.bands.clone(),
            },
        ];
        assert_eq!(*writes.lock().unwrap(), expected);
        for from_tray in [true, false] {
            writes.lock().unwrap().clear();
            if from_tray {
                let action = crate::tray::TrayAction::from_menu_id("profile:ie").unwrap();
                crate::tray::dispatch_tray_action(&session, action).await;
            } else {
                session.cycle_next_profile().await;
            }
            assert_eq!(*writes.lock().unwrap(), expected);
            let state = session.get_state().await;
            assert_eq!(state.eq_preset, window.eq_preset);
            assert_eq!(state.master_gain_db, window.master_gain_db);
            assert_eq!(state.peq_bands, window.peq_bands);
            assert!(matches!(session.take_profile_feedback().await.last(),
                Some(ProfileFeedback::Applied { profile, state }) if profile.name == "IE 600" && state.eq_preset == Some(162)));
        }
    }

    #[tokio::test]
    async fn applying_from_the_tray_supersedes_a_delayed_edit_on_the_same_slot() {
        let serial = DeviceIdentity::from_serial("fiio-btr17", "home");
        let (session, host, _, writes) = btr17_session(serial, None, None);
        host.profiles.lock().unwrap().push(ie_600_profile());
        remember_assignment(&session, "serial:home", "ie", 160).await;
        let before = session.connect_mode(ConnectMode::Usb).await.unwrap();
        let pending = PeqTarget::from_state(&before);
        let action = crate::tray::TrayAction::from_menu_id("profile:ie").unwrap();
        crate::tray::dispatch_tray_action(&session, action).await;
        assert_eq!(session.get_state().await.eq_preset, before.eq_preset);
        writes.lock().unwrap().clear();
        let error = session
            .execute_checked(
                DeviceCommand::SetMasterGain { gain_db: -6.0 },
                Some(pending),
            )
            .await
            .unwrap_err();
        assert!(error.contains("profile"), "{error}");
        assert!(writes.lock().unwrap().is_empty());
        assert_eq!(session.get_state().await.master_gain_db, Some(-2.0));
    }

    #[tokio::test]
    async fn unassigned_next_profile_waits_in_the_picker_and_physical_eq_off_expires() {
        let serial = DeviceIdentity::from_serial("fiio-btr17", "home");
        let switch = Arc::new(AtomicBool::new(true));
        let (session, host, _, writes) =
            btr17_with_candidates(serial, None, None, Arc::default(), Some(switch.clone()));
        let ie = ie_600_profile();
        let hd = HeadphoneProfile {
            id: "hd".into(),
            name: "HD 6XX".into(),
            ..ie.clone()
        };
        host.profiles
            .lock()
            .unwrap()
            .extend([ie.clone(), hd.clone()]);
        remember_assignment(&session, "serial:home", "ie", 162).await;
        session.connect_mode(ConnectMode::Usb).await.unwrap();
        let playing = session.apply_headphone_profile(ie).await.unwrap();
        writes.lock().unwrap().clear();

        for from_tray in [true, false, false] {
            if from_tray {
                let action = crate::tray::TrayAction::from_menu_id("profile:hd").unwrap();
                crate::tray::dispatch_tray_action(&session, action).await;
            } else {
                session.cycle_next_profile().await;
            }
            assert!(matches!(session.take_profile_feedback().await.as_slice(),
                [ProfileFeedback::ChooseSlot { profile, unit_id, target, .. }] if profile == &hd &&
                unit_id == "serial:home" && target.preset == Some(162)));
            assert_eq!(session.get_state().await.peq_bands, playing.peq_bands);
            assert!(writes.lock().unwrap().is_empty());
        }

        switch.store(false, Ordering::Relaxed);
        session.poll_once(true).await;
        session.cycle_next_profile().await;
        assert!(matches!(session.take_profile_feedback().await.as_slice(),
            [ProfileFeedback::Failed { message }] if message.contains("Enable EQ") && message.contains("retry")));
        switch.store(true, Ordering::Relaxed);
        session.poll_once(true).await;
        assert!(session.take_profile_feedback().await.is_empty());
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn assigned_tray_profile_with_physical_eq_off_brings_the_reason_to_the_window() {
        let serial = DeviceIdentity::from_serial("fiio-btr17", "home");
        let (session, host, _, writes) = btr17_with_candidates(
            serial,
            None,
            None,
            Arc::default(),
            Some(Arc::new(AtomicBool::new(false))),
        );
        host.profiles.lock().unwrap().push(ie_600_profile());
        remember_assignment(&session, "serial:home", "ie", 162).await;
        session.connect_mode(ConnectMode::Usb).await.unwrap();
        let action = crate::tray::TrayAction::from_menu_id("profile:ie").unwrap();
        crate::tray::dispatch_tray_action(&session, action).await;
        assert!(matches!(session.take_profile_feedback().await.as_slice(),
            [ProfileFeedback::Failed {message}] if message.contains("Enable EQ") && message.contains("retry")));
        assert!(host.profile_needs_attention.load(Ordering::Relaxed));
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn profiles_reuse_each_named_units_slot_after_restart_and_require_explicit_transfer() {
        let (session, host, _, writes) = btr17_session(None, None, None);
        let ie = HeadphoneProfile {
            id: "ie".into(),
            name: "IE 600".into(),
            master_gain_db: -2.0,
            bands: default_flat_bands(),
            gain: None,
            dac_filter: None,
        };
        let hd = HeadphoneProfile {
            id: "hd".into(),
            name: "HD 6XX".into(),
            ..ie.clone()
        };
        host.profiles
            .lock()
            .unwrap()
            .extend([ie.clone(), hd.clone()]);
        for (name, slot) in [("Home", 162), ("Office", 169)] {
            let connection = session
                .connect_mode(ConnectMode::Usb)
                .await
                .unwrap()
                .usb_unit
                .unwrap()
                .connection;
            let unit = session
                .choose_usb_unit(connection, UsbUnitChoice::Add { name: name.into() })
                .await
                .unwrap()
                .usb_unit
                .unwrap();
            let before = writes.lock().unwrap().len();
            assert!(session.apply_headphone_profile(ie.clone()).await.is_err());
            assert_eq!(writes.lock().unwrap().len(), before);
            let choice = UsbSlotChoice {
                connection,
                unit_id: unit.id.unwrap(),
                slot,
                previous_profile_id: None,
                automatic: false,
            };
            let state = session
                .assign_and_apply_profile(ie.clone(), None, Some(choice))
                .await
                .unwrap();
            assert_eq!(
                (state.eq_preset, state.master_gain_db),
                (Some(slot), Some(-2.0))
            );
            session.disconnect_manual().await.unwrap();
        }
        let saved =
            serde_json::to_string(host.saved_settings.lock().unwrap().last().unwrap()).unwrap();
        let restarted = SessionManager::new(
            serde_json::from_str(&saved).unwrap(),
            host.clone(),
            session.connector.clone(),
            test_watcher(),
            Duration::ZERO,
        );
        for (unit_id, slot) in [("local:1", 162), ("local:2", 169)] {
            let connection = restarted
                .connect_mode(ConnectMode::Usb)
                .await
                .unwrap()
                .usb_unit
                .unwrap()
                .connection;
            restarted
                .choose_usb_unit(
                    connection,
                    UsbUnitChoice::Select {
                        id: unit_id.into(),
                        profile_id: None,
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                restarted
                    .apply_headphone_profile(ie.clone())
                    .await
                    .unwrap()
                    .eq_preset,
                Some(slot)
            );
            restarted
                .set_automatic_usb_profile(connection, unit_id, Some(ie.id.clone()))
                .await
                .unwrap();
            let replace = |previous_profile_id| UsbSlotChoice {
                connection,
                unit_id: unit_id.into(),
                slot,
                previous_profile_id,
                automatic: false,
            };
            let before = writes.lock().unwrap().len();
            assert!(restarted
                .assign_and_apply_profile(hd.clone(), None, Some(replace(None)))
                .await
                .is_err());
            assert_eq!(writes.lock().unwrap().len(), before);
            restarted
                .assign_and_apply_profile(hd.clone(), None, Some(replace(Some("ie".into()))))
                .await
                .unwrap();
            assert_eq!(
                restarted
                    .get_settings()
                    .await
                    .automatic_usb_profile(unit_id),
                None
            );
            assert!(restarted.apply_headphone_profile(ie.clone()).await.is_err());
            assert_eq!(host.load_profiles(), vec![ie.clone(), hd.clone()]);
            restarted.disconnect_manual().await.unwrap();
        }
    }

    #[tokio::test]
    async fn interrupted_usb_profile_waits_for_explicit_retry_on_the_original_unit() {
        async fn identify(session: &SessionManager, state: DeviceState) -> DeviceState {
            let unit = state.usb_unit.as_ref().unwrap();
            if unit.id.is_some() {
                return state;
            }
            session
                .choose_usb_unit(
                    unit.connection,
                    UsbUnitChoice::Select {
                        id: "local:home".into(),
                        profile_id: None,
                    },
                )
                .await
                .unwrap()
        }
        for (serial_less, delete_profile) in [(false, false), (true, false), (true, true)] {
            let home_id = if serial_less {
                "local:home"
            } else {
                "serial:home"
            };
            let profile = HeadphoneProfile {
                id: "ie".into(),
                name: "IE 600".into(),
                master_gain_db: -2.0,
                bands: default_flat_bands(),
                gain: None,
                dac_filter: None,
            };
            let gate = Arc::new(ReadGate::default());
            let writes = Arc::new(StdMutex::new(Vec::new()));
            let mut partial = default_flat_bands();
            partial[2].gain_db = 3.5;
            let capabilities = DeviceCapabilities::btr17_usb();
            let connections = StdMutex::new(std::collections::VecDeque::from([
                ("home", Some(gate.clone()), true),
                ("office", None, true),
                ("home", None, false),
                ("home", None, true),
            ]));
            let recorder = writes.clone();
            let connector = FakeConnector::new(move |_| {
                let (serial, profile_interruption, enabled) =
                    connections.lock().unwrap().pop_front().unwrap();
                let (bat_tx, _) = broadcast::channel(4);
                let (disc_tx, disc_rx) = watch::channel(false);
                Ok(Box::new(FakeConnection {
                    scenario: None,
                    identity: if serial_less && serial == "home" {
                        None
                    } else {
                        DeviceIdentity::from_serial("fiio-btr17", serial)
                    },
                    read_gate: None,
                    profile_interruption,
                    kind: TransportKind::UsbHid,
                    caps: capabilities.clone(),
                    initial: DeviceState {
                        connected: true,
                        transport: Some(TransportKind::UsbHid),
                        driver_id: Some("fiio-btr17".into()),
                        capabilities: Some(capabilities.clone()),
                        eq_enabled: Some(enabled),
                        eq_preset: Some(162),
                        master_gain_db: enabled.then_some(-2.0),
                        peq_bands: if enabled { partial.clone() } else { Vec::new() },
                        ..Default::default()
                    },
                    executed: recorder.clone(),
                    dangers: Arc::default(),
                    bat_tx,
                    _disc_tx: disc_tx,
                    disc_rx,
                    poll_hook: None,
                }))
            });
            let host = FakeHost::new(vec![profile.clone()]);
            let session = SessionManager::new(
                AppSettings {
                    named_usb_units: vec![NamedUsbUnit {
                        id: "local:home".into(),
                        name: "Home BTR17".into(),
                    }],
                    ..AppSettings::default()
                },
                host.clone(),
                connector,
                test_watcher(),
                Duration::ZERO,
            );
            remember_assignment(&session, home_id, "ie", 162).await;
            let home = identify(
                &session,
                session.connect_mode(ConnectMode::Usb).await.unwrap(),
            )
            .await;
            session
                .set_automatic_usb_profile(
                    home.usb_unit.as_ref().unwrap().connection,
                    home_id,
                    Some(profile.id.clone()),
                )
                .await
                .unwrap();
            let apply = {
                let session = session.clone();
                let profile = profile.clone();
                tokio::spawn(async move { session.apply_headphone_profile(profile).await })
            };
            gate.started.notified().await;
            assert_eq!(
                host.saved_settings
                    .lock()
                    .unwrap()
                    .last()
                    .unwrap()
                    .usb_profile_recoveries[home_id]
                    .slot,
                162
            );
            session.handle_watch_event(WatchEvent::UsbDetached).await;
            let office = session.connect_mode(ConnectMode::Usb).await.unwrap();
            gate.resume.notify_one();
            let error = apply.await.unwrap().unwrap_err();
            assert!(
                error.contains("Some settings may have reached the BTR17"),
                "{error}"
            );
            let current = session.get_state().await;
            assert_eq!(current.usb_unit, office.usb_unit);
            assert!(current.usb_profile_recoveries.contains_key(home_id));
            assert!(!current.usb_profile_recoveries.contains_key("serial:office"));
            // Simulate process restart: only the serialized preferences and library survive.
            let disk =
                serde_json::to_string(host.saved_settings.lock().unwrap().last().unwrap()).unwrap();
            let session = SessionManager::new(
                AppSettings::from_json(&disk).unwrap(),
                host.clone(),
                session.connector.clone(),
                test_watcher(),
                Duration::ZERO,
            );
            assert!(session
                .get_state()
                .await
                .usb_profile_recoveries
                .contains_key(home_id));
            let before = writes.lock().unwrap().len();
            assert_eq!(before, 3);

            let off = identify(
                &session,
                session.connect_mode(ConnectMode::Usb).await.unwrap(),
            )
            .await;
            assert!(off.usb_profile_readback.unwrap().bands.is_empty());
            assert_eq!(writes.lock().unwrap().len(), before);
            assert!(session
                .apply_headphone_profile(profile.clone())
                .await
                .unwrap_err()
                .contains("Enable EQ"));
            assert!(session
                .assign_and_apply_profile(profile.clone(), Some(PeqTarget::from_state(&home)), None)
                .await
                .is_err());
            let on = identify(
                &session,
                session.connect_mode(ConnectMode::Usb).await.unwrap(),
            )
            .await;
            let readback = on.usb_profile_readback.unwrap();
            assert_eq!(
                (readback.slot, readback.master_gain_db),
                (Some(162), Some(-2.0))
            );
            assert_eq!(readback.bands[2].gain_db, 3.5);
            assert_eq!(writes.lock().unwrap().len(), before);
            if delete_profile {
                assert!(session
                    .delete_library_profile("ie")
                    .await
                    .unwrap()
                    .is_empty());
                assert!(session.get_state().await.usb_profile_recoveries.is_empty());
                assert_eq!(writes.lock().unwrap().len(), before);
                assert!(host
                    .saved_settings
                    .lock()
                    .unwrap()
                    .last()
                    .unwrap()
                    .usb_profile_recoveries
                    .is_empty());
                continue;
            }
            let retried = session
                .apply_headphone_profile(profile.clone())
                .await
                .unwrap();
            assert_eq!(retried.eq_preset, Some(162));
            assert_eq!(retried.peq_bands, profile.bands);
            assert!(retried.usb_profile_recoveries.is_empty());
            assert!(host
                .saved_settings
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .usb_profile_recoveries
                .is_empty());
            assert_eq!(writes.lock().unwrap().len(), before + 2);
        }
    }

    #[tokio::test]
    async fn upgrading_global_usb_choice_waits_for_explicit_setup_even_with_a_known_unit_and_slot()
    {
        let serial = DeviceIdentity::from_serial("fiio-btr17", "home");
        let (session, host, _, writes) = btr17_session(serial, None, None);
        let profile = HeadphoneProfile {
            id: "ie".into(),
            name: "IE 600".into(),
            master_gain_db: -2.0,
            bands: default_flat_bands(),
            gain: None,
            dac_filter: None,
        };
        host.profiles.lock().unwrap().push(profile.clone());
        let legacy =
            r#"{"auto_profile_usb_id":"ie","usb_profile_slots":{"serial:home":{"ie":162}}}"#;
        let restarted = SessionManager::new(
            AppSettings::from_json(legacy).unwrap(),
            host.clone(),
            session.connector.clone(),
            test_watcher(),
            Duration::ZERO,
        );
        restarted.connect_mode(ConnectMode::Usb).await.unwrap();
        assert!(
            writes.lock().unwrap().is_empty(),
            "A legacy choice is only a suggestion"
        );
        assert_eq!(
            restarted
                .get_settings()
                .await
                .usb_profile_suggestion
                .as_deref(),
            Some("ie")
        );
        assert_eq!(host.load_profiles(), vec![profile]);
    }

    #[tokio::test]
    async fn accepting_suggestion_configures_only_one_unit_and_later_applies_its_own_profile() {
        let (original, host, _, writes) = btr17_session(None, None, None);
        let ie = HeadphoneProfile {
            id: "ie".into(),
            name: "IE 600".into(),
            master_gain_db: -2.0,
            bands: default_flat_bands(),
            gain: None,
            dac_filter: None,
        };
        let hd = HeadphoneProfile {
            id: "hd".into(),
            name: "HD 6XX".into(),
            master_gain_db: -4.0,
            ..ie.clone()
        };
        host.profiles
            .lock()
            .unwrap()
            .extend([ie.clone(), hd.clone()]);
        let restart = |settings| {
            SessionManager::new(
                settings,
                host.clone(),
                original.connector.clone(),
                test_watcher(),
                Duration::ZERO,
            )
        };
        let session = restart(AppSettings::from_json(r#"{"auto_profile_usb_id":"ie"}"#).unwrap());
        for (name, profile, slot) in [("Home", &ie, 162), ("Office", &hd, 169)] {
            let unit = session
                .connect_mode(ConnectMode::Usb)
                .await
                .unwrap()
                .usb_unit
                .unwrap();
            let chosen = session
                .choose_usb_unit(unit.connection, UsbUnitChoice::Add { name: name.into() })
                .await
                .unwrap();
            assert!(writes.lock().unwrap().is_empty());
            let unit_id = chosen.usb_unit.unwrap().id.unwrap();
            session.assign_and_apply_profile(profile.clone(), None, Some(serde_json::from_value(serde_json::json!({
                "connection":unit.connection, "unit_id":unit_id, "slot":slot, "automatic":true
            })).unwrap())).await.unwrap();
            assert!(session
                .get_settings()
                .await
                .usb_profile_suggestion
                .is_none());
            writes.lock().unwrap().clear();
            session.disconnect_manual().await.unwrap();
        }
        let saved =
            serde_json::to_string(host.saved_settings.lock().unwrap().last().unwrap()).unwrap();
        let restarted = restart(AppSettings::from_json(&saved).unwrap());
        for (id, profile, slot) in [("local:1", &ie, 162), ("local:2", &hd, 169)] {
            let unit = restarted
                .connect_mode(ConnectMode::Usb)
                .await
                .unwrap()
                .usb_unit
                .unwrap();
            restarted
                .choose_usb_unit(unit.connection, UsbUnitChoice::Later)
                .await
                .unwrap();
            assert!(writes.lock().unwrap().is_empty());
            let select = |profile_id: &str| {
                serde_json::from_value(
                    serde_json::json!({"type":"select", "id":id, "profile_id":profile_id}),
                )
                .unwrap()
            };
            assert!(restarted
                .choose_usb_unit(unit.connection, select("stale"))
                .await
                .is_err());
            assert!(writes.lock().unwrap().is_empty());
            let chosen = restarted
                .choose_usb_unit(unit.connection, select(&profile.id))
                .await
                .unwrap();
            assert_eq!(
                (chosen.eq_preset, chosen.master_gain_db),
                (Some(slot), Some(profile.master_gain_db))
            );
            assert_eq!(writes.lock().unwrap().len(), 2);
            writes.lock().unwrap().clear();
            restarted.disconnect_manual().await.unwrap();
        }
        assert_eq!(host.load_profiles(), vec![ie, hd]);
    }

    #[tokio::test]
    async fn changing_and_deleting_a_library_profile_preserves_playback_and_cleans_each_units_preferences(
    ) {
        let serial = DeviceIdentity::from_serial("fiio-btr17", "home");
        let (original, host, _, writes) = btr17_session(serial, None, None);
        let before = AppSettings::from_json(
            r#"{
            "auto_profile_usb_id":null,
            "usb_profile_slots":{"serial:home":{"ie":162},"local:2":{"ie":169,"hd":163}},
            "automatic_usb_profiles":{"local:2":"ie"}
        }"#,
        )
        .unwrap();
        assert!(before.usb_profile_suggestion.is_none());
        let session = SessionManager::new(
            before,
            host.clone(),
            original.connector.clone(),
            test_watcher(),
            Duration::ZERO,
        );
        let mut profile = HeadphoneProfile {
            id: "ie".into(),
            name: "IE 600".into(),
            master_gain_db: -2.0,
            bands: default_flat_bands(),
            gain: None,
            dac_filter: None,
        };
        session.save_library_profile(profile.clone()).await.unwrap();
        let unit = session
            .connect_mode(ConnectMode::Usb)
            .await
            .unwrap()
            .usb_unit
            .unwrap();
        assert!(writes.lock().unwrap().is_empty());
        session
            .set_automatic_usb_profile(unit.connection, "serial:home", Some(profile.id.clone()))
            .await
            .unwrap();
        session.disconnect_manual().await.unwrap();
        let playing = session.connect_mode(ConnectMode::Usb).await.unwrap();
        assert_eq!(playing.eq_preset, Some(162));
        let unit = playing.usb_unit.as_ref().unwrap();
        session
            .set_automatic_usb_profile(unit.connection, "serial:home", None)
            .await
            .unwrap();
        assert_eq!(
            session
                .get_settings()
                .await
                .automatic_usb_profile("local:2"),
            Some("ie")
        );
        assert_eq!(
            session
                .get_settings()
                .await
                .automatic_usb_profile("serial:home"),
            None
        );
        assert!(session
            .set_automatic_usb_profile(unit.connection, "serial:home", Some("missing".into()))
            .await
            .is_err());
        session
            .set_automatic_usb_profile(unit.connection, "serial:home", Some(profile.id.clone()))
            .await
            .unwrap();
        let count = writes.lock().unwrap().len();
        profile.name = "IE 600 updated".into();
        profile.master_gain_db = -6.0;
        assert_eq!(
            session.save_library_profile(profile.clone()).await.unwrap(),
            vec![profile]
        );
        assert_eq!(
            session
                .get_settings()
                .await
                .automatic_usb_profile("serial:home"),
            Some("ie")
        );
        assert_eq!(
            session.get_settings().await.assigned_slot("local:2", "ie"),
            Some(169)
        );
        assert!(session
            .delete_library_profile("ie")
            .await
            .unwrap()
            .is_empty());
        let settings = host.saved_settings.lock().unwrap().last().unwrap().clone();
        assert!(settings.automatic_usb_profiles.is_empty());
        assert_eq!(settings.assigned_slot("serial:home", "ie"), None);
        assert_eq!(settings.assigned_slot("local:2", "ie"), None);
        assert_eq!(settings.assigned_slot("local:2", "hd"), Some(163));
        let state = session.get_state().await;
        assert_eq!(
            (state.eq_preset, state.master_gain_db, state.peq_bands),
            (Some(162), Some(-2.0), playing.peq_bands)
        );
        assert_eq!(writes.lock().unwrap().len(), count);
    }

    #[tokio::test]
    async fn physical_eq_off_explains_the_skipped_automatic_profile_and_does_not_replay_it() {
        let switch = Arc::new(AtomicBool::new(false));
        let serial = DeviceIdentity::from_serial("fiio-btr17", "home");
        let (original, host, _, writes) =
            btr17_with_candidates(serial, None, None, Arc::default(), Some(switch.clone()));
        let settings = AppSettings::from_json(
            r#"{
            "automatic_usb_profiles":{"serial:home":"ie"},
            "usb_profile_slots":{"serial:home":{"ie":162}}
        }"#,
        )
        .unwrap();
        let session = SessionManager::new(
            settings,
            host,
            original.connector.clone(),
            test_watcher(),
            Duration::ZERO,
        );
        let profile = HeadphoneProfile {
            id: "ie".into(),
            name: "IE 600".into(),
            master_gain_db: -2.0,
            bands: default_flat_bands(),
            gain: None,
            dac_filter: None,
        };
        session.save_library_profile(profile.clone()).await.unwrap();
        let skipped = session.connect_mode(ConnectMode::Usb).await.unwrap();
        assert_eq!(
            skipped.usb_unit.unwrap().automatic_notice.as_deref(),
            Some("Automatic profile IE 600 skipped because physical EQ is off.")
        );
        assert!(writes.lock().unwrap().is_empty());
        switch.store(true, Ordering::Relaxed);
        session.poll_once(true).await;
        assert_eq!(session.get_state().await.eq_enabled, Some(true));
        assert!(writes.lock().unwrap().is_empty());
        let manual = session.apply_headphone_profile(profile).await.unwrap();
        assert_eq!(manual.eq_preset, Some(162));
        assert!(manual.usb_unit.unwrap().automatic_notice.is_none());
    }

    #[tokio::test]
    async fn serial_less_btr17_waits_for_identification_before_applying_profiles() {
        let (session, host, _, usb_commands) = btr17_session(None, None, None);
        let profile = HeadphoneProfile {
            id: "phones".into(),
            name: "Phones".into(),
            gain: None,
            dac_filter: None,
            bands: default_flat_bands(),
            master_gain_db: -2.0,
        };
        host.profiles.lock().unwrap().push(profile.clone());
        let mut settings = session.get_settings().await;
        settings.auto_profile_usb_id = Some(profile.id.clone());
        session.update_settings(settings).await.unwrap();
        let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
        assert_eq!(usb.master_gain_db, None);
        let error = session.apply_headphone_profile(profile).await.unwrap_err();
        assert!(error.contains("Choose the connected BTR17"));
        assert!(usb_commands.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn automatic_usb_profile_skips_ble_until_deliberately_applied() {
        let serial = DeviceIdentity::from_serial("fiio-btr17", "home-unit");
        let (session, host, writes, usb_writes) = btr17_session(serial, None, None);
        let profile = HeadphoneProfile {
            id: "phones".into(),
            name: "Phones".into(),
            gain: Some(GainLevel::Low),
            dac_filter: Some(3),
            bands: default_flat_bands(),
            master_gain_db: -2.0,
        };
        host.profiles.lock().unwrap().push(profile.clone());
        session
            .settings
            .lock()
            .await
            .automatic_usb_profiles
            .insert("serial:home-unit".into(), profile.id.clone());
        remember_assignment(&session, "serial:home-unit", &profile.id, 160).await;
        let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
        assert_eq!(usb.master_gain_db, Some(-2.0));
        session.handle_watch_event(WatchEvent::BleAvailable).await;
        let preview = session.get_state().await;
        assert!(preview.ble_control_linked);
        assert_eq!(
            preview.ble_companion.unwrap().partial_profile.unwrap().id,
            profile.id
        );
        assert!(writes.lock().unwrap().is_empty());
        let runner = session.clone();
        let volume = tokio::spawn(async move { runner.step_volume(1).await });
        let (generation, prompt) = pending_prompt(&session).await;
        session
            .answer_ble_prompt(generation, prompt.token, "ble-one", true)
            .await
            .unwrap();
        assert!(volume
            .await
            .unwrap()
            .unwrap()
            .ble_companion
            .unwrap()
            .partial_profile
            .is_some());
        assert_eq!(
            *writes.lock().unwrap(),
            [DeviceCommand::SetVolume { value: 1 }]
        );
        let mut edited = profile.bands[2].clone();
        edited.gain_db = 4.5;
        let tuned = session
            .execute_command(DeviceCommand::SetPeqBand {
                band: edited.clone(),
            })
            .await
            .unwrap();
        let before = usb_writes.lock().unwrap().clone();
        let done = session
            .complete_profile_settings(PeqTarget::from_state(&tuned), &profile.id)
            .await
            .unwrap();
        assert_eq!(done.peq_bands[2], edited);
        assert_eq!(*usb_writes.lock().unwrap(), before);
        assert!(done.ble_companion.unwrap().partial_profile.is_none());
        assert_eq!(
            writes.lock().unwrap()[1..],
            [
                DeviceCommand::SetGain {
                    gain: GainLevel::Low
                },
                DeviceCommand::SetDacFilter { id: 3 }
            ]
        );
    }

    fn controlled_btr17(verified_ble: bool) -> (Btr17Fixture, Arc<Btr17Scenario>) {
        let identity = DeviceIdentity::from_serial("fiio-btr17", "home");
        let scenario = Arc::new(Btr17Scenario::default());
        let fixture = btr17_scenario(
            identity.clone(),
            if verified_ble { identity } else { None },
            None,
            Arc::new(StdMutex::new(vec!["ble-one".into()])),
            None,
            Some(scenario.clone()),
        );
        (fixture, scenario)
    }

    #[tokio::test]
    async fn physical_slot_change_during_consent_dismisses_remaining_settings() {
        let ((session, _, writes, _), scenario) = controlled_btr17(false);
        session.connect_mode(ConnectMode::Usb).await.unwrap();
        let profile = HeadphoneProfile {
            gain: Some(GainLevel::Low),
            ..ie_600_profile()
        };
        remember_assignment(&session, "serial:home", &profile.id, 160).await;
        let applied = session.apply_headphone_profile(profile).await.unwrap();
        let linked = session
            .discover_ble(applied.session_generation, None)
            .await
            .unwrap();
        let runner = session.clone();
        let request = tokio::spawn(async move {
            runner
                .complete_profile_settings(PeqTarget::from_state(&linked), "ie")
                .await
        });
        let (generation, prompt) = pending_prompt(&session).await;
        *scenario.physical_slot.lock().unwrap() = Some(161);
        session
            .answer_ble_prompt(generation, prompt.token, "ble-one", true)
            .await
            .unwrap();
        assert!(request.await.unwrap().is_err());
        assert!(writes.lock().unwrap().is_empty());
        assert!(session
            .get_state()
            .await
            .ble_companion
            .unwrap()
            .partial_profile
            .is_none());
    }

    #[tokio::test]
    async fn retry_after_filter_failure_sends_only_the_missing_filter() {
        for entry in ["window", "tray", "automatic"] {
            let ((session, host, writes, usb_writes), scenario) = controlled_btr17(true);
            let profile = HeadphoneProfile {
                gain: Some(GainLevel::Low),
                dac_filter: Some(3),
                ..ie_600_profile()
            };
            session.save_library_profile(profile.clone()).await.unwrap();
            remember_assignment(&session, "serial:home", &profile.id, 162).await;
            scenario.fail_next_filter.store(true, Ordering::SeqCst);
            let partial = if entry == "automatic" {
                session
                    .settings
                    .lock()
                    .await
                    .automatic_usb_profiles
                    .insert("serial:home".into(), profile.id.clone());
                session.connect_mode(ConnectMode::Ble).await.unwrap();
                session.connect_mode(ConnectMode::Usb).await.unwrap()
            } else {
                let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
                session
                    .discover_ble(usb.session_generation, None)
                    .await
                    .unwrap();
                if entry == "tray" {
                    session.request_native_profile(Some(&profile.id)).await;
                    let feedback = session.take_profile_feedback().await;
                    assert!(matches!(
                        feedback.as_slice(),
                        [ProfileFeedback::Applied { .. }]
                    ));
                    assert!(host.profile_needs_attention.load(Ordering::SeqCst));
                    session.get_state().await
                } else {
                    session
                        .apply_headphone_profile(profile.clone())
                        .await
                        .unwrap()
                }
            };
            assert_eq!(
                (partial.eq_preset, partial.master_gain_db),
                (Some(162), Some(-2.0))
            );
            assert_eq!(partial.peq_bands, profile.bands);
            assert!(partial
                .usb_unit
                .as_ref()
                .unwrap()
                .automatic_notice
                .is_none());
            let remaining = partial
                .ble_companion
                .as_ref()
                .unwrap()
                .partial_profile
                .as_ref()
                .unwrap();
            assert_eq!(remaining.error.as_deref(), Some("Filter write failed"));
            assert_eq!((remaining.gain, remaining.dac_filter), (None, Some(3)));
            let before = usb_writes.lock().unwrap().len();
            let done = session
                .complete_profile_settings(PeqTarget::from_state(&partial), "ie")
                .await
                .unwrap();
            assert!(done.ble_companion.unwrap().partial_profile.is_none());
            assert_eq!(
                *writes.lock().unwrap(),
                [
                    DeviceCommand::SetGain {
                        gain: GainLevel::Low
                    },
                    DeviceCommand::SetDacFilter { id: 3 }
                ]
            );
            assert_eq!(usb_writes.lock().unwrap().len(), before);
        }
    }

    #[tokio::test]
    async fn queued_same_slot_edit_and_pending_ble_expire_after_mismatched_usb_readback() {
        let ((session, _, _, usb_writes), scenario) = controlled_btr17(false);
        session.connect_mode(ConnectMode::Usb).await.unwrap();
        let profile = HeadphoneProfile {
            gain: Some(GainLevel::Low),
            ..ie_600_profile()
        };
        remember_assignment(&session, "serial:home", &profile.id, 160).await;
        let before = session
            .apply_headphone_profile(profile.clone())
            .await
            .unwrap();
        assert!(before
            .ble_companion
            .as_ref()
            .unwrap()
            .partial_profile
            .is_some());
        let target = PeqTarget::from_state(&before);
        scenario.apply_gate.armed.store(true, Ordering::SeqCst);
        scenario.mismatch.store(true, Ordering::SeqCst);
        let runner = session.clone();
        let apply = tokio::spawn(async move { runner.apply_headphone_profile(profile).await });
        scenario.apply_gate.started.notified().await;
        let runner = session.clone();
        let edit = tokio::spawn(async move {
            runner
                .execute_checked(DeviceCommand::SetMasterGain { gain_db: 6.0 }, Some(target))
                .await
        });
        scenario.apply_gate.resume.notify_one();
        assert!(apply.await.unwrap().is_err());
        assert!(edit.await.unwrap().unwrap_err().contains("profile changed"));
        let after = session.get_state().await;
        assert!(after.ble_companion.unwrap().partial_profile.is_none());
        assert!(
            after.usb_unit.unwrap().profile_revision > before.usb_unit.unwrap().profile_revision
        );
        assert!(usb_writes
            .lock()
            .unwrap()
            .iter()
            .all(|c| !matches!(c, DeviceCommand::SetMasterGain { gain_db } if *gain_db == 6.0)));
    }

    #[tokio::test]
    async fn ble_loss_during_usb_apply_retains_verified_curve_and_pending_settings() {
        let ((session, _, writes, _), scenario) = controlled_btr17(true);
        let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
        let linked = session
            .discover_ble(usb.session_generation, None)
            .await
            .unwrap();
        let profile = HeadphoneProfile {
            gain: Some(GainLevel::High),
            ..ie_600_profile()
        };
        remember_assignment(&session, "serial:home", &profile.id, 162).await;
        scenario.apply_gate.armed.store(true, Ordering::SeqCst);
        let runner = session.clone();
        let apply = tokio::spawn(async move { runner.apply_headphone_profile(profile).await });
        scenario.apply_gate.started.notified().await;
        session
            .handle_ble_companion_lost(LinkLoss::BleNotification(linked.session_generation))
            .await;
        scenario.apply_gate.resume.notify_one();
        let done = apply.await.unwrap().unwrap();
        assert_eq!(
            (done.eq_preset, done.master_gain_db),
            (Some(162), Some(-2.0))
        );
        assert_eq!(done.peq_bands.len(), 10);
        assert!(!done.ble_control_linked);
        assert_eq!(
            done.ble_companion.unwrap().partial_profile.unwrap().gain,
            Some(GainLevel::High)
        );
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn failed_settings_save_preserves_runtime_and_os_preferences() {
        let (session, host, _, _) = btr17_session(None, None, None);
        let before = session.get_settings().await;
        let next = AppSettings {
            auto_switch: false,
            close_to_tray: false,
            autostart: true,
            global_shortcuts_enabled: true,
            ..before.clone()
        };
        host.reject_settings.store(true, Ordering::SeqCst);
        assert!(session
            .update_settings(next)
            .await
            .unwrap_err()
            .contains("read-only"));
        assert_eq!(session.close_to_tray_enabled(), before.close_to_tray);
        assert_eq!(
            session.auto_switch.load(Ordering::Relaxed),
            before.auto_switch
        );
        assert_eq!(host.autostart.load(Ordering::SeqCst), before.autostart);
        assert_eq!(
            host.shortcuts.load(Ordering::SeqCst),
            before.global_shortcuts_enabled
        );
        assert_eq!(session.get_settings().await, before);
    }

    #[tokio::test]
    async fn ble_loss_during_gain_retains_only_the_unsent_filter() {
        let ((session, _, writes, _), scenario) = controlled_btr17(true);
        let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
        let linked = session
            .discover_ble(usb.session_generation, None)
            .await
            .unwrap();
        let profile = HeadphoneProfile {
            gain: Some(GainLevel::Low),
            dac_filter: Some(3),
            ..ie_600_profile()
        };
        remember_assignment(&session, "serial:home", &profile.id, 160).await;
        scenario.gain_gate.armed.store(true, Ordering::SeqCst);
        let runner = session.clone();
        let apply = tokio::spawn(async move { runner.apply_headphone_profile(profile).await });
        scenario.gain_gate.started.notified().await;
        session
            .handle_ble_companion_lost(LinkLoss::BleNotification(linked.session_generation))
            .await;
        scenario.gain_gate.resume.notify_one();
        let _ = apply.await.unwrap();
        let lost = session.get_state().await;
        let pending = lost.ble_companion.unwrap().partial_profile.unwrap();
        assert_eq!((pending.gain, pending.dac_filter), (None, Some(3)));
        assert_eq!(
            *writes.lock().unwrap(),
            [DeviceCommand::SetGain {
                gain: GainLevel::Low
            }]
        );
    }

    #[tokio::test]
    async fn changing_the_usb_slot_dismisses_remaining_profile_settings() {
        let identity = DeviceIdentity::from_serial("fiio-btr17", "home-unit");
        let (session, _, writes, _) = btr17_session(identity, None, None);
        session.connect_mode(ConnectMode::Usb).await.unwrap();
        let profile = HeadphoneProfile {
            id: "phones".into(),
            name: "Phones".into(),
            gain: Some(GainLevel::Low),
            dac_filter: None,
            bands: default_flat_bands(),
            master_gain_db: -2.0,
        };
        remember_assignment(&session, "serial:home-unit", &profile.id, 160).await;
        let applied = session.apply_headphone_profile(profile).await.unwrap();
        assert!(applied.ble_companion.unwrap().partial_profile.is_some());
        // Re-selecting the same slot preserves the pending action.
        session.select_eq_preset_from_tray(160).await.unwrap();
        let linked = session
            .discover_ble(applied.session_generation, None)
            .await
            .unwrap();
        let runner = session.clone();
        let request = tokio::spawn(async move {
            runner
                .complete_profile_settings(PeqTarget::from_state(&linked), "phones")
                .await
        });
        let (generation, prompt) = pending_prompt(&session).await;
        assert!(prompt.action.contains("Phones"));
        session
            .answer_ble_prompt(generation, prompt.token, "ble-one", false)
            .await
            .unwrap();
        assert!(request.await.unwrap().is_err());
        assert!(session
            .get_state()
            .await
            .ble_companion
            .unwrap()
            .partial_profile
            .is_some());
        let switched = session.select_eq_preset_from_tray(161).await.unwrap();
        assert!(switched.ble_companion.unwrap().partial_profile.is_none());
        let returned = session.select_eq_preset_from_tray(160).await.unwrap();
        assert!(session
            .complete_profile_settings(PeqTarget::from_state(&returned), "phones",)
            .await
            .is_err());
        assert!(writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "requires a USB BTR17 advertising BLE without matching serials"]
    async fn hardware_btr17_usb_ble_preview_read_only() {
        let settings = AppSettings {
            auto_switch: false,
            ..Default::default()
        };
        let (watcher, mut events) = DeviceWatcher::start(settings.auto_switch);
        let session = SessionManager::new(
            settings,
            FakeHost::new(vec![]),
            Arc::new(crate::manager::HardwareDeviceConnector),
            watcher,
            Duration::ZERO,
        );
        session.connect_mode(ConnectMode::Usb).await.unwrap();
        let state = tokio::time::timeout(Duration::from_secs(60), async {
            while let Some(event) = events.recv().await {
                session.handle_watch_event(event).await;
                let state = session.get_state().await;
                if state.ble_control_linked {
                    return state;
                }
            }
            panic!("device watcher stopped")
        })
        .await
        .expect("no BLE companion discovered");
        assert_eq!(state.transport, Some(TransportKind::UsbHid));
        assert!(state.ble_control_linked);
        let info = state.ble_companion.unwrap();
        assert!(info.selected.is_some() && !info.verified && !info.write_confirmed);
        assert!(state.battery_percent.is_some() && state.volume.is_some() && state.gain.is_some());
        println!(
            "{} battery {:?}%, volume {:?}, gain {:?}",
            state.model, state.battery_percent, state.volume, state.gain
        );
        session.disconnect_manual().await.unwrap();
    }

    #[tokio::test]
    async fn unverified_companion_never_receives_profile_settings() {
        let usb = DeviceIdentity::from_serial("fiio-btr17", "unit-1");
        for (usb_id, ble_id) in [
            (
                usb.clone(),
                DeviceIdentity::from_serial("fiio-btr17", "unit-2"),
            ),
            (
                usb.clone(),
                DeviceIdentity::from_serial("fiio-btr15", "unit-1"),
            ),
        ] {
            let (session, _, ble_commands, _) = btr17_session(usb_id, ble_id, None);
            session.connect_mode(ConnectMode::Ble).await.unwrap();
            let attached = session.connect_mode(ConnectMode::Usb).await.unwrap();
            assert!(!attached.ble_control_linked);
            session.handle_watch_event(WatchEvent::BleAvailable).await;
            remember_assignment(&session, "serial:unit-1", "phones", 160).await;
            let state = session
                .apply_headphone_profile(HeadphoneProfile {
                    id: "phones".into(),
                    name: "Phones".into(),
                    gain: Some(GainLevel::High),
                    dac_filter: Some(3),
                    bands: default_flat_bands(),
                    master_gain_db: -2.0,
                })
                .await
                .unwrap();
            assert_eq!(state.transport, Some(TransportKind::UsbHid));
            assert!(!state.ble_control_linked);
            assert_eq!(state.master_gain_db, Some(-2.0));
            assert!(ble_commands.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn late_usb_read_after_companion_loss_cannot_reconnect_a_closed_session() {
        let identity = DeviceIdentity::from_serial("fiio-btr17", "unit-1");
        let gate = Arc::new(ReadGate::default());
        let (session, host, _, _) = btr17_session(identity.clone(), identity, Some(gate.clone()));
        let usb = session.connect_mode(ConnectMode::Usb).await.unwrap();
        let state = session
            .upgrade_usb_with_ble_companion(usb.session_generation)
            .await
            .unwrap();
        assert!(state.ble_control_linked);
        gate.armed.store(true, Ordering::SeqCst);
        let reader = Arc::clone(&session);
        let stamp = session.device.lock().await.begin_read();
        let task = tokio::spawn(async move {
            reader
                .handle_ble_companion_lost(LinkLoss::Read(stamp))
                .await
        });
        gate.started.notified().await;
        let closed = session.disconnect_manual().await.unwrap();
        gate.resume.notify_one();
        task.await.unwrap();
        assert!(!closed.connected);
        assert_eq!(session.get_state().await, closed);
        assert_eq!(host.emitted_states.lock().unwrap().last(), Some(&closed));
    }

    #[test]
    fn concurrent_reads_preserve_the_newer_sample_even_when_it_is_unchanged() {
        let mut device = SessionDevice::default();
        device.replace(None, DeviceState::default());
        let first = device.begin_read();
        let second = device.begin_read();
        let mut stale = device.state.clone();
        stale.volume = Some(42);
        assert!(!device.accept_read(second, device.state.clone(), false));
        assert!(!device.accept_read(first, stale, false));
        assert!(!LinkLoss::Read(first).applies_to(&device));
        assert_eq!(device.state.volume, None);
    }

    #[tokio::test]
    async fn late_refresh_preserves_command_and_old_preset_edits_are_rejected() {
        let gate = Arc::new(ReadGate::default());
        let (session, host, _, _) = btr17_session(None, None, Some(gate.clone()));
        let initial = session.connect_mode(ConnectMode::Usb).await.unwrap();
        gate.armed.store(true, Ordering::SeqCst);
        let reader = Arc::clone(&session);
        let task = tokio::spawn(async move { reader.refresh_full().await.unwrap() });
        gate.started.notified().await;
        let state = session
            .execute_command(DeviceCommand::SetEqPreset { id: 161 })
            .await
            .unwrap();
        let target = PeqTarget::from_state(&initial);
        assert!(session
            .execute_checked(DeviceCommand::SaveUsbPeq, Some(target))
            .await
            .is_err());
        gate.resume.notify_one();
        assert_eq!(task.await.unwrap(), state);
        assert_eq!(host.emitted_states.lock().unwrap().last(), Some(&state));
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
                scenario: None,
                identity: DeviceIdentity::from_serial("fiio-btr17", "test-btr17-one"),
                read_gate: None,
                profile_interruption: None,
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
        assert_eq!(
            session.get_state().await.transport,
            Some(TransportKind::Ble)
        );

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
                scenario: None,
                identity: None,
                read_gate: None,
                profile_interruption: None,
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

        let mut oversized = profile.clone();
        let mut extra = oversized.bands[0].clone();
        extra.index = 10;
        extra.gain_db = 3.0;
        oversized.bands.push(extra);
        assert!(session.apply_headphone_profile(oversized).await.is_err());
        assert!(executed.lock().unwrap().is_empty());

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
        .expect(
            "ble_listener must mark state stale without self-aborting or blocking on disconnect()",
        );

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
                    scenario: None,
                    identity: DeviceIdentity::from_serial("fiio-btr17", "test-btr17-one"),
                    read_gate: None,
                    profile_interruption: None,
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
        .expect(
            "BT -> USB switch must not block on in-flight BLE poll or hanging BLE disconnect()",
        );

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
                    scenario: None,
                    identity: DeviceIdentity::from_serial("fiio-btr17", "test-btr17-one"),
                    read_gate: None,
                    profile_interruption: None,
                    kind: TransportKind::UsbHid,
                    caps: caps.clone(),
                    initial: DeviceState {
                        connected: true,
                        driver_id: Some("fiio-btr17".into()),
                        transport: Some(TransportKind::UsbHid),
                        model: "FiiO BTR17".into(),
                        eq_enabled: Some(true),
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
                    scenario: None,
                    identity: DeviceIdentity::from_serial("fiio-btr17", "test-btr17-one"),
                    read_gate: None,
                    profile_interruption: None,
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

        // 3. Hybrid writes route DAC controls through BLE and UAC PEQ through USB.
        session
            .execute_command(DeviceCommand::SetDacFilter { id: 3 })
            .await
            .unwrap();
        session
            .execute_command(DeviceCommand::SetEqPreset { id: 160 })
            .await
            .unwrap();
        assert!(session
            .execute_command(DeviceCommand::SaveUsbPeq)
            .await
            .is_err());

        let profile = HeadphoneProfile {
            id: "hd600".into(),
            name: "HD600".into(),
            master_gain_db: -1.5,
            bands: default_flat_bands(),
            gain: Some(GainLevel::High),
            dac_filter: Some(2),
        };
        remember_assignment(&session, "serial:test-btr17-one", &profile.id, 160).await;
        session.apply_headphone_profile(profile).await.unwrap();

        {
            let ble_cmds = ble_exec.lock().unwrap();
            let usb_cmds = usb_exec.lock().unwrap();
            assert!(ble_cmds
                .iter()
                .any(|c| matches!(c, DeviceCommand::SetDacFilter { id: 3 })));
            assert!(ble_cmds.iter().any(|c| matches!(
                c,
                DeviceCommand::SetGain {
                    gain: GainLevel::High
                }
            )));
            assert!(ble_cmds
                .iter()
                .any(|c| matches!(c, DeviceCommand::SetDacFilter { id: 2 })));
            assert!(usb_cmds
                .iter()
                .any(|c| matches!(c, DeviceCommand::SetEqPreset { id: 160 })));
            assert!(!usb_cmds
                .iter()
                .any(|c| matches!(c, DeviceCommand::SaveUsbPeq)));
            assert!(usb_cmds
                .iter()
                .any(|c| matches!(c, DeviceCommand::ApplyPeqBands { .. })));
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
