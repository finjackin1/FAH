//! Mixer engine, on its own thread: real devices, programs making sound (the same sessions the Windows mixer shows), pins, meters.
//! Works only while the Mixer screen is open or a copy with its own volume needs its program held (PISO).
use super::{SITUACAO, aparelhos::*, copias, programa::PISO};
use crate::base::{self, log};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}, mpsc}, time::{Duration, Instant}};
use windows::{
    Win32::{
        Foundation::{CloseHandle, S_OK},
        Media::Audio::{Endpoints::{IAudioEndpointVolume, IAudioMeterInformation}, *},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{Com::{CLSCTX_ALL, CoTaskMemFree}, Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW}},
    },
    core::{HSTRING, Interface, PWSTR, Ref, Result, implement},
};

/// Program pinned to a device; saved under "mixfixos" with the same names the C# FAH uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fixo { #[serde(rename = "X")] pub x: String, #[serde(rename = "N")] pub n: String, #[serde(rename = "Lado")] pub lado: String, #[serde(rename = "Aparelho")] pub aparelho: String }
/// x = exe name; aberto = has a sound session now; exe = its file (icon).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Programa { pub x: String, pub n: String, pub vol: i32, pub mudo: bool, pub aberto: bool, pub exe: String }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Disp { pub id: String, pub nome: String, /** the part the user can change */ pub desc: String, pub formato: Option<Formato>, pub vol: i32, pub mudo: bool, pub padrao: bool, pub fixos: Vec<Programa> }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Lado { pub disps: Vec<Disp>, pub soltos: Vec<Programa>, /** turned off in Windows: (id, name) */ pub desligados: Vec<(String, String)> }
pub type Retrato = [Lado; 2];
#[derive(Clone, Default)]
pub struct Niveis { pub disp: HashMap<String, [f32; 2]>, pub prog: [HashMap<String, f32>; 2] }
/// (physical volume, physical mute, what the user set, mute the user set)
pub type Sessao = (f32, bool, f32, bool);

type Tarefa = Box<dyn FnOnce(&mut Mesa) + Send>;
/// What other threads see. `versao` moves when the snapshot changes.
pub struct Vista { tx: mpsc::Sender<Tarefa>, visivel: AtomicBool, pub versao: AtomicU64, pub retrato: Mutex<Arc<Retrato>>, pub niveis: Mutex<Niveis>, pub sessoes: Mutex<HashMap<String, Sessao>>, pub fixos: Mutex<Vec<Fixo>> }
pub static MESA: LazyLock<Vista> = LazyLock::new(|| {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new().name("mixer".into()).spawn(move || { com(); Mesa::default().laco(rx) });
    Vista { tx, visivel: false.into(), versao: 0.into(), retrato: Default::default(), niveis: Default::default(), sessoes: Default::default(), fixos: Mutex::new(serde_json::from_value(base::estado("mixfixos")).unwrap_or_default()) }
});
pub const LADOS: [&str; 2] = ["som", "mic"];

impl Vista {
    pub fn mostrar(&self, on: bool) { self.visivel.store(on, Relaxed); self.fazer(|m| m.ultimo = None) }
    pub fn fazer(&self, f: impl FnOnce(&mut Mesa) + Send + 'static) { let _ = self.tx.send(Box::new(f)); }
    /// Runs on the mixer thread and waits a little for the answer.
    pub fn perguntar<T: Send + 'static>(&self, f: impl FnOnce(&mut Mesa) -> T + Send + 'static) -> Option<T> { let (tx, rx) = mpsc::channel(); self.fazer(move |m| { let _ = tx.send(f(m)); }); rx.recv_timeout(Duration::from_millis(1500)).ok() }
    /// Closing: programs held at the floor get their real volume back (Windows remembers it per program).
    pub fn soltar_pisos(&self) { self.perguntar(|m| { for s in &m.sess { let _ = m.logico.get(&s.id).copied().map(|l| s.por(l)); } }); }
}

