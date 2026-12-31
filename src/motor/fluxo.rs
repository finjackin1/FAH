//! One sound path: Entrada (cable or mic) -> effects -> readers of one or more Saidas. All 48 kHz float; Windows converts other rates.
use super::{aparelhos::{Ponta, abrir, com, formato}, placa::Pino, programa::Desfaz, tela};
use crate::util::{F32, agora, sanear};
use std::{sync::{Arc, Mutex, MutexGuard, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}, mpsc}, thread::JoinHandle, time::Instant};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Media::Audio::*,
        System::{Com::{CLSCTX_ALL, CoTaskMemFree}, Threading::{AvSetMmThreadCharacteristicsW, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForSingleObject}},
    },
    core::{Error, Result, w},
};

pub const TAXA: usize = 48000;
fn tranca<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
/// "Pro Audio" priority for this thread. Numbers too small to hear count as zero: the tail of a filter in silence would make the processor crawl.
pub fn urgente() {
    let mut i = 0;
    unsafe { let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut i); }
    #[cfg(target_arch = "x86_64")]
    unsafe { let mut m = 0u32; std::arch::asm!("stmxcsr [{}]", in(reg) &mut m, options(nostack)); m |= 0x8040; std::arch::asm!("ldmxcsr [{}]", in(reg) &m, options(nostack)); }
}

/// Windows event that wakes an audio thread; closed when the last owner leaves.
pub struct Sinal(pub HANDLE);
unsafe impl Send for Sinal {}
unsafe impl Sync for Sinal {}
impl Sinal {
    pub fn novo() -> Result<Self> { Ok(Self(unsafe { CreateEventW(None, false, false, None)? })) }
    pub fn tocar(&self) { unsafe { let _ = SetEvent(self.0); } }
    pub fn esperar(&self, ms: u32) { unsafe { WaitForSingleObject(self.0, ms); } }
}
impl Drop for Sinal { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

/// Thread that stops and is waited for when dropped.
pub struct Fio { vivo: Arc<AtomicBool>, sinal: Arc<Sinal>, fio: Option<JoinHandle<()>> }
impl Drop for Fio { fn drop(&mut self) { self.vivo.store(false, Relaxed); self.sinal.tocar(); if let Some(f) = self.fio.take() { let _ = f.join(); } } }
impl Fio {
    /// `prepara` opens the device inside the new thread and returns the loop; its error comes back here.
    pub fn novo<T: Send + 'static, L: FnOnce(&AtomicBool, &Sinal)>(nome: &str, prepara: impl FnOnce(&Sinal) -> Result<(T, L)> + Send + 'static) -> Result<(Self, T)> {
        let (vivo, sinal) = (Arc::new(AtomicBool::new(true)), Arc::new(Sinal::novo()?));
        let (tx, rx) = mpsc::channel();
        let (v, s) = (vivo.clone(), sinal.clone());
        let fio = std::thread::Builder::new().name(nome.into()).spawn(move || { com(); urgente(); match prepara(&s) { Ok((t, laco)) => { let _ = tx.send(Ok(t)); laco(&v, &s) } Err(e) => { let _ = tx.send(Err(e)); } } }).ok();
        let f = Self { vivo, sinal, fio };
        let t = rx.recv().unwrap_or_else(|_| Err(Error::from_hresult(AUDCLNT_E_SERVICE_NOT_RUNNING)))?;
        Ok((f, t))
    }
}

/// Queue between two clocks: each card runs at its own speed, so the reader follows the queue level at 1 +-0.5 % with 4-point Hermite
/// interpolation. An empty queue fades out, refills and fades in (no clicks); each miss raises the reserve by 5 ms, up to 60.
pub struct Leitor { i: Mutex<Fila>, pub volume: F32, pub mudo: AtomicBool, pub faltas: AtomicU64, /** volume of the last block */ g: F32 }
struct Fila { buf: Vec<[f32; 2]>, ini: usize, n: usize, alvo: usize, src: Vec<[f32; 2]>, frac: f64, r: f64, preparando: bool, lidos: u64 }
const MS: usize = TAXA / 1000;

