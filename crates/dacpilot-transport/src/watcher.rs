use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use tokio::sync::{mpsc, Notify};

use crate::{BleBtr17Transport, TransportError, UsbBtr17Transport};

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

/// Seam isolating hardware presence probes from `DeviceWatcher` scheduling & edge detection.
pub trait PresenceProbe: Send + Sync {
    fn is_usb_present(&self) -> BoxFuture<'_, bool>;
    fn probe_ble(&self, scan_timeout: Duration) -> BoxFuture<'_, Result<bool, TransportError>>;
}

/// Production hardware presence probe using `hidapi` and `btleplug`.
pub struct HardwarePresenceProbe;

impl PresenceProbe for HardwarePresenceProbe {
    fn is_usb_present(&self) -> BoxFuture<'_, bool> {
        Box::pin(async {
            tokio::task::spawn_blocking(UsbBtr17Transport::is_present)
                .await
                .unwrap_or(false)
        })
    }

    fn probe_ble(&self, scan_timeout: Duration) -> BoxFuture<'_, Result<bool, TransportError>> {
        Box::pin(async move { BleBtr17Transport::probe_present(scan_timeout).await })
    }
}

/// Configurable timing parameters for `DeviceWatcher` (production defaults vs fast test ticks).
#[derive(Debug, Clone, Copy)]
pub struct WatcherTiming {
    pub poll_interval: Duration,
    pub disabled_interval: Duration,
    pub ble_scan_timeout: Duration,
    pub ble_found_cooldown: Duration,
    pub usb_retry_cooldown: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
}

impl Default for WatcherTiming {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_millis(1200),
            disabled_interval: Duration::from_secs(2),
            ble_scan_timeout: Duration::from_millis(1600),
            ble_found_cooldown: Duration::from_secs(4),
            usb_retry_cooldown: Duration::from_secs(2),
            backoff_min: Duration::from_secs(2),
            backoff_max: Duration::from_secs(15),
        }
    }
}

struct WatcherShared {
    enabled: AtomicBool,
    ble_connected: AtomicBool,
    usb_connected: AtomicBool,
    wants_ble_companion: AtomicBool,
    wake: Notify,
}

