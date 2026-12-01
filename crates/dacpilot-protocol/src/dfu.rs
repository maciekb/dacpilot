use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DFU_HEADER_MAGIC: &[u8; 8] = b"APPUHDR5";
pub const DFU_PARTDATA_MAGIC: &[u8; 8] = b"PARTDATA";

#[derive(Debug, Error)]
pub enum DfuInspectError {
    #[error("firmware image is empty or too small ({0} bytes)")]
    TooSmall(usize),
    #[error("APPUHDR5 header magic not found in firmware image")]
    MissingHeaderMagic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DfuPartition {
    pub index: usize,
    pub partition_type: u16,
    pub offset: usize,
    pub length: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DfuReport {
    pub magic: String,
    pub header_offset: usize,
    pub file_size: usize,
    pub sha256_hex: String,
    pub header_id: Option<String>,
    pub soc_hint: Option<String>,
    pub fiio_version: Option<String>,
    pub build_dates: Vec<String>,
    pub partitions: Vec<DfuPartition>,
    pub detected_dsp_codecs: Vec<String>,
}

/// Strictly read-only inspection of a Qualcomm ADK / FiiO `APPUHDR5` DFU firmware binary.
pub fn inspect_dfu_image(data: &[u8]) -> Result<DfuReport, DfuInspectError> {
    if data.len() < 16 {
        return Err(DfuInspectError::TooSmall(data.len()));
    }

    let header_offset = find_subslice(data, DFU_HEADER_MAGIC)
        .ok_or(DfuInspectError::MissingHeaderMagic)?;

    let sha256_hex = sha256_hex(data);
    let header_id = parse_header_id(&data[header_offset..]);
    let partitions = parse_partitions(data);
    let strings = extract_printable_strings(data, 4, 8192);

    let soc_hint = detect_soc_hint(&strings, header_id.as_deref());
    let fiio_version = detect_fiio_version(&strings);
    let build_dates = detect_build_dates(&strings);
    let detected_dsp_codecs = detect_dsp_codecs(&strings);

    Ok(DfuReport {
        magic: "APPUHDR5".into(),
        header_offset,
        file_size: data.len(),
        sha256_hex,
        header_id,
        soc_hint,
        fiio_version,
        build_dates,
        partitions,
        detected_dsp_codecs,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_header_id(hdr: &[u8]) -> Option<String> {
    // APPUHDR5 header layout: [8B magic][4B BE length][8B ASCII ID string ...]
    if hdr.len() < 20 {
        return None;
    }
    let id_slice = &hdr[12..20];
    let s: String = id_slice
        .iter()
        .take_while(|&&b| (0x20..=0x7e).contains(&b))
        .map(|&b| b as char)
        .collect();
    let trimmed = s.trim();
    if trimmed.len() >= 3 {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn parse_partitions(data: &[u8]) -> Vec<DfuPartition> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while cursor + 16 <= data.len() {
        let Some(rel) = find_subslice(&data[cursor..], DFU_PARTDATA_MAGIC) else {
            break;
        };
        let off = cursor + rel;
        if off + 16 <= data.len() {
            let len = u32::from_be_bytes([
                data[off + 8],
                data[off + 9],
                data[off + 10],
                data[off + 11],
            ]);
            let part_type = u16::from_be_bytes([data[off + 12], data[off + 13]]);
            let index = out.len();
            out.push(DfuPartition {
                index,
                partition_type: part_type,
                offset: off,
                length: len,
            });
            // Advance past header (and payload if sane, otherwise by 16B to avoid skipping nested markers)
            let step = if (len as usize) > 0 && off + 12 + (len as usize) <= data.len() {
                12 + (len as usize)
            } else {
                16
            };
            cursor = off + step;
        } else {
            break;
        }
    }
    out
}

fn extract_printable_strings(data: &[u8], min_len: usize, max_count: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;

    for (i, &b) in data.iter().enumerate() {
        if (0x20..=0x7e).contains(&b) {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            if i - s >= min_len {
                if let Ok(text) = std::str::from_utf8(&data[s..i]) {
                    out.push(text.to_string());
                    if out.len() >= max_count {
                        return out;
                    }
                }
            }
        }
    }
    if let Some(s) = start {
        if data.len() - s >= min_len {
            if let Ok(text) = std::str::from_utf8(&data[s..]) {
                out.push(text.to_string());
            }
        }
    }
    out
}

fn detect_soc_hint(strings: &[String], header_id: Option<&str>) -> Option<String> {
    const SOC_PATTERNS: &[(&str, &str)] = &[
        ("QCC5181", "Qualcomm QCC5181 (Mora)"),
        ("QCC518", "Qualcomm QCC518x (Mora)"),
        ("QCC517", "Qualcomm QCC517x"),
        ("QCC514", "Qualcomm QCC514x"),
        ("QCC512", "Qualcomm QCC512x"),
        ("QCC308", "Qualcomm QCC308x"),
        ("QCC307", "Qualcomm QCC307x"),
        ("MORA", "Qualcomm QCC518x (Mora)"),
    ];
    if let Some(id) = header_id {
        let up = id.to_ascii_uppercase();
        for (pat, label) in SOC_PATTERNS {
            if up.contains(pat) {
                return Some((*label).to_string());
            }
        }
    }
    for s in strings {
        let up = s.to_ascii_uppercase();
        for (pat, label) in SOC_PATTERNS {
            if up.contains(pat) {
                return Some((*label).to_string());
            }
        }
    }
    None
}

fn detect_fiio_version(strings: &[String]) -> Option<String> {
    for s in strings {
        let up = s.to_ascii_uppercase();
        if (up.contains("FIIO") || up.contains("BTR17") || up.contains("BTR15"))
            && (up.contains("V1.") || up.contains("V2.") || up.contains("V3."))
        {
            return Some(s.trim().to_string());
        }
    }
    for s in strings {
        let trimmed = s.trim();
        let bytes = trimmed.as_bytes();
        if bytes.len() >= 4
            && (bytes[0] == b'v' || bytes[0] == b'V')
            && bytes[1].is_ascii_digit()
            && bytes[2] == b'.'
            && bytes[3].is_ascii_digit()
        {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn detect_build_dates(strings: &[String]) -> Vec<String> {
    let mut dates = BTreeSet::new();
    for s in strings {
        let bytes = s.as_bytes();
        // Match ISO dates YYYY-MM-DD (2020..2039)
        if bytes.len() >= 10 {
            for i in 0..=bytes.len() - 10 {
                let slice = &bytes[i..i + 10];
                if slice[0] == b'2'
                    && slice[1] == b'0'
                    && (slice[2] == b'2' || slice[2] == b'3')
                    && slice[3].is_ascii_digit()
                    && slice[4] == b'-'
                    && slice[5].is_ascii_digit()
                    && slice[6].is_ascii_digit()
                    && slice[7] == b'-'
                    && slice[8].is_ascii_digit()
                    && slice[9].is_ascii_digit()
                {
                    if let Ok(d) = std::str::from_utf8(slice) {
                        dates.insert(d.to_string());
                    }
                }
            }
        }
    }
    dates.into_iter().take(12).collect()
}

fn detect_dsp_codecs(strings: &[String]) -> Vec<String> {
    const CODEC_PATTERNS: &[(&str, &str)] = &[
        ("APTX_ADAPTIVE", "aptX Adaptive"),
        ("APTX ADAPTIVE", "aptX Adaptive"),
        ("APTX_LOSSLESS", "aptX Lossless"),
        ("APTX LOSSLESS", "aptX Lossless"),
        ("APTX_HD", "aptX-HD"),
        ("APTX HD", "aptX-HD"),
        ("APTX_CLASSIC", "aptX"),
        ("APTX", "aptX"),
        ("LDAC", "LDAC"),
        ("LHDC", "LHDC"),
        ("LC3", "LC3"),
        ("AAC", "AAC"),
        ("SBC", "SBC"),
        ("PEQ", "PEQ DSP"),
        ("MQA", "MQA"),
    ];

    let mut found = BTreeSet::new();
    for s in strings {
        let up = s.to_ascii_uppercase();
        for (pat, label) in CODEC_PATTERNS {
            if up.contains(pat) {
                found.insert((*label).to_string());
            }
        }
    }
    found.into_iter().collect()
}

/// Pure FIPS 180-4 SHA-256 implementation (zero external crate dependencies).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (blocks, _) = padded.as_chunks::<64>();
    for chunk in blocks {
        let mut w = [0u32; 64];
        let (words, _) = chunk.as_chunks::<4>();
        for (i, word) in words.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        hex.push_str(&format!("{word:08x}"));
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn inspects_synthetic_appuhdr5_image_read_only() {
        let mut img = Vec::new();
        img.extend_from_slice(b"APPUHDR5");
        img.extend_from_slice(&28u32.to_be_bytes());
        img.extend_from_slice(b"QCC5181 ");
        img.extend_from_slice(&[0u8; 8]);

        // Partition 0
        let p0_payload = b"\x00\x01FIIO BTR17 v1.28\0build 2026-03-12\0";
        img.extend_from_slice(b"PARTDATA");
        img.extend_from_slice(&(p0_payload.len() as u32).to_be_bytes());
        img.extend_from_slice(p0_payload);

        // Partition 1 (ro_fs with DSP codecs)
        let p1_payload = b"\x00\x05ro_fs/ldac.dkcs\0aptx_lossless\0lc3_dec\0peq_v2\0";
        img.extend_from_slice(b"PARTDATA");
        img.extend_from_slice(&(p1_payload.len() as u32).to_be_bytes());
        img.extend_from_slice(p1_payload);

        let report = inspect_dfu_image(&img).unwrap();
        assert_eq!(report.magic, "APPUHDR5");
        assert_eq!(report.header_offset, 0);
        assert_eq!(report.header_id.as_deref(), Some("QCC5181"));
        assert_eq!(report.soc_hint.as_deref(), Some("Qualcomm QCC5181 (Mora)"));
        assert_eq!(report.fiio_version.as_deref(), Some("FIIO BTR17 v1.28"));
        assert_eq!(report.build_dates, vec!["2026-03-12"]);
        assert_eq!(report.partitions.len(), 2);
        assert!(report.detected_dsp_codecs.contains(&"LDAC".to_string()));
        assert!(report
            .detected_dsp_codecs
            .contains(&"aptX Lossless".to_string()));
        assert!(report.detected_dsp_codecs.contains(&"LC3".to_string()));
        assert!(report.detected_dsp_codecs.contains(&"PEQ DSP".to_string()));
        assert_eq!(report.sha256_hex.len(), 64);
    }

    #[test]
    fn rejects_non_dfu_payload() {
        assert!(matches!(
            inspect_dfu_image(b"not a valid firmware file"),
            Err(DfuInspectError::MissingHeaderMagic)
        ));
    }
}
