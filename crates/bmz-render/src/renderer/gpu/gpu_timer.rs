//! GPU time of each frame from timestamp queries, logged every 2 seconds at debug level
//! (target `bmz_render::gpu_time`). Only when the adapter has timestamp queries inside encoders.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

const SLOTS: usize = 4;
/// resolve_query_set needs 256 byte aligned offsets
const SLOT_STRIDE: u64 = 256;

const FREE: u8 = 0;
const IN_FLIGHT: u8 = 1;
const MAPPING: u8 = 2;
const READY: u8 = 3;

pub(in crate::renderer) struct GpuTimer {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: Vec<wgpu::Buffer>,
    states: Vec<Arc<AtomicU8>>,
    next: usize,
    current: Option<usize>,
    period_ns: f64,
    samples_ms: Vec<f64>,
    started: Instant,
}

impl GpuTimer {
    pub(in crate::renderer) fn features() -> wgpu::Features {
        wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
    }

    pub(in crate::renderer) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(Self::features()) {
            return None;
        }
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("bmz-render gpu timer"),
            ty: wgpu::QueryType::Timestamp,
            count: (SLOTS * 2) as u32,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bmz-render gpu timer resolve"),
            size: SLOT_STRIDE * SLOTS as u64,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = (0..SLOTS)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("bmz-render gpu timer readback"),
                    size: 16,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        Some(Self {
            query_set,
            resolve,
            readback,
            states: (0..SLOTS).map(|_| Arc::new(AtomicU8::new(FREE))).collect(),
            next: 0,
            current: None,
            period_ns: f64::from(queue.get_timestamp_period()),
            samples_ms: Vec::new(),
            started: Instant::now(),
        })
    }

    /// Reads the finished slots, then writes the start timestamp of this frame if a slot is free.
    pub(in crate::renderer) fn begin(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder) {
        let _ = device.poll(wgpu::PollType::Poll);
        for (slot, state) in self.states.iter().enumerate() {
            if state.load(Ordering::Acquire) != READY {
                continue;
            }
            let buffer = &self.readback[slot];
            {
                let data = buffer.slice(..).get_mapped_range();
                let start = u64::from_le_bytes(data[0..8].try_into().unwrap_or_default());
                let end = u64::from_le_bytes(data[8..16].try_into().unwrap_or_default());
                if end > start {
                    self.samples_ms.push((end - start) as f64 * self.period_ns / 1_000_000.0);
                }
            }
            buffer.unmap();
            state.store(FREE, Ordering::Release);
        }
        self.log_if_due();
        let slot = self.next;
        if self.states[slot].load(Ordering::Acquire) != FREE {
            self.current = None;
            return;
        }
        encoder.write_timestamp(&self.query_set, (slot * 2) as u32);
        self.current = Some(slot);
    }

    /// Writes the end timestamp and copies both to the slot's readback buffer.
    pub(in crate::renderer) fn end(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let Some(slot) = self.current else { return };
        encoder.write_timestamp(&self.query_set, (slot * 2 + 1) as u32);
        let offset = SLOT_STRIDE * slot as u64;
        encoder.resolve_query_set(&self.query_set, (slot * 2) as u32..(slot * 2 + 2) as u32, &self.resolve, offset);
        encoder.copy_buffer_to_buffer(&self.resolve, offset, &self.readback[slot], 0, 16);
        self.states[slot].store(IN_FLIGHT, Ordering::Release);
    }

    /// After the submit: maps the slot written this frame.
    pub(in crate::renderer) fn submitted(&mut self) {
        let Some(slot) = self.current.take() else { return };
        let state = Arc::clone(&self.states[slot]);
        state.store(MAPPING, Ordering::Release);
        self.readback[slot].slice(..).map_async(wgpu::MapMode::Read, move |result| {
            state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
        });
        self.next = (slot + 1) % SLOTS;
    }

    fn log_if_due(&mut self) {
        if self.started.elapsed().as_secs_f64() < 2.0 || self.samples_ms.len() < 20 {
            return;
        }
        let samples = &mut self.samples_ms;
        samples.sort_by(f64::total_cmp);
        let pick = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        tracing::debug!(
            target: "bmz_render::gpu_time",
            frames = samples.len(),
            gpu_ms = format!("mean {mean:.3} p50 {:.3} p95 {:.3} p99 {:.3} max {:.3}", pick(0.5), pick(0.95), pick(0.99), pick(1.0)),
            "gpu frame time"
        );
        samples.clear();
        self.started = Instant::now();
    }
}
