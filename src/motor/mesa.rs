//! Mixer engine, on its own thread: real devices, programs making sound (the same sessions the Windows mixer shows), pins, meters.
//! Works only while the Mixer screen is open or a copy with its own volume needs its program held (PISO); for the taskbar wheel it is only woken when a program opens sound.
use super::{SITUACAO, aparelhos::*, copias, programa::{self, PISO}};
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
/// Saved volumes of browsers opened apart: {name: %}
const SEPARADOS: &str = "volsep";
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
/// The taskbar wheel is on: who opens sound is noted even with the Mixer closed.
pub static RODA: AtomicBool = AtomicBool::new(false);
/// Without any change the lists are still read again this often.
const CONFERE: Duration = Duration::from_secs(5);
#[implement(IAudioSessionNotification)]
struct Nova;
impl IAudioSessionNotification_Impl for Nova_Impl { fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> { MUDOU.store(true, Relaxed); MESA.fazer(|_| {}); Ok(()) } }
/// Windows tells when a program opens sound on this device.
struct Escuta(IAudioSessionManager2, IAudioSessionNotification);
impl Escuta { fn nova(m: &IAudioSessionManager2) -> Result<Self> { let c = Nova.into(); unsafe { m.RegisterSessionNotification(&c)? } Ok(Self(m.clone(), c)) } }
impl Drop for Escuta { fn drop(&mut self) { unsafe { let _ = self.0.UnregisterSessionNotification(&self.1); } } }

struct Dev { p: Ponta, vol: IAudioEndpointVolume, med: IAudioMeterInformation, canais: usize, _nova: Option<Escuta> }
struct Ses { c: IAudioSessionControl2, v: ISimpleAudioVolume, med: IAudioMeterInformation, pid: u32, /** see `raiz` */ raiz: u32, x: String, lado: usize, dev: String, id: String }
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
    /// volumes for open programs without sound now, by `raiz` (name, %): given when their sound starts
    espera: HashMap<u32, (String, i32)>,
    /// programs that opened sound, by `raiz` (name in lower case), even if they closed it since, as games do out of focus
    tocaram: HashMap<u32, String>,
    presos_pid: HashSet<u32>, desligados: [Vec<(String, String)>; 2], nomes: HashMap<u32, (String, String, String)>, volumes: Vec<(i32, bool)>, ultimo: Option<Retrato>, presos: bool, lida: Option<Instant>, passo: u32,
}

/// Held form of a volume: a program whose copy has its own volume never goes silent.
fn forma(l: (f32, bool), solto: bool) -> (f32, bool) { if solto { (if l.1 { PISO } else { l.0.max(PISO) }, false) } else { l } }
fn igual(a: (f32, bool), b: (f32, bool)) -> bool { a.1 == b.1 && (a.0 - b.0).abs() <= 0.002 }
/// First process of a program: up from `pid` while the parent is the same exe. Two Braves opened apart are two programs, each with its helpers.
pub fn raiz(p: &[(u32, u32, String)], pid: u32) -> u32 {
    let de = |pid: u32| p.iter().find(|q| q.0 == pid);
    let mut a = pid;
    for _ in 0..32 { match de(a).and_then(|q| de(q.1).filter(|pai| pai.0 != a && pai.2.eq_ignore_ascii_case(&q.2))) { Some(pai) => a = pai.0, None => break } }
    a
}
/// Same exe. Windows pins by exe (measured: the next sound of both goes along), so browsers opened apart are pinned together.
fn mesmo_exe(a: &str, b: &str) -> bool { programa::base(a).eq_ignore_ascii_case(programa::base(b)) }
fn pct(v: f32) -> i32 { (v * 100.).round() as i32 }

