use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use dacpilot_protocol::fiio_gaia_v3::cmd;
use dacpilot_protocol::{
    inspect_dfu_image, DeviceCommand, DriverRegistry, GainLevel, ScreenRotation, UacMode,
    VolumeSteps,
};
use dacpilot_transport::{ActiveTransport, BleBtr17Transport, UsbBtr17Transport};

#[derive(Parser)]
#[command(
    name = "dacpilot",
    about = "Cross-platform FiiO BTR17 monitor & controller CLI"
)]
struct Cli {
    /// Transport selection (auto prefers USB HID when connected, otherwise BLE)
    #[arg(long, default_value = "auto")]
    transport: TransportArg,

    /// Select a BLE peripheral for read-only model matching in hybrid mode.
    #[arg(long, value_name = "ID", conflicts_with = "confirm_ble")]
    ble_device: Option<String>,

    /// Select a BLE peripheral and allow BLE settings writes for this hybrid invocation.
    #[arg(long, value_name = "ID")]
    confirm_ble: Option<String>,

    /// Print raw JSON output
    #[arg(long)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum TransportArg {
    Auto,
    Ble,
    Usb,
    /// Use USB audio and PEQ with BLE telemetry from a matching device.
    Hybrid,
}

#[derive(Subcommand)]
enum Commands {
    /// Read current status & telemetry from BTR17 (read-only)
    Status,
    /// Set volume (0..60 or 0..120 depending on volume steps)
    Volume { value: u8 },
    /// Set gain level (low | high)
    Gain { level: String },
    /// Set ESS DAC filter (0..7)
    Filter { id: u8 },
    /// Set screen brightness (1..5)
    Brightness { level: u8 },
    /// Enable/disable EQ (on | off)
    Eq { state: String },
    /// Select EQ preset ID (0..6, 160..169 USER1..10, 240 Bypass)
    EqPreset { id: u8 },
    /// Enable/disable charge protection (on | off)
    ChargeProtection { state: String },
    /// Enable/disable BT Multipoint (on | off)
    Multipoint { state: String },
    /// Set UAC mode (1 | 2)
    Uac { mode: u8 },
    /// Set screen rotation (0 | 90 | 180 | 270)
    Rotation { degrees: u16 },
    /// Set volume steps (60 | 120)
    VolumeSteps { steps: u8 },
    /// List all supported DAC/AMP drivers registered in DacPilot
    Devices,
    /// Read-only inspection of a Qualcomm/FiiO APPUHDR5 firmware DFU .bin image
    InspectDfu { path: std::path::PathBuf },
    /// Read-only hex dump of documented BLE GET commands (diagnostics)
    InspectBle,
}

impl Cli {
    fn validate_selection(&self) -> Result<(), &'static str> {
        if self.confirm_ble.is_none() && self.ble_device.is_none() {
            return Ok(());
        }
        if !matches!(self.transport, TransportArg::Hybrid) {
            return Err("--ble-device and --confirm-ble require --transport hybrid");
        }
        if matches!(
            self.command,
            Commands::Devices | Commands::InspectDfu { .. }
        ) {
            return Err("This command does not use a BLE device");
        }
        if self.ble_device.is_some() && self.command.writes_ble() {
            return Err("Use --confirm-ble <ID> to authorize a BLE settings change");
        }
        Ok(())
    }
}

impl Commands {
    fn writes_ble(&self) -> bool {
        !matches!(
            self,
            Self::Status
                | Self::InspectBle
                | Self::Devices
                | Self::InspectDfu { .. }
                | Self::Eq { .. }
                | Self::EqPreset { .. }
        )
    }
}

fn parse_bool(s: &str) -> Result<bool, String> {
    match s.to_ascii_lowercase().as_str() {
        "on" | "1" | "true" | "yes" => Ok(true),
        "off" | "0" | "false" | "no" => Ok(false),
        other => Err(format!("expected on/off, got {other:?}")),
    }
}

