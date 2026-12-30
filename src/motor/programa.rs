//! Sound of one program (and its children) as a copy, straight from Windows (process loopback, Windows 10 2004+), pushed into a reader.
use super::{aparelhos::formato, fluxo::{Fio, Leitor, Sinal, TAXA}};
use crate::util::{F32, agora, db_f};
use std::{sync::{Arc, Condvar, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};
use windows::{
    Win32::{Foundation::{CloseHandle, E_FAIL}, Media::Audio::*, System::Diagnostics::ToolHelp::*},
    core::{Error, IUnknown, Interface, Ref, Result, implement},
};

/// Session volume held instead of mute/0 while a copy has its own volume (the copy multiplies back by 1/level).
pub const PISO: f32 = 1e-5;
/// (undo the program's own volume, volume of the copy), asked per packet.
pub type Ganho = Box<dyn Fn() -> (f32, f32) + Send>;
pub struct Copia { pub pico: Arc<F32>, _fio: Fio }

type Aviso = Arc<(Mutex<bool>, Condvar)>;
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Pronto(Aviso);
impl IActivateAudioInterfaceCompletionHandler_Impl for Pronto_Impl { fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> { *self.0.0.lock().unwrap() = true; self.0.1.notify_all(); Ok(()) } }

fn cliente(pid: u32) -> Result<IAudioClient> {
    #[repr(C)] struct Blob { vt: u16, r: [u16; 3], tam: u32, _p: u32, dados: *const AUDIOCLIENT_ACTIVATION_PARAMS }
    let ap = AUDIOCLIENT_ACTIVATION_PARAMS { ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 { ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } } };
    let pv = Blob { vt: 65, r: [0; 3], tam: size_of_val(&ap) as u32, _p: 0, dados: &ap };           // VT_BLOB
    let fim: Aviso = Default::default();
    let h: IActivateAudioInterfaceCompletionHandler = Pronto(fim.clone()).into();
    unsafe {
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&pv as *const Blob as _), &h)?;
        let (g, espera) = fim.1.wait_timeout_while(fim.0.lock().unwrap(), Duration::from_secs(3), |p| !*p).unwrap(); drop(g);
        if espera.timed_out() { return Err(Error::new(E_FAIL, "o Windows não respondeu")) }
        let (mut hr, mut o): (_, Option<IUnknown>) = (Default::default(), None);
        op.GetActivateResult(&mut hr, &mut o)?;
        hr.ok()?;
        o.ok_or_else(|| Error::from_hresult(E_FAIL))?.cast()
    }
}

impl Copia {
    /// nivelar = leveled to the loudness of the voice first (copies sent into the mic).
    pub fn abrir(pid: u32, para: Arc<Leitor>, ganho: Ganho, nivelar: bool) -> Result<Self> {
        let pico = Arc::new(F32::default());
        let pk = pico.clone();
        let (_fio, ()) = Fio::novo("programa", move |s| {
            let c = cliente(pid)?;
            let r: IAudioCaptureClient = unsafe {
                c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 2_000_000, 0, formato(2, 3, true, 32, TAXA as u32, 32).as_ptr() as _, None)?;
                c.SetEventHandle(s.0)?; let r = c.GetService()?; c.Start()?; r
            };
            let (mut buf, mut desfaz, mut nivel, mut v_at) = (Vec::new(), Desfaz::default(), nivelar.then(NivelPrograma::default), 1f32);
            let mut volta = move || -> Result<()> {
                let _vivo = &c;
                unsafe {
                    while r.GetNextPacketSize()? > 0 {
                        let (mut d, mut q, mut fl) = (std::ptr::null_mut(), 0, 0);
                        r.GetBuffer(&mut d, &mut q, &mut fl, None, None)?;
                        buf.clear();
                        if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 { buf.resize(q as usize * 2, 0.) } else { buf.extend_from_slice(std::slice::from_raw_parts(d as *const f32, q as usize * 2)) }
                        r.ReleaseBuffer(q)?;
                        let (e, v) = ganho();
                        desfaz.passar(&mut buf, e, agora());
                        match &mut nivel { Some(n) => n.processar(&mut buf, v), None => { let d = (v - v_at) / q.max(1) as f32; for x in buf.chunks_exact_mut(2) { v_at += d; x[0] *= v_at; x[1] *= v_at } v_at = v } }
                        for x in &mut buf { *x = x.clamp(-1., 1.); pk.pico(x.abs()) }
                        para.empurrar(&buf);
                    }
                }
                Ok(())
            };
            Ok(((), move |vivo: &AtomicBool, s: &Sinal| while vivo.load(Relaxed) { s.esperar(100); if volta().is_err() { std::thread::sleep(Duration::from_millis(50)) } }))
        })?;
        Ok(Self { pico, _fio })
    }
}

