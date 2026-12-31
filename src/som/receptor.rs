//! Decoder of the 3D sound, like a home-theater receiver: 7 (7.1 without the LFE) or 2 channels in, 15 speakers out, one block late.
//! 7.1 stays where the game put it, with a little of each pair's ambience sent up; stereo plays in every speaker, with the voice kept in front.
//! Speaker order: 0 L, 1 R, 2 C, 3 Lrs, 4 Rrs, 5 Ls, 6 Rs, 7 Lw, 8 Rw, 9 Ltf, 10 Rtf, 11 Ltm, 12 Rtm, 13 Ltr, 14 Rtr.
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex64 as C64};
use std::{f64::consts::FRAC_PI_2, sync::Arc};

pub const B: usize = 512;
pub const N: usize = 2 * B;
pub const K: usize = B + 1;
pub const CAIXAS: usize = 15;
macro_rules! ordem { ($($n:ident = $v:expr),*) => { $(const $n: usize = $v;)* } }
ordem!(L = 0, R = 1, C = 2, LRS = 3, RRS = 4, LS = 5, RS = 6, LW = 7, RW = 8, LTF = 9, RTF = 10, LTM = 11, RTM = 12, LTR = 13, RTR = 14);
/// Dolby home places (degrees: side, height)
pub const LUGAR: [(f64, f64); CAIXAS] = [(-30., 0.), (30., 0.), (0., 0.), (-145., 0.), (145., 0.), (-100., 0.), (100., 0.), (-60., 0.), (60., 0.),
    (-35., 40.), (35., 40.), (-90., 55.), (90., 55.), (-145., 40.), (145., 40.)];
/// The wide speaker's place between front (30) and side (100)
const POS_LARGA: f64 = (60. - 30.) / (100. - 30.);
/// Ambience routes of the stereo decoder and each one's delay in samples
const ROTA: [(usize, usize); 6] = [(L, R), (LS, RS), (LRS, RRS), (LTF, RTF), (LTM, RTM), (LTR, RTR)];
const ATRASO: [f64; 6] = [0., 120., 240., 72., 168., 240.];
/// All-channel stereo: these copy their side, each with the delay of one route above
const COPIA: [(usize, usize, usize); 6] = [(LW, RW, 3), (LS, RS, 1), (LRS, RRS, 2), (LTF, RTF, 3), (LTM, RTM, 4), (LTR, RTR, 5)];
/// 7.1: a pair and where its ambience goes (speaker, share of the power)
type Alto = &'static [(usize, f64)];
const PARES: [(usize, usize, Alto, Alto); 3] = [(L, R, &[(LTF, 0.7), (LTM, 0.3)], &[(RTF, 0.7), (RTM, 0.3)]),
    (LS, RS, &[(LTF, 0.3), (LTM, 0.4), (LTR, 0.3)], &[(RTF, 0.3), (RTM, 0.4), (RTR, 0.3)]), (LRS, RRS, &[(LTM, 0.3), (LTR, 0.7)], &[(RTM, 0.3), (RTR, 0.7)])];
/// blocks after which the memory of a silent input is gone (0.8^200)
const CAUDA: u32 = 200;

pub type Bloco = [f64; B];
type Espectro = Vec<C64>;
fn vazio(x: &[C64]) -> bool { x.iter().all(|v| v.re == 0. && v.im == 0.) }

/// Real FFT of 1024 points with its work memory.
pub struct Fft { ida: Arc<dyn RealToComplex<f64>>, volta: Arc<dyn ComplexToReal<f64>>, tmp: Vec<C64>, pub real: Vec<f64> }
impl Fft {
    pub fn nova() -> Self { let mut p = RealFftPlanner::new(); let (ida, volta) = (p.plan_fft_forward(N), p.plan_fft_inverse(N));
        Self { tmp: vec![C64::ZERO; ida.get_scratch_len().max(volta.get_scratch_len())], ida, volta, real: vec![0.; N] } }
    /// self.real -> x (self.real is spent)
    pub fn ida(&mut self, x: &mut [C64]) { let _ = self.ida.process_with_scratch(&mut self.real, x, &mut self.tmp); }
    /// x -> self.real (x is spent)
    pub fn volta(&mut self, x: &mut [C64]) { x[0].im = 0.; x[K - 1].im = 0.; let _ = self.volta.process_with_scratch(x, &mut self.real, &mut self.tmp); for v in &mut self.real { *v /= N as f64 } }
}

