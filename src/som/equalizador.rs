//! Equalizer engine. Pass bands, graphic bars and tone run in parallel: y = x + sum((G-1) * H(x)); the headphone correction, peaks and shelves in series after it.
use crate::filtro::{Banda, Coef, HZ, Tipo, coef};
use std::sync::{Arc, Mutex};

/// One octave-ish bar of the graphic mode as the ear hears it (the drawn curve uses filtro::Q_GRAFICO).
const Q_BARRA: f64 = 1.084095 + (3.33 - 1.084095) * 5. / 27.;
const FADE: usize = 48000 * 30 / 1000;

/// Everything one side's equalizer plays.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Ajuste {
    pub pre: f64, pub graves: f64, pub agudos: f64,
    pub bandas: Vec<Banda>,
    /// AutoEQ headphone correction, with its own preamp
    pub correcao: Vec<Banda>, pub correcao_pre: f64,
}

impl Ajuste {
    pub fn barras(g: &[f64; 10]) -> Vec<Banda> { HZ.iter().zip(g).map(|(&f, &g)| Banda { t: Tipo::Faixa, f, g, q: Q_BARRA, on: true }).collect() }
    pub fn pre_db(&self) -> f64 { self.pre + self.correcao_pre.min(0.) }
}

fn db(v: f64) -> f64 { 10f64.powf(v / 20.) }

/// One biquad (transposed direct form II), both channels.
struct Secao { k: Coef, fator: f64, z1: [f64; 2], z2: [f64; 2] }

impl Secao {
    fn nova(k: Coef, fator: f64) -> Self { Self { k, fator, z1: [0.; 2], z2: [0.; 2] } }
    #[inline(always)]
    fn passo(&mut self, x: [f64; 2]) -> [f64; 2] {
        let [b0, b1, b2, a1, a2] = self.k;
        let mut y = [0.; 2];
        for c in 0..2 {
            y[c] = b0 * x[c] + self.z1[c];
            self.z1[c] = b1 * x[c] - a1 * y[c] + self.z2[c];
            self.z2[c] = b2 * x[c] - a2 * y[c];
        }
        y
    }
}

struct Conjunto { par: Vec<Secao>, ser: Vec<Secao>, ganho: f64 }

impl Conjunto {
    fn novo(a: &Ajuste) -> Self {
        let (mut par, mut ser) = (vec![], vec![]);
        if a.graves.abs() > 0.01 { par.push(Secao::nova(coef(Tipo::PassaBaixa, 90., 0.8, 0.), db(a.graves) - 1.)) }
        if a.agudos.abs() > 0.01 { par.push(Secao::nova(coef(Tipo::PassaAlta, 10000., 0.6, 0.), db(a.agudos) - 1.)) }
        for b in a.correcao.iter().filter(|b| b.on && b.g.abs() >= 0.005) { ser.push(Secao::nova(coef(b.t, b.f.clamp(10., 23000.), b.q.clamp(0.1, 12.), b.g.clamp(-24., 24.)), 0.)) }
        for b in a.bandas.iter().filter(|b| b.on) {
            let (f, q, g) = (b.f.clamp(10., 24000.), b.q.clamp(0.1, 12.), b.g.clamp(-15., 15.));
            if g.abs() < 0.005 { continue }
            if b.t.passa() || b.t == Tipo::Faixa { par.push(Secao::nova(coef(b.t, f, q, 0.), db(g) - 1.)) } else { ser.push(Secao::nova(coef(b.t, f, q, g), 0.)) }
        }
        Self { par, ser, ganho: db(a.pre) * db(a.correcao_pre.min(0.)) }
    }
    /// Memory goes on only in filters that did not change; a changed one starts at rest, hidden by the crossfade.
    fn herdar(&mut self, velho: &Self) {
        for (novos, velhos) in [(&mut self.par, &velho.par), (&mut self.ser, &velho.ser)] {
            let mut usado = vec![false; velhos.len()];
            for n in novos {
                if let Some(j) = (0..velhos.len()).find(|&j| !usado[j] && velhos[j].k == n.k && velhos[j].fator == n.fator) { usado[j] = true; (n.z1, n.z2) = (velhos[j].z1, velhos[j].z2) }
            }
        }
    }
    #[inline(always)]
    fn amostra(&mut self, x: [f64; 2]) -> [f64; 2] {
        let mut y = x;
        for s in &mut self.par { let h = s.passo(x); y[0] += s.fator * h[0]; y[1] += s.fator * h[1] }
        for s in &mut self.ser { y = s.passo(y) }
        [y[0] * self.ganho, y[1] * self.ganho]
    }
}

/// Where the screen leaves the next setting for the audio thread.
pub type Pedido = Arc<Mutex<Option<Ajuste>>>;

/// A new setting runs together with the old one for 30 ms; a request during the fade waits for its end.
#[derive(Default)]
pub struct Equalizador { pub pedido: Pedido, atual: Option<Conjunto>, velho: Option<Conjunto>, pos: usize }

impl Equalizador {
    pub fn novo(pedido: Pedido) -> Self { Self { pedido, ..Default::default() } }
    /// Forgets the sound that went through; the setting stays.
    pub fn zerar(&mut self) { self.velho = None; if let Some(c) = &mut self.atual { for s in c.par.iter_mut().chain(&mut c.ser) { (s.z1, s.z2) = ([0.; 2], [0.; 2]) } } }
    pub fn processar(&mut self, lr: &mut [f32]) {
        if self.velho.is_none() && let Some(a) = self.pedido.try_lock().ok().and_then(|mut p| p.take()) {
            let mut c = Conjunto::novo(&a);
            if let Some(v) = self.atual.take() { c.herdar(&v); self.velho = Some(v); self.pos = 0 }
            self.atual = Some(c);
        }
        let Some(c) = &mut self.atual else { return };
        let mut resto = lr;
        if let Some(v) = &mut self.velho {
            let n = (FADE - self.pos).min(resto.len() / 2);
            let (fade, r) = resto.split_at_mut(n * 2);
            for q in fade.chunks_exact_mut(2) {
                let t = self.pos as f64 / FADE as f64;
                let x = [q[0].into(), q[1].into()];
                let (a, b) = (v.amostra(x), c.amostra(x));
                for i in 0..2 { q[i] = (a[i] * (1. - t) + b[i] * t) as f32 }
                self.pos += 1;
            }
            if self.pos >= FADE { self.velho = None }
            resto = r;
        }
        if c.par.is_empty() && c.ser.is_empty() && c.ganho == 1. { return }
        for q in resto.chunks_exact_mut(2) { let y = c.amostra([q[0].into(), q[1].into()]); q[0] = y[0] as f32; q[1] = y[1] as f32 }
    }
}
