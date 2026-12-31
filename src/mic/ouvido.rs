//! Speech ear = Silero VAD v5 (MIT, snakers4/silero-vad). 48 kHz -> 16 kHz (low-pass 7 kHz, 1 of 3 samples), chunks of 512 + 64 of context.
//! The 16 kHz sound also feeds the cough detector, which runs on its own thread.
use super::{ferramentas::Biquad, modelos::Vad};
use crate::util::{F32, Trilha};
use std::sync::{Arc, OnceLock, atomic::{AtomicBool, Ordering::Relaxed}};

pub const FATOR: usize = 3;
/// 20 ms at 16 kHz: how often the cough detector wakes up
pub const PASSO: u64 = 320;

/// What the cough thread sees.
pub struct Som16 { pub som: Trilha, pub prob: F32, pub aberto: AtomicBool, pub fio: OnceLock<std::thread::Thread> }

pub struct Ouvido { pub s: Arc<Som16>, vad: Vad, f: [Biquad; 2], fase: usize, pedaco: Vec<f32> }
impl Ouvido {
    pub fn novo(vad: Vad) -> Self {
        Self { s: Arc::new(Som16 { som: Trilha::nova(1 << 15), prob: F32::default(), aberto: AtomicBool::new(true), fio: OnceLock::new() }), vad,
            f: [Biquad::passa(false, 7000., 0.5412), Biquad::passa(false, 7000., 1.3066)], fase: 0, pedaco: vec![0.; 64] }
    }
    pub fn zerar(&mut self) { self.vad.zerar(); self.pedaco.clear(); self.pedaco.resize(64, 0.); self.fase = 0; self.s.prob.por(0.); for f in &mut self.f { f.zerar() } }
    /// One 48 kHz sample. Some(chance of speech) when a chunk just ran.
    pub fn ouvir(&mut self, x: f32) -> Option<f32> {
        let y = self.f[0].passo(x);
        let y = self.f[1].passo(y);
        self.fase += 1;
        if self.fase < FATOR { return None }
        self.fase = 0;
        self.s.som.por([y].into_iter());
        if self.s.som.escritos() % PASSO == 0 && let Some(t) = self.s.fio.get() { t.unpark() }
        self.pedaco.push(y);
        if self.pedaco.len() < 576 { return None }
        let p = self.vad.rodar(&self.pedaco).unwrap_or(1.);    // a broken ear never closes the gate
        self.pedaco.copy_within(512.., 0); self.pedaco.truncate(64);
        self.s.prob.por(p);
        Some(p)
    }
    pub fn prob(&self) -> f32 { self.s.prob.ler() }
    pub fn aberto(&self, v: bool) { self.s.aberto.store(v, Relaxed) }
}
