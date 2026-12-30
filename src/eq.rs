//! Equalizer screen: state, rules of the controls and what the screen draws.
use fah::filtro::*;
use fah::{base::{estado, num as numero, salvar, sim}, espectro::Preguicosa, motor::{MIC, SOM, ajustes::{self, EQ, ORIGINAL}}, predef};
use crate::{Editor, Eq as Tela, Faixa, Giro, Janela, Nome, Ponto, app::{app, tracos}};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use std::{cell::{Cell, RefCell}, fmt::Write, rc::Rc, sync::atomic::Ordering::Relaxed, time::{Duration, Instant}};

const MAX_BANDAS: usize = 15;
const NB: usize = 64;                      // spectrum bars
const PLANO: [f64; 10] = [0.; 10];
const NOMES: [&str; 10] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Chave { Pre, G(usize), Bass, Treble, Teto, BGanho, BFreq, BLarg }

impl Chave {
    fn de(s: &str) -> Option<Self> {
        Some(match s {
            "pre" => Self::Pre, "bass" => Self::Bass, "treble" => Self::Treble, "teto" => Self::Teto,
            "b.g" => Self::BGanho, "b.f" => Self::BFreq, "b.q" => Self::BLarg,
            _ => Self::G(s.strip_prefix("g.")?.parse().ok().filter(|i| *i < 10)?),
        })
    }
    /// min, max, step (0 = free), default
    fn faixa(self) -> (f64, f64, f64, f64) {
        match self {
            Self::Pre | Self::G(_) | Self::BGanho => (-15., 15., 0.5, 0.),
            Self::Bass | Self::Treble => (-10., 10., 0.5, 0.),
            Self::Teto => (-12., 0., 0.5, 0.),
            Self::BFreq => (20., 20000., 0., 1000.),
            Self::BLarg => (0.1, 10., 0.05, 1.),
        }
    }
    fn norm(self, v: f64) -> f64 { let (a, b, ..) = self.faixa(); if self == Self::BFreq { (v / a).ln() / (b / a).ln() } else { (v - a) / (b - a) } }
    fn valor(self, n: f64) -> f64 { let (a, b, ..) = self.faixa(); let n = n.clamp(0., 1.); if self == Self::BFreq { a * (b / a).powf(n) } else { a + n * (b - a) } }
}

/// What glides when a button changes many values at once.
#[derive(Clone)]
struct Valores { pre: f64, bass: f64, treble: f64, g: [f64; 10], bg: Vec<f64> }

enum Arrasto {
    Fader(Chave), Knob { k: Chave, n: f64 },
    Ponto { x0: f64, y0: f64, dx: f64, dy: f64, foi: bool },
    Grupo { base: Vec<f64>, v0: f64, fonte: Fonte, foi: bool },
}
#[derive(PartialEq)]
enum Fonte { Fader, Knob, Ponto { x0: f64, y0: f64 } }

/// What is saved: always the final values, never a frame of a glide.
#[derive(Clone, PartialEq, Debug)]
struct Salvo { param: bool, pre: f64, g: [f64; 10], bandas: Vec<Banda>, bass: f64, treble: f64, teto: f64 }

fn nome_tipo(t: Tipo) -> &'static str { match t { Tipo::Grave => "grave", Tipo::Agudo => "agudo", Tipo::PassaBaixa => "pb", Tipo::PassaAlta => "pa", _ => "pico" } }
impl Salvo {
    fn ler(j: &Value) -> Self {
        Self { param: j["modo"] == "param", pre: numero(&j["pre"], 0.).clamp(-15., 15.), g: std::array::from_fn(|i| numero(&j["g"][i], 0.).clamp(-15., 15.)),
            bandas: j["bandas"].as_array().into_iter().flatten().take(MAX_BANDAS).map(|b| Banda { t: ajustes::tipo(&b["t"]), f: numero(&b["f"], 1000.).clamp(20., 20000.), g: numero(&b["g"], 0.).clamp(-15., 15.), q: numero(&b["q"], 1.).clamp(0.1, 10.), on: sim(&b["on"], true) }).collect(),
            bass: numero(&j["bass"], 0.).clamp(-10., 10.), treble: numero(&j["treble"], 0.).clamp(-10., 10.), teto: numero(&j["teto"], 0.).clamp(-12., 0.) }
    }
    fn por(&self, j: &mut Value) {
        j["modo"] = json!(if self.param { "param" } else { "grafico" }); j["g"] = json!(self.g);
        for (k, v) in [("pre", self.pre), ("bass", self.bass), ("treble", self.treble), ("teto", self.teto)] { j[k] = json!(v) }
        j["bandas"] = self.bandas.iter().map(|b| json!({ "t": nome_tipo(b.t), "f": b.f, "g": b.g, "q": b.q, "on": b.on as i32 })).collect();
    }
}

pub struct Eq {
    salvo: Salvo, zerou: bool,
    /// AutoEQ filters shown over the chart, their drawing and the size it was made for
    correcao: Vec<Banda>, linha: (String, (f64, f64, bool)),
    param: bool, pre: f64, g: [f64; 10], bandas: Vec<Banda>, bass: f64, treble: f64, teto: f64, sel: usize,
    grupo: bool, no_b: bool,
    w: f64, ch: f64,                       // chart width, content height
    arrasto: Option<Arrasto>, pega: bool,
    ultimo_y: Vec<f64>, morfo: Option<(Vec<f64>, Instant, f64)>,
    desliza: Option<(Valores, Valores, Instant)>,
    nasce: Option<(usize, Instant)>, morre: Option<(usize, f64, Instant)>,
    alvo_esp: [[f32; NB]; 2], alt_esp: [[f32; NB]; 2], esp_quando: Instant, esp_vivo: bool, esp_tam: (f64, f64, bool),
}

