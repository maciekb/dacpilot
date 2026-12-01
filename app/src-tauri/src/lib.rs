use std::sync::Arc;
use std::time::Duration;

use dacpilot_protocol::{
    DeviceState, GainLevel, PeqBand, ScreenRotation, UacMode, VolumeSteps, BTR17_DAC_FILTERS,
    BTR17_EQ_PRESETS,
};
use dacpilot_transport::{ActiveTransport, BleBtr17Transport, UsbBtr17Transport};
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, State};
use tokio::sync::Mutex;

struct AppState {
    transport: Mutex<Option<ActiveTransport>>,
    device_state: Mutex<DeviceState>,
}

#[derive(Serialize)]
struct StaticCatalog {
    dac_filters: &'static [dacpilot_protocol::DacFilterInfo],
    eq_presets: &'static [dacpilot_protocol::EqPresetInfo],
}

#[tauri::command]
fn get_catalog() -> StaticCatalog {
    StaticCatalog {
        dac_filters: BTR17_DAC_FILTERS,
        eq_presets: BTR17_EQ_PRESETS,
    }
}

#[tauri::command]
async fn connect_device(
    mode: String,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let t = match mode.as_str() {
        "ble" => ActiveTransport::Ble(
            BleBtr17Transport::connect(Duration::from_secs(6))
                .await
                .map_err(|e| e.to_string())?,
        ),
        "usb" => ActiveTransport::Usb(UsbBtr17Transport::connect().map_err(|e| e.to_string())?),
        _ => ActiveTransport::connect_auto(Duration::from_secs(6))
            .await
            .map_err(|e| e.to_string())?,
    };

    let snapshot = t.read_full_state().await.map_err(|e| e.to_string())?;
    *state.transport.lock().await = Some(t);
    *state.device_state.lock().await = snapshot.clone();
    Ok(snapshot)
}

#[tauri::command]
async fn disconnect_device(state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    let prev = state.transport.lock().await.take();
    if let Some(ActiveTransport::Ble(b)) = prev {
        let _ = b.disconnect().await;
    }
    let empty = DeviceState::default();
    *state.device_state.lock().await = empty.clone();
    Ok(empty)
}

#[tauri::command]
async fn refresh_state(state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let Some(t) = guard.as_ref() else {
        return Ok(DeviceState::default());
    };
    let snapshot = t.read_full_state().await.map_err(|e| e.to_string())?;
    *state.device_state.lock().await = snapshot.clone();
    Ok(snapshot)
}

#[tauri::command]
async fn set_volume(value: u8, state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_volume(value).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.volume = Some(value);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_gain(high: bool, state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    let g = if high { GainLevel::High } else { GainLevel::Low };
    t.set_gain(g).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.gain = Some(g);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_dac_filter(id: u8, state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_dac_filter(id).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.dac_filter = Some(id);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_eq_enabled(
    enabled: bool,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_eq_enabled(enabled).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.eq_enabled = Some(enabled);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_eq_preset(id: u8, state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_eq_preset(id).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.eq_preset = Some(id);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_brightness(level: u8, state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_brightness(level).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.brightness = Some(level);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_screen_timeout(
    seconds: u8,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_screen_timeout(seconds)
        .await
        .map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.screen_timeout_sec = Some(seconds);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_screen_rotation(
    code: u8,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    let rot = ScreenRotation::try_from(code).map_err(|_| "Invalid rotation")?;
    t.set_screen_rotation(rot)
        .await
        .map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.screen_rotation = Some(rot);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_charge_protection(
    enabled: bool,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_charge_protection(enabled)
        .await
        .map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.charge_protection = Some(enabled);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_car_mode(
    enabled: bool,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_car_mode(enabled).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.car_mode = Some(enabled);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_uac_mode(uac2: bool, state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    let m = if uac2 { UacMode::Uac2 } else { UacMode::Uac1 };
    t.set_uac_mode(m).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.uac_mode = Some(m);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_bt_multipoint(
    enabled: bool,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_bt_multipoint(enabled)
        .await
        .map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.bt_multipoint = Some(enabled);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_idle_power_off(
    minutes: u8,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_idle_power_off(minutes)
        .await
        .map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.idle_power_off_min = Some(minutes);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_volume_steps(
    steps120: bool,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    let s = if steps120 {
        VolumeSteps::Steps120
    } else {
        VolumeSteps::Steps60
    };
    t.set_volume_steps(s).await.map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.volume_steps = Some(s);
    Ok(ds.clone())
}

#[tauri::command]
async fn set_usb_peq_band(
    band: PeqBand,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_usb_peq_band(&band).map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    if let Some(existing) = ds.peq_bands.iter_mut().find(|b| b.index == band.index) {
        *existing = band;
    } else {
        ds.peq_bands.push(band);
    }
    Ok(ds.clone())
}

#[tauri::command]
async fn set_usb_master_gain(
    gain_db: f32,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.set_usb_master_gain(gain_db).map_err(|e| e.to_string())?;
    let mut ds = state.device_state.lock().await;
    ds.master_gain_db = Some(gain_db);
    Ok(ds.clone())
}

#[tauri::command]
async fn save_usb_peq(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let guard = state.transport.lock().await;
    let t = guard.as_ref().ok_or("Not connected")?;
    t.save_usb_peq().map_err(|e| e.to_string())
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let show_i = MenuItem::with_id(app, "show", "Open DacPilot", true, None::<&str>)?;
    let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_i, &quit_i])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("DacPilot — DAC/AMP Controller")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            "quit" => app.exit(0),
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let _ = builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app_state = Arc::new(AppState {
        transport: Mutex::new(None),
        device_state: Mutex::new(DeviceState::default()),
    });

    tauri::Builder::default()
        .manage(app_state)
        .setup(|app| {
            let _ = setup_tray(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_catalog,
            connect_device,
            disconnect_device,
            refresh_state,
            set_volume,
            set_gain,
            set_dac_filter,
            set_eq_enabled,
            set_eq_preset,
            set_brightness,
            set_screen_timeout,
            set_screen_rotation,
            set_charge_protection,
            set_car_mode,
            set_uac_mode,
            set_bt_multipoint,
            set_idle_power_off,
            set_volume_steps,
            set_usb_peq_band,
            set_usb_master_gain,
            save_usb_peq,
        ])
        .run(tauri::generate_context!())
        .expect("error while running DacPilot");
}