impl Fila {
    fn descartar(&mut self, m: usize) { let m = m.min(self.n); self.ini = (self.ini + m) % self.buf.len(); self.n -= m }
    fn puxar(&mut self, m: usize) { for _ in 0..m.min(self.n) { self.src.push(self.buf[self.ini]); self.ini = (self.ini + 1) % self.buf.len(); self.n -= 1 } }
}
impl Leitor {
    pub fn novo(alvo_ms: usize) -> Arc<Self> {
        Arc::new(Self { i: Mutex::new(Fila { buf: vec![[0.; 2]; TAXA * 2], ini: 0, n: 0, alvo: alvo_ms * MS, src: Vec::with_capacity(8192), frac: 0., r: 1., preparando: true, lidos: 0 }), volume: F32::novo(1.), mudo: Default::default(), faltas: Default::default(), g: F32::novo(f32::NAN) })
    }
    /// Adds this reader to `soma`; volume and mute change along the block, without a click.
    fn somar(&self, soma: &mut [f32], tmp: &mut [f32]) {
        let toca = self.ler(tmp);
        let para = if self.mudo.load(Relaxed) { 0. } else { self.volume.ler() };
        let de = self.g.ler(); let de = if de.is_finite() { de } else { para };
        self.g.por(para);
        if !toca || (de == 0. && para == 0.) { return }
        if de == para { for (s, t) in soma.iter_mut().zip(tmp) { *s += *t * para } return }
        let (d, mut g) = ((para - de) / (tmp.len() / 2) as f32, de);
        for (s, t) in soma.chunks_exact_mut(2).zip(tmp.chunks_exact(2)) { g += d; s[0] += t[0] * g; s[1] += t[1] * g }
    }
    pub fn empurrar(&self, lr: &[f32]) {
        let mut f = tranca(&self.i);
        let cap = f.buf.len();
        for q in lr.chunks_exact(2) {
            if f.n == cap { f.descartar(1) }              // full: the oldest leaves, the delay never grows
            let p = (f.ini + f.n) % cap;
            f.buf[p] = [q[0], q[1]]; f.n += 1;
        }
    }
    /// Fills `para`; false = nothing to play yet.
    pub fn ler(&self, para: &mut [f32]) -> bool {
        let q = para.len() / 2;
        let f = &mut *tranca(&self.i);
        f.lidos += 1;
        let mut entrar = false;
        if f.preparando {
            // the first ~3 s of a stream come in jerks: 15 ms more in reserve, spent slowly by the clock correction
            if f.n < f.alvo + if f.lidos < 300 { 15 * MS } else { 0 } { return false }
            f.preparando = false; entrar = f.lidos > 1; f.src.clear(); f.src.push([0.; 2]); f.frac = 0.;
        }
        if f.n > f.alvo + 120 * MS {                      // the output stopped and came back: the delay goes away at once
            f.descartar(f.n - f.alvo);
            let u = *f.src.last().unwrap(); f.src.clear(); f.src.push(u); f.frac = 0.;
        }
        let erro = (f.n as f64 - f.alvo as f64) / f.alvo.max(1) as f64;
        f.r += (1. + (0.004 * erro).clamp(-0.005, 0.005) - f.r) * 0.02;
        let precisa = (f.frac + (q - 1) as f64 * f.r) as usize + 4;
        let falta = precisa.saturating_sub(f.src.len());
        if f.n < falta {
            self.faltas.fetch_add(1, Relaxed);
            f.preparando = true;
            if f.lidos > 100 { f.alvo = (f.alvo + 5 * MS).min(60 * MS).max(f.alvo) }
            f.puxar(f.n);
            if let Some(u) = f.src.last().copied() { while f.src.len() < 97 { f.src.push(u) } }      // almost nothing left: the last sample fades instead of snapping to zero
            let k = (f.src.len() - 1).min(q);
            if k < 2 { return false }
            para.fill(0.);
            for (i, o) in para.chunks_exact_mut(2).take(k).enumerate() { let w = (std::f32::consts::FRAC_PI_2 * i as f32 / (k - 1) as f32).cos(); o[0] = f.src[i + 1][0] * w; o[1] = f.src[i + 1][1] * w }
            return true;
        }
        f.puxar(falta);
        for (i, o) in para.chunks_exact_mut(2).enumerate() {
            let s = f.frac + 1. + i as f64 * f.r;
            let ii = s as usize;
            let t = (s - ii as f64) as f32;
            for c in 0..2 {
                let [p0, p1, p2, p3] = [f.src[ii - 1][c], f.src[ii][c], f.src[ii + 1][c], f.src[ii + 2][c]];
                o[c] = (((0.5 * (p3 - p0) + 1.5 * (p1 - p2)) * t + p0 - 2.5 * p1 + 2. * p2 - 0.5 * p3) * t + 0.5 * (p2 - p0)) * t + p1;
            }
        }
        let fim = f.frac + q as f64 * f.r;
        f.src.drain(..fim as usize);
        f.frac = fim.fract();
        if entrar { for (i, o) in para.chunks_exact_mut(2).take(96).enumerate() { let w = (std::f32::consts::FRAC_PI_2 * i as f32 / 95.).sin(); o[0] *= w; o[1] *= w } }
        true
    }
}

