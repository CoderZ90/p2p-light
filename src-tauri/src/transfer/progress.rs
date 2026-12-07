use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Meter {
    started: Option<Instant>,
    last_chunk: Option<Instant>,
    bytes: u64,
    skipped_bytes: u64,
    reconnecting: usize,
}

#[derive(Serialize)]
pub(super) struct Progress {
    id: Uuid,
    filename: String,
    peer: String,
    size: u64,
    bytes: u64,
    bytes_per_second: Option<u64>,
    remaining_seconds: Option<u64>,
    started: bool,
    reconnecting: bool,
}

impl Meter {
    pub fn begin_reconnect(&mut self) {
        self.reconnecting += 1;
    }

    pub fn end_reconnect(&mut self) {
        self.reconnecting -= 1;
    }
    pub fn start(&mut self) {
        self.started.get_or_insert_with(Instant::now);
    }

    pub fn add_bytes(&mut self, length: usize) {
        self.bytes += length as u64;
        self.last_chunk = Some(Instant::now());
    }

    pub fn skip_bytes(&mut self, length: u64) {
        self.skipped_bytes += length;
    }

    pub fn snapshot(
        &self,
        id: Uuid,
        filename: &str,
        peer: &str,
        size: u64,
        now: Instant,
    ) -> Progress {
        let speed = self.started.zip(self.last_chunk).and_then(|(start, last)| {
            let elapsed = now.duration_since(start).as_secs_f64();
            (elapsed >= 0.1 && now.duration_since(last) < Duration::from_secs(2))
                .then(|| ((self.bytes as f64 / elapsed).round() as u64).max(1))
        });
        let completed = self.bytes + self.skipped_bytes;
        Progress {
            id,
            filename: filename.into(),
            peer: peer.into(),
            size,
            bytes: completed,
            bytes_per_second: speed,
            remaining_seconds: speed.map(|rate| size.saturating_sub(completed).div_ceil(rate)),
            started: self.started.is_some(),
            reconnecting: self.reconnecting != 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_remaining_time_and_omits_stalled_speed() {
        let now = Instant::now();
        let mut meter = Meter {
            reconnecting: 0,
            started: Some(now - Duration::from_secs(2)),
            last_chunk: Some(now),
            bytes: 2_000,
            skipped_bytes: 0,
        };
        let snapshot = meter.snapshot(Uuid::nil(), "file", "peer", 5_000, now);
        assert_eq!(snapshot.bytes_per_second, Some(1_000));
        assert_eq!(snapshot.remaining_seconds, Some(3));
        meter.skip_bytes(1_000);
        let snapshot = meter.snapshot(Uuid::nil(), "file", "peer", 5_000, now);
        assert_eq!(snapshot.bytes, 3_000);
        assert_eq!(snapshot.bytes_per_second, Some(1_000));
        assert_eq!(snapshot.remaining_seconds, Some(2));
        meter.last_chunk = Some(now - Duration::from_secs(3));
        let snapshot = meter.snapshot(Uuid::nil(), "file", "peer", 5_000, now);
        assert_eq!(snapshot.remaining_seconds, None);
    }
}