fn correcao(j: &Value) -> Vec<Banda> { let a = &j["autoeq"]; if sim(&a["on"], false) { predef::filtros(&a["b"]) } else { vec![] } }
fn ease(p: f64) -> f64 { 1. - (1. - p).powi(3) }
fn passado(t: &Instant, ms: f64) -> f64 { (t.elapsed().as_secs_f64() * 1000. / ms).min(1.) }
/// up to 1 decimal, comma, no trailing zero
fn num(v: f64) -> String { let r = (v * 10.).round() / 10.; if r == 0. { "0".into() } else { r.to_string().replace('.', ",") } }
fn com_sinal(v: f64) -> String { format!("{}{}", if v > 0. { "+" } else { "" }, num(v)) }
fn hz(f: f64) -> String { if f >= 999.5 { format!("{}k", (f / 100.).round() / 10.) } else { format!("{} Hz", f.round()) } }

impl Eq {
    fn novo(j: &Value) -> Self {
        let salvo = Salvo::ler(j);
        let Salvo { param, pre, g, bandas, bass, treble, teto } = salvo.clone();
        Self {
            salvo, zerou: false, correcao: correcao(j), linha: Default::default(),
            param, pre, g, bass, treble, teto, sel: (numero(&j["sel"], 0.) as usize).min(bandas.len().saturating_sub(1)), bandas, grupo: false, no_b: false,
            w: 768., ch: 452., arrasto: None, pega: false, ultimo_y: vec![], morfo: None, desliza: None, nasce: None, morre: None,
            alvo_esp: [[0.; NB]; 2], alt_esp: [[0.; NB]; 2], esp_quando: Instant::now(), esp_vivo: false, esp_tam: (0., 0., false),
        }
    }
    /// Where everything is going (a point being deleted is already gone).
    fn alvo(&self) -> Salvo {
        let mut s = Salvo { param: self.param, pre: self.pre, g: self.g, bandas: self.bandas.clone(), bass: self.bass, treble: self.treble, teto: self.teto };
        if let Some((_, v, _)) = &self.desliza { (s.pre, s.g, s.bass, s.treble) = (v.pre, v.g, v.bass, v.treble); for (b, g) in s.bandas.iter_mut().zip(&v.bg) { b.g = *g } }
        if let Some((i, ..)) = self.morre && i < s.bandas.len() { s.bandas.remove(i); }
        s
    }
    /// Another sound came in (preset, undo, other device): the controls glide to it.
    fn carregar(&mut self, j: &Value) {
        self.acabar();
        let s = Salvo::ler(j);
        self.correcao = correcao(j); self.linha.1.0 = 0.;
        if s == self.alvo() { self.salvo = s; return }
        let mut de = self.valores();
        let iguais = s.bandas.len() == self.bandas.len() && s.bandas.iter().zip(&self.bandas).all(|(a, b)| (a.t, a.f, a.q, a.on) == (b.t, b.f, b.q, b.on));
        if !iguais { de.bg = s.bandas.iter().map(|b| b.g).collect(); self.bandas = s.bandas.clone(); self.sel = 0 }
        if (s.param && !iguais) || s.param != self.param { self.morfar(240.) }
        (self.param, self.teto, self.no_b, self.morre, self.nasce, self.arrasto) = (s.param, s.teto, false, None, None, None);
        self.poe(&de, &de, 1.);
        self.desliza = Some((de, Valores { pre: s.pre, bass: s.bass, treble: s.treble, g: s.g, bg: s.bandas.iter().map(|b| b.g).collect() }, Instant::now()));
        self.salvo = s;
    }

    // ---- geometry of the chart (same scale as the sliders in graphic mode) ----
    fn alt(&self) -> f64 { self.ch - if self.param { 108. } else { 48. } }
    fn fx(&self, f: f64) -> f64 { 22. + (f / 20.).ln() / 1000f64.ln() * (self.w - 44.) }
    fn ffx(&self, x: f64) -> f64 { 20. * 1000f64.powf((x - 22.) / (self.w - 44.)) }
    fn fy(&self, g: f64) -> f64 { if self.param { let m = self.alt() / 2.; m - g / 15. * (m - 24.) } else { 32. + (15. - g) / 30. * (self.ch - 112.) } }
    fn ffy(&self, y: f64) -> f64 { let m = self.alt() / 2.; (m - y) / (m - 24.) * 15. }

    fn ler(&self, k: Chave) -> f64 {
        match k {
            Chave::Pre => self.pre, Chave::G(i) => self.g[i], Chave::Bass => self.bass, Chave::Treble => self.treble, Chave::Teto => self.teto,
            Chave::BGanho => self.bandas.get(self.sel).map_or(0., |b| b.g),
            Chave::BFreq => self.bandas.get(self.sel).map_or(1000., |b| b.f),
            Chave::BLarg => self.bandas.get(self.sel).map_or(1., |b| b.q),
        }
    }
    fn gravar(&mut self, k: Chave, v: f64, exato: bool) {
        let (a, b, c, _) = k.faixa();
        let v = if c > 0. && !exato { (v / c).round() * c } else { v }.clamp(a, b);
        let sel = self.sel;
        match k {
            Chave::Pre => self.pre = v, Chave::G(i) => self.g[i] = v, Chave::Bass => self.bass = v, Chave::Treble => self.treble = v, Chave::Teto => self.teto = v,
            _ => if let Some(x) = self.bandas.get_mut(sel) { match k { Chave::BGanho => x.g = v, Chave::BFreq => x.f = v, _ => x.q = v } },
        }
        self.no_b = false;                 // on B and something changed: back to A, so the change is heard
    }
    fn fmt(&self, k: Chave) -> String {
        let v = self.ler(k);
        match k {
            Chave::BFreq => hz(v), Chave::BLarg => format!("{v:.2}").replace('.', ","),
            Chave::Teto if v >= 0. => "Desligado".into(), Chave::Pre | Chave::G(_) => com_sinal(v), _ => com_sinal(v) + " dB",
        }
    }