/// Shared-mode client at 48 kHz float with the device's own channel count.
fn cliente(id: &str, loopback: bool, ms: i64, s: &Sinal) -> Result<(IAudioClient, usize, u32)> {
    unsafe {
        let c: IAudioClient = abrir(id)?.Activate(CLSCTX_ALL, None)?;
        let p = c.GetMixFormat()?;
        let w = p.read_unaligned();
        let mascara = if w.wFormatTag == 0xFFFE { (p as *const WAVEFORMATEXTENSIBLE).read_unaligned().dwChannelMask } else if w.nChannels == 1 { 4 } else { 3 };
        CoTaskMemFree(Some(p as _));
        let (canais, taxa) = (w.nChannels, w.nSamplesPerSec);
        let mut fl = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        if loopback { fl |= AUDCLNT_STREAMFLAGS_LOOPBACK }
        if taxa != TAXA as u32 { fl |= AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY }
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, fl, ms * 10_000, 0, formato(canais, mascara, true, 32, TAXA as u32, 32).as_ptr() as _, None)?;
        c.SetEventHandle(s.0)?;
        Ok((c, canais as usize, taxa))
    }
}
/// Told once when the device stops by itself (unplugged...), from the audio thread: only queue work there.
pub type AoPerder = Box<dyn FnOnce(Error) + Send>;

