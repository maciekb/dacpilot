use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use dacpilot_protocol::HeadphoneProfile;
use tauri::{AppHandle, Manager};

fn profiles_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("profiles.json"))
}

pub fn load_profiles(app: &AppHandle) -> Vec<HeadphoneProfile> {
    read_profiles(app).unwrap_or_default()
}

fn read_profiles(app: &AppHandle) -> Result<Vec<HeadphoneProfile>, String> {
    let path = profiles_path(app).ok_or("Unable to resolve app config directory")?;
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn write_profiles(app: &AppHandle, profiles: &[HeadphoneProfile]) -> Result<(), String> {
    let path = profiles_path(app).ok_or("Unable to resolve app config directory")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(profiles).map_err(|e| e.to_string())?;
    let pending = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&pending, json).map_err(|error| error.to_string())?;
    fs::rename(&pending, path).map_err(|error| error.to_string())?;
    if let Some(tray) = app.try_state::<std::sync::Arc<crate::tray::TrayController>>() {
        tray.set_profiles(app, profiles);
    }
    Ok(())
}

pub fn upsert_profile_in_list(
    profiles: &mut Vec<HeadphoneProfile>,
    mut profile: HeadphoneProfile,
) -> HeadphoneProfile {
    if profile.id.trim().is_empty() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        profile.id = format!("hp-{ts}");
    }
    profile.name = profile.name.trim().to_string();
    if profile.name.is_empty() {
        profile.name = "Untitled Profile".into();
    }
    if let Some(existing) = profiles.iter_mut().find(|p| p.id == profile.id) {
        *existing = profile.clone();
    } else {
        profiles.push(profile.clone());
    }
    profile
}

pub fn save_profile(
    app: &AppHandle,
    profile: HeadphoneProfile,
) -> Result<Vec<HeadphoneProfile>, String> {
    let mut profiles = read_profiles(app)?;
    upsert_profile_in_list(&mut profiles, profile);
    write_profiles(app, &profiles)?;
    Ok(profiles)
}

pub fn delete_profile(app: &AppHandle, id: &str) -> Result<Vec<HeadphoneProfile>, String> {
    let mut profiles = read_profiles(app)?;
    profiles.retain(|p| p.id != id);
    write_profiles(app, &profiles)?;
    Ok(profiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dacpilot_protocol::{default_flat_bands, GainLevel};

    #[test]
    fn upsert_and_update_profile_list() {
        let mut list = Vec::new();
        let saved = upsert_profile_in_list(
            &mut list,
            HeadphoneProfile {
                id: String::new(),
                name: "  HD650  ".into(),
                master_gain_db: -3.0,
                bands: default_flat_bands(),
                gain: Some(GainLevel::High),
                dac_filter: Some(2),
            },
        );
        assert!(!saved.id.is_empty());
        assert_eq!(saved.name, "HD650");
        assert_eq!(list.len(), 1);

        let mut updated = saved.clone();
        updated.name = "HD650 Warm".into();
        upsert_profile_in_list(&mut list, updated);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "HD650 Warm");
    }
}