    // ---- "Mover tudo": one offset for the whole group, limited once, so the curve keeps its shape ----
    fn no_grupo(b: &Banda) -> bool { b.on && !b.t.passa() }
    fn do_grupo(&self, k: Chave) -> bool {
        self.grupo && match k { Chave::G(_) => !self.param, Chave::BGanho => self.param && self.bandas.get(self.sel).is_some_and(Self::no_grupo), _ => false }
    }
    fn base(&self) -> Vec<f64> { if self.param { self.bandas.iter().filter(|b| Self::no_grupo(b)).map(|b| b.g).collect() } else { self.g.to_vec() } }
    fn mover_grupo(&mut self, base: &[f64], d: f64, exato: bool) {
        if base.is_empty() { return }
        let d = if exato { d } else { (d / 0.5).round() * 0.5 };
        let (mi, ma) = base.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
        let d = d.min(15. - ma).max(-15. - mi);
        let novo = base.iter().map(|v| ((v + d) * 1e6).round() / 1e6);
        if self.param { self.bandas.iter_mut().filter(|b| Self::no_grupo(b)).zip(novo).for_each(|(b, v)| b.g = v) } else { self.g.iter_mut().zip(novo).for_each(|(g, v)| *g = v) }
        self.no_b = false;
    }

    fn mexe_bandas(&self) -> bool { if self.param { self.bandas.iter().any(|b| b.on && b.g.abs() >= 0.005) } else { self.g.iter().any(|g| *g != 0.) } }
    fn mexe_tom(&self) -> bool { self.bass.abs() >= 0.01 || self.treble.abs() >= 0.01 }
    fn aceso(&self) -> bool { !self.correcao.is_empty() || self.mexe_bandas() || self.mexe_tom() || self.pre.abs() >= 0.005 || self.teto < 0. }
    fn copiavel(&self) -> bool { if self.param { self.g.iter().any(|g| *g != 0.) } else { self.bandas.iter().any(|b| b.on && b.g.abs() >= 0.005) } }

    /// This mode's EQ rebuilt from the other one: the 10 gains are moved step by step while the two curves get closer.
    fn copiar(&mut self) {
        let grade: Vec<f64> = (0..48).map(|i| 25. * 720f64.powf(i as f64 / 47.)).collect();
        let alvo = if self.param { Resposta::grafico(&self.g) } else { Resposta::param(&self.bandas) };
        let alvo: Vec<f64> = grade.iter().map(|f| alvo.db(*f)).collect();
        let pontos = |g: &[f64; 10]| -> Vec<Banda> { (0..10).map(|i| Banda { t: Tipo::Pico, f: HZ[i], g: g[i], q: Q_GRAFICO, on: true }).collect() };
        let param = self.param;
        let erro = |g: &[f64; 10]| { let r = if param { Resposta::param(&pontos(g)) } else { Resposta::grafico(g) };
            grade.iter().zip(&alvo).map(|(f, a)| (a - r.db(*f)).powi(2)).sum::<f64>() };
        let mut r = PLANO;
        let mut e = erro(&r);
        for passo in [4., 2., 1., 0.5] {
            for _ in 0..40 {
                let mut mexeu = false;
                for i in 0..10 {
                    for d in [passo, -passo] {
                        let antes = r[i];
                        if (antes + d).abs() > 15. { continue }
                        r[i] = antes + d;
                        let x = erro(&r);
                        if x < e - 1e-9 { e = x; mexeu = true; break }
                        r[i] = antes;
                    }
                }
                if !mexeu { break }
            }
        }
        if param { self.bandas = pontos(&r).into_iter().filter(|b| b.g != 0.).collect(); self.sel = 0 } else { self.g = r }
        self.no_b = false;
    }

    fn valores(&self) -> Valores { Valores { pre: self.pre, bass: self.bass, treble: self.treble, g: self.g, bg: self.bandas.iter().map(|b| b.g).collect() } }
    fn poe(&mut self, a: &Valores, b: &Valores, q: f64) {
        let l = |a: f64, b: f64| if q >= 1. { b } else { a + (b - a) * q };
        (self.pre, self.bass, self.treble) = (l(a.pre, b.pre), l(a.bass, b.bass), l(a.treble, b.treble));
        self.g = std::array::from_fn(|i| l(a.g[i], b.g[i]));
        for (x, (a, b)) in self.bandas.iter_mut().zip(a.bg.iter().zip(&b.bg)) { x.g = l(*a, *b) }
    }
    fn deslizar(&mut self, para: Valores) { self.acabar(); self.no_b = false; self.desliza = Some((self.valores(), para, Instant::now())) }
    /// user grabs a control mid-glide: jump to the end first
    fn acabar(&mut self) { if let Some((a, b, _)) = self.desliza.take() { self.poe(&a, &b, 1.) } }
    fn morfar(&mut self, ms: f64) { self.morfo = Some((self.ultimo_y.clone(), Instant::now(), ms)) }

    /// One animation step. false = nothing moving.
    fn anda(&mut self) -> bool {
        let mut vivo = false;
        if let Some((a, b, t)) = self.desliza.take() {
            let p = passado(&t, 280.);
            self.poe(&a, &b, ease(p));
            if p < 1. { self.desliza = Some((a, b, t)); }
            vivo = true;
        }
        if self.morfo.as_ref().is_some_and(|(_, t, ms)| passado(t, *ms) >= 1.) { self.morfo = None; vivo = true }
        if self.nasce.as_ref().is_some_and(|(_, t)| passado(t, 350.) >= 1.) { self.nasce = None; vivo = true }
        if let Some((i, g0, t)) = self.morre {
            let p = passado(&t, 260.);
            if let Some(b) = self.bandas.get_mut(i) { b.g = g0 * (1. - ease(p)) }
            if p >= 1. { self.morre = None; self.bandas.remove(i); if self.sel > i { self.sel -= 1 } self.sel = self.sel.min(self.bandas.len().saturating_sub(1)) }
            vivo = true;
        }
        vivo || self.morfo.is_some() || self.nasce.is_some()
    }

