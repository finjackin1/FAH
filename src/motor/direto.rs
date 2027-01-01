//! Sound without a cable. Each program on the main output is turned down to K (-80 dB, on the channel volumes of its session: the
//! slider Windows shows does not move), captured straight from Windows, multiplied back, and played on the same output with the effects.
//! Windows remembers channel volumes per program: that memory is set back to 1 right after each hold, so a program never opens silent.
use super::{Motor, abrigo::{self, Abrigo}, aparelhos::{LIGADO, abrir, com, listar, prender}, chamadas, copias, fazer, fluxo::{Leitor, Saida}, mesa::arquivo_de, programa::{Copia, nome_de, processos}};
use crate::base::{self, log};
use std::{collections::{HashMap, HashSet}, path::Path, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}};
use windows::{Win32::{Foundation::S_OK, Media::Audio::{Endpoints::IAudioMeterInformation, *}, System::Com::CLSCTX_ALL}, core::{Interface, Ref, Result, implement}};

pub const K: f32 = 0.0001;
/// The K of older versions: a volume one of them left behind is still recognized.
const K_VELHO: f32 = 0.001;
/// Captured louder than any held program can be: the hold is not there (yet), and x 1/K would hurt.
const SOLTO: f32 = 4. * K;
const ARQ: &str = "sem-cabo-ativo";
pub const MARCA: &str = "Sem cabo";

/// They record what the output plays, with the same volume FAH would turn down: they keep playing straight.
const GRAVADORES: [&str; 11] = ["obs64", "obs32", "obs", "streamlabs obs", "streamlabs desktop", "xsplit.core", "nvidia share", "nvcontainer", "medal", "audacity", "sharex"];
fn gravador(x: &str) -> bool { GRAVADORES.iter().any(|g| g.eq_ignore_ascii_case(x)) }

/// No usable cable on this PC: the sound goes without one until a cable shows up.
pub static SOZINHO: AtomicBool = AtomicBool::new(false);
pub fn sem_cabo() -> bool { !super::tela::em_uso() && SOZINHO.load(Relaxed) }

/// Programs held now (lower case).
static PRESOS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// What a copy of this program must be multiplied by.
pub fn fator(x: &str) -> f32 { if PRESOS.lock().unwrap().iter().any(|p| p.eq_ignore_ascii_case(x)) { 1. / K } else { 1. } }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Canais { Normal, Preso, /** the program uses channel volumes itself: left alone */ Dele }
fn canais(v: &[f32]) -> Canais {
    if v.is_empty() { Canais::Dele } else if v.iter().all(|x| *x > 0.999) { Canais::Normal } else if v.iter().all(|x| *x > 0. && *x <= K_VELHO * 1.01) { Canais::Preso } else { Canais::Dele }
}

