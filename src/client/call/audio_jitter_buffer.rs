use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Jitter buffer para audio RTP (Opus)
///
/// Diseño:
/// - Target delay (~80ms)
/// - Hard limit (~200ms)
/// - Drop controlado para evitar acumulación
pub struct AudioJitterBuffer {
    buffer: BTreeMap<u16, AudioPacket>,
    expected_seq: u16,
    initialized: bool,

    // timing
    target_delay: Duration,
    max_delay: Duration,
}

struct AudioPacket {
    arrival: Instant,
    payload: Vec<u8>,
}

impl AudioJitterBuffer {
    /// target_ms: delay ideal (ej 80ms)
    /// max_ms: límite duro (ej 200ms)
    pub fn new(target_ms: u64, max_ms: u64) -> Self {
        Self {
            buffer: BTreeMap::new(),
            expected_seq: 0,
            initialized: false,
            target_delay: Duration::from_millis(target_ms),
            max_delay: Duration::from_millis(max_ms),
        }
    }

    pub fn insert(&mut self, seq: u16, payload: Vec<u8>) {
        if !self.initialized {
            self.expected_seq = seq;
            self.initialized = true;
        }

        self.buffer.insert(
            seq,
            AudioPacket {
                arrival: Instant::now(),
                payload,
            },
        );

        self.enforce_limits();
    }

    pub fn pop(&mut self) -> Option<Vec<u8>> {
        if !self.initialized {
            return None;
        }

        // Caso ideal
        if let Some(pkt) = self.buffer.remove(&self.expected_seq) {
            self.expected_seq = self.expected_seq.wrapping_add(1);
            return Some(pkt.payload);
        }

        // ¿Estamos esperando demasiado?
        if let Some(pkt) = self.buffer.get(&self.expected_seq) {
            if pkt.arrival.elapsed() > self.target_delay {
                // pérdida tolerable
                self.expected_seq = self.expected_seq.wrapping_add(1);
                return Some(Vec::new()); // silencio
            }
        }

        None
    }

    fn enforce_limits(&mut self) {
        if self.buffer.is_empty() {
            return;
        }

        let now = Instant::now();

        // Tiempo del paquete más viejo
        let oldest_age = if let Some(oldest) = self.buffer.iter().next() {
            now.duration_since(oldest.1.arrival)
        } else {
            return;
        };

        // Hard limit: cortar sin piedad
        if oldest_age > self.max_delay {
            // saltar hacia el paquete más reciente
            if let Some((&seq, _)) = self.buffer.iter().next_back() {
                self.expected_seq = seq;
            }
            self.buffer.clear();
            return;
        }

        // Soft limit: buffer demasiado grande → avanzar
        if oldest_age > self.target_delay * 2 {
            self.expected_seq = self.expected_seq.wrapping_add(1);
        }
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
        self.initialized = false;
    }
}
