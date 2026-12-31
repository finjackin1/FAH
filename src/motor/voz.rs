//! Hearing yourself: the clean voice, what the call receives, and "Gravar e comparar" (8 s, original against effects).
use super::{MIC, Motor, SITUACAO, aparelhos::reais, daqui, fluxo::{Entrada, Escutas, Gravacao, Leitor, Saida, TAXA}, mudar};
use crate::base::{self, log, num};
use std::{sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}}, time::{Duration, Instant}};

pub const SEGUNDOS: usize = 8;
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Teste { #[default] Vazio, /** seconds left */ Gravando(u8), /** length in s */ Pronto(f32), Tocando { fx: bool, pos: f32, dur: f32 } }
/// Grows to stop a playback that is running.
pub static PARAR: AtomicU64 = AtomicU64::new(0);
static LADO_FX: AtomicBool = AtomicBool::new(true);
static GRAVADO: Mutex<Option<Arc<Gravacao>>> = Mutex::new(None);

pub struct Ouvindo { l: Arc<Leitor>, _e: Option<Entrada> }
pub fn volume_ouvir() -> f64 { num(&base::estado("micouvirvol"), 1.).clamp(0., 1.5) }

impl Motor {
    /// FAH's own output, else the Windows default real one (opened only while somebody listens).
    fn onde_ouvir(&mut self) -> Option<&Saida> {
        if self.saida.is_some() { return self.saida.as_ref() }
        if self.saida_ouvir.is_none() {
            let l = reais(true).unwrap_or_default();
            let u = base::texto("saida");
            let p = l.iter().find(|p| p.padrao).or(l.iter().find(|p| Some(&p.nome) == u.as_ref())).or(l.first()).cloned();
            self.saida_ouvir = p.and_then(|p| Saida::abrir(&p, Box::new(|e| log(format!("ouvir: {e}")))).inspect_err(|e| log(format!("ouvir: {e}"))).ok());
            if self.saida_ouvir.is_none() { self.aviso("Sem saída de som para ouvir.") }
        }
        self.saida_ouvir.as_ref()
    }
    fn largar(&mut self, l: &Arc<Leitor>) { for s in [&self.saida, &self.saida_ouvir].into_iter().flatten() { s.remover(l) } if self.ouvir.is_none() && self.ouvir_sai.is_none() { self.saida_ouvir = None } }
    /// The main sound is closing: listeners on it go with it.
    pub fn parar_ouvir(&mut self) { if self.saida.is_some() { PARAR.fetch_add(1, Relaxed); self.ouvir_voz(false); self.ouvir_saida(false) } }

    pub fn ouvir_voz(&mut self, on: bool) {
        if let Some(o) = self.ouvir.take() { if let Some(e) = &self.entrada_mic { e.escutas.tirar(&o.l) } self.largar(&o.l) }
        if on && let Some(es) = self.entrada_mic.as_ref().map(|e| e.escutas.clone()) && let Some(l) = self.onde_ouvir().map(|s| s.leitor(40)) {
            l.volume.por(volume_ouvir() as f32);
            es.por(l.clone());
            self.ouvir = Some(Ouvindo { l, _e: None });
        }
        let v = self.ouvir.is_some(); mudar(|s| s.ouvir = v);
    }
    /// Records the cable like a call does: voice + programs sent into the mic.
    pub fn ouvir_saida(&mut self, on: bool) {
        if let Some(mut o) = self.ouvir_sai.take() { o._e = None; self.largar(&o.l) }
        if on && let Some(c) = self.cabo_mic.clone() && let Some(l) = self.onde_ouvir().map(|s| s.leitor(60)) {
            match Entrada::abrir(&c.captar, false, None, Escutas::com(l.clone()), Box::new(|e| log(format!("ouvir a saída: {e}")))) { Ok(e) => self.ouvir_sai = Some(Ouvindo { l, _e: Some(e) }), Err(e) => { log(format!("ouvir a saída: {e}")); self.largar(&l) } }
        }
        let v = self.ouvir_sai.is_some(); mudar(|s| s.ouvir_sai = v);
    }
    pub fn volume_ouvir(&mut self, v: f64) { let v = v.clamp(0., 1.5); base::salvar("micouvirvol", v); if let Some(o) = &self.ouvir { o.l.volume.por(v as f32) } }

    pub fn gravar_teste(&mut self) {
        let Some(e) = &self.entrada_mic else { return };
        PARAR.fetch_add(1, Relaxed);
        if matches!(SITUACAO.lock().unwrap().teste, Teste::Gravando(_)) { return }
        let tam = TAXA * SEGUNDOS * 2;
        *e.escutas.gravar.lock().unwrap() = Some(Gravacao { cru: Vec::with_capacity(tam), fx: Vec::with_capacity(tam), tam });
        let es = e.escutas.clone();
        contar(SEGUNDOS as u8, es);
    }
    /// fx = with effects; pressed again while playing changes the side at the same spot.
    pub fn tocar_teste(&mut self, fx: bool) {
        LADO_FX.store(fx, Relaxed);
        if matches!(SITUACAO.lock().unwrap().teste, Teste::Tocando { .. }) { return }
        let Some(g) = GRAVADO.lock().unwrap().clone() else { return };
        let Some(l) = self.onde_ouvir().map(|s| s.leitor(60)) else { return };
        let vez = PARAR.fetch_add(1, Relaxed) + 1;
        std::thread::spawn(move || {
            const PEDACO: usize = TAXA / 10;                                   // 50 ms of stereo
            let (dur, ini) = (g.cru.len() as f32 / 2. / TAXA as f32, Instant::now());
            for (i, (a, b)) in g.cru.chunks(PEDACO).zip(g.fx.chunks(PEDACO)).enumerate() {
                if PARAR.load(Relaxed) != vez { break }
                let fx = LADO_FX.load(Relaxed);
                l.empurrar(if fx { b } else { a });
                mudar(|s| s.teste = Teste::Tocando { fx, pos: i as f32 * 0.05, dur });
                std::thread::sleep((ini + Duration::from_millis(50 * (i as u64 + 1))).saturating_duration_since(Instant::now()));
            }
            daqui(200, move |m| { m.largar(&l); mudar(|s| s.teste = Teste::Pronto(dur)) });
        });
    }
}
fn contar(resta: u8, es: Arc<Escutas>) {
    if resta > 0 { mudar(|s| s.teste = Teste::Gravando(resta)); return daqui(1000, move |m| if m.entrada_mic.is_some() { contar(resta - 1, es) }) }
    let Some(mut g) = es.gravar.lock().unwrap().take() else { return };
    // the effects delay the voice: both sides start on the same word
    let n = g.cru.len().min(g.fx.len());
    let at = atraso(&g.cru[..n], &g.fx[..n]) * 2;
    g.fx.drain(..at); g.cru.truncate(n - at); g.fx.truncate(n - at);
    let dur = (n - at) as f32 / 2. / TAXA as f32;
    log(format!("gravar e comparar: {dur:.1} s, efeitos {} ms depois; ganho {:.1} dB", at / 96, MIC.ganho.ler()));
    *GRAVADO.lock().unwrap() = (n > at).then(|| Arc::new(g));
    mudar(|s| s.teste = if n > at { Teste::Pronto(dur) } else { Teste::Vazio });
}
/// Frames `b` comes after `a` (0..250 ms): best match of the 2 ms energy envelopes.
fn atraso(a: &[f32], b: &[f32]) -> usize {
    const P: usize = 96;
    let e = |x: &[f32]| x.chunks_exact(P * 2).map(|c| c.iter().map(|v| f64::from(v.abs())).sum::<f64>()).collect::<Vec<_>>();
    let (a, b) = (e(a), e(b));
    if a.len() < 200 { return 0 }
    let nota = |k: usize| { let (x, y) = (&a[..a.len() - k], &b[k..]); let s = |p: &[f64], q: &[f64]| p.iter().zip(q).map(|(p, q)| p * q).sum::<f64>(); s(x, y) / (s(x, x) * s(y, y) + 1e-20).sqrt() };
    (0..=125).max_by(|&i, &j| nota(i).total_cmp(&nota(j)).then(j.cmp(&i))).unwrap_or(0) * P
}

#[cfg(test)]
mod testes {
    #[test] fn acha_o_atraso() {
        let mut s = 7u32;
        let mut r = |n: usize| (0..n).flat_map(|i| { s = s.wrapping_mul(1664525).wrapping_add(1013904223); let v = (s >> 8) as f32 / 1.7e7 * if i / 3000 % 3 == 0 { 1. } else { 0.1 }; [v, v] }).collect::<Vec<f32>>();
        let a = r(96000);
        let mut b = vec![0.; 6720 * 2]; b.extend(&a[..a.len() - 6720 * 2]);
        assert_eq!(super::atraso(&a, &b), 6720);
        assert_eq!(super::atraso(&a, &a), 0);
    }
}
