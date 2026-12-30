//! Small tools of the mic chain, one channel at 48 kHz.
use std::f64::consts::PI;

/// RBJ biquad, direct form I, single precision.
#[derive(Clone, Copy, Default)]
pub struct Biquad { k: [f32; 5], z: [f32; 4] }
impl Biquad {
    pub fn passa(alta: bool, f: f64, q: f64) -> Self {
        let w = 2. * PI * f / 48000.;
        let (c, al) = (w.cos(), w.sin() / (2. * q));
        let (b0, b1) = if alta { ((1. + c) / 2., -(1. + c)) } else { ((1. - c) / 2., 1. - c) };
        Self { k: [b0, b1, b0, -2. * c, 1. - al].map(|v| (v / (1. + al)) as f32), z: [0.; 4] }
    }
    #[inline]
    pub fn passo(&mut self, x: f32) -> f32 {
        let ([b0, b1, b2, a1, a2], [x1, x2, y1, y2]) = (self.k, self.z);
        let y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        self.z = [x, x1, y, y1];
        y
    }
    pub fn zerar(&mut self) { self.z = [0.; 4] }
}

/// 10 ms fade in and out; nothing leaves while mute.
pub struct Mudo(pub f32);
impl Mudo {
    pub fn processar(&mut self, lr: &mut [f32], mudo: bool) {
        let alvo = if mudo { 0. } else { 1. };
        if self.0 == alvo { if mudo { lr.fill(0.) } return }
        const P: f32 = 1. / 480.;
        for q in lr.chunks_exact_mut(2) { self.0 += (alvo - self.0).clamp(-P, P); q[0] *= self.0; q[1] *= self.0 }
    }
}

/// Stereo mic -> one channel. A dead side (some USB mics) is dropped instead of halving the voice.
pub struct Mono { e: [f64; 2], lado: u8, g: [f32; 2] }
impl Default for Mono { fn default() -> Self { Self { e: [0.; 2], lado: 0, g: [0.5; 2] } } }
impl Mono {
    pub fn processar(&mut self, lr: &[f32], m: &mut [f32]) {
        let mut s = [0f64; 2];
        for q in lr.chunks_exact(2) { for c in 0..2 { s[c] += f64::from(q[c] * q[c]) } }
        for c in 0..2 { self.e[c] = self.e[c] * 0.95 + s[c] * 0.05 }
        let [l, r] = self.e;
        if l > 1e-9 || r > 1e-9 {
            if self.lado != 1 && l > 100. * r { self.lado = 1 } else if self.lado != 2 && r > 100. * l { self.lado = 2 }
            else if self.lado != 0 && l < 30. * r && r < 30. * l { self.lado = 0 }
        }
        let alvo = match self.lado { 0 => [0.5, 0.5], 1 => [1., 0.], _ => [0., 1.] };
        let p = 1. / m.len().max(1) as f32;
        let d = [(alvo[0] - self.g[0]) * p, (alvo[1] - self.g[1]) * p];
        for (x, q) in m.iter_mut().zip(lr.chunks_exact(2)) { self.g[0] += d[0]; self.g[1] += d[1]; *x = q[0] * self.g[0] + q[1] * self.g[1] }
        self.g = alvo;
    }
}

/// "Cortar graves": 80 Hz, 24 dB/octave (desk knocks, hum, wind).
pub struct Corte { a: Biquad, b: Biquad, g: f32 }
impl Default for Corte { fn default() -> Self { Self { a: Biquad::passa(true, 80., 0.541), b: Biquad::passa(true, 80., 1.307), g: 0. } } }
impl Corte {
    pub fn processar(&mut self, m: &mut [f32], ligado: bool) {
        let alvo = if ligado { 1. } else { 0. };
        if !ligado && self.g == 0. { return }
        const P: f32 = 1. / 2400.;
        for x in m { let y = self.b.passo(self.a.passo(*x)); self.g += (alvo - self.g).clamp(-P, P); *x += (y - *x) * self.g }
        if self.g == 0. { self.a.zerar(); self.b.zerar() }
    }
}

