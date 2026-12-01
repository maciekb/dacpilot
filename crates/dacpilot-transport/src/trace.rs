use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use dacpilot_protocol::{format_hex, TraceDirection, TraceEntry, TransportKind};
use tokio::sync::broadcast;

const MAX_TRACE_ENTRIES: usize = 500;

/// Thread-safe TX/RX frame capture buffer (off by default with a single atomic check).
pub struct ProtocolTracer {
    enabled: AtomicBool,
    seq: AtomicU64,
    entries: Mutex<VecDeque<TraceEntry>>,
    tx: broadcast::Sender<TraceEntry>,
}

impl ProtocolTracer {
    fn new() -> Self {
        let (tx, _) = broadcast::channel(128);
        Self {
            enabled: AtomicBool::new(false),
            seq: AtomicU64::new(0),
            entries: Mutex::new(VecDeque::with_capacity(MAX_TRACE_ENTRIES)),
            tx,
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn record(
        &self,
        transport: TransportKind,
        direction: TraceDirection,
        summary: impl Into<String>,
        bytes: &[u8],
    ) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let entry = TraceEntry {
            seq,
            timestamp_ms,
            transport,
            direction,
            summary: summary.into(),
            hex: format_hex(bytes),
        };
        if let Ok(mut guard) = self.entries.lock() {
            if guard.len() >= MAX_TRACE_ENTRIES {
                guard.pop_front();
            }
            guard.push_back(entry.clone());
        }
        let _ = self.tx.send(entry);
    }

    pub fn snapshot(&self) -> Vec<TraceEntry> {
        self.entries
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.clear();
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TraceEntry> {
        self.tx.subscribe()
    }
}

pub fn protocol_tracer() -> &'static ProtocolTracer {
    static TRACER: OnceLock<ProtocolTracer> = OnceLock::new();
    TRACER.get_or_init(ProtocolTracer::new)
}
