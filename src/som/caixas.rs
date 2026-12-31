//! Som 3D: the PC sound in 15 ideal speakers + sub around the head. What reaches each ear is the measured response of a real head
//! (SADIE II, person H11) for each speaker's direction. No room, no echo. Bass under 80 Hz goes to the sub, without direction.
//! Plain stereo (music, video) goes through fixed filters: every speaker plays the whole sound of its side. 7.1 goes through the decoder.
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

/// Plain stereo: how loud each speaker plays the whole sound of its side (the center one plays the middle of both).
struct Palco { frente: f64, centro: f64, copia: f64, alto: f64 }
/// The front leads by 8 dB, so the voice stays in front and the sides open around.
const PALCO: Palco = Palco { frente: 1., centro: 1., copia: 0.4, alto: 0.4 };
/// Brings it to the loudness the 3D always had (measured with a song).
const FORCA: f64 = 1.15;
/// Stereo as fixed filters, one per ear: same side, other side, and the bass level. Nothing is taken apart, so nothing can sound torn.
fn cheio(p: &Palco) -> ([Vec<f64>; 2], f64) {
    const G: usize = 8192;
    let mut plano = realfft::RealFftPlanner::<f64>::new();
    let (ida, volta) = (plano.plan_fft_forward(G), plano.plan_fft_inverse(G));
    let esp = |h: &[f64]| { let mut t = vec![0.; G]; t[..h.len()].copy_from_slice(h); let mut x = ida.make_output_vec(); ida.process(&mut t, &mut x).unwrap(); x };
    let soma = |de: &mut dyn FnMut(usize) -> f64| { let mut o = [vec![], vec![]]; for (i, &(az, el)) in LUGAR.iter().enumerate() { let g = de(i); if g == 0. || az > 0. { continue } let h = resposta(az, el);
        for e in 0..2 { o[e].resize(h[0].len(), 0.); for t in 0..h[0].len() { o[e][t] += g * if az == 0. { 0.25 * (h[0][t] + h[1][t]) } else { h[e][t] } } } } o };
    let mut h = soma(&mut |i| match i { 0 => p.frente, 2 => p.centro, 9..15 => p.alto, _ => p.copia });
    let so = soma(&mut |i| f64::from(u8::from(i == 0)));
    // loudness by thirds of an octave
    let liso = |v: Vec<f64>| -> Vec<f64> { let mut s = vec![0.]; for v in &v { s.push(s[s.len() - 1] + v) } (0..v.len()).map(|k| { let (a, b) = ((k as f64 / 1.122) as usize, ((k as f64 * 1.122) as usize + 1).min(v.len())); (s[b] - s[a]) / (b - a) as f64 }).collect() };
    let (a, b) = (esp(&h[0]), esp(&h[1]));
    let nova = liso(a.iter().zip(&b).map(|(a, b)| 0.5 * (a.norm_sqr() + b.norm_sqr()) + 0.25 * (a + b).norm_sqr()).collect());
    let alvo = { let (a, b) = (esp(&so[0]), esp(&so[1])); liso(a.iter().zip(&b).map(|(a, b)| a.norm_sqr() + b.norm_sqr()).collect()) };
    {
        // the many speakers together must have the tone of the front one: minimum phase correction (from the log of its size)
        let bin = |f: f64| (f * G as f64 / 48000.) as usize;
        let mut l: Vec<C64> = (0..=G / 2).map(|k| { let k = k.clamp(bin(100.), bin(18000.)); C64::from((0.5 * (alvo[k] / nova[k]).ln()).clamp(-1.4, 1.4)) }).collect();
        let mut c = vec![0.; G]; volta.process(&mut l, &mut c).unwrap();
        for v in &mut c { *v /= G as f64 } for v in &mut c[1..G / 2] { *v *= 2. } c[G / 2 + 1..].fill(0.);
        let mut l = ida.make_output_vec(); ida.process(&mut c, &mut l).unwrap();
        for h in &mut h { let mut x = esp(h); for (x, l) in x.iter_mut().zip(&l) { *x *= l.exp() } x[0].im = 0.; x[G / 2].im = 0.; let mut t = vec![0.; G]; volta.process(&mut x, &mut t).unwrap();
            t.truncate(B); let n = t.len(); for (i, v) in t.iter_mut().enumerate() { *v *= if i > n - 128 { 0.5 + 0.5 * (PI * (i - (n - 128)) as f64 / 128.).cos() } else { 1. } / G as f64 } *h = t }
    }
    let (a, b) = (esp(&h[0]), esp(&h[1]));
    let g: f64 = (17..35).map(|k| (a[k] + b[k]).norm()).sum::<f64>() / 18. / 2.;
    (h, g)
}

