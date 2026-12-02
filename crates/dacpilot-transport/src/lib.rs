pub mod ble;
mod hybrid;
pub use hybrid::{execute_hybrid, CompanionTarget, DeviceIdentity};
pub mod now_playing;
pub mod os_audio;
pub mod trace;
pub mod usb;
pub mod watcher;

use std::time::Duration;

use dacpilot_protocol::codec::ProtocolError;
use dacpilot_protocol::command::{CommandOutcome, DangerAction, DeviceCommand};
use dacpilot_protocol::{
    BleCandidate, BleCompanion, DeviceCapabilities, DeviceDriver, DeviceState, TransportKind,
};
use thiserror::Error;
use tokio::sync::{broadcast, watch};

pub use ble::{BleBtr17Transport, BleRawLink, BleTransport};
pub use now_playing::{query_now_playing, NowPlayingInfo};
pub use os_audio::{
    query_btr17_usb_audio_format, query_usb_audio_format, query_usb_audio_format_for_driver,
};
pub use trace::{protocol_tracer, ProtocolTracer};
pub use usb::{UsbBtr17Transport, UsbHidTransport, UsbRawLink};
pub use watcher::{
    DeviceWatcher, HardwarePresenceProbe, PresenceProbe, ReconnectBackoff, WatchEvent,
    WatcherTiming,
};

#[derive(Debug, Error)]
pub enum TransportError {
    #[error("device not found: {0}")]
    NotFound(&'static str),
    #[error("BLE error: {0}")]
    Ble(String),
    #[error("USB HID error: {0}")]
    Usb(String),
    #[error("USB profile application interrupted. Some settings may have reached the BTR17. {0}")]
    UsbProfileInterrupted(String),
    #[error("command 0x{0:06x} timed out")]
    Timeout(u32),
    #[error("operation not supported on active transport ({0:?})")]
    UnsupportedOnTransport(TransportKind),
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
}

pub struct CompanionScan<T> {
    pub candidates: Vec<BleCandidate>,
    pub connection: Option<T>,
}

pub enum ActiveTransport {
    Ble(Box<BleBtr17Transport>),
    Usb(UsbBtr17Transport),
    /// Concurrent USB HID (audio stream + UAC PEQ) + BLE GATT (device settings, volume, gain, filters, battery).
    Hybrid {
        usb: UsbBtr17Transport,
        ble: Box<BleBtr17Transport>,
        companion: BleCompanion,
    },
}

impl ActiveTransport {
    pub fn kind(&self) -> TransportKind {
        match self {
            Self::Ble(_) => TransportKind::Ble,
            Self::Usb(_) | Self::Hybrid { .. } => TransportKind::UsbHid,
        }
    }

    pub fn identity(&self) -> Option<&DeviceIdentity> {
        match self {
            Self::Usb(usb) | Self::Hybrid { usb, .. } => usb.companion_identity(),
            Self::Ble(ble) => ble.identity(),
        }
    }

    pub fn driver(&self) -> &'static dyn DeviceDriver {
        match self {
            Self::Ble(b) => b.driver(),
            Self::Usb(u) | Self::Hybrid { usb: u, .. } => u.driver(),
        }
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        match self {
            Self::Ble(b) => b.capabilities(),
            Self::Usb(u) => u.capabilities(),
            Self::Hybrid { usb, ble, .. } => {
                DeviceCapabilities::merge_hybrid_usb_ble(&usb.capabilities(), &ble.capabilities())
            }
        }
    }

    /// Auto-detect and connect: checks USB HID first (instant), then falls back to BLE GATT.
    pub async fn connect_auto(ble_scan_timeout: Duration) -> Result<Self, TransportError> {
        if UsbBtr17Transport::is_present() {
            if let Ok(usb) = UsbBtr17Transport::connect() {
                return Ok(Self::Usb(usb));
            }
        }
        let ble = BleBtr17Transport::connect(ble_scan_timeout).await?;
        Ok(Self::Ble(Box::new(ble)))
    }

    /// Connect USB HID and also link a concurrent BLE GATT control side-channel when supported.
    pub async fn connect_hybrid(ble_scan_timeout: Duration) -> Result<Self, TransportError> {
        Ok(Self::connect_hybrid_selected(ble_scan_timeout, None, false)
            .await?
            .0)
    }

    pub async fn connect_hybrid_selected(
        scan_timeout: Duration,
        selected: Option<&str>,
        confirm: bool,
    ) -> Result<(Self, Vec<BleCandidate>), TransportError> {
        let usb = UsbBtr17Transport::connect()?;
        let Some(target) = usb.companion_target() else {
            if selected.is_some() {
                return Err(TransportError::NotFound("BLE companion for this USB DAC"));
            }
            return Ok((Self::Usb(usb), Vec::new()));
        };
        let scan = match BleBtr17Transport::discover_companion(
            scan_timeout,
            &target,
            selected,
            true,
        )
        .await
        {
            Ok(scan) => scan,
            Err(error) if selected.is_some() => return Err(error),
            Err(_) => return Ok((Self::Usb(usb), Vec::new())),
        };
        if let Some(ble) = scan.connection {
            let verified = target
                .match_unit(ble.driver().id(), ble.identity())
                .ok_or(TransportError::NotFound("Matching BLE companion"))?;
            let peer = ble
                .candidate()
                .ok_or(TransportError::NotFound("BLE peripheral ID"))?;
            if selected.is_some_and(|id| id != peer.id) {
                return Err(TransportError::NotFound("Requested BLE peripheral ID"));
            }
            let companion = BleCompanion {
                selected: Some(peer.clone()),
                candidates: scan.candidates.clone(),
                verified: verified && scan.candidates.len() == 1,
                write_confirmed: confirm && selected.is_some(),
                ..Default::default()
            };
            return Ok((
                Self::Hybrid {
                    usb,
                    ble: Box::new(ble),
                    companion,
                },
                scan.candidates,
            ));
        }
        if selected.is_some() {
            return Err(TransportError::NotFound("Requested BLE peripheral ID"));
        }
        Ok((Self::Usb(usb), scan.candidates))
    }

