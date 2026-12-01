use std::sync::{Arc, Mutex, OnceLock};

use dacpilot_protocol::{
    DeviceCapabilities, DeviceState, GainLevel, TransportKind, BTR17_DAC_FILTERS, BTR17_EQ_PRESETS,
};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::manager::AppState;
use crate::settings::AppSettings;

pub const TRAY_ID: &str = "dacpilot-tray";

/// Structural key that determines when the native tray menu needs a rebuild.
/// Routine telemetry updates keep the same key and mutate existing items in-place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrayLayoutKey {
    connected: bool,
    is_usb: bool,
    has_volume: bool,
    has_gain: bool,
    has_dac_filter: bool,
    has_eq: bool,
}

impl TrayLayoutKey {
    fn from_state(state: &DeviceState) -> Self {
        if !state.connected {
            return Self {
                connected: false,
                is_usb: false,
                has_volume: false,
                has_gain: false,
                has_dac_filter: false,
                has_eq: false,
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
            has_volume: caps.has_volume,
            has_gain: caps.has_gain,
            has_dac_filter: caps.has_dac_filter,
            has_eq: caps.has_peq || caps.has_eq_switch,
        }
    }
}

struct TrayHandles {
    layout: TrayLayoutKey,
    last_title: String,
    last_tooltip: String,
    last_status_text: String,
    last_vol_text: String,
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

fn tray_handles_store() -> &'static Mutex<Option<TrayHandles>> {
    static STORE: OnceLock<Mutex<Option<TrayHandles>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(None))
}

fn format_status_text(state: &DeviceState) -> String {
    if state.connected {
        state.tray_tooltip()
    } else if state.stale && !state.model.is_empty() {
        format!("{} · Disconnected (reconnecting…)", state.model)
    } else {
        "No DAC connected".into()
    }
}

fn format_volume_text(state: &DeviceState) -> String {
    match state.volume {
        Some(vol) => {
            let max_v = state.volume_steps.map(|s| s.max_volume()).unwrap_or(60);
            format!("Volume: {vol} / {max_v}")
        }
        None => "Volume: —".into(),
    }
}

