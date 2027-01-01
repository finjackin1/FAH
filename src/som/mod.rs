//! PC sound: 3D speakers -> equalizer -> limiter. Everything here is plain math on 48 kHz stereo blocks.
pub mod caixas;
pub mod equalizador;
pub mod limitador;
mod receptor;

use crate::{espectro::Espectro, motor::fluxo::descer, util::{F32, db_f, rampa}};
use std::{sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}, thread::JoinHandle};

/// What the screens set and read while the sound plays.
#[derive(Default)]
pub struct Painel {
    /// "Som 3D" on; "compare" held (everything passes untouched)
    pub d3: AtomicBool, pub desviar: AtomicBool,
    /// Limiter ceiling in dB, 0 = off
    pub teto: F32,
    /// Room for the equalizer in dB (0 or less): everything leaves this much lower, "compare" too, so both sound equally loud
    pub folga: F32, pub eq: equalizador::Pedido, pub esp: Espectro,
    /// Highest sample since the screen last looked
    pub pico: F32,
}
pub struct Cadeia { p: Arc<Painel>, caixas: Option<caixas::Caixas>, carga: Option<JoinHandle<caixas::Caixas>>, eq: equalizador::Equalizador, lim: limitador::Limitador,
    /// the same block without 3D; how much of the 3D is heard (0..1), samples until the speakers have sound; how much of the untouched sound is heard
    seco: Vec<f32>, g3: f32, enche: usize, cru: f32,
    /// Gain of `folga` now (0..1); None = nothing played yet
    folga: Option<f32> }
/// Every effect goes on and off in 20 ms, never in one step.
const TROCA: f32 = 960.;
impl Cadeia {
    /// The speakers are built in the background (about half a second); the sound passes without 3D meanwhile.
    pub fn nova(p: Arc<Painel>) -> Self { let eq = equalizador::Equalizador::novo(p.eq.clone()); Self { p, caixas: None, carga: Some(std::thread::spawn(caixas::Caixas::nova)), eq, lim: Default::default(), seco: vec![], g3: 0., enche: 0, cru: 0., folga: None } }
    /// `ent` = the 8 channels of a 7.1 cable; None = stereo already in `lr`.
    pub fn processar(&mut self, ent: Option<&[f32]>, lr: &mut [f32]) {
        if self.carga.as_ref().is_some_and(|c| c.is_finished()) { self.caixas = self.carga.take().and_then(|c| c.join().ok()) }
        let p = &self.p;
        let desviar = p.desviar.load(Relaxed);
        self.seco.resize(lr.len(), 0.);
        match ent { Some(e) => descer(e, 8, &mut self.seco), None => self.seco.copy_from_slice(lr) }
        let quer = p.d3.load(Relaxed) && !crate::motor::tela::PRONTO.load(Relaxed);
        match &mut self.caixas {
            Some(c) if quer || self.g3 > 0. => {
                c.processar(ent, lr);
                if !quer || self.g3 < 1. {
                    for (q, s) in lr.chunks_exact_mut(2).zip(self.seco.chunks_exact(2)) {
                        let g = if quer && self.enche > 0 { self.enche -= 1; self.g3 } else { rampa(&mut self.g3, quer, TROCA) };
                        for i in 0..2 { q[i] = s[i] + (q[i] - s[i]) * g }
                    }
                }
            }
            _ => { lr.copy_from_slice(&self.seco); self.enche = 2 * receptor::N }
        }
        let meio = |lr: &[f32]| lr.chunks_exact(2).map(|q| 0.5 * (q[0] + q[1])).collect::<Vec<_>>().into_iter();
        let ve = if desviar { &self.seco[..] } else { &*lr };
        p.pico.pico(ve.iter().fold(0., |a, v| a.max(v.abs())));
        p.esp.antes(meio(ve));
        self.eq.processar(lr);
        p.esp.depois(meio(if desviar { &self.seco } else { &*lr }), 0);
        // after the bars and meters: they show the sound, not the room
        let alvo = db_f(p.folga.ler().clamp(-24., 0.));
        let g = self.folga.get_or_insert(alvo);
        if *g != 1. || alvo != 1. { for (q, s) in lr.chunks_exact_mut(2).zip(self.seco.chunks_exact_mut(2)) { *g += (alvo - *g).clamp(-1. / TROCA, 1. / TROCA); for i in 0..2 { q[i] *= *g; s[i] *= *g } } }
        let teto = f64::from(p.teto.ler());
        self.lim.processar(lr, if teto < 0. { teto } else { limitador::Limitador::LIVRE });
        // "compare": the effects go on underneath, ready to come back
        if desviar || self.cru > 0. { for (q, s) in lr.chunks_exact_mut(2).zip(self.seco.chunks_exact(2)) { let g = rampa(&mut self.cru, desviar, TROCA); for i in 0..2 { q[i] += (s[i] - q[i]) * g } } }
        if lr.iter().any(|v| !v.is_finite()) { self.eq.zerar(); self.lim = Default::default(); if let Some(c) = &mut self.caixas { c.zerar() } lr.fill(0.) }
    }
}

