//! Microphone: mute -> one channel -> low cut -> noise cancel -> equalizer -> soft S -> voice volume -> limiter.
mod ferramentas;
mod modelos;
mod ouvido;
mod ruido;
mod tosse;
mod volume;

use crate::{espectro::Espectro, som::equalizador::{Equalizador, Pedido}, util::F32};
use ferramentas::*;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}};

/// What the screens set and read while the voice runs.
#[derive(Default)]
pub struct Painel {
    pub mudo: AtomicBool, pub segura: AtomicBool, pub ruido: AtomicBool, pub corte: AtomicBool,
    /// "Suavizar o S" 0..1, ceiling in dB
    pub sss: F32, pub teto: F32, pub eq: Pedido,
    pub pico_ent: F32, pub pico: F32, pub ganho: F32, pub piso: F32, pub voz: F32, pub tosses: AtomicU32, pub risos: AtomicU32,
    /// Models did not open on this PC
    pub erro: Mutex<Option<String>>,
    /// "compare" held: the voice passes untouched
    pub desviar: AtomicBool,
    /// Nobody hears the mic: the noise model rests; the speech ear and the volume keep learning. A screen shows what it does.
    pub dorme: AtomicBool, pub vendo: AtomicBool,
    /// Around the noise cancel / around the equalizer
    pub esp_ruido: Espectro, pub esp_eq: Espectro,
}

pub struct Cadeia {
    p: Arc<Painel>, m: Vec<f32>, mudo: Mudo, mono: Mono, corte: Corte, amb: Ambiente, ruido: ruido::Ruido, eq: Equalizador, sss: DeEsser, nivel: volume::Nivelador, lim: volume::Limitador,
}

