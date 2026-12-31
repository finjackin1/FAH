//! Peak limiter: one gain per 32 frames, looks 32 frames ahead, 60 ms release. Fixed delay of 64 frames while on.
const S: usize = 32;
const D: usize = 2 * S;

pub struct Limitador { anel: [f32; D * 2], ini: [f64; 4], fim: [f64; 4], solta: f64, g: f64, req_ant: f64, pico: f64, n: usize }

impl Default for Limitador {
    fn default() -> Self { Self { anel: [0.; D * 2], ini: [1.; 4], fim: [1.; 4], solta: 1. - (-(S as f64) / (0.06 * 48000.)).exp(), g: 1., req_ant: 1., pico: 0., n: 0 } }
}

impl Limitador {
    /// Far over any sound: nothing is held, only the delay stays, so turning the limiter on or off does not click.
    pub const LIVRE: f64 = 200.;
    /// teto = highest level allowed (dB); 0 = off.
    pub fn processar(&mut self, lr: &mut [f32], teto: f64) {
        if teto == 0. { return }
        let teto = 10f64.powf(teto / 20.);
        for q in lr.chunks_exact_mut(2) {
            let p = self.n % D * 2;
            let (l, r) = (q[0], q[1]);
            if self.n >= D {
                let m = self.n - D;
                let (sub, k) = ((m / S) & 3, m % S);
                let g = self.ini[sub] + (self.fim[sub] - self.ini[sub]) * (k + 1) as f64 / S as f64;
                q[0] = (f64::from(self.anel[p]) * g) as f32; q[1] = (f64::from(self.anel[p + 1]) * g) as f32;
            } else { q.fill(0.) }
            (self.anel[p], self.anel[p + 1]) = (l, r);
            self.pico = self.pico.max(l.abs().max(r.abs()).into());
            if (self.n + 1) % S == 0 {
                let req = (teto / self.pico.max(1e-12)).min(1.);
                let novo = self.req_ant.min(req).min(self.g + (1. - self.g) * self.solta);
                let s = (self.n / S).wrapping_sub(1) & 3;
                (self.ini[s], self.fim[s]) = (self.g, novo);
                (self.g, self.req_ant, self.pico) = (novo, req, 0.);
            }
            self.n += 1;
        }
    }
}