pub struct Ses { c: IAudioSessionControl2, can: IChannelAudioVolume, vol: ISimpleAudioVolume, med: IAudioMeterInformation, pub pid: u32, x: String }
impl Ses {
    /// None = FAH itself, the Windows sounds, or already gone.
    fn de(c: &IAudioSessionControl) -> Result<Option<Self>> {
        unsafe {
            let c: IAudioSessionControl2 = c.cast()?;
            let pid = c.GetProcessId()?;
            if pid == 0 || pid == std::process::id() || c.IsSystemSoundsSession() == S_OK || c.GetState()? == AudioSessionStateExpired { return Ok(None) }
            let x = Path::new(&arquivo_de(pid)).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let x = nome_de(pid, &x);
            Ok(Some(Self { can: c.cast()?, vol: c.cast()?, med: c.cast()?, c, pid, x }))
        }
    }
    /// Kinds of program FAH leaves alone.
    fn intocavel(&self) -> bool { self.x.is_empty() || chamadas::e_chamada(&self.x) || chamadas::fixado(&self.x) || gravador(&self.x) }
    fn estado(&self) -> Canais { unsafe { canais(&(0..self.can.GetChannelCount().unwrap_or(0)).map(|i| self.can.GetChannelVolume(i).unwrap_or(-1.)).collect::<Vec<_>>()) } }
    fn por(&self, v: f32) { unsafe { for i in 0..self.can.GetChannelCount().unwrap_or(0) { let _ = self.can.SetChannelVolume(i, v, std::ptr::null()); } } }
    pub fn volume(&self) -> (f32, bool) { unsafe { (self.vol.GetMasterVolume().unwrap_or(1.), self.vol.GetMute().is_ok_and(|m| m.as_bool())) } }
    pub fn por_volume(&self, v: (f32, bool)) { if self.volume() != v { unsafe { let _ = self.vol.SetMasterVolume(v.0, std::ptr::null()); let _ = self.vol.SetMute(v.1, std::ptr::null()); } } }
    pub fn soltar(&self) -> bool { let p = self.estado() == Canais::Preso; if p { self.por(1.) } p }
    /// Channels the program sends.
    pub fn canais(&self) -> u32 { unsafe { self.can.GetChannelCount().unwrap_or(0) } }
    pub fn ativa(&self) -> bool { unsafe { self.c.GetState() }.is_ok_and(|e| e == AudioSessionStateActive) }
    /// Sound the user should be hearing right now.
    fn toca(&self) -> bool { unsafe { self.med.GetPeakValue().unwrap_or(0.) > 0.01 && self.vol.GetMasterVolume().unwrap_or(0.) > 0.01 && !self.vol.GetMute().is_ok_and(|m| m.as_bool()) } }
}
pub fn sessoes(m: &IAudioSessionManager2) -> Result<Vec<Ses>> {
    let mut v = Vec::new();
    unsafe {
        let l = m.GetSessionEnumerator()?;
        for i in 0..l.GetCount()? {
            if let Ok(Some(s)) = l.GetSession(i).and_then(|c| Ses::de(&c)) { v.push(s) }
        }
    }
    Ok(v)
}
pub fn gerente(id: &str) -> Result<IAudioSessionManager2> { unsafe { abrir(id)?.Activate(CLSCTX_ALL, None) } }

/// Programs with sound open in an output.
pub fn sessoes_de(id: &str) -> Vec<Ses> { gerente(id).and_then(|m| sessoes(&m)).unwrap_or_default() }

/// Volume memory of Windows: only entries exactly as FAH leaves them go back to 1.
fn limpar_registro() {
    const RAIZ: &str = r"Software\Microsoft\Internet Explorer\LowRegistry\Audio\PolicyConfig\PropertyStore";
    let Ok(raiz) = windows_registry::CURRENT_USER.open(RAIZ) else { return };
    let Ok(nomes) = raiz.keys() else { return };
    for n in nomes {
        let _ = (|| {
            let k = windows_registry::CURRENT_USER.options().read().write().open(format!(r"{RAIZ}\{n}\{{219ED5A0-9CBF-4F3A-B927-37C9E5C5F14F}}"))?;
            let v = k.get_value("4")?;
            if let Some(b) = limpo(&v) { k.set_bytes("4", v.ty(), &b)? }
            windows_registry::Result::Ok(())
        })();
    }
}
/// Serialized array of floats after a 24 byte header; None = nothing of ours in it.
fn limpo(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 28 || b.len() % 4 != 0 || b[..2] != [4, 0x20] { return None }
    let v: Vec<f32> = b[24..].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    (canais(&v) == Canais::Preso).then(|| [&b[..24], &1f32.to_le_bytes().repeat(v.len())].concat())
}

/// Guardian, next start, or an engine that got stuck: every program FAH may have left held is heard again.
pub fn soltar_tudo() {
    if !base::dados(ARQ).exists() { return }
    let mut n = 0;
    for p in listar(true, LIGADO).unwrap_or_default() { for s in gerente(&p.id).and_then(|m| sessoes(&m)).unwrap_or_default() { n += s.soltar() as u32 } }
    limpar_registro();
    let _ = std::fs::remove_file(base::dados(ARQ));
    log(format!("sem cabo: {n} programas soltos"));
}

