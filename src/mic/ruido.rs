//! "Cancelar ruído": DPDFNet-2 cleans, Silero opens and closes the voice gate, the cough detector cuts, and laughs pass.
use super::{modelos, ouvido::{FATOR, Ouvido}, tosse::Tosse};
use crate::util::{db_f, rampa};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex32};
use std::{collections::VecDeque, sync::{Arc, atomic::Ordering::Relaxed}, thread::JoinHandle};

const Q: usize = 480;
/// The model's own lag plus filling one frame
const ATRASO: usize = 2400 + Q - 1;
/// Extra lag so a cough is caught from its start (100 ms)
const TOSSE: usize = 4800;
pub const ATRASO_TOTAL: usize = ATRASO + TOSSE;
/// Frames (10 ms) the model goes on after the last sign of speech, and how many it goes back when speech returns
const FALA: usize = 100;
const VOLTA: usize = 5;
const ANEL: usize = 1 << 14;

/// Vorbis window of 960, hop 480, as in DPDFNet's streaming demo.
struct Stft { jan: Vec<f32>, buf: Vec<f32>, ola: Vec<f32>, t: Vec<f32>, esp: Vec<Complex32>, ida: Arc<dyn RealToComplex<f32>>, volta: Arc<dyn ComplexToReal<f32>> }
impl Stft {
    fn nova() -> Self {
        let mut p = RealFftPlanner::new();
        let jan = (0..960).map(|i| { let s = (std::f64::consts::FRAC_PI_2 * (f64::from(i) + 0.5) / 480.).sin(); (std::f64::consts::FRAC_PI_2 * s * s).sin() as f32 }).collect();
        Self { jan, buf: vec![0.; 960], ola: vec![0.; 960], t: vec![0.; 960], esp: vec![Complex32::ZERO; 481], ida: p.plan_fft_forward(960), volta: p.plan_fft_inverse(960) }
    }
    fn zerar(&mut self) { self.buf.fill(0.); self.ola.fill(0.) }
    fn analisar(&mut self, x: &[f32], spec: &mut [f32]) {
        self.buf.copy_within(Q.., 0); self.buf[Q..].copy_from_slice(x);
        for ((t, b), j) in self.t.iter_mut().zip(&self.buf).zip(&self.jan) { *t = b * j }
        let _ = self.ida.process(&mut self.t, &mut self.esp);
        for (s, e) in spec.chunks_exact_mut(2).zip(&self.esp) { s[0] = e.re; s[1] = e.im }
    }
    fn sintetizar(&mut self, spec: &[f32], para: &mut VecDeque<f32>) {
        for (e, s) in self.esp.iter_mut().zip(spec.chunks_exact(2)) { *e = Complex32::new(s[0], s[1]) }
        self.esp[0].im = 0.; self.esp[480].im = 0.;
        let _ = self.volta.process(&mut self.esp, &mut self.t);
        self.ola.copy_within(Q.., 0); self.ola[Q..].fill(0.);
        for ((o, t), j) in self.ola.iter_mut().zip(&self.t).zip(&self.jan) { *o += t * (1. / 960.) * j }
        para.extend(&self.ola[..Q]);
    }
}

struct Pronto { limpeza: modelos::Limpeza, ouvido: Ouvido, tosse: Tosse }
fn carregar() -> Result<Pronto, ort::Error> {
    let ouvido = Ouvido::novo(modelos::Vad::novo()?);
    Ok(Pronto { limpeza: modelos::Limpeza::nova()?, tosse: Tosse::nova(modelos::Tosse::nova()?, ouvido.s.clone()), ouvido })
}

pub struct Ruido {
    p: Option<Pronto>, carga: Option<JoinHandle<Result<Pronto, ort::Error>>>, pub erro: Option<String>,
    stft: Stft, spec: Vec<f32>, quadro: Vec<f32>, limpo: VecDeque<f32>,
    seco: Vec<f32>, linha: Vec<f32>, pos: usize,
    pub rodando: bool, /** 0 = the voice as it came, 1 = the cleaned one (later in time): blended when it goes on or off */ dentro: f32, /** samples until the cleaned one has sound */ enche: usize, mix: f32, resta: usize, falando: bool, porta: f32, corte: f32, riso: f32,
    /// after a rest the untouched voice goes on until the model has filled up again
    espera: usize, dormia: bool, parado: u32,
    /// frames the model still runs; the last ones it did not see, so it starts before the first word
    fala: usize, fila: VecDeque<Vec<f32>>, /** level of the background, dB: sound over it wakes the model before the ear is sure */ chao: f32,
    #[cfg(test)] pub sempre: bool, #[cfg(test)] pub quadros: [u32; 2],
}

