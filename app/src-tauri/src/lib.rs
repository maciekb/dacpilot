mod manager;
mod profiles;
mod settings;
mod shortcuts;
mod tray;

use std::sync::Arc;

use dacpilot_protocol::{
    export_autoeq_txt, export_peq_json, format_anonymized_trace_log, inspect_dfu_image,
    parse_autoeq_txt, parse_peq_json, BtCodecBitInfo, DeviceState, DfuReport, DriverRegistry,
    HeadphoneProfile, PeqBand, PeqProfileData, SupportedDeviceInfo, TraceEntry,
    BTR17_BT_CODEC_BITS, BTR17_DAC_FILTERS, BTR17_EQ_PRESETS,
};
use dacpilot_transport::{protocol_tracer, NowPlayingInfo};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::manager::AppState;
use crate::settings::AppSettings;

#[derive(Serialize)]
struct StaticCatalog {
    dac_filters: &'static [dacpilot_protocol::DacFilterInfo],
    eq_presets: &'static [dacpilot_protocol::EqPresetInfo],
    bt_codec_bits: &'static [BtCodecBitInfo],
    supported_devices: Vec<SupportedDeviceInfo>,
}

#[tauri::command]
fn get_catalog() -> StaticCatalog {
    StaticCatalog {
        dac_filters: BTR17_DAC_FILTERS,
        eq_presets: BTR17_EQ_PRESETS,
        bt_codec_bits: BTR17_BT_CODEC_BITS,
        supported_devices: DriverRegistry::global().supported_info(),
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
async fn set_volume_limit(
    limit: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_volume_limit(&app, limit).await
}

#[tauri::command]
async fn set_call_volume(
    value: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_call_volume(&app, value).await
}

#[tauri::command]
async fn set_tip_volume(
    value: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_tip_volume(&app, value).await
}

#[tauri::command]
async fn set_channel_balance(
    db: i8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_channel_balance(&app, db).await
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
async fn set_distortion_comp(
    h2: u8,
    h3: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_distortion_comp(&app, h2, h3).await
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
async fn set_wake_screen(
    power_only: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_wake_screen(&app, power_only).await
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
async fn set_bt_codecs_mask(
    mask: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_bt_codecs_mask(&app, mask).await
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
async fn set_lockscreen_buttons(
    enabled: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_lockscreen_buttons(&app, enabled).await
}

#[tauri::command]
async fn set_button_mapping(
    slot: String,
    action: u8,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_button_mapping(&app, &slot, action).await
}

#[tauri::command]
async fn set_device_name(
    name: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_device_name(&app, name).await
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
async fn set_peq_band(
    band: PeqBand,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_peq_band(&app, band).await
}

#[tauri::command]
async fn set_master_gain(
    gain_db: f32,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.set_master_gain(&app, gain_db).await
}

#[tauri::command]
async fn apply_peq_bands(
    master_gain_db: f32,
    bands: Vec<PeqBand>,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.apply_peq_bands(&app, master_gain_db, bands).await
}

#[tauri::command]
async fn reset_eq(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.reset_eq(&app).await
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

#[tauri::command]
fn parse_autoeq_text(text: String, name: String) -> Result<PeqProfileData, String> {
    parse_autoeq_txt(&text, name).map_err(|e| e.to_string())
}

#[tauri::command]
fn export_autoeq_text(profile: PeqProfileData) -> String {
    export_autoeq_txt(&profile)
}

#[tauri::command]
fn parse_peq_json_text(json: String, name: String) -> Result<PeqProfileData, String> {
    parse_peq_json(&json, name).map_err(|e| e.to_string())
}

#[tauri::command]
fn export_peq_json_text(profile: PeqProfileData) -> Result<String, String> {
    export_peq_json(&profile).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_profiles(app: AppHandle) -> Vec<HeadphoneProfile> {
    profiles::load_profiles(&app)
}

#[tauri::command]
fn save_profile(
    profile: HeadphoneProfile,
    app: AppHandle,
) -> Result<Vec<HeadphoneProfile>, String> {
    profiles::save_profile(&app, profile)
}

#[tauri::command]
fn delete_profile(id: String, app: AppHandle) -> Result<Vec<HeadphoneProfile>, String> {
    profiles::delete_profile(&app, &id)
}

#[tauri::command]
async fn apply_profile(
    profile: HeadphoneProfile,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.apply_headphone_profile(&app, profile).await
}

#[tauri::command]
async fn get_now_playing(
    state: State<'_, Arc<AppState>>,
) -> Result<Option<NowPlayingInfo>, String> {
    Ok(state.get_now_playing().await)
}

#[tauri::command]
fn get_protocol_trace() -> Vec<TraceEntry> {
    protocol_tracer().snapshot()
}

#[tauri::command]
fn clear_protocol_trace() {
    protocol_tracer().clear();
}

#[tauri::command]
async fn export_protocol_trace(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let ds = state.get_state().await;
    let model = if ds.model.is_empty() {
        "Unknown DAC"
    } else {
        ds.model.as_str()
    };
    let entries = protocol_tracer().snapshot();
    Ok(format_anonymized_trace_log(
        &entries,
        model,
        ds.driver_id.as_deref(),
    ))
}

#[tauri::command]
fn inspect_dfu_bytes(bytes: Vec<u8>) -> Result<DfuReport, String> {
    inspect_dfu_image(&bytes).map_err(|e| e.to_string())
}

#[tauri::command]
async fn danger_action(
    action: String,
    confirm_token: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<DeviceState, String> {
    state.danger_action(&app, &action, &confirm_token).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                None,
            ))
            .plugin(tauri_plugin_global_shortcut::Builder::new().build());
    }

    builder
        .setup(|app| {
            let handle = app.handle();
            let (app_state, watch_rx) =
                tauri::async_runtime::block_on(async { AppState::init_from_disk(handle) });
            app.manage(Arc::clone(&app_state));
            let _ = tray::setup_tray(handle, Arc::clone(&app_state));
            let initial_settings = app_state.settings_snapshot_blocking();
            let _ = shortcuts::sync_global_shortcuts(handle, &app_state, &initial_settings);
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
            set_volume_limit,
            set_call_volume,
            set_tip_volume,
            set_channel_balance,
            set_gain,
            set_dac_filter,
            set_distortion_comp,
            set_eq_enabled,
            set_eq_preset,
            set_brightness,
            set_screen_timeout,
            set_wake_screen,
            set_screen_rotation,
            set_charge_protection,
            set_car_mode,
            set_uac_mode,
            set_bt_multipoint,
            set_bt_codecs_mask,
            set_idle_power_off,
            set_lockscreen_buttons,
            set_button_mapping,
            set_device_name,
            set_volume_steps,
            set_peq_band,
            set_master_gain,
            apply_peq_bands,
            reset_eq,
            set_usb_peq_band,
            set_usb_master_gain,
            save_usb_peq,
            parse_autoeq_text,
            export_autoeq_text,
            parse_peq_json_text,
            export_peq_json_text,
            list_profiles,
            save_profile,
            delete_profile,
            apply_profile,
            get_now_playing,
            get_protocol_trace,
            clear_protocol_trace,
            export_protocol_trace,
            inspect_dfu_bytes,
            danger_action,
        ])
        .run(tauri_context())
        .expect("error while running DacPilot");
}

fn tauri_context() -> tauri::Context {
    tauri::generate_context!()
}

#[cfg(test)]
mod tests {
    use super::tauri_context;

    #[test]
    fn tauri_context_inherits_workspace_version() {
        let context = tauri_context();
        assert_eq!(
            context.package_info().version.to_string(),
            env!("CARGO_PKG_VERSION")
        );
    }
}
