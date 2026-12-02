use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::device::{PeqBand, PeqFilterType};

pub const BTR17_MAX_PEQ_BANDS: usize = 10;

/// Default 10-band graphic frequencies on FiiO BTR17.
pub const BTR17_DEFAULT_FREQS: [u16; BTR17_MAX_PEQ_BANDS] =
    [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsbSlotCurve {
    pub slot: u8,
    pub master_gain_db: f32,
    pub bands: Vec<PeqBand>,
}

impl UsbSlotCurve {
    /// Compare complete BTR17 curves at USB wire resolution (0.1 dB, 1 Hz, 0.01 Q).
    pub fn matches(&self, actual: &Self) -> bool {
        let tenths = |n: f32| (n * 10.0).round();
        let hundredths = |n: f32| (n * 100.0).round();
        self.slot == actual.slot
            && self.bands.len() == BTR17_MAX_PEQ_BANDS
            && actual.bands.len() == BTR17_MAX_PEQ_BANDS
            && tenths(self.master_gain_db) == tenths(actual.master_gain_db)
            && self.bands.iter().zip(&actual.bands).all(|(draft, live)| {
                draft.index == live.index
                    && draft.freq_hz == live.freq_hz
                    && draft.filter_type == live.filter_type
                    && tenths(draft.gain_db) == tenths(live.gain_db)
                    && hundredths(draft.q) == hundredths(live.q)
            })
    }
}

/// Portable PEQ preset structure used for AutoEQ `.txt` and `fiiocontrol-oss` JSON import/export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeqProfileData {
    pub name: String,
    pub preamp_db: f32,
    pub bands: Vec<PeqBand>,
}

#[derive(Debug, Error)]
pub enum PeqParseError {
    #[error("no valid PEQ filters found")]
    EmptyFilters,
    #[error("too many PEQ bands for the profile format")]
    TooManyBands,
    #[error("invalid JSON profile: {0}")]
    InvalidJson(String),
}

/// Build default flat 10-band PEQ table matching BTR17 factory defaults.
pub fn default_flat_bands() -> Vec<PeqBand> {
    default_flat_bands_for_count(BTR17_MAX_PEQ_BANDS as u8)
}

/// Build default flat PEQ bands for an arbitrary driver band count (e.g. 5, 10, 20).
pub fn default_flat_bands_for_count(count: u8) -> Vec<PeqBand> {
    let n = usize::from(count);
    if n == BTR17_MAX_PEQ_BANDS {
        return BTR17_DEFAULT_FREQS
            .iter()
            .enumerate()
            .map(|(i, &freq_hz)| PeqBand {
                index: i as u8,
                freq_hz,
                gain_db: 0.0,
                q: 0.71,
                filter_type: PeqFilterType::Pk,
            })
            .collect();
    }
    let min_log = 32.0_f64.ln();
    let max_log = 16_000.0_f64.ln();
    (0..n)
        .map(|i| {
            let t = if n == 1 {
                0.5
            } else {
                (i as f64) / ((n - 1) as f64)
            };
            let freq_hz = (min_log + t * (max_log - min_log)).exp().round() as u16;
            PeqBand {
                index: i as u8,
                freq_hz: freq_hz.clamp(20, 20_000),
                gain_db: 0.0,
                q: 0.71,
                filter_type: PeqFilterType::Pk,
            }
        })
        .collect()
}