    fn curva(&mut self) -> String {
        let n = (self.w / if self.param { 3. } else { 2. }).round().max(2.) as usize;
        let suave = (!self.param).then(|| Monotona::nova(std::array::from_fn(|i| (i as f64 + 0.5) * self.w / 10.), std::array::from_fn(|i| self.fy(if self.no_b { 0. } else { self.g[i] }))));
        let resp = if self.param && !self.no_b { Resposta::param(&self.bandas) } else { Resposta::default() };
        let mut s = String::with_capacity(n * 14);
        let mut ys = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let x = self.w * i as f64 / n as f64;
            let mut y = match &suave { Some(m) => m.em(x), None => self.fy(resp.db(self.ffx(x).clamp(20., 20000.))) };
            if let Some((de, t, ms)) = self.morfo.as_ref().filter(|m| m.0.len() > 1) {
                let k = i as f64 / n as f64 * (de.len() - 1) as f64;
                let j = (k as usize).min(de.len() - 2);
                let v = de[j] + (de[j + 1] - de[j]) * (k - j as f64);
                y = v + (y - v) * ease(passado(t, *ms));
            }
            ys.push(y);
            let _ = write!(s, "{}{x:.1} {y:.2}", if i == 0 { 'M' } else { 'L' });
        }
        self.ultimo_y = ys;
        s
    }

    /// Point under (x, y): 40 px target, the chosen one first.
    fn ponto_em(&self, x: f64, y: f64) -> Option<usize> {
        let perto = |i: &usize| { let b = &self.bandas[*i]; (self.fx(b.f) - x).hypot(self.fy(b.g) - y) <= 20. };
        Some(self.sel).filter(|i| *i < self.bandas.len()).filter(perto).or_else(|| (0..self.bandas.len()).rev().find(perto))
    }

    /// Engine levels: dB per bar, entering (a) and leaving (d) the equalizer.
    pub fn espectro(&mut self, a: &[f32; NB], d: &[f32; NB]) {
        for (alvo, db) in self.alvo_esp.iter_mut().zip([a, d]) { for (x, v) in alvo.iter_mut().zip(db) { *x = ((v + 66.) / 60.).clamp(0., 1.) } }
        self.esp_quando = Instant::now();
    }
    /// Moves the bars (rise at once, fall 48 dB/s) and returns the 3 drawings, or None when still.
    fn barras(&mut self, dt: f32, z: f64) -> Option<[String; 3]> {
        let px = |v: f64| (v * z).round() / z;             // on whole pixels: sharp and cheaper to draw
        let mudo = self.esp_quando.elapsed() > Duration::from_millis(200);
        let mut vivas = false;
        for (alt, alvo) in self.alt_esp.iter_mut().zip(&self.alvo_esp) {
            for (x, m) in alt.iter_mut().zip(alvo) { let m = if mudo { 0. } else { *m }; *x = if m > *x { *x + (m - *x) * 0.7 } else { m.max(*x - 0.8 * dt) }; vivas |= *x > 0. }
        }
        let tam = (self.w, self.ch, self.param);
        if !vivas && !self.esp_vivo && tam == self.esp_tam { return None }
        (self.esp_vivo, self.esp_tam) = (vivas, tam);
        let (base, topo) = (self.fy(-15.), self.fy(15.));
        let (a, q) = (base - topo, self.w / (NB + 2) as f64);
        let vao = (q * 0.32).min(5.);
        let mut s = [String::new(), String::new(), String::new()];
        for k in 0..NB {
            let (l, lw) = (px((k + 1) as f64 * q + vao / 2.), px(q - vao));
            if !vivas { let _ = write!(s[2], "M{:.2} {:.2}a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z", l + lw / 2. - 2., base - 2.); continue }
            let mut caixa = |i: usize, y0: f64, y1: f64| { let _ = write!(s[i], "M{l:.2} {:.2}h{lw:.2}V{:.2}h-{lw:.2}Z", px(base - y1 * a), px(base - y0 * a)); };
            let e = f64::from(self.alt_esp[0][k]).max(0.02);
            let mais = f64::from(self.alt_esp[1][k]) - e;
            caixa(0, 0., e);
            if mais > 0.02 { caixa(1, e, e + mais) }
        }
        Some(s)
    }

    fn pinta(&mut self, ui: &Janela) {
        let t = ui.global::<Tela>();
        let faixa = |s: &Self, nome: &str, chave: String, k| Faixa { nome: nome.into(), chave: chave.into(), v: s.ler(k) as f32, txt: s.fmt(k).into() };
        let giro = |s: &Self, k: Chave| { let (a, b, ..) = k.faixa(); Giro { n: k.norm(s.ler(k)) as f32, z: if a < 0. { (-a / (b - a)) as f32 } else { 0. }, txt: s.fmt(k).into() } };
        t.set_modo(self.param as i32);
        t.set_pre(faixa(self, "Pré-amp", "pre".into(), Chave::Pre));
        let m = t.get_faixas();
        if m.row_count() == 10 { for i in 0..10 { let f = faixa(self, NOMES[i], format!("g.{i}"), Chave::G(i)); if m.row_data(i).as_ref() != Some(&f) { m.set_row_data(i, f) } } }
        else { t.set_faixas(ModelRc::new(VecModel::from_iter((0..10).map(|i| faixa(self, NOMES[i], format!("g.{i}"), Chave::G(i)))))) }
        t.set_graves(giro(self, Chave::Bass)); t.set_agudos(giro(self, Chave::Treble)); t.set_limite(giro(self, Chave::Teto));
        t.set_curva(self.curva().into());
        t.set_grupo(self.grupo); t.set_no_b(self.no_b); t.set_comparavel(self.mexe_bandas() || self.mexe_tom() || !self.correcao.is_empty()); t.set_copiavel(self.copiavel()); t.set_aceso(self.aceso());
        let medida = (self.w, self.ch, self.param);
        if self.linha.1 != medida {
            let r = Resposta::param(&self.correcao);
            let l = if self.correcao.is_empty() { String::new() } else { tracos((0..=160).map(|i| { let x = self.w * f64::from(i) / 160.; (x, self.fy(r.db(self.ffx(x).clamp(20., 20000.)))) }), 6., 5.) };
            self.linha = (l, medida);
        }
        t.set_correcao(if self.no_b { "" } else { &self.linha.0 }.into());
        let banda = self.bandas.get(self.sel).copied();
        t.set_tem_banda(banda.is_some());
        if let Some(b) = banda {
            t.set_tipo(Tipo::TODOS.iter().position(|x| *x == b.t).unwrap_or(0) as i32); t.set_banda_ligada(b.on);
            t.set_b_ganho(giro(self, Chave::BGanho)); t.set_b_freq(giro(self, Chave::BFreq)); t.set_b_larg(giro(self, Chave::BLarg));
        }
        if self.param {
            let mut ordem: Vec<usize> = (0..self.bandas.len()).collect();
            ordem.sort_by_key(|i| *i == self.sel);
            t.set_pontos(ModelRc::new(VecModel::from_iter(ordem.into_iter().map(|i| { let b = &self.bandas[i];
                let esc = match (&self.morre, &self.nasce) { (Some((m, _, t)), _) if *m == i => 1. - ease(passado(t, 260.)),
                    (_, Some((n, t))) if *n == i => { let p = passado(t, 350.); if p < 0.6 { 1.25 * ease(p / 0.6) } else { 1.25 - 0.25 * (p - 0.6) / 0.4 } } _ => 1. };
                Ponto { x: self.fx(b.f) as f32, y: self.fy(b.g) as f32, num: i as i32 + 1, sel: i == self.sel, ligado: b.on, passa: b.t.passa(), esc: esc as f32 } }))));
        }
        match banda.filter(|_| self.pega) {
            Some(b) => { let y = self.fy(b.g); t.set_dica_x(self.fx(b.f).clamp(80., self.w - 80.) as f32); t.set_dica_y(if y < 68. { y + 24. } else { y - 52. } as f32);
                t.set_dica_txt(format!("{}  ·  {}", self.fmt(Chave::BFreq), self.fmt(Chave::BGanho)).into()) }
            None => t.set_dica_txt("".into()),
        }
    }
}

