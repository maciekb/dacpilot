use std::sync::{Arc, Mutex};

use dacpilot_protocol::{
    DeviceCapabilities, DeviceCommand, DeviceState, DriverRegistry, GainLevel, HeadphoneProfile,
    TransportKind,
};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::session::{ConnectMode, SessionManager};
use crate::settings::AppSettings;

pub const TRAY_ID: &str = "dacpilot-tray";

/// Typed menu actions replacing stringly-typed menu IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    Quit,
    Refresh,
    Connect(ConnectMode),
    Disconnect,
    VolumeStep(i16),
    SetGain(GainLevel),
    EqOff,
    SelectEqPreset(u8),
    ApplyProfile(String),
    SetDacFilter(u8),
    ToggleAutoSwitch,
    ToggleCloseToTray,
    ToggleAutostart,
}

impl TrayAction {
    pub fn menu_id(&self) -> String {
        match self {
            Self::Show => "show".into(),
            Self::Quit => "quit".into(),
            Self::Refresh => "refresh".into(),
            Self::Connect(ConnectMode::Auto) => "connect:auto".into(),
            Self::Connect(ConnectMode::Ble) => "connect:ble".into(),
            Self::Connect(ConnectMode::Usb) => "connect:usb".into(),
            Self::Disconnect => "disconnect".into(),
            Self::VolumeStep(delta) if *delta >= 0 => "vol:up".into(),
            Self::VolumeStep(_) => "vol:down".into(),
            Self::SetGain(GainLevel::Low) => "gain:low".into(),
            Self::SetGain(GainLevel::High) => "gain:high".into(),
            Self::EqOff => "eq:off".into(),
            Self::SelectEqPreset(id) => format!("eq:preset:{id}"),
            Self::ApplyProfile(id) => format!("profile:{id}"),
            Self::SetDacFilter(id) => format!("filter:{id}"),
            Self::ToggleAutoSwitch => "toggle:auto_switch".into(),
            Self::ToggleCloseToTray => "toggle:close_to_tray".into(),
            Self::ToggleAutostart => "toggle:autostart".into(),
        }
    }

    pub fn from_menu_id(id: &str) -> Option<Self> {
        match id {
            "show" => Some(Self::Show),
            "quit" => Some(Self::Quit),
            "refresh" => Some(Self::Refresh),
            "connect:auto" => Some(Self::Connect(ConnectMode::Auto)),
            "connect:ble" => Some(Self::Connect(ConnectMode::Ble)),
            "connect:usb" => Some(Self::Connect(ConnectMode::Usb)),
            "disconnect" => Some(Self::Disconnect),
            "vol:up" => Some(Self::VolumeStep(5)),
            "vol:down" => Some(Self::VolumeStep(-5)),
            "gain:low" => Some(Self::SetGain(GainLevel::Low)),
            "gain:high" => Some(Self::SetGain(GainLevel::High)),
            "eq:off" => Some(Self::EqOff),
            "toggle:auto_switch" => Some(Self::ToggleAutoSwitch),
            "toggle:close_to_tray" => Some(Self::ToggleCloseToTray),
            "toggle:autostart" => Some(Self::ToggleAutostart),
            _ => {
                if let Some(s) = id.strip_prefix("eq:preset:") {
                    s.parse::<u8>().ok().map(Self::SelectEqPreset)
                } else if let Some(id) = id.strip_prefix("profile:") {
                    Some(Self::ApplyProfile(id.into()))
                } else if let Some(s) = id.strip_prefix("filter:") {
                    s.parse::<u8>().ok().map(Self::SetDacFilter)
                } else {
                    None
                }
            }
        }
    }
}

type ProfileItems = Arc<[(String, String)]>;

/// Structural key that determines when the native tray menu needs a full rebuild.
/// Routine telemetry updates keep the same key and mutate existing items in-place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLayoutKey {
    pub connected: bool,
    pub is_usb: bool,
    pub driver_id: Option<String>,
    pub has_volume: bool,
    pub has_gain: bool,
    pub has_dac_filter: bool,
    pub has_eq: bool,
    pub has_peq: bool,
    pub profiles: ProfileItems,
    pub peq_switch_on_device: bool,
}

