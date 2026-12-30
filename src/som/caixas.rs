//! Som 3D: the PC sound in 15 ideal speakers + sub around the head. What reaches each ear is the measured response of a real head
//! (SADIE II, person H11) for each speaker's direction. No room, no echo. Bass under 80 Hz goes to the sub, without direction.
use super::receptor::{B, CAIXAS, Fft, K, LUGAR, N, Receptor};
use realfft::num_complex::Complex64 as C64;
use std::{f64::consts::PI, time::{Duration, Instant}};

/// n, taps, then az[n], elev[n], hrir[n][taps][2] (f32, little endian)
static CABECA: &[u8] = include_bytes!("../../dados/cabeca-h11.bin");
/// Brings the raw head to the loudness of the plain sound (center speaker, 250-2000 Hz); measured once in the C# FAH.
const GANHO: f64 = 0.9842478588819699;
const ANEL: usize = 8192;
/// 7.1 cable position of FL FR C BL BR SL SR
const CANAL: [usize; 7] = [0, 1, 2, 4, 5, 6, 7];

/// Both ears' response for one direction: the 3 nearest measured ones mixed by closeness; the left side is the right one mirrored.
fn resposta(az: f64, el: f64) -> [Vec<f64>; 2] {
    let f = |i: usize| f64::from(f32::from_le_bytes(CABECA[8 + 4 * i..12 + 4 * i].try_into().unwrap()));
    let u = |i: usize| u32::from_le_bytes(CABECA[i..i + 4].try_into().unwrap()) as usize;
    let (n, taps) = (u(0), u(4));
    let (ta, te) = (az.abs().to_radians(), el.to_radians());
    let mut d: Vec<(f64, usize)> = (0..n).map(|i| { let (a, e) = (f(i).to_radians(), f(n + i).to_radians()); (e.sin() * te.sin() + e.cos() * te.cos() * (a - ta).cos(), i) }).collect();
    d.sort_by(|a, b| b.0.total_cmp(&a.0));
    let w: Vec<f64> = d[..3].iter().map(|(c, _)| 1. / c.clamp(-1., 1.).acos().max(1e-4)).collect();
    let soma: f64 = w.iter().sum();
    let ouvido = |e: usize| -> Vec<f64> { (0..taps).map(|t| (0..3).map(|j| w[j] / soma * f(2 * n + (d[j].1 * taps + t) * 2 + e)).sum::<f64>() * GANHO).collect() };
    if az < 0. { [ouvido(1), ouvido(0)] } else { [ouvido(0), ouvido(1)] }
}

/// 24 dB/octave Linkwitz-Riley at 80 Hz = the same section twice.
#[derive(Clone)]
struct Corte { k: [f64; 5], z: [[f64; 4]; 2] }
impl Corte {
    fn novo(alta: bool) -> Self {
        let w = 2. * PI * 80. / 48000.;
        let (c, al) = (w.cos(), w.sin() / (2. * 0.707));
        let (b0, b1) = if alta { ((1. + c) / 2., -(1. + c)) } else { ((1. - c) / 2., 1. - c) };
        Self { k: [b0, b1, b0, -2. * c, 1. - al].map(|v| v / (1. + al)), z: [[0.; 4]; 2] }
    }
    fn processar(&mut self, x: &mut [f64; B]) {
        if x.iter().all(|v| *v == 0.) && self.z.iter().flatten().all(|v| v.abs() <= 1e-30) { self.z = Default::default(); return }
        let q = self.k;
        for z in &mut self.z {
            let [mut x1, mut x2, mut y1, mut y2] = *z;
            for v in x.iter_mut() { let y = q[0] * *v + q[1] * x1 + q[2] * x2 - q[3] * y1 - q[4] * y2; (x2, x1, y2, y1) = (x1, *v, y1, y); *v = y }
            *z = [x1, x2, y1, y2];
        }
    }
}

pub struct Caixas {
    fft: Fft, resp: Vec<[Vec<C64>; 2]>, ant: Vec<[f64; B]>, esp: Vec<C64>, ouvidos: [Vec<C64>; 2],
    receptor: Receptor, x: Box<[[f64; B]; CAIXAS]>,
    altos: Vec<Corte>, baixo: Corte, ganho_sub: f64, sub: [f64; B], sub_prox: [f64; B],
    ent: Vec<f32>, we: usize, ne: usize, sai: Vec<f32>, rd: usize, ns: usize,
    ultimo: Option<Instant>, sete_ate: Option<Instant>,
}