/// A device, a program or the default changed: the lists are read again in the next pass.
pub static MUDOU: AtomicBool = AtomicBool::new(false);
/// Without any change the lists are still read again this often.
const CONFERE: Duration = Duration::from_secs(5);
#[implement(IAudioSessionNotification)]
struct Nova;
impl IAudioSessionNotification_Impl for Nova_Impl { fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> { MUDOU.store(true, Relaxed); Ok(()) } }
/// Windows tells when a program opens sound on this device.
struct Escuta(IAudioSessionManager2, IAudioSessionNotification);
impl Escuta { fn nova(m: &IAudioSessionManager2) -> Result<Self> { let c = Nova.into(); unsafe { m.RegisterSessionNotification(&c)? } Ok(Self(m.clone(), c)) } }
impl Drop for Escuta { fn drop(&mut self) { unsafe { let _ = self.0.UnregisterSessionNotification(&self.1); } } }

struct Dev { p: Ponta, vol: IAudioEndpointVolume, med: IAudioMeterInformation, canais: usize, _nova: Option<Escuta> }
struct Ses { c: IAudioSessionControl2, v: ISimpleAudioVolume, med: IAudioMeterInformation, pid: u32, x: String, lado: usize, dev: String, id: String }
impl Ses {
    fn ativa(&self) -> bool {
        let e = unsafe { self.c.GetState() }.unwrap_or(AudioSessionStateExpired);
        if e == AudioSessionStateExpired { MUDOU.store(true, Relaxed) }
        e == AudioSessionStateActive
    }
    fn ler(&self) -> Result<(f32, bool)> { unsafe { Ok((self.v.GetMasterVolume()?, self.v.GetMute()?.as_bool())) } }
    fn por(&self, (q, m): (f32, bool)) -> Result<()> {
        let f = self.ler()?;
        unsafe { if (f.0 - q).abs() > 1e-7 { self.v.SetMasterVolume(q, std::ptr::null())? } if f.1 != m { self.v.SetMute(m, std::ptr::null())? } }
        Ok(())
    }
}
struct Prog { n: String, exe: String, desde: Instant, ouvido: Option<Instant>, visivel: bool, nivel: f32 }

#[derive(Default)]
pub struct Mesa {
    devs: Vec<Dev>, sess: Vec<Ses>, progs: [HashMap<String, Prog>; 2], logico: HashMap<String, (f32, bool)>, fmts: HashMap<String, (Instant, Option<Formato>)>,
    /// silent recordings that keep the meters of real mics alive
    vivos: HashMap<String, IAudioClient>, recusou: HashMap<String, Instant>,
    presos_pid: HashSet<u32>, desligados: [Vec<(String, String)>; 2], nomes: HashMap<u32, (String, String, String)>, volumes: Vec<(i32, bool)>, ultimo: Option<Retrato>, presos: bool, lida: Option<Instant>, passo: u32,
}

/// Held form of a volume: a program whose copy has its own volume never goes silent.
fn forma(l: (f32, bool), solto: bool) -> (f32, bool) { if solto { (if l.1 { PISO } else { l.0.max(PISO) }, false) } else { l } }
fn igual(a: (f32, bool), b: (f32, bool)) -> bool { a.1 == b.1 && (a.0 - b.0).abs() <= 0.002 }
fn pct(v: f32) -> i32 { (v * 100.).round() as i32 }

impl Mesa {
    fn laco(mut self, rx: mpsc::Receiver<Tarefa>) {
        let (mut volta, mut n) = (0u32, 0u32);
        loop {
            let vis = MESA.visivel.load(Relaxed);
            let copias = copias::proprias();
            let espera = if vis || copias { Duration::from_millis(100) } else if self.presos { Duration::from_secs(2) } else { Duration::from_secs(86400) };
            match rx.recv_timeout(espera) { Ok(f) => { f(&mut self); while let Ok(f) = rx.try_recv() { f(&mut self) } } Err(mpsc::RecvTimeoutError::Disconnected) => return, _ => {} }
            if vis {
                let ler = MUDOU.swap(false, Relaxed) || volta == 0 || self.lida.is_none_or(|t| t.elapsed() >= CONFERE);
                if ler { self.enumerar(); self.despertar() }
                // opening: what is playing now is there at once, in the first picture
                if volta == 0 { self.niveis(true) }
                if ler || volta % 10 == 0 { self.retratar() }
                volta += 1;
                self.niveis(false);
            } else {
                if volta > 0 { volta = 0; n = 0; let l = std::mem::take(&mut self.logico); self = Self { logico: l, progs: std::mem::take(&mut self.progs), presos: self.presos, presos_pid: std::mem::take(&mut self.presos_pid), ..Default::default() } }
                if copias || self.presos { if !copias || n % 20 == 0 { self.enumerar() } n += 1; self.pisos() }
            }
        }
    }