pub struct TelaEq { eqs: RefCell<[Eq; 2]>, lado: Cell<usize>, ui: slint::Weak<Janela>, tempo: Timer, leitura: RefCell<Preguicosa> }

impl TelaEq {
    /// Changes the side on view, saves what changed, draws, and keeps drawing while something still glides.
    pub fn muda(self: &Rc<Self>, f: impl FnOnce(&mut Eq)) {
        let Some(ui) = self.ui.upgrade() else { return };
        f(&mut self.eqs.borrow_mut()[self.lado.get()]);
        self.guardar();
        self.quadro(&ui);
    }
    /// Saves and plays an edit of the user. The name of the preset goes away when its sound changes.
    fn guardar(&self) {
        let l = self.lado.get();
        let (novo, zerou, no_b) = { let e = &mut self.eqs.borrow_mut()[l]; let n = e.alvo(); if n == e.salvo && !e.zerou && e.no_b == ORIGINAL[l].load(Relaxed) { return } ((std::mem::replace(&mut e.salvo, n.clone()), n), std::mem::take(&mut e.zerou), e.no_b) };
        let (antes, novo) = novo;
        ORIGINAL[l].store(no_b, Relaxed);
        let mut j = estado(EQ[l]);
        if novo != antes || zerou {
            novo.por(&mut j);
            let nome = j["preset"].as_str().unwrap_or("").to_string();
            let so_modo = Salvo { param: antes.param, ..novo.clone() } == antes;
            if zerou { j["autoeq"] = Value::Null; self.eqs.borrow_mut()[l].correcao.clear(); self.eqs.borrow_mut()[l].linha.1.0 = 0.; j["preset"] = json!(if !novo.param { "Plano" } else if predef::meu(&j, &nome) { "" } else { &nome }) }
            else if !so_modo && (predef::meu(&j, &nome) || novo.g != antes.g || novo.bass != antes.bass || novo.treble != antes.treble) { j["preset"] = json!("") }
            salvar(EQ[l], j.clone());
            app(|a| a.eq_mudou());
        }
        ajustes::eq(l, &j);
    }
    /// Somebody else changed the saved sound of a side.
    pub fn recarregar(self: &Rc<Self>, l: usize) {
        ORIGINAL[l].store(false, Relaxed);
        let j = estado(EQ[l]);
        ajustes::eq(l, &j);
        self.eqs.borrow_mut()[l].carregar(&j);
        let Some(ui) = self.ui.upgrade() else { return };
        self.nomes(&ui);
        if l == self.lado.get() { self.quadro(&ui) }
        app(|a| a.eq_mudou());
    }
    pub fn lado(&self) -> usize { self.lado.get() }
    /// Shows the other side.
    pub fn trocar_lado(self: &Rc<Self>, l: usize) {
        self.original();
        let Some(ui) = self.ui.upgrade() else { return };
        { let mut e = self.eqs.borrow_mut(); let (w, ch) = (e[self.lado.get()].w, e[self.lado.get()].ch); (e[l].w, e[l].ch) = (w, ch); e[self.lado.get()].grupo = false; }
        self.lado.set(l);
        let t = ui.global::<Tela>();
        t.set_lado(l as i32); t.set_menu(false);
        self.nomes(&ui); self.quadro(&ui); self.espectro(0.);
    }
    /// Leaving the screen: never stays on B.
    pub fn original(self: &Rc<Self>) { if self.eqs.borrow()[self.lado.get()].no_b { self.muda(|e| { e.no_b = false; e.morfar(150.) }) } }
    pub fn aceso(&self, l: usize) -> bool { self.eqs.borrow()[l].aceso() }
    /// Favourites (sound) and preset list (mic).
    fn nomes(&self, ui: &Janela) {
        let t = ui.global::<Tela>();
        let j = estado(EQ[self.lado.get()]);
        let p = j["preset"].as_str().unwrap_or("");
        let n = |n: &str, meu| Nome { nome: n.into(), on: n == p, meu };
        let favs: Vec<Nome> = if self.lado.get() == 1 { vec![] } else { fah::base::textos(&j["favs"]).iter().filter(|x| predef::existe(&j, x)).map(|x| n(x, false)).collect() };
        t.set_favs(ModelRc::new(VecModel::from(favs)));
        t.set_preset(p.into());
        t.set_presets(ModelRc::new(VecModel::from_iter(predef::MIC.iter().map(|x| n(x.0, false)).chain(predef::meus(&j).iter().map(|x| n(x, true))))));
        let vm = estado("vm");
        t.set_corte(sim(&vm["corte"], true)); t.set_sss(numero(&vm["sss"], 40.) as f32);
    }
    pub fn atualizar_nomes(&self) { if let Some(ui) = self.ui.upgrade() { self.nomes(&ui) } }
    fn quadro(self: &Rc<Self>, ui: &Janela) {
        let vivo = { let e = &mut self.eqs.borrow_mut()[self.lado.get()]; let v = e.anda(); e.pinta(ui); v };
        if vivo && !self.tempo.running() {
            let s = Rc::downgrade(self);
            self.tempo.start(TimerMode::Repeated, Duration::from_millis(8), move || { let Some(s) = s.upgrade() else { return }; let Some(ui) = s.ui.upgrade() else { return }; s.quadro(&ui) });
        } else if !vivo { self.tempo.stop() }
    }
    /// ~30/s while the screen is open.
    pub fn espectro(&self, dt: f32) {
        let Some(ui) = self.ui.upgrade() else { return };
        if let Some([a, d, p]) = self.eqs.borrow_mut()[self.lado.get()].barras(dt, ui.window().scale_factor().into()) { let t = ui.global::<Tela>(); t.set_esp_a(a.into()); t.set_esp_d(d.into()); t.set_esp_pontos(p.into()) }
    }
    /// What the engine plays on this side now, before and after the equalizer.
    pub fn ouvir(&self) {
        let mut l = self.leitura.borrow_mut();
        let l = l.abrir();
        if let Some([a, d]) = if self.lado.get() == 0 { l.par(&SOM.esp, true) } else { l.par(&MIC.esp_eq, false) } { self.niveis(&a, &d) }
    }
    pub fn niveis(&self, a: &[f32; NB], d: &[f32; NB]) { self.eqs.borrow_mut()[self.lado.get()].espectro(a, d) }