fn rumo(de: f32, para: f32, sobe: f32, desce: f32) -> f32 { if para > de { para.min(de + sobe) } else { para.max(de - desce) } }

impl Ruido {
    pub fn novo() -> Self {
        Self { p: None, carga: None, erro: None, stft: Stft::nova(), spec: vec![0.; 962], quadro: Vec::with_capacity(Q), limpo: VecDeque::with_capacity(4 * Q),
            seco: vec![0.; ANEL], linha: vec![0.; ANEL], pos: 0, rodando: false, dentro: 0., enche: 0, mix: 0., resta: 0, falando: false, porta: 1., corte: 1., riso: 0., espera: 0, dormia: false, parado: 0, fala: 0, fila: VecDeque::new(), chao: -60.,
            #[cfg(test)] sempre: false, #[cfg(test)] quadros: [0; 2] }
    }
    /// Models loaded now, without the cough thread (its timing would change from run to run).
    #[cfg(test)]
    pub fn carregar_ja(&mut self) { let p = carregar().expect("modelos"); p.tosse.c.parar(); self.p = Some(p) }
    /// Starts over at the next block, as if just turned on.
    pub fn zerar(&mut self) { self.rodando = false; self.dentro = 0.; self.seco.fill(0.) }
    /// Chance of speech now; -1 = no ear.
    pub fn prob(&self, ligado: bool) -> f32 { self.p.as_ref().filter(|_| ligado).map_or(-1., |p| p.ouvido.prob()) }
    pub fn contas(&self) -> (u32, u32) { self.p.as_ref().map_or((0, 0), |p| (p.tosse.c.tosses.load(Relaxed), p.tosse.c.risos.load(Relaxed))) }

    /// seco_riso = how much of the untouched voice comes back during a laugh (the model thins laughs).
    pub fn processar(&mut self, m: &mut [f32], ligado: bool, dorme: bool, seco_riso: f32) {
        if ligado && self.p.is_none() && self.erro.is_none() {
            // the models open in the background; the voice passes untouched meanwhile
            if self.carga.is_none() { self.carga = Some(std::thread::spawn(carregar)) }
            if self.carga.as_ref().is_some_and(|c| c.is_finished()) { match self.carga.take().map(|c| c.join()) { Some(Ok(Ok(p))) => self.p = Some(p), Some(Ok(Err(e))) => self.erro = Some(e.to_string()), _ => self.erro = Some("falha ao abrir".into()) } }
        }
        let Some(p) = &mut self.p else { return };
        p.tosse.c.ligado.store(ligado && !dorme, Relaxed);
        if !ligado && !self.rodando { return }
        if ligado && !self.rodando {
            p.limpeza.zerar(); p.ouvido.zerar(); self.stft.zerar(); self.limpo.clear(); self.quadro.clear(); self.linha.fill(0.);
            (self.rodando, self.mix, self.resta, self.falando, self.porta, self.corte, self.riso) = (true, 0., 0, false, 1., 1., 0.);
            self.fala = FALA; self.fila.clear(); self.seco.fill(0.); (self.dentro, self.enche) = (0., ATRASO_TOTAL);
        }
        if self.dormia && !dorme { p.limpeza.zerar(); self.espera = ATRASO + 2 * Q; self.fala = FALA }
        self.dormia = dorme;
        let fechada = db_f(-50.);
        let atraso16 = (ATRASO / FATOR + TOSSE / FATOR) as i64;
        let (corte, riso) = if ligado && !dorme { (p.tosse.c.corte.ler(), p.tosse.c.riso.ler()) } else { ((0, 0), (0, 0)) };
        let dentro = |t: (i64, i64), i: i64| i >= t.0 && i < t.1;
        for v in m {
            let x = *v;
            self.quadro.push(x);
            self.seco[self.pos] = x;
            let atras = |n: usize| (self.pos + ANEL - n) & (ANEL - 1);
            let seco = self.seco[atras(ATRASO)];
            if self.quadro.len() == Q {
                self.stft.analisar(&self.quadro, &mut self.spec);
                // resting: one frame every 5 s keeps the model in memory, ready to wake up without a hitch
                if dorme { self.parado += 1; if self.parado >= 500 { self.parado = 0; let _ = p.limpeza.rodar(&mut self.spec); } }
                let db = 10. * (self.quadro.iter().map(|v| v * v).sum::<f32>() / Q as f32 + 1e-9).log10();
                self.chao = if db < self.chao { self.chao + (db - self.chao) * 0.3 } else { (self.chao + 0.05).min(-20.) };       // down fast, up 5 dB/s
                let acorda = db > self.chao + 8.;
                // nobody is speaking and the gate is shut: nothing would be heard, the model waits too
                let calado = !dorme && self.fala == 0 && !acorda && self.resta == 0 && self.porta < fechada * 1.01 && riso.1 <= p.ouvido.s.som.escritos() as i64 - atraso16;
                #[cfg(test)] let calado = calado && !self.sempre;
                self.fala = self.fala.saturating_sub(1);
                if acorda { self.fala = self.fala.max(FALA / 2) }
                if calado {
                    self.fila.push_back(self.spec.clone()); if self.fila.len() > VOLTA { self.fila.pop_front(); }
                    self.limpo.extend([0.; Q]);
                } else if !self.fila.is_empty() {
                    let n = self.limpo.len();
                    for mut s in self.fila.drain(..) { let _ = p.limpeza.rodar(&mut s); self.stft.sintetizar(&s, &mut self.limpo); }
                    self.limpo.truncate(n);
                }
                #[cfg(test)] { self.quadros[calado as usize] += 1; }
                if calado {} else if !dorme && p.limpeza.rodar(&mut self.spec).is_ok() { self.stft.sintetizar(&self.spec, &mut self.limpo) }
                else { for k in 0..Q { self.limpo.push_back(self.seco[atras(ATRASO - k)]) } }
                self.quadro.clear();
            }
            if let Some(f) = p.ouvido.ouvir(x) && ligado {
                if f >= 0.15 { self.fala = FALA }
                // Silero's own rule: opens at 0.5, closes under 0.35, then 130 ms more
                if f >= 0.5 { self.falando = true } else if f < 0.35 { self.falando = false }
                if self.falando { self.resta = ATRASO + 1 + 130 * 48 }
            }
            let i16 = p.ouvido.s.som.escritos() as i64 - atraso16;
            let rindo = dentro(riso, i16);
            let cortar = !rindo && dentro(corte, i16);
            self.riso = rumo(self.riso, if rindo { seco_riso } else { 0. }, 1. / 480., 1. / 480.);
            self.corte = rumo(self.corte, if cortar { 0.01 } else { 1. }, 1. / 240., 1. / 240.);
            self.mix = rumo(self.mix, if ligado && !dorme && self.espera == 0 { 1. } else { 0. }, 1. / 960., 1. / 960.);
            self.resta = self.resta.saturating_sub(1);
            self.espera = self.espera.saturating_sub(1);
            self.porta = rumo(self.porta, if !ligado || self.resta > 0 || rindo { 1. } else { fechada }, 1. / 144., (1. - fechada) / 4800.);
            // at most 24 dB of cleaning: the model cannot carve the voice when little noise is left
            let mut y = self.limpo.pop_front().unwrap_or(0.);
            y += (seco - y) * 0.0631;
            self.linha[self.pos] = (seco + (y - seco) * self.mix * (1. - self.riso)) * self.porta;
            let y = self.linha[atras(TOSSE)] * self.corte;
            self.enche = self.enche.saturating_sub(1);
            let d = rampa(&mut self.dentro, (ligado || self.mix > 0.) && self.enche == 0, 480.);
            *v = if d >= 1. { y } else { x + (y - x) * d };
            self.pos = (self.pos + 1) & (ANEL - 1);
        }
        p.ouvido.aberto(self.porta > 0.5);
        if !ligado && self.mix <= 0. && self.dentro <= 0. { self.rodando = false }
    }
}