/// x E, ramped over the packet. A lower E at once; a higher one only after 120 ms: sound still on its way carries the old, louder volume.
struct Desfaz { e: f32, sobe: Option<u64> }
impl Default for Desfaz { fn default() -> Self { Self { e: 1., sobe: None } } }
impl Desfaz {
    fn passar(&mut self, b: &mut [f32], e: f32, t: u64) {
        let e = if e.is_finite() { e.clamp(0., 1. / PISO) } else { 1. };
        let mut alvo = self.e;
        if e <= self.e * 1.001 { alvo = e; self.sobe = None } else { match self.sobe { None => self.sobe = Some(t), Some(s) if t - s >= 120 => { alvo = e; self.sobe = None } _ => {} } }
        let (d, mut g) = ((alvo - self.e) / (b.len() / 2).max(1) as f32, self.e);
        for x in b.chunks_exact_mut(2) { g += d; x[0] *= g; x[1] *= g }
        self.e = alvo;
    }
}

/// Program as loud as a normal voice (-18, K-weighted loudness of BS.1770 with its relative gate), then a -1 dB limiter.
#[derive(Default)]
struct Sonoridade { k: [f64; 4], h: [f64; 4], hn: usize, r: std::collections::VecDeque<f64>, e: f64, n: usize, db: f32, bloco: f32 }
fn em_db(e: f64) -> f32 { (-0.691 + 10. * (e + 1e-12).log10()) as f32 }
impl Sonoridade {
    /// Some(level) at the end of each 100 ms.
    fn somar(&mut self, x: f64) -> Option<f32> {
        let k = &mut self.k;
        let y = 1.53512485958697 * x + k[0];
        k[0] = -2.69169618940638 * x + 1.69065929318241 * y + k[1];
        k[1] = 1.19839281085285 * x - 0.73248077421585 * y;
        let z = y + k[2];
        k[2] = -2. * y + 1.99004745483398 * z + k[3];
        k[3] = y - 0.99007225036621 * z;
        self.e += z * z; self.n += 1;
        if self.n < 4800 { return None }
        let e = self.e / 4800.; (self.e, self.n) = (0., 0);
        for v in &mut self.k { if v.abs() < 1e-25 { *v = 0. } }
        self.h.rotate_left(1); self.h[3] = e; self.hn = (self.hn + 1).min(4);
        Some(em_db(e))
    }
    /// Keeps the last 400 ms; the level is the mean of the blocks, again without those 10 dB under it.
    fn guardar(&mut self) {
        let b = self.h[4 - self.hn..].iter().sum::<f64>() / self.hn as f64;
        self.bloco = em_db(b);
        if self.r.len() == 80 { self.r.pop_front(); }
        self.r.push_back(b);
        let lim = self.r.iter().sum::<f64>() / self.r.len() as f64 * 0.1;
        let (s, n) = self.r.iter().filter(|v| **v >= lim).fold((0., 0), |(s, n), v| (s + v, n + 1));
        self.db = em_db(s / n as f64);
    }
}
const VOZ: f32 = -18.;
pub struct NivelPrograma { son: Sonoridade, ganho_db: f32, g: f32, gl: f32, janelas: u32, baixo: u32 }
impl Default for NivelPrograma { fn default() -> Self { Self { son: Default::default(), ganho_db: 0., g: 1., gl: 1., janelas: 0, baixo: 0 } } }
impl NivelPrograma {
    pub fn processar(&mut self, lr: &mut [f32], vol: f32) {
        let q = lr.len() / 2;
        if q == 0 { return }
        for x in lr.chunks_exact(2) {
            let Some(db) = self.son.somar(f64::from(0.5 * (x[0] + x[1]))) else { continue };
            if db < -60. { continue }                                       // silence: the gain stays
            self.son.guardar();
            if self.janelas >= 4 {
                let teto = VOZ + 2. - self.son.bloco;                        // got loud suddenly: down at once
                if self.ganho_db > teto { self.ganho_db = teto.max(-24.) }
                if self.son.bloco < self.son.db - 10. { self.baixo += 1; if self.baixo >= 15 { self.son.r.clear(); (self.janelas, self.baixo) = (0, 0) } } else { self.baixo = 0 }
            }
            if self.janelas < 4 { self.janelas += 1; if self.janelas == 4 { self.ganho_db = self.quer() } }
        }
        let s = q as f32 / TAXA as f32;
        if self.janelas >= 4 { self.ganho_db += (self.quer() - self.ganho_db).clamp(-12. * s, 6. * s) }
        let (g1, teto, solta) = (db_f(self.ganho_db) * vol, db_f(-1.), 1. - (-1f32 / (0.08 * TAXA as f32)).exp());
        let d = (g1 - self.g) / q as f32;
        for x in lr.chunks_exact_mut(2) {
            self.g += d;
            let (l, r) = (x[0] * self.g, x[1] * self.g);
            let a = l.abs().max(r.abs());
            let alvo = if a > teto { teto / a } else { 1. };
            if alvo < self.gl { self.gl = alvo } else { self.gl += (1. - self.gl) * solta }
            x[0] = l * self.gl; x[1] = r * self.gl;
        }
        self.g = g1;
    }
    fn quer(&self) -> f32 { (VOZ - self.son.db).clamp(-24., 40.) }
}

