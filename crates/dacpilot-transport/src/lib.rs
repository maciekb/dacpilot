pub mod ble;
mod hybrid;
pub use hybrid::{execute_hybrid, DeviceIdentity};
pub mod now_playing;
pub mod os_audio;
pub mod trace;
pub mod usb;
pub mod watcher;

use std::time::Duration;

use dacpilot_protocol::codec::ProtocolError;
use dacpilot_protocol::command::{CommandOutcome, DangerAction, DeviceCommand};
use dacpilot_protocol::{DeviceCapabilities, DeviceDriver, DeviceState, TransportKind};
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
    #[error("command 0x{0:06x} timed out")]
    Timeout(u32),
    #[error("operation not supported on active transport ({0:?})")]
    UnsupportedOnTransport(TransportKind),
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
}

pub enum ActiveTransport {
    Ble(Box<BleBtr17Transport>),
    Usb(UsbBtr17Transport),
    /// Concurrent USB HID (audio stream + UAC PEQ) + BLE GATT (device settings, volume, gain, filters, battery).
    Hybrid {
        usb: UsbBtr17Transport,
        ble: Box<BleBtr17Transport>,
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
            Self::Hybrid { usb, ble } => {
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
        let usb = UsbBtr17Transport::connect()?;
        if let Some(identity) = usb.companion_identity() {
            if let Ok(ble) = BleBtr17Transport::connect_companion(ble_scan_timeout, identity).await
            {
                return Ok(Self::Hybrid {
                    usb,
                    ble: Box::new(ble),
                });
            }
        }
        Ok(Self::Usb(usb))
    }

    pub async fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        match self {
            Self::Ble(b) => b.read_full_state().await,
            Self::Usb(u) => u.read_full_state(),
            Self::Hybrid { usb, ble } => {
                let usb_st = usb.read_full_state()?;
                let ble_st = ble.read_full_state().await?;
                Ok(DeviceState::merge_hybrid_usb_ble(&usb_st, &ble_st))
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
            Self::Hybrid { usb, ble } => {
                let mut usb_draft = state.clone();
                usb.read_live_telemetry(&mut usb_draft)?;
                let mut ble_draft = state.clone();
                ble.read_live_telemetry(&mut ble_draft, include_settings)
                    .await?;
                *state = DeviceState::merge_hybrid_usb_ble(&usb_draft, &ble_draft);
                Ok(())
            }
        }
    }

    pub async fn is_connected(&self) -> bool {
        match self {
            Self::Ble(b) => b.is_connected().await,
            Self::Usb(u) => u.is_link_present(),
            Self::Hybrid { usb, ble } => usb.is_link_present() && ble.is_connected().await,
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
            Self::Hybrid { usb, ble } => {
                execute_hybrid(
                    command,
                    async { usb.execute(command) },
                    ble.execute(command),
                )
                .await
            }
        }
    }

    /// Execute a confirmed destructive `DangerAction` (BLE / Hybrid).
    pub async fn execute_danger(&self, action: DangerAction) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) | Self::Hybrid { ble: b, .. } => b.execute_danger(action).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn transport_types_are_send_sync() {
        assert_send_sync::<UsbBtr17Transport>();
        assert_send_sync::<BleBtr17Transport>();
        assert_send_sync::<ActiveTransport>();
        assert_send_sync::<DeviceWatcher>();
    }
}