    pub fn enumerar(&mut self) {
        let (eu, visivel) = (std::process::id(), MESA.visivel.load(Relaxed));
        self.lida = Some(Instant::now());
        let Ok(en) = enumerador() else { return };
        let (mut devs, mut sess) = (Vec::new(), Vec::new());
        self.desligados = Default::default();
        for lado in 0..2 {
            for p in listar(lado == 0, LIGADO | DESLIGADO).unwrap_or_default() {
                if p.estado != LIGADO { if !p.cabo() { self.desligados[lado].push((p.id, p.nome)) } continue }
                let _ = (|| unsafe {
                    let d = en.GetDevice(&HSTRING::from(&p.id))?;
                    let m = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None);
                    let nova = m.as_ref().ok().filter(|_| visivel).and_then(|m| Escuta::nova(m).ok());
                    if let Ok(l) = m.and_then(|m| m.GetSessionEnumerator()) {
                        for i in 0..l.GetCount().unwrap_or(0) { if let Ok(Some(s)) = self.sessao(&l, i, lado, &p.id, eu) { sess.push(s) } }
                    }
                    let med: IAudioMeterInformation = d.Activate(CLSCTX_ALL, None)?;
                    devs.push(Dev { vol: d.Activate(CLSCTX_ALL, None)?, canais: med.GetMeteringChannelCount().unwrap_or(0) as usize, med, p, _nova: nova });
                    Result::Ok(())
                })();
            }
        }
        (self.devs, self.sess) = (devs, sess);
        self.logico.retain(|k, _| self.sess.iter().any(|s| s.id == *k));
        for l in 0..2 { self.progs[l].retain(|x, _| self.sess.iter().any(|s| s.lado == l && s.x == *x)) }
        self.nomes.retain(|pid, _| self.sess.iter().any(|s| s.pid == *pid));
        // Windows keeps pins, but a program opened before its pin does not have it: given once per process
        for f in MESA.fixos.lock().unwrap().iter() {
            let l = (f.lado == "mic") as usize;
            let Some(d) = self.devs.iter().find(|d| d.p.saida == (l == 0) && d.p.nome == f.aparelho) else { continue };
            for s in self.sess.iter().filter(|s| s.lado == l && s.x == f.x) { if self.presos_pid.insert(s.pid) { let _ = prender(s.pid, l == 0, Some(&d.p.id)); } }
        }
    }
    unsafe fn sessao(&mut self, l: &IAudioSessionEnumerator, i: i32, lado: usize, dev: &str, eu: u32) -> Result<Option<Ses>> {
        unsafe {
            let c: IAudioSessionControl2 = l.GetSession(i)?.cast()?;
            let pid = c.GetProcessId()?;
            if pid == 0 || pid == eu || c.IsSystemSoundsSession() == S_OK || c.GetState()? == AudioSessionStateExpired { return Ok(None) }
            let texto = |p: PWSTR| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s };
            let nome = c.GetDisplayName().map(texto).unwrap_or_default();
            let (x, n, exe) = self.nomes.entry(pid).or_insert_with(|| quem(pid, &nome)).clone();
            if x.is_empty() { return Ok(None) }
            self.progs[lado].entry(x.clone()).or_insert_with(|| Prog { n, exe, desde: Instant::now(), ouvido: None, visivel: false, nivel: 0. });
            Ok(Some(Ses { v: c.cast()?, med: c.cast()?, id: c.GetSessionInstanceIdentifier().map(texto).unwrap_or_default(), c, pid, x, lado, dev: dev.into() }))
        }
    }

    /// A mic's meter only moves while something records it.
    fn despertar(&mut self) {
        let fah = SITUACAO.lock().unwrap().mic.clone();
        let quer: Vec<String> = self.devs.iter().filter(|d| !d.p.saida && !d.p.cabo() && !fah.as_ref().is_some_and(|f| mesmo(&d.p.nome, f))).map(|d| d.p.id.clone()).collect();
        self.vivos.retain(|k, _| quer.contains(k));
        for id in quer {
            if self.vivos.contains_key(&id) || self.recusou.get(&id).is_some_and(|t| t.elapsed().as_secs() < 10) { continue }
            let r = (|| unsafe { let c: IAudioClient = abrir(&id)?.Activate(CLSCTX_ALL, None)?; let f = c.GetMixFormat()?; let r = c.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, f, None); CoTaskMemFree(Some(f as _)); r?; c.Start()?; Result::Ok(c) })();
            match r { Ok(c) => { self.vivos.insert(id, c); } Err(_) => { self.recusou.insert(id, Instant::now()); } }
        }
    }

    // ---- program volumes
    fn ler(&mut self, i: usize) -> Result<(f32, bool)> {
        let s = &self.sess[i];
        let f = s.ler()?;
        if let Some(l) = self.logico.get(&s.id) && (igual(f, forma(*l, true)) || igual(f, forma(*l, false))) { return Ok(*l) }
        self.logico.insert(s.id.clone(), f);                 // changed outside FAH
        Ok(f)
    }
    fn escrever(&mut self, i: usize, q: Option<f32>, m: Option<bool>) -> Result<()> {
        let l = self.ler(i)?;
        let l = (q.unwrap_or(l.0), m.unwrap_or(l.1));
        let s = &self.sess[i];
        self.logico.insert(s.id.clone(), l);
        s.por(forma(l, s.lado == 0 && copias::independente(&s.x)))
    }
    /// Holds or frees the sessions of programs with their own copies, and tells the copies what each session has now.
    fn pisos(&mut self) {
        self.presos = false;
        let mut v: HashMap<String, (bool, Sessao)> = HashMap::new();
        for i in 0..self.sess.len() {
            if self.sess[i].lado != 0 { continue }
            let Ok(l) = self.ler(i) else { continue };
            let s = &self.sess[i];
            let f = forma(l, copias::independente(&s.x));
            self.presos |= f != l;
            if !igual(s.ler().unwrap_or(f), f) || f.0 < 0.01 { let _ = s.por(f); }
            let (a, r) = (s.ativa(), s.ler().unwrap_or(f));
            let e = v.entry(s.x.to_lowercase()).or_insert((a, (r.0, r.1, l.0, l.1)));
            if a && !e.0 { *e = (a, (r.0, r.1, l.0, l.1)) }
        }
        *MESA.sessoes.lock().unwrap() = v.into_iter().map(|(k, v)| (k, v.1)).collect();
    }
    /// As the Windows mixer has it: the session playing now, else the one on the default device. None = program closed.
    fn volume_de(&mut self, lado: usize, x: &str) -> Option<(i32, bool)> {
        let pad = padrao(lado == 0).unwrap_or_default();
        let i = (0..self.sess.len()).filter(|&i| self.sess[i].lado == lado && self.sess[i].x == x).max_by_key(|&i| (self.sess[i].ativa(), self.sess[i].dev == pad))?;
        self.ler(i).ok().map(|(q, m)| (pct(q), m))
    }

    /// abrindo = the screen has just opened: a program with sound shows without the 0.3 s, one that was there and still has sound open stays.
    fn niveis(&mut self, abrindo: bool) {
        let agora = Instant::now();
        let mut n = Niveis::default();
        for p in self.progs.iter_mut().flat_map(|p| p.values_mut()) { p.nivel = 0. }
        let (mut calados, mut abertos) = (HashSet::new(), HashSet::new());
        for i in 0..self.sess.len() {
            // a muted program with sound open stays in the row, so it can be unmuted here
            if !self.sess[i].ativa() { continue }
            let v = unsafe { self.sess[i].med.GetPeakValue() }.unwrap_or(0.);
            { let k = (self.sess[i].lado, self.sess[i].x.clone()); if self.ler(i).is_ok_and(|l| l.1) { calados.insert(k.clone()); } if abrindo { abertos.insert(k); } }
            let s = &self.sess[i];
            if let Some(p) = self.progs[s.lado].get_mut(&s.x) { p.nivel = p.nivel.max(v) }
        }
        let mut mudou = false;
        for (l, ps) in self.progs.iter_mut().enumerate() { for (x, p) in ps {
            let quieto = p.ouvido.map_or(f32::MAX, |t| (agora - t).as_secs_f32());
            let antes = p.visivel;
            // shows after 0.3 s of sound, leaves after 8 s of silence
            if abrindo {
                p.visivel = p.nivel > 0.001 || abertos.contains(&(l, x.clone())) && (p.visivel || calados.contains(&(l, x.clone())));
                if p.visivel { p.ouvido = Some(agora) }
            }
            else if p.nivel > 0.001 { if quieto > 1. { p.desde = agora } p.ouvido = Some(agora); p.visivel |= (agora - p.desde).as_secs_f32() >= 0.3 }
            else if calados.contains(&(l, x.clone())) { p.ouvido = Some(agora); p.visivel = true }
            else if quieto > 8. { p.visivel = false }
            mudou |= antes != p.visivel;
            n.prog[l].insert(x.clone(), p.nivel);
        } }
        // the mic FAH records shows what the call hears: the playing side of its cable
        let s = SITUACAO.lock().unwrap().clone();
        for d in self.devs.iter().filter(|d| !d.p.cabo() || s.cabo_mic.as_ref() == Some(&d.p.id)) { n.disp.insert(d.p.id.clone(), picos(d)); }
        if let Some(v) = s.cabo_mic.as_ref().and_then(|c| n.disp.get(c)).map(|v| v[0].max(v[1])) {
            for d in self.devs.iter().filter(|d| !d.p.saida && !d.p.cabo() && s.mic.as_ref().is_some_and(|m| mesmo(&d.p.nome, m))) { n.disp.insert(d.p.id.clone(), [v, v]); }
        }
        *MESA.niveis.lock().unwrap() = n;
        // volumes changed elsewhere (Windows mixer, keys) show in 300 ms; every pass only while a copy needs its program held
        self.passo = self.passo.wrapping_add(1);
        if !abrindo && !mudou && !self.presos && self.passo % 3 != 0 && !copias::proprias() { return }
        self.pisos();
        let v: Vec<(i32, bool)> = self.devs.iter().map(|d| unsafe { (pct(d.vol.GetMasterVolumeLevelScalar().unwrap_or(1.)), d.vol.GetMute().is_ok_and(|m| m.as_bool())) }).chain(self.sess.iter().map(|s| s.ler().map(|(q, m)| (pct(q), m)).unwrap_or_default())).collect();
        if !abrindo && (mudou || v != self.volumes) { self.volumes = v; self.retratar() }
    }

    fn retratar(&mut self) {
        let s = SITUACAO.lock().unwrap().clone();
        let fixos = MESA.fixos.lock().unwrap().clone();
        let mut r = Retrato::default();
        for l in 0..2 {
            let exe = |m: &Self, x: &str| m.progs[l].get(x).map(|p| p.exe.clone()).unwrap_or_default();
            for i in 0..self.devs.len() {
                let d = &self.devs[i];
                if d.p.saida != (l == 0) || d.p.cabo() { continue }
                let (id, nome) = (d.p.id.clone(), d.p.nome.clone());
                let (vol, mudo) = unsafe { (pct(d.vol.GetMasterVolumeLevelScalar().unwrap_or(1.)), d.vol.GetMute().is_ok_and(|m| m.as_bool())) };
                let formato = match self.fmts.get(&id) { Some((t, f)) if t.elapsed().as_secs() < 5 => *f, _ => { let f = formato_atual(&id); self.fmts.insert(id.clone(), (Instant::now(), f)); f } };
                let meus = fixos.iter().filter(|f| f.lado == LADOS[l] && f.aparelho == nome).map(|f| { let v = self.volume_de(l, &f.x); Programa { x: f.x.clone(), n: f.n.clone(), vol: v.map_or(100, |v| v.0), mudo: v.is_some_and(|v| v.1), aberto: v.is_some(), exe: exe(self, &f.x) } }).collect();
                r[l].disps.push(Disp { desc: self.devs[i].p.desc().into(), padrao: em_uso(&self.devs[i].p, &s), id, nome, formato, vol, mudo, fixos: meus });
            }
            let mut nomes: Vec<String> = self.progs[l].iter().filter(|(x, p)| p.visivel && !fixos.iter().any(|f| f.x == **x && f.lado == LADOS[l])).map(|(x, _)| x.clone()).collect();
            nomes.sort();
            r[l].soltos = nomes.into_iter().map(|x| { let v = self.volume_de(l, &x).unwrap_or((100, false)); let p = &self.progs[l][&x]; Programa { n: p.n.clone(), exe: p.exe.clone(), vol: v.0, mudo: v.1, aberto: true, x } }).collect();
            r[l].desligados = self.desligados[l].clone();
        }
        if self.ultimo.as_ref() == Some(&r) { return }
        *MESA.retrato.lock().unwrap() = Arc::new(r.clone());
        self.ultimo = Some(r);
        MESA.versao.fetch_add(1, Relaxed);
    }

    // ---- commands
    fn achar(&self, id: &str) -> Option<&Dev> { self.devs.iter().find(|d| d.p.id == id) }
    pub fn volume(&mut self, id: &str, vol: i32) {
        if let Some(d) = self.achar(id) { unsafe { let _ = d.vol.SetMasterVolumeLevelScalar(vol.clamp(0, 100) as f32 / 100., std::ptr::null()); } }
    }
    pub fn mudo(&mut self, id: &str, m: bool) { if let Some(d) = self.achar(id) { unsafe { let _ = d.vol.SetMute(m, std::ptr::null()); } } self.retratar() }
    pub fn volume_programa(&mut self, lado: usize, x: &str, vol: Option<i32>, m: Option<bool>) {
        for i in 0..self.sess.len() { if self.sess[i].lado == lado && self.sess[i].x == x { let _ = self.escrever(i, vol.map(|v| v.clamp(0, 100) as f32 / 100.), m); } }
        self.pisos();
        if m.is_some() { self.retratar() }
    }
    /// Pins a program to a device, or back to the default (None). Open programs switch now.
    pub fn fixar(&mut self, lado: usize, x: &str, n: &str, id: Option<&str>) {
        let d = id.and_then(|id| self.achar(id)).map(|d| (d.p.id.clone(), d.p.nome.clone()));
        let fixos = { let mut f = MESA.fixos.lock().unwrap(); f.retain(|f| f.x != x || f.lado != LADOS[lado]); if let Some(d) = &d { f.push(Fixo { x: x.into(), n: n.into(), lado: LADOS[lado].into(), aparelho: d.1.clone() }) } f.clone() };
        base::salvar("mixfixos", serde_json::to_value(&fixos).unwrap_or_default());
        // browsers have helper processes Windows refuses; one that accepts is enough
        let pids: Vec<u32> = super::programa::processos().into_iter().filter(|p| p.2.eq_ignore_ascii_case(x)).map(|p| p.0).collect();
        let r: Vec<_> = pids.iter().map(|pid| { self.presos_pid.insert(*pid); prender(*pid, lado == 0, d.as_ref().map(|d| d.0.as_str())) }).collect();
        if !r.is_empty() && let Some(Err(e)) = r.iter().all(Result::is_err).then(|| &r[0]) { log(format!("fixar {x}: nenhum processo aceitou ({e})")) }
        if d.is_none() && let Some(p) = self.progs[lado].get_mut(x) { p.visivel = true; p.ouvido = Some(Instant::now()) }
        self.retratar();
    }
    /// Like "Disable / Enable" in the Sound panel. The device in use never goes off. Err = sentence for the screen.
    pub fn desativar(&mut self, id: &str, desativar: bool) -> std::result::Result<(), &'static str> {
        if desativar && self.achar(id).is_some_and(|d| d.p.cabo() || em_uso(&d.p, &SITUACAO.lock().unwrap())) { return Err("Este aparelho está em uso: escolha outro como padrão antes de desativar.") }
        visivel(id, !desativar).map_err(|e| { log(format!("mixer: desativar={desativar}: {e}")); if desativar { "O Windows não deixou desativar este aparelho." } else { "O Windows não deixou ativar este aparelho." } })?;
        self.formato_mudou(id);
        std::thread::spawn(|| { std::thread::sleep(Duration::from_millis(700)); MESA.fazer(|m| { m.enumerar(); m.retratar() }) });
        Ok(())
    }
    pub fn formato_mudou(&mut self, id: &str) { self.fmts.remove(id); self.recusou.remove(id); self.vivos.remove(id); self.enumerar(); self.retratar() }
    pub fn nome_mudou(&mut self) { if MESA.visivel.load(Relaxed) { self.enumerar(); self.retratar() } }
    /// Wheel over the taskbar icon of a program (`x` in lower case): its name, new volume. None = it has no sound now.
    pub fn roda(&mut self, x: &str, d: i32) -> Option<(String, i32)> {
        let achar = |m: &mut Self| { let x = m.sess.iter().find(|s| s.lado == 0 && s.x.eq_ignore_ascii_case(x))?.x.clone(); m.volume_de(0, &x).map(|v| (x, v)) };
        let (x, (v, mudo)) = achar(self).or_else(|| { self.enumerar(); achar(self) })?;
        let n = (v + d).clamp(0, 100);
        self.volume_programa(0, &x, Some(n), (mudo && d > 0).then_some(false));
        if MESA.visivel.load(Relaxed) { self.retratar() }
        Some((self.progs[0].get(&x).map_or(x, |p| p.n.clone()), if mudo && d < 0 { 0 } else { n }))
    }
    /// Sound programs the Mixer shows (screen closed: the ones playing now), for the taskbar wheel.
    pub fn mostrados(&mut self) -> HashSet<String> {
        let vis = MESA.visivel.load(Relaxed);
        if !vis { self.enumerar() }
        let fixos = MESA.fixos.lock().unwrap();
        self.sess.iter().filter(|s| s.lado == 0 && (fixos.iter().any(|f| f.lado == "som" && f.x == s.x) || if vis { self.progs[0].get(&s.x).is_some_and(|p| p.visivel) } else { s.ativa() })).map(|s| s.x.to_lowercase()).collect()
    }
}

