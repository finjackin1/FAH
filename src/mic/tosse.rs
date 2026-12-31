//! Cough, sneeze, throat clearing and sniff cut, laughs kept. FAH's own small model looks at the last half second every 20 ms, on its own thread,
//! and leaves two stretches on the 16 kHz time line: "cut here" and "laugh here". The sound leaves 100 ms later, so the start is caught too.
use super::{modelos, ouvido::{PASSO, Som16}};
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex32};
use std::{sync::{Arc, atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering::Relaxed}}, thread, time::Duration};

const LIMIAR: f32 = 0.8;
const RISO: f32 = 0.8;
const VETO_RISO: f32 = 0.1;
const QUADROS: usize = 48;
const JANELA: usize = 400 + (QUADROS - 1) * 160;
/// Start of what the scores are about (the newest 10 frames), minus 50 ms
const ROTULO: i64 = 10 * 160 + 400 + 800;

#[derive(Default)]
pub struct Trecho { de: AtomicI64, ate: AtomicI64 }
impl Trecho {
    /// [de, ate) on the 16 kHz time line
    pub fn ler(&self) -> (i64, i64) { (self.de.load(Relaxed), self.ate.load(Relaxed)) }
}

#[derive(Default)]
pub struct Cortes { pub ligado: AtomicBool, fim: AtomicBool, pub corte: Trecho, pub riso: Trecho, pub tosses: AtomicU32, pub risos: AtomicU32 }

impl Cortes { pub fn parar(&self) { self.fim.store(true, Relaxed) } }

pub struct Tosse { pub c: Arc<Cortes>, som: Arc<Som16> }
impl Tosse {
    pub fn nova(m: modelos::Tosse, som: Arc<Som16>) -> Self {
        let c = Arc::new(Cortes::default());
        let mut t = Trabalho { c: c.clone(), som: som.clone(), m, fbank: Fbank::novo(), x: vec![0.; JANELA], seguidos: 0, pico: -200., cortando: false, ult_corte: i64::MIN / 2, inicio: 0, piso: -60. };
        let fio = thread::Builder::new().name("tosse".into()).spawn(move || t.laco()).expect("thread");
        let _ = som.fio.set(fio.thread().clone());
        Self { c, som }
    }
}
impl Drop for Tosse { fn drop(&mut self) { self.c.parar(); if let Some(t) = self.som.fio.get() { t.unpark() } } }