struct Dois { filtro: [Vec<C64>; 2], grave: f64, ant: [[f64; B]; 2], altos: [Corte; 2], baixo: Corte, esp: [Vec<C64>; 2] }
impl Dois {
    fn novo(fft: &mut Fft) -> Self {
        let (h, g) = cheio(&PALCO);
        let filtro = h.map(|h| { fft.real.fill(0.); for (r, v) in fft.real.iter_mut().zip(&h) { *r = v * FORCA } let mut x = vec![C64::ZERO; K]; fft.ida(&mut x); x });
        Self { filtro, grave: g * FORCA, ant: [[0.; B]; 2], altos: [Corte::novo(true), Corte::novo(true)], baixo: Corte::novo(false), esp: [vec![C64::ZERO; K], vec![C64::ZERO; K]] }
    }
    fn zerar(&mut self) { for a in &mut self.ant { a.fill(0.) } for c in self.altos.iter_mut().chain([&mut self.baixo]) { c.z = Default::default() } }
    /// `x`: left and right in, both ears out.
    fn bloco(&mut self, fft: &mut Fft, x: &mut [[f64; B]; 2]) {
        let mut sub: [f64; B] = std::array::from_fn(|i| x[0][i] + x[1][i]);
        self.baixo.processar(&mut sub);
        for ((x, ant), (c, e)) in x.iter_mut().zip(&mut self.ant).zip(self.altos.iter_mut().zip(&mut self.esp)) {
            c.processar(x);
            fft.real[..B].copy_from_slice(ant); fft.real[B..N].copy_from_slice(x); *ant = *x;
            fft.ida(e);
        }
        let ([a, b], [mesmo, outro]) = (&mut self.esp, &self.filtro);
        for ((a, b), (m, o)) in a.iter_mut().zip(b.iter_mut()).zip(mesmo.iter().zip(outro)) { (*a, *b) = (*a * m + *b * o, *b * m + *a * o) }
        for (e, x) in self.esp.iter_mut().zip(x) { fft.volta(e); for ((x, r), s) in x.iter_mut().zip(&fft.real[B..]).zip(&sub) { *x = r + s * self.grave } }
    }
}

pub struct Caixas {
    dois: Dois, toca: Option<bool>, vem: u32,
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
        let dois = Dois::novo(&mut fft);
        Self {
            dois, toca: None, vem: 0, fft, resp, ant: vec![[0.; B]; CAIXAS], esp: z.clone(), ouvidos: [z.clone(), z], receptor: Receptor::novo(), x: Box::new([[0.; B]; CAIXAS]),
            altos: vec![Corte::novo(true); CAIXAS], baixo: Corte::novo(false), ganho_sub: (e / 2.).sqrt(), sub: [0.; B], sub_prox: [0.; B],
            ent: vec![0.; ANEL * 8], we: 0, ne: 0, sai: vec![0.; ANEL * 2], rd: 0, ns: 0, ultimo: None, sete_ate: None,
        }
    }

    /// Forgets the sound that went through.
    pub fn zerar(&mut self) { self.ultimo = None; self.zerar_sete(); self.dois.zerar() }
    fn zerar_sete(&mut self) { self.receptor.limpar(); self.sub_prox.fill(0.); for a in &mut self.ant { a.fill(0.) } for c in self.altos.iter_mut().chain([&mut self.baixo]) { c.z = Default::default() } }

    /// `ent`: 8 interleaved channels (7.1 cable) or None = plain stereo already in `lr`. The result goes to `lr`, one block late.
    pub fn processar(&mut self, ent: Option<&[f32]>, lr: &mut [f32]) {
        let agora = Instant::now();
        if self.ultimo.is_none_or(|t| agora - t > Duration::from_millis(300)) {
            self.zerar_sete(); self.dois.zerar(); self.sai.fill(0.);
            (self.we, self.ne, self.rd, self.ns, self.sete_ate, self.toca, self.vem) = (0, 0, 0, B, None, None, 0);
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
        // going from one way to the other: the new one fills its memory for two blocks, unheard, then both cross in one
        let era = *self.toca.get_or_insert(sete);
        if era == sete { self.vem = 0 } else { if self.vem == 0 { if sete { self.zerar_sete() } else { self.dois.zerar() } } self.vem += 1 }
        let cruza = self.vem == 3;
        if cruza { self.toca = Some(sete); self.vem = 0 }
        let os_dois = era != sete;
        let mut lr = [[0.; B]; 2];
        let q = self.we * 8;
        for (i, q) in self.ent[q..q + B * 8].chunks_exact(8).enumerate() { (lr[0][i], lr[1][i]) = (q[0].into(), q[1].into()) }
        if !sete || os_dois { self.dois.bloco(&mut self.fft, &mut lr) }
        if sete || os_dois {
            let y = self.bloco_sete();
            for (a, b) in lr.iter_mut().zip(&y) { for (i, (a, b)) in a.iter_mut().zip(b).enumerate() { let t = if !os_dois { 1. } else if !cruza { f64::from(u8::from(era)) } else { let t = (i as f64 + 0.5) / B as f64; if sete { t } else { 1. - t } }; *a += (b - *a) * t } }
        }
        self.we = (self.we + B) % ANEL; self.ne -= B;
        let w = (self.rd + self.ns) % ANEL;
        for (e, y) in lr.iter().enumerate() { for (i, v) in y.iter().enumerate() { self.sai[(w + i) % ANEL * 2 + e] = *v as f32 } }
        self.ns += B;
    }

    fn bloco_sete(&mut self) -> [[f64; B]; 2] {
        let ent = &self.ent[self.we * 8..(self.we + B) * 8];     // the ring is a multiple of B: a block never wraps
        for (x, c) in self.x.iter_mut().zip(CANAL) { for (x, q) in x.iter_mut().zip(ent.chunks_exact(8)) { *x = q[c].into() } }
        // the LFE is mixed 10 dB down and waits one block, like the decoder
        self.sub = self.sub_prox;
        for (s, q) in self.sub_prox.iter_mut().zip(ent.chunks_exact(8)) { *s = f64::from(q[3]) * 3.1623 }
        self.receptor.bloco(&mut self.x);
        for (x, c) in self.x.iter_mut().zip(&mut self.altos) { for (s, x) in self.sub.iter_mut().zip(x.iter()) { *s += x } c.processar(x) }
        self.baixo.processar(&mut self.sub);

        for o in &mut self.ouvidos { o.fill(C64::ZERO) }
        for ((x, ant), resp) in self.x.iter().zip(&mut self.ant).zip(&self.resp) {
            let nada = x.iter().all(|v| *v == 0.) && ant.iter().all(|v| *v == 0.);
            if nada { continue }
            self.fft.real[..B].copy_from_slice(ant); self.fft.real[B..N].copy_from_slice(x); *ant = *x;
            self.fft.ida(&mut self.esp);
            for (o, h) in self.ouvidos.iter_mut().zip(resp) { for ((o, x), h) in o.iter_mut().zip(&self.esp).zip(h) { *o += x * h } }
        }
        let mut y = [[0.; B]; 2];
        for (o, y) in self.ouvidos.iter_mut().zip(&mut y) { self.fft.volta(o); for (i, y) in y.iter_mut().enumerate() { *y = self.fft.real[B + i] + self.sub[i] * self.ganho_sub } }
        y
    }
}

