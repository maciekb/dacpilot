use dacpilot_protocol::{DeviceDriver, UsbAudioFormat};

/// Default name fragments used to identify a FiiO BTR17 USB Audio endpoint in the OS mixer.
pub const BTR17_AUDIO_HINTS: &[&str] = &["BTR17", "FIIO"];

/// Query the host OS audio subsystem for the active USB Audio stream format of a FiiO BTR17.
pub fn query_btr17_usb_audio_format() -> Option<UsbAudioFormat> {
    query_usb_audio_format(BTR17_AUDIO_HINTS, Some((0x2972, 0x0088)))
}

/// Query the host OS audio subsystem using an active `DeviceDriver`'s hints and USB VID/PID.
pub fn query_usb_audio_format_for_driver(driver: &dyn DeviceDriver) -> Option<UsbAudioFormat> {
    query_usb_audio_format(driver.usb_audio_hints(), driver.usb_vid_pid())
}

/// Query the host OS audio subsystem for an output audio device matching any of `name_hints`
/// (case-insensitive, ordered by priority) or optional `(vid, pid)` on Linux ALSA.
pub fn query_usb_audio_format(
    name_hints: &[&str],
    usb_vid_pid: Option<(u16, u16)>,
) -> Option<UsbAudioFormat> {
    #[cfg(target_os = "macos")]
    {
        let _ = usb_vid_pid;
        macos::query(name_hints)
    }
    #[cfg(target_os = "linux")]
    {
        linux::query(name_hints, usb_vid_pid)
    }
    #[cfg(target_os = "windows")]
    {
        let _ = usb_vid_pid;
        windows_wasapi::query(name_hints)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (name_hints, usb_vid_pid);
        None
    }
}

/// Rank a device name against priority-ordered hints. Lower index = better match.
fn match_hint_rank(name: &str, hints: &[&str]) -> Option<usize> {
    let upper = name.to_ascii_uppercase();
    hints
        .iter()
        .position(|h| upper.contains(&h.to_ascii_uppercase()))
}

/// Parse ALSA `/proc/asound/card*/stream0` text for playback sample rate, bit depth, and channels.
/// Kept platform-independent so unit tests run on every OS.
pub fn parse_alsa_stream_info(content: &str, fallback_name: &str) -> Option<UsbAudioFormat> {
    let device_name = content
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name)
        .to_string();

    let mut in_playback = false;
    let mut momentary_rate: Option<u32> = None;
    let mut fallback_rate: Option<u32> = None;
    let mut bit_depth: Option<u16> = None;
    let mut channels: Option<u16> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.eq_ignore_ascii_case("Playback:") {
            in_playback = true;
            continue;
        }
        if line.eq_ignore_ascii_case("Capture:") {
            if in_playback {
                break;
            }
            continue;
        }
        if !in_playback {
            continue;
        }

        if let Some(rest) = line.strip_prefix("Momentary freq =") {
            if let Some(hz) = parse_leading_u32(rest) {
                momentary_rate = Some(hz);
            }
        } else if let Some(rest) = line.strip_prefix("Rates:") {
            if fallback_rate.is_none() {
                fallback_rate = parse_leading_u32(rest);
            }
        } else if let Some(rest) = line.strip_prefix("Format:") {
            if bit_depth.is_none() {
                bit_depth = parse_alsa_format_bits(rest.trim());
            }
        } else if let Some(rest) = line.strip_prefix("Channels:") {
            if channels.is_none() {
                channels = parse_leading_u32(rest).and_then(|v| u16::try_from(v).ok());
            }
        }
    }

    let sample_rate_hz = momentary_rate.or(fallback_rate)?;
    Some(UsbAudioFormat {
        device_name,
        sample_rate_hz,
        bit_depth,
        channels,
    })
}