/// Smoothed powers of a pair and their product, over time.
#[derive(Clone)]
struct Par { a: Vec<f64>, b: Vec<f64>, x: Espectro, quieto: u32 }
#[derive(Clone)]
struct Lado { f: Vec<f64>, s: Vec<f64>, quieto: u32 }

pub struct Receptor {
    fft: Fft, jan: Vec<f64>,
    hist: Vec<Vec<f64>>, s: Vec<Espectro>, o: Vec<Espectro>, sujo: [bool; CAIXAS], cauda: Vec<Bloco>,
    est: Par, pares: Vec<Par>, lados: Vec<Lado>,
    peso: Vec<f64>, fase: Vec<Espectro>, faixa: Vec<(usize, usize, f64)>,
    // smoothing work: running sums, results
    soma: Vec<f64>, somax: Espectro, sa: Vec<f64>, sb: Vec<f64>, sx: Espectro,
}

impl Receptor {
    pub fn novo() -> Self {
        let par = Par { a: vec![0.; K], b: vec![0.; K], x: vec![C64::ZERO; K], quieto: 0 };
        let z = |n| vec![vec![C64::ZERO; K]; n];
        Self {
            fft: Fft::nova(), jan: (0..N).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / N as f64).cos()).sqrt()).collect(),
            hist: vec![vec![0.; N]; 7], s: z(7), o: z(CAIXAS), sujo: [false; CAIXAS], cauda: vec![[0.; B]; CAIXAS],
            est: par.clone(), pares: vec![par; 3], lados: vec![Lado { f: vec![0.; K], s: vec![0.; K], quieto: 0 }; 2],
            // under 150 Hz nothing moves, full from 400 Hz
            peso: (0..K).map(|k| ((k as f64 * 48000. / N as f64 - 150.) / 250.).clamp(0., 1.)).collect(),
            fase: ATRASO.iter().map(|a| (0..K).map(|k| C64::from_polar(1., -std::f64::consts::TAU * k as f64 * a / N as f64)).collect()).collect(),
            faixa: (0..K).map(|k| { let w = (k / 5).max(1); let (a, b) = (k.saturating_sub(w), (k + w).min(K - 1) + 1); (a, b, 1. / (b - a) as f64) }).collect(),
            soma: vec![0.; K + 1], somax: vec![C64::ZERO; K + 1], sa: vec![0.; K], sb: vec![0.; K], sx: vec![C64::ZERO; K],
        }
    }

    pub fn limpar(&mut self) {
        for h in &mut self.hist { h.fill(0.) }
        for c in &mut self.cauda { c.fill(0.) }
        for p in self.pares.iter_mut().chain([&mut self.est]) { p.a.fill(0.); p.b.fill(0.); p.x.fill(C64::ZERO); p.quieto = 0 }
        for l in &mut self.lados { l.f.fill(0.); l.s.fill(0.); l.quieto = 0 }
    }

    /// x[0..7] = FL FR C BL BR SL SR in; x[0..15] = the speakers out.
    pub fn bloco(&mut self, x: &mut [Bloco; CAIXAS], sete: bool) {
        for i in 0..7 {
            let h = &mut self.hist[i];
            h.copy_within(B.., 0); h[B..].copy_from_slice(&x[i]);
            if h.iter().all(|v| *v == 0.) { self.s[i].fill(C64::ZERO); continue }
            for (r, (h, j)) in self.fft.real.iter_mut().zip(h.iter().zip(&self.jan)) { *r = h * j }
            self.fft.ida(&mut self.s[i]);
        }
        for (o, sujo) in self.o.iter_mut().zip(self.sujo) { if sujo { o.fill(C64::ZERO) } }
        if sete {
            for i in 0..7 { self.o[i].copy_from_slice(&self.s[i]) }
            for p in 0..3 { self.ambiente(p) }
            self.larga(0, L, LS, LW); self.larga(1, R, RS, RW);
        } else { self.estereo() }
        for i in 0..CAIXAS {
            let (y, c) = (&mut x[i], &mut self.cauda[i]);
            self.sujo[i] = !vazio(&self.o[i]);
            if !self.sujo[i] { *y = *c; c.fill(0.); continue }
            self.fft.volta(&mut self.o[i]);
            let r = &self.fft.real;
            for k in 0..B { y[k] = c[k] + r[k] * self.jan[k]; c[k] = r[B + k] * self.jan[B + k] }
        }
    }

    /// Running mean over neighbor bins (a fifth of the frequency to each side).
    fn suavizar(soma: &mut [f64], faixa: &[(usize, usize, f64)], de: &[f64], para: &mut [f64]) {
        let mut t = 0.;
        for (s, v) in soma[1..].iter_mut().zip(de) { t += v; *s = t }
        for (p, &(a, b, inv)) in para.iter_mut().zip(faixa) { *p = (soma[b] - soma[a]) * inv }
    }
    fn suavizar_par(&mut self, p: &Par) {
        Self::suavizar(&mut self.soma, &self.faixa, &p.a, &mut self.sa);
        Self::suavizar(&mut self.soma, &self.faixa, &p.b, &mut self.sb);
        let mut t = C64::ZERO;
        for (s, v) in self.somax[1..].iter_mut().zip(&p.x) { t += v; *s = t }
        for (p, &(a, b, inv)) in self.sx.iter_mut().zip(&self.faixa) { *p = (self.somax[b] - self.somax[a]) * inv }
    }

    /// Stereo in every speaker: what both sides share is steered to L / C / R, the ambience goes around, and the others copy their side
    /// 4.4 dB lower and later, so the front wins.
    fn estereo(&mut self) {
        let mut p = std::mem::replace(&mut self.est, Par { a: vec![], b: vec![], x: vec![], quieto: 0 });
        media(&mut p, &self.s[0], &self.s[1], false);
        self.suavizar_par(&p);
        self.est = p;
        let parte = (1f64 / 6.).sqrt();
        for k in 0..K {
            let (l, r, pk) = (self.s[0][k], self.s[1][k], self.peso[k]);
            let (pl, pr, x) = (self.sa[k] + 1e-30, self.sb[k] + 1e-30, self.sx[k]);
            // smaller eigenvalue of the pair = the ambience each side carries
            let amb = (0.5 * (pl + pr) - (0.25 * (pl - pr) * (pl - pr) + x.norm_sqr()).sqrt()).max(0.);
            let (gl, gr) = ((amb / pl).min(1.).sqrt() * pk, (amb / pr).min(1.).sqrt() * pk);
            let (dl, dr) = (l * (1. - gl * gl).sqrt(), r * (1. - gr * gr).sqrt());
            let th = (0.5 * (2. * x.re).atan2(pl - pr)).clamp(0., FRAC_PI_2);
            let (sn, cs) = th.sin_cos();
            let (fonte, resto) = (dl * cs + dr * sn, dl * sn - dr * cs);
            let q = th / FRAC_PI_2;
            let (mut a, mut c, mut b) = if q <= 0.5 { let (s, c) = (q / 0.5 * FRAC_PI_2).sin_cos(); (c, s, 0.) } else { let (s, c) = ((q - 0.5) / 0.5 * FRAC_PI_2).sin_cos(); (0., c, s) };
            let we = 1. - 0.9 * pk;
            a = (1. - we) * a + we * cs; b = (1. - we) * b + we * sn; c *= 1. - we;
            let n = (a * a + c * c + b * b).sqrt() + 1e-30;
            self.o[L][k] = fonte * (a / n) + resto * sn;
            self.o[R][k] = fonte * (b / n) - resto * cs;
            self.o[C][k] = fonte * (c / n);
            if gl <= 1e-6 && gr <= 1e-6 { continue }
            let (al, ar) = (l * gl * parte, r * gr * parte);
            for (i, &(e, d)) in ROTA.iter().enumerate() { let f = self.fase[i][k]; self.o[e][k] += al * f; self.o[d][k] += ar * f }
        }
        for &(e, d, r) in &COPIA { for k in 0..K { let f = self.fase[r][k] * 0.6; let (a, b) = (self.o[L][k] * f, self.o[R][k] * f); self.o[e][k] += a; self.o[d][k] += b } }
    }

    /// One 7.1 pair: a quarter of what the two sides do not share moves up to the ceiling speakers.
    fn ambiente(&mut self, i: usize) {
        let (a, b, ra, rb) = PARES[i];
        let nada = vazio(&self.o[a]) && vazio(&self.o[b]);
        let p = &mut self.pares[i];
        if !nada { p.quieto = 0 } else if p.quieto >= CAUDA { return } else { p.quieto += 1; if p.quieto == CAUDA { p.a.fill(0.); p.b.fill(0.); p.x.fill(C64::ZERO); return } }
        let mut p = std::mem::replace(p, Par { a: vec![], b: vec![], x: vec![], quieto: 0 });
        media(&mut p, &self.o[a], &self.o[b], nada);
        if !nada { self.suavizar_par(&p) }
        self.pares[i] = p;
        if nada { return }
        // sa / sb become: share that stays / share that leaves
        for k in 0..K {
            let (pa, pb) = (self.sa[k], self.sb[k]);
            let pp = pa * pb;
            let coe = (self.sx[k].norm_sqr() / (pp + 1e-30)).sqrt().min(1.);
            let g = ((1. - coe) * (2. * pp.sqrt() / (pa + pb + 1e-30)) * 0.25 * self.peso[k]).clamp(0., 1.);
            let g = if g > 1e-6 { g } else { 0. };
            self.sa[k] = (1. - g).sqrt(); self.sb[k] = g.sqrt();
        }
        for (de, rota) in [(a, ra), (b, rb)] {
            let mut x = std::mem::take(&mut self.o[de]);
            for &(para, parte) in rota { let g = parte.sqrt(); for ((o, x), s) in self.o[para].iter_mut().zip(&x).zip(&self.sb) { *o += x * (s * g) } }
            for (x, f) in x.iter_mut().zip(&self.sa) { *x *= *f }
            self.o[de] = x;
        }
    }

    /// Sound between front and side is spread again over front / wide / side.
    fn larga(&mut self, i: usize, f: usize, s: usize, w: usize) {
        const A: f64 = 0.7;
        let m = &mut self.lados[i];
        for (m, x) in m.f.iter_mut().zip(&self.o[f]) { *m = A * *m + (1. - A) * x.norm_sqr() }
        if !vazio(&self.o[s]) { m.quieto = 0 } else if m.quieto >= CAUDA { return } else { m.quieto += 1; if m.quieto == CAUDA { m.s.fill(0.); return } }
        for (m, x) in m.s.iter_mut().zip(&self.o[s]) { *m = A * *m + (1. - A) * x.norm_sqr() }
        Self::suavizar(&mut self.soma, &self.faixa, &m.f, &mut self.sa);
        Self::suavizar(&mut self.soma, &self.faixa, &m.s, &mut self.sb);
        for k in 0..K {
            let (vf, vs) = (self.sa[k].max(0.).sqrt(), self.sb[k].max(0.).sqrt());
            let nn = vf.hypot(vs);
            let (cs, sn) = if nn > 0. { (vf / nn, vs / nn) } else { (1., 0.) };
            let (a, b) = (self.o[f][k], self.o[s][k]);
            let (p, r) = (a * cs + b * sn, a * sn - b * cs);
            let q = vs.atan2(vf) / FRAC_PI_2;
            let (af, aw, as_) = if q <= POS_LARGA { let (s, c) = (q / POS_LARGA * FRAC_PI_2).sin_cos(); (c, s, 0.) } else { let (s, c) = ((q - POS_LARGA) / (1. - POS_LARGA) * FRAC_PI_2).sin_cos(); (0., c, s) };
            self.o[f][k] = p * af + r * sn;
            self.o[s][k] = p * as_ - r * cs;
            self.o[w][k] += p * aw;
        }
    }
}

fn media(p: &mut Par, a: &[C64], b: &[C64], nada: bool) {
    const AL: f64 = 0.8;
    if nada { for v in p.a.iter_mut().chain(&mut p.b) { *v *= AL } for v in &mut p.x { *v *= AL } return }
    for (m, v) in p.a.iter_mut().zip(a) { *m = AL * *m + (1. - AL) * v.norm_sqr() }
    for (m, v) in p.b.iter_mut().zip(b) { *m = AL * *m + (1. - AL) * v.norm_sqr() }
    for (m, (a, b)) in p.x.iter_mut().zip(a.iter().zip(b)) { *m = *m * AL + a * b.conj() * (1. - AL) }
}
