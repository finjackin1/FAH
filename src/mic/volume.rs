//! Voice volume and safety limiter = port of WebRTC AGC2 (BSD-3-Clause, Copyright (c) The WebRTC project authors, modules/audio_processing/agc2).
//! Every constant is the WebRTC one. Frames of 10 ms in the 16-bit scale, as WebRTC does; speech probability comes from Silero.
use super::ferramentas::Quadros;
use crate::util::{db_f, rampa};

const Q: usize = 480;
const SUBS: usize = 20;
const NS: usize = Q / SUBS;
const S16: f32 = 32768.;
const FALA: f32 = 0.95;                    // confident speech
const SEGUIDOS: i32 = 12;                  // speech frames in a row
const NIVEL_INI: f32 = -5. - 20. - 8. - 1.;
const EXTRA: f32 = 5.;

fn dbfs(v: f32) -> f32 { const K: f32 = -90.30899869919436; if v <= 1. { K } else { 20. * v.log10() + K } }

/// adaptive_mode_level_estimator
#[derive(Clone, Copy)]
struct Nivel { ttc: f32, num: f32, den: f32 }
const NIVEL: Nivel = Nivel { ttc: 400., num: NIVEL_INI, den: 1. };

/// saturation_protector
#[derive(Clone, Copy)]
struct Sat { folga: f32, max: f32, desde: i32, buf: [f32; 4], prox: usize, tam: usize }
const SAT: Sat = Sat { folga: 20., max: -90.31, desde: 0, buf: [0.; 4], prox: 0, tam: 0 };
impl Sat {
    fn atualiza(&mut self, pico: f32, nivel: f32) {
        self.max = self.max.max(pico); self.desde += 10;
        if self.desde > 400 { self.buf[self.prox] = self.max; self.prox = (self.prox + 1) % 4; self.tam = (self.tam + 1).min(4); self.max = -90.31; self.desde = 0 }
        let atrasado = if self.tam == 0 { self.max } else { self.buf[if self.tam == 4 { self.prox } else { 0 }] };
        let d = atrasado - nivel;
        let k = if d > self.folga { 0.9988493699365052 } else { 0.9997697679981565f32 };
        self.folga = (self.folga * k + d * (1. - k)).clamp(12., 25.);
    }
}

/// input_volume_controller.cc: WebRTC lowers the Windows mic volume when speech is too loud; here it is a gain on the same 0..255 scale.
const MAPA: [i32; 256] = [
    -56, -54, -52, -50, -48, -47, -45, -43, -42, -40, -38, -37, -35, -34, -33, -31, -30, -29, -27, -26, -25, -24, -23, -22, -20, -19, -18, -17, -16, -15, -14, -14,
    -13, -12, -11, -10, -9, -8, -8, -7, -6, -5, -5, -4, -3, -2, -2, -1, 0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8,
    8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 13, 14, 14, 15, 15, 15, 16, 16, 17, 17, 17, 18, 18, 18, 19, 19, 19, 20, 20, 21, 21,
    21, 22, 22, 22, 23, 23, 23, 24, 24, 24, 24, 25, 25, 25, 26, 26, 26, 27, 27, 27, 28, 28, 28, 28, 29, 29, 29, 30, 30, 30, 30, 31,
    31, 31, 32, 32, 32, 32, 33, 33, 33, 33, 34, 34, 34, 35, 35, 35, 35, 36, 36, 36, 36, 37, 37, 37, 38, 38, 38, 38, 39, 39, 39, 39,
    40, 40, 40, 40, 41, 41, 41, 41, 42, 42, 42, 42, 43, 43, 43, 44, 44, 44, 44, 45, 45, 45, 45, 46, 46, 46, 46, 47, 47, 47, 47, 48,
    48, 48, 48, 49, 49, 49, 49, 50, 50, 50, 50, 51, 51, 51, 51, 52, 52, 52, 52, 53, 53, 53, 53, 54, 54, 54, 54, 55, 55, 55, 55, 56,
    56, 56, 56, 57, 57, 57, 57, 58, 58, 58, 58, 59, 59, 59, 59, 60, 60, 60, 60, 61, 61, 61, 61, 62, 62, 62, 62, 63, 63, 63, 63, 64,
];
const VOL_MAX: usize = 255;