/// Running programs: (pid, parent pid, name without .exe).
pub fn processos() -> Vec<(u32, u32, String)> {
    let mut v = Vec::new();
    unsafe {
        let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(h, &mut e).is_ok();
        while ok {
            let n = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0)]);
            v.push((e.th32ProcessID, e.th32ParentProcessID, n.strip_suffix(".exe").or(n.strip_suffix(".EXE")).unwrap_or(&n).to_string()));
            ok = Process32NextW(h, &mut e).is_ok();
        }
        let _ = CloseHandle(h);
    }
    v
}
/// First processes of a program: capturing their tree takes every child (browser tabs, helpers) once.
pub fn raizes(ps: &[(u32, u32, String)], nome: &str) -> Vec<u32> {
    let e = |pid: u32| ps.iter().any(|p| p.0 == pid && p.2.eq_ignore_ascii_case(nome));
    ps.iter().filter(|p| p.2.eq_ignore_ascii_case(nome) && !e(p.1)).map(|p| p.0).collect()
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn programa_fica_no_volume_da_voz() {
        for nivel in [0.01f32, 0.5] {
            let mut n = NivelPrograma::default();
            let (mut e, mut c, mut pico) = (Sonoridade::default(), 0, 0f32);
            for b in 0..600 {
                let mut x: Vec<f32> = (0..480).flat_map(|i| { let v = nivel * ((b * 480 + i) as f32 * 1000. * std::f32::consts::TAU / 48000.).sin(); [v, v] }).collect();
                n.processar(&mut x, 1.);
                if b > 300 { for q in x.chunks_exact(2) { pico = pico.max(q[0].abs()); if e.somar(q[0].into()).is_some() { e.guardar(); c += 1 } } }
            }
            assert!(c > 20 && (e.db - VOZ).abs() < 0.5 && pico < 0.9, "{nivel}: {} {pico}", e.db);
        }
    }
    #[test] fn volume_que_sobe_espera() {
        let mut d = Desfaz::default();
        let mut b = [1f32; 20]; d.passar(&mut b, 4., 0); assert_eq!(b[19], 1.);
        let mut b = [1f32; 20]; d.passar(&mut b, 4., 130); assert!((b[19] - 4.).abs() < 1e-4);
        let mut b = [1f32; 20]; d.passar(&mut b, 2., 131); assert!((b[19] - 2.).abs() < 1e-4);
    }
    #[test] fn so_o_primeiro_processo_de_cada_programa() {
        let ps = [(10, 1, "chrome".to_string()), (11, 10, "Chrome".into()), (12, 11, "chrome".into()), (20, 1, "spotify".into())];
        assert_eq!(raizes(&ps, "chrome"), [10]);
    }
}