/// Parse an AutoEQ / EqualizerAPO `.txt` profile without assuming a target device layout.
///
/// Supported lines:
/// - `Preamp: -4.2 dB`
/// - `Filter 1: ON PK Fc 105 Hz Gain 3.2 dB Q 0.70`
/// - `Filter 2: ON LSC Fc 85 Hz Gain 2.5 dB Q 0.71` (`LS` / `LSC` / `LowShelf`, `HS` / `HSC` / `HighShelf`)
/// - `Filter N: OFF ...` (ignored)
pub fn parse_autoeq_txt(
    text: &str,
    name: impl Into<String>,
) -> Result<PeqProfileData, PeqParseError> {
    let mut preamp_db: f32 = 0.0;
    let mut parsed_bands: Vec<PeqBand> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }

        let lower = line.to_ascii_lowercase();
        if lower.starts_with("preamp:") {
            if let Some(val) = line
                .split_once(':')
                .and_then(|(_, rest)| extract_first_f32(rest))
            {
                preamp_db = val.clamp(-24.0, 12.0);
            }
            continue;
        }

        if !lower.starts_with("filter") {
            continue;
        }
        let Some((_, rest)) = line.split_once(':') else {
            continue;
        };
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.len() < 2 {
            continue;
        }

        let enabled = tokens[0].eq_ignore_ascii_case("ON");
        if !enabled {
            continue;
        }

        let filter_type = match tokens[1].to_ascii_uppercase().as_str() {
            "PK" | "PEQ" | "PEAKING" => PeqFilterType::Pk,
            "LSC" | "LS" | "LSQ" | "LOWSHELF" => PeqFilterType::Lsc,
            "HSC" | "HS" | "HSQ" | "HIGHSHELF" => PeqFilterType::Hsc,
            "NONE" => continue,
            _ => PeqFilterType::Pk,
        };

        let mut freq_hz: Option<u16> = None;
        let mut gain_db: Option<f32> = None;
        let mut q: Option<f32> = None;

        let mut i = 2;
        while i + 1 < tokens.len() {
            match tokens[i].to_ascii_lowercase().as_str() {
                "fc" => {
                    if let Some(v) = parse_f32_token(tokens[i + 1]) {
                        freq_hz = Some(v.round().clamp(20.0, 20_000.0) as u16);
                    }
                    i += 2;
                }
                "gain" => {
                    if let Some(v) = parse_f32_token(tokens[i + 1]) {
                        gain_db = Some(v.clamp(-12.0, 12.0));
                    }
                    i += 2;
                }
                "q" => {
                    if let Some(v) = parse_f32_token(tokens[i + 1]) {
                        q = Some(v.clamp(0.1, 20.0));
                    }
                    i += 2;
                }
                _ => i += 1,
            }
        }

        if let (Some(f), Some(g)) = (freq_hz, gain_db) {
            let index =
                u8::try_from(parsed_bands.len()).map_err(|_| PeqParseError::TooManyBands)?;
            parsed_bands.push(PeqBand {
                index,
                freq_hz: f,
                gain_db: (g * 10.0).round() / 10.0,
                q: (q.unwrap_or(0.71) * 100.0).round() / 100.0,
                filter_type,
            });
        }
    }

    if parsed_bands.is_empty() {
        return Err(PeqParseError::EmptyFilters);
    }

    Ok(PeqProfileData {
        name: name.into(),
        preamp_db: (preamp_db * 10.0).round() / 10.0,
        bands: parsed_bands,
    })
}