impl Caixas {
    pub fn nova() -> Self {
        let mut fft = Fft::nova();
        let resp = LUGAR.iter().map(|&(az, el)| resposta(az, el).map(|h| { fft.real.fill(0.); fft.real[..h.len()].copy_from_slice(&h); let mut x = vec![C64::ZERO; K]; fft.ida(&mut x); x })).collect();
        // the sub plays as loud as the center speaker at 100 Hz
        let w = 2. * PI * 100. / 48000.;
        let e: f64 = resposta(0., 0.).iter().map(|h| h.iter().enumerate().map(|(i, v)| C64::from_polar(*v, -w * i as f64)).sum::<C64>().norm_sqr()).sum();
        let z = vec![C64::ZERO; K];
        Self {
            fft, resp, ant: vec![[0.; B]; CAIXAS], esp: z.clone(), ouvidos: [z.clone(), z], receptor: Receptor::novo(), x: Box::new([[0.; B]; CAIXAS]),
            altos: vec![Corte::novo(true); CAIXAS], baixo: Corte::novo(false), ganho_sub: (e / 2.).sqrt(), sub: [0.; B], sub_prox: [0.; B],
            ent: vec![0.; ANEL * 8], we: 0, ne: 0, sai: vec![0.; ANEL * 2], rd: 0, ns: 0, ultimo: None, sete_ate: None,
        }
    }

    /// `ent`: 8 interleaved channels (7.1 cable) or None = plain stereo already in `lr`. The result goes to `lr`, one block late.
    pub fn processar(&mut self, ent: Option<&[f32]>, lr: &mut [f32]) {
        let agora = Instant::now();
        if self.ultimo.is_none_or(|t| agora - t > Duration::from_millis(300)) {
            self.receptor.limpar(); self.sub_prox.fill(0.); self.sai.fill(0.);
            (self.we, self.ne, self.rd, self.ns, self.sete_ate) = (0, 0, 0, B, None);
        }
        self.ultimo = Some(agora);
        let q = lr.len() / 2;
        for i in 0..q.min(ANEL - self.ne) {
            let w = (self.we + self.ne) % ANEL * 8;
            match ent { Some(e) => self.ent[w..w + 8].copy_from_slice(&e[i * 8..i * 8 + 8]), None => { self.ent[w..w + 2].copy_from_slice(&lr[2 * i..2 * i + 2]); self.ent[w + 2..w + 8].fill(0.) } }
            self.ne += 1;
        }
        if ent.is_some() { self.sete_ate = Some(agora + Duration::from_secs(10)) }
        let sete = self.sete_ate.is_some_and(|t| agora < t);
        while self.ne >= B && self.ns + B <= ANEL { self.bloco(sete) }
        let n = q.min(self.ns);
        for i in 0..n { let r = self.rd * 2; lr[2 * i..2 * i + 2].copy_from_slice(&self.sai[r..r + 2]); self.rd = (self.rd + 1) % ANEL }
        self.ns -= n;
        lr[2 * n..].fill(0.);
    }

    fn bloco(&mut self, sete: bool) {
        let ent = &self.ent[self.we * 8..(self.we + B) * 8];     // the ring is a multiple of B: a block never wraps
        for (x, c) in self.x.iter_mut().zip(CANAL) { for (x, q) in x.iter_mut().zip(ent.chunks_exact(8)) { *x = q[c].into() } }
        // the LFE is mixed 10 dB down and waits one block, like the decoder
        self.sub = self.sub_prox;
        for (s, q) in self.sub_prox.iter_mut().zip(ent.chunks_exact(8)) { *s = f64::from(q[3]) * 3.1623 }
        self.we = (self.we + B) % ANEL; self.ne -= B;
        self.receptor.bloco(&mut self.x, sete);
        // stereo is copied into every speaker: their bass adds up, so it is averaged
        let g = if sete { 1. } else { 1. / CAIXAS as f64 };
        for (x, c) in self.x.iter_mut().zip(&mut self.altos) { for (s, x) in self.sub.iter_mut().zip(x.iter()) { *s += g * x } c.processar(x) }
        self.baixo.processar(&mut self.sub);

        for o in &mut self.ouvidos { o.fill(C64::ZERO) }
        for ((x, ant), resp) in self.x.iter().zip(&mut self.ant).zip(&self.resp) {
            let nada = x.iter().all(|v| *v == 0.) && ant.iter().all(|v| *v == 0.);
            if nada { continue }
            self.fft.real[..B].copy_from_slice(ant); self.fft.real[B..N].copy_from_slice(x); *ant = *x;
            self.fft.ida(&mut self.esp);
            for (o, h) in self.ouvidos.iter_mut().zip(resp) { for ((o, x), h) in o.iter_mut().zip(&self.esp).zip(h) { *o += x * h } }
        }
        let w = (self.rd + self.ns) % ANEL;
        for (e, o) in self.ouvidos.iter_mut().enumerate() {
            self.fft.volta(o);
            for i in 0..B { self.sai[(w + i) % ANEL * 2 + e] = (self.fft.real[B + i] + self.sub[i] * self.ganho_sub) as f32 }
        }
        self.ns += B;
    }
}