#[cfg(test)]
mod palco {
    use super::*;
    fn sorte(s: &mut u32) -> f32 { *s ^= *s << 13; *s ^= *s >> 17; *s ^= *s << 5; *s as f32 / u32::MAX as f32 - 0.5 }
    fn toca(x: &[f32]) -> Vec<f32> { let mut y = x.to_vec(); let mut c = Caixas::nova(); for b in y.chunks_exact_mut(960) { c.processar(None, b) } y }
    /// Every speaker plays the whole song: what comes out of two sounds together is exactly the sum of each one alone. When the decoder took stereo
    /// apart by frequency (it sounded like a bad MP3) this did not hold.
    #[test] fn estereo_inteiro() {
        let (mut s, n) = (5u32, 48000 * 2);
        let a: Vec<f32> = (0..n).flat_map(|i| { let t = i as f32 / 48000.; let v = (t * 440. * 6.2832).sin() * 0.2 * (t * 3.).sin().abs(); [v, v * 0.4] }).collect();
        let b: Vec<f32> = (0..n).flat_map(|i| { let g = if i / 9000 % 2 == 0 { 0.2 } else { 0.01 }; [sorte(&mut s) * g, sorte(&mut s) * g] }).collect();
        let (ya, yb, yc) = (toca(&a), toca(&b), toca(&a.iter().zip(&b).map(|(a, b)| a + b).collect::<Vec<_>>()));
        let (e, t) = yc.iter().zip(ya.iter().zip(&yb)).fold((0f64, 0f64), |(e, t), (c, (a, b))| (e + f64::from(c - a - b).powi(2), t + f64::from(*c).powi(2)));
        assert!(t > 1. && 10. * (e / t).log10() < -110., "{}", 10. * (e / t).log10());
        // a sound of the left stays on the left, one of the middle in the middle
        let lado = |g: f32| { let mut s = 5u32; let y = toca(&(0..48000).flat_map(|_| { let v = sorte(&mut s) * 0.2; [v, v * g] }).collect::<Vec<_>>()); let f = |c: usize| y.iter().skip(c).step_by(2).map(|v| f64::from(*v).powi(2)).sum::<f64>(); 10. * (f(0) / f(1)).log10() };
        assert!(lado(0.) > 5. && lado(1.).abs() < 0.01, "{} {}", lado(0.), lado(1.));
    }
    /// From music to a 7.1 game and back: no jump.
    #[test] fn troca_sem_estalo() {
        let mut c = Caixas::nova();
        let (mut y, mut n) = (vec![], 0usize);
        for b in 0..60 {
            if b == 40 { c.sete_ate = None }
            let mut q: Vec<f32> = (0..480).flat_map(|_| { n += 1; let v = (n as f32 / 48000. * 100. * 6.2832).sin() * 0.2; [v, v] }).collect();
            let e: Vec<f32> = q.chunks_exact(2).flat_map(|q| [q[0], q[1], 0., 0., 0., 0., 0., 0.]).collect();
            c.processar((20..40).contains(&b).then_some(&e[..]), &mut q); y.extend(q);
        }
        // the fastest normal step of this tone is 0.0026 times its size (at most twice the input)
        let salto = y[2 * 4800..].windows(3).map(|w| (w[2] - w[0]).abs()).fold(0., f32::max);
        assert!(salto < 0.02, "{salto}");
    }
}