impl Mesa {
    fn laco(mut self, rx: mpsc::Receiver<Tarefa>) {
        let (mut volta, mut n) = (0u32, 0u32);
        loop {
            let vis = MESA.visivel.load(Relaxed);
            let copias = copias::proprias();
            let espera = if vis || copias { Duration::from_millis(100) } else if self.presos { Duration::from_secs(2) } else if !self.espera.is_empty() { CONFERE } else { Duration::from_secs(86400) };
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
                if volta > 0 { volta = 0; n = 0; let l = std::mem::take(&mut self.logico); self = Self { logico: l, espera: std::mem::take(&mut self.espera), tocaram: std::mem::take(&mut self.tocaram), progs: std::mem::take(&mut self.progs), presos: self.presos, presos_pid: std::mem::take(&mut self.presos_pid), ..Default::default() } }
                if copias || self.presos { if !copias || n % 20 == 0 { self.enumerar() } n += 1; self.pisos() }
                // Windows wakes this thread when a program opens sound; the rest of the time only new devices are looked for
                let (roda, espera) = (RODA.load(Relaxed), !self.espera.is_empty());
                if (roda || espera) && (MUDOU.swap(false, Relaxed) || self.lida.is_none_or(|t| !roda && t.elapsed() >= CONFERE)) {
                    let p = super::programa::processos();
                    self.espera.retain(|r, (x, _)| p.iter().any(|p| p.0 == *r && p.2.eq_ignore_ascii_case(x)));
                    self.enumerar();
                }
            }
        }
    }

    pub fn enumerar(&mut self) {
        let (eu, visivel) = (std::process::id(), MESA.visivel.load(Relaxed) || RODA.load(Relaxed) || !self.espera.is_empty());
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
        let p = super::programa::processos();
        for s in &mut sess { s.raiz = raiz(&p, s.pid) }
        (self.devs, self.sess) = (devs, sess);
        // opened again: Windows gives it the volume of whichever window of that exe moved last
        let m = base::estado(SEPARADOS);
        if m.is_object() { for s in self.sess.iter().filter(|s| s.lado == 0 && !self.tocaram.contains_key(&s.raiz)) { if let Some(v) = m[s.x.to_lowercase()].as_i64() { self.espera.entry(s.raiz).or_insert((s.x.clone(), v.clamp(0, 100) as i32)); } } }
        self.tocaram.extend(self.sess.iter().filter(|s| s.lado == 0).map(|s| (s.raiz, s.x.to_lowercase())));
        self.logico.retain(|k, _| self.sess.iter().any(|s| s.id == *k));
        for l in 0..2 { self.progs[l].retain(|x, _| self.sess.iter().any(|s| s.lado == l && s.x == *x)) }
        self.nomes.retain(|pid, _| self.sess.iter().any(|s| s.pid == *pid));
        for i in 0..self.sess.len() {
            if self.sess[i].lado == 0 && let Some(&(_, v)) = self.espera.get(&self.sess[i].raiz) { let _ = self.escrever(i, Some(v as f32 / 100.), None); }
        }
        let sess = &self.sess;
        self.espera.retain(|r, _| !sess.iter().any(|s| s.lado == 0 && s.raiz == *r));
        // Windows keeps pins, but a program opened before its pin does not have it: given once per process
        let mut fixos = MESA.fixos.lock().unwrap();
        let faltam: Vec<Fixo> = self.sess.iter().filter(|s| !fixos.iter().any(|f| f.x == s.x && f.lado == LADOS[s.lado])).filter_map(|s| { let f = fixos.iter().find(|f| f.lado == LADOS[s.lado] && mesmo_exe(&f.x, &s.x))?; Some(Fixo { x: s.x.clone(), n: self.progs[s.lado].get(&s.x)?.n.clone(), ..f.clone() }) }).collect();
        for f in faltam { if !fixos.iter().any(|g| g.x == f.x && g.lado == f.lado) { fixos.push(f) } }
        for f in fixos.iter() {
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
            Ok(Some(Ses { v: c.cast()?, med: c.cast()?, id: c.GetSessionInstanceIdentifier().map(texto).unwrap_or_default(), c, pid, raiz: pid, x, lado, dev: dev.into() }))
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
        if lado == 0 && let Some(v) = vol { self.separar(x, v) }
        for i in 0..self.sess.len() { if self.sess[i].lado == lado && self.sess[i].x == x { let _ = self.escrever(i, vol.map(|v| v.clamp(0, 100) as f32 / 100.), m); } }
        if vol.is_some() && lado == 0 { self.espera.retain(|_, (e, _)| !e.eq_ignore_ascii_case(x)) }
        self.pisos();
        if m.is_some() { self.retratar() }
    }
    /// Pins a program to a device, or back to the default (None). Open programs switch now.
    pub fn fixar(&mut self, lado: usize, x: &str, n: &str, id: Option<&str>) {
        let d = id.and_then(|id| self.achar(id)).map(|d| (d.p.id.clone(), d.p.nome.clone()));
        let fixos = { let mut f = MESA.fixos.lock().unwrap(); f.retain(|f| !mesmo_exe(&f.x, x) || f.lado != LADOS[lado]); if let Some(d) = &d { let novo = |x: &str, n: &str| Fixo { x: x.into(), n: n.into(), lado: LADOS[lado].into(), aparelho: d.1.clone() }; f.push(novo(x, n)); f.extend(self.progs[lado].iter().filter(|(y, _)| *y != x && mesmo_exe(y, x)).map(|(y, p)| novo(y, &p.n))) } f.clone() };
        base::salvar("mixfixos", serde_json::to_value(&fixos).unwrap_or_default());
        // browsers have helper processes Windows refuses; one that accepts is enough
        let pids: Vec<u32> = super::programa::processos().into_iter().filter(|p| mesmo_exe(&p.2, x)).map(|p| p.0).collect();
        let r: Vec<_> = pids.iter().map(|pid| { self.presos_pid.insert(*pid); prender(*pid, lado == 0, d.as_ref().map(|d| d.0.as_str())) }).collect();
        if !r.is_empty() && let Some(Err(e)) = r.iter().all(Result::is_err).then(|| &r[0]) { log(format!("fixar {x}: nenhum processo aceitou ({e})")) }
        if d.is_none() { for (_, p) in self.progs[lado].iter_mut().filter(|(y, _)| mesmo_exe(y, x)) { p.visivel = true; p.ouvido = Some(Instant::now()) } }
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
    /// Windows keeps one volume per exe. With a browser opened apart, each one's own is kept here; before the first change, the others' as they are now.
    fn separar(&mut self, x: &str, v: i32) {
        let (x, b) = (x.to_lowercase(), programa::base(x).to_lowercase());
        if !programa::navegador(&b) { return }
        let mut familia: HashSet<String> = self.tocaram.values().filter(|t| programa::base(t) == b).cloned().collect();
        familia.extend([x.clone(), b.clone()]);
        let mut m = match base::estado(SEPARADOS) { serde_json::Value::Object(m) => m, _ => Default::default() };
        if familia.len() == 1 && m.is_empty() { return }
        for f in familia {
            if f == x || m.contains_key(&f) { continue }
            let i = self.sess.iter().position(|s| s.lado == 0 && s.x.to_lowercase() == f);
            let q = i.and_then(|i| self.ler(i).ok()).map(|l| pct(l.0)).or_else(|| guardado(&b)).unwrap_or(100);
            m.insert(f, q.into());
        }
        m.insert(x, v.clamp(0, 100).into());
        base::salvar(SEPARADOS, m);
    }
    /// Wheel over a taskbar icon: program `x`, only the ones in `raizes` (empty = all with that name), with sound open or not: name, new volume. None = not open.
    pub fn roda(&mut self, x: &str, raizes: &[u32], d: i32) -> Option<(String, i32)> {
        let achar = |m: &Self| -> Vec<usize> { (0..m.sess.len()).filter(|&i| { let s = &m.sess[i]; s.lado == 0 && s.x.eq_ignore_ascii_case(x) && (raizes.is_empty() || raizes.contains(&s.raiz)) }).collect() };
        let mut v = achar(self);
        if v.is_empty() && !self.espera.values().any(|e| e.0.eq_ignore_ascii_case(x)) { self.enumerar(); v = achar(self) }
        if v.is_empty() {
            let p = super::programa::processos();
            let mut r: Vec<u32> = p.iter().filter(|p| p.2.eq_ignore_ascii_case(x)).map(|q| raiz(&p, q.0)).filter(|r| raizes.is_empty() || raizes.contains(r)).collect();
            r.sort(); r.dedup();
            let n = (self.espera.get(r.first()?).map(|e| e.1).or_else(|| guardado(x)).unwrap_or(100) + d).clamp(0, 100);
            if d != 0 { self.separar(x, n); for r in &r { if self.espera.insert(*r, (x.into(), n)).is_none() { self.lida = None } } }       // read again now, listening for its sound
            return Some((quem(r[0], "").1, n))
        }
        let pad = padrao(true).unwrap_or_default();
        let i = *v.iter().max_by_key(|&&i| (self.sess[i].ativa(), self.sess[i].dev == pad))?;
        let (q, mudo) = self.ler(i).ok()?;
        let n = (pct(q) + d).clamp(0, 100);
        if d != 0 {
            // Windows keeps one volume per exe: the other window, silent now, would open its sound with the one of this window
            let outros: Vec<u32> = self.tocaram.iter().filter(|(r, t)| programa::base(t).eq_ignore_ascii_case(programa::base(x)) && !raizes.contains(r) && !self.espera.contains_key(r) && !self.sess.iter().any(|s| s.lado == 0 && s.raiz == **r)).map(|t| *t.0).collect();
            if !outros.is_empty() { let g = guardado(x).unwrap_or(100); let m = base::estado(SEPARADOS); for r in outros { let t = self.tocaram[&r].clone(); let g = m[&t].as_i64().map_or(g, |v| v as i32); self.espera.insert(r, (t, g)); } }
            self.separar(x, n);
            for i in v { let _ = self.escrever(i, Some(n as f32 / 100.), (mudo && d > 0).then_some(false)); }
            self.pisos();
            if MESA.visivel.load(Relaxed) { self.retratar() }
        }
        let x = &self.sess[i].x;
        Some((self.progs[0].get(x).map_or(x.clone(), |p| p.n.clone()), if mudo && d <= 0 { 0 } else { n }))
    }
    /// Programs for the taskbar wheel, by `raiz`: sound open (playing or paused), or that had it and are still running.
    pub fn com_som(&mut self) -> HashMap<u32, String> {
        if !MESA.visivel.load(Relaxed) { self.enumerar() }
        let p = super::programa::processos();
        self.tocaram.retain(|r, x| p.iter().any(|p| p.0 == *r && p.2.eq_ignore_ascii_case(x)));
        self.tocaram.clone()
    }
}

/// Volume Windows will give a program when it opens sound, from where it keeps them (read only). Each output has its own: the lowest, so nothing comes out louder than the label says.
fn guardado(x: &str) -> Option<i32> {
    let k = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Internet Explorer\LowRegistry\Audio\PolicyConfig\PropertyStore").ok()?;
    let fim = format!("\\{}.exe%b", programa::base(x).to_lowercase());
    k.keys().ok()?.filter_map(|n| {
        let e = k.open(&n).ok()?;
        if !e.get_string("").ok()?.to_lowercase().contains(&fim) { return None }
        let v = e.open("{219ED5A0-9CBF-4F3A-B927-37C9E5C5F14F}").ok()?.get_value("3").ok()?;
        // PROPVARIANT: type (VT_R4 = 4), then the number at 8
        (v.len() >= 12 && v[0] == 4).then(|| pct(f32::from_le_bytes([v[8], v[9], v[10], v[11]]))).filter(|v| (0..=100).contains(v))
    }).min()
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
    let x = programa::nome_de(pid, &x);
    if let Some(n) = programa::apelido(&x) { return (x, n, exe) }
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
    /// By hand: FAH_CALADO=<open program that has no sound yet and opens it some seconds later>. The volume chosen before is there when its sound opens.
    #[test] fn roda_sem_som() {
        let Ok(x) = std::env::var("FAH_CALADO") else { return };
        com();
        let roda = |d: i32| { let x = x.clone(); MESA.perguntar(move |m| m.roda(&x, &[], d)).flatten() };
        let tem = || { let x = x.clone(); let mut m = Mesa::default(); m.enumerar(); let r = m.sess.iter().find(|s| s.lado == 0 && s.x.eq_ignore_ascii_case(&x)).map(|s| pct(s.ler().unwrap().0)); r };
        assert_eq!(tem(), None, "o programa ja tem som");
        let a = roda(0).unwrap().1;
        assert_eq!((roda(-10).unwrap().1, roda(-20).unwrap().1), (a - 10, a - 30));
        let t = Instant::now();
        let v = loop { if let Some(v) = tem() { break v } assert!(t.elapsed().as_secs() < 30, "o som nao abriu"); std::thread::sleep(Duration::from_millis(20)) };
        std::thread::sleep(Duration::from_millis(150));
        println!("antes {a}, ao abrir {v}, depois {:?}, roda {:?}, guardado {:?}", tem(), roda(0), guardado(&x));
        assert_eq!((tem(), roda(0).unwrap().1), (Some(a - 30), a - 30));
        assert_eq!(MESA.perguntar(|m| m.espera.len()), Some(0));
        roda(30);
    }
    /// By hand (FAH_SOM=1): a program is known only after it opens sound, still is when the sound is gone, and no more once it closes.
    #[test] fn lembra_quem_tocou() {
        if std::env::var("FAH_SOM").is_err() { return }
        com();
        let (x, w) = ("fah-prova-som", std::env::temp_dir().join("fah-silencio.wav"));
        let n = 48000u32 * 2;
        let mut b = Vec::new();
        for p in [b"RIFF".as_slice(), &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &48000u32.to_le_bytes(), &96000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()] { b.extend_from_slice(p) }
        b.resize(44 + n as usize, 0); std::fs::write(&w, b).unwrap();
        // PowerShell under another name, so that no other one counts
        let exe = std::env::temp_dir().join(format!("{x}.exe"));
        std::fs::copy(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", &exe).unwrap();
        RODA.store(true, Relaxed); MUDOU.store(true, Relaxed); MESA.fazer(|_| {});
        // only looks at the memory, without reading the sessions again: the notice alone must be enough
        let sabe = || MESA.perguntar(move |m| m.tocaram.values().any(|t| t == x)).unwrap();
        let aberto = || { let mut m = Mesa::default(); m.enumerar(); m.sess.iter().any(|s| s.x == x) };
        let espera = |f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() { if t.elapsed().as_secs() > 15 { return false } std::thread::sleep(Duration::from_millis(50)) } true };
        let mut c = std::process::Command::new(&exe).args(["-NoProfile", "-Command", &format!("Start-Sleep 3; $p=New-Object Media.SoundPlayer '{}'; $p.PlaySync(); $p.Dispose(); Start-Sleep 30", w.display())]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let antes = MESA.perguntar(move |m| m.com_som().values().any(|t| t == x)).unwrap();
        let soube = espera(&sabe);
        std::thread::sleep(Duration::from_secs(4));
        let (tem, depois) = (aberto(), MESA.perguntar(move |m| m.com_som().values().any(|t| t == x)).unwrap());
        let _ = c.kill(); let _ = c.wait(); std::thread::sleep(Duration::from_millis(300));
        let fim = MESA.perguntar(move |m| m.com_som().values().any(|t| t == x)).unwrap();
        for f in [&exe, &w] { let _ = std::fs::remove_file(f); }
        println!("sessao ainda aberta depois: {tem}");
        assert_eq!((antes, soube, depois, fim), (false, true, true, false));
    }
    #[test] fn raiz_do_programa() {
        // 1 explorer > 2 brave > 3 its sound; 9 launcher (gone) > 4 brave apart > 5 its sound
        let p = [(1, 0, "explorer"), (2, 1, "brave"), (3, 2, "Brave"), (4, 9, "brave"), (5, 4, "brave"), (7, 7, "x")].map(|p| (p.0, p.1, p.2.to_string()));
        assert_eq!([3, 2, 5, 4, 1, 7, 99].map(|q| raiz(&p, q)), [2, 2, 4, 4, 1, 7, 99]);
    }
    /// By hand (FAH_SOM=1): the same program opened twice. The wheel over one leaves the other alone, even when that one only opens its sound later.
    #[test] fn janelas_separadas() {
        if std::env::var("FAH_SOM").is_err() { return }
        com();
        let (x, w) = ("fah-prova-dois", std::env::temp_dir().join("fah-silencio2.wav"));
        let n = 96000u32 * 2;
        let mut b = Vec::new();
        for p in [b"RIFF".as_slice(), &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &48000u32.to_le_bytes(), &96000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()] { b.extend_from_slice(p) }
        b.resize(44 + n as usize, 0); std::fs::write(&w, b).unwrap();
        let exe = std::env::temp_dir().join(format!("{x}.exe"));
        std::fs::copy(r"C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", &exe).unwrap();
        RODA.store(true, Relaxed); MUDOU.store(true, Relaxed); MESA.fazer(|_| {});
        let abre = |s: &str| std::process::Command::new(&exe).args(["-NoProfile", "-Command", &format!("$p=New-Object Media.SoundPlayer '{}'; {s}; Start-Sleep 30", w.display())]).spawn().unwrap();
        let vol = |pid: u32| { let mut m = Mesa::default(); m.enumerar(); m.sess.iter().find(|s| s.lado == 0 && s.pid == pid).map(|s| pct(s.ler().unwrap().0)) };
        let roda = |pid: u32, d: i32| MESA.perguntar(move |m| m.roda(x, &[pid], d)).flatten().map(|v| v.1);
        let (mut a, mut b) = (abre("1..8 | % { $p.PlaySync() }"), abre("$p.PlaySync(); Start-Sleep 7; 1..3 | % { $p.PlaySync() }"));
        std::thread::sleep(Duration::from_millis(2500));
        let juntos = (vol(a.id()), vol(b.id()));
        let um = (roda(a.id(), -30), vol(a.id()), vol(b.id()));
        std::thread::sleep(Duration::from_secs(4));
        let parado = (vol(b.id()), roda(a.id(), -10), vol(a.id()));
        std::thread::sleep(Duration::from_secs(5));
        let fim = (vol(a.id()), vol(b.id()), roda(b.id(), 0));
        roda(a.id(), 100); roda(b.id(), 100);
        for c in [&mut a, &mut b] { let _ = c.kill(); let _ = c.wait(); }
        std::thread::sleep(Duration::from_millis(300));
        for f in [&exe, &w] { let _ = std::fs::remove_file(f); }
        println!("juntos {juntos:?} | um {um:?} | o outro parado {parado:?} | fim {fim:?}");
        assert_eq!((um, parado.1, fim), ((Some(70), Some(70), Some(100)), Some(60), (Some(60), Some(100), Some(100))));
    }
    /// By hand (FAH_SOM=<silent wav of 1 s>): a browser opened apart is another program in the Mixer: own name, volume, pin; the volume is there again when it is opened again.
    #[test] fn navegador_separado() {
        let Ok(w) = std::env::var("FAH_SOM") else { return };
        com();
        let exe = std::env::temp_dir().join("chromium.exe");
        std::fs::copy(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", &exe).unwrap();
        MESA.mostrar(true);
        let abre = |extra: &str| std::process::Command::new(&exe).args(["-NoProfile", "-Command", &format!("$p=New-Object Media.SoundPlayer '{w}'; 1..40 | % {{ $p.PlaySync() }} {extra}")]).spawn().unwrap();
        let (a, sep) = ("chromium", "chromium ~MusicaProva");
        let ver = || { let mut m = Mesa::default(); m.enumerar(); let mut v: Vec<(String, String, i32, String, bool)> = m.sess.iter().filter(|s| s.lado == 0 && s.x.starts_with("chromium")).map(|s| (s.x.clone(), m.progs[0][&s.x].n.clone(), pct(s.ler().unwrap().0), m.devs.iter().find(|d| d.p.id == s.dev).unwrap().p.nome.clone(), s.ativa())).collect(); v.sort(); v };
        let vol = |x: &str| ver().iter().find(|v| v.0 == x).map(|v| v.2);
        let dorme = |ms| std::thread::sleep(Duration::from_millis(ms));
        let mut p = vec![abre(""), abre("# --user-data-dir=C:\\x\\MusicaProva")];
        dorme(3000);
        println!("{:#?}", ver());
        MESA.perguntar(move |m| m.volume_programa(0, sep, Some(40), None)); dorme(200);
        let um = (vol(a), vol(sep));
        let guardou = base::estado(SEPARADOS);
        // closed and opened again, the other one moved last
        MESA.perguntar(move |m| m.volume_programa(0, a, Some(90), None));
        let mut q = p.pop().unwrap(); let _ = q.kill(); let _ = q.wait(); dorme(1500);
        p.push(abre("# --user-data-dir=C:\\x\\MusicaProva")); dorme(3500);
        let dois = (vol(a), vol(sep));
        // pin
        let outra = { let pad = padrao(true).unwrap(); listar(true, LIGADO).unwrap().into_iter().find(|d| d.id != pad && !d.cabo()).unwrap() };
        let id = outra.id.clone();
        MESA.perguntar(move |m| m.fixar(0, sep, "Musica Prova", Some(&id))); dorme(2500);
        let fixos = MESA.fixos.lock().unwrap().iter().map(|f| f.x.clone()).collect::<std::collections::BTreeSet<_>>();
        MESA.perguntar(move |m| m.fixar(0, sep, "Musica Prova", None)); dorme(1500);
        let soltos = MESA.fixos.lock().unwrap().len();
        MESA.perguntar(move |m| { m.volume_programa(0, a, Some(100), None); m.volume_programa(0, sep, Some(100), None) });
        for mut c in p { let _ = c.kill(); let _ = c.wait(); }
        dorme(300); let _ = std::fs::remove_file(&exe);
        println!("um {um:?} {guardou} dois {dois:?}");
        assert_eq!((um, dois), ((Some(100), Some(40)), (Some(90), Some(40))));
        assert_eq!((fixos, soltos), ([a, sep].map(String::from).into(), 0));
    }
    /// Reads this PC (volumes, programs), changes nothing.
    #[test] fn mostra_este_pc() {
        com();
        let mut m = Mesa::default();
        m.enumerar(); m.retratar(); m.niveis(false);
        let r = MESA.retrato.lock().unwrap().clone();
        for l in r.iter() { for d in &l.disps { println!("{} {}% padrao {} {:?}", d.nome, d.vol, d.padrao, d.formato) } println!("desligados {}", l.desligados.len()) }
        for s in &m.sess { println!("{} lado {} {:?} tocando {} {}", s.x, s.lado, s.ler().unwrap(), s.ativa(), m.progs[s.lado][&s.x].n) }
        assert!(!r[0].disps.is_empty() && r[0].disps.iter().all(|d| !d.nome.contains("Virtual")));
    }
}