struct Interno {
    prelim: Nivel, confi: Nivel, nivel: f32, adj_nivel: i32,
    sat_p: Sat, sat_c: Sat, folga: f32, adj_sat: i32,
    min_en: f32, prelim_en: Option<f32>, ruido_en: f32, primeiro: bool, contador: i32,
    ate_subir: i32, ganho_db: f32, fator_ant: f32, fator: f32,
    vol: usize, q_vol: i32, q_fala: i32, primeiro_vol: bool, vol_mudou: bool, vol_ant: f32,
}

impl Interno {
    fn novo() -> Self {
        let min = 48000. * 2. * 2. / 100.;
        Self { prelim: NIVEL, confi: NIVEL, nivel: NIVEL_INI, adj_nivel: 0, sat_p: SAT, sat_c: SAT, folga: 25., adj_sat: 0,
            min_en: min, prelim_en: None, ruido_en: min, primeiro: true, contador: 500, ate_subir: SEGUIDOS, ganho_db: 8., fator_ant: db_f(8.), fator: db_f(8.),
            vol: VOL_MAX, q_vol: 0, q_fala: 0, primeiro_vol: true, vol_mudou: false, vol_ant: 1. }
    }
    fn vol_db(&self) -> f32 { (MAPA[self.vol] - MAPA[VOL_MAX]) as f32 }

    /// lim = last envelope of the limiter after this (0 = none yet)
    fn quadro(&mut self, x: &mut [f32], p: f32, lim: f32) {
        let n = x.len() as f32;
        let fv = db_f(self.vol_db());
        if fv != 1. || self.vol_ant != 1. { let (mut g, i) = (self.vol_ant, (fv - self.vol_ant) / n); for v in x.iter_mut() { *v *= g; g += i } }
        self.vol_ant = fv;
        if self.vol_mudou { (self.prelim, self.confi, self.nivel, self.adj_nivel) = (NIVEL, NIVEL, NIVEL_INI, 0); (self.sat_p, self.sat_c, self.folga, self.adj_sat) = (SAT, SAT, 25., 0); self.vol_mudou = false }
        let (mut e, mut pk) = (0f64, 0f32);
        for v in x.iter() { let s = v * S16; e += f64::from(s * s); pk = pk.max(s.abs()) }
        let (rms, pico, p) = (dbfs((e / f64::from(n)).sqrt() as f32), dbfs(pk), p.max(0.));
        let fala = p >= FALA;

        // speech level
        if !fala { if self.adj_nivel >= SEGUIDOS { self.confi = self.prelim } else if self.adj_nivel > 0 { self.prelim = self.confi } self.adj_nivel = 0 }
        else {
            self.adj_nivel += 1;
            let l = &mut self.prelim;
            let leak = if l.ttc == 0. { 1. - 1. / 400. } else { l.ttc -= 10.; 1. };
            l.num = l.num * leak + rms * p; l.den = l.den * leak + p;
            if self.adj_nivel >= SEGUIDOS { self.nivel = (l.num / l.den).clamp(-90., 30.) }
        }
        let confiante = self.confi.ttc == 0. || (self.adj_nivel >= SEGUIDOS && self.prelim.ttc == 0.);

        // input volume, once per second
        if p >= 0.7 { self.q_fala += 1 }
        self.q_vol += 1;
        if self.q_vol >= 100 {
            let razao = self.q_fala as f32 / 100.;
            (self.q_vol, self.q_fala) = (0, 0);
            if !self.primeiro_vol && razao >= 0.6 && confiante {
                let erro = if self.nivel > -12. { (-12. - self.nivel).round_ties_even() } else if self.nivel < -50. { (-50. - self.nivel).round_ties_even() } else { 0. }.clamp(-15., 15.) as i32;
                let mut nv = self.vol;
                if erro > 0 { while MAPA[nv] - MAPA[self.vol] < erro && nv < VOL_MAX { nv += 1 } } else if erro < 0 { while MAPA[nv] - MAPA[self.vol] > erro && nv > 20 { nv -= 1 } }
                if nv != self.vol { self.vol = nv; self.vol_mudou = true }
            }
        }
        self.primeiro_vol = false;

        // saturation protector
        if !fala { if self.adj_sat >= SEGUIDOS { self.sat_c = self.sat_p } else if self.adj_sat > 0 { self.sat_p = self.sat_c } self.adj_sat = 0 }
        else { self.adj_sat += 1; self.sat_p.atualiza(pico, self.nivel); if self.adj_sat >= SEGUIDOS { self.folga = self.sat_p.folga + EXTRA } }

        // noise floor
        let en = e as f32;
        if en > self.min_en {
            let pe = self.prelim_en.map_or(en, |v| v.min(en));
            self.prelim_en = Some(pe);
            if self.contador == 0 { self.primeiro = false; self.ruido_en = if self.ruido_en < pe { 0.5 * pe + 0.5 * self.ruido_en } else { pe }; self.contador = 500; self.prelim_en = None }
            else { self.ruido_en = if self.primeiro { pe } else { self.ruido_en.min(pe) }; self.contador -= 1 }
        }
        let ruido = dbfs((self.ruido_en / n).sqrt());

        // gain: towards -1 dBFS peaks, at most 30 dB, 3 dB/s, raised only after confident speech, noise kept under -50 dBFS
        let lim = if lim > 0. { dbfs(lim) } else { -90. };
        let entrada = self.nivel + self.folga;
        let mut alvo = if entrada < -31. { 30. } else if entrada < -1. { -1. - entrada } else { 0. }.min((-50. - ruido).max(0.));
        if !confiante && lim > -1. { alvo = alvo.min((-1. - (lim - self.ganho_db)).max(0.)) }
        let mut chegou = false;
        if !fala { self.ate_subir = SEGUIDOS } else if self.ate_subir > 0 { self.ate_subir -= 1; chegou = self.ate_subir == 0 }
        let passo = 3f32 * 10. / 1000.;
        let mut dif = alvo - self.ganho_db;
        if self.ate_subir != 0 { dif = dif.min(0.) }
        let mud = dif.clamp(-passo, if chegou { passo * SEGUIDOS as f32 } else { passo });
        if mud != 0. { self.fator = db_f(self.ganho_db + mud) }
        let (mut g, inc) = (self.fator_ant, (self.fator - self.fator_ant) / n);
        for v in x { *v *= g; g += inc }
        self.fator_ant = self.fator; self.ganho_db += mud;
    }
}