    /// Keyboard of the screen. true = used.
    pub fn tecla(self: &Rc<Self>, tecla: &str, ctrl: bool) -> bool {
        let (grupo, param, n, sel) = { let e = &self.eqs.borrow()[self.lado.get()]; (e.grupo, e.param, e.bandas.len(), e.sel) };
        if ctrl && tecla.eq_ignore_ascii_case("a") { self.muda(|e| e.grupo = true); return true }
        if tecla == slint::SharedString::from(slint::platform::Key::Escape).as_str() && grupo { self.muda(|e| e.grupo = false); return true }
        if tecla == slint::SharedString::from(slint::platform::Key::Delete).as_str() && param && sel < n { self.muda(Eq::apagar); return true }
        false
    }

    pub fn nova(ui: &Janela) -> Rc<Self> {
        let s = Rc::new(Self { eqs: RefCell::new([0, 1].map(|l| Eq::novo(&estado(EQ[l])))), lado: Cell::new(0), ui: ui.as_weak(), tempo: Timer::default(), leitura: RefCell::default() });
        let t = ui.global::<Tela>();
        macro_rules! liga { ($on:ident, |$e:ident $(, $a:ident)*| $corpo:expr) => { { let s = s.clone(); t.$on(move |$($a),*| s.muda(|$e| { $corpo; })) } } }
        liga!(on_medidas, |e, w, h| if w > 100. && h > 150. { (e.w, e.ch) = (w.into(), h.into()) });
        liga!(on_fader_pega, |e, k, n| if let Some(k) = Chave::de(&k) { e.acabar();
            e.arrasto = Some(if e.do_grupo(k) { Arrasto::Grupo { base: e.base(), v0: k.valor(n.into()), fonte: Fonte::Fader, foi: true } } else { e.gravar(k, k.valor(n.into()), false); Arrasto::Fader(k) }) });
        liga!(on_fader_move, |e, n| match e.arrasto.take() {
            Some(Arrasto::Fader(k)) => { e.gravar(k, k.valor(n.into()), false); e.arrasto = Some(Arrasto::Fader(k)) }
            Some(Arrasto::Grupo { base, v0, fonte, foi }) => { e.mover_grupo(&base, Chave::Pre.valor(n.into()) - v0, false); e.arrasto = Some(Arrasto::Grupo { base, v0, fonte, foi }) }
            _ => {} });
        liga!(on_knob_pega, |e, k| if let Some(k) = Chave::de(&k) { e.acabar();
            e.arrasto = Some(if e.do_grupo(k) { Arrasto::Grupo { base: e.base(), v0: 0., fonte: Fonte::Knob, foi: true } } else { Arrasto::Knob { k, n: k.norm(e.ler(k)) } }) });
        liga!(on_knob_move, |e, dy| match e.arrasto.take() {
            Some(Arrasto::Knob { k, n }) => { e.gravar(k, k.valor(n + f64::from(dy) / 180.), false); e.arrasto = Some(Arrasto::Knob { k, n }) }
            Some(Arrasto::Grupo { base, v0, fonte, foi }) if fonte == Fonte::Knob => { e.mover_grupo(&base, f64::from(dy) / 180. * 30., false); e.arrasto = Some(Arrasto::Grupo { base, v0, fonte, foi }) }
            _ => {} });
        // empty place = new point already held; a point = chosen, and it moves only after 3 px
        liga!(on_curva_pega, |e, x, y| { let (x, y) = (f64::from(x), f64::from(y)); if e.morre.is_some() || !e.param { return } e.acabar();
            if let Some(i) = e.ponto_em(x, y) { e.sel = i;
                if e.grupo && Eq::no_grupo(&e.bandas[i]) { e.arrasto = Some(Arrasto::Grupo { base: e.base(), v0: e.ffy(y), fonte: Fonte::Ponto { x0: x, y0: y }, foi: false }) }
                else { let b = e.bandas[i]; e.arrasto = Some(Arrasto::Ponto { x0: x, y0: y, dx: e.fx(b.f) - x, dy: e.fy(b.g) - y, foi: false }) }
            } else if e.bandas.len() < MAX_BANDAS {
                e.bandas.push(Banda { t: Tipo::Pico, f: 1000., g: 0., q: 1., on: true }); e.sel = e.bandas.len() - 1; e.nasce = Some((e.sel, Instant::now()));
                e.gravar(Chave::BFreq, e.ffx(x), false); e.gravar(Chave::BGanho, e.ffy(y), false);
                e.arrasto = Some(Arrasto::Ponto { x0: x, y0: y, dx: 0., dy: 0., foi: false }) } });
        liga!(on_curva_move, |e, x, y| { let (x, y) = (f64::from(x), f64::from(y)); match e.arrasto.take() {
            Some(Arrasto::Ponto { x0, y0, dx, dy, mut foi }) => { foi |= (x - x0).hypot(y - y0) >= 3.;
                if foi { e.pega = true; e.gravar(Chave::BFreq, e.ffx(x + dx), false); e.gravar(Chave::BGanho, e.ffy(y + dy), false) }
                e.arrasto = Some(Arrasto::Ponto { x0, y0, dx, dy, foi }) }
            Some(Arrasto::Grupo { base, v0, fonte: Fonte::Ponto { x0, y0 }, mut foi }) => { foi |= (x - x0).hypot(y - y0) >= 3.;
                if foi { e.pega = true; e.mover_grupo(&base, e.ffy(y) - v0, false) }
                e.arrasto = Some(Arrasto::Grupo { base, v0, fonte: Fonte::Ponto { x0, y0 }, foi }) }
            a => e.arrasto = a } });
        liga!(on_curva_meio, |e, x, y| if let Some(i) = e.ponto_em(x.into(), y.into()).filter(|i| e.morre.is_none() && !(e.grupo && Eq::no_grupo(&e.bandas[*i]))) { e.acabar(); e.bandas[i].g = 0.; e.no_b = false });
        liga!(on_solta, |e| { e.arrasto = None; e.pega = false });
        liga!(on_roda, |e, k, sobe| if let Some(k) = Chave::de(&k) { e.acabar(); let s = if sobe { 1. } else { -1. };
            if e.do_grupo(k) { let b = e.base(); e.mover_grupo(&b, s * 0.5, false) } else if k == Chave::BFreq { e.gravar(k, e.ler(k) * 1.06f64.powf(s), false) } else { e.gravar(k, e.ler(k) + s * k.faixa().2, false) } });
        liga!(on_zera, |e, k| if let Some(k) = Chave::de(&k).filter(|k| !e.do_grupo(*k)) { e.acabar(); e.gravar(k, k.faixa().3, false) });
        liga!(on_muda_modo, |e, m| if e.param != (m == 1) { e.acabar(); e.param = m == 1; e.morfar(240.) });
        liga!(on_ab, |e| { e.no_b = !e.no_b; e.morfar(150.) });
        liga!(on_mover_tudo, |e| e.grupo = !e.grupo);
        liga!(on_copiar, |e| { e.acabar(); e.copiar(); e.morfar(240.) });
        liga!(on_zerar, |e| { e.teto = 0.; e.zerou = true; let mut v = e.valores(); (v.pre, v.bass, v.treble) = (0., 0., 0.); if e.param { v.bg.fill(0.) } else { v.g = PLANO } e.deslizar(v) });
        liga!(on_muda_tipo, |e, i| { let s = e.sel; if let (Some(b), Some(t)) = (e.bandas.get_mut(s), Tipo::TODOS.get(i as usize)) { b.t = *t; e.no_b = false; e.morfar(150.) } });
        liga!(on_liga_banda, |e| { let s = e.sel; if let Some(b) = e.bandas.get_mut(s) { b.on = !b.on; e.no_b = false; e.morfar(150.) } });
        liga!(on_apaga_banda, |e| e.apagar());
        let r = s.clone();
        t.on_edita(move |k| { let e = &r.eqs.borrow()[r.lado.get()]; Chave::de(&k).map_or(String::new(), |k| { let v = (e.ler(k) * 1e6).round() / 1e6;
            if k == Chave::BFreq && v >= 1000. { format!("{}k", v / 1000.) } else { v.to_string().replace('.', ",") } }).into() });
        let r = s.clone();
        ui.global::<Editor>().on_aplica(move |k, texto| { if k == "aq-forca" { if let Ok(v) = texto.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>() { app(|a| a.autoeq.forcar(v.round() as i32)) } return }
            let Some(k) = Chave::de(&k) else { return }; let Some(v) = ler_texto(k, &texto) else { return };
            r.muda(|e| if e.do_grupo(k) { let b = e.base(); e.mover_grupo(&b, v - e.ler(k), true) } else { e.gravar(k, v, true) }) });
        // presets of the mic side, favourites, voice tools
        macro_rules! nomes { ($on:ident, |$r:ident $(, $a:ident)*| $corpo:expr) => { { let $r = s.clone(); t.$on(move |$($a),*| $corpo) } } }
        nomes!(on_usa, |r, n| r.preset(1, &n));
        nomes!(on_fav, |r, n| r.preset(0, &n));
        nomes!(on_tira, |r, n| { let mut j = estado("eqmic"); predef::apagar(&mut j, &n); salvar("eqmic", j); r.atualizar_nomes() });
        nomes!(on_salva, |r, n| { let n = n.trim().to_string(); let mut j = estado("eqmic");
            let erro = if n.is_empty() { "Digite um nome" } else if predef::MIC.iter().any(|x| x.0 == n) { "Esse nome já é do FAH" } else { "" };
            if let Some(ui) = r.ui.upgrade() { ui.global::<Tela>().set_erro_nome(erro.into()) }
            if !erro.is_empty() { return false }
            if predef::meu(&j, &n) { predef::gravar(&mut j, &n) } else { predef::novo(&mut j, &n); }
            salvar("eqmic", j); r.atualizar_nomes(); true });
        nomes!(on_muda_corte, |r| { fah::base::salvar_em("vm", "corte", !sim(&estado("vm")["corte"], true)); ajustes::chaves(); r.atualizar_nomes() });
        nomes!(on_muda_sss, |r, v| { fah::base::salvar_em("vm", "sss", f64::from(v).round()); ajustes::chaves(); r.atualizar_nomes() });
        nomes!(on_predefinicoes, |_r| app(|a| a.abrir_predefs()));
        s.nomes(ui);
        s.quadro(ui);
        s.espectro(0.);
        s
    }
}