/// Export a PEQ profile to AutoEQ / EqualizerAPO `.txt` format.
pub fn export_autoeq_txt(profile: &PeqProfileData) -> String {
    let mut out = String::new();
    out.push_str(&format!("Preamp: {:.1} dB\n", profile.preamp_db));
    for (idx, b) in profile.bands.iter().enumerate() {
        let ftype = match b.filter_type {
            PeqFilterType::Pk => "PK",
            PeqFilterType::Lsc => "LSC",
            PeqFilterType::Hsc => "HSC",
        };
        out.push_str(&format!(
            "Filter {}: ON {} Fc {} Hz Gain {:.1} dB Q {:.2}\n",
            idx + 1,
            ftype,
            b.freq_hz,
            b.gain_db,
            b.q
        ));
    }
    out
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum FilterTypeWire {
    Code(u8),
    Name(String),
}

impl FilterTypeWire {
    fn into_filter_type(self) -> PeqFilterType {
        match self {
            Self::Code(v) => PeqFilterType::try_from(v).unwrap_or(PeqFilterType::Pk),
            Self::Name(s) => match s.to_ascii_uppercase().as_str() {
                "LSC" | "LS" | "LOWSHELF" => PeqFilterType::Lsc,
                "HSC" | "HS" | "HIGHSHELF" => PeqFilterType::Hsc,
                _ => PeqFilterType::Pk,
            },
        }
    }
}

#[derive(Debug, Deserialize)]
struct FlexibleJsonBand {
    #[serde(alias = "frequency", alias = "freq", alias = "fc")]
    freq_hz: f32,
    #[serde(alias = "gain")]
    gain_db: f32,
    #[serde(alias = "Q")]
    q: Option<f32>,
    #[serde(alias = "type", alias = "filterType")]
    filter_type: Option<FilterTypeWire>,
}

#[derive(Debug, Deserialize)]
struct FlexibleJsonProfile {
    name: Option<String>,
    #[serde(alias = "masterGain", alias = "master_gain_db", alias = "preamp")]
    preamp_db: Option<f32>,
    #[serde(alias = "filters", alias = "peq_bands")]
    bands: Vec<FlexibleJsonBand>,
}

/// Parse a `fiiocontrol-oss` or DacPilot JSON PEQ profile.
pub fn parse_peq_json(
    json: &str,
    fallback_name: impl Into<String>,
) -> Result<PeqProfileData, PeqParseError> {
    let raw: FlexibleJsonProfile =
        serde_json::from_str(json).map_err(|e| PeqParseError::InvalidJson(e.to_string()))?;
    if raw.bands.is_empty() {
        return Err(PeqParseError::EmptyFilters);
    }

    if raw.bands.len() > usize::from(u8::MAX) + 1 {
        return Err(PeqParseError::TooManyBands);
    }
    // The portable JSON format uses array order, including for older numbered filters.
    let bands: Vec<PeqBand> = raw
        .bands
        .into_iter()
        .enumerate()
        .map(|(i, b)| PeqBand {
            index: i as u8,
            freq_hz: b.freq_hz.round().clamp(20.0, 20_000.0) as u16,
            gain_db: (b.gain_db.clamp(-12.0, 12.0) * 10.0).round() / 10.0,
            q: (b.q.unwrap_or(0.71).clamp(0.1, 20.0) * 100.0).round() / 100.0,
            filter_type: b
                .filter_type
                .map(FilterTypeWire::into_filter_type)
                .unwrap_or(PeqFilterType::Pk),
        })
        .collect();

    Ok(PeqProfileData {
        name: raw
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| fallback_name.into()),
        preamp_db: (raw.preamp_db.unwrap_or(0.0).clamp(-24.0, 12.0) * 10.0).round() / 10.0,
        bands,
    })
}

/// Export a PEQ profile to JSON compatible with both `fiiocontrol-oss` and DacPilot.
pub fn export_peq_json(profile: &PeqProfileData) -> Result<String, PeqParseError> {
    #[derive(Serialize)]
    struct ExportBand<'a> {
        index: u8,
        frequency: u16,
        gain: f32,
        q: f32,
        #[serde(rename = "type")]
        filter_type: &'a str,
    }
    #[derive(Serialize)]
    struct ExportProfile<'a> {
        name: &'a str,
        #[serde(rename = "masterGain")]
        master_gain: f32,
        bands: Vec<ExportBand<'a>>,
    }

    let payload = ExportProfile {
        name: &profile.name,
        master_gain: profile.preamp_db,
        bands: profile
            .bands
            .iter()
            .map(|b| ExportBand {
                index: b.index,
                frequency: b.freq_hz,
                gain: b.gain_db,
                q: b.q,
                filter_type: match b.filter_type {
                    PeqFilterType::Pk => "PK",
                    PeqFilterType::Lsc => "LSC",
                    PeqFilterType::Hsc => "HSC",
                },
            })
            .collect(),
    };

    serde_json::to_string_pretty(&payload).map_err(|e| PeqParseError::InvalidJson(e.to_string()))
}

