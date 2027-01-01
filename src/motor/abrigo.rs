//! Recorders that take the sound of one program (OBS "application audio", Discord, Medal, Game Bar...) hear it after its volume, which FAH turns
//! down. While one of them is open, each program plays into another output of the PC that nobody listens to, muted, at full volume: the recorder
//! gets it whole, FAH captures it the same way and plays it with the effects on the real output, which stays the Windows default.
//! Windows remembers such a move per program and only takes it back while the program is open: whoever closed before that stays in a file, and
//! the guardian lives on until each one is back.
use super::{Motor, aparelhos::{LIGADO, abrir, e_padrao, prender}, copias, direto::{self, Ses, gerente, sessoes}, fazer, mesa::{MESA, arquivo_de}, programa::{base as base_de, processos}, tela};
use crate::base::{self, log};
use serde_json::json;
use std::{collections::HashSet, sync::Mutex, time::{Duration, Instant}};
use windows::{Win32::{Media::Audio::{Endpoints::IAudioEndpointVolume, *}, System::Com::CLSCTX_ALL}, core::{Ref, Result, implement}};

/// Open = somebody may record one program. Those that only take the whole PC are not here: they already hear FAH.
const POR_PROGRAMA: [&str; 24] = ["obs64", "obs32", "obs", "streamlabs obs", "streamlabs desktop", "xsplit.core", "xsplit.broadcaster", "medal", "medalencoder", "outplayed", "action", "bdcam", "discord", "discordptb", "discordcanary",
    "gamebar", "gamebarftserver", "bcastdvr", "gameoverlayui", "gameoverlayui64", "amdrsserv", "radeonsoftware", "nvidia app", "nvidia overlay"];
fn gravando() -> bool { processos().iter().any(|p| POR_PROGRAMA.iter().any(|g| g.eq_ignore_ascii_case(&p.2))) }

const ARQ: &str = "abrigados.json";
const JANELAS: &str = r"Software\Microsoft\Multimedia\Audio\DefaultEndpoint";
/// Output that shelters the programs now.
static ATIVO: Mutex<Option<String>> = Mutex::new(None);
pub fn ativo(id: &str) -> bool { ATIVO.lock().unwrap().as_deref() == Some(id) }
pub fn id() -> Option<String> { ATIVO.lock().unwrap().clone() }

// ---- the file: who FAH moved, where to, and which FAH answers for them
#[derive(Default, Clone, PartialEq, Debug)]
struct Lista { dono: u32, saida: String, exes: Vec<String> }
fn lista() -> Option<Lista> { base::ler_json(&base::dados(ARQ)).map(|v| Lista { dono: v["dono"].as_u64().unwrap_or(0) as u32, saida: v["saida"].as_str().unwrap_or("").into(), exes: base::textos(&v["exes"]) }) }
fn gravar(l: &Lista) { let a = base::dados(ARQ); if l.exes.is_empty() { let _ = std::fs::remove_file(a); } else { let _ = base::gravar(&a, &json!({ "dono": l.dono, "saida": l.saida, "exes": l.exes }).to_string()); } }
static MEXENDO: Mutex<()> = Mutex::new(());
/// Written before the move, so that nothing is forgotten if FAH dies in the middle.
fn anotar(exe: &str, saida: &str) {
    let _so = MEXENDO.lock().unwrap();
    let mut l = lista().unwrap_or_default();
    (l.dono, l.saida) = (std::process::id(), saida.into());
    if !l.exes.iter().any(|e| e == exe) { l.exes.push(exe.into()) }
    gravar(&l)
}
pub fn pendente() -> bool { base::dados(ARQ).exists() }
/// Everybody that is open goes back to the Windows default. How many are closed and still wait.
pub fn recolher() -> usize {
    let _so = MEXENDO.lock().unwrap();
    let Some(mut l) = lista() else { return 0 };
    let ps = processos();
    let antes = l.clone();
    l.exes.retain(|exe| {
        let nome = std::path::Path::new(exe).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        // helper processes may be refused; one that accepts is enough
        let ok = ps.iter().filter(|p| base_de(&p.2).to_lowercase() == nome && arquivo_de(p.0).to_lowercase() == *exe).filter(|p| prender(p.0, true, None).is_ok()).count() > 0;
        if !ok { esquecer(exe, &l.saida) }                                 // valid from the next start of Windows on
        !ok
    });
    if l != antes { gravar(&l) }
    l.exes.len()
}
/// FAH opened: what an older one left is its job now.
pub fn assumir() { if pendente() { let n = recolher(); if let Some(mut l) = lista() { l.dono = std::process::id(); gravar(&l) } log(format!("programas na saída muda: {n} ainda por devolver")) } }
/// Guardian of the FAH `dono`: stays until every program is back, or another FAH takes over.
pub fn esperar_devolver(dono: u32) { while lista().is_some_and(|l| l.dono == dono) && recolher() > 0 { std::thread::sleep(Duration::from_secs(1)) } }

