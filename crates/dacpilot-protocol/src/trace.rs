use serde::{Deserialize, Serialize};

use crate::device::TransportKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceDirection {
    Tx,
    Rx,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub transport: TransportKind,
    pub direction: TraceDirection,
    pub summary: String,
    pub hex: String,
}

/// Format raw bytes as space-separated lowercase hex.
pub fn format_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Redact potentially identifying payloads (Bluetooth custom device name frames `0x080101`/`0x180101`)
/// before exporting protocol traces for community bug reports or new-DAC onboarding.
pub fn anonymize_trace_entry(entry: &TraceEntry) -> TraceEntry {
    let mut out = entry.clone();
    let lower_hex = out.hex.to_ascii_lowercase();
    let is_device_name_frame = lower_hex.starts_with("00 1d cc 08 01 01")
        || lower_hex.starts_with("00 1d cd 08 01 01")
        || lower_hex.starts_with("00 1d cc 18 01 01")
        || lower_hex.starts_with("00 1d cd 18 01 01");

    if is_device_name_frame {
        let prefix: String = out
            .hex
            .split_whitespace()
            .take(6)
            .collect::<Vec<_>>()
            .join(" ");
        out.hex = format!("{prefix} <REDACTED_DEVICE_NAME>");
    }
    out
}

/// Export a human-readable, anonymized protocol capture log suitable for GitHub issues.
pub fn format_anonymized_trace_log(
    entries: &[TraceEntry],
    model: &str,
    driver_id: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str("# DacPilot Protocol Inspector Capture (Anonymized)\n");
    out.push_str(&format!("# Model: {model}\n"));
    if let Some(id) = driver_id {
        out.push_str(&format!("# Driver: {id}\n"));
    }
    out.push_str(&format!("# Frames: {}\n\n", entries.len()));

    for entry in entries {
        let clean = anonymize_trace_entry(entry);
        let dir = match clean.direction {
            TraceDirection::Tx => "TX",
            TraceDirection::Rx => "RX",
        };
        let tr = match clean.transport {
            TransportKind::Ble => "BLE",
            TransportKind::UsbHid => "USB",
            TransportKind::Spp => "SPP",
        };
        out.push_str(&format!(
            "[{:013}] #{:04} {tr} {dir} | {:24} | {}\n",
            clean.timestamp_ms, clean.seq, clean.summary, clean.hex
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anonymizes_device_name_frames_while_preserving_other_frames() {
        let name_rx = TraceEntry {
            seq: 1,
            timestamp_ms: 1_700_000_000_000,
            transport: TransportKind::Ble,
            direction: TraceDirection::Rx,
            summary: "GAIA_V3_4 RSP".into(),
            hex: "00 1d cd 08 01 01 ff 0a 4d 79 20 44 65 76 69 63".into(),
        };
        let bat_rx = TraceEntry {
            seq: 2,
            timestamp_ms: 1_700_000_000_050,
            transport: TransportKind::Ble,
            direction: TraceDirection::Rx,
            summary: "GAIA_V3_4 RSP".into(),
            hex: "00 1d cd 00 03 01 50".into(),
        };

        let log = format_anonymized_trace_log(&[name_rx, bat_rx], "FiiO BTR17", Some("fiio-btr17"));
        assert!(log.contains("00 1d cd 08 01 01 <REDACTED_DEVICE_NAME>"));
        assert!(!log.contains("4d 79 20 44"));
        assert!(log.contains("00 1d cd 00 03 01 50"));
    }
}
