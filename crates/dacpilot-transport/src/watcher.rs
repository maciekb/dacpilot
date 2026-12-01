use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, Notify};

use crate::{BleBtr17Transport, UsbBtr17Transport};

/// Exponential backoff controller for BLE reconnect / discovery probes.
#[derive(Debug, Clone)]
pub struct ReconnectBackoff {
    min: Duration,
    max: Duration,
    current: Duration,
    attempts: u32,
}

impl ReconnectBackoff {
    pub fn new(min: Duration, max: Duration) -> Self {
        let clamped_max = max.max(min);
        Self {
            min,
            max: clamped_max,
            current: min,
            attempts: 0,
        }
    }

    /// Return the current delay and advance the backoff window exponentially up to `max`.
    pub fn next_delay(&mut self) -> Duration {
        let delay = self.current;
        self.attempts = self.attempts.saturating_add(1);
        self.current = self.current.saturating_mul(2).min(self.max);
        delay
    }

    pub fn reset(&mut self) {
        self.current = self.min;
        self.attempts = 0;
    }

    pub fn attempts(&self) -> u32 {
        self.attempts
    }
}

impl Default for ReconnectBackoff {
    fn default() -> Self {
        Self::new(Duration::from_secs(1), Duration::from_secs(15))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEvent {
    UsbAttached,
    UsbDetached,
    BleAvailable,
}

struct WatcherShared {
    enabled: AtomicBool,
    ble_connected: AtomicBool,
    wake: Notify,
}

/// Lightweight background watcher that detects FiiO BTR17 USB HID attach/detach
/// (`2972:0088`) and BLE advertisements (`0x04A5` / `0xF1`) for seamless BT ↔ USB switching.
pub struct DeviceWatcher {
    shared: Arc<WatcherShared>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl DeviceWatcher {
    pub fn start(initial_enabled: bool) -> (Self, mpsc::Receiver<WatchEvent>) {
        let shared = Arc::new(WatcherShared {
            enabled: AtomicBool::new(initial_enabled),
            ble_connected: AtomicBool::new(false),
            wake: Notify::new(),
        });

        let (tx, rx) = mpsc::channel(16);
        let shared_bg = Arc::clone(&shared);

        let task = tokio::spawn(async move {
            let mut last_usb_present = false;
            let mut ble_backoff = ReconnectBackoff::new(
                Duration::from_secs(2),
                Duration::from_secs(15),
            );
            let mut next_ble_probe = Instant::now();

            loop {
                if !shared_bg.enabled.load(Ordering::Relaxed) {
                    tokio::select! {
                        _ = shared_bg.wake.notified() => {
                            ble_backoff.reset();
                            next_ble_probe = Instant::now();
                            // Re-sync USB baseline when re-enabled
                            last_usb_present = false;
                            continue;
                        }
                        _ = tokio::time::sleep(Duration::from_secs(2)) => continue,
                    }
                }

                // 1. Fast non-blocking USB HID presence check on blocking pool.
                let usb_now = tokio::task::spawn_blocking(UsbBtr17Transport::is_present)
                    .await
                    .unwrap_or(false);

                if usb_now && !last_usb_present {
                    last_usb_present = true;
                    ble_backoff.reset();
                    if tx.send(WatchEvent::UsbAttached).await.is_err() {
                        break;
                    }
                } else if !usb_now && last_usb_present {
                    last_usb_present = false;
                    ble_backoff.reset();
                    next_ble_probe = Instant::now();
                    if tx.send(WatchEvent::UsbDetached).await.is_err() {
                        break;
                    }
                }

                // 2. When USB is absent and BLE is not already connected, probe BLE with backoff.
                if !last_usb_present
                    && !shared_bg.ble_connected.load(Ordering::Relaxed)
                    && Instant::now() >= next_ble_probe
                {
                    match BleBtr17Transport::probe_present(Duration::from_millis(1600)).await {
                        Ok(true) => {
                            ble_backoff.reset();
                            next_ble_probe = Instant::now() + Duration::from_secs(4);
                            if tx.send(WatchEvent::BleAvailable).await.is_err() {
                                break;
                            }
                        }
                        Ok(false) | Err(_) => {
                            let delay = ble_backoff.next_delay();
                            next_ble_probe = Instant::now() + delay;
                        }
                    }
                }

                tokio::select! {
                    _ = shared_bg.wake.notified() => {
                        ble_backoff.reset();
                        next_ble_probe = Instant::now();
                    }
                    _ = tokio::time::sleep(Duration::from_millis(1200)) => {}
                }
            }
        });

        (Self { shared, task }, rx)
    }

    pub fn set_enabled(&self, enabled: bool) {
        let prev = self.shared.enabled.swap(enabled, Ordering::Relaxed);
        if enabled && !prev {
            self.shared.wake.notify_one();
        }
    }

    pub fn set_ble_connected(&self, connected: bool) {
        let prev = self.shared.ble_connected.swap(connected, Ordering::Relaxed);
        if !connected && prev {
            self.shared.wake.notify_one();
        }
    }

    /// Wake the watcher immediately and reset BLE discovery backoff.
    pub fn trigger_immediate_scan(&self) {
        self.shared.wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_backoff_doubles_and_caps_and_resets() {
        let mut b = ReconnectBackoff::new(Duration::from_secs(1), Duration::from_secs(10));
        assert_eq!(b.attempts(), 0);
        assert_eq!(b.next_delay(), Duration::from_secs(1));
        assert_eq!(b.next_delay(), Duration::from_secs(2));
        assert_eq!(b.next_delay(), Duration::from_secs(4));
        assert_eq!(b.next_delay(), Duration::from_secs(8));
        assert_eq!(b.next_delay(), Duration::from_secs(10));
        assert_eq!(b.next_delay(), Duration::from_secs(10));
        assert_eq!(b.attempts(), 6);

        b.reset();
        assert_eq!(b.attempts(), 0);
        assert_eq!(b.next_delay(), Duration::from_secs(1));
    }
}
