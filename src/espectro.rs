//! Sound bars: 64 bands (20 Hz to 20 kHz) before and after a point of the chain. The audio thread only copies; the screen does the math.
use crate::util::{F32, Trilha, agora};
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex32};
use std::{cell::OnceCell, sync::{Arc, atomic::{AtomicU32, AtomicU64, Ordering::Relaxed}}};

pub const NB: usize = 64;
const N: usize = 4096;
const TAM: usize = 1 << 14;
/// Power of a full-scale sine through the Hann window = 0 dB
const SENO: f64 = 0.09375;
/// The music is shown at this level, whatever the player volume; under the second one it is silence
const ALVO: f64 = -26.;
const SILENCIO: f64 = -75.;

/// Taps written by the audio thread.
pub struct Espectro { antes: Trilha, meio: Trilha, depois: Trilha, atraso: AtomicU32, pub pre: F32, quando: AtomicU64 }
impl Default for Espectro { fn default() -> Self { Self { antes: Trilha::nova(TAM), meio: Trilha::nova(TAM), depois: Trilha::nova(TAM), atraso: AtomicU32::new(0), pre: F32::default(), quando: AtomicU64::new(0) } } }
impl Espectro {
    pub fn antes(&self, x: impl Iterator<Item = f32>) { self.antes.por(x) }
    pub fn meio(&self, x: impl Iterator<Item = f32>) { self.meio.por(x) }
    /// Closes the block. atraso = how late `meio` comes after `antes` (samples).
    pub fn depois(&self, x: impl Iterator<Item = f32>, atraso: usize) { self.depois.por(x); self.atraso.store(atraso as u32, Relaxed); self.quando.store(agora().max(1), Relaxed) }
    /// Sound passed here in the last moments.
    pub fn vivo(&self) -> bool { let q = self.quando.load(Relaxed); q > 0 && agora() - q <= 150 }
}

/// The math, kept by the screen.
pub struct Leitura { fft: Arc<dyn RealToComplex<f32>>, jan: Vec<f32>, x: Vec<f32>, esp: Vec<Complex32>, faixas: Vec<(f64, f64, f64)>, nivel: Option<f64> }
impl Leitura {
    fn nova() -> Self {
        let f = |i: usize| 22.2 * (18000f64 / 22.2).powf(i as f64 / NB as f64);
        let bin = 48000. / N as f64;
        Self { fft: RealFftPlanner::new().plan_fft_forward(N), jan: (0..N).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / N as f64).cos()) as f32 / N as f32).collect(), x: vec![0.; N], esp: vec![Complex32::ZERO; N / 2 + 1], nivel: None,
            // limits in FFT bins (never narrower than one) and the usual 4.5 dB/octave tilt of analyzers
            faixas: (0..NB).map(|i| { let (a, b) = (f(i), f(i + 1)); let c = (a * b).sqrt(); let meio = ((b - a) / bin).max(1.) / 2.; (c / bin - meio, c / bin + meio, 1.5 * (c / 1000.).log2()) }).collect() }
    }
    /// Power per bin of the N samples that end `antes` samples ago.
    fn potencia(&mut self, t: &Trilha, antes: u64) -> bool {
        if !t.copiar(&mut self.x, t.escritos().saturating_sub(antes)) { return false }
        for (x, j) in self.x.iter_mut().zip(&self.jan) { *x *= j }
        self.fft.process(&mut self.x, &mut self.esp).is_ok()
    }
    fn banda(&self, b: usize) -> f64 {
        let (lo, hi, _) = self.faixas[b];
        let s: f64 = ((lo.round() as usize).max(1)..=(hi.round() as usize).min(N / 2 - 1)).map(|k| (hi.min(k as f64 + 0.5) - lo.max(k as f64 - 0.5)).max(0.) * f64::from(self.esp[k].norm_sqr())).sum();
        10. * (s / SENO + 1e-20).log10()
    }
    fn bandas(&self, soma: f64) -> [f32; NB] { std::array::from_fn(|b| (self.banda(b) + self.faixas[b].2 + soma).max(-120.) as f32) }

    /// dB per band entering and leaving the equalizer. auto = drawn at the same size whatever the player volume.
    pub fn par(&mut self, e: &Espectro, auto: bool) -> Option<[[f32; NB]; 2]> {
        if !e.vivo() || !self.potencia(&e.antes, 0) { return None }
        let mut g = 0.;
        if auto {
            let l = 10. * (self.esp[1..N / 2].iter().map(|c| f64::from(c.norm_sqr())).sum::<f64>() / SENO + 1e-20).log10();
            if l <= SILENCIO { return Some([[-120.; NB]; 2]) }
            let n = self.nivel.map_or(l, |n| n + (l - n) * if l > n { 0.1 } else { 0.0075 });
            self.nivel = Some(n);
            g = (ALVO - n).clamp(-20., 60.);
        }
        let a = self.bandas(g);
        if !self.potencia(&e.depois, 0) { return None }
        // a negative preamp is only headroom: given back
        Some([a, self.bandas(g - f64::from(e.pre.ler().min(0.)))])
    }
    /// Voice leaving the chain (dB per band) and how many dB the noise cancel took from each band.
    pub fn ruido(&mut self, e: &Espectro) -> Option<[[f32; NB]; 2]> {
        if !e.vivo() || !self.potencia(&e.antes, e.atraso.load(Relaxed).into()) { return None }
        let de: [f64; NB] = std::array::from_fn(|b| self.banda(b));
        if !self.potencia(&e.meio, 0) { return None }
        let tirou = std::array::from_fn(|b| { let p = self.banda(b); if de[b].max(p) > -100. { (de[b] - p).clamp(0., 80.) as f32 } else { 0. } });
        if !self.potencia(&e.depois, 0) { return None }
        Some([self.bandas(0.), tirou])
    }
}

/// Made only when a screen with bars opens.
#[derive(Default)]
pub struct Preguicosa(OnceCell<Leitura>);
impl Preguicosa { pub fn abrir(&mut self) -> &mut Leitura { self.0.get_or_init(Leitura::nova); self.0.get_mut().unwrap() } }
