use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamedUsbUnit {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppSettings {
    /// Automatically detect and switch between USB HID and BLE when the BTR17 mode switch changes.
    pub auto_switch: bool,
    /// Hide the main window to the menu bar / system tray instead of quitting on close.
    pub close_to_tray: bool,
    /// Live telemetry poll interval in seconds while window is visible (0 = disabled).
    pub poll_interval_sec: u64,
    /// Start DacPilot automatically at OS login.
    pub autostart: bool,
    /// Display host media "Now Playing" strip in the main window.
    pub show_now_playing: bool,
    /// Enable global OS keyboard shortcuts for Gain toggle & PEQ profile cycling.
    pub global_shortcuts_enabled: bool,
    pub shortcut_toggle_gain: String,
    pub shortcut_cycle_profile: String,
    /// Optional saved headphone profile ID to auto-apply when switching to Bluetooth (BLE).
    pub auto_profile_ble_id: Option<String>,
    /// Optional saved headphone profile ID to auto-apply when switching to USB HID.
    pub auto_profile_usb_id: Option<String>,
    /// One-time suggestion imported from the former USB-wide preference.
    pub usb_profile_suggestion: Option<String>,
    /// Physical BTR17 unit ID -> assigned automatic profile.
    pub automatic_usb_profiles: BTreeMap<String, String>,
    /// Physical unit ID -> portable profile ID -> writable USER preset ID.
    pub usb_profile_slots: BTreeMap<String, BTreeMap<String, u8>>,
    /// Write-ahead record for a USB profile whose active curve has not been verified.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub usb_profile_recoveries: BTreeMap<String, dacpilot_protocol::InterruptedUsbProfile>,
    pub named_usb_units: Vec<NamedUsbUnit>,
    /// Enable raw TX/RX Protocol Inspector capture (off by default).
    pub protocol_inspector_enabled: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_switch: true,
            close_to_tray: true,
            poll_interval_sec: 4,
            autostart: false,
            show_now_playing: true,
            global_shortcuts_enabled: false,
            shortcut_toggle_gain: "CmdOrCtrl+Shift+G".into(),
            shortcut_cycle_profile: "CmdOrCtrl+Shift+E".into(),
            auto_profile_ble_id: None,
            auto_profile_usb_id: None,
            usb_profile_suggestion: None,
            automatic_usb_profiles: BTreeMap::new(),
            usb_profile_slots: BTreeMap::new(),
            usb_profile_recoveries: BTreeMap::new(),
            named_usb_units: Vec::new(),
            protocol_inspector_enabled: false,
        }
    }
}

impl AppSettings {
    pub fn from_json(raw: &str) -> serde_json::Result<Self> {
        let json = serde_json::from_str::<serde_json::Value>(raw)?;
        let legacy = json.get("usb_profile_suggestion").is_none();
        let mut settings: Self = serde_json::from_value(json)?;
        if legacy {
            settings
                .usb_profile_suggestion
                .clone_from(&settings.auto_profile_usb_id);
        }
        Ok(settings)
    }

    pub fn automatic_usb_profile(&self, unit_id: &str) -> Option<&str> {
        let id = self.automatic_usb_profiles.get(unit_id)?;
        self.assigned_slot(unit_id, id).map(|_| id.as_str())
    }

    pub fn assigned_slot(&self, unit_id: &str, profile_id: &str) -> Option<u8> {
        self.usb_profile_slots
            .get(unit_id)?
            .get(profile_id)
            .copied()
            .filter(|slot| dacpilot_protocol::device::btr17_user_slot(*slot).is_some())
    }
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("settings.json"))
}

pub fn load_settings(app: &AppHandle) -> AppSettings {
    let mut settings = settings_path(app)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|raw| AppSettings::from_json(&raw).ok())
        .unwrap_or_default();

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_autostart::ManagerExt;
        if let Ok(enabled) = app.autolaunch().is_enabled() {
            settings.autostart = enabled;
        }
    }

    settings
}

pub fn save_settings(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let path = settings_path(app).ok_or("Unable to resolve app config directory")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|error| error.to_string())?;
    let pending = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&pending, json).map_err(|error| error.to_string())?;
    fs::rename(&pending, path).map_err(|error| error.to_string())
}

pub fn apply_autostart(app: &AppHandle, enabled: bool) -> Result<bool, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_autostart::ManagerExt;
        let manager = app.autolaunch();
        if enabled {
            manager.enable().map_err(|e| e.to_string())?;
        } else {
            // Ignore errors if already disabled
            let _ = manager.disable();
        }
        manager.is_enabled().map_err(|e| e.to_string())
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (app, enabled);
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_defaults_and_roundtrip() {
        let def = AppSettings::default();
        assert!(def.auto_switch);
        assert!(def.close_to_tray);
        assert_eq!(def.poll_interval_sec, 4);
        assert!(!def.autostart);

        let json = serde_json::to_string(&def).unwrap();
        let parsed: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, def);

        // Partial JSON fills missing fields from defaults
        let partial: AppSettings = serde_json::from_str(r#"{"poll_interval_sec": 10}"#).unwrap();
        assert!(partial.auto_switch);
        assert!(partial.close_to_tray);
        assert_eq!(partial.poll_interval_sec, 10);
    }
}