/// A device FAH plays to: the sum of its readers.
pub struct Saida { pub nome: String, pub id: String, pub canais: usize, leitores: Arc<Mutex<Vec<Arc<Leitor>>>>, antes: Arc<Mutex<Vec<Arc<Leitor>>>>, pub pico: Arc<F32>, _fio: Fio }
impl Saida {
    pub fn abrir(p: &Ponta, perder: AoPerder) -> Result<Self> { Self::abrir_com(p, None, perder) }
    /// efeito = runs here over the sum of the readers of `antes`; the other readers join after it.
    pub fn abrir_com(p: &Ponta, mut efeito: Option<Efeito>, perder: AoPerder) -> Result<Self> {
        let leitores: Arc<Mutex<Vec<Arc<Leitor>>>> = Default::default();
        let antes: Arc<Mutex<Vec<Arc<Leitor>>>> = Default::default();
        let pico = Arc::new(F32::default());
        let (id, ls, an, pk) = (p.id.clone(), leitores.clone(), antes.clone(), pico.clone());
        let (_fio, canais) = Fio::novo("saida", move |s| {
            let (c, canais, _) = cliente(&id, false, 20, s)?;
            let (r, vol): (IAudioRenderClient, ISimpleAudioVolume) = unsafe { (c.GetService()?, c.GetService()?) };
            let tam = unsafe { c.GetBufferSize()? } as usize;
            let (mut soma, mut tmp, mut quietos) = (vec![0f32; tam * 2], vec![0f32; tam * 2], 0usize);
            unsafe { c.Start()? }
            let mut volta = move || -> Result<()> {
                unsafe {
                    let q = tam - (c.GetCurrentPadding()? as usize).min(tam);
                    if q == 0 { return Ok(()) }
                    let (soma, tmp) = (&mut soma[..q * 2], &mut tmp[..q * 2]);
                    soma.fill(0.);
                    let mut somar = |soma: &mut [f32], lst: Vec<Arc<Leitor>>| for l in &lst { l.somar(soma, tmp) };
                    if let Some(f) = &mut efeito {
                        let lst = tranca(&an).clone();
                        somar(soma, lst);
                        // rests after 6 s like Entrada, but only on real silence: a program at 1 % in the Mixer is still heard
                        if soma.iter().any(|v| v.abs() > 1e-7) { quietos = 0 } else { quietos += q }
                        if quietos > 6 * TAXA { soma.fill(0.) } else { for b in soma.chunks_mut(2048) { f(None, b) } }
                    }
                    let lst = tranca(&ls).clone();
                    somar(soma, lst);
                    sanear(soma);
                    pk.pico(soma.iter().fold(0., |a, v| a.max(v.abs())));
                    let b = std::slice::from_raw_parts_mut(r.GetBuffer(q as u32)? as *mut f32, q * canais);
                    match canais { 2 => b.copy_from_slice(soma), 1 => for (o, x) in b.iter_mut().zip(soma.chunks_exact(2)) { *o = 0.5 * (x[0] + x[1]) },
                        _ => { b.fill(0.); for (o, x) in b.chunks_exact_mut(canais).zip(soma.chunks_exact(2)) { o[..2].copy_from_slice(x) } } }
                    r.ReleaseBuffer(q as u32, 0)
                }
            };
            Ok((canais, move |vivo: &AtomicBool, s: &Sinal| {
                let mut visto: Option<Instant> = None;
                while vivo.load(Relaxed) {
                    // FAH only carries sound: its own line in the Windows mixer goes back to 100 % and not muted
                    if visto.is_none_or(|t| t.elapsed().as_millis() > 250) { visto = Some(Instant::now()); unsafe { if vol.GetMasterVolume().is_ok_and(|v| v < 0.999) { let _ = vol.SetMasterVolume(1., std::ptr::null()); } if vol.GetMute().is_ok_and(|m| m.as_bool()) { let _ = vol.SetMute(false, std::ptr::null()); } } }
                    if let Err(e) = volta() { if vivo.load(Relaxed) { perder(e) } return }
                    s.esperar(200);
                }
            }))
        })?;
        Ok(Self { nome: p.nome.clone(), id: p.id.clone(), canais, leitores, antes, pico, _fio })
    }
    /// Output with nothing plugged in, straight on the driver: 20 ms ahead of the card, silence right after it.
    pub fn abrir_placa(p: &Ponta, caminho: String, perder: AoPerder) -> Result<Self> {
        const FRENTE: usize = 20 * MS;
        let leitores: Arc<Mutex<Vec<Arc<Leitor>>>> = Default::default();
        let pico = Arc::new(F32::default());
        let (ls, pk) = (leitores.clone(), pico.clone());
        let (_fio, ()) = Fio::novo("placa", move |_| {
            let pino = Pino::abrir(&caminho)?;
            let relogio = Sinal(unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)? });
            pino.tocar()?;
            let (mut soma, mut tmp, mut escrito) = (vec![0f32; FRENTE * 2], vec![0f32; FRENTE * 2], (pino.lugar()? + FRENTE / 2) % pino.quadros);
            let mut volta = move || -> Result<()> {
                let lugar = pino.lugar()?;
                let mut falta = (escrito + pino.quadros - lugar) % pino.quadros;
                if falta > FRENTE + 4 * MS { escrito = (lugar + 4 * MS) % pino.quadros; falta = 4 * MS }        // late: the card went past
                let q = FRENTE.saturating_sub(falta);
                if q < 2 * MS { return Ok(()) }
                let (soma, tmp) = (&mut soma[..q * 2], &mut tmp[..q * 2]);
                soma.fill(0.);
                for l in &tranca(&ls).clone() { l.somar(soma, tmp) }
                sanear(soma);
                pk.pico(soma.iter().fold(0., |a, v| a.max(v.abs())));
                pino.escrever(escrito, soma);
                escrito = (escrito + q) % pino.quadros;
                pino.escrever(escrito, &[0.; FRENTE * 2]);
                Ok(())
            };
            Ok(((), move |vivo: &AtomicBool, _: &Sinal| while vivo.load(Relaxed) {
                if let Err(e) = volta() { return perder(e) }
                unsafe { if SetWaitableTimer(relogio.0, &-40_000, 0, None, None, false).is_err() { std::thread::sleep(std::time::Duration::from_millis(2)); continue } }      // 4 ms
                relogio.esperar(50);
            }))
        })?;
        Ok(Self { nome: p.nome.clone(), id: p.id.clone(), canais: 2, leitores, antes: Default::default(), pico, _fio })
    }
    /// Reader that goes through the effects of this output.
    pub fn antes(&self, alvo_ms: usize) -> Arc<Leitor> { let l = Leitor::novo(alvo_ms); tranca(&self.antes).push(l.clone()); l }
    pub fn leitor(&self, alvo_ms: usize) -> Arc<Leitor> { let l = Leitor::novo(alvo_ms); tranca(&self.leitores).push(l.clone()); l }
    pub fn remover(&self, l: &Arc<Leitor>) { for v in [&self.leitores, &self.antes] { tranca(v).retain(|x| !Arc::ptr_eq(x, l)) } }
}