/// Windows writes "\Device\HarddiskVolume3\pasta\x.exe" for "c:\pasta\x.exe".
fn mesma(chave: &str, exe: &str) -> bool { exe.get(2..).is_some_and(|e| e.len() > 1 && chave.to_lowercase().ends_with(e)) }
/// (program, output) of every program that has its own output in Windows.
fn do_windows() -> Vec<(String, String, String)> {
    let Ok(raiz) = windows_registry::CURRENT_USER.open(JANELAS) else { return vec![] };
    raiz.keys().into_iter().flatten().filter_map(|n| { let k = raiz.open(&n).ok()?; Some((n, k.get_string("").unwrap_or_default(), k.get_string("000_000").ok().filter(|s| !s.is_empty())?)) }).collect()
}
fn esquecer(exe: &str, saida: &str) {
    if saida.is_empty() { return }
    for (n, quem, onde) in do_windows() {
        if !mesma(&quem, exe) || !onde.contains(saida) { continue }
        if let Ok(k) = windows_registry::CURRENT_USER.options().read().write().open(format!(r"{JANELAS}\{n}")) { for p in 0..3 { for f in ["", "_p"] { let _ = k.remove_value(format!("00{p}_000{f}")); } } }
    }
}

// ---- the output
#[implement(IAudioSessionNotification)]
struct Nova;
impl IAudioSessionNotification_Impl for Nova_Impl { fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> { fazer(Motor::acertar_direto); Ok(()) } }
pub struct Abrigo { pub id: String, pub m: IAudioSessionManager2, vol: IAudioEndpointVolume, nova: IAudioSessionNotification }
impl Drop for Abrigo { fn drop(&mut self) { unsafe { let _ = self.m.UnregisterSessionNotification(&self.nova); } } }
impl Abrigo {
    fn novo(id: &str) -> Result<Self> {
        let (m, vol): (_, IAudioEndpointVolume) = (gerente(id)?, unsafe { abrir(id)?.Activate(CLSCTX_ALL, None)? });
        let nova: IAudioSessionNotification = Nova.into();
        unsafe { m.RegisterSessionNotification(&nova)? }
        Ok(Self { id: id.into(), m, vol, nova })
    }
    fn mudo(&self) -> bool { unsafe { self.vol.GetMute() }.is_ok_and(|m| m.as_bool()) }
    /// The sound of these sessions goes to the muted output, with the volume the program has. false = it did not go, everything as before.
    pub fn levar(&self, ss: &[&Ses]) -> bool {
        let (meus, volumes): (HashSet<u32>, Vec<_>) = (ss.iter().map(|s| s.pid).collect(), ss.iter().map(|s| (s.pid, s.volume())).collect());
        let win = do_windows();
        let exes: Vec<(u32, String)> = meus.iter().map(|p| (*p, arquivo_de(*p).to_lowercase())).collect();
        // the user gave it an output in the Windows settings: that is not FAH's to change
        if exes.iter().any(|(_, e)| e.is_empty() || win.iter().any(|w| mesma(&w.1, e) && !w.2.contains(&self.id))) { return false }
        for (_, e) in &exes { anotar(e, &self.id) }
        let mut ok = exes.iter().all(|(p, _)| prender(*p, true, Some(&self.id)).is_ok());
        let t = Instant::now();
        while ok {
            let v = sessoes(&self.m).unwrap_or_default();
            if meus.iter().all(|p| v.iter().any(|s| s.pid == *p && s.ativa())) && ss.iter().all(|s| !s.ativa()) {
                for s in v.iter().filter(|s| s.ativa()) { s.soltar(); if let Some((_, vol)) = volumes.iter().find(|x| x.0 == s.pid) { s.por_volume(*vol) } }
                break
            }
            if t.elapsed().as_millis() > 600 { ok = false } else { std::thread::sleep(Duration::from_millis(5)) }
        }
        if !ok { for p in &meus { let _ = prender(*p, true, None); } }
        ok
    }
}

