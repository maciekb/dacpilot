use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NowPlayingInfo {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub app: Option<String>,
    pub playing: bool,
}

/// Parse a `STATUS||APP||ARTIST||ALBUM||TITLE` metadata line emitted by platform media queries.
pub fn parse_now_playing_line(raw: &str) -> Option<NowPlayingInfo> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = trimmed.split("||").collect();
    if parts.len() < 5 {
        return None;
    }
    let status = parts[0].trim().to_ascii_lowercase();
    let playing = matches!(status.as_str(), "playing" | "4");
    let paused = matches!(status.as_str(), "paused" | "5");
    if !playing && !paused {
        return None;
    }

    let title = parts[4].trim();
    if title.is_empty() {
        return None;
    }
    let clean_opt = |s: &str| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    };

    Some(NowPlayingInfo {
        title: title.to_string(),
        artist: clean_opt(parts[2]),
        album: clean_opt(parts[3]),
        app: clean_opt(parts[1]),
        playing,
    })
}

/// Query host OS media session ("Now Playing") independently of the connected DAC.
/// - macOS: inspects running Music / Spotify apps via AppleScript (never launches closed apps)
/// - Linux: queries MPRIS via `playerctl`
/// - Windows: queries WinRT SMTC (`GlobalSystemMediaTransportControlsSessionManager`)
pub fn query_now_playing() -> Option<NowPlayingInfo> {
    #[cfg(target_os = "macos")]
    {
        macos::query()
    }
    #[cfg(target_os = "linux")]
    {
        linux::query()
    }
    #[cfg(target_os = "windows")]
    {
        windows_smtc::query()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::process::Command;

    use super::{parse_now_playing_line, NowPlayingInfo};

    const SCRIPT: &str = r#"
set outText to ""
tell application "System Events"
    set musicRunning to (name of processes) contains "Music"
    set spotifyRunning to (name of processes) contains "Spotify"
end tell
if spotifyRunning then
    try
        tell application "Spotify"
            set st to player state as string
            if st is "playing" or st is "paused" then
                set tName to name of current track
                set tArtist to artist of current track
                set tAlbum to album of current track
                set outText to st & "||Spotify||" & tArtist & "||" & tAlbum & "||" & tName
            end if
        end tell
    end try
end if
if outText is "" and musicRunning then
    try
        tell application "Music"
            set st to player state as string
            if st is "playing" or st is "paused" then
                set tName to name of current track
                set tArtist to artist of current track
                set tAlbum to album of current track
                set outText to st & "||Apple Music||" & tArtist & "||" & tAlbum & "||" & tName
            end if
        end tell
    end try
end if
return outText
"#;

    pub fn query() -> Option<NowPlayingInfo> {
        let output = Command::new("osascript")
            .arg("-e")
            .arg(SCRIPT)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_now_playing_line(&stdout)
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::process::Command;

    use super::{parse_now_playing_line, NowPlayingInfo};

    pub fn query() -> Option<NowPlayingInfo> {
        let output = Command::new("playerctl")
            .args([
                "metadata",
                "--format",
                "{{status}}||{{playerName}}||{{artist}}||{{album}}||{{title}}",
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_now_playing_line(&stdout)
    }
}

#[cfg(target_os = "windows")]
mod windows_smtc {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    use super::{parse_now_playing_line, NowPlayingInfo};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const PS_SCRIPT: &str = r#"
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$mgr = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager,Windows.Media.Control,ContentType=WindowsRuntime]::RequestAsync().GetAwaiter().GetResult()
$s = $mgr.GetCurrentSession()
if ($null -ne $s) {
  $info = $s.GetPlaybackInfo()
  $props = $s.TryGetMediaPropertiesAsync().GetAwaiter().GetResult()
  Write-Output "$($info.PlaybackStatus)||$($s.SourceAppUserModelId)||$($props.Artist)||$($props.AlbumTitle)||$($props.Title)"
}
"#;

    pub fn query() -> Option<NowPlayingInfo> {
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", PS_SCRIPT])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_now_playing_line(&stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_now_playing_lines_across_os_formats() {
        let playing = parse_now_playing_line(
            "playing||Spotify||Daft Punk||Random Access Memories||Giorgio by Moroder",
        )
        .unwrap();
        assert!(playing.playing);
        assert_eq!(playing.app.as_deref(), Some("Spotify"));
        assert_eq!(playing.artist.as_deref(), Some("Daft Punk"));
        assert_eq!(playing.album.as_deref(), Some("Random Access Memories"));
        assert_eq!(playing.title, "Giorgio by Moroder");

        let paused = parse_now_playing_line("Paused||tidal||||||Time").unwrap();
        assert!(!paused.playing);
        assert_eq!(paused.artist, None);
        assert_eq!(paused.title, "Time");

        assert!(parse_now_playing_line("stopped||Music||A||B||C").is_none());
        assert!(parse_now_playing_line("").is_none());
    }
}