/// "Suavizar o S": what is above 4.5 kHz is pulled down while it dominates (s, x, ch), up to 12 dB.
pub struct DeEsser { lp: f32, ea: f32, et: f32, g: f32 }
impl Default for DeEsser { fn default() -> Self { Self { lp: 0., ea: 0., et: 0., g: 1. } } }
impl DeEsser {
    /// forca 0..1
    pub fn processar(&mut self, m: &mut [f32], forca: f32) {
        let off = forca <= 0.005;
        if off && self.g >= 0.999 { return }
        let k = (-2. * PI * 4500. / 48000.).exp() as f32;
        let c = (-1f64 / (8. * 0.001 * 48000.)).exp() as f32;
        let (lim, piso) = (0.62 - 0.45 * forca, crate::util::db_f(-12. * forca));
        for v in m {
            let x = *v;
            self.lp = x + (self.lp - x) * k;
            let hp = x - self.lp;
            self.ea = hp.abs() + (self.ea - hp.abs()) * c; self.et = x.abs() + (self.et - x.abs()) * c;
            let r = self.ea / (self.et + 1e-9);
            let alvo = if off || r <= lim { 1. } else { piso.max(lim / r) };
            self.g += (alvo - self.g) * if alvo < self.g { 0.02 } else { 0.002 };
            *v = self.lp + hp * self.g;
        }
    }
}

/// Fills frames of 480 and gives them back later, on a fixed delay of 479 samples.
pub struct Quadros { ent: Vec<f32>, sai: std::collections::VecDeque<f32> }
impl Default for Quadros { fn default() -> Self { Self { ent: Vec::with_capacity(480), sai: std::collections::VecDeque::with_capacity(1024) } } }
impl Quadros {
    pub fn zerar(&mut self) { self.ent.clear(); self.sai.clear() }
    pub fn passar(&mut self, x: f32, f: impl FnOnce(&mut [f32])) -> f32 {
        self.ent.push(x);
        if self.ent.len() == 480 { f(&mut self.ent); self.sai.extend(&self.ent); self.ent.clear() }
        self.sai.pop_front().unwrap_or(0.)
    }
}

/// What the room is like: background level (lowest smoothed level of the last ~8 s; speech always has short gaps) and voice level (sure speech, ~4 s memory).
pub struct Ambiente { nf: usize, ef: f64, voz_pot: Option<f64>, min: [f32; 8], i: usize, n: usize, cheios: usize, atual: f32, liso: f32, pub piso: f32, pub voz: Option<f32> }
impl Default for Ambiente { fn default() -> Self { Self { nf: 0, ef: 0., voz_pot: None, min: [0.; 8], i: 0, n: 0, cheios: 0, atual: 200., liso: -200., piso: -60., voz: None } } }
impl Ambiente {
    pub fn processar(&mut self, m: &[f32], prob: f32) {
        for x in m {
            self.ef += f64::from(x * x); self.nf += 1;
            if self.nf == 480 { let db = (10. * (self.ef / 480. + 1e-12).log10()) as f32; (self.nf, self.ef) = (0, 0.); self.quadro(db, prob) }
        }
    }
    fn quadro(&mut self, db: f32, prob: f32) {
        let p = |v: f32| 10f32.powf(v / 10.);
        self.liso = if self.liso < -150. { db } else { 10. * (0.6 * p(self.liso) + 0.4 * p(db)).log10() };
        self.atual = self.atual.min(self.liso);
        self.n += 1;
        if self.n >= 100 { self.min[self.i] = self.atual; self.i = (self.i + 1) % 8; self.n = 0; self.atual = 200.; self.cheios = (self.cheios + 1).min(8) }
        self.piso = self.min[..self.cheios].iter().fold(self.atual, |a, b| a.min(*b)) + 1.5;
        if prob > 0.8 && db > self.piso + 6. {
            let pw = 10f64.powf(f64::from(db) / 10.);
            let v = self.voz_pot.map_or(pw, |v| v + (pw - v) * (0.01 / 4.));
            self.voz_pot = Some(v); self.voz = Some((10. * v.log10()) as f32);
        }
    }
    /// 0 = noisy room, 1 = quiet room.
    pub fn calma(&self) -> f32 { ((self.voz.map_or(22., |v| v - self.piso) - 10.) / 20.).clamp(0., 1.) }
}