#[cfg(test)]
mod testes {
    use super::{caixas::Caixas, equalizador::{Ajuste, Equalizador}, limitador::Limitador};
    use crate::{filtro::{Banda, Tipo}, comparar::{diferenca, ler}};
    use super::*;
    /// Repeatable noise, -1..1.
    pub fn sorte(s: &mut u32) -> f32 { *s ^= *s << 13; *s ^= *s >> 17; *s ^= *s << 5; *s as f32 / u32::MAX as f32 * 2. - 1. }
    fn ate(s: &mut u32, n: usize) -> usize { ((sorte(s) + 1.) / 2. * n as f32) as usize % n }
    fn pronta(p: &Arc<Painel>) -> Cadeia { let mut c = Cadeia::nova(p.clone()); c.caixas = c.carga.take().and_then(|c| c.join().ok()); c }
    fn tom(n: &mut usize, q: usize, f: f64, a: f32) -> Vec<f32> { (0..q).flat_map(|_| { *n += 1; let v = (std::f64::consts::TAU * f * *n as f64 / 48000.).sin() as f32 * a; [v, v] }).collect() }

    /// Hours of abuse in seconds: broken samples, huge peaks, any block size, 8 or 2 channels, every switch flipped at random.
    #[test] fn som_aguenta_tudo() {
        let p = Arc::new(Painel::default());
        let mut c = pronta(&p);
        let mut r = 0x1234567u32;
        for i in 0..6000 {
            let q = 1 + ate(&mut r, 1024);
            let sete = i / 100 % 3 == 1;
            let modo = ate(&mut r, 12);
            let mut e: Vec<f32> = (0..q * 8).map(|_| match modo { 0 => 0., 1 => sorte(&mut r) * 1e9, 2 => 1e-38 * sorte(&mut r), _ => sorte(&mut r) }).collect();
            if modo == 3 { let k = ate(&mut r, e.len()); e[k] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY][i % 3] }
            crate::util::sanear(&mut e);
            if ate(&mut r, 6) == 0 { p.d3.fetch_xor(true, Relaxed); }
            if ate(&mut r, 6) == 0 { p.desviar.fetch_xor(true, Relaxed); }
            if ate(&mut r, 6) == 0 { p.teto.por([0., -1., -12., -30.][ate(&mut r, 4)]) }
            if ate(&mut r, 6) == 0 { p.folga.por([0., -3., -6., -12.][ate(&mut r, 4)]) }
            if ate(&mut r, 6) == 0 {
                let mut n = |a: f64, b: f64| a + (b - a) * f64::from(sorte(&mut r) + 1.) / 2.;
                let bandas = (0..12).map(|k| Banda { t: Tipo::TODOS[k % 5], f: n(-50., 40000.), g: n(-40., 40.), q: n(-1., 40.), on: true }).collect::<Vec<_>>();
                *p.eq.lock().unwrap() = Some(Ajuste { pre: n(-24., 24.), graves: n(-15., 15.), agudos: n(-15., 15.), correcao: bandas.clone(), bandas, correcao_pre: n(-30., 0.) });
            }
            let mut lr = e[..q * 2].to_vec();
            c.processar(sete.then_some(&e[..]), &mut lr);
            assert!(lr.iter().all(|v| v.is_finite()), "volta {i}");
        }
        // and afterwards it is as good as new
        p.d3.store(false, Relaxed); p.desviar.store(false, Relaxed); p.teto.por(0.); p.folga.por(0.); *p.eq.lock().unwrap() = Some(Ajuste::default());
        let mut n = 0; let mut pico = 0f32;
        for i in 0..400 { let mut lr = tom(&mut n, 480, 440., 0.25); c.processar(None, &mut lr); if i > 300 { pico = pico.max(lr.iter().fold(0., |a, v| a.max(v.abs()))) } }
        assert!((pico - 0.25).abs() < 1e-3, "{pico}");
    }
    /// A pure low tone while each effect goes on and off: a click would be a corner in the wave.
    #[test] fn ligar_e_desligar_nao_estala() {
        let p = Arc::new(Painel::default());
        let mut c = pronta(&p);
        let (mut n, mut y, mut trocas) = (0, vec![], vec![]);
        for i in 0..1200 {
            if i % 50 == 25 { let k = i / 50 % 8; trocas.push((y.len() / 2, k)); match k {
                0 | 3 => { p.d3.fetch_xor(true, Relaxed); }
                1 | 4 => { p.desviar.fetch_xor(true, Relaxed); }
                2 => p.teto.por(-20.),
                6 => p.folga.por(-6.),
                7 => p.folga.por(-3.),
                _ => { p.teto.por(0.); *p.eq.lock().unwrap() = Some(Ajuste { pre: if i % 100 < 50 { -6. } else { 0. }, graves: 3., ..Default::default() }) }
            } }
            let mut lr = tom(&mut n, 480, 200., 0.25);
            c.processar(None, &mut lr);
            y.extend(lr);
        }
        let e: Vec<f32> = y.chunks_exact(2).map(|q| q[0]).collect();
        let canto = |a: usize, b: usize| e[a..b].windows(3).map(|w| (w[2] - 2. * w[1] + w[0]).abs()).fold(0f32, f32::max);
        // the tone alone bends by A (2 pi f / 48000)^2 = 0.00017
        for (t, k) in trocas { if t > 48000 { let v = canto(t, t + 4800); assert!(v < 0.002, "troca {k} em {t}: {v}") } }
    }
    /// 6 dB of room: half the size, the same with "compare" held, a +6 dB boost at full volume no longer goes over, and the bars do not drop.
    #[test] fn folga_abaixa_tudo_igual() {
        let p = Arc::new(Painel::default());
        let mut c = pronta(&p);
        let mut n = 0;
        let mut sai = |c: &mut Cadeia| { let mut m = 0f32; for i in 0..100 { let mut lr = tom(&mut n, 480, 1000., 0.99); c.processar(None, &mut lr); if i > 50 { m = m.max(lr.iter().fold(0., |a, v| a.max(v.abs()))) } } m };
        let quase = |a: f32, b: f32| assert!((a / b - 1.).abs() < 0.01, "{a} {b}");
        let boost = Ajuste { bandas: vec![Banda { t: Tipo::Pico, f: 1000., g: 6., q: 1., on: true }], ..Default::default() };
        *p.eq.lock().unwrap() = Some(boost);
        quase(sai(&mut c), 0.99 * db_f(6.));                       // without room it would be cut by Windows
        p.folga.por(-6.);
        let com = sai(&mut c); quase(com, 0.99); assert!(com < 1., "{com}");
        p.pico.tomar(); sai(&mut c); quase(p.pico.tomar(), 0.99);
        p.desviar.store(true, Relaxed); quase(sai(&mut c), 0.99 * db_f(-6.));
        p.desviar.store(false, Relaxed); p.folga.por(0.); quase(sai(&mut c), 0.99 * db_f(6.));
    }
    #[test] fn silencio_sai_silencio() {
        let p = Arc::new(Painel::default());
        p.d3.store(true, Relaxed); p.teto.por(-1.); *p.eq.lock().unwrap() = Some(Ajuste { graves: 15., agudos: 15., pre: 12., ..Default::default() });
        let mut c = pronta(&p);
        let mut n = 0;
        for _ in 0..50 { let mut lr = tom(&mut n, 480, 100., 0.5); c.processar(None, &mut lr) }
        let mut lr = vec![0f32; 960];
        for _ in 0..300 { lr.fill(0.); c.processar(None, &mut lr) }
        assert!(lr.iter().all(|v| v.abs() < 1e-7), "{:?}", lr.iter().fold(0f32, |a, v| a.max(v.abs())));
    }
    /// Nothing leaves over the ceiling, whatever comes in.
    #[test] fn teto_segura_os_picos() {
        let (mut l, mut r) = (Limitador::default(), 77u32);
        let teto = 10f32.powf(-6. / 20.) * 1.0001;
        for i in 0..4000 {
            let q = 1 + ate(&mut r, 700);
            let g = if i % 7 == 0 { 16. } else { 0.3 };
            let mut lr: Vec<f32> = (0..q * 2).map(|_| sorte(&mut r) * g).collect();
            l.processar(&mut lr, -6.);
            assert!(lr.iter().all(|v| v.abs() <= teto), "{i}: {}", lr.iter().fold(0f32, |a, v| a.max(v.abs())));
        }
    }
    /// Each cable channel comes from its own side, and the 3D is about as loud as the plain sound.
    #[test] fn som3d_poe_cada_canal_no_lugar() {
        let mut c = Caixas::nova();
        let mut roda = |ch: Option<usize>| {
            c.zerar();
            let (mut r, mut e) = (99u32, [0f64; 2]);
            for i in 0..100 {
                let mut lr = vec![0f32; 960]; let mut x = vec![0f32; 3840];
                match ch { Some(k) => for q in x.chunks_exact_mut(8) { q[k] = sorte(&mut r) * 0.3 }, None => for q in lr.chunks_exact_mut(2) { let v = sorte(&mut r) * 0.3; q.fill(v) } }
                c.processar(ch.is_some().then_some(&x[..]), &mut lr);
                if i >= 20 { for q in lr.chunks_exact(2) { for k in 0..2 { e[k] += f64::from(q[k]).powi(2) } } }
            }
            e.map(|v| 10. * (v / 38400.).log10())
        };
        for (e, d) in [(0, 1), (4, 5), (6, 7)] {
            let (a, b) = (roda(Some(e)), roda(Some(d)));
            println!("canais {e}/{d}: {a:.1?} {b:.1?}");
            assert!(a[0] > a[1] + 3. && b[1] > b[0] + 3. && (a[0] - b[1]).abs() < 0.5);
        }
        let m = roda(Some(2)); assert!((m[0] - m[1]).abs() < 1.5, "{m:?}");
        assert!(roda(Some(3)).iter().all(|v| v.is_finite()));
        let plano = 10. * (0.3f64 * 0.3 / 3.).log10();
        let e = roda(None); println!("estéreo 3D {e:.1?}, plano {plano:.1}"); assert!(e.iter().all(|v| (v - plano).abs() < 6.));
    }
    /// By hand: FAH_MEDIR=<folder>. The first run keeps the sound of today there; the next ones must sound the same. Prints what each effect costs.
    #[test] fn mede_o_som() {
        let Some(pasta) = std::env::var_os("FAH_MEDIR") else { return };
        let n = 48000 * 12;
        let mut r = 9u32;
        // chords, noise bursts and a moving voice, different on each channel
        let canal = |c: usize, r: &mut u32| -> Vec<f32> { (0..n).map(|i| { let t = i as f64 / 48000.; let a = (1..9).map(|k| (std::f64::consts::TAU * 55. * f64::from(k * k) * (1. + 0.07 * (c % 3) as f64) * t).sin() / f64::from(k)).sum::<f64>() * 0.08 * (0.6 + 0.4 * (t * (1.3 + c as f64)).sin());
            let b = (t * 700. * std::f64::consts::TAU).sin() * 0.1 * (t * 2.).sin().max(0.); (a + if c < 3 { b } else { 0. }) as f32 + sorte(r) * if (i / 6000 + c) % 5 == 0 { 0.15 } else { 0.002 } }).collect() };
        let cs: Vec<Vec<f32>> = (0..8).map(|c| canal(c, &mut r)).collect();
        for sete in [false, true] {
            let p = Arc::new(Painel::default());
            p.d3.store(true, Relaxed); p.teto.por(-3.);
            *p.eq.lock().unwrap() = Some(Ajuste { pre: 2., graves: 3., bandas: Ajuste::barras(&[2., 1., 0., -1., 0., 2., 4., 5., 3., 1.]), ..Default::default() });
            let mut c = pronta(&p);
            let mut y = Vec::with_capacity(n * 2);
            let t = std::time::Instant::now();
            for b in 0..n / 480 {
                let x: Vec<f32> = (b * 480..(b + 1) * 480).flat_map(|i| if sete { cs.iter().map(|c| c[i]).collect::<Vec<_>>() } else { vec![cs[0][i], cs[1][i]] }).collect();
                let mut lr = if sete { vec![0.; 960] } else { x.clone() };
                c.processar(sete.then_some(&x[..]), &mut lr); y.extend(lr);
            }
            println!("som {}: {:.3}% de 1 nucleo", if sete { "7.1" } else { "estereo" }, t.elapsed().as_secs_f64() / 12. * 100.);
            let f = std::path::Path::new(&pasta).join(if sete { "som8.f32" } else { "som2.f32" });
            match std::fs::read(&f) { Ok(b) => { let v: Vec<f32> = b.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect(); diferenca("som", &y, &v, -90.) } Err(_) => std::fs::write(&f, y.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap() }
        }
        let x: Vec<f32> = cs[0].iter().zip(&cs[1]).flat_map(|(a, b)| [*a, *b]).collect();
        let mede = |nome: &str, f: &mut dyn FnMut(&mut [f32])| { let mut y = x.clone(); let t = std::time::Instant::now(); for b in y.chunks_exact_mut(960) { f(b) } println!("  {nome}: {:.3}%", t.elapsed().as_secs_f64() / 12. * 100.) };
        let mut c = Caixas::nova(); mede("3D", &mut |b| c.processar(None, b));
        let mut e = Equalizador::default(); *e.pedido.lock().unwrap() = Some(Ajuste { graves: 3., bandas: Ajuste::barras(&[2., 1., 0., -1., 0., 2., 4., 5., 3., 1.]), ..Default::default() }); mede("equalizador", &mut |b| e.processar(b));
        let mut l = Limitador::default(); mede("limitador", &mut |b| l.processar(b, -3.));
        let s = crate::espectro::Espectro::default(); mede("barras", &mut |b| for _ in 0..2 { s.antes(b.chunks_exact(2).map(|q| 0.5 * (q[0] + q[1])).collect::<Vec<_>>().into_iter()) });
    }
    /// Same settings the C# harness used, changed at 1/3 and 2/3 of the sound.
    #[test] fn eq_igual_ao_fah_atual() {
        let Some((mut x, r)) = ler("in2.f32").zip(ler("eq.f32")) else { return };
        let b = |t, f, g, q| Banda { t, f, g, q, on: true };
        let aj = [(Ajuste { pre: -3., graves: 5., agudos: 3., bandas: Ajuste::barras(&[2., 1., 0., -1., 0., 2., 4., 5., 3., 1.]), ..Default::default() }, -1.),
            (Ajuste { pre: 2., agudos: 4., bandas: vec![b(Tipo::Grave, 90., 4., 0.7), b(Tipo::Pico, 900., -2., 1.4), b(Tipo::PassaAlta, 60., 3.5, 0.7)], ..Default::default() }, -6.),
            (Ajuste { graves: 5., bandas: Ajuste::barras(&[3.5, 3.5, 0., 0., 0., 0., 0., 0., 0., 0.]), correcao_pre: -4.7,
                correcao: vec![b(Tipo::Grave, 105., -1.6, 0.7), b(Tipo::Pico, 174., -3.1, 1.01), b(Tipo::Pico, 5524., 4.8, 2.31), b(Tipo::Agudo, 10000., 2.1, 0.7)], ..Default::default() }, 0.)];
        let (mut e, mut l) = (Equalizador::default(), Limitador::default());
        for (i, q) in x.chunks_exact_mut(960).enumerate() { if i % 200 == 0 { *e.pedido.lock().unwrap() = Some(aj[i / 200].0.clone()) } e.processar(q); l.processar(q, aj[i / 200].1) }
        diferenca("eq", &x, &r, -120.);
    }
    #[test] fn som3d_igual_ao_fah_atual() {
        {
            let Some((x, r)) = ler("in8.f32").zip(ler("3d8.f32")) else { return };
            let mut c = Caixas::nova();
            let mut y = vec![0.; r.len()];
            let t = std::time::Instant::now();
            for (i, q) in y.chunks_exact_mut(960).enumerate() { c.processar(Some(&x[i * 3840..(i + 1) * 3840]), q) }
            println!("3d 7.1: {:.2}% de 1 nucleo", t.elapsed().as_secs_f64() / 6. * 100.);
            diferenca("3d8", &y, &r, -120.);
        }
    }
}
