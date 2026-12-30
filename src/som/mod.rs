//! PC sound: 3D speakers -> equalizer -> limiter. Everything here is plain math on 48 kHz stereo blocks.
pub mod caixas;
pub mod equalizador;
pub mod limitador;
mod receptor;

use crate::{espectro::Espectro, motor::fluxo::descer, util::F32};
use std::{sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}, thread::JoinHandle};

/// What the screens set and read while the sound plays.
#[derive(Default)]
pub struct Painel {
    /// "Som 3D" on; "compare" held (everything passes untouched)
    pub d3: AtomicBool, pub desviar: AtomicBool,
    /// Limiter ceiling in dB, 0 = off
    pub teto: F32, pub eq: equalizador::Pedido, pub esp: Espectro,
    /// Highest sample since the screen last looked
    pub pico: F32,
}
pub struct Cadeia { p: Arc<Painel>, caixas: Option<caixas::Caixas>, carga: Option<JoinHandle<caixas::Caixas>>, eq: equalizador::Equalizador, lim: limitador::Limitador }
impl Cadeia {
    /// The speakers are built in the background (about half a second); the sound passes without 3D meanwhile.
    pub fn nova(p: Arc<Painel>) -> Self { let eq = equalizador::Equalizador::novo(p.eq.clone()); Self { p, caixas: None, carga: Some(std::thread::spawn(caixas::Caixas::nova)), eq, lim: Default::default() } }
    /// `ent` = the 8 channels of a 7.1 cable; None = stereo already in `lr`.
    pub fn processar(&mut self, ent: Option<&[f32]>, lr: &mut [f32]) {
        if self.carga.as_ref().is_some_and(|c| c.is_finished()) { self.caixas = self.carga.take().and_then(|c| c.join().ok()) }
        let p = &self.p;
        let desviar = p.desviar.load(Relaxed);
        match &mut self.caixas { Some(c) if p.d3.load(Relaxed) && !desviar => c.processar(ent, lr), _ => if let Some(e) = ent { descer(e, 8, lr) } }
        let meio = |lr: &[f32]| lr.chunks_exact(2).map(|q| 0.5 * (q[0] + q[1])).collect::<Vec<_>>().into_iter();
        p.pico.pico(lr.iter().fold(0., |a, v| a.max(v.abs())));
        p.esp.antes(meio(lr));
        if !desviar { self.eq.processar(lr) }
        p.esp.depois(meio(lr), 0);
        if !desviar { self.lim.processar(lr, p.teto.ler().into()) }
    }
}

#[cfg(test)]
mod testes {
    use super::{caixas::Caixas, equalizador::{Ajuste, Equalizador}, limitador::Limitador};
    use crate::{filtro::{Banda, Tipo}, comparar::{diferenca, ler}};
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
        for (ch, ent, sai) in [(2, "in2.f32", "3d2.f32"), (8, "in8.f32", "3d8.f32")] {
            let Some((x, r)) = ler(ent).zip(ler(sai)) else { return };
            let mut c = Caixas::nova();
            let mut y = if ch == 2 { x.clone() } else { vec![0.; r.len()] };
            let t = std::time::Instant::now();
            for (i, q) in y.chunks_exact_mut(960).enumerate() { c.processar((ch == 8).then(|| &x[i * 3840..(i + 1) * 3840]), q) }
            println!("3d {ch}: {:.2}% de 1 nucleo", t.elapsed().as_secs_f64() / 6. * 100.);
            diferenca(sai, &y, &r, -120.);
        }
    }
}