impl Cadeia {
    pub fn nova(p: Arc<Painel>) -> Self {
        let eq = Equalizador::novo(p.eq.clone());
        Self { p, m: vec![], mudo: Mudo(1.), mono: Mono::default(), corte: Corte::default(), amb: Ambiente::default(), ruido: ruido::Ruido::novo(), eq, sss: DeEsser::default(),
            nivel: Default::default(), lim: Default::default() }
    }
    /// One stereo block, in place.
    pub fn processar(&mut self, lr: &mut [f32]) {
        let p = &self.p;
        let nc = p.ruido.load(Relaxed);
        self.mudo.processar(lr, p.mudo.load(Relaxed) || p.segura.load(Relaxed));
        let m = &mut self.m;
        m.resize(lr.len() / 2, 0.);
        self.mono.processar(lr, m);
        p.pico_ent.pico(m.iter().fold(0., |a, v| a.max(v.abs())));
        self.corte.processar(m, p.corte.load(Relaxed));
        if nc { self.amb.processar(m, self.ruido.prob(nc)) }
        p.esp_ruido.antes(m.iter().copied());
        self.ruido.processar(m, nc, p.dorme.load(Relaxed), 0.6 + 0.4 * self.amb.calma());
        p.esp_ruido.meio(m.iter().copied());
        for (q, x) in lr.chunks_exact_mut(2).zip(&*m) { q.fill(*x) }
        p.esp_eq.antes(m.iter().copied());
        self.eq.processar(lr);
        for (x, q) in m.iter_mut().zip(lr.chunks_exact(2)) { *x = q[0] }
        p.esp_eq.depois(m.iter().copied(), 0);
        self.sss.processar(m, p.sss.ler());
        self.nivel.processar(m, nc, self.ruido.prob(nc), self.lim.envelope());
        self.lim.processar(m, p.teto.ler());
        p.esp_ruido.depois(m.iter().copied(), if self.ruido.rodando { ruido::ATRASO_TOTAL } else { 0 });
        for (q, x) in lr.chunks_exact_mut(2).zip(&*m) { q.fill(*x) }

        p.pico.pico(m.iter().fold(0., |a, v| a.max(v.abs())));
        p.ganho.por(self.nivel.ganho()); p.piso.por(self.amb.piso); p.voz.por(self.amb.voz.unwrap_or(f32::NAN));
        let (t, r) = self.ruido.contas();
        p.tosses.store(t, Relaxed); p.risos.store(r, Relaxed);
        if let Some(e) = self.ruido.erro.take() { if let Ok(mut m) = p.erro.try_lock() { *m = Some(e) } }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::comparar::{diferenca, ler};
    /// Same voice as the C# FAH, sample by sample (cough thread stopped in both: its timing changes from run to run).
    #[test] fn voz_igual_ao_fah_atual() {
        let Some((mut x, r)) = ler("voz.f32").zip(ler("mic.f32")) else { return };
        let p = Arc::new(Painel::default());
        p.ruido.store(true, Relaxed); p.corte.store(true, Relaxed); p.sss.por(0.4); p.teto.por(-1.);
        let mut c = Cadeia::nova(p.clone());
        c.ruido.carregar_ja(); c.ruido.sempre = true;           // the C# FAH never stops the model
        let t = std::time::Instant::now();
        for b in x.chunks_exact_mut(960) { c.processar(b) }
        println!("mic: {:.2}% de 1 nucleo; piso {} voz {} ganho {}", t.elapsed().as_secs_f64() / (x.len() as f64 / 96000.) * 100., p.piso.ler(), p.voz.ler(), p.ganho.ler());
        diferenca("mic", &x, &r, -60.);
    }
    /// Someone starts recording in the middle of the voice: nothing is missing, and one second later it is as clean as if it had never rested.
    #[test] fn acorda_sem_cortar_a_voz() {
        let Some(mut voz) = ler("voz.f32") else { return };
        voz.truncate(96000 * 25);
        let passa = |acorda: usize| {
            let p = Arc::new(Painel::default());
            p.ruido.store(true, Relaxed); p.teto.por(-1.);
            let mut c = Cadeia::nova(p.clone());
            c.ruido.carregar_ja();
            let (mut x, mut custo) = (voz.clone(), 0.);
            for (i, b) in x.chunks_exact_mut(960).enumerate() { p.dorme.store(i < acorda, Relaxed); let t = std::time::Instant::now(); c.processar(b); if i < acorda { custo += t.elapsed().as_secs_f64() } }
            (x, custo / (acorda.max(1) as f64 * 0.01) * 100.)
        };
        let forca = |x: &[f32]| 10. * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32 + 1e-12).log10();
        let (cheio, _) = passa(0);
        // wakes up at the loudest places, where someone is talking
        let mut b: Vec<usize> = (100..cheio.len() / 960 - 250).collect();
        b.sort_by(|a, c| forca(&cheio[c * 960..(c + 20) * 960]).total_cmp(&forca(&cheio[a * 960..(a + 20) * 960])));
        for i in [b[0], b[b.len() / 20], b[b.len() / 8]] {
            let (x, custo) = passa(i);
            let q = |x: &[f32], a: usize, n: usize| forca(&x[(i + a) * 960..(i + a + n) * 960]);
            println!("acorda em {i}: dormindo {custo:.2}% de 1 nucleo; 1os 100 ms {:.1} dB (sempre ligado {:.1}); 100-300 ms {:.1} ({:.1}); 1-2 s {:.1} ({:.1})", q(&x, 0, 10), q(&cheio, 0, 10), q(&x, 10, 20), q(&cheio, 10, 20), q(&x, 100, 100), q(&cheio, 100, 100));
            assert!(q(&x, 0, 10) > q(&cheio, 0, 10) - 6. && q(&x, 10, 20) > q(&cheio, 10, 20) - 6.);
        }
    }
    #[test] fn tosse_igual_ao_fah_atual() {
        let Some((x, r)) = ler("voz16.f32").zip(ler("tosse.f32")) else { return };
        let (mut m, mut f) = (modelos::Tosse::nova().unwrap(), tosse::Fbank::novo());
        for (q, r) in x.windows(7920).step_by(3200).zip(r.chunks_exact(2)) { let (a, b) = m.rodar(f.calcular(q)).unwrap(); assert!((a - r[0]).abs() < 2e-3 && (b - r[1]).abs() < 2e-3, "{a} {b} {r:?}") }
    }
    /// The model only runs around speech: no piece of voice may come out weaker than with the model always on.
    #[test] fn so_na_fala_sem_perder_voz() {
        let Some(voz) = ler("voz.f32") else { return };
        let passa = |sempre: bool| {
            let p = Arc::new(Painel::default()); p.ruido.store(true, Relaxed); p.teto.por(-1.);
            let mut c = Cadeia::nova(p); c.ruido.carregar_ja(); c.ruido.sempre = sempre;
            let (mut x, t) = (voz.clone(), std::time::Instant::now());
            for b in x.chunks_exact_mut(960) { c.processar(b) }
            println!("sempre={sempre}: {:.1}% de 1 nucleo, quadros [rodou, calado] {:?}", t.elapsed().as_secs_f64() / (x.len() as f64 / 96000.) * 100., c.ruido.quadros);
            x
        };
        let (r, x) = (passa(true), passa(false));
        let db = |y: &[f32]| 10. * (y.iter().map(|v| v * v).sum::<f32>() / 1920. + 1e-12).log10();
        let v: Vec<f32> = r.chunks_exact(1920).zip(x.chunks_exact(1920)).skip(100).filter(|(r, _)| db(r) > -50.).map(|(r, x)| db(x) - db(r)).collect();
        let fracos = v.iter().filter(|d| **d < -3.).count();
        println!("{fracos} de {} pedacos 3 dB mais fracos", v.len());
        assert!(fracos * 500 <= v.len());
    }
}
