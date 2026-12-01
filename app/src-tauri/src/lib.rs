mod manager;
mod settings;
mod tray;

use std::sync::Arc;

use dacpilot_protocol::{DeviceState, PeqBand, BTR17_DAC_FILTERS, BTR17_EQ_PRESETS};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::manager::AppState;
use crate::settings::AppSettings;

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
async fn get_state(state: State<'_, Arc<AppState>>) -> Result<DeviceState, String> {
    Ok(state.get_state().await)
}

#[tauri::command]
async fn get_app_settings(state: State<'_, Arc<AppState>>) -> Result<AppSettings, String> {
    Ok(state.get_settings().await)
}

#[tauri::command]
async fn set_app_settings(
    settings: AppSettings,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<AppSettings, String> {
    state.update_settings(&app, settings).await
}

#[tauri::command]
async fn connect_device(
    mode: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.connect_mode(&app, &mode).await
}

#[tauri::command]
async fn disconnect_device(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.disconnect_manual(&app).await
}

#[tauri::command]
async fn refresh_state(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.refresh_full(&app).await
}

#[tauri::command]
async fn set_volume(
    value: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_volume(&app, value).await
}

#[tauri::command]
async fn set_gain(
    high: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_gain(&app, high).await
}

#[tauri::command]
async fn set_dac_filter(
    id: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_dac_filter(&app, id).await
}

#[tauri::command]
async fn set_eq_enabled(
    enabled: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_eq_enabled(&app, enabled).await
}

#[tauri::command]
async fn set_eq_preset(
    id: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_eq_preset(&app, id).await
}

#[tauri::command]
async fn set_brightness(
    level: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_brightness(&app, level).await
}

#[tauri::command]
async fn set_screen_timeout(
    seconds: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_screen_timeout(&app, seconds).await
}

#[tauri::command]
async fn set_screen_rotation(
    code: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_screen_rotation(&app, code).await
}

#[tauri::command]
async fn set_charge_protection(
    enabled: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_charge_protection(&app, enabled).await
}

#[tauri::command]
async fn set_car_mode(
    enabled: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_car_mode(&app, enabled).await
}

#[tauri::command]
async fn set_uac_mode(
    uac2: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_uac_mode(&app, uac2).await
}

#[tauri::command]
async fn set_bt_multipoint(
    enabled: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_bt_multipoint(&app, enabled).await
}

#[tauri::command]
async fn set_idle_power_off(
    minutes: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_idle_power_off(&app, minutes).await
}

#[tauri::command]
async fn set_volume_steps(
    steps120: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_volume_steps(&app, steps120).await
}

#[tauri::command]
async fn set_usb_peq_band(
    band: PeqBand,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_usb_peq_band(&app, band).await
}

#[tauri::command]
async fn set_usb_master_gain(
    gain_db: f32,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_usb_master_gain(&app, gain_db).await
}

#[tauri::command]
async fn save_usb_peq(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.save_usb_peq().await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder.plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ));
    }

    builder
        .setup(|app| {
            let handle = app.handle();
            let (app_state, watch_rx) =
                tauri::async_runtime::block_on(async { AppState::init_from_disk(handle) });
            app.manage(Arc::clone(&app_state));
            let _ = tray::setup_tray(handle, Arc::clone(&app_state));
            app_state.start_background_tasks(handle.clone(), watch_rx);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<Arc<AppState>>();
                if state.close_to_tray_enabled() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_catalog,
            get_state,
            get_app_settings,
            set_app_settings,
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
