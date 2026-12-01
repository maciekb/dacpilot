pub mod ble;
pub mod os_audio;
pub mod usb;
pub mod watcher;

use std::time::Duration;

use dacpilot_protocol::{
    DeviceState, GainLevel, PeqBand, ScreenRotation, TransportKind, UacMode, VolumeSteps,
};
use thiserror::Error;
use tokio::sync::{broadcast, watch};

pub use ble::BleBtr17Transport;
pub use os_audio::{query_btr17_usb_audio_format, query_usb_audio_format};
pub use usb::UsbBtr17Transport;
pub use watcher::{DeviceWatcher, ReconnectBackoff, WatchEvent};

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
}

pub enum ActiveTransport {
    Ble(Box<BleBtr17Transport>),
    Usb(UsbBtr17Transport),
}

impl ActiveTransport {
    pub fn kind(&self) -> TransportKind {
        match self {
            Self::Ble(_) => TransportKind::Ble,
            Self::Usb(_) => TransportKind::UsbHid,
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

    pub async fn read_full_state(&self) -> Result<DeviceState, TransportError> {
        match self {
            Self::Ble(b) => b.read_full_state().await,
            Self::Usb(u) => u.read_full_state(),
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
        }
    }

    pub async fn is_connected(&self) -> bool {
        match self {
            Self::Ble(b) => b.is_connected().await,
            Self::Usb(_) => UsbBtr17Transport::is_present(),
        }
    }

    pub fn subscribe_ble_battery(&self) -> Option<broadcast::Receiver<u8>> {
        match self {
            Self::Ble(b) => Some(b.subscribe_battery()),
            Self::Usb(_) => None,
        }
    }

    pub fn subscribe_ble_disconnect(&self) -> Option<watch::Receiver<bool>> {
        match self {
            Self::Ble(b) => Some(b.subscribe_disconnect()),
            Self::Usb(_) => None,
        }
    }

    pub async fn set_volume(&self, vol: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_volume(vol).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_gain(&self, gain: GainLevel) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_gain(gain).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_dac_filter(&self, filter_id: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_dac_filter(filter_id).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_eq_enabled(&self, enabled: bool) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_eq_enabled(enabled).await,
            Self::Usb(u) => u.set_eq_enabled(enabled),
        }
    }

    pub async fn set_eq_preset(&self, preset_id: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_eq_preset(preset_id).await,
            Self::Usb(u) => u.set_eq_preset(preset_id),
        }
    }

    pub async fn set_brightness(&self, level: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_brightness(level).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_screen_timeout(&self, sec: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_screen_timeout(sec).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_screen_rotation(&self, rot: ScreenRotation) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_screen_rotation(rot).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_charge_protection(&self, enabled: bool) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_charge_protection(enabled).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_car_mode(&self, enabled: bool) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_car_mode(enabled).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_uac_mode(&self, mode: UacMode) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_uac_mode(mode).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_bt_multipoint(&self, enabled: bool) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_bt_multipoint(enabled).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_idle_power_off(&self, min: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_idle_power_off(min).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_volume_steps(&self, steps: VolumeSteps) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_volume_steps(steps).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_volume_limit(&self, limit: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_volume_limit(limit).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub fn set_usb_peq_band(&self, band: &PeqBand) -> Result<(), TransportError> {
        match self {
            Self::Usb(u) => u.set_band(band),
            Self::Ble(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::Ble)),
        }
    }

    pub fn set_usb_master_gain(&self, gain_db: f32) -> Result<(), TransportError> {
        match self {
            Self::Usb(u) => u.set_master_gain(gain_db),
            Self::Ble(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::Ble)),
        }
    }

    pub fn save_usb_peq(&self) -> Result<(), TransportError> {
        match self {
            Self::Usb(u) => u.save_to_dac(),
            Self::Ble(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::Ble)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn transport_types_are_send_sync() {
        assert_send_sync::<ActiveTransport>();
        assert_send_sync::<BleBtr17Transport>();
        assert_send_sync::<UsbBtr17Transport>();
        assert_send_sync::<DeviceWatcher>();
    }
}
