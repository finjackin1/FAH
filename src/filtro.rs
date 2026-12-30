//! Filter math shared by the screen (curve) and, later, the engine. Same formulas as the C# FAH (Filtros.cs / equalizador.js).
use std::f64::consts::PI;

pub const HZ: [f64; 10] = [31., 62., 125., 250., 500., 1000., 2000., 4000., 8000., 16000.];
pub const Q_GRAFICO: f64 = 1.5;
const TAXA: f64 = 48000.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tipo { Pico, Grave, Agudo, PassaBaixa, PassaAlta, Faixa }

impl Tipo {
    pub const TODOS: [Tipo; 5] = [Tipo::Pico, Tipo::Grave, Tipo::Agudo, Tipo::PassaBaixa, Tipo::PassaAlta];
    pub fn passa(self) -> bool { matches!(self, Tipo::PassaBaixa | Tipo::PassaAlta) }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Banda { pub t: Tipo, pub f: f64, pub g: f64, pub q: f64, pub on: bool }

/// b0 b1 b2 a1 a2, already divided by a0.
pub type Coef = [f64; 5];

pub fn coef(t: Tipo, f: f64, q: f64, db: f64) -> Coef {
    let w = 2. * PI * f.min(TAXA / 2. - 1.) / TAXA;
    let (s, c) = w.sin_cos();
    let al = s / (2. * q.max(1e-3));
    let a = 10f64.powf(db / 40.);
    let r = 2. * a.sqrt() * al;
    let (b, d) = match t {
        Tipo::PassaBaixa => ([(1. - c) / 2., 1. - c, (1. - c) / 2.], [1. + al, -2. * c, 1. - al]),
        Tipo::PassaAlta => ([(1. + c) / 2., -(1. + c), (1. + c) / 2.], [1. + al, -2. * c, 1. - al]),
        Tipo::Faixa => ([al, 0., -al], [1. + al, -2. * c, 1. - al]),
        Tipo::Pico => ([1. + al * a, -2. * c, 1. - al * a], [1. + al / a, -2. * c, 1. - al / a]),
        Tipo::Grave => ([a * ((a + 1.) - (a - 1.) * c + r), 2. * a * ((a - 1.) - (a + 1.) * c), a * ((a + 1.) - (a - 1.) * c - r)],
            [(a + 1.) + (a - 1.) * c + r, -2. * ((a - 1.) + (a + 1.) * c), (a + 1.) + (a - 1.) * c - r]),
        Tipo::Agudo => ([a * ((a + 1.) + (a - 1.) * c + r), -2. * a * ((a - 1.) + (a + 1.) * c), a * ((a + 1.) + (a - 1.) * c - r)],
            [(a + 1.) - (a - 1.) * c + r, 2. * ((a - 1.) - (a + 1.) * c), (a + 1.) - (a - 1.) * c - r]),
    };
    [b[0] / d[0], b[1] / d[0], b[2] / d[0], d[1] / d[0], d[2] / d[0]]
}

fn h(k: &Coef, f: f64) -> (f64, f64) {
    let w = 2. * PI * f / TAXA;
    let (s1, c1) = (-w.sin(), w.cos());
    let (s2, c2) = (-(2. * w).sin(), (2. * w).cos());
    let (nr, ni) = (k[0] + k[1] * c1 + k[2] * c2, k[1] * s1 + k[2] * s2);
    let (dr, di) = (1. + k[3] * c1 + k[4] * c2, k[3] * s1 + k[4] * s2);
    let d = dr * dr + di * di;
    ((nr * dr + ni * di) / d, (ni * dr - nr * di) / d)
}

fn ganho(db: f64) -> f64 { 10f64.powf(db / 20.) - 1. }

/// Coefficients of one sound, ready to be evaluated at many frequencies. Pass bands and graphic bars are parallel, the rest in series.
#[derive(Default)]
pub struct Resposta { par: Vec<(Coef, f64)>, ser: Vec<Coef> }

impl Resposta {
    pub fn grafico(g: &[f64; 10]) -> Self {
        Self { par: HZ.iter().zip(g).filter(|(_, g)| **g != 0.).map(|(&f, &g)| (coef(Tipo::Faixa, f, Q_GRAFICO, 0.), ganho(g))).collect(), ser: vec![] }
    }
    pub fn param(bandas: &[Banda]) -> Self {
        let mut r = Self::default();
        for b in bandas.iter().filter(|b| b.on && b.g.abs() >= 0.005) {
            if b.t.passa() { r.par.push((coef(b.t, b.f, b.q, 0.), ganho(b.g))) } else { r.ser.push(coef(b.t, b.f, b.q, b.g)) }
        }
        r
    }
    pub fn serie(ser: Vec<Coef>) -> Self { Self { par: vec![], ser } }
    pub fn db(&self, f: f64) -> f64 {
        let (mut tr, mut ti) = (1., 0.);
        for (k, g) in &self.par { let (r, i) = h(k, f); tr += g * r; ti += g * i; }
        let m = self.ser.iter().fold(f64::hypot(tr, ti), |m, k| { let (r, i) = h(k, f); m * r.hypot(i) });
        20. * m.max(1e-9).log10()
    }
}

/// Monotone cubic through the points: never overshoots, flat outside.
pub struct Monotona { x: [f64; 10], y: [f64; 10], m: [f64; 10] }

impl Monotona {
    pub fn nova(x: [f64; 10], y: [f64; 10]) -> Self {
        let d: [f64; 9] = std::array::from_fn(|i| (y[i + 1] - y[i]) / (x[i + 1] - x[i]));
        let m = std::array::from_fn(|i| if i == 0 || i == 9 || d[i - 1] * d[i] <= 0. { 0. } else { 2. * d[i - 1] * d[i] / (d[i - 1] + d[i]) });
        Self { x, y, m }
    }
    pub fn em(&self, v: f64) -> f64 {
        let Self { x, y, m } = self;
        if v <= x[0] { return y[0] }
        if v >= x[9] { return y[9] }
        let i = (0..9).find(|&i| v <= x[i + 1]).unwrap();
        let l = x[i + 1] - x[i];
        let s = (v - x[i]) / l;
        let (a, b) = (s * s, s * s * s);
        (2. * b - 3. * a + 1.) * y[i] + (b - 2. * a + s) * l * m[i] + (3. * a - 2. * b) * y[i + 1] + (b - a) * l * m[i + 1]
    }
}