fn parse_leading_u32(s: &str) -> Option<u32> {
    let trimmed = s.trim();
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn parse_alsa_format_bits(fmt: &str) -> Option<u16> {
    let upper = fmt.to_ascii_uppercase();
    if upper.contains("32") {
        Some(32)
    } else if upper.contains("24") {
        Some(24)
    } else if upper.contains("16") {
        Some(16)
    } else if upper.contains("DSD") {
        Some(1)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{c_char, c_void, CStr};
    use std::ptr;

    use dacpilot_protocol::UsbAudioFormat;

    use super::match_hint_rank;

    type OSStatus = i32;
    type AudioObjectID = u32;
    type AudioObjectPropertySelector = u32;
    type AudioObjectPropertyScope = u32;
    type AudioObjectPropertyElement = u32;
    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFStringEncoding = u32;

    const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectID = 1;
    const K_AUDIO_HARDWARE_PROPERTY_DEVICES: AudioObjectPropertySelector =
        u32::from_be_bytes(*b"dev#");
    const K_AUDIO_OBJECT_PROPERTY_NAME: AudioObjectPropertySelector =
        u32::from_be_bytes(*b"lnam");
    const K_AUDIO_DEVICE_PROPERTY_STREAMS: AudioObjectPropertySelector =
        u32::from_be_bytes(*b"stm#");
    const K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE: AudioObjectPropertySelector =
        u32::from_be_bytes(*b"nsrt");
    const K_AUDIO_STREAM_PROPERTY_PHYSICAL_FORMAT: AudioObjectPropertySelector =
        u32::from_be_bytes(*b"pft ");
    const K_AUDIO_STREAM_PROPERTY_VIRTUAL_FORMAT: AudioObjectPropertySelector =
        u32::from_be_bytes(*b"sfmt");

    const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: AudioObjectPropertyScope =
        u32::from_be_bytes(*b"glob");
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT: AudioObjectPropertyScope =
        u32::from_be_bytes(*b"outp");
    const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: AudioObjectPropertyElement = 0;

    const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioObjectPropertyAddress {
        m_selector: AudioObjectPropertySelector,
        m_scope: AudioObjectPropertyScope,
        m_element: AudioObjectPropertyElement,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AudioStreamBasicDescription {
        m_sample_rate: f64,
        m_format_id: u32,
        m_format_flags: u32,
        m_bytes_per_packet: u32,
        m_frames_per_packet: u32,
        m_bytes_per_frame: u32,
        m_channels_per_frame: u32,
        m_bits_per_channel: u32,
        m_reserved: u32,
    }

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyDataSize(
            in_object_id: AudioObjectID,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            out_data_size: *mut u32,
        ) -> OSStatus;

        fn AudioObjectGetPropertyData(
            in_object_id: AudioObjectID,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> OSStatus;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: CFStringEncoding,
        ) -> u8;
        fn CFRelease(cf: CFTypeRef);
    }

    fn get_device_ids() -> Vec<AudioObjectID> {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_HARDWARE_PROPERTY_DEVICES,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size: u32 = 0;
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr,
                0,
                ptr::null(),
                &mut size,
            )
        };
        if status != 0 || size == 0 {
            return Vec::new();
        }
        let count = (size as usize) / std::mem::size_of::<AudioObjectID>();
        let mut ids = vec![0u32; count];
        let status = unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr,
                0,
                ptr::null(),
                &mut size,
                ids.as_mut_ptr().cast(),
            )
        };
        if status != 0 {
            return Vec::new();
        }
        ids
    }

    fn get_device_name(device_id: AudioObjectID) -> Option<String> {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_OBJECT_PROPERTY_NAME,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut cf_str: CFStringRef = ptr::null();
        let mut size = std::mem::size_of::<CFStringRef>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                &addr,
                0,
                ptr::null(),
                &mut size,
                (&mut cf_str as *mut CFStringRef).cast(),
            )
        };
        if status != 0 || cf_str.is_null() {
            return None;
        }
        let mut buf = [0 as c_char; 512];
        let ok = unsafe {
            CFStringGetCString(
                cf_str,
                buf.as_mut_ptr(),
                buf.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
            )
        };
        unsafe { CFRelease(cf_str) };
        if ok == 0 {
            return None;
        }
        let name = unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .trim()
            .to_string();
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    fn get_output_streams(device_id: AudioObjectID) -> Vec<AudioObjectID> {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_DEVICE_PROPERTY_STREAMS,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size: u32 = 0;
        let status = unsafe {
            AudioObjectGetPropertyDataSize(device_id, &addr, 0, ptr::null(), &mut size)
        };
        if status != 0 || size == 0 {
            return Vec::new();
        }
        let count = (size as usize) / std::mem::size_of::<AudioObjectID>();
        let mut streams = vec![0u32; count];
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                &addr,
                0,
                ptr::null(),
                &mut size,
                streams.as_mut_ptr().cast(),
            )
        };
        if status != 0 {
            return Vec::new();
        }
        streams
    }

    fn get_nominal_sample_rate(device_id: AudioObjectID) -> Option<u32> {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut rate: f64 = 0.0;
        let mut size = std::mem::size_of::<f64>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                &addr,
                0,
                ptr::null(),
                &mut size,
                (&mut rate as *mut f64).cast(),
            )
        };
        if status == 0 && rate > 0.0 {
            Some(rate.round() as u32)
        } else {
            None
        }
    }

    fn get_stream_asbd(stream_id: AudioObjectID) -> Option<AudioStreamBasicDescription> {
        for selector in [
            K_AUDIO_STREAM_PROPERTY_PHYSICAL_FORMAT,
            K_AUDIO_STREAM_PROPERTY_VIRTUAL_FORMAT,
        ] {
            let addr = AudioObjectPropertyAddress {
                m_selector: selector,
                m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
                m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            };
            let mut asbd = AudioStreamBasicDescription::default();
            let mut size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
            let status = unsafe {
                AudioObjectGetPropertyData(
                    stream_id,
                    &addr,
                    0,
                    ptr::null(),
                    &mut size,
                    (&mut asbd as *mut AudioStreamBasicDescription).cast(),
                )
            };
            if status == 0 && asbd.m_sample_rate > 0.0 {
                return Some(asbd);
            }
        }
        None
    }

    pub fn query(name_hints: &[&str]) -> Option<UsbAudioFormat> {
        let mut best: Option<(usize, UsbAudioFormat)> = None;

        for device_id in get_device_ids() {
            let streams = get_output_streams(device_id);
            if streams.is_empty() {
                continue;
            }
            let Some(name) = get_device_name(device_id) else {
                continue;
            };
            let Some(rank) = match_hint_rank(&name, name_hints) else {
                continue;
            };

            let asbd = streams.first().copied().and_then(get_stream_asbd);
            let sample_rate_hz = get_nominal_sample_rate(device_id)
                .or_else(|| asbd.map(|a| a.m_sample_rate.round() as u32))?;
            let bit_depth = asbd
                .map(|a| a.m_bits_per_channel as u16)
                .filter(|&b| b > 0);
            let channels = asbd
                .map(|a| a.m_channels_per_frame as u16)
                .filter(|&c| c > 0);

            let fmt = UsbAudioFormat {
                device_name: name,
                sample_rate_hz,
                bit_depth,
                channels,
            };

            if best.as_ref().map(|(r, _)| rank < *r).unwrap_or(true) {
                best = Some((rank, fmt));
            }
        }

        best.map(|(_, f)| f)
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::Path;

    use dacpilot_protocol::UsbAudioFormat;

    use super::{match_hint_rank, parse_alsa_stream_info};

    pub fn query(name_hints: &[&str], usb_vid_pid: Option<(u16, u16)>) -> Option<UsbAudioFormat> {
        let expected_usbid = usb_vid_pid.map(|(v, p)| format!("{v:04x}:{p:04x}"));
        let asound = Path::new("/proc/asound");
        let entries = fs::read_dir(asound).ok()?;
        let mut best: Option<(usize, UsbAudioFormat)> = None;

        for entry in entries.flatten() {
            let fname = entry.file_name();
            let Some(fname_str) = fname.to_str() else {
                continue;
            };
            if !fname_str.starts_with("card") || fname_str.len() <= 4 {
                continue;
            }
            let card_dir = entry.path();
            if !card_dir.is_dir() {
                continue;
            }

            let usbid = fs::read_to_string(card_dir.join("usbid"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let card_id = fs::read_to_string(card_dir.join("id"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let stream0 = match fs::read_to_string(card_dir.join("stream0")) {
                Ok(s) => s,
                Err(_) => continue,
            };

            let first_line = stream0.lines().next().unwrap_or(&card_id);
            let rank = if expected_usbid.as_deref() == Some(usbid.as_str()) {
                Some(0)
            } else {
                match_hint_rank(first_line, name_hints).or_else(|| match_hint_rank(&card_id, name_hints))
            };
            let Some(rank) = rank else {
                continue;
            };

            if let Some(fmt) = parse_alsa_stream_info(&stream0, &card_id) {
                if best.as_ref().map(|(r, _)| rank < *r).unwrap_or(true) {
                    best = Some((rank, fmt));
                }
            }
        }

        best.map(|(_, f)| f)
    }
}

#[cfg(target_os = "windows")]
mod windows_wasapi {
    use dacpilot_protocol::UsbAudioFormat;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::{
        eRender, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED, STGM_READ,
    };

    use super::match_hint_rank;

    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

    pub fn query(name_hints: &[&str]) -> Option<UsbAudioFormat> {
        unsafe {
            let coinit = CoInitializeEx(None, COINIT_MULTITHREADED);
            let should_uninit = coinit.is_ok();
            let result = query_inner(name_hints);
            if should_uninit {
                CoUninitialize();
            }
            result
        }
    }

    unsafe fn query_inner(name_hints: &[&str]) -> Option<UsbAudioFormat> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let collection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .ok()?;
        let count = collection.GetCount().ok()?;
        let mut best: Option<(usize, UsbAudioFormat)> = None;

        for idx in 0..count {
            let Ok(device) = collection.Item(idx) else {
                continue;
            };
            let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                continue;
            };
            let Ok(prop) = store.GetValue(&PKEY_Device_FriendlyName) else {
                continue;
            };
            let name = prop.to_string();
            let Some(rank) = match_hint_rank(&name, name_hints) else {
                continue;
            };

            let Ok(audio_client) = device.Activate::<IAudioClient>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(fmt_ptr) = audio_client.GetMixFormat() else {
                continue;
            };
            if fmt_ptr.is_null() {
                continue;
            }
            let wf: WAVEFORMATEX = std::ptr::read_unaligned(fmt_ptr);
            let bit_depth = if wf.wFormatTag == WAVE_FORMAT_EXTENSIBLE
                && wf.cbSize as usize
                    >= std::mem::size_of::<WAVEFORMATEXTENSIBLE>()
                        - std::mem::size_of::<WAVEFORMATEX>()
            {
                let ext: WAVEFORMATEXTENSIBLE =
                    std::ptr::read_unaligned(fmt_ptr as *const WAVEFORMATEXTENSIBLE);
                let valid = ext.Samples.wValidBitsPerSample;
                if valid > 0 {
                    Some(valid)
                } else if wf.wBitsPerSample > 0 {
                    Some(wf.wBitsPerSample)
                } else {
                    None
                }
            } else if wf.wBitsPerSample > 0 {
                Some(wf.wBitsPerSample)
            } else {
                None
            };
            let channels = if wf.nChannels > 0 {
                Some(wf.nChannels)
            } else {
                None
            };
            let sample_rate_hz = wf.nSamplesPerSec;
            CoTaskMemFree(Some(fmt_ptr.cast()));

            if sample_rate_hz == 0 {
                continue;
            }
            let fmt = UsbAudioFormat {
                device_name: name,
                sample_rate_hz,
                bit_depth,
                channels,
            };
            if best.as_ref().map(|(r, _)| rank < *r).unwrap_or(true) {
                best = Some((rank, fmt));
            }
        }

        best.map(|(_, f)| f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_alsa_stream0_running_and_idle() {
        let sample = "\
GuangZhou FIIO Electronics Co.,Ltd FIIO BTR17 at usb-0000:00:14.0-1, high speed : USB Audio

Playback:
  Status: Running
    Interface = 1
    Altset = 1
    Packet Size = 384
    Momentary freq = 96000 Hz (0x60.0000)
  Interface 1
    Altset 1
    Format: S24_3LE
    Channels: 2
    Rates: 44100, 48000, 96000, 192000, 384000
";
        let fmt = parse_alsa_stream_info(sample, "BTR17").unwrap();
        assert_eq!(fmt.sample_rate_hz, 96_000);
        assert_eq!(fmt.bit_depth, Some(24));
        assert_eq!(fmt.channels, Some(2));
        assert!(fmt.device_name.contains("FIIO BTR17"));

        let idle = "\
FIIO BTR17 : USB Audio

Playback:
  Status: Stop
  Interface 1
    Altset 1
    Format: S32_LE
    Channels: 2
    Rates: 48000, 96000
";
        let fmt_idle = parse_alsa_stream_info(idle, "BTR17").unwrap();
        assert_eq!(fmt_idle.sample_rate_hz, 48_000);
        assert_eq!(fmt_idle.bit_depth, Some(32));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_coreaudio_enumeration_runs_safely() {
        let none = query_usb_audio_format(&["__DACPILOT_NONEXISTENT_DEVICE__"], None);
        assert!(none.is_none());
    }
}