async fn open_transport(
    cli: &Cli,
) -> Result<(ActiveTransport, Vec<dacpilot_protocol::BleCandidate>), Box<dyn std::error::Error>> {
    let t = match cli.transport {
        TransportArg::Auto => ActiveTransport::connect_auto(Duration::from_secs(6)).await?,
        TransportArg::Ble => ActiveTransport::Ble(Box::new(
            BleBtr17Transport::connect(Duration::from_secs(6)).await?,
        )),
        TransportArg::Usb => ActiveTransport::Usb(UsbBtr17Transport::connect()?),
        TransportArg::Hybrid => {
            return Ok(ActiveTransport::connect_hybrid_selected(
                Duration::from_secs(6),
                cli.confirm_ble.as_deref().or(cli.ble_device.as_deref()),
                cli.confirm_ble.is_some(),
            )
            .await?)
        }
    };
    Ok((t, Vec::new()))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    cli.validate_selection()?;

    if matches!(cli.command, Commands::Devices) {
        let info = DriverRegistry::global().supported_info();
        if cli.json {
            println!("{}", serde_json::to_string_pretty(&info)?);
        } else {
            println!("Registered DacPilot drivers ({}):", info.len());
            for d in info {
                let ble = d
                    .ble_protocol
                    .map(|p| format!("{p:?}"))
                    .unwrap_or_else(|| "—".into());
                let usb = match (d.usb_protocol, d.usb_vid, d.usb_pid) {
                    (Some(p), Some(v), Some(pid)) => format!("{p:?} ({v:04x}:{pid:04x})"),
                    (Some(p), _, _) => format!("{p:?}"),
                    _ => "—".into(),
                };
                let tag = if d.verified_on_hardware {
                    " [verified]"
                } else {
                    ""
                };
                println!(
                    "  {:16} {:16} | BLE: {:15} | USB: {usb}{tag}",
                    d.id, d.model, ble
                );
            }
        }
        return Ok(());
    }

    if let Commands::InspectDfu { path } = &cli.command {
        let data = std::fs::read(path)?;
        let report = inspect_dfu_image(&data)?;
        if cli.json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!("=== DFU Firmware Report (Read-Only) ===");
            println!("  File:         {}", path.display());
            println!(
                "  Magic:        {} (offset 0x{:x})",
                report.magic, report.header_offset
            );
            println!("  Size:         {} bytes", report.file_size);
            println!("  SHA-256:      {}", report.sha256_hex);
            if let Some(id) = &report.header_id {
                println!("  Header ID:    {id}");
            }
            if let Some(soc) = &report.soc_hint {
                println!("  SoC:          {soc}");
            }
            if let Some(ver) = &report.fiio_version {
                println!("  FW Version:   {ver}");
            }
            if !report.build_dates.is_empty() {
                println!("  Build Dates:  {}", report.build_dates.join(", "));
            }
            if !report.detected_dsp_codecs.is_empty() {
                println!("  DSP Codecs:   {}", report.detected_dsp_codecs.join(", "));
            }
            println!("  Partitions:   {}", report.partitions.len());
            for p in &report.partitions {
                println!(
                    "    [{:2}] type=0x{:04x} | offset=0x{:08x} | len={} B",
                    p.index, p.partition_type, p.offset, p.length
                );
            }
        }
        return Ok(());
    }

    let (transport, candidates) = open_transport(&cli).await?;

    if cli.command.writes_ble()
        && matches!(transport, ActiveTransport::Usb(_))
        && !candidates.is_empty()
    {
        let ids = candidates
            .iter()
            .map(|peer| format!("{} [{}]", peer.name, peer.id))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(
            format!("Choose a BLE source with --confirm-ble <ID>. Candidates: {ids}").into(),
        );
    }
    match cli.command {
        Commands::Status => {
            let mut st = transport.read_full_state().await?;
            if !candidates.is_empty() && st.ble_companion.is_none() {
                st.ble_companion = Some(dacpilot_protocol::BleCompanion {
                    candidates,
                    ..Default::default()
                });
            }
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&st)?);
            } else {
                let transport_label = if st.ble_control_linked {
                    "USB + BLE".to_string()
                } else {
                    format!("{:?}", st.transport.unwrap())
                };
                println!("=== {} ({transport_label}) ===", st.model);
                if let Some(info) = &st.ble_companion {
                    if let Some(peer) = &info.selected {
                        let mode = if info.verified {
                            "serial verified"
                        } else if info.write_confirmed {
                            "model match, writes confirmed"
                        } else {
                            "model match, read only"
                        };
                        println!("  BLE source:        {} [{}] ({mode})", peer.name, peer.id);
                    } else {
                        println!("  Choose a BLE source with --ble-device <ID> (read) or --confirm-ble <ID> (write):");
                        for peer in &info.candidates {
                            println!("    {}  {}", peer.id, peer.name);
                        }
                    }
                }
                if let Some(name) = &st.device_name {
                    println!("  Device Name:       {name}");
                }
                if let Some(fw) = &st.firmware_version {
                    println!("  Firmware:          v{fw}");
                }
                if let Some(bat) = st.battery_percent {
                    println!("  Battery:           {bat}%");
                }
                if let Some(codec) = st.active_codec {
                    println!("  Active Codec:      {}", codec.label());
                }
                if let Some(fmt) = &st.usb_audio_format {
                    println!("  USB Audio:         {}", fmt.compact_label());
                }
                if let Some(vol) = st.volume {
                    let max_v = st.volume_steps.map(|s| s.max_volume()).unwrap_or(60);
                    println!("  Volume:            {vol} / {max_v}");
                }
                if let Some(lim) = st.volume_limit {
                    println!("  Volume Limit:      {lim}");
                }
                if let Some(bal) = st.channel_balance_db {
                    println!("  Channel Balance:   {bal:+} dB");
                }
                if let (Some(h2), Some(h3)) = (st.distortion_h2, st.distortion_h3) {
                    println!("  Distortion Comp:   H2={h2}, H3={h3}");
                }
                if let Some(gain) = st.gain {
                    println!("  Gain:              {gain:?}");
                }
                if let Some(f) = st.dac_filter {
                    let name = st.dac_filter_name().unwrap_or("Unknown");
                    println!("  DAC Filter:        [{f}] {name}");
                }
                if let Some(eq) = st.eq_enabled {
                    let preset = st.eq_preset_label().unwrap_or("?");
                    println!(
                        "  EQ:                {} (preset: {preset})",
                        if eq { "ON" } else { "OFF" }
                    );
                }
                if let Some(b) = st.brightness {
                    println!("  Brightness:        {b} / 5");
                }
                if let Some(t) = st.screen_timeout_sec {
                    println!("  Screen Timeout:    {t}s");
                }
                if let Some(r) = st.screen_rotation {
                    println!("  Screen Rotation:   {r:?}");
                }
                if let Some(cp) = st.charge_protection {
                    println!("  Charge Protection: {}", if cp { "ON" } else { "OFF" });
                }
                if let Some(cm) = st.car_mode {
                    println!("  Car Mode:          {}", if cm { "ON" } else { "OFF" });
                }
                if let Some(uac) = st.uac_mode {
                    println!("  UAC Mode:          {uac:?}");
                }
                if let Some(mp) = st.bt_multipoint {
                    println!("  BT Multipoint:     {}", if mp { "ON" } else { "OFF" });
                }
                if let Some(ipo) = st.idle_power_off_min {
                    println!("  Idle Power-Off:    {ipo} min");
                }
                if let Some(mg) = st.master_gain_db {
                    println!("  PEQ Master Gain:   {mg:+.1} dB");
                }
                if !st.peq_bands.is_empty() {
                    println!("  PEQ Bands:         {}", st.peq_bands.len());
                    for b in &st.peq_bands {
                        println!(
                            "    [{:2}] {:5} Hz | {:+5.1} dB | Q={:.2} | {:?}",
                            b.index, b.freq_hz, b.gain_db, b.q, b.filter_type
                        );
                    }
                }
            }
        }
        Commands::Volume { value } => {
            transport
                .execute(&DeviceCommand::SetVolume { value })
                .await?;
            println!("Volume set to {value}");
        }
        Commands::Gain { level } => {
            let gain = match level.to_ascii_lowercase().as_str() {
                "low" | "0" => GainLevel::Low,
                "high" | "1" => GainLevel::High,
                _ => return Err("expected low or high".into()),
            };
            transport.execute(&DeviceCommand::SetGain { gain }).await?;
            println!("Gain set to {gain:?}");
        }
        Commands::Filter { id } => {
            transport
                .execute(&DeviceCommand::SetDacFilter { id })
                .await?;
            println!("DAC filter set to {id}");
        }
        Commands::Brightness { level } => {
            transport
                .execute(&DeviceCommand::SetBrightness { level })
                .await?;
            println!("Brightness set to {level}");
        }
        Commands::Eq { state } => {
            let enabled = parse_bool(&state)?;
            transport
                .execute(&DeviceCommand::SetEqEnabled { enabled })
                .await?;
            println!("EQ set to {}", if enabled { "ON" } else { "OFF" });
        }
        Commands::EqPreset { id } => {
            transport
                .execute(&DeviceCommand::SetEqPreset { id })
                .await?;
            println!("EQ preset set to {id}");
        }
        Commands::ChargeProtection { state } => {
            let enabled = parse_bool(&state)?;
            transport
                .execute(&DeviceCommand::SetChargeProtection { enabled })
                .await?;
            println!(
                "Charge protection set to {}",
                if enabled { "ON" } else { "OFF" }
            );
        }
        Commands::Multipoint { state } => {
            let enabled = parse_bool(&state)?;
            transport
                .execute(&DeviceCommand::SetBtMultipoint { enabled })
                .await?;
            println!(
                "BT Multipoint set to {}",
                if enabled { "ON" } else { "OFF" }
            );
        }
        Commands::Uac { mode } => {
            let mode = match mode {
                1 => UacMode::Uac1,
                2 => UacMode::Uac2,
                _ => return Err("expected 1 or 2".into()),
            };
            transport
                .execute(&DeviceCommand::SetUacMode { mode })
                .await?;
            println!("UAC mode set to {mode:?}");
        }
        Commands::Rotation { degrees } => {
            let rotation = match degrees {
                0 => ScreenRotation::Deg0,
                90 => ScreenRotation::Deg90,
                180 => ScreenRotation::Deg180,
                270 => ScreenRotation::Deg270,
                _ => return Err("expected 0, 90, 180, or 270".into()),
            };
            transport
                .execute(&DeviceCommand::SetScreenRotation { rotation })
                .await?;
            println!("Screen rotation set to {rotation:?}");
        }
        Commands::VolumeSteps { steps } => {
            let steps = match steps {
                60 => VolumeSteps::Steps60,
                120 => VolumeSteps::Steps120,
                _ => return Err("expected 60 or 120".into()),
            };
            transport
                .execute(&DeviceCommand::SetVolumeSteps { steps })
                .await?;
            println!("Volume steps set to {steps:?}");
        }
        Commands::Devices | Commands::InspectDfu { .. } => unreachable!(),
        Commands::InspectBle => {
            let (ActiveTransport::Ble(ble) | ActiveTransport::Hybrid { ble, .. }) = &transport
            else {
                return Err("inspect-ble requires BLE transport (--transport ble)".into());
            };
            let probes: &[(&str, u32, &[u8])] = &[
                ("GET_CALL_VOLUME", cmd::GET_CALL_VOLUME, &[]),
                ("GET_TIP_VOLUME", cmd::GET_TIP_VOLUME, &[]),
                ("GET_CHANNEL_BALANCE", cmd::GET_CHANNEL_BALANCE, &[]),
                ("GET_DISTORTION_COMP", cmd::GET_DISTORTION_COMP, &[]),
                ("GET_WAKE_SCREEN", cmd::GET_WAKE_SCREEN, &[]),
                ("GET_LOCKSCREEN_BUTTONS", cmd::GET_LOCKSCREEN_BUTTONS, &[]),
                ("GET_PREV_SINGLE", cmd::GET_PREV_SINGLE, &[]),
                ("GET_PREV_DOUBLE", cmd::GET_PREV_DOUBLE, &[]),
                ("GET_NEXT_SINGLE", cmd::GET_NEXT_SINGLE, &[]),
                ("GET_NEXT_DOUBLE", cmd::GET_NEXT_DOUBLE, &[]),
                ("GET_WHEEL_DOUBLE", cmd::GET_WHEEL_DOUBLE, &[]),
                ("GET_DEVICE_NAME", cmd::GET_DEVICE_NAME, &[]),
                ("GET_BT_CODECS_SUPPORTED", cmd::GET_BT_CODECS_SUPPORTED, &[]),
                ("GET_EQ_MASTER_GAIN []", cmd::GET_EQ_MASTER_GAIN, &[]),
            ];
            for (label, id, payload) in probes {
                match ble.request(*id, payload).await {
                    Ok(frame) => {
                        let hex = frame
                            .payload
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        println!(
                            "{label:28} (0x{id:06x}) -> len={:2} | {hex}",
                            frame.payload.len()
                        );
                    }
                    Err(e) => {
                        println!("{label:28} (0x{id:06x}) -> ERR: {e}");
                    }
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
            let multi_probes: &[(&str, u32, &[u8])] = &[
                ("GET_DEVICE_NAME []", cmd::GET_DEVICE_NAME, &[]),
                ("GET_EQ_BAND [0, 10]", cmd::GET_EQ_BAND, &[0, 10]),
                ("GET_EQ_NAME [0, 10]", cmd::GET_EQ_NAME, &[0, 10]),
                ("GET_EQ_NAME [160, 10]", cmd::GET_EQ_NAME, &[160, 10]),
                ("GET_EQ_NAME [0, 1]", cmd::GET_EQ_NAME, &[0, 1]),
            ];
            for (label, id, payload) in multi_probes {
                match ble
                    .request_multi(
                        *id,
                        payload,
                        Duration::from_millis(900),
                        Duration::from_millis(180),
                        16,
                    )
                    .await
                {
                    Ok(frames) => {
                        println!("{label:28} (0x{id:06x}) -> {} frames:", frames.len());
                        for (i, f) in frames.iter().enumerate() {
                            let hex = f
                                .payload
                                .iter()
                                .map(|b| format!("{b:02x}"))
                                .collect::<Vec<_>>()
                                .join(" ");
                            println!("    [{i:2}] len={:2} | {hex}", f.payload.len());
                        }
                    }
                    Err(e) => println!("{label:28} (0x{id:06x}) -> ERR: {e}"),
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_read_selection_and_write_consent_are_distinct() {
        let parse = |args: &[&str]| {
            Cli::try_parse_from(std::iter::once("dacpilot").chain(args.iter().copied()))
        };
        let read = parse(&["--transport", "hybrid", "--ble-device", "peer", "status"]).unwrap();
        assert_eq!(read.ble_device.as_deref(), Some("peer"));
        assert!(read.confirm_ble.is_none());
        assert!(read.validate_selection().is_ok());
        let write = parse(&[
            "--transport",
            "hybrid",
            "--confirm-ble",
            "peer",
            "gain",
            "high",
        ])
        .unwrap();
        assert!(write.validate_selection().is_ok());
        assert!(
            parse(&["--transport", "usb", "--confirm-ble", "peer", "status"])
                .unwrap()
                .validate_selection()
                .is_err()
        );
        assert!(parse(&[
            "--transport",
            "hybrid",
            "--ble-device",
            "peer",
            "gain",
            "high"
        ])
        .unwrap()
        .validate_selection()
        .is_err());
        assert!(parse(&[
            "--transport",
            "hybrid",
            "--ble-device",
            "a",
            "--confirm-ble",
            "b",
            "status"
        ])
        .is_err());
    }
}
