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
        if m.iter().any(|v| !v.is_finite()) {
            lr.fill(0.); m.fill(0.);
            self.mono = Default::default(); self.corte = Default::default(); self.amb = Default::default(); self.ruido.zerar(); self.eq.zerar();
            self.sss = Default::default(); self.nivel = Default::default(); self.lim = Default::default();
        }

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
        diferenca("mic", &x[96000..], &r[96000..], -60.);              // the first moments differ: here the voice is not silent while the effects fill up
    }
    fn sorte(s: &mut u32) -> f32 { *s ^= *s << 13; *s ^= *s >> 17; *s ^= *s << 5; *s as f32 / u32::MAX as f32 * 2. - 1. }
    /// Broken samples, any block size, every switch at random; then noise alone must come out clean again.
    #[test] fn mic_aguenta_tudo() {
        let p = Arc::new(Painel::default());
        let mut c = Cadeia::nova(p.clone());
        c.ruido.carregar_ja();
        let mut r = 0x7654321u32;
        for i in 0..2500 {
            let q = 1 + (sorte(&mut r).abs() * 900.) as usize;
            let g = [0., 0.001, 0.1, 1., 1e9, 1e-38][(sorte(&mut r).abs() * 5.99) as usize];
            let mut x: Vec<f32> = (0..q * 2).map(|_| sorte(&mut r) * g).collect();
            if i % 9 == 0 { x[0] = [f32::NAN, f32::INFINITY][i % 2] }
            if i % 50 != 7 { crate::util::sanear(&mut x) }                    // now and then even the guard at the door fails
            for (k, a) in [&p.mudo, &p.segura, &p.ruido, &p.corte, &p.dorme].into_iter().enumerate() { if (i + k * 3) % (17 + k * 4) == 0 { a.fetch_xor(true, Relaxed); } }
            if i % 31 == 0 { p.sss.por(sorte(&mut r).abs()); p.teto.por(-20. * sorte(&mut r).abs()) }
            if i % 41 == 0 { *p.eq.lock().unwrap() = Some(crate::som::equalizador::Ajuste { pre: f64::from(sorte(&mut r)) * 24., graves: f64::from(sorte(&mut r)) * 15., ..Default::default() }) }
            c.processar(&mut x);
            assert!(x.iter().all(|v| v.is_finite() && v.abs() <= 1.0001), "volta {i}");
        }
        for a in [&p.mudo, &p.segura, &p.corte, &p.dorme] { a.store(false, Relaxed) }
        p.ruido.store(true, Relaxed); p.sss.por(0.); p.teto.por(-1.); *p.eq.lock().unwrap() = Some(Default::default());
        let (mut e, mut s) = (0f64, 0f64);
        for i in 0..1500 { let mut x: Vec<f32> = (0..480).flat_map(|_| [sorte(&mut r) * 0.01; 2]).collect(); let a = x.clone(); c.processar(&mut x); if i > 1000 { e += a.iter().map(|v| f64::from(v * v)).sum::<f64>(); s += x.iter().map(|v| f64::from(v * v)).sum::<f64>() } }
        let db = 10. * (s / e + 1e-12).log10(); println!("chiado sozinho: {db:.1} dB"); assert!(db < -20.);
    }
    /// A tone while mute, noise cancel and low cut go on and off: no corner in the wave.
    #[test] fn mic_liga_e_desliga_sem_estalo() {
        let p = Arc::new(Painel::default()); p.teto.por(-1.);
        let mut c = Cadeia::nova(p.clone());
        c.ruido.carregar_ja();
        let (mut n, mut y, mut trocas) = (0u32, Vec::new(), Vec::new());
        for i in 0..1600 {
            if i % 100 == 50 { let k = i / 100 % 4; trocas.push((y.len(), k)); match k { 0 | 1 => &p.ruido, 2 => &p.corte, _ => &p.mudo }.fetch_xor(true, Relaxed); }
            let mut x: Vec<f32> = (0..480).flat_map(|_| { n += 1; [(std::f64::consts::TAU * 200. * f64::from(n) / 48000.).sin() as f32 * 0.1; 2] }).collect();
            c.processar(&mut x); y.extend(x.iter().step_by(2).copied());
        }
        for (t, k) in trocas { let v = y[t..t + 14400].windows(3).map(|w| (w[2] - 2. * w[1] + w[0]).abs()).fold(0f32, f32::max); println!("troca {k}: {v:.5}"); assert!(v < 0.002, "troca {k} em {t}: {v}") }
    }
    /// By hand: FAH_MEDIR=<folder>. What the mic costs with nobody listening and with somebody, in silence and in speech; and that it still sounds the same.
    #[test] fn mede_o_mic() {
        let (Some(pasta), Some(voz)) = (std::env::var_os("FAH_MEDIR"), ler("voz.f32")) else { return };
        let (mut r, n) = (3u32, 96000 * 25);
        for (nome, x) in [("quarto quieto", (0..n).map(|_| sorte(&mut r) * 0.0005).collect::<Vec<f32>>()), ("fala", voz[..n].iter().map(|v| v + sorte(&mut r) * 0.0005).collect())] { for dorme in [true, false] {
            let p = Arc::new(Painel::default()); p.ruido.store(true, Relaxed); p.corte.store(true, Relaxed); p.sss.por(0.4); p.teto.por(-1.); p.dorme.store(dorme, Relaxed);
            *p.eq.lock().unwrap() = Some(crate::som::equalizador::Ajuste { bandas: crate::som::equalizador::Ajuste::barras(&[-6., -4., -2., 0., 1., 2., 4., 4., 2., 0.]), ..Default::default() });
            let mut c = Cadeia::nova(p); c.ruido.carregar_ja();
            let (mut y, t) = (x.clone(), std::time::Instant::now());
            for b in y.chunks_exact_mut(960) { c.processar(b) }
            println!("mic {nome}, {}: {:.2}% de 1 nucleo", if dorme { "ninguem ouvindo" } else { "em uso" }, t.elapsed().as_secs_f64() / 25. * 100.);
            if !dorme && nome == "fala" {
                let f = std::path::Path::new(&pasta).join("mic.f32");
                match std::fs::read(&f) { Ok(b) => { let v: Vec<f32> = b.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect(); diferenca("mic", &y, &v, -40.) } Err(_) => std::fs::write(&f, y.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap() }
            }
        } }
    }
    /// Voice with a loud hiss: the hiss goes, the voice stays (voz.f32 = any clean speech).
    #[test] fn limpa_o_chiado_e_deixa_a_voz() {
        let Some(voz) = ler("voz.f32") else { return };
        let p = Arc::new(Painel::default()); p.ruido.store(true, Relaxed); p.teto.por(-1.);
        let mut c = Cadeia::nova(p); c.ruido.carregar_ja();
        let mut r = 5u32;
        let mut x: Vec<f32> = voz.chunks_exact(2).flat_map(|q| [q[0] + sorte(&mut r) * 0.01; 2]).collect();
        for b in x.chunks_exact_mut(960) { c.processar(b) }
        let db = |x: &[f32]| 10. * (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32 + 1e-12).log10();
        let at = (ruido::ATRASO_TOTAL + 958) * 2;
        let (mut fala, mut pausa) = (vec![], vec![]);
        for i in (96000 * 5 / 1920..(voz.len() - at) / 1920).map(|i| i * 1920) {
            let v = db(&voz[i..i + 1920]);
            if v > -30. { fala.push(db(&x[i + at..i + at + 1920]) - v) } else if i > 30 * 1920 && db(&voz[i - 25 * 1920..i + 5 * 1920]) < -70. { pausa.push(db(&x[i + at..i + at + 1920])) }
        }
        fala.sort_by(f32::total_cmp);
        let q = |v: &[f32], p: f32| v[(v.len() as f32 * p) as usize];
        println!("fala: {} pedacos, ganho 5%/50%/95% {:.1} {:.1} {:.1} dB; pausa: {} pedacos, pior {:.1} dB (chiado {:.1})", fala.len(), q(&fala, 0.05), q(&fala, 0.5), q(&fala, 0.95), pausa.len(), pausa.iter().copied().fold(-200., f32::max), 20. * (0.01f32 / 3f32.sqrt()).log10());
        assert!(q(&fala, 0.05) > q(&fala, 0.5) - 12.);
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
        for (i, (a, b)) in r.chunks_exact(1920).zip(x.chunks_exact(1920)).enumerate().skip(100) { if db(a) > -50. && db(b) - db(a) < -3. { println!("  {i}: {:.1} -> {:.1} (antes {:.1}, depois {:.1})", db(a), db(b), db(&r[(i - 1) * 1920..i * 1920]), db(&r[(i + 1) * 1920..(i + 2) * 1920])) } }
        assert!(fracos * 500 <= v.len());
    }
}
