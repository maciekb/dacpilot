use std::sync::Arc;

use tauri::AppHandle;

use crate::manager::AppState;
use crate::settings::AppSettings;

pub fn sync_global_shortcuts(
    app: &AppHandle,
    state: &Arc<AppState>,
    settings: &AppSettings,
) -> Result<(), String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

        let gs = app.global_shortcut();
        let _ = gs.unregister_all();

        if !settings.global_shortcuts_enabled {
            return Ok(());
        }

        let gain_key = settings.shortcut_toggle_gain.trim();
        if !gain_key.is_empty() {
            let st_gain = Arc::clone(state);
            gs.on_shortcut(gain_key, move |app_handle, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    let app_bg = app_handle.clone();
                    let st_bg = Arc::clone(&st_gain);
                    tauri::async_runtime::spawn(async move {
                        let _ = st_bg.toggle_gain(&app_bg).await;
                    });
                }
            })
            .map_err(|e| format!("Failed to register Gain shortcut ({gain_key}): {e}"))?;
        }

        let prof_key = settings.shortcut_cycle_profile.trim();
        if !prof_key.is_empty() && prof_key != gain_key {
            let st_prof = Arc::clone(state);
            gs.on_shortcut(prof_key, move |app_handle, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    let app_bg = app_handle.clone();
                    let st_bg = Arc::clone(&st_prof);
                    tauri::async_runtime::spawn(async move {
                        let _ = st_bg.cycle_next_profile(&app_bg).await;
                    });
                }
            })
            .map_err(|e| format!("Failed to register Profile shortcut ({prof_key}): {e}"))?;
        }

        Ok(())
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, state, settings);
        Ok(())
    }
}