fn build_tray_menu(
    app: &AppHandle,
    state: &DeviceState,
    settings: &AppSettings,
) -> tauri::Result<(Menu<Wry>, TrayHandles)> {
    let layout = TrayLayoutKey::from_state(state);
    let menu = Menu::new(app)?;

    let status_text = format_status_text(state);
    let status_item = MenuItem::with_id(app, "status", &status_text, false, None::<&str>)?;
    menu.append(&status_item)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;

    let mut vol_info_item = None;
    let mut gain_low = None;
    let mut gain_high = None;
    let mut eq_off = None;
    let mut eq_presets = Vec::new();
    let mut dac_filters = Vec::new();
    let vol_text = format_volume_text(state);

    if layout.connected {
        let refresh_item =
            MenuItem::with_id(app, "refresh", "Refresh Telemetry", true, None::<&str>)?;
        menu.append(&refresh_item)?;

        if layout.has_volume {
            let vol_label = MenuItem::with_id(app, "vol:info", &vol_text, false, None::<&str>)?;
            let vol_up = MenuItem::with_id(app, "vol:up", "Volume +5", true, None::<&str>)?;
            let vol_down = MenuItem::with_id(app, "vol:down", "Volume -5", true, None::<&str>)?;
            menu.append(&PredefinedMenuItem::separator(app)?)?;
            menu.append(&vol_label)?;
            menu.append(&vol_up)?;
            menu.append(&vol_down)?;
            vol_info_item = Some(vol_label);
        }

        if layout.has_gain || layout.has_eq || layout.has_dac_filter {
            menu.append(&PredefinedMenuItem::separator(app)?)?;
        }

        if layout.has_gain {
            let gain_menu = Submenu::new(app, "Gain", true)?;
            let low = CheckMenuItem::with_id(
                app,
                "gain:low",
                "Low Gain",
                true,
                state.gain == Some(GainLevel::Low),
                None::<&str>,
            )?;
            let high = CheckMenuItem::with_id(
                app,
                "gain:high",
                "High Gain",
                true,
                state.gain == Some(GainLevel::High),
                None::<&str>,
            )?;
            gain_menu.append(&low)?;
            gain_menu.append(&high)?;
            menu.append(&gain_menu)?;
            gain_low = Some(low);
            gain_high = Some(high);
        }

        if layout.has_eq {
            if layout.is_usb {
                let eq_menu = Submenu::new(app, "USB PEQ Preset", true)?;
                let off_item = CheckMenuItem::with_id(
                    app,
                    "eq:preset:0",
                    "OFF",
                    true,
                    state.eq_preset == Some(0),
                    None::<&str>,
                )?;
                eq_menu.append(&off_item)?;
                eq_presets.push((0, off_item));
                eq_menu.append(&PredefinedMenuItem::separator(app)?)?;

                for preset in BTR17_EQ_PRESETS.iter().filter(|p| p.custom) {
                    let item = CheckMenuItem::with_id(
                        app,
                        format!("eq:preset:{}", preset.id),
                        preset.label,
                        true,
                        state.eq_preset == Some(preset.id),
                        None::<&str>,
                    )?;
                    eq_menu.append(&item)?;
                    eq_presets.push((preset.id, item));
                }
                eq_menu.append(&PredefinedMenuItem::separator(app)?)?;
                let bypass = CheckMenuItem::with_id(
                    app,
                    "eq:preset:240",
                    "Bypass",
                    true,
                    state.eq_preset == Some(240),
                    None::<&str>,
                )?;
                eq_menu.append(&bypass)?;
                eq_presets.push((240, bypass));
                menu.append(&eq_menu)?;
            } else {
                let eq_menu = Submenu::new(app, "EQ Preset", true)?;
                let off_item = CheckMenuItem::with_id(
                    app,
                    "eq:off",
                    "OFF",
                    true,
                    state.eq_enabled == Some(false),
                    None::<&str>,
                )?;
                eq_menu.append(&off_item)?;
                eq_menu.append(&PredefinedMenuItem::separator(app)?)?;
                eq_off = Some(off_item);

                for preset in BTR17_EQ_PRESETS.iter().filter(|p| p.custom) {
                    let checked =
                        state.eq_enabled != Some(false) && state.eq_preset == Some(preset.id);
                    let item = CheckMenuItem::with_id(
                        app,
                        format!("eq:preset:{}", preset.id),
                        preset.label,
                        true,
                        checked,
                        None::<&str>,
                    )?;
                    eq_menu.append(&item)?;
                    eq_presets.push((preset.id, item));
                }
                eq_menu.append(&PredefinedMenuItem::separator(app)?)?;
                for preset in BTR17_EQ_PRESETS.iter().filter(|p| !p.custom) {
                    let checked =
                        state.eq_enabled != Some(false) && state.eq_preset == Some(preset.id);
                    let item = CheckMenuItem::with_id(
                        app,
                        format!("eq:preset:{}", preset.id),
                        preset.label,
                        true,
                        checked,
                        None::<&str>,
                    )?;
                    eq_menu.append(&item)?;
                    eq_presets.push((preset.id, item));
                }
                menu.append(&eq_menu)?;
            }
        }

        if layout.has_dac_filter {
            let filter_menu = Submenu::new(app, "DAC Filter (ESS)", true)?;
            for f in BTR17_DAC_FILTERS {
                let item = CheckMenuItem::with_id(
                    app,
                    format!("filter:{}", f.id),
                    format!("{}: {}", f.id, f.name),
                    true,
                    state.dac_filter == Some(f.id),
                    None::<&str>,
                )?;
                filter_menu.append(&item)?;
                dac_filters.push((f.id, item));
            }
            menu.append(&filter_menu)?;
        }

        menu.append(&PredefinedMenuItem::separator(app)?)?;
        let disconnect_item =
            MenuItem::with_id(app, "disconnect", "Disconnect", true, None::<&str>)?;
        menu.append(&disconnect_item)?;
    } else {
        let auto_connect = MenuItem::with_id(
            app,
            "connect:auto",
            "Auto Connect (USB / BLE)",
            true,
            None::<&str>,
        )?;
        let ble_connect = MenuItem::with_id(
            app,
            "connect:ble",
            "Connect Bluetooth (BLE)",
            true,
            None::<&str>,
        )?;
        let usb_connect =
            MenuItem::with_id(app, "connect:usb", "Connect USB HID", true, None::<&str>)?;
        menu.append(&auto_connect)?;
        menu.append(&ble_connect)?;
        menu.append(&usb_connect)?;
    }

    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let show_item = MenuItem::with_id(app, "show", "Open DacPilot", true, None::<&str>)?;
    menu.append(&show_item)?;

    let prefs_menu = Submenu::new(app, "Preferences", true)?;
    let pref_auto_switch = CheckMenuItem::with_id(
        app,
        "toggle:auto_switch",
        "Auto-Switch BT ↔ USB",
        true,
        settings.auto_switch,
        None::<&str>,
    )?;
    let pref_close_to_tray = CheckMenuItem::with_id(
        app,
        "toggle:close_to_tray",
        "Close Window to Tray",
        true,
        settings.close_to_tray,
        None::<&str>,
    )?;
    let pref_autostart = CheckMenuItem::with_id(
        app,
        "toggle:autostart",
        "Launch at Login",
        true,
        settings.autostart,
        None::<&str>,
    )?;
    prefs_menu.append(&pref_auto_switch)?;
    prefs_menu.append(&pref_close_to_tray)?;
    prefs_menu.append(&pref_autostart)?;
    menu.append(&prefs_menu)?;

    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit DacPilot", true, None::<&str>)?;
    menu.append(&quit_item)?;

    let handles = TrayHandles {
        layout,
        last_title: state.tray_title(),
        last_tooltip: state.tray_tooltip(),
        last_status_text: status_text,
        last_vol_text: vol_text,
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

fn sync_checked(item: &CheckMenuItem<Wry>, checked: bool) {
    if item.is_checked().ok() != Some(checked) {
        let _ = item.set_checked(checked);
    }
}

/// Update tray title, tooltip, and menu items.
///
/// `tray.set_menu(...)` is only called when `TrayLayoutKey` changes (e.g. connect/disconnect
/// or switching device/transport capabilities). Routine telemetry updates mutate existing
/// items in-place so an open macOS menu bar dropdown never loses focus.
pub fn update_tray(app: &AppHandle, state: &DeviceState, settings: &AppSettings) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };

    let target_layout = TrayLayoutKey::from_state(state);
    let title = state.tray_title();
    let tooltip = state.tray_tooltip();

    let Ok(mut store) = tray_handles_store().lock() else {
        return;
    };

    let needs_rebuild = store
        .as_ref()
        .map(|h| h.layout != target_layout)
        .unwrap_or(true);

    if needs_rebuild {
        if let Ok((menu, handles)) = build_tray_menu(app, state, settings) {
            let _ = tray.set_title(if title.is_empty() { None } else { Some(&title) });
            let _ = tray.set_tooltip(Some(&tooltip));
            let _ = tray.set_menu(Some(menu));
            *store = Some(handles);
        }
        return;
    }

    let Some(handles) = store.as_mut() else {
        return;
    };

    if handles.last_title != title {
        let _ = tray.set_title(if title.is_empty() { None } else { Some(&title) });
        handles.last_title = title;
    }

    if handles.last_tooltip != tooltip {
        let _ = tray.set_tooltip(Some(&tooltip));
        handles.last_tooltip = tooltip;
    }

    let status_text = format_status_text(state);
    if handles.last_status_text != status_text {
        let _ = handles.status_item.set_text(&status_text);
        handles.last_status_text = status_text;
    }

    if let Some(ref vol_item) = handles.vol_info_item {
        let vol_text = format_volume_text(state);
        if handles.last_vol_text != vol_text {
            let _ = vol_item.set_text(&vol_text);
            handles.last_vol_text = vol_text;
        }
    }

    if let Some(ref low) = handles.gain_low {
        sync_checked(low, state.gain == Some(GainLevel::Low));
    }
    if let Some(ref high) = handles.gain_high {
        sync_checked(high, state.gain == Some(GainLevel::High));
    }
    if let Some(ref off) = handles.eq_off {
        sync_checked(off, state.eq_enabled == Some(false));
    }

    for (preset_id, item) in &handles.eq_presets {
        let checked = if !target_layout.connected {
            false
        } else if target_layout.is_usb {
            state.eq_preset == Some(*preset_id)
        } else {
            state.eq_enabled != Some(false) && state.eq_preset == Some(*preset_id)
        };
        sync_checked(item, checked);
    }

    for (filter_id, item) in &handles.dac_filters {
        sync_checked(item, state.dac_filter == Some(*filter_id));
    }

    sync_checked(&handles.pref_auto_switch, settings.auto_switch);
    sync_checked(&handles.pref_close_to_tray, settings.close_to_tray);
    sync_checked(&handles.pref_autostart, settings.autostart);
}

