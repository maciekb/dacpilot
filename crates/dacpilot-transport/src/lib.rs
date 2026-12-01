pub mod ble;
pub mod now_playing;
pub mod os_audio;
pub mod trace;
pub mod usb;
pub mod watcher;

use std::time::Duration;

use dacpilot_protocol::{
    DeviceCapabilities, DeviceDriver, DeviceState, GainLevel, PeqBand, ScreenRotation,
    TransportKind, UacMode, VolumeSteps,
};
use thiserror::Error;
use tokio::sync::{broadcast, watch};

pub use ble::{BleBtr17Transport, BleTransport};
pub use now_playing::{query_now_playing, NowPlayingInfo};
pub use os_audio::{query_btr17_usb_audio_format, query_usb_audio_format};
pub use trace::{protocol_tracer, ProtocolTracer};
pub use usb::{UsbBtr17Transport, UsbHidTransport};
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

    pub fn driver(&self) -> &'static dyn DeviceDriver {
        match self {
            Self::Ble(b) => b.driver(),
            Self::Usb(u) => u.driver(),
        }
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        match self {
            Self::Ble(b) => b.capabilities(),
            Self::Usb(u) => u.capabilities(),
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
            Self::Usb(u) => u.set_volume(vol),
        }
    }

    pub async fn set_gain(&self, gain: GainLevel) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_gain(gain).await,
            Self::Usb(u) => u.set_gain(gain),
        }
    }

    pub async fn set_dac_filter(&self, filter_id: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_dac_filter(filter_id).await,
            Self::Usb(u) => u.set_dac_filter(filter_id),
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
            Self::Usb(u) => u.set_brightness(level),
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
            Self::Usb(u) => u.set_uac_mode(mode),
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

    pub async fn set_call_volume(&self, vol: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_call_volume(vol).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_tip_volume(&self, vol: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_tip_volume(vol).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_channel_balance(&self, db: i8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_channel_balance(db).await,
            Self::Usb(u) => u.set_channel_balance(db),
        }
    }

    pub async fn set_distortion_comp(&self, h2: u8, h3: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_distortion_comp(h2, h3).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_bt_codecs_mask(&self, mask: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_bt_codecs_mask(mask).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_wake_screen_power_only(&self, power_only: bool) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_wake_screen_power_only(power_only).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_lockscreen_buttons(&self, enabled: bool) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_lockscreen_buttons(enabled).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_prev_single_action(&self, action: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_prev_single_action(action).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_prev_double_action(&self, action: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_prev_double_action(action).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_next_single_action(&self, action: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_next_single_action(action).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_next_double_action(&self, action: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_next_double_action(action).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_wheel_double_action(&self, action: u8) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_wheel_double_action(action).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn set_device_name(&self, name: &str) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_device_name(name).await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn power_off(&self) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.power_off().await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn clear_pairing(&self) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.clear_pairing().await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    pub async fn factory_reset(&self) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.factory_reset().await,
            Self::Usb(_) => Err(TransportError::UnsupportedOnTransport(TransportKind::UsbHid)),
        }
    }

    /// Unified PEQ band write working on both BLE (`0x130D01`) and USB HID (`CMD 21`).
    pub async fn set_peq_band(&self, band: &PeqBand) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_peq_band(band).await,
            Self::Usb(u) => u.set_band(band),
        }
    }

    /// Unified PEQ master gain write working on both BLE (`0x130E01`) and USB HID (`CMD 23`).
    pub async fn set_master_gain(&self, gain_db: f32) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.set_master_gain(gain_db).await,
            Self::Usb(u) => u.set_master_gain(gain_db),
        }
    }

    /// Reset active PEQ preset (BLE `0x130F01`; USB flattens all 10 bands + master gain).
    pub async fn reset_eq(&self) -> Result<(), TransportError> {
        match self {
            Self::Ble(b) => b.reset_eq().await,
            Self::Usb(u) => {
                u.set_master_gain(0.0)?;
                for band in dacpilot_protocol::default_flat_bands() {
                    u.set_band(&band)?;
                }
                Ok(())
            }
        }
    }

    pub async fn reload_ble_peq(&self) -> Result<(Option<f32>, Vec<PeqBand>), TransportError> {
        match self {
            Self::Ble(b) => {
                let mg = b.read_master_gain_db().await.ok();
                let bands = b.read_peq_bands().await?;
                Ok((mg, bands))
            }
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