fn parse_f32_token(tok: &str) -> Option<f32> {
    let cleaned = tok.replace(',', ".");
    cleaned.parse::<f32>().ok()
}

fn extract_first_f32(s: &str) -> Option<f32> {
    s.split_whitespace().find_map(parse_f32_token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_flat_bands_scales_for_arbitrary_band_counts() {
        let b10 = default_flat_bands_for_count(10);
        assert_eq!(b10.len(), 10);
        assert_eq!(b10[0].freq_hz, 32);
        assert_eq!(b10[9].freq_hz, 16_000);

        let b5 = default_flat_bands_for_count(5);
        assert_eq!(b5.len(), 5);
        assert_eq!(b5[0].freq_hz, 32);
        assert_eq!(b5[4].freq_hz, 16_000);
        assert!(b5.windows(2).all(|w| w[0].freq_hz < w[1].freq_hz));

        let b20 = default_flat_bands_for_count(20);
        assert_eq!(b20.len(), 20);
        assert!(b20.windows(2).all(|w| w[0].freq_hz < w[1].freq_hz));
    }

    #[test]
    fn autoeq_txt_parse_and_roundtrip() {
        let sample = "\
Preamp: -4.2 dB
Filter 1: ON LSC Fc 105 Hz Gain 3.5 dB Q 0.71
Filter 2: ON PK Fc 1000 Hz Gain -2.3 dB Q 2.15
Filter 3: OFF PK Fc 3000 Hz Gain 5.0 dB Q 1.00
Filter 4: ON HSC Fc 8000 Hz Gain -1.5 dB Q 0.70
";
        let prof = parse_autoeq_txt(sample, "HD600 Harman").unwrap();
        assert_eq!(prof.name, "HD600 Harman");
        assert!((prof.preamp_db + 4.2).abs() < 0.01);
        assert_eq!(prof.bands.len(), 3);
        assert_eq!(prof.bands[0].filter_type, PeqFilterType::Lsc);
        assert_eq!(prof.bands[0].freq_hz, 105);
        assert!((prof.bands[0].gain_db - 3.5).abs() < 0.01);
        assert_eq!(prof.bands[1].freq_hz, 1000);
        assert!((prof.bands[1].gain_db + 2.3).abs() < 0.01);
        // Filter 3 was OFF so band 2 is the HSC filter
        assert_eq!(prof.bands[2].filter_type, PeqFilterType::Hsc);
        assert_eq!(prof.bands[2].freq_hz, 8000);

        let exported = export_autoeq_txt(&prof);
        let reparsed = parse_autoeq_txt(&exported, "Roundtrip").unwrap();
        assert_eq!(reparsed.preamp_db, prof.preamp_db);
        assert_eq!(reparsed.bands, prof.bands);
    }

    #[test]
    fn fiiocontrol_json_parse_and_roundtrip() {
        let json = r#"{
            "name": "Arya Stealth",
            "masterGain": -2.5,
            "bands": [
                { "frequency": 80, "gain": 3.0, "q": 0.71, "type": "LSC" },
                { "frequency": 2000, "gain": 2.0, "q": 1.8, "type": "PK" }
            ]
        }"#;
        let prof = parse_peq_json(json, "Fallback").unwrap();
        assert_eq!(prof.name, "Arya Stealth");
        assert!((prof.preamp_db + 2.5).abs() < 0.01);
        assert_eq!(prof.bands.len(), 2);
        assert_eq!(prof.bands[0].filter_type, PeqFilterType::Lsc);
        assert_eq!(prof.bands[1].freq_hz, 2000);

        let out = export_peq_json(&prof).unwrap();
        let reparsed = parse_peq_json(&out, "Fallback").unwrap();
        assert_eq!(reparsed, prof);
    }
}