fn em_uso(p: &Ponta, s: &super::Situacao) -> bool { match if p.saida { &s.saida } else { &s.mic } { Some(n) => mesmo(&p.nome, n), None => p.padrao } }
fn picos(d: &Dev) -> [f32; 2] {
    unsafe {
        let mut v = vec![0f32; d.canais];
        if d.canais == 0 || d.med.GetChannelsPeakValues(&mut v).is_err() { return [0.; 2] }
        [v[0], *v.get(1).unwrap_or(&v[0])]
    }
}

/// File of a process (works on elevated ones too).
pub fn arquivo_de(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        if ok { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() }
    }
}
/// Name people know: the file description, else the product name.
pub fn nome_do_exe(exe: &str) -> Option<String> {
    unsafe {
        let f = HSTRING::from(exe);
        let t = GetFileVersionInfoSizeW(&f, None);
        if t == 0 { return None }
        let mut b = vec![0u8; t as usize];
        GetFileVersionInfoW(&f, None, t, b.as_mut_ptr() as _).ok()?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        let mut ler = |q: &HSTRING| -> Option<Vec<u16>> { VerQueryValueW(b.as_ptr() as _, q, &mut p, &mut n).as_bool().then(|| std::slice::from_raw_parts(p as *const u16, n as usize).to_vec()) };
        let l = ler(&HSTRING::from(r"\VarFileInfo\Translation"))?;
        let (a, c) = (*l.first()?, *l.get(1)?);
        ["FileDescription", "ProductName"].iter().find_map(|k| { let v = String::from_utf16_lossy(&ler(&HSTRING::from(format!(r"\StringFileInfo\{a:04x}{c:04x}\{k}")))?).trim_end_matches('\0').trim().to_string(); (!v.is_empty()).then_some(v) })
    }
}
fn quem(pid: u32, exibido: &str) -> (String, String, String) {
    let exe = arquivo_de(pid);
    let x = std::path::Path::new(&exe).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let n = Some(exibido.trim()).filter(|n| !n.is_empty() && !n.starts_with('@')).map(str::to_string).or_else(|| nome_do_exe(&exe)).unwrap_or_else(|| { let mut c = x.chars(); c.next().map_or(String::new(), |p| p.to_uppercase().chain(c).collect()) });
    (x, n, exe)
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn piso_da_copia() {
        assert_eq!(forma((0.5, true), true), (PISO, false));
        assert_eq!(forma((0., false), true), (PISO, false));
        assert_eq!(forma((0.5, true), false), (0.5, true));
        assert!(igual((0.5, false), (0.501, false)) && !igual((0.5, false), (0.5, true)));
    }
    /// Reads this PC (volumes, programs), changes nothing.
    #[test] fn mostra_este_pc() {
        com();
        let mut m = Mesa::default();
        m.enumerar(); m.retratar(); m.niveis(false);
        let r = MESA.retrato.lock().unwrap().clone();
        for l in r.iter() { for d in &l.disps { println!("{} {}% padrao {} {:?}", d.nome, d.vol, d.padrao, d.formato) } println!("desligados {}", l.desligados.len()) }
        for s in &m.sess { println!("{} {:?} {}", s.x, s.ler().unwrap(), m.progs[s.lado][&s.x].n) }
        assert!(!r[0].disps.is_empty() && r[0].disps.iter().all(|d| !d.nome.contains("Virtual")));
    }
}