#[derive(Default)]
pub struct Nivelador { q: Quadros, i: Option<Box<Interno>>, /** blended in and out: the gain can be +30 dB */ g: f32, enche: usize }
impl Nivelador {
    /// dB it is adding now
    pub fn ganho(&self) -> f32 { self.i.as_ref().map_or(0., |i| i.ganho_db + i.vol_db()) }
    pub fn processar(&mut self, m: &mut [f32], ligado: bool, prob: f32, lim: f32) {
        if !ligado && self.g <= 0. { self.i = None; return }
        if self.i.is_none() { self.q.zerar(); self.enche = Q }
        let i = self.i.get_or_insert_with(|| Box::new(Interno::novo()));
        for x in m { let y = self.q.passar(*x, |f| i.quadro(f, prob, lim)); self.enche = self.enche.saturating_sub(1); let g = rampa(&mut self.g, ligado && self.enche == 0, 480.); *x = if g >= 1. { y } else { *x + (y - *x) * g } }
    }
}

const X: [f32; 32] = [30057.296875, 30148.986328125, 30240.67578125, 30424.052734375, 30607.4296875, 30790.806640625, 30974.18359375, 31157.560546875, 31340.939453125, 31524.31640625, 31707.693359375, 31891.0703125, 32074.447265625, 32257.82421875, 32441.201171875, 32624.580078125, 32807.95703125, 32991.33203125, 33174.7109375, 33358.08984375, 33541.46484375, 33724.84375, 33819.53515625, 34009.5390625, 34200.05859375, 34389.81640625, 34674.48828125, 35054.375, 35434.86328125, 35814.81640625, 36195.16796875, 36575.03125];
const M: [f32; 32] = [-3.515235675877192989e-07, -1.050251626111275982e-06, -2.085213736791047268e-06, -3.443004743530764244e-06, -4.773849468620028347e-06, -6.077375928725814447e-06, -7.353257842623861507e-06, -8.601219633419532329e-06, -9.821013009059242904e-06, -1.101243378798244521e-05, -1.217532644659513608e-05, -1.330956911260727793e-05, -1.441507538402220234e-05, -1.549179251014720649e-05, -1.653970684856176376e-05, -1.755882840370759368e-05, -1.854918446042574942e-05, -1.951086778717581183e-05, -2.044398024736437947e-05, -2.1348627342376858e-05, -2.222496914328075945e-05, -2.265374678245279938e-05, -2.242570917587727308e-05, -2.220122041762806475e-05, -2.19802095671184361e-05, -2.176260204578284174e-05, -2.133731686626560986e-05, -2.092481918225530535e-05, -2.052459603874012828e-05, -2.013615448959171772e-05, -1.975903069251216948e-05, -1.939277899509761482e-05];
const QC: [f32; 32] = [1.010565876960754395, 1.031631827354431152, 1.062929749488830566, 1.104239225387573242, 1.144973039627075195, 1.185109615325927734, 1.224629044532775879, 1.263512492179870605, 1.301741957664489746, 1.339300632476806641, 1.376173257827758789, 1.412345528602600098, 1.447803974151611328, 1.482536554336547852, 1.516532182693481445, 1.549780607223510742, 1.582272171974182129, 1.613999366760253906, 1.644955039024353027, 1.675132393836975098, 1.704526185989379883, 1.718986630439758301, 1.711274504661560059, 1.703639745712280273, 1.696081161499023438, 1.688597679138183594, 1.673851132392883301, 1.659391283988952637, 1.645209431648254395, 1.631297469139099121, 1.617647409439086914, 1.604251742362976074];