impl TrayLayoutKey {
    pub fn from_state(state: &DeviceState, profiles: ProfileItems) -> Self {
        if !state.connected {
            return Self {
                connected: false,
                is_usb: false,
                driver_id: None,
                has_volume: false,
                has_gain: false,
                has_dac_filter: false,
                has_eq: false,
                has_peq: false,
                profiles: Arc::default(),
                peq_switch_on_device: false,
            };
        }
        let is_usb = state.transport == Some(TransportKind::UsbHid);
        let caps = state.capabilities.clone().unwrap_or_else(|| {
            if is_usb {
                DeviceCapabilities::btr17_usb()
            } else {
                DeviceCapabilities::btr17_ble()
            }
        });
        Self {
            connected: true,
            is_usb,
            driver_id: state.driver_id.clone(),
            has_volume: caps.has_volume,
            has_gain: caps.has_gain,
            has_dac_filter: caps.has_dac_filter,
            has_eq: caps.has_peq || caps.has_eq_switch,
            has_peq: caps.has_peq,
            profiles: if caps.has_peq {
                profiles
            } else {
                Arc::default()
            },
            peq_switch_on_device: caps.peq_switch_on_device,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqMenuGroup {
    UsbOff,
    Custom,
    BuiltIn,
    UsbBypass,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayPresetItem {
    pub id: u8,
    pub label: String,
    pub checked: bool,
    pub group: EqMenuGroup,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayFilterItem {
    pub id: u8,
    pub label: String,
    pub checked: bool,
}

/// Pure, platform-independent projection of the system tray menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayModel {
    pub layout: TrayLayoutKey,
    pub title: String,
    pub tooltip: String,
    pub status_text: String,
    pub volume_text: Option<String>,
    pub gain_low_checked: Option<bool>,
    pub gain_high_checked: Option<bool>,
    pub eq_off_checked: Option<bool>,
    pub eq_presets: Vec<TrayPresetItem>,
    pub dac_filters: Vec<TrayFilterItem>,
    pub pref_auto_switch: bool,
    pub pref_close_to_tray: bool,
    pub pref_autostart: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayPatch {
    Title(String),
    Tooltip(String),
    StatusText(String),
    VolumeText(String),
    GainLow(bool),
    GainHigh(bool),
    EqOff(bool),
    EqPreset(u8, bool),
    DacFilter(u8, bool),
    PrefAutoSwitch(bool),
    PrefCloseToTray(bool),
    PrefAutostart(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayUpdate {
    Rebuild(TrayModel),
    Patch(Vec<TrayPatch>),
}

impl TrayModel {
    pub fn from_state(state: &DeviceState, settings: &AppSettings, profiles: ProfileItems) -> Self {
        let layout = TrayLayoutKey::from_state(state, profiles);
        let driver = DriverRegistry::global().resolve_or_default(state.driver_id.as_deref());

        let status_text = if state.connected {
            state.tray_tooltip()
        } else if state.stale && !state.model.is_empty() {
            format!("{} · Disconnected (reconnecting…)", state.model)
        } else {
            "No DAC connected".into()
        };

        let volume_text = layout.has_volume.then(|| match state.volume {
            Some(vol) => {
                let max_v = state.volume_steps.map(|s| s.max_volume()).unwrap_or(60);
                format!("Volume: {vol} / {max_v}")
            }
            None => "Volume: —".into(),
        });

        let gain_low_checked = layout.has_gain.then(|| state.gain == Some(GainLevel::Low));
        let gain_high_checked = layout.has_gain.then(|| state.gain == Some(GainLevel::High));

        let mut eq_off_checked = None;
        let mut eq_presets = Vec::new();
        if layout.has_eq {
            if layout.is_usb && !layout.peq_switch_on_device {
                eq_presets.push(TrayPresetItem {
                    id: 0,
                    label: "OFF".into(),
                    checked: state.eq_preset == Some(0),
                    group: EqMenuGroup::UsbOff,
                });
                for preset in driver.eq_presets().iter().filter(|p| p.custom) {
                    eq_presets.push(TrayPresetItem {
                        id: preset.id,
                        label: preset.label.into(),
                        checked: state.eq_preset == Some(preset.id),
                        group: EqMenuGroup::Custom,
                    });
                }
                eq_presets.push(TrayPresetItem {
                    id: 240,
                    label: "Bypass".into(),
                    checked: state.eq_preset == Some(240),
                    group: EqMenuGroup::UsbBypass,
                });
            } else {
                eq_off_checked = Some(state.eq_enabled == Some(false));
                for preset in driver.eq_presets().iter().filter(|p| p.custom) {
                    eq_presets.push(TrayPresetItem {
                        id: preset.id,
                        label: preset.label.into(),
                        checked: (layout.peq_switch_on_device || state.eq_enabled != Some(false))
                            && state.eq_preset == Some(preset.id),
                        group: EqMenuGroup::Custom,
                    });
                }
                for preset in driver.eq_presets().iter().filter(|p| !p.custom) {
                    eq_presets.push(TrayPresetItem {
                        id: preset.id,
                        label: preset.label.into(),
                        checked: (layout.peq_switch_on_device || state.eq_enabled != Some(false))
                            && state.eq_preset == Some(preset.id),
                        group: EqMenuGroup::BuiltIn,
                    });
                }
            }
        }

        let dac_filters = if layout.has_dac_filter {
            driver
                .dac_filters()
                .iter()
                .map(|f| TrayFilterItem {
                    id: f.id,
                    label: format!("{}: {}", f.id, f.name),
                    checked: state.dac_filter == Some(f.id),
                })
                .collect()
        } else {
            Vec::new()
        };

        Self {
            layout,
            title: state.tray_title(),
            tooltip: state.tray_tooltip(),
            status_text,
            volume_text,
            gain_low_checked,
            gain_high_checked,
            eq_off_checked,
            eq_presets,
            dac_filters,
            pref_auto_switch: settings.auto_switch,
            pref_close_to_tray: settings.close_to_tray,
            pref_autostart: settings.autostart,
        }
    }

    /// Compute the minimal transition from `self` to `next`.
    /// Only returns `Rebuild` when `TrayLayoutKey` changes; routine telemetry ticks yield `Patch`.
    pub fn diff(&self, next: &Self) -> TrayUpdate {
        if self.layout != next.layout {
            return TrayUpdate::Rebuild(next.clone());
        }
        let mut patches = Vec::new();
        if self.title != next.title {
            patches.push(TrayPatch::Title(next.title.clone()));
        }
        if self.tooltip != next.tooltip {
            patches.push(TrayPatch::Tooltip(next.tooltip.clone()));
        }
        if self.status_text != next.status_text {
            patches.push(TrayPatch::StatusText(next.status_text.clone()));
        }
        if let (Some(prev_v), Some(next_v)) = (&self.volume_text, &next.volume_text) {
            if prev_v != next_v {
                patches.push(TrayPatch::VolumeText(next_v.clone()));
            }
        }
        if let (Some(p), Some(n)) = (self.gain_low_checked, next.gain_low_checked) {
            if p != n {
                patches.push(TrayPatch::GainLow(n));
            }
        }
        if let (Some(p), Some(n)) = (self.gain_high_checked, next.gain_high_checked) {
            if p != n {
                patches.push(TrayPatch::GainHigh(n));
            }
        }
        if let (Some(p), Some(n)) = (self.eq_off_checked, next.eq_off_checked) {
            if p != n {
                patches.push(TrayPatch::EqOff(n));
            }
        }
        for (prev, cur) in self.eq_presets.iter().zip(next.eq_presets.iter()) {
            if prev.checked != cur.checked {
                patches.push(TrayPatch::EqPreset(cur.id, cur.checked));
            }
        }
        for (prev, cur) in self.dac_filters.iter().zip(next.dac_filters.iter()) {
            if prev.checked != cur.checked {
                patches.push(TrayPatch::DacFilter(cur.id, cur.checked));
            }
        }
        if self.pref_auto_switch != next.pref_auto_switch {
            patches.push(TrayPatch::PrefAutoSwitch(next.pref_auto_switch));
        }
        if self.pref_close_to_tray != next.pref_close_to_tray {
            patches.push(TrayPatch::PrefCloseToTray(next.pref_close_to_tray));
        }
        if self.pref_autostart != next.pref_autostart {
            patches.push(TrayPatch::PrefAutostart(next.pref_autostart));
        }
        TrayUpdate::Patch(patches)
    }
}

// ============================================================================
// Thin Wry Adapter (holds native handles, no process-global OnceLock)
// ============================================================================

struct TrayHandles {
    model: TrayModel,
    status_item: MenuItem<Wry>,
    vol_info_item: Option<MenuItem<Wry>>,
    gain_low: Option<CheckMenuItem<Wry>>,
    gain_high: Option<CheckMenuItem<Wry>>,
    eq_off: Option<CheckMenuItem<Wry>>,
    eq_presets: Vec<(u8, CheckMenuItem<Wry>)>,
    dac_filters: Vec<(u8, CheckMenuItem<Wry>)>,
    pref_auto_switch: CheckMenuItem<Wry>,
    pref_close_to_tray: CheckMenuItem<Wry>,
    pref_autostart: CheckMenuItem<Wry>,
}

/// Owns the native Tauri `Wry` tray handles and applies `TrayModel` diffs cleanly.
#[derive(Default)]
pub struct TrayController {
    cache: Mutex<TrayCache>,
}

#[derive(Default)]
struct TrayCache {
    profiles: ProfileItems,
    handles: Option<TrayHandles>,
}

impl TrayController {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn setup(&self, app: &AppHandle, session: Arc<SessionManager>) -> tauri::Result<()> {
        let initial_state = DeviceState::default();
        let initial_settings = session.settings_snapshot_blocking();
        let model = TrayModel::from_state(&initial_state, &initial_settings, Arc::default());
        let (menu, handles) = build_wry_menu(app, model)?;

        let session_for_menu = Arc::clone(&session);
        let mut builder = TrayIconBuilder::with_id(TRAY_ID)
            .menu(&menu)
            .tooltip(&handles.model.tooltip)
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
                | TrayIconEvent::Click {
                    button: MouseButton::Middle,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    show_main_window(tray.app_handle());
                }
            })
            .on_menu_event(move |app, event| {
                let Some(action) = TrayAction::from_menu_id(event.id.as_ref()) else {
                    return;
                };
                let app_handle = app.clone();
                let state = Arc::clone(&session_for_menu);

                match action {
                    TrayAction::Show => {
                        show_main_window(&app_handle);
                        tauri::async_runtime::spawn(async move {
                            let _ = state.refresh_full().await;
                        });
                    }
                    TrayAction::Quit => app_handle.exit(0),
                    other => {
                        tauri::async_runtime::spawn(async move {
                            dispatch_tray_action(&state, other).await;
                        });
                    }
                }
            });

        if let Some(icon) = app.default_window_icon() {
            builder = builder.icon(icon.clone());
        }

        let _ = builder.build(app)?;
        if let Ok(mut cache) = self.cache.lock() {
            cache.handles = Some(handles);
        }
        Ok(())
    }

    pub fn set_profiles(&self, app: &AppHandle, profiles: &[HeadphoneProfile]) {
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        let items: ProfileItems = profiles
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        if cache.profiles == items {
            return;
        }
        cache.profiles = items.clone();
        if let Some(handles) = &cache.handles {
            if handles.model.layout.has_peq {
                let mut next_model = handles.model.clone();
                next_model.layout.profiles = items;
                Self::apply_model(app, &mut cache.handles, next_model);
            }
        }
    }

    pub fn sync(&self, app: &AppHandle, state: &DeviceState, settings: &AppSettings) {
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        let next_model = TrayModel::from_state(state, settings, cache.profiles.clone());
        Self::apply_model(app, &mut cache.handles, next_model);
    }

    fn apply_model(app: &AppHandle, guard: &mut Option<TrayHandles>, next_model: TrayModel) {
        let Some(tray) = app.tray_by_id(TRAY_ID) else {
            return;
        };
        let update = match guard.as_ref() {
            Some(existing) => existing.model.diff(&next_model),
            None => TrayUpdate::Rebuild(next_model.clone()),
        };

        match update {
            TrayUpdate::Rebuild(model) => {
                if let Ok((menu, handles)) = build_wry_menu(app, model) {
                    let title = &handles.model.title;
                    let _ = tray.set_title(if title.is_empty() { None } else { Some(title) });
                    let _ = tray.set_tooltip(Some(&handles.model.tooltip));
                    let _ = tray.set_menu(Some(menu));
                    *guard = Some(handles);
                }
            }
            TrayUpdate::Patch(patches) => {
                if let Some(handles) = guard.as_mut() {
                    for patch in patches {
                        match patch {
                            TrayPatch::Title(t) => {
                                let _ = tray.set_title(if t.is_empty() { None } else { Some(&t) });
                            }
                            TrayPatch::Tooltip(tip) => {
                                let _ = tray.set_tooltip(Some(&tip));
                            }
                            TrayPatch::StatusText(text) => {
                                let _ = handles.status_item.set_text(&text);
                            }
                            TrayPatch::VolumeText(text) => {
                                if let Some(ref item) = handles.vol_info_item {
                                    let _ = item.set_text(&text);
                                }
                            }
                            TrayPatch::GainLow(checked) => {
                                if let Some(ref item) = handles.gain_low {
                                    let _ = item.set_checked(checked);
                                }
                            }
                            TrayPatch::GainHigh(checked) => {
                                if let Some(ref item) = handles.gain_high {
                                    let _ = item.set_checked(checked);
                                }
                            }
                            TrayPatch::EqOff(checked) => {
                                if let Some(ref item) = handles.eq_off {
                                    let _ = item.set_checked(checked);
                                }
                            }
                            TrayPatch::EqPreset(id, checked) => {
                                if let Some((_, item)) =
                                    handles.eq_presets.iter().find(|(pid, _)| *pid == id)
                                {
                                    let _ = item.set_checked(checked);
                                }
                            }
                            TrayPatch::DacFilter(id, checked) => {
                                if let Some((_, item)) =
                                    handles.dac_filters.iter().find(|(fid, _)| *fid == id)
                                {
                                    let _ = item.set_checked(checked);
                                }
                            }
                            TrayPatch::PrefAutoSwitch(checked) => {
                                let _ = handles.pref_auto_switch.set_checked(checked);
                            }
                            TrayPatch::PrefCloseToTray(checked) => {
                                let _ = handles.pref_close_to_tray.set_checked(checked);
                            }
                            TrayPatch::PrefAutostart(checked) => {
                                let _ = handles.pref_autostart.set_checked(checked);
                            }
                        }
                    }
                    handles.model = next_model;
                }
            }
        }
    }
}

fn build_wry_menu(app: &AppHandle, model: TrayModel) -> tauri::Result<(Menu<Wry>, TrayHandles)> {
    let menu = Menu::new(app)?;
    let status_item = MenuItem::with_id(app, "status", &model.status_text, false, None::<&str>)?;
    menu.append(&status_item)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;

    let mut vol_info_item = None;
    let mut gain_low = None;
    let mut gain_high = None;
    let mut eq_off = None;
    let mut eq_presets = Vec::new();
    let mut dac_filters = Vec::new();

    if model.layout.connected {
        let refresh_item = MenuItem::with_id(
            app,
            TrayAction::Refresh.menu_id(),
            "Refresh Telemetry",
            true,
            None::<&str>,
        )?;
        menu.append(&refresh_item)?;

        if let Some(ref vol_text) = model.volume_text {
            let vol_label = MenuItem::with_id(app, "vol:info", vol_text, false, None::<&str>)?;
            let vol_up = MenuItem::with_id(
                app,
                TrayAction::VolumeStep(5).menu_id(),
                "Volume +5",
                true,
                None::<&str>,
            )?;
            let vol_down = MenuItem::with_id(
                app,
                TrayAction::VolumeStep(-5).menu_id(),
                "Volume -5",
                true,
                None::<&str>,
            )?;
            menu.append(&PredefinedMenuItem::separator(app)?)?;
            menu.append(&vol_label)?;
            menu.append(&vol_up)?;
            menu.append(&vol_down)?;
            vol_info_item = Some(vol_label);
        }

        if model.layout.has_gain || model.layout.has_eq || model.layout.has_dac_filter {
            menu.append(&PredefinedMenuItem::separator(app)?)?;
        }

        if let (Some(low_checked), Some(high_checked)) =
            (model.gain_low_checked, model.gain_high_checked)
        {
            let gain_menu = Submenu::new(app, "Gain", true)?;
            let low = CheckMenuItem::with_id(
                app,
                TrayAction::SetGain(GainLevel::Low).menu_id(),
                "Low Gain",
                true,
                low_checked,
                None::<&str>,
            )?;
            let high = CheckMenuItem::with_id(
                app,
                TrayAction::SetGain(GainLevel::High).menu_id(),
                "High Gain",
                true,
                high_checked,
                None::<&str>,
            )?;
            gain_menu.append(&low)?;
            gain_menu.append(&high)?;
            menu.append(&gain_menu)?;
            gain_low = Some(low);
            gain_high = Some(high);
        }

        if model.layout.has_eq {
            let submenu_title = if model.layout.is_usb {
                "USB PEQ Preset"
            } else {
                "EQ Preset"
            };
            let eq_menu = Submenu::new(app, submenu_title, true)?;

            if let Some(off_checked) = model.eq_off_checked {
                let off_item = CheckMenuItem::with_id(
                    app,
                    TrayAction::EqOff.menu_id(),
                    if model.layout.peq_switch_on_device {
                        "EQ OFF (device switch)"
                    } else {
                        "OFF"
                    },
                    !model.layout.peq_switch_on_device,
                    off_checked,
                    None::<&str>,
                )?;
                eq_menu.append(&off_item)?;
                eq_menu.append(&PredefinedMenuItem::separator(app)?)?;
                eq_off = Some(off_item);
            }

            let mut prev_group: Option<EqMenuGroup> = None;
            for preset in &model.eq_presets {
                if let Some(pg) = prev_group {
                    if pg != preset.group {
                        eq_menu.append(&PredefinedMenuItem::separator(app)?)?;
                    }
                }
                let item = CheckMenuItem::with_id(
                    app,
                    TrayAction::SelectEqPreset(preset.id).menu_id(),
                    &preset.label,
                    true,
                    preset.checked,
                    None::<&str>,
                )?;
                eq_menu.append(&item)?;
                eq_presets.push((preset.id, item));
                prev_group = Some(preset.group);
            }
            menu.append(&eq_menu)?;
        }

        if !model.layout.profiles.is_empty() {
            let submenu = Submenu::new(app, "Headphone Profiles", true)?;
            for (id, name) in model.layout.profiles.iter() {
                let item = MenuItem::with_id(
                    app,
                    TrayAction::ApplyProfile(id.clone()).menu_id(),
                    name,
                    true,
                    None::<&str>,
                )?;
                submenu.append(&item)?;
            }
            menu.append(&submenu)?;
        }

        if !model.dac_filters.is_empty() {
            let filter_menu = Submenu::new(app, "DAC Filter (ESS)", true)?;
            for f in &model.dac_filters {
                let item = CheckMenuItem::with_id(
                    app,
                    TrayAction::SetDacFilter(f.id).menu_id(),
                    &f.label,
                    true,
                    f.checked,
                    None::<&str>,
                )?;
                filter_menu.append(&item)?;
                dac_filters.push((f.id, item));
            }
            menu.append(&filter_menu)?;
        }

        menu.append(&PredefinedMenuItem::separator(app)?)?;
        let disconnect_item = MenuItem::with_id(
            app,
            TrayAction::Disconnect.menu_id(),
            "Disconnect",
            true,
            None::<&str>,
        )?;
        menu.append(&disconnect_item)?;
    } else {
        let auto_connect = MenuItem::with_id(
            app,
            TrayAction::Connect(ConnectMode::Auto).menu_id(),
            "Auto Connect (USB / BLE)",
            true,
            None::<&str>,
        )?;
        let ble_connect = MenuItem::with_id(
            app,
            TrayAction::Connect(ConnectMode::Ble).menu_id(),
            "Connect Bluetooth (BLE)",
            true,
            None::<&str>,
        )?;
        let usb_connect = MenuItem::with_id(
            app,
            TrayAction::Connect(ConnectMode::Usb).menu_id(),
            "Connect USB HID",
            true,
            None::<&str>,
        )?;
        menu.append(&auto_connect)?;
        menu.append(&ble_connect)?;
        menu.append(&usb_connect)?;
    }

    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let show_item = MenuItem::with_id(
        app,
        TrayAction::Show.menu_id(),
        "Open DacPilot",
        true,
        None::<&str>,
    )?;
    menu.append(&show_item)?;

    let prefs_menu = Submenu::new(app, "Preferences", true)?;
    let pref_auto_switch = CheckMenuItem::with_id(
        app,
        TrayAction::ToggleAutoSwitch.menu_id(),
        "Auto-Switch BT ↔ USB",
        true,
        model.pref_auto_switch,
        None::<&str>,
    )?;
    let pref_close_to_tray = CheckMenuItem::with_id(
        app,
        TrayAction::ToggleCloseToTray.menu_id(),
        "Close Window to Tray",
        true,
        model.pref_close_to_tray,
        None::<&str>,
    )?;
    let pref_autostart = CheckMenuItem::with_id(
        app,
        TrayAction::ToggleAutostart.menu_id(),
        "Launch at Login",
        true,
        model.pref_autostart,
        None::<&str>,
    )?;
    prefs_menu.append(&pref_auto_switch)?;
    prefs_menu.append(&pref_close_to_tray)?;
    prefs_menu.append(&pref_autostart)?;
    menu.append(&prefs_menu)?;

    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let quit_item = MenuItem::with_id(
        app,
        TrayAction::Quit.menu_id(),
        "Quit DacPilot",
        true,
        None::<&str>,
    )?;
    menu.append(&quit_item)?;

    let handles = TrayHandles {
        model,
        status_item,
        vol_info_item,
        gain_low,
        gain_high,
        eq_off,
        eq_presets,
        dac_filters,
        pref_auto_switch,
        pref_close_to_tray,
        pref_autostart,
    };

    Ok((menu, handles))
}

pub(crate) fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    } else {
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Some(config) = handle
                .config()
                .app
                .windows
                .iter()
                .find(|config| config.label == "main")
            {
                if let Ok(window) = tauri::WebviewWindowBuilder::from_config(&handle, config)
                    .and_then(|builder| builder.build())
                {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        });
    }
}

pub(crate) async fn dispatch_tray_action(session: &Arc<SessionManager>, action: TrayAction) {
    match action {
        TrayAction::Refresh => {
            let _ = session.refresh_full().await;
        }
        TrayAction::Connect(mode) => {
            let _ = session.connect_mode(mode).await;
        }
        TrayAction::Disconnect => {
            let _ = session.disconnect_manual().await;
        }
        TrayAction::VolumeStep(delta) => {
            let _ = session.step_volume(delta).await;
        }
        TrayAction::SetGain(gain) => {
            let _ = session
                .execute_command(DeviceCommand::SetGain { gain })
                .await;
        }
        TrayAction::EqOff => {
            let _ = session
                .execute_command(DeviceCommand::SetEqEnabled { enabled: false })
                .await;
        }
        TrayAction::SelectEqPreset(id) => {
            let _ = session.select_eq_preset_from_tray(id).await;
        }
        TrayAction::SetDacFilter(id) => {
            let _ = session
                .execute_command(DeviceCommand::SetDacFilter { id })
                .await;
        }
        TrayAction::ApplyProfile(id) => session.request_native_profile(Some(&id)).await,
        TrayAction::ToggleAutoSwitch => {
            let mut next = session.get_settings().await;
            next.auto_switch = !next.auto_switch;
            let _ = session.update_settings(next).await;
        }
        TrayAction::ToggleCloseToTray => {
            let mut next = session.get_settings().await;
            next.close_to_tray = !next.close_to_tray;
            let _ = session.update_settings(next).await;
        }
        TrayAction::ToggleAutostart => {
            let mut next = session.get_settings().await;
            next.autostart = !next.autostart;
            let _ = session.update_settings(next).await;
        }
        TrayAction::Show | TrayAction::Quit => {}
    }
}

#[cfg(test)]
mod tests {
    use dacpilot_protocol::{BluetoothCodec, VolumeSteps};

    use super::*;

    fn ble_btr17_state() -> DeviceState {
        DeviceState {
            connected: true,
            driver_id: Some("fiio-btr17".into()),
            capabilities: Some(DeviceCapabilities::btr17_ble()),
            transport: Some(TransportKind::Ble),
            model: "FiiO BTR17".into(),
            active_codec: Some(BluetoothCodec::Ldac),
            battery_percent: Some(80),
            volume: Some(40),
            volume_steps: Some(VolumeSteps::Steps60),
            gain: Some(GainLevel::Low),
            dac_filter: Some(2),
            eq_enabled: Some(true),
            eq_preset: Some(160),
            ..Default::default()
        }
    }

    #[test]
    fn telemetry_tick_emits_in_place_patches_without_rebuilding_menu() {
        let settings = AppSettings::default();
        let st1 = ble_btr17_state();
        let m1 = TrayModel::from_state(&st1, &settings, Arc::default());

        let mut st2 = st1.clone();
        st2.volume = Some(45);
        st2.battery_percent = Some(79);
        st2.gain = Some(GainLevel::High);
        let m2 = TrayModel::from_state(&st2, &settings, Arc::default());

        match m1.diff(&m2) {
            TrayUpdate::Patch(patches) => {
                assert!(patches.contains(&TrayPatch::VolumeText("Volume: 45 / 60".into())));
                assert!(patches.contains(&TrayPatch::GainLow(false)));
                assert!(patches.contains(&TrayPatch::GainHigh(true)));
                assert!(patches.iter().any(|p| matches!(p, TrayPatch::Title(_))));
            }
            TrayUpdate::Rebuild(_) => {
                panic!(
                    "routine telemetry tick must patch in-place so open macOS menus stay focused"
                )
            }
        }
    }

    #[test]
    fn transport_or_driver_change_triggers_rebuild_and_hides_unsupported_sections() {
        let settings = AppSettings::default();
        let ble = TrayModel::from_state(&ble_btr17_state(), &settings, Arc::default());

        let usb_btr17 = DeviceState {
            connected: true,
            driver_id: Some("fiio-btr17".into()),
            capabilities: Some(DeviceCapabilities::btr17_usb()),
            transport: Some(TransportKind::UsbHid),
            model: "FiiO BTR17".into(),
            eq_preset: Some(0),
            eq_enabled: Some(false),
            ..Default::default()
        };
        let usb_model = TrayModel::from_state(&usb_btr17, &settings, Arc::default());

        assert!(matches!(ble.diff(&usb_model), TrayUpdate::Rebuild(_)));
        assert!(usb_model.gain_low_checked.is_none());
        assert!(usb_model.dac_filters.is_empty());
        assert!(usb_model.volume_text.is_none());
        assert_eq!(usb_model.eq_off_checked, Some(true));
        let jazz = usb_model.eq_presets.iter().find(|p| p.id == 0).unwrap();
        assert_eq!(jazz.label, "Jazz");
        assert!(jazz.checked);
        assert!(usb_model.eq_presets.iter().any(|p| p.label == "Rock"));
        let rock = DeviceState {
            eq_enabled: Some(true),
            eq_preset: Some(2),
            ..usb_btr17.clone()
        };
        let TrayUpdate::Patch(changes) =
            usb_model.diff(&TrayModel::from_state(&rock, &settings, Arc::default()))
        else {
            panic!("a preset change must preserve the open menu");
        };
        assert!(changes.contains(&TrayPatch::EqOff(false)));
        assert!(changes.contains(&TrayPatch::EqPreset(0, false)));
        assert!(changes.contains(&TrayPatch::EqPreset(2, true)));

        // Switching to KA17 USB dongle rebuilds with gain + filters + volume enabled
        let ka17 = DeviceState {
            connected: true,
            driver_id: Some("fiio-ka17".into()),
            capabilities: Some(DeviceCapabilities::usb_dongle_full(10, true)),
            transport: Some(TransportKind::UsbHid),
            model: "FiiO KA17".into(),
            volume: Some(30),
            gain: Some(GainLevel::High),
            dac_filter: Some(1),
            eq_preset: Some(160),
            ..Default::default()
        };
        let ka17_model = TrayModel::from_state(&ka17, &settings, Arc::default());
        assert!(matches!(
            usb_model.diff(&ka17_model),
            TrayUpdate::Rebuild(_)
        ));
        assert_eq!(ka17_model.gain_high_checked, Some(true));
        assert!(!ka17_model.dac_filters.is_empty());
        assert_eq!(ka17_model.volume_text.as_deref(), Some("Volume: 30 / 60"));
    }

    #[test]
    fn tray_profiles_follow_library_changes_and_remain_stable_on_telemetry() {
        let settings = AppSettings::default();
        let state = ble_btr17_state();
        let items: Arc<[(String, String)]> = Arc::from([("ie".into(), "IE 600".into())]);
        let model = TrayModel::from_state(&state, &settings, items.clone());
        assert_eq!(&*model.layout.profiles, &[("ie".into(), "IE 600".into())]);
        let updated = DeviceState {
            battery_percent: Some(51),
            ..state.clone()
        };
        assert!(matches!(
            model.diff(&TrayModel::from_state(&updated, &settings, items.clone())),
            TrayUpdate::Patch(_)
        ));
        assert!(matches!(
            model.diff(&TrayModel::from_state(&updated, &settings, Arc::default())),
            TrayUpdate::Rebuild(_)
        ));
        assert!(
            TrayModel::from_state(&DeviceState::default(), &settings, items)
                .layout
                .profiles
                .is_empty()
        );
    }

    #[test]
    fn tray_action_menu_ids_roundtrip_exhaustively() {
        let actions = [
            TrayAction::Show,
            TrayAction::Quit,
            TrayAction::Refresh,
            TrayAction::Connect(ConnectMode::Auto),
            TrayAction::Connect(ConnectMode::Ble),
            TrayAction::Connect(ConnectMode::Usb),
            TrayAction::Disconnect,
            TrayAction::VolumeStep(5),
            TrayAction::VolumeStep(-5),
            TrayAction::SetGain(GainLevel::Low),
            TrayAction::SetGain(GainLevel::High),
            TrayAction::EqOff,
            TrayAction::SelectEqPreset(160),
            TrayAction::SetDacFilter(3),
            TrayAction::ApplyProfile("ie:600".into()),
            TrayAction::ToggleAutoSwitch,
            TrayAction::ToggleCloseToTray,
            TrayAction::ToggleAutostart,
        ];
        for action in actions {
            let id = action.menu_id();
            assert_eq!(TrayAction::from_menu_id(&id), Some(action));
        }
        assert_eq!(TrayAction::from_menu_id("unknown:id"), None);
    }
}