#[derive(Default)]
pub struct Cuidado { visto: Option<Instant>, /** devices when none served */ sem: Option<String>, /** the user took it, or it does not stay muted */ nao: HashSet<String>, avisou: bool }

impl Motor {
    /// A recorder of single programs opened or closed; the idle output went away or got a job.
    pub fn cuidar_abrigo(&mut self) {
        if super::simulando() { return }
        let quer = gravando();
        if quer { self.cuidado.visto = Some(Instant::now()) }
        if let Some(a) = &self.abrigo {
            let dele = MESA.fixos.lock().unwrap().iter().any(|f| f.lado == "som" && super::aparelhos::listar(true, LIGADO).is_ok_and(|l| l.iter().any(|p| p.id == a.id && p.nome == f.aparelho)));
            if !a.mudo() || e_padrao(&a.id) || dele { let id = a.id.clone(); log("a saída muda ganhou outro uso"); self.cuidado.nao.insert(id); self.largar_abrigo() }
            else if self.cuidado.visto.is_none_or(|t| t.elapsed().as_secs() >= 30) { log("nenhum gravador aberto"); self.largar_abrigo() }
            return
        }
        if !quer { return }
        let Some(saida) = self.saida.as_ref().map(|s| s.id.clone()) else { return };
        let r = tela::retrato(&saida);
        if self.cuidado.sem.as_ref() == Some(&r) { return }
        let win = do_windows();
        for p in self.livres(&saida).into_iter().filter(|p| !self.cuidado.nao.contains(&p.id) && !win.iter().any(|w| w.2.contains(&p.id))).take(4).collect::<Vec<_>>() {
            let r = if p.estado == LIGADO || self.acordar_saida(&p) { tela::calar(&p.id).and_then(|_| Abrigo::novo(&p.id)) } else { Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "o Windows não ligou")) };
            match r {
                Ok(a) => { log(format!("gravador aberto: os programas tocam mudos em {}", p.nome)); *ATIVO.lock().unwrap() = Some(p.id); self.abrigo = Some(a); self.cuidado.sem = None; return }
                Err(e) => { log(format!("saída muda: {} não serve: {e}", p.nome)); tela::restaurar(); self.desligar_lado(&p.id); self.cuidado.nao.insert(p.id); }
            }
        }
        self.cuidado.sem = Some(tela::retrato(&saida));
        log("saída muda: nenhuma livre");
        if !std::mem::replace(&mut self.cuidado.avisou, true) && processos().iter().any(|p| p.2.to_lowercase().starts_with("obs")) && !base::sim(&base::estado("avisoObs"), false) {
            base::salvar("avisoObs", true);
            self.aviso("No OBS, para gravar só um programa, escolha o FAH na captura de áudio.");
        }
    }
    /// The programs come back to the real output, the idle one goes back to what it was.
    pub fn largar_abrigo(&mut self) {
        let Some(a) = self.abrigo.take() else { return };
        if let Some(d) = &self.direto { d.voltar() }                                // held as they arrive, never heard twice
        let la = sessoes(&a.m).unwrap_or_default();
        let volumes: Vec<_> = la.iter().filter(|s| s.ativa()).map(|s| (s.pid, s.volume())).collect();
        recolher();
        let t = Instant::now();
        while la.iter().any(Ses::ativa) && t.elapsed().as_millis() < 600 { std::thread::sleep(Duration::from_millis(5)) }
        if let Some(id) = self.saida.as_ref().map(|s| s.id.clone()) { for s in direto::sessoes_de(&id) { if let Some((_, v)) = volumes.iter().find(|x| x.0 == s.pid) { s.por_volume(*v) } } }
        *ATIVO.lock().unwrap() = None;
        let id = a.id.clone();
        drop(a);
        tela::restaurar();
        self.desligar_lado(&id);
    }
}
/// Programs with a copy at its own volume stay as they were: the Mixer holds their session.
pub fn pode(x: &str) -> bool { !copias::independente(x) }