/// Processes being captured (the root of each tree). Whoever holds a program keeps this locked, so nothing is held after the end.
static CAPTURADOS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// New sound of a program already captured (another tab, the next video): turned down before it starts, else it would be heard twice for a moment.
fn segurar_nova(c: &IAudioSessionControl) -> Result<()> {
    let Some(s) = Ses::de(c)? else { return Ok(()) };
    if CAPTURADOS.lock().unwrap().is_empty() || s.intocavel() || s.estado() != Canais::Normal { return Ok(()) }
    let pais: HashMap<u32, u32> = processos().into_iter().map(|p| (p.0, p.1)).collect();
    let l = CAPTURADOS.lock().unwrap();
    if l.iter().any(|p| *p == s.pid || descende(&pais, s.pid, *p)) { s.por(K); limpar_registro() }
    Ok(())
}
/// Windows lets any thread use a session.
struct Solta(IAudioSessionControl);
unsafe impl Send for Solta {}
impl Solta { fn segurar(self) { com(); let _ = segurar_nova(&self.0); fazer(Motor::acertar_direto) } }
#[implement(IAudioSessionNotification)]
struct Nova;
impl IAudioSessionNotification_Impl for Nova_Impl {
    fn OnSessionCreated(&self, c: Ref<IAudioSessionControl>) -> Result<()> {
        // never inside the callback: Windows waits for it
        match c.ok() { Ok(c) => { let c = Solta(c.clone()); if std::thread::Builder::new().name("sessao".into()).spawn(move || c.segurar()).is_err() { fazer(Motor::acertar_direto) } } Err(_) => fazer(Motor::acertar_direto) }
        Ok(())
    }
}

struct Prog { c: Copia, l: Arc<Leitor>, /** sound came from it: only then it is turned down (a program that just records never is) */ ouviu: Arc<AtomicBool>, vale: Arc<AtomicBool>, /** at full volume in the muted output */ inteiro: Arc<AtomicBool>, x: String, calado: u32 }
pub struct Direto { id: String, m: IAudioSessionManager2, nova: IAudioSessionNotification, progs: HashMap<u32, Prog>, nao: HashSet<u32>, /** do not follow to the muted output */ ficam: HashSet<String> }
impl Drop for Direto {
    fn drop(&mut self) {
        unsafe { let _ = self.m.UnregisterSessionNotification(&self.nova); }
        for p in self.progs.values() { p.vale.store(false, Relaxed) }
        CAPTURADOS.lock().unwrap().clear();
        for s in sessoes(&self.m).unwrap_or_default() { s.soltar(); }
        PRESOS.lock().unwrap().clear();
        limpar_registro();
        let _ = std::fs::remove_file(base::dados(ARQ));
    }
}

/// `q` was started by `p`, directly or not.
fn descende(pais: &HashMap<u32, u32>, q: u32, p: u32) -> bool { let mut a = q; for _ in 0..32 { match pais.get(&a) { Some(x) if *x != a && *x != 0 => { if *x == p { return true } a = *x } _ => return false } } false }
/// Capturing a process takes its children along: one capture per tree, and none over a child that must stay out.
fn raizes(quer: &HashSet<u32>, fora: &HashSet<u32>, pais: &HashMap<u32, u32>) -> HashSet<u32> {
    let pode: HashSet<u32> = quer.iter().copied().filter(|p| !fora.contains(p) && !fora.iter().any(|f| descende(pais, *f, *p))).collect();
    pode.iter().copied().filter(|p| !pode.iter().any(|q| descende(pais, *p, *q))).collect()
}

