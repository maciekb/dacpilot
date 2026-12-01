use std::f64::consts::PI;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::device::{PeqBand, PeqFilterType};

pub const DEFAULT_PEQ_SAMPLE_RATE: f64 = 48_000.0;
pub const BTR17_MAX_PEQ_BANDS: usize = 10;

/// Default 10-band graphic frequencies on FiiO BTR17.
pub const BTR17_DEFAULT_FREQS: [u16; BTR17_MAX_PEQ_BANDS] =
    [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiquadCoeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResponsePoint {
    pub freq_hz: f64,
    pub db: f64,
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
    #[error("invalid JSON profile: {0}")]
    InvalidJson(String),
}

/// Build default flat 10-band PEQ table matching BTR17 factory defaults.
pub fn default_flat_bands() -> Vec<PeqBand> {
    BTR17_DEFAULT_FREQS
        .iter()
        .enumerate()
        .map(|(i, &freq_hz)| PeqBand {
            index: i as u8,
            freq_hz,
            gain_db: 0.0,
            q: 0.71,
            filter_type: PeqFilterType::Pk,
        })
        .collect()
}

/// Compute normalized RBJ Audio EQ Cookbook biquad coefficients for a single PEQ band.
pub fn biquad_coeffs(band: &PeqBand, sample_rate: f64) -> BiquadCoeffs {
    let gain = band.gain_db as f64;
    if gain.abs() < 1e-4 {
        return BiquadCoeffs {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        };
    }

    let sr = sample_rate.max(8_000.0);
    let fc = (band.freq_hz as f64).clamp(10.0, sr * 0.49);
    let q = (band.q as f64).clamp(0.1, 20.0);
    let a = 10.0_f64.powf(gain / 40.0);
    let w0 = 2.0 * PI * fc / sr;
    let cos_w0 = w0.cos();
    let sin_w0 = w0.sin();
    let alpha = sin_w0 / (2.0 * q);

    let (b0, b1, b2, a0, a1, a2) = match band.filter_type {
        PeqFilterType::Pk => (
            1.0 + alpha * a,
            -2.0 * cos_w0,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w0,
            1.0 - alpha / a,
        ),
        PeqFilterType::Lsc => {
            let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
            (
                a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
            )
        }
        PeqFilterType::Hsc => {
            let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
            (
                a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
            )
        }
    };

    BiquadCoeffs {
        b0: b0 / a0,
        b1: b1 / a0,
        b2: b2 / a0,
        a1: a1 / a0,
        a2: a2 / a0,
    }
}

/// Evaluate exact frequency response magnitude (in dB) of a biquad at `freq_hz`.
pub fn biquad_magnitude_db(c: &BiquadCoeffs, freq_hz: f64, sample_rate: f64) -> f64 {
    let w = 2.0 * PI * freq_hz / sample_rate.max(8_000.0);
    let cos_w = w.cos();
    let cos_2w = (2.0 * w).cos();
    let sin_w = w.sin();
    let sin_2w = (2.0 * w).sin();

    let num_re = c.b0 + c.b1 * cos_w + c.b2 * cos_2w;
    let num_im = -(c.b1 * sin_w + c.b2 * sin_2w);
    let den_re = 1.0 + c.a1 * cos_w + c.a2 * cos_2w;
    let den_im = -(c.a1 * sin_w + c.a2 * sin_2w);

    let mag_sq = (num_re * num_re + num_im * num_im) / (den_re * den_re + den_im * den_im).max(1e-24);
    10.0 * mag_sq.max(1e-24).log10()
}

pub fn band_magnitude_db(band: &PeqBand, freq_hz: f64, sample_rate: f64) -> f64 {
    let coeffs = biquad_coeffs(band, sample_rate);
    biquad_magnitude_db(&coeffs, freq_hz, sample_rate)
}

/// Compute log-spaced combined PEQ response curve from 20 Hz to 20 kHz.
pub fn combined_response_curve(
    bands: &[PeqBand],
    master_gain_db: f32,
    sample_rate: f64,
    num_points: usize,
) -> Vec<ResponsePoint> {
    let count = num_points.max(2);
    let coeffs: Vec<BiquadCoeffs> = bands.iter().map(|b| biquad_coeffs(b, sample_rate)).collect();
    let f_min = 20.0_f64;
    let f_max = 20_000.0_f64;
    let log_min = f_min.ln();
    let log_max = f_max.ln();

    (0..count)
        .map(|i| {
            let t = (i as f64) / ((count - 1) as f64);
            let freq_hz = (log_min + t * (log_max - log_min)).exp();
            let sum_db: f64 = coeffs
                .iter()
                .map(|c| biquad_magnitude_db(c, freq_hz, sample_rate))
                .sum();
            ResponsePoint {
                freq_hz,
                db: sum_db + (master_gain_db as f64),
            }
        })
        .collect()
}

/// Parse an AutoEQ / EqualizerAPO `.txt` profile into up to 10 BTR17-compatible PEQ bands.
///
/// Supported lines:
/// - `Preamp: -4.2 dB`
/// - `Filter 1: ON PK Fc 105 Hz Gain 3.2 dB Q 0.70`
/// - `Filter 2: ON LSC Fc 85 Hz Gain 2.5 dB Q 0.71` (`LS` / `LSC` / `LowShelf`, `HS` / `HSC` / `HighShelf`)
/// - `Filter N: OFF ...` (ignored)
pub fn parse_autoeq_txt(text: &str, name: impl Into<String>) -> Result<PeqProfileData, PeqParseError> {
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
            if parsed_bands.len() < BTR17_MAX_PEQ_BANDS {
                let idx = parsed_bands.len() as u8;
                parsed_bands.push(PeqBand {
                    index: idx,
                    freq_hz: f,
                    gain_db: (g * 10.0).round() / 10.0,
                    q: (q.unwrap_or(0.71) * 100.0).round() / 100.0,
                    filter_type,
                });
            }
        }
    }

    if parsed_bands.is_empty() {
        return Err(PeqParseError::EmptyFilters);
    }

    // Pad unused slots with flat bands so all 10 hardware slots are cleanly overwritten on apply.
    while parsed_bands.len() < BTR17_MAX_PEQ_BANDS {
        let idx = parsed_bands.len();
        parsed_bands.push(PeqBand {
            index: idx as u8,
            freq_hz: BTR17_DEFAULT_FREQS[idx],
            gain_db: 0.0,
            q: 0.71,
            filter_type: PeqFilterType::Pk,
        });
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
    #[serde(alias = "band", alias = "id")]
    index: Option<u8>,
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
pub fn parse_peq_json(json: &str, fallback_name: impl Into<String>) -> Result<PeqProfileData, PeqParseError> {
    let raw: FlexibleJsonProfile =
        serde_json::from_str(json).map_err(|e| PeqParseError::InvalidJson(e.to_string()))?;
    if raw.bands.is_empty() {
        return Err(PeqParseError::EmptyFilters);
    }

    let mut bands: Vec<PeqBand> = raw
        .bands
        .into_iter()
        .take(BTR17_MAX_PEQ_BANDS)
        .enumerate()
        .map(|(i, b)| PeqBand {
            index: b.index.unwrap_or(i as u8),
            freq_hz: b.freq_hz.round().clamp(20.0, 20_000.0) as u16,
            gain_db: (b.gain_db.clamp(-12.0, 12.0) * 10.0).round() / 10.0,
            q: (b.q.unwrap_or(0.71).clamp(0.1, 20.0) * 100.0).round() / 100.0,
            filter_type: b
                .filter_type
                .map(FilterTypeWire::into_filter_type)
                .unwrap_or(PeqFilterType::Pk),
        })
        .collect();

    // Ensure sequential 0..10 indices for BTR17
    for (i, b) in bands.iter_mut().enumerate() {
        b.index = i as u8;
    }
    while bands.len() < BTR17_MAX_PEQ_BANDS {
        let idx = bands.len();
        bands.push(PeqBand {
            index: idx as u8,
            freq_hz: BTR17_DEFAULT_FREQS[idx],
            gain_db: 0.0,
            q: 0.71,
            filter_type: PeqFilterType::Pk,
        });
    }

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
    fn biquad_pk_lsc_hsc_responses_match_expected_gains() {
        let pk = PeqBand {
            index: 0,
            freq_hz: 1000,
            gain_db: 6.0,
            q: 1.41,
            filter_type: PeqFilterType::Pk,
        };
        assert!((band_magnitude_db(&pk, 1000.0, DEFAULT_PEQ_SAMPLE_RATE) - 6.0).abs() < 0.05);
        assert!(band_magnitude_db(&pk, 20.0, DEFAULT_PEQ_SAMPLE_RATE).abs() < 0.05);
        assert!(band_magnitude_db(&pk, 20_000.0, DEFAULT_PEQ_SAMPLE_RATE).abs() < 0.15);

        let lsc = PeqBand {
            index: 1,
            freq_hz: 100,
            gain_db: 6.0,
            q: 0.71,
            filter_type: PeqFilterType::Lsc,
        };
        assert!((band_magnitude_db(&lsc, 20.0, DEFAULT_PEQ_SAMPLE_RATE) - 6.0).abs() < 0.25);
        assert!(band_magnitude_db(&lsc, 10_000.0, DEFAULT_PEQ_SAMPLE_RATE).abs() < 0.05);

        let hsc = PeqBand {
            index: 2,
            freq_hz: 6000,
            gain_db: -6.0,
            q: 0.71,
            filter_type: PeqFilterType::Hsc,
        };
        assert!(band_magnitude_db(&hsc, 50.0, DEFAULT_PEQ_SAMPLE_RATE).abs() < 0.05);
        assert!((band_magnitude_db(&hsc, 18_000.0, DEFAULT_PEQ_SAMPLE_RATE) + 6.0).abs() < 0.4);

        let curve = combined_response_curve(&default_flat_bands(), -3.5, DEFAULT_PEQ_SAMPLE_RATE, 64);
        assert_eq!(curve.len(), 64);
        assert!((curve[0].freq_hz - 20.0).abs() < 0.01);
        assert!((curve[63].freq_hz - 20_000.0).abs() < 0.5);
        assert!(curve.iter().all(|p| (p.db + 3.5).abs() < 0.01));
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
        assert_eq!(prof.bands.len(), 10);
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
        assert_eq!(prof.bands.len(), 10);
        assert_eq!(prof.bands[0].filter_type, PeqFilterType::Lsc);
        assert_eq!(prof.bands[1].freq_hz, 2000);

        let out = export_peq_json(&prof).unwrap();
        let reparsed = parse_peq_json(&out, "Fallback").unwrap();
        assert_eq!(reparsed, prof);
    }
}