/// limiter.cc: peak of each 0.5 ms, instant attack, soft knee. Nothing leaves above the ceiling. Always on.
pub struct Limitador { q: Quadros, estado: f32, ultimo: f32 }
impl Default for Limitador { fn default() -> Self { Self { q: Quadros::default(), estado: 0., ultimo: 1. } } }

fn ganho(x: f32) -> f32 {
    if x <= X[0] { return 1. }
    if x >= 36766.300710566735 { return S16 / x }
    let k = X.partition_point(|v| *v < x) - 1;
    M[k] * x + QC[k]
}

impl Limitador {
    pub fn envelope(&self) -> f32 { self.estado }
    pub fn processar(&mut self, m: &mut [f32], teto_db: f32) {
        let s = S16 / db_f(teto_db.clamp(-30., 0.));
        let (estado, ultimo) = (&mut self.estado, &mut self.ultimo);
        for x in m { *x = self.q.passar(*x, |f| Self::quadro(estado, ultimo, f, s)) }
    }
    fn quadro(estado: &mut f32, ultimo: &mut f32, x: &mut [f32], s: f32) {
        const DECAI: f32 = 0.9998848773724686;
        let mut env: [f32; SUBS] = std::array::from_fn(|k| x[k * NS..(k + 1) * NS].iter().fold(0f32, |a, v| a.max((v * s).abs())));
        for k in 0..SUBS - 1 { env[k] = env[k].max(env[k + 1]) }
        for e in &mut env { *e = if *e > *estado { *e } else { *e * (1. - DECAI) + *estado * DECAI }; *estado = *e }
        let mut de = *ultimo;
        for (k, bloco) in x.chunks_exact_mut(NS).enumerate() {
            let para = ganho(env[k]);
            let d = (para - de) / NS as f32;
            // when the gain falls the first block keeps the old one, as limiter.cc does (its power ramp uses the integer i / n = 0)
            let cai = k == 0 && de > para;
            for (j, v) in bloco.iter_mut().enumerate() { let g = if cai { de } else { de + d * j as f32 }; *v = (*v * s * g).clamp(-32768., 32767.) / s }
            de = para;
        }
        *ultimo = de;
    }
}