/// Both sides of "Gravar e comparar", filled by the audio thread until full.
pub struct Gravacao { pub cru: Vec<f32>, pub fx: Vec<f32>, pub tam: usize }
/// Who receives the processed sound.
#[derive(Default)]
pub struct Escutas { leitores: Mutex<Vec<Arc<Leitor>>>, pub gravar: Mutex<Option<Gravacao>>, pub pico: F32 }
impl Escutas {
    pub fn por(&self, l: Arc<Leitor>) { tranca(&self.leitores).push(l) }
    pub fn tirar(&self, l: &Arc<Leitor>) { tranca(&self.leitores).retain(|x| !Arc::ptr_eq(x, l)) }
    pub fn faltas(&self) -> u64 { tranca(&self.leitores).iter().map(|l| l.faltas.load(Relaxed)).sum() }
    pub fn com(l: Arc<Leitor>) -> Arc<Self> { let e = Self::default(); e.por(l); Arc::new(e) }
}

/// Any channel count to stereo: L/R + 0.707 C + 0.5 LFE + 0.5 surrounds.
pub fn descer(src: &[f32], ch: usize, lr: &mut [f32]) {
    match ch {
        2 => lr.copy_from_slice(src),
        1 => for (o, x) in lr.chunks_exact_mut(2).zip(src) { o.fill(*x) },
        _ => for (o, x) in lr.chunks_exact_mut(2).zip(src.chunks_exact(ch)) {
            o.copy_from_slice(&x[..2]);
            if ch >= 6 { let c = 0.707 * x[2] + 0.5 * x[3]; for (i, o) in o.iter_mut().enumerate() { *o += c + 0.5 * x[4 + i..].iter().step_by(2).sum::<f32>() } }
        },
    }
}
/// Gets the 8 raw channels of a 7.1 cable (or None = stereo already in place) and leaves the result in the stereo block.
pub type Efeito = Box<dyn FnMut(Option<&[f32]>, &mut [f32]) + Send>;