pub fn setup_tray(app: &AppHandle, app_state: Arc<AppState>) -> tauri::Result<()> {
    let initial_state = DeviceState::default();
    let initial_settings = app_state.settings_snapshot_blocking();
    let (menu, handles) = build_tray_menu(app, &initial_state, &initial_settings)?;

    let state_for_menu = Arc::clone(&app_state);
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(initial_state.tray_tooltip())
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
            let id = event.id.as_ref().to_string();
            let app_handle = app.clone();
            let state = Arc::clone(&state_for_menu);

            match id.as_str() {
                "show" => {
                    show_main_window(&app_handle);
                    tauri::async_runtime::spawn(async move {
                        let _ = state.refresh_full(&app_handle).await;
                    });
                }
                "quit" => app_handle.exit(0),
                _ => {
                    tauri::async_runtime::spawn(async move {
                        handle_tray_action(&app_handle, &state, &id).await;
                    });
                }
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let _ = builder.build(app)?;
    if let Ok(mut store) = tray_handles_store().lock() {
        *store = Some(handles);
    }
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

async fn handle_tray_action(app: &AppHandle, state: &Arc<AppState>, id: &str) {
    match id {
        "refresh" => {
            let _ = state.refresh_full(app).await;
        }
        "connect:auto" => {
            let _ = state.connect_mode(app, "auto").await;
        }
        "connect:ble" => {
            let _ = state.connect_mode(app, "ble").await;
        }
        "connect:usb" => {
            let _ = state.connect_mode(app, "usb").await;
        }
        "disconnect" => {
            let _ = state.disconnect_manual(app).await;
        }
        "vol:up" => {
            let _ = state.step_volume(app, 5).await;
        }
        "vol:down" => {
            let _ = state.step_volume(app, -5).await;
        }
        "gain:low" => {
            let _ = state.set_gain(app, false).await;
        }
        "gain:high" => {
            let _ = state.set_gain(app, true).await;
        }
        "eq:off" => {
            let _ = state.set_eq_enabled(app, false).await;
        }
        "toggle:auto_switch" => {
            let mut next = state.get_settings().await;
            next.auto_switch = !next.auto_switch;
            let _ = state.update_settings(app, next).await;
        }
        "toggle:close_to_tray" => {
            let mut next = state.get_settings().await;
            next.close_to_tray = !next.close_to_tray;
            let _ = state.update_settings(app, next).await;
        }
        "toggle:autostart" => {
            let mut next = state.get_settings().await;
            next.autostart = !next.autostart;
            let _ = state.update_settings(app, next).await;
        }
        _ => {
            if let Some(preset_str) = id.strip_prefix("eq:preset:") {
                if let Ok(preset_id) = preset_str.parse::<u8>() {
                    let _ = state.select_eq_preset_from_tray(app, preset_id).await;
                }
            } else if let Some(filter_str) = id.strip_prefix("filter:") {
                if let Ok(filter_id) = filter_str.parse::<u8>() {
                    let _ = state.set_dac_filter(app, filter_id).await;
                }
            }
        }
    }
}