impl Direto {
    pub fn novo(id: &str) -> Result<Self> {
        let m = gerente(id)?;
        let nova: IAudioSessionNotification = Nova.into();
        unsafe { m.RegisterSessionNotification(&nova)? }
        let _ = base::gravar(&base::dados(ARQ), "");                         // written first: after a crash the programs are still let go
        Ok(Self { id: id.into(), m, nova, progs: HashMap::new(), nao: HashSet::new(), ficam: HashSet::new() })
    }
    /// The muted output is being left: full sound is no longer expected.
    pub fn voltar(&self) { for p in self.progs.values() { p.inteiro.store(false, Relaxed) } }
    /// Programs come and go. Some(name) = Windows does not let this one be captured, so it plays without effects.
    pub fn acertar(&mut self, saida: &Saida, ab: Option<&Abrigo>) -> Vec<String> {
        let Ok(aqui) = sessoes(&self.m) else { return vec![] };
        let la = ab.and_then(|a| sessoes(&a.m).ok()).unwrap_or_default();
        let mut avisar = Vec::new();
        // the meter moves but nothing arrives (protected sound): it must not stay silent
        for (pid, p) in &mut self.progs {
            let veio = p.c.pico.tomar() > 0.;
            p.calado = if !veio && p.vale.load(Relaxed) && aqui.iter().chain(&la).any(|s| s.pid == *pid && s.toca()) { p.calado + 1 } else { 0 };
            if p.calado >= 3 { self.nao.insert(*pid); avisar.push(p.x.clone()) }
        }
        let pais: HashMap<u32, u32> = processos().into_iter().map(|p| (p.0, p.1)).collect();
        self.nao.retain(|p| pais.contains_key(p));
        let livre = |s: &Ses| !s.intocavel() && !self.nao.contains(&s.pid) && s.estado() != Canais::Dele;
        for s in la.iter().filter(|s| !livre(s) && s.ativa()) { let _ = prender(s.pid, true, None); }          // it plays straight: not from there
        let mut fora: HashSet<u32> = aqui.iter().chain(&la).filter(|s| !livre(s)).map(|s| s.pid).collect();
        fora.insert(std::process::id());                                     // whoever started FAH (Explorer) would bring its output back in: echo
        for p in listar(true, LIGADO).unwrap_or_default().iter().filter(|p| p.id != self.id && ab.is_none_or(|a| a.id != p.id)) { fora.extend(gerente(&p.id).and_then(|m| sessoes(&m)).unwrap_or_default().iter().filter(|s| s.ativa()).map(|s| s.pid)) }
        let raiz = raizes(&aqui.iter().chain(&la).map(|s| s.pid).collect(), &fora, &pais);

        self.progs.retain(|pid, p| { let fica = raiz.contains(pid); if !fica { p.vale.store(false, Relaxed); saida.remover(&p.l) } fica });
        for pid in raiz {
            if self.progs.contains_key(&pid) { continue }
            let x = aqui.iter().chain(&la).find(|s| s.pid == pid).map(|s| s.x.clone()).unwrap_or_default();
            let (l, vale) = (saida.antes(30), Arc::new(AtomicBool::new(false)));
            let (ouviu, inteiro) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
            let (v, n, o, i) = (vale.clone(), x.clone(), ouviu.clone(), inteiro.clone());
            match Copia::abrir(pid, l.clone(), Box::new(move || if !v.load(Relaxed) { (0., 1.) } else if !i.load(Relaxed) { copias::ganho_direto(&n) } else { (1., 1.) }), false, Some((SOLTO, Some(Box::new(move || { o.store(true, Relaxed); fazer(Motor::acertar_direto) })), inteiro.clone()))) {
                Ok(c) => { self.progs.insert(pid, Prog { c, l, ouviu, vale, inteiro, x, calado: 0 }); }
                Err(e) => { log(format!("sem cabo: {x} ({pid}): {e}")); saida.remover(&l); self.nao.insert(pid); avisar.push(x) }
            }
        }
        let (mut mudou, mut nomes) = (false, Vec::new());
        let prontos: Vec<u32> = self.progs.iter().filter(|(_, p)| p.ouviu.load(Relaxed)).map(|p| *p.0).collect();
        // a recorder of single programs is open: they go, whole, to the muted output
        let mut la_fora: HashSet<u32> = HashSet::new();
        for pid in &prontos {
            let p = &self.progs[pid];
            let da = |v: &'_ [Ses]| -> Vec<usize> { (0..v.len()).filter(|i| v[*i].ativa() && (v[*i].pid == *pid || descende(&pais, v[*i].pid, *pid))).collect() };
            let (r, l) = (da(&aqui), da(&la));
            let ok = ab.is_some_and(|a| {
                if !abrigo::pode(&p.x) || self.ficam.contains(&p.x) { for i in &l { let _ = prender(la[*i].pid, true, None); } return false }
                if r.is_empty() { return !l.is_empty() || p.inteiro.load(Relaxed) }
                p.inteiro.store(false, Relaxed);
                PRESOS.lock().unwrap().retain(|n| *n != p.x);
                std::thread::sleep(std::time::Duration::from_millis(30));             // copies of it drop their gain first
                let foi = a.levar(&r.iter().map(|i| &aqui[*i]).collect::<Vec<_>>());
                log(format!("saída muda: {} {}", p.x, if foi { "foi" } else { "não foi, fica como estava" }));
                if !foi { self.ficam.insert(p.x.clone()); }
                foi
            });
            p.inteiro.store(ok, Relaxed);
            if ok { la_fora.insert(*pid); }
        }
        for s in &la { s.soltar(); }
        for s in &aqui {
            let e = s.estado();
            if prontos.iter().any(|p| *p == s.pid || descende(&pais, s.pid, *p)) { if e == Canais::Normal { s.por(K); mudou = true } if !la_fora.iter().any(|p| *p == s.pid || descende(&pais, s.pid, *p)) && !nomes.contains(&s.x) { nomes.push(s.x.clone()) } }
            else if e == Canais::Preso { s.por(1.); mudou = true }
        }
        *PRESOS.lock().unwrap() = nomes;
        *CAPTURADOS.lock().unwrap() = prontos.clone();
        for p in prontos { self.progs[&p].vale.store(true, Relaxed) }
        if mudou { limpar_registro() }
        avisar
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn uma_captura_por_arvore() {
        // 1 explorer > 2 launcher > 3 game; 1 > 4 browser > 5 its sound; 1 > 6 call
        let pais: HashMap<u32, u32> = [(2, 1), (3, 2), (4, 1), (5, 4), (6, 1)].into();
        let r = |q: &[u32], f: &[u32]| { let mut v: Vec<u32> = raizes(&q.iter().copied().collect(), &f.iter().copied().collect(), &pais).into_iter().collect(); v.sort(); v };
        assert_eq!(r(&[2, 3, 5], &[]), [2, 5]);
        assert_eq!(r(&[2, 3, 5], &[3]), [5]);                       // the launcher would bring the game along
        assert_eq!(r(&[1, 5, 6], &[6]), [5]);
    }
    #[test] fn so_mexe_no_que_e_do_fah() {
        let b = |v: &[f32]| { let mut b = vec![0u8; 24]; b[0] = 4; b[1] = 0x20; for x in v { b.extend(x.to_le_bytes()) } b };
        assert_eq!(limpo(&b(&[K, K])), Some(b(&[1., 1.])));
        assert!(limpo(&b(&[1., 1.])).is_none() && limpo(&b(&[0., K])).is_none() && limpo(&b(&[0.5, 0.5])).is_none() && limpo(&[0; 8]).is_none());
        assert_eq!((canais(&[1., 1.]), canais(&[K, K]), canais(&[1., 0.4]), canais(&[])), (Canais::Normal, Canais::Preso, Canais::Dele, Canais::Dele));
    }
}