    pub async fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        match self {
            Self::Ble(b) => b.read_full_state().await,
            Self::Usb(u) => u.read_full_state(),
            Self::Hybrid {
                usb,
                ble,
                companion,
            } => {
                let usb_st = usb.read_full_state()?;
                let ble_st = ble.read_full_state().await?;
                let mut state = DeviceState::merge_hybrid_usb_ble(&usb_st, &ble_st);
                state.ble_companion = Some(companion.clone());
                Ok(state)
            }
        }
    }

    pub async fn read_live_telemetry(
        &self,
        state: &mut DeviceState,
        include_settings: bool,
    ) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.read_live_telemetry(state, include_settings).await,
            Self::Usb(u) => u.read_live_telemetry(state),
            Self::Hybrid {
                usb,
                ble,
                companion,
            } => {
                let mut usb_draft = state.clone();
                usb.read_live_telemetry(&mut usb_draft)?;
                let mut ble_draft = state.clone();
                ble.read_live_telemetry(&mut ble_draft, include_settings)
                    .await?;
                *state = DeviceState::merge_hybrid_usb_ble(&usb_draft, &ble_draft);
                state.ble_companion = Some(companion.clone());
                Ok(())
            }
        }
    }

    pub async fn is_connected(&self) -> bool {
        match self {
            Self::Ble(b) => b.is_connected().await,
            Self::Usb(u) => u.is_link_present(),
            Self::Hybrid { usb, ble, .. } => usb.is_link_present() && ble.is_connected().await,
        }
    }

    pub fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>> {
        match self {
            Self::Ble(b) | Self::Hybrid { ble: b, .. } => Some(b.subscribe_battery()),
            Self::Usb(_) => None,
        }
    }

    pub fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>> {
        match self {
            Self::Ble(b) | Self::Hybrid { ble: b, .. } => Some(b.subscribe_disconnect()),
            Self::Usb(_) => None,
        }
    }

    /// Execute any reversible `DeviceCommand` on the active transport.
    pub async fn execute(&self, command: &DeviceCommand) -> Result<CommandOutcome, TransportError> {
        match self {
            Self::Ble(b) => b.execute(command).await,
            Self::Usb(u) => u.execute(command),
            Self::Hybrid {
                usb,
                ble,
                companion,
            } => {
                if !command.is_peq_command() {
                    Self::require_ble_write(companion, usb.companion_usb_is_live())?;
                }
                execute_hybrid(
                    command,
                    async { usb.execute(command) },
                    ble.execute(command),
                )
                .await
            }
        }
    }

    fn require_ble_write(
        companion: &BleCompanion,
        usb_present: bool,
    ) -> Result<(), TransportError> {
        if !usb_present {
            return Err(TransportError::Usb("USB disconnected".into()));
        }
        if companion.allows_writes() {
            return Ok(());
        }
        let id = companion
            .selected
            .as_ref()
            .map_or("<ID>", |c| c.id.as_str());
        Err(TransportError::Ble(format!(
            "BLE is read-only. Use --confirm-ble {id} for this command."
        )))
    }

    /// Execute a confirmed destructive `DangerAction` (BLE / Hybrid).
    pub async fn execute_danger(&self, action: DangerAction) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.execute_danger(action).await,
            Self::Hybrid {
                ble,
                companion,
                usb,
            } => {
                Self::require_ble_write(companion, usb.companion_usb_is_live())?;
                ble.execute_danger(action).await
            }
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(
                TransportKind::UsbHid,
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn hybrid_writes_require_a_live_usb_session_and_confirmation_or_a_verified_pair() {
        let mut info = BleCompanion {
            selected: Some(BleCandidate {
                id: "local-id".into(),
                name: "BTR17".into(),
            }),
            ..Default::default()
        };
        let denied = ActiveTransport::require_ble_write(&info, true).unwrap_err();
        assert!(denied.to_string().contains("--confirm-ble local-id"));
        info.write_confirmed = true;
        assert!(ActiveTransport::require_ble_write(&info, true).is_ok());
        assert!(ActiveTransport::require_ble_write(&info, false).is_err());
        info.write_confirmed = false;
        info.verified = true;
        assert!(ActiveTransport::require_ble_write(&info, true).is_ok());
    }

    #[test]
    fn transport_types_are_send_sync() {
        assert_send_sync::<UsbBtr17Transport>();
        assert_send_sync::<BleBtr17Transport>();
        assert_send_sync::<ActiveTransport>();
        assert_send_sync::<DeviceWatcher>();
    }
}