impl Eq {
    fn apagar(&mut self) { if self.morre.is_none() && self.arrasto.is_none() { if let Some(b) = self.bandas.get(self.sel) { self.morre = Some((self.sel, b.g, Instant::now())); self.no_b = false } } }
}

impl TelaEq {
    /// Plays a preset of that side.
    pub fn preset(self: &Rc<Self>, l: usize, n: &str) { let mut j = estado(EQ[l]); if !predef::existe(&j, n) { return } predef::sobre(&mut j, n); salvar(EQ[l], j); self.recarregar(l) }
}

/// Typed value: comma or dot, "k" = thousands; a bare frequency under 20 is read as kHz.
fn ler_texto(k: Chave, t: &str) -> Option<f64> {
    let t = t.trim().replace(',', ".").replace('−', "-").to_lowercase();
    let fim = t.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(t.len());
    let v: f64 = t[..fim].parse().ok()?;
    let mil = t[fim..].trim_start().starts_with('k') || (k == Chave::BFreq && v < 20.);
    Some(if mil { v * 1000. } else { v })
}

#[cfg(test)]
mod testes {
    use super::*;
    const JOGO: [f64; 10] = [2., 1., 0., -1., 0., 2., 4., 5., 3., 1.];
    fn amostra(param: bool) -> Eq { let mut j = Value::Null; predef::arrumar(&mut j, false); j["g"] = json!(JOGO); if param { j["modo"] = json!("param") } Eq::novo(&j) }
    #[test] fn salva_e_le_igual() {
        let mut e = amostra(true); e.gravar(Chave::BFreq, 1234.5, true);
        let mut j = Value::Null; e.alvo().por(&mut j); assert_eq!(Salvo::ler(&j), e.alvo());
        // a glide is saved as its end
        let mut v = e.valores(); v.bg.fill(0.); e.deslizar(v); assert!(e.alvo().bandas.iter().all(|b| b.g == 0.));
    }
    #[test] fn textos() {
        assert_eq!(ler_texto(Chave::BFreq, "11.745"), Some(11745.));
        assert_eq!(ler_texto(Chave::BFreq, "1,5k"), Some(1500.));
        assert_eq!(ler_texto(Chave::Pre, "-3,5 dB"), Some(-3.5));
        assert_eq!(ler_texto(Chave::Pre, "abc"), None);
        assert_eq!((hz(90.), hz(1000.), hz(11745.), num(-0.04), com_sinal(2.5)), ("90 Hz".into(), "1k".into(), "11.7k".into(), "0".into(), "+2,5".into()));
    }
    #[test] fn grupo_para_no_limite_sem_deformar() {
        let mut e = amostra(false);
        let b = e.base();
        e.mover_grupo(&b, 30., false);
        assert_eq!(e.g[7], 15.);
        for i in 0..10 { assert_eq!(e.g[i] - b[i], 10.) }
    }
    #[test] fn copia_aproxima() {
        let mut e = amostra(true);
        e.copiar();
        let (a, b) = (Resposta::grafico(&JOGO), Resposta::param(&e.bandas));
        for f in HZ { assert!((a.db(f) - b.db(f)).abs() < 1., "{f}: {} {}", a.db(f), b.db(f)) }
    }
    /// Same numbers as the current FAH: eq_ref.txt = curve drawn by equalizador.js (graphic, then parametric).
    #[test] fn curva_igual_ao_fah_atual() {
        for (linha, param) in include_str!("../testes/eq_ref.txt").lines().zip([false, true]) {
            let mut e = amostra(param);
            let n = |s: &str| -> Vec<f64> { s.split(['M', 'L', ' ']).filter(|x| !x.is_empty()).map(|x| x.parse().unwrap()).collect() };
            let (a, b) = (n(linha), n(&e.curva()));
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(&b) { assert!((x - y).abs() < 0.06, "{x} {y}") }
        }
    }
}
