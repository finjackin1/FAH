//! Sound of one program (and its children) as a copy, straight from Windows (process loopback, Windows 10 2004+), pushed into a reader.
use super::{aparelhos::formato, fluxo::{Fio, Leitor, Sinal, TAXA}};
use crate::util::{F32, agora, db_f, sanear};
use std::{collections::HashMap, sync::{Arc, Condvar, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};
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
    /// nivelar = leveled to the loudness of the voice first (copies sent into the mic). espreita = (ceiling, first sound):
    /// anything captured above the ceiling is dropped before the gain (sound without a cable: the program was not turned down yet). The flag = the
    /// program plays at full volume in a muted output: no ceiling and no gain.
    pub fn abrir(pid: u32, para: Arc<Leitor>, ganho: Ganho, nivelar: bool, mut espreita: Option<(f32, Option<Box<dyn FnOnce() + Send>>, Arc<AtomicBool>)>) -> Result<Self> {
        let pico = Arc::new(F32::default());
        let pk = pico.clone();
        let (_fio, ()) = Fio::novo("programa", move |s| {
            let c = cliente(pid)?;
            let r: IAudioCaptureClient = unsafe {
                c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 2_000_000, 0, formato(2, 3, true, 32, TAXA as u32, 32).as_ptr() as _, None)?;
                c.SetEventHandle(s.0)?; let r = c.GetService()?; c.Start()?; r
            };
            let (mut buf, mut desfaz, mut nivel, mut v_at) = (Vec::new(), Desfaz::default(), nivelar.then(NivelPrograma::default), 1f32);
            let (mut fecha, mut era) = (0, false);
            let mut volta = move || -> Result<()> {
                let _vivo = &c;
                unsafe {
                    while r.GetNextPacketSize()? > 0 {
                        let (mut d, mut q, mut fl) = (std::ptr::null_mut(), 0, 0);
                        r.GetBuffer(&mut d, &mut q, &mut fl, None, None)?;
                        buf.clear();
                        if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 { buf.resize(q as usize * 2, 0.) } else { buf.extend_from_slice(std::slice::from_raw_parts(d as *const f32, q as usize * 2)) }
                        r.ReleaseBuffer(q)?;
                        if let Some((teto, ouviu, inteiro)) = &mut espreita {
                            let i = inteiro.load(Relaxed);
                            if i && !era { (desfaz, fecha) = (Desfaz::default(), 0) }                    // never the old gain over the full sound
                            era = i;
                            let topo = buf.iter().fold(0f32, |a, x| a.max(x.abs()));
                            if topo > 0. && let Some(f) = ouviu.take() { f() }
                            if !i && topo > *teto { fecha = agora() + 150 }
                            if agora() < fecha { buf.fill(0.) }
                        }
                        let (e, v) = ganho();
                        sanear(&mut buf);
                        desfaz.passar(&mut buf, 2, e, agora());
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
pub struct Desfaz { e: f32, sobe: Option<u64> }
impl Default for Desfaz { fn default() -> Self { Self::novo(1.) } }
impl Desfaz {
    pub fn novo(e: f32) -> Self { Self { e, sobe: None } }
    /// ch = interleaved channels of `b`
    pub fn passar(&mut self, b: &mut [f32], ch: usize, e: f32, t: u64) {
        let e = if e.is_finite() { e.clamp(0., 1. / (PISO * super::direto::K)) } else { 1. };
        let mut alvo = self.e;
        if e <= self.e * 1.001 { alvo = e; self.sobe = None } else { match self.sobe { None => self.sobe = Some(t), Some(s) if t - s >= 120 => { alvo = e; self.sobe = None } _ => {} } }
        let (d, mut g) = ((alvo - self.e) / (b.len() / ch).max(1) as f32, self.e);
        if d != 0. { for x in b.chunks_exact_mut(ch) { g += d; for v in x { *v *= g } } } else if g != 1. { for v in b.iter_mut() { *v *= g } }
        self.e = alvo;
    }
}

#[cfg(test)]
mod testes_volume {
    use super::*;
    /// By hand, only pins (FAH_ACAO = prender) or unpins, and says where the program plays.
    #[test] fn so_prender() {
        let (Some(pid), Some(nome), Ok(acao)) = (std::env::var("FAH_PID").ok().and_then(|p| p.parse::<u32>().ok()), std::env::var("FAH_PARADA").ok(), std::env::var("FAH_ACAO")) else { return };
        use super::super::{aparelhos::*, direto::sessoes_de};
        com();
        if acao == "ouvir" {
            let c = Copia::abrir(pid, Leitor::novo(100), Box::new(|| (1., 1.)), false, None).unwrap();
            std::thread::sleep(Duration::from_millis(700)); c.pico.tomar(); std::thread::sleep(Duration::from_millis(500));
            println!("gravador ouve {:.5}", c.pico.tomar());
        }
        let pais: std::collections::HashMap<u32, u32> = processos().iter().map(|p| (p.0, p.1)).collect();
        for p in listar(true, LIGADO).unwrap() { for s in sessoes_de(&p.id) { if s.pid == pid || pais.get(&s.pid) == Some(&pid) {
            println!("{} toca em {} (ativa {})", s.pid, p.nome, s.ativa());
            if acao == "prender" { let alvo = listar(true, LIGADO).unwrap().into_iter().find(|p| p.nome.contains(&nome)).unwrap(); println!("{:?}", prender(s.pid, true, Some(&alvo.id))) }
            if acao == "soltar" { println!("{:?}", prender(s.pid, true, None)) }
            if acao == "fechar" {                                            // the handle keeps the process known to Windows after it ends
                use windows::Win32::System::Threading::*;
                let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, s.pid) }.unwrap();
                let _ = std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).output();
                println!("fechou {:?}", unsafe { WaitForSingleObject(h, 5000) });
                std::thread::sleep(Duration::from_millis(1500));
                println!("soltar depois de fechado Ok? {:?}", prender(s.pid, true, None));
                unsafe { CloseHandle(h).unwrap() }
            }
        } } }
    }
    /// By hand: FAH_PID = a browser playing a quiet tone, FAH_PARADA = part of the name of an idle output. What a recorder of that program alone gets,
    /// before, moved to the idle output (muted, volume 0) and back.
    #[test] fn gravador_de_um_programa() {
        let (Some(pid), Some(nome)) = (std::env::var("FAH_PID").ok().and_then(|p| p.parse::<u32>().ok()), std::env::var("FAH_PARADA").ok()) else { return };
        use super::super::{aparelhos::*, direto::sessoes_de};
        com();
        let parada = listar(true, LIGADO).unwrap().into_iter().find(|p| p.nome.contains(&nome)).unwrap();
        let real = padrao_papel(true, 0).unwrap();
        assert!(parada.id != real);
        let v: windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume = unsafe { abrir(&parada.id).unwrap().Activate(windows::Win32::System::Com::CLSCTX_ALL, None).unwrap() };
        let (era, mudo) = unsafe { (v.GetMasterVolumeLevelScalar().unwrap(), v.GetMute().unwrap()) };
        unsafe { v.SetMute(true, std::ptr::null()).unwrap() }
        let l = Leitor::novo(100);
        let c = Copia::abrir(pid, l.clone(), Box::new(|| (1., 1.)), false, None).unwrap();
        let ps = processos();
        let pais: std::collections::HashMap<u32, u32> = ps.iter().map(|p| (p.0, p.1)).collect();
        let meu = |mut p: u32| { for _ in 0..9 { if p == pid { return true } match pais.get(&p) { Some(x) => p = *x, None => return false } } false };
        let onde = |id: &str| sessoes_de(id).iter().filter(|s| meu(s.pid) && s.ativa()).map(|s| s.pid).collect::<Vec<_>>();
        let ver = |t: &str| { c.pico.tomar(); std::thread::sleep(Duration::from_millis(400)); println!("{t}: gravador {:.6}, na real {:?}, na parada {:?}", c.pico.tomar(), onde(&real), onde(&parada.id)) };
        std::thread::sleep(Duration::from_millis(600)); ver("como esta");
        let alvos: Vec<u32> = onde(&real);
        let t = std::time::Instant::now();
        for p in &alvos { println!("prender {p}: {:?}", prender(*p, true, Some(&parada.id))) }
        let mut fim = None; for _ in 0..200 { if !onde(&parada.id).is_empty() { fim = Some(t.elapsed()); break } std::thread::sleep(Duration::from_millis(10)) }
        println!("mudou em {fim:?}");
        for vol in [1f32, 0.02, 0.] { unsafe { v.SetMasterVolumeLevelScalar(vol, std::ptr::null()).unwrap(); v.SetMute(true, std::ptr::null()).unwrap() } ver(&format!("parada muda, volume {vol}")) }
        for p in &alvos { println!("soltar {p}: {:?}", prender(*p, true, None)) }
        std::thread::sleep(Duration::from_millis(800)); ver("de volta");
        unsafe { v.SetMasterVolumeLevelScalar(era, std::ptr::null()).unwrap(); v.SetMute(mudo.as_bool(), std::ptr::null()).unwrap() }
    }
    /// Volume of the program or device changes while old sound is on its way: never louder than it should be.
    #[test] fn volume_nunca_da_pancada() {
        for (antes, depois) in [(1f32, 0.02f32), (0.02, 1.), (0.5, 0.0001), (1., 0.05)] {
            let mut d = Desfaz::novo(1. / antes);
            for i in 0..100u64 {
                let som = if i < 14 { antes } else { depois };                 // 40 ms late
                let mut b = [som; 960];
                d.passar(&mut b, 2, 1. / if i < 10 { antes } else { depois }, i * 10);
                assert!(b.iter().all(|v| *v <= 1.001), "{antes} -> {depois}, {i}: {}", b[959]);
                if i > 40 { assert!((b[959] - 1.).abs() < 1e-3) }
            }
        }
    }
    /// By hand, with sound on: FAH_VIVO=1. A tone of this very program, held at K and under a 2 % volume, comes back clean.
    #[test] fn captura_no_volume_minimo() {
        if std::env::var_os("FAH_VIVO").is_none() { return }
        super::super::aparelhos::com(); let mut certo = true;
        for (vol, k) in [(1f32, 0.001f32), (1., super::super::direto::K), (0.02, super::super::direto::K)] {
            let id = super::super::aparelhos::padrao_papel(true, 0).unwrap();
            let c: IAudioClient = unsafe { super::super::aparelhos::abrir(&id).unwrap().Activate(windows::Win32::System::Com::CLSCTX_ALL, None).unwrap() };
            let (r, v, can): (IAudioRenderClient, ISimpleAudioVolume, IChannelAudioVolume) = unsafe {
                c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 5_000_000, 0, formato(2, 3, true, 32, TAXA as u32, 32).as_ptr() as _, Some(&windows::core::GUID::from_u128(0x71fa))).unwrap();              // own session: the capture is in the default one
                (c.GetService().unwrap(), c.GetService().unwrap(), c.GetService().unwrap()) };
            unsafe { v.SetMasterVolume(vol, std::ptr::null()).unwrap(); for i in 0..can.GetChannelCount().unwrap() { can.SetChannelVolume(i, k, std::ptr::null()).unwrap() } }
            let tam = unsafe { c.GetBufferSize().unwrap() };
            let mut n = 0usize;
            let mut enche = |q: u32| unsafe { let b = std::slice::from_raw_parts_mut(r.GetBuffer(q).unwrap() as *mut f32, q as usize * 2); for x in b.chunks_exact_mut(2) { n += 1; x.fill((std::f64::consts::TAU * n as f64 / 48.).sin() as f32 * 0.5) } r.ReleaseBuffer(q, 0).unwrap() };
            enche(tam); unsafe { c.Start().unwrap() }
            let l = Leitor::novo(100);
            let copia = Copia::abrir(std::process::id(), l.clone(), Box::new(move || (1. / k, 1.)), false, Some((4. * k, None, Default::default()))).unwrap();
            let mut y = Vec::new();
            for _ in 0..200 { std::thread::sleep(Duration::from_millis(10)); let q = tam - unsafe { c.GetCurrentPadding().unwrap() }; if q > 0 { enche(q) } let mut o = [0f32; 960]; if l.ler(&mut o) { y.extend(o.iter().step_by(2).map(|v| f64::from(*v))) } }
            unsafe { for i in 0..can.GetChannelCount().unwrap() { can.SetChannelVolume(i, 1., std::ptr::null()).unwrap() } v.SetMasterVolume(1., std::ptr::null()).unwrap(); c.Stop().unwrap() }
            drop(copia);
            // the clock correction moves the tone a little: noise = what is far from it (over 4 kHz: second difference of a smooth tone is tiny)
            let y = &y[y.len() / 2..y.len() - 960];
            let forca = |x: &[f64]| (x.iter().map(|v| v * v).sum::<f64>() / x.len() as f64).sqrt();
            let mut alto = y.to_vec(); for _ in 0..4 { alto = alto.windows(2).map(|w| (w[1] - w[0]) / 2.).collect() }
            println!("volume {vol}, K {k}: nivel {:.3e} (certo {:.3e}), chiado {:.1} dB abaixo", forca(y), 0.5 / 2f64.sqrt() * f64::from(vol), 20. * (forca(y) / forca(&alto)).log10());
            certo &= (forca(y) / (0.5 / 2f64.sqrt() * f64::from(vol)) - 1.).abs() < 0.02;
        }
        assert!(certo);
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