/// Lightweight background watcher that detects supported USB HID attach/detach
/// and BLE advertisements for seamless BT ↔ USB switching.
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
        Self::start_with_probe(
            initial_enabled,
            Arc::new(HardwarePresenceProbe),
            WatcherTiming::default(),
        )
    }

    pub fn start_with_probe(
        initial_enabled: bool,
        probe: Arc<dyn PresenceProbe>,
        timing: WatcherTiming,
    ) -> (Self, mpsc::Receiver<WatchEvent>) {
        let shared = Arc::new(WatcherShared {
            enabled: AtomicBool::new(initial_enabled),
            ble_connected: AtomicBool::new(false),
            usb_connected: AtomicBool::new(false),
            wants_ble_companion: AtomicBool::new(false),
            wake: Notify::new(),
        });

        let (tx, rx) = mpsc::channel(16);
        let shared_bg = Arc::clone(&shared);

        let task = tokio::spawn(async move {
            let mut last_usb_present = false;
            let mut ble_backoff = ReconnectBackoff::new(timing.backoff_min, timing.backoff_max);
            let mut next_ble_probe = Instant::now();
            let mut next_usb_retry = Instant::now();

            loop {
                if !shared_bg.enabled.load(Ordering::Relaxed)
                    && !shared_bg.usb_connected.load(Ordering::Relaxed)
                {
                    tokio::select! {
                        _ = shared_bg.wake.notified() => {
                            ble_backoff.reset();
                            next_ble_probe = Instant::now();
                            next_usb_retry = Instant::now();
                            // Re-sync USB baseline when re-enabled
                            last_usb_present = false;
                            continue;
                        }
                        _ = tokio::time::sleep(timing.disabled_interval) => continue,
                    }
                }

                let usb_now = probe.is_usb_present().await;

                if usb_now && !last_usb_present {
                    last_usb_present = true;
                    ble_backoff.reset();
                    next_usb_retry = Instant::now() + timing.usb_retry_cooldown;
                    if tx.send(WatchEvent::UsbAttached).await.is_err() {
                        break;
                    }
                } else if usb_now
                    && !shared_bg.usb_connected.load(Ordering::Relaxed)
                    && Instant::now() >= next_usb_retry
                {
                    // Retry USB attach if the device is physically present but initial connect failed.
                    next_usb_retry = Instant::now() + timing.usb_retry_cooldown;
                    if tx.send(WatchEvent::UsbAttached).await.is_err() {
                        break;
                    }
                } else if !usb_now && last_usb_present {
                    last_usb_present = false;
                    ble_backoff.reset();
                    next_ble_probe = Instant::now();
                    next_usb_retry = Instant::now();
                    if tx.send(WatchEvent::UsbDetached).await.is_err() {
                        break;
                    }
                }

                // Probe BLE when USB is absent, or when a dual-transport USB session wants
                // a concurrent BLE GATT control side-channel (`USB + BLE`).
                let should_probe_ble = (!last_usb_present
                    || shared_bg.wants_ble_companion.load(Ordering::Relaxed))
                    && !shared_bg.ble_connected.load(Ordering::Relaxed);
                if should_probe_ble && Instant::now() >= next_ble_probe {
                    match probe.probe_ble(timing.ble_scan_timeout).await {
                        Ok(true) => {
                            ble_backoff.reset();
                            next_ble_probe = Instant::now() + timing.ble_found_cooldown;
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
                        next_usb_retry = Instant::now();
                    }
                    _ = tokio::time::sleep(timing.poll_interval) => {}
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

    pub fn set_usb_connected(&self, connected: bool) {
        let prev = self.shared.usb_connected.swap(connected, Ordering::Relaxed);
        if !connected && prev {
            self.shared.wake.notify_one();
        }
    }

    /// Allow BLE discovery probes even while USB is connected so dual-transport DACs
    /// (e.g. BTR17 in PC mode) can link a BLE GATT control side-channel.
    pub fn set_wants_ble_companion(&self, wants: bool) {
        let prev = self
            .shared
            .wants_ble_companion
            .swap(wants, Ordering::Relaxed);
        if wants && !prev {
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
    use std::sync::atomic::AtomicUsize;

    use super::*;

    struct FakeProbe {
        usb: AtomicBool,
        ble: AtomicBool,
        ble_calls: AtomicUsize,
    }

    impl FakeProbe {
        fn new(usb: bool, ble: bool) -> Arc<Self> {
            Arc::new(Self {
                usb: AtomicBool::new(usb),
                ble: AtomicBool::new(ble),
                ble_calls: AtomicUsize::new(0),
            })
        }
    }

    impl PresenceProbe for FakeProbe {
        fn is_usb_present(&self) -> BoxFuture<'_, bool> {
            let v = self.usb.load(Ordering::Relaxed);
            Box::pin(async move { v })
        }

        fn probe_ble(&self, _scan_timeout: Duration) -> BoxFuture<'_, Result<bool, TransportError>> {
            self.ble_calls.fetch_add(1, Ordering::Relaxed);
            let v = self.ble.load(Ordering::Relaxed);
            Box::pin(async move { Ok(v) })
        }
    }

    fn fast_timing() -> WatcherTiming {
        WatcherTiming {
            poll_interval: Duration::from_millis(15),
            disabled_interval: Duration::from_millis(20),
            ble_scan_timeout: Duration::from_millis(5),
            ble_found_cooldown: Duration::from_millis(50),
            usb_retry_cooldown: Duration::from_millis(30),
            backoff_min: Duration::from_millis(10),
            backoff_max: Duration::from_millis(40),
        }
    }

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

    #[tokio::test]
    async fn watcher_emits_usb_attach_detach_and_falls_back_to_ble() {
        let probe = FakeProbe::new(true, true);
        let (watcher, mut rx) =
            DeviceWatcher::start_with_probe(true, probe.clone(), fast_timing());

        let first = tokio::time::timeout(Duration::from_millis(200), rx.recv())
            .await
            .unwrap();
        assert_eq!(first, Some(WatchEvent::UsbAttached));
        assert_eq!(probe.ble_calls.load(Ordering::Relaxed), 0);

        // Detach USB -> emits UsbDetached and probes BLE
        probe.usb.store(false, Ordering::Relaxed);
        watcher.trigger_immediate_scan();

        let second = tokio::time::timeout(Duration::from_millis(200), rx.recv())
            .await
            .unwrap();
        assert_eq!(second, Some(WatchEvent::UsbDetached));

        let third = tokio::time::timeout(Duration::from_millis(200), rx.recv())
            .await
            .unwrap();
        assert_eq!(third, Some(WatchEvent::BleAvailable));
        assert!(probe.ble_calls.load(Ordering::Relaxed) >= 1);
    }

    #[tokio::test]
    async fn watcher_suppresses_ble_probes_while_ble_connected() {
        let probe = FakeProbe::new(false, true);
        let (watcher, mut rx) =
            DeviceWatcher::start_with_probe(false, probe.clone(), fast_timing());

        watcher.set_ble_connected(true);
        watcher.set_enabled(true);
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(probe.ble_calls.load(Ordering::Relaxed), 0);
        assert!(rx.try_recv().is_err());

        // Disconnect BLE -> watcher wakes and discovers BLE again
        watcher.set_ble_connected(false);
        let ev = tokio::time::timeout(Duration::from_millis(200), rx.recv())
            .await
            .unwrap();
        assert_eq!(ev, Some(WatchEvent::BleAvailable));
    }

    #[tokio::test]
    async fn watcher_retries_usb_attached_until_usb_connected() {
        let probe = FakeProbe::new(true, false);
        let (watcher, mut rx) =
            DeviceWatcher::start_with_probe(true, probe, fast_timing());

        let first = tokio::time::timeout(Duration::from_millis(200), rx.recv())
            .await
            .unwrap();
        assert_eq!(first, Some(WatchEvent::UsbAttached));

        // While usb_connected remains false (e.g., initial XMOS settle failed), watcher retries
        let retry = tokio::time::timeout(Duration::from_millis(200), rx.recv())
            .await
            .unwrap();
        assert_eq!(retry, Some(WatchEvent::UsbAttached));

        // Once connected, no further UsbAttached events fire
        watcher.set_usb_connected(true);
        tokio::time::sleep(Duration::from_millis(60)).await;
        while rx.try_recv().is_ok() {}
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn watcher_probes_ble_companion_while_usb_connected() {
        let probe = FakeProbe::new(true, true);
        let (watcher, mut rx) =
            DeviceWatcher::start_with_probe(true, probe.clone(), fast_timing());

        let first = tokio::time::timeout(Duration::from_millis(200), rx.recv())
            .await
            .unwrap();
        assert_eq!(first, Some(WatchEvent::UsbAttached));
        watcher.set_usb_connected(true);
        assert_eq!(probe.ble_calls.load(Ordering::Relaxed), 0);

        // Request BLE companion side-channel while USB remains connected -> BleAvailable fires
        watcher.set_wants_ble_companion(true);
        let companion = tokio::time::timeout(Duration::from_millis(200), rx.recv())
            .await
            .unwrap();
        assert_eq!(companion, Some(WatchEvent::BleAvailable));

        // Once BLE companion is linked, BLE probing stops
        watcher.set_ble_connected(true);
        watcher.set_wants_ble_companion(false);
        tokio::time::sleep(Duration::from_millis(60)).await;
        let calls_after = probe.ble_calls.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(probe.ble_calls.load(Ordering::Relaxed), calls_after);
    }
}