pub struct Entrada { pub nome: String, pub id: String, pub canais: usize, pub taxa: u32, pub escutas: Arc<Escutas>, _fio: Fio }
impl Entrada {
    /// loopback = records what plays into the output `p`.
    pub fn abrir(p: &Ponta, loopback: bool, mut efeito: Option<Efeito>, escutas: Arc<Escutas>, perder: AoPerder) -> Result<Self> {
        const BLOCO: usize = 1024;
        let (id, es) = (p.id.clone(), escutas.clone());
        let (_fio, (canais, taxa)) = Fio::novo("entrada", move |s| {
            // 200 ms of room in Windows' own buffer: a hiccup here never loses sound (it still arrives every ~10 ms)
            let (c, canais, taxa) = cliente(&id, loopback, 200, s)?;
            let r: IAudioCaptureClient = unsafe { c.GetService()? };
            unsafe { c.Start()? }
            let (mut lr, zeros, mut quietos) = ([0f32; BLOCO * 2], vec![0f32; BLOCO * canais], 0usize);
            let (mut volume, mut oito) = (Desfaz::novo(if loopback { tela::GANHO.ler() } else { 1. }), Vec::new());
            let mut bloco = move |x: &[f32]| {
                let q = x.len() / canais;
                let lr = &mut lr[..q * 2];
                let sete = canais == 8 && efeito.is_some();
                if sete { oito.clear(); oito.extend_from_slice(x); sanear(&mut oito) } else { descer(x, canais, lr); sanear(lr) }
                // a monitor in place of a cable: its volume is undone (the sound on its way still carries the old one)
                if loopback { let k = tela::GANHO.ler(); if sete { volume.passar(&mut oito, 8, k, agora()) } else { volume.passar(lr, 2, k, agora()) } }
                if let Some(g) = &mut *tranca(&es.gravar) { let n = g.tam.saturating_sub(g.cru.len()).min(lr.len()); g.cru.extend_from_slice(&lr[..n]) }
                // 6 s under -120 dB (longer than any tail): the effects rest until the first sound; a program at 1 % is still heard
                if (if sete { &oito[..] } else { &*lr }).iter().any(|v| v.abs() > 1e-6) { quietos = 0 } else { quietos += q }
                if quietos > 6 * TAXA { lr.fill(0.) } else if let Some(f) = &mut efeito { f(sete.then_some(&oito[..]), lr) }
                es.pico.pico(lr.iter().fold(0., |a, v| a.max(v.abs())));
                if let Some(g) = &mut *tranca(&es.gravar) { let n = g.tam.saturating_sub(g.fx.len()).min(lr.len()); g.fx.extend_from_slice(&lr[..n]) }
                for l in tranca(&es.leitores).iter() { l.empurrar(lr) }
            };
            let mut volta = move || -> Result<()> {
                let _vivo = &c;
                unsafe {
                    while r.GetNextPacketSize()? > 0 {
                        let (mut d, mut q, mut fl) = (std::ptr::null_mut(), 0, 0);
                        r.GetBuffer(&mut d, &mut q, &mut fl, None, None)?;
                        let mudo = fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                        let n = q as usize * canais;
                        if mudo { let mut n = n; while n > 0 { let k = n.min(zeros.len()); bloco(&zeros[..k]); n -= k } } else { for x in std::slice::from_raw_parts(d as *const f32, n).chunks(BLOCO * canais) { bloco(x) } }
                        r.ReleaseBuffer(q)?;
                    }
                }
                Ok(())
            };
            Ok(((canais, taxa), move |vivo: &AtomicBool, s: &Sinal| while vivo.load(Relaxed) { s.esperar(200); if vivo.load(Relaxed) && let Err(e) = volta() { return perder(e) } }))
        })?;
        Ok(Self { nome: p.nome.clone(), id: p.id.clone(), canais, taxa, escutas, _fio })
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn canais_viram_dois() {
        let mut o = [0f32; 2];
        descer(&[1., 0., 0., 0., 0., 0., 0., 0.5], 8, &mut o); assert_eq!(o, [1., 0.25]);
        descer(&[0., 0., 1., 1., 0.2, 0.4], 6, &mut o); assert!((o[0] - 1.307).abs() < 1e-5 && (o[1] - 1.407).abs() < 1e-5);
        descer(&[0.5], 1, &mut o); assert_eq!(o, [0.5, 0.5]);
    }
    /// Producer 0.2 % faster than the reader: no gap, no pile-up, the tone stays clean.
    #[test] fn segue_o_relogio_do_outro() {
        let l = Leitor::novo(30);
        let (mut fase, mut resto, mut saiu) = (0f64, 0f64, Vec::new());
        for _ in 0..3000 {
            resto += 480. * 1.002;
            let n = resto as usize; resto -= n as f64;
            let b: Vec<f32> = (0..n).flat_map(|_| { fase += 0.05; let v = (fase.sin() * 0.5) as f32; [v, v] }).collect();
            l.empurrar(&b);
            let mut o = vec![0f32; 960];
            if l.ler(&mut o) { saiu.extend(o.iter().step_by(2).copied()) }
        }
        assert_eq!(l.faltas.load(Relaxed), 0);
        let f = tranca(&l.i); assert!(f.n < 60 * MS && (f.r - 1.002).abs() < 3e-4, "fila {} r {}", f.n, f.r);
        let salto = saiu[4800..].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max); assert!(salto < 0.026, "{salto}");
    }
    /// Late, early and huge deliveries, gaps, and volume jumps: never a corner in the wave, never a crash.
    #[test] fn entrega_torta_nao_estala() {
        let l = Leitor::novo(30);
        let (mut r, mut fase, mut saiu, mut deve) = (4321u32, 0f64, Vec::new(), 0usize);
        let mut sorte = |n: usize| { r ^= r << 13; r ^= r >> 17; r ^= r << 5; r as usize % n };
        for i in 0..20000 {
            deve += 480;
            let n = match sorte(200) { 0..=30 => 0, 31..=60 => deve.min(200), 61 => { deve = 0; 0 } _ => deve };
            deve -= n;
            let b: Vec<f32> = (0..n).flat_map(|_| { fase += 0.02; let v = (fase.sin() * 0.5) as f32; [v, v] }).collect();
            l.empurrar(&b);
            if i % 97 == 0 { l.volume.por(sorte(101) as f32 / 100.) }
            if i % 211 == 0 { l.mudo.store(sorte(2) == 0, Relaxed) }
            let (mut o, mut t) = (vec![0f32; 960], vec![0f32; 960]);
            l.somar(&mut o, &mut t);
            saiu.extend(o.iter().step_by(2).copied());
        }
        let salto = saiu.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        println!("faltas {}, maior salto {salto}", l.faltas.load(Relaxed));
        assert!(saiu.iter().all(|v| v.is_finite() && v.abs() < 0.6) && l.faltas.load(Relaxed) > 0 && salto < 0.03, "{salto}");
    }
    #[test] fn falta_de_som_nao_estala() {
        let l = Leitor::novo(20);
        let mut o = [0.5f32; 960];
        assert!(!l.ler(&mut o));
        l.empurrar(&[0.5; 960 * 5]);
        let mut n = 0; while l.ler(&mut o) && l.faltas.load(Relaxed) == 0 { n += 1 }
        assert!(n >= 4 && o[958].abs() < 1e-3);
    }
}