/// Running programs: (pid, parent pid, name without .exe). The full list costs a lot more than the numbers alone, and it is asked for all the time:
/// it is only read again when the numbers changed, or after 10 s (a number can be used again).
pub fn processos() -> Vec<(u32, u32, String)> {
    use std::{sync::Mutex, time::Instant};
    type Lista = (Vec<u32>, Instant, Vec<(u32, u32, String)>);
    static ULTIMA: Mutex<Option<Lista>> = Mutex::new(None);
    let (mut n, mut q) = (vec![0u32; 4096], 0u32);
    let ok = unsafe { windows::Win32::System::ProcessStatus::K32EnumProcesses(n.as_mut_ptr(), (n.len() * 4) as u32, &mut q) }.as_bool() && q as usize / 4 < n.len();
    if !ok { return todos() }
    n.truncate(q as usize / 4);
    let mut u = ULTIMA.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((a, t, v)) = &*u && *a == n && t.elapsed().as_secs() < 10 { return v.clone() }
    let v = todos();
    *u = Some((n, Instant::now(), v.clone()));
    v
}
fn todos() -> Vec<(u32, u32, String)> {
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
    separar(&mut v, linha);
    v
}

// ---- one browser opened with its own profile folder (a site turned into an app) is another program: "brave ~YouTubeMusic"
const NAVEGADORES: [&str; 10] = ["brave", "chrome", "msedge", "vivaldi", "opera", "chromium", "thorium", "firefox", "librewolf", "zen"];
const MARCA: &str = " ~";
pub fn navegador(x: &str) -> bool { NAVEGADORES.iter().any(|n| n.eq_ignore_ascii_case(x)) }
/// " ~YouTubeMusic" at the end of the name; empty = the program itself.
pub fn sufixo(x: &str) -> &str { &x[base(x).len()..] }
/// Name of the exe alone.
pub fn base(x: &str) -> &str { x.split_once(MARCA).map_or(x, |p| p.0) }
/// "YouTubeMusic" -> "YouTube Music"; None = the program itself.
pub fn apelido(x: &str) -> Option<String> {
    let p = x.split_once(MARCA)?.1;
    let (mut s, mut antes) = (String::new(), ' ');
    for c in p.chars() { if c.is_uppercase() && antes.is_lowercase() { s.push(' ') } s.push(if c == '_' { ' ' } else { c }); antes = c }
    Some(s.replace("You Tube", "YouTube"))
}
/// For messages.
pub fn bonito(x: &str) -> String { apelido(x).unwrap_or_else(|| x.into()) }
/// Name FAH gives a process whose exe is `x`.
pub fn nome_de(pid: u32, x: &str) -> String { if !navegador(x) { return x.into() } processos().into_iter().find(|p| p.0 == pid).map_or_else(|| x.into(), |p| p.2) }
/// Command line -> None = helper process, Some(folder) = main one; the folder is empty when it is the usual one.
pub fn perfil(l: &str) -> Option<String> {
    if l.contains("--type=") || l.contains("-contentproc") { return None }
    let Some((i, n)) = ["--user-data-dir=", "-profile "].iter().find_map(|k| l.find(k).map(|i| (i, k.len()))) else { return Some(String::new()) };
    let r = l[i + n..].trim_start();
    let v = if let Some(r) = r.strip_prefix('"') { r.split('"').next() } else if l[..i].ends_with('"') { r.split('"').next() } else { r.split_whitespace().next() }.unwrap_or("");
    let p = v.trim_end_matches(['\\', '/', '"']).rsplit(['\\', '/']).next().unwrap_or("").trim();
    Some(if p.eq_ignore_ascii_case("user data") { String::new() } else { p.into() })
}
fn separar(v: &mut [(u32, u32, String)], linha: impl Fn(u32) -> String) {
    static LIDAS: Mutex<Option<HashMap<(u32, u32), Option<String>>>> = Mutex::new(None);
    let mut lidas = LIDAS.lock().unwrap_or_else(|e| e.into_inner());
    let antes = lidas.take().unwrap_or_default();
    let m: HashMap<u32, (u32, String, Option<String>)> = v.iter().filter(|p| navegador(&p.2)).map(|p| (p.0, (p.1, p.2.to_lowercase(), antes.get(&(p.0, p.1)).cloned().unwrap_or_else(|| perfil(&linha(p.0)))))).collect();
    *lidas = Some(m.iter().map(|(pid, p)| ((*pid, p.0), p.2.clone())).collect());
    for p in v.iter_mut().filter(|p| m.contains_key(&p.0)) {
        let (mut a, x) = (p.0, p.2.to_lowercase());
        for _ in 0..32 { match m.get(&a).filter(|q| q.1 == x) { Some((_, _, Some(d))) => { if !d.is_empty() { p.2 += MARCA; p.2 += d } break } Some(q) if q.0 != a => a = q.0, _ => break } }
    }
}
/// Command line of a process, as Windows keeps it.
fn linha(pid: u32) -> String {
    #[link(name = "ntdll")] unsafe extern "system" { fn NtQueryInformationProcess(h: windows::Win32::Foundation::HANDLE, c: i32, p: *mut u8, n: u32, r: *mut u32) -> i32; }
    use windows::Win32::System::Threading::*;
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        // UNICODE_STRING, then the text it points to; u64 keeps it aligned
        let (mut b, mut n) = (vec![0u64; 1024], 0);
        let mut r = NtQueryInformationProcess(h, 60, b.as_mut_ptr().cast(), 8192, &mut n);
        if r < 0 && n > 8192 && n < 200_000 { b = vec![0u64; n as usize / 8 + 1]; r = NtQueryInformationProcess(h, 60, b.as_mut_ptr().cast(), (b.len() * 8) as u32, &mut n) }
        let _ = CloseHandle(h);
        if r < 0 { return String::new() }
        let (tam, p) = ((b[0] & 0xffff) as usize / 2, b[1] as *const u16);
        if p.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, tam)) }
    }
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
        let mut b = [1f32; 20]; d.passar(&mut b, 2, 4., 0); assert_eq!(b[19], 1.);
        let mut b = [1f32; 20]; d.passar(&mut b, 2, 4., 130); assert!((b[19] - 4.).abs() < 1e-4);
        let mut b = [1f32; 20]; d.passar(&mut b, 2, 2., 131); assert!((b[19] - 2.).abs() < 1e-4);
    }
    #[test] fn navegador_com_perfil_e_outro_programa() {
        let d = |l: &str| perfil(l);
        assert_eq!([d(r#""C:\b.exe" --a --user-data-dir="C:\x y\YouTubeMusic" --app=https://a"#), d(r#"b.exe "--user-data-dir=C:\x y\Outro\""#), d(r"b.exe --user-data-dir=C:\x\User Data --x"), d("b.exe"), d(r"b.exe --type=utility --user-data-dir=C:\x")],
            [Some("YouTubeMusic".into()), Some("Outro".into()), Some("User".into()), Some(String::new()), None]);
        let l = |pid: u32| match pid { 10 => "brave", 11 => "--type=gpu", 20 => r"brave --user-data-dir=C:\YouTubeMusic", 21 => "--type=utility", 30 => r"brave --user-data-dir=C:\Dentro", _ => "--user-data-dir=C:\\nada" }.to_string();
        // 30 was opened by the main one itself
        let mut v: Vec<_> = [(10, 1, "brave"), (11, 10, "brave"), (20, 9, "Brave"), (21, 20, "brave"), (30, 10, "brave"), (40, 1, "code")].map(|p| (p.0, p.1, p.2.to_string())).into();
        separar(&mut v, l);
        assert_eq!(v.iter().map(|p| p.2.as_str()).collect::<Vec<_>>(), ["brave", "brave", "Brave ~YouTubeMusic", "brave ~YouTubeMusic", "brave ~Dentro", "code"]);
        assert_eq!((raizes(&v, "brave"), raizes(&v, "brave ~YouTubeMusic")), (vec![10], vec![20]));
        assert_eq!((base(&v[2].2), apelido(&v[2].2).as_deref(), apelido("brave"), bonito("code")), ("Brave", Some("YouTube Music"), None, "code".into()));
        assert!(linha(std::process::id()).to_lowercase().contains("fah"));
    }
    #[test] fn so_o_primeiro_processo_de_cada_programa() {
        let ps = [(10, 1, "chrome".to_string()), (11, 10, "Chrome".into()), (12, 11, "chrome".into()), (20, 1, "spotify".into())];
        assert_eq!(raizes(&ps, "chrome"), [10]);
    }
}
