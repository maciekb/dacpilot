mod manager;
mod profiles;
mod session;
mod settings;
mod shortcuts;
mod tray;

use std::sync::Arc;

use dacpilot_protocol::UsbSlotCurve;
use dacpilot_protocol::{
    export_autoeq_txt, export_peq_json, format_anonymized_trace_log, inspect_dfu_image,
    parse_autoeq_txt, parse_peq_json, DangerAction, DeviceCatalog, DeviceCommand, DeviceState,
    DfuReport, DriverRegistry, HeadphoneProfile, PeqProfileData, TraceEntry,
};
use dacpilot_transport::usb::{UsbSlotAction, UsbSlotResult};
use dacpilot_transport::{protocol_tracer, NowPlayingInfo};
use tauri::{AppHandle, Manager, State};

use crate::manager::{init_tauri_session, start_tauri_background_tasks};
use crate::session::{ConnectMode, SessionManager};
use crate::settings::AppSettings;

#[tauri::command]
async fn get_catalog(state: State<'_, Arc<SessionManager>>) -> Result<DeviceCatalog, String> {
    let ds = state.get_state().await;
    let driver = DriverRegistry::global().resolve_or_default(ds.driver_id.as_deref());
    let mut catalog = driver.catalog(ds.transport);
    if let Some(caps) = ds.capabilities {
        catalog.default_flat_bands =
            dacpilot_protocol::default_flat_bands_for_count(caps.peq_bands);
    }
    Ok(catalog)
}

#[tauri::command]
async fn get_state(state: State<'_, Arc<SessionManager>>) -> Result<DeviceState, String> {
    Ok(state.get_state().await)
}

#[tauri::command]
async fn get_app_settings(state: State<'_, Arc<SessionManager>>) -> Result<AppSettings, String> {
    Ok(state.get_settings().await)
}

#[tauri::command]
async fn set_app_settings(
    settings: AppSettings,
    state: State<'_, Arc<SessionManager>>,
) -> Result<AppSettings, String> {
    state.update_settings(settings).await
}

#[tauri::command]
async fn connect_device(
    mode: String,
    state: State<'_, Arc<SessionManager>>,
) -> Result<DeviceState, String> {
    state.connect_mode(ConnectMode::parse(&mode)).await
}

#[tauri::command]
async fn disconnect_device(state: State<'_, Arc<SessionManager>>) -> Result<DeviceState, String> {
    state.disconnect_manual().await
}

#[tauri::command]
async fn choose_usb_unit(
    connection: u64,
    choice: session::UsbUnitChoice,
    state: State<'_, Arc<SessionManager>>,
) -> Result<DeviceState, String> {
    state.choose_usb_unit(connection, choice).await
}

#[tauri::command]
async fn discover_ble(
    generation: u64,
    selection: Option<String>,
    state: State<'_, Arc<SessionManager>>,
) -> Result<DeviceState, String> {
    state.discover_ble(generation, selection).await
}

#[tauri::command]
async fn answer_ble_prompt(
    generation: u64,
    token: u64,
    id: String,
    allow: bool,
    state: State<'_, Arc<SessionManager>>,
) -> Result<(), String> {
    state.answer_ble_prompt(generation, token, &id, allow).await
}

#[tauri::command]
async fn refresh_state(state: State<'_, Arc<SessionManager>>) -> Result<DeviceState, String> {
    state.refresh_full().await
}

#[tauri::command]
async fn edit_usb_slot(
    target: session::PeqTarget,
    curve: UsbSlotCurve,
    action: UsbSlotAction,
    state: State<'_, Arc<SessionManager>>,
) -> Result<UsbSlotResult, String> {
    state.edit_usb_slot(target, curve, action).await
}

#[tauri::command]
async fn execute_device_command(
    command: DeviceCommand,
    target: Option<session::PeqTarget>,
    state: State<'_, Arc<SessionManager>>,
) -> Result<DeviceState, String> {
    state.execute_checked(command, target).await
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
async fn save_profile(
    profile: HeadphoneProfile,
    state: State<'_, Arc<SessionManager>>,
) -> Result<Vec<HeadphoneProfile>, String> {
    state.save_library_profile(profile).await
}

#[tauri::command]
async fn delete_profile(
    id: String,
    state: State<'_, Arc<SessionManager>>,
) -> Result<Vec<HeadphoneProfile>, String> {
    state.delete_library_profile(&id).await
}

#[tauri::command]
async fn set_automatic_usb_profile(
    connection: u64,
    unit_id: String,
    profile_id: Option<String>,
    state: State<'_, Arc<SessionManager>>,
) -> Result<AppSettings, String> {
    state
        .set_automatic_usb_profile(connection, &unit_id, profile_id)
        .await
}

#[tauri::command]
async fn take_profile_feedback(
    state: State<'_, Arc<SessionManager>>,
) -> Result<Vec<session::ProfileFeedback>, String> {
    Ok(state.take_profile_feedback().await)
}

#[tauri::command]
async fn apply_profile(
    profile: HeadphoneProfile,
    target: Option<session::PeqTarget>,
    choice: Option<session::UsbSlotChoice>,
    state: State<'_, Arc<SessionManager>>,
) -> Result<DeviceState, String> {
    state
        .assign_and_apply_profile(profile, target, choice)
        .await
}

#[tauri::command]
async fn complete_profile_settings(
    target: session::PeqTarget,
    profile_id: String,
    state: State<'_, Arc<SessionManager>>,
) -> Result<DeviceState, String> {
    state.complete_profile_settings(target, &profile_id).await
}

#[tauri::command]
async fn get_now_playing(
    state: State<'_, Arc<SessionManager>>,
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
async fn export_protocol_trace(state: State<'_, Arc<SessionManager>>) -> Result<String, String> {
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
    action: DangerAction,
    confirm_token: String,
    state: State<'_, Arc<SessionManager>>,
) -> Result<DeviceState, String> {
    state.danger_action(action, &confirm_token).await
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
            let tray_controller = tray::TrayController::new();
            let (session, watch_rx) = tauri::async_runtime::block_on(async {
                init_tauri_session(handle, Arc::clone(&tray_controller))
            });
            app.manage(Arc::clone(&session));
            app.manage(Arc::clone(&tray_controller));
            tray_controller.set_profiles(handle, &profiles::load_profiles(handle));
            let _ = tray_controller.setup(handle, Arc::clone(&session));
            let initial_settings = session.settings_snapshot_blocking();
            let _ = shortcuts::sync_global_shortcuts(handle, &session, &initial_settings);
            start_tauri_background_tasks(&session, handle.clone(), watch_rx);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<Arc<SessionManager>>();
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
            choose_usb_unit,
            set_automatic_usb_profile,
            discover_ble,
            answer_ble_prompt,
            execute_device_command,
            edit_usb_slot,
            parse_autoeq_text,
            export_autoeq_text,
            parse_peq_json_text,
            export_peq_json_text,
            list_profiles,
            save_profile,
            delete_profile,
            apply_profile,
            take_profile_feedback,
            complete_profile_settings,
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
