//! Small shared pieces: numbers and sound rings read by one thread while another writes.
use std::{sync::atomic::{AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}}, sync::OnceLock, time::Instant};

#[derive(Default)]
pub struct F32(AtomicU32);
impl F32 {
    pub fn novo(v: f32) -> Self { Self(AtomicU32::new(v.to_bits())) }
    pub fn ler(&self) -> f32 { f32::from_bits(self.0.load(Relaxed)) }
    pub fn por(&self, v: f32) { self.0.store(v.to_bits(), Relaxed) }
    /// Keeps the highest value until somebody takes it.
    pub fn pico(&self, v: f32) { if v > self.ler() { self.por(v) } }
    pub fn tomar(&self) -> f32 { f32::from_bits(self.0.swap(0, Relaxed)) }
}

/// Milliseconds since the program started.
pub fn agora() -> u64 { static I: OnceLock<Instant> = OnceLock::new(); I.get_or_init(Instant::now).elapsed().as_millis() as u64 }

/// The last N samples (N = power of 2): one writer, any readers. A reader that was overtaken gets None / one odd drawn frame, never a crash.
pub struct Trilha { buf: Box<[F32]>, n: AtomicU64 }
impl Trilha {
    pub fn nova(tam: usize) -> Self { Self { buf: (0..tam).map(|_| F32::default()).collect(), n: AtomicU64::new(0) } }
    /// Samples written since the start.
    pub fn escritos(&self) -> u64 { self.n.load(Acquire) }
    pub fn por(&self, x: impl Iterator<Item = f32>) {
        let (mut n, m) = (self.n.load(Relaxed), self.buf.len() - 1);
        for v in x { self.buf[n as usize & m].por(v); n += 1 }
        self.n.store(n, Release);
    }
    /// Copies the samples that end at `ate`; false = not there yet or already overwritten.
    pub fn copiar(&self, para: &mut [f32], ate: u64) -> bool {
        let n = para.len() as u64;
        if ate < n || ate > self.escritos() { return false }
        for (i, p) in para.iter_mut().enumerate() { *p = self.buf[(ate - n) as usize + i & (self.buf.len() - 1)].ler() }
        self.escritos() - (ate - n) <= self.buf.len() as u64
    }
}

/// Broken samples (a program or driver that sends NaN, infinity or nonsense) must never reach a filter: its memory would stay broken for good.
pub fn sanear(x: &mut [f32]) { for v in x { *v = if v.is_finite() { v.clamp(-16., 16.) } else { 0. } } }
/// Step of a blend that takes n samples, towards 0 or 1.
pub fn rampa(g: &mut f32, on: bool, n: f32) -> f32 { *g = if on { (*g + 1. / n).min(1.) } else { (*g - 1. / n).max(0.) }; *g }

pub fn db_f(db: f32) -> f32 { 10f32.powf(db / 20.) }