struct Trabalho { c: Arc<Cortes>, som: Arc<Som16>, m: modelos::Tosse, fbank: Fbank, x: Vec<f32>, seguidos: u32, pico: f32, cortando: bool, ult_corte: i64, inicio: i64, piso: f32 }
impl Trabalho {
    fn laco(&mut self) {
        let mut ult = 0;
        while !self.c.fim.load(Relaxed) {
            thread::park_timeout(Duration::from_millis(100));
            let agora = self.som.som.escritos();
            if !self.c.ligado.load(Relaxed) { (self.seguidos, self.cortando, ult) = (0, false, agora / PASSO * PASSO); continue }
            if agora.saturating_sub(ult) > 8000 { ult = (agora / PASSO).saturating_sub(1) * PASSO }    // machine was busy: skip to now
            while agora.saturating_sub(ult) >= PASSO { ult += PASSO; self.passo(ult) }
        }
    }
    fn passo(&mut self, w: u64) {
        if !self.som.som.copiar(&mut self.x, w) { return }
        let w = w as i64;
        let novo = &self.x[JANELA - PASSO as usize..];
        let db = (10. * (novo.iter().map(|v| f64::from(v * v)).sum::<f64>() / PASSO as f64 + 1e-12).log10()) as f32;
        self.piso = if db < self.piso { self.piso + (db - self.piso) * 0.3 } else { self.piso + PASSO as f32 / 16000. };
        let c = &self.c;
        // only when there is something to judge: speech, a cut or a laugh going on, or anything over the background
        let voz = self.som.aberto.load(Relaxed) || self.som.prob.ler() > 0.2;
        if !voz && !self.cortando && w >= c.riso.ate.load(Relaxed) && db < self.piso + 6. { self.seguidos = 0; return }
        let Ok((tosse, riso)) = self.m.rodar(self.fbank.calcular(&self.x)) else { return };
        let rotulo = w - ROTULO;
        let (de, ate) = c.corte.ler();
        if riso > RISO {
            // opens from where the laugh can have started; a cut not heard yet is pulled back to there
            if c.riso.ate.load(Relaxed) < rotulo { c.riso.de.store(rotulo, Relaxed); c.risos.fetch_add(1, Relaxed); }
            c.riso.ate.store(w + 4000, Relaxed);
            if self.cortando || ate > rotulo { (self.cortando, self.seguidos) = (false, 0); c.corte.ate.store(de.max(ate.min(rotulo)), Relaxed) }
            return;
        }
        // coughs come in series: for 2 s after one, the bar is lower
        let limiar = if w - self.ult_corte < 2 * 16000 { LIMIAR * 0.6 } else { LIMIAR };
        if tosse > limiar && riso < VETO_RISO {
            self.seguidos += 1;
            if self.seguidos < 2 { return }
            if !self.cortando {
                self.cortando = true; self.pico = db; c.tosses.fetch_add(1, Relaxed);
                self.inicio = rotulo - PASSO as i64;
                if ate < self.inicio { c.corte.de.store(self.inicio, Relaxed) }
            }
            self.ult_corte = w;
            self.pico = self.pico.max(db);
            let acabou = db < self.pico - 15.;                   // the burst has faded: the voice comes back
            let fim = if acabou { w } else { w + 150 * 16 }.min(self.inicio + 1500 * 16);
            c.corte.ate.store(ate.max(fim), Relaxed);
            if acabou { self.cortando = false }
        } else { self.seguidos = 0; if self.cortando { self.cortando = false; c.corte.ate.store(ate.max(w), Relaxed) } }
    }
}

/// 80-band Kaldi log filter bank (25 ms windows, 10 ms steps, 16 kHz).
pub struct Fbank { jan: Vec<f32>, bandas: Vec<(usize, Vec<f32>)>, fft: Arc<dyn RealToComplex<f32>>, re: Vec<f32>, esp: Vec<Complex32>, sai: Vec<f32> }
impl Fbank {
    pub fn novo() -> Self {
        let mel = |f: f64| 1127. * (1. + f / 700.).ln();
        let (lo, d) = (mel(20.), (mel(8000.) - mel(20.)) / 81.);
        let bandas = (0..80).map(|m| {
            let l = lo + f64::from(m) * d;
            let peso = |k: usize| { let v = mel(k as f64 * 16000. / 512.); ((v - l) / d).min((l + 2. * d - v) / d).max(0.) as f32 };
            let ini = (0..256).find(|k| peso(*k) > 0.).unwrap_or(0);
            (ini, (ini..256).map(peso).take_while(|v| *v > 0.).collect())
        }).collect();
        Self { jan: (0..400).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * f64::from(i) / 399.).cos()).powf(0.85) as f32).collect(), bandas,
            fft: RealFftPlanner::new().plan_fft_forward(512), re: vec![0.; 512], esp: vec![Complex32::ZERO; 257], sai: vec![] }
    }
    pub fn calcular(&mut self, x: &[f32]) -> &[f32] {
        self.sai.clear();
        for q in x.windows(400).step_by(160) {
            let media = (q.iter().map(|v| f64::from(v * 32768.)).sum::<f64>() / 400.) as f32;
            self.re.fill(0.);
            for (r, v) in self.re.iter_mut().zip(q) { *r = v * 32768. - media }
            for i in (1..400).rev() { self.re[i] -= 0.97 * self.re[i - 1] }
            self.re[0] -= 0.97 * self.re[0];
            for (r, j) in self.re.iter_mut().zip(&self.jan) { *r *= j }
            let _ = self.fft.process(&mut self.re, &mut self.esp);
            self.sai.extend(self.bandas.iter().map(|(ini, p)| self.esp[*ini..].iter().zip(p).map(|(e, p)| f64::from(p * e.norm_sqr())).sum::<f64>().max(1.1920929e-07).ln() as f32));
        }
        &self.sai
    }
}