#[cfg(test)]
mod testes {
    use super::*;
    /// By hand: FAH_PID = a browser playing a quiet tone (0.002) in FAH_REAL, FAH_PARADA = the idle output. The whole way there and back.
    #[test] fn vai_e_volta() {
        let (Some(pid), Ok(real), Ok(parada), Some(_)) = (std::env::var("FAH_PID").ok().and_then(|p| p.parse::<u32>().ok()), std::env::var("FAH_REAL"), std::env::var("FAH_PARADA"), std::env::var_os("FAH_USUARIO")) else { return };
        use super::super::{aparelhos::*, direto::{Direto, sessoes_de}, fluxo::{Leitor, Saida}, programa::Copia};
        use crate::util::F32;
        use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}};
        com();
        let l = listar(true, LIGADO).unwrap();
        let (r, p) = (l.iter().find(|p| p.nome.contains(&real)).unwrap().clone(), l.iter().find(|p| p.nome.contains(&parada)).unwrap().clone());
        let vr: IAudioEndpointVolume = unsafe { abrir(&r.id).unwrap().Activate(CLSCTX_ALL, None).unwrap() };
        let vp: IAudioEndpointVolume = unsafe { abrir(&p.id).unwrap().Activate(CLSCTX_ALL, None).unwrap() };
        let era = unsafe { (vr.GetMute().unwrap(), vp.GetMute().unwrap(), vp.GetMasterVolumeLevelScalar().unwrap()) };
        unsafe { vr.SetMute(true, std::ptr::null()).unwrap() }
        let (pico, conta) = (Arc::new(F32::default()), Arc::new(AtomicBool::new(false)));
        let (pk, ct) = (pico.clone(), conta.clone());
        let s = Saida::abrir_com(&r, Some(Box::new(move |_, lr| if ct.load(Relaxed) { for x in lr.iter() { pk.pico(x.abs()) } })), Box::new(|e| println!("saida: {e}"))).unwrap();
        let mut d = Direto::novo(&r.id).unwrap();
        let g = Copia::abrir(pid, Leitor::novo(100), Box::new(|| (1., 1.)), false, None).unwrap();
        let roda = |d: &mut Direto, a: Option<&Abrigo>, t: &str, n: u32| {
            let mut maior = 0f32; let mut calado = 0;
            for _ in 0..n { let x = d.acertar(&s, a); if !x.is_empty() { println!("avisos {x:?}") } std::thread::sleep(Duration::from_millis(40)); let v = pico.tomar(); maior = maior.max(v); calado += (v < 0.0015) as u32 }
            g.pico.tomar(); std::thread::sleep(Duration::from_millis(200));
            println!("{t}: FAH toca {:.5} (maior {maior:.5}, {calado} vezes calado em {n}), gravador ouve {:.5}, na real {}, na muda {}", pico.tomar(), g.pico.tomar(), sessoes_de(&r.id).iter().filter(|s| s.ativa()).count(), sessoes_de(&p.id).iter().filter(|s| s.ativa()).count());
            maior
        };
        conta.store(true, Relaxed);
        roda(&mut d, None, "sem gravador", 40);
        tela::calar(&p.id).unwrap(); *ATIVO.lock().unwrap() = Some(p.id.clone());
        let a = Abrigo::novo(&p.id).unwrap();
        let ses = sessoes_de(&r.id); let ses = ses.iter().find(|s| s.ativa()).unwrap(); ses.por_volume((0.5, false)); std::thread::sleep(Duration::from_millis(200));
        let ida = roda(&mut d, Some(&a), "com gravador, programa em 50 %", 60);
        println!("arquivo: {:?}, volume la {:?}", lista().map(|l| l.exes.len()), sessoes_de(&p.id).iter().find(|s| s.ativa()).map(|s| s.volume()));
        for s in sessoes_de(&p.id).iter().filter(|s| s.ativa()) { s.por_volume((1., false)) }
        let cheio = roda(&mut d, Some(&a), "volume 100 % la", 20);
        d.voltar(); println!("devolver: faltam {}", recolher());
        let volta = roda(&mut d, None, "de volta (o Windows manda para o padrao)", 20);
        drop(d); drop(a); *ATIVO.lock().unwrap() = None; tela::restaurar();
        println!("arquivos: abrigados {}, muda {}; volume da muda {:?} era {:?}", pendente(), tela::pendente(), unsafe { (vp.GetMute().unwrap().as_bool(), vp.GetMasterVolumeLevelScalar().unwrap()) }, (era.1.as_bool(), era.2));
        unsafe { vr.SetMute(era.0.as_bool(), std::ptr::null()).unwrap() }
        assert!(ida < 0.004 && cheio < 0.004 && volta < 0.004, "pancada");
    }
    #[test] fn acha_o_programa_no_windows() {
        assert!(mesma(r"\Device\HarddiskVolume3\Program Files\OBS\Jogo.exe", r"c:\program files\obs\jogo.exe"));
        assert!(!mesma(r"\Device\HarddiskVolume3\Outro\jogo.exe", r"c:\obs\jogo.exe") && !mesma("", r"c:\obs\jogo.exe") && !mesma("x", ""));
    }
}
