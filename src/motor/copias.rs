//! Copies of sound the Mixer makes: a program also on other devices, a program into the mic, a whole device on the main output.
use super::{Motor, SITUACAO, aparelhos::{LIGADO, Ponta, listar, mesmo}, fluxo::{Entrada, Escutas, Leitor, Saida}, mesa::MESA, programa::{Copia, PISO, processos, raizes}};
use crate::base::{self, log, num, sim, textos};
use serde_json::json;
use std::{collections::{HashMap, HashSet}, sync::{Arc, LazyLock, Mutex, atomic::Ordering::Relaxed}};
use windows::Win32::{Media::Audio::Endpoints::IAudioEndpointVolume, System::Com::CLSCTX_ALL};

/// Volume of one copy; segue = follows the program's own volume.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Vol { pub vol: i32, pub mudo: bool, pub segue: bool }
impl Default for Vol { fn default() -> Self { Self { vol: 100, mudo: false, segue: true } } }
impl Vol { fn proprio(&self) -> bool { !self.segue && !self.mudo && self.vol > 0 } }

/// Key "device name|program" or "mic|program".
pub fn chave(ap: &str, x: &str) -> String { format!("{ap}|{x}") }
static VOLS: LazyLock<Mutex<HashMap<String, Vol>>> = LazyLock::new(|| Mutex::new(base::estado("copiavol").as_object().into_iter().flatten().map(|(k, o)| (k.clone(), Vol { vol: num(&o["vol"], 100.).clamp(0., 100.) as i32, mudo: sim(&o["m"], false), segue: sim(&o["segue"], false) })).collect()));
static VIVAS: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn vol(ap: &str, x: &str) -> Vol { VOLS.lock().unwrap().get(&chave(ap, x)).copied().unwrap_or_default() }
pub fn por_vol(ap: &str, x: &str, v: Vol) {
    let mut m = VOLS.lock().unwrap();
    m.insert(chave(ap, x), v);
    base::salvar("copiavol", m.iter().map(|(k, v)| (k.clone(), json!({ "vol": v.vol, "m": v.mudo as i32, "segue": v.segue as i32 }))).collect::<serde_json::Map<_, _>>());
    drop(m);
    MESA.fazer(|_| {});                                    // holds or frees the program's volume now
}
/// A device got another name.
pub fn renomear(a: &str, b: &str) { let mut m = VOLS.lock().unwrap(); *m = std::mem::take(&mut *m).into_iter().map(|(k, v)| (match k.rsplit_once('|') { Some((ap, x)) if ap == a => chave(b, x), _ => k }, v)).collect() }
fn proprias_de(x: Option<&str>) -> bool { let (m, v) = (VOLS.lock().unwrap(), VIVAS.lock().unwrap()); v.iter().any(|k| m.get(k).is_some_and(Vol::proprio) && x.is_none_or(|x| k.rsplit_once('|').is_some_and(|k| k.1.eq_ignore_ascii_case(x)))) }
/// Some live copy has its own audible volume.
pub fn proprias() -> bool { proprias_de(None) }
pub fn independente(x: &str) -> bool { proprias_de(Some(x)) }
/// (undo, volume) of one packet: the copy arrives with the program's own volume already applied.
fn ganho(ap: &str, x: &str) -> (f32, f32) {
    let (c, k) = (vol(ap, x), super::direto::fator(x));
    if !independente(x) { return (k, if c.segue { 1. } else { 0. }) }
    let s = MESA.sessoes.lock().unwrap().get(&x.to_lowercase()).copied();
    (k * s.map_or(1., |s| if s.1 || s.0 <= 0. { 1. } else { (1. / s.0).min(1. / PISO) }), if c.segue { s.map_or(1., |s| if s.3 { 0. } else { s.2 }) } else if c.mudo { 0. } else { c.vol as f32 / 100. })
}

/// The same for the sound without a cable: the program at the volume the user gave it.
pub fn ganho_direto(x: &str) -> (f32, f32) {
    let s = if independente(x) { MESA.sessoes.lock().unwrap().get(&x.to_lowercase()).copied() } else { None };
    s.filter(|s| s.0 > 0. && !s.1).map_or((1. / super::direto::K, 1.), |s| ((1. / s.0).min(1. / PISO) / super::direto::K, if s.3 { 0. } else { s.2 }))
}

/// Saved lists: clones {program: [device names]}, micinjeta [programs], bypass {som: [ids], mic: [ids]}.
pub fn clones() -> HashMap<String, Vec<String>> { base::estado("clones").as_object().into_iter().flatten().map(|(k, v)| (k.clone(), textos(v))).collect() }
pub fn injetados() -> Vec<String> { textos(&base::estado("micinjeta")) }
pub fn desvios(lado: usize) -> Vec<String> { textos(&base::estado("bypass")[super::mesa::LADOS[lado]]) }
fn trocar(mut l: Vec<String>, x: &str, on: bool) -> Vec<String> { l.retain(|v| v != x); if on { l.push(x.into()) } l }

struct Feita { _c: Copia, l: Arc<Leitor>, x: String }
struct Desvio { _e: Entrada, l: Arc<Leitor>, vol: IAudioEndpointVolume, som: bool }
#[derive(Default)]
pub struct Copias {
    clones: HashMap<(u32, String), Feita>, saidas: HashMap<String, Saida>, mic: HashMap<u32, Feita>, desvios: HashMap<(usize, String), Desvio>,
    /// own output of the bypass when the main sound is off, and the name of the one in use
    alvo: Option<Saida>, alvo_nome: String,
    /// refused by Windows: programs for the whole run, devices retried every ~10 s
    nao: HashSet<(u32, String)>, nao_ap: HashSet<String>, avisados: HashSet<String>, voltas: u32,
}

impl Motor {
    pub fn clonar(&mut self, x: &str, ap: &str, on: bool) {
        let mut c = clones();
        let l = trocar(c.remove(x).unwrap_or_default(), ap, on);
        if !l.is_empty() { c.insert(x.into(), l); }
        base::salvar("clones", json!(c));
        self.copias.nao_ap.remove(ap);
        self.acertar_copias();
    }
    pub fn injetar(&mut self, x: &str, on: bool) { base::salvar("micinjeta", json!(trocar(injetados(), x, on))); self.acertar_copias() }
    pub fn desviar(&mut self, lado: usize, id: &str, on: bool) {
        base::salvar("bypass", json!({ "som": if lado == 0 { trocar(desvios(0), id, on) } else { desvios(0) }, "mic": if lado == 1 { trocar(desvios(1), id, on) } else { desvios(1) } }));
        self.copias.nao_ap.remove(id);
        self.acertar_copias();
    }
    pub fn ha_copias(&self) -> bool { !self.copias.clones.is_empty() || !self.copias.mic.is_empty() || !clones().is_empty() || !injetados().is_empty() || self.ha_desvios() }
    pub fn ha_desvios(&self) -> bool { !desvios(0).is_empty() || !desvios(1).is_empty() }

    /// The mic path closed: its copies end with it.
    pub fn soltar_injecoes(&mut self) { self.copias.mic.clear(); self.copias.vivas() }
    /// The main output changed or closed: bypasses open again on the new one.
    pub fn soltar_desvios(&mut self) { self.copias.desvios.clear(); self.copias.alvo = None; self.copias.alvo_nome.clear() }
    pub fn fechar_copias(&mut self) { self.soltar_desvios(); self.copias = Default::default(); self.copias.vivas() }

    /// Programs restart with new processes, devices come and go: looked at every 1.5 s while something is copied.
    pub fn acertar_copias(&mut self) {
        let (cl, inj) = (clones(), injetados());
        let ps = if cl.is_empty() && inj.is_empty() { vec![] } else { processos() };
        self.copias.voltas += 1;
        if self.copias.voltas % 7 == 0 { self.copias.nao_ap.clear() }

        let quer: HashMap<(u32, String), String> = cl.iter().flat_map(|(x, aps)| { let r = raizes(&ps, x); aps.iter().flat_map(move |ap| r.clone().into_iter().map(move |p| ((p, ap.clone()), x.clone()))) }).collect();
        let saidas = &self.copias.saidas;
        self.copias.clones.retain(|k, f| { let fica = quer.contains_key(k); if !fica && let Some(s) = saidas.get(&k.1) { s.remover(&f.l) } fica });
        for ((pid, ap), x) in quer {
            if self.copias.clones.contains_key(&(pid, ap.clone())) || self.copias.nao.contains(&(pid, ap.clone())) || self.copias.nao_ap.contains(&ap) { continue }
            if !self.copias.saidas.contains_key(&ap) {
                let nome = ap.clone();
                let s = listar(true, LIGADO).ok().and_then(|l| l.into_iter().find(|p| p.nome == ap)).ok_or("não está ligado".to_string()).and_then(|p| Saida::abrir(&p, Box::new(move |_| super::fazer(move |m| { m.copias.clones.retain(|k, _| k.1 != nome); m.copias.saidas.remove(&nome); }))).map_err(|e| e.to_string()));
                match s { Ok(s) => { self.copias.saidas.insert(ap.clone(), s); } Err(e) => { log(format!("copiar: {ap}: {e}")); if self.copias.avisados.insert(ap.clone()) { self.aviso(format!("O aparelho {ap} não abriu para receber a cópia.")) } self.copias.nao_ap.insert(ap); continue } }
            }
            let l = self.copias.saidas[&ap].leitor(60);
            match copiar(pid, &ap, &x, &l, false) { Some(c) => { self.copias.clones.insert((pid, ap), Feita { _c: c, l, x }); } None => { self.copias.saidas[&ap].remover(&l); self.copias.nao.insert((pid, ap)); self.nao_copiou(&x, "copiar") } }
        }
        let c = &mut self.copias;
        c.saidas.retain(|n, _| c.clones.keys().any(|k| k.1 == *n));

        let quer: HashMap<u32, String> = if self.saida_mic.is_some() { inj.iter().flat_map(|x| raizes(&ps, x).into_iter().map(|p| (p, x.clone()))).collect() } else { Default::default() };
        let sm = &self.saida_mic;
        self.copias.mic.retain(|p, f| { let fica = quer.contains_key(p); if !fica && let Some(s) = sm { s.remover(&f.l) } fica });
        for (pid, x) in quer {
            let k = (pid, "mic".to_string());
            let Some(s) = &self.saida_mic else { break };
            if self.copias.mic.contains_key(&pid) || self.copias.nao.contains(&k) { continue }
            let l = s.leitor(60);
            match copiar(pid, "mic", &x, &l, true) { Some(c) => { self.copias.mic.insert(pid, Feita { _c: c, l, x }); } None => { s.remover(&l); self.copias.nao.insert(k); self.nao_copiou(&x, "mandar para o microfone") } }
        }
        self.copias.vivas();
        self.acertar_desvios();
    }
    fn nao_copiou(&mut self, x: &str, o_que: &str) { if self.copias.avisados.insert(format!("{x}|{o_que}")) { self.aviso(format!("Não deu para {o_que} o som de {}.", super::programa::bonito(x))) } }

    /// A device plays (or hears) and it also comes out of the main sound, raw, at that device's own volume. The main one itself waits.
    fn acertar_desvios(&mut self) {
        if !self.ha_desvios() { return self.soltar_desvios() }
        let nome = match &self.saida { Some(s) => s.nome.clone(), None => super::aparelhos::reais(true).ok().and_then(|l| l.into_iter().find(|p| p.padrao)).map(|p| p.nome).unwrap_or_default() };
        if nome != self.copias.alvo_nome || self.copias.alvo.is_some() == self.saida.is_some() { self.soltar_desvios(); self.copias.alvo_nome = nome.clone() }
        let mut quer: Vec<(usize, Ponta)> = Vec::new();
        for l in 0..2 { let ids = desvios(l); if !ids.is_empty() && !nome.is_empty() { quer.extend(listar(l == 0, LIGADO).unwrap_or_default().into_iter().filter(|p| ids.contains(&p.id) && !p.cabo() && !(l == 0 && mesmo(&p.nome, &nome))).map(|p| (l, p))) } }
        let fora: Vec<_> = self.copias.desvios.keys().filter(|k| !quer.iter().any(|(l, p)| *l == k.0 && p.id == k.1)).cloned().collect();
        for k in fora { if let Some(d) = self.copias.desvios.remove(&k) && let Some(s) = self.saida.as_ref().or(self.copias.alvo.as_ref()) { s.remover(&d.l) } }
        if quer.is_empty() { self.copias.alvo = None; self.publicar_desvios(); return }
        if self.saida.is_none() && self.copias.alvo.is_none() {
            let Some(p) = listar(true, LIGADO).ok().and_then(|l| l.into_iter().find(|p| p.nome == nome)) else { return };
            match Saida::abrir(&p, Box::new(|_| super::fazer(|m| m.soltar_desvios()))) { Ok(s) => self.copias.alvo = Some(s), Err(e) => return log(format!("bypass: o som padrão não abriu: {e}")) }
        }
        for (lado, p) in quer {
            let k = (lado, p.id.clone());
            if self.copias.desvios.contains_key(&k) || self.copias.nao_ap.contains(&p.id) { continue }
            let Some(s) = self.saida.as_ref().or(self.copias.alvo.as_ref()) else { return };
            let l = s.leitor(40);
            let k2 = k.clone();
            let r = (|| { let vol = unsafe { super::aparelhos::abrir(&p.id)?.Activate(CLSCTX_ALL, None)? }; Ok(Desvio { _e: Entrada::abrir(&p, lado == 0, None, Escutas::com(l.clone()), Box::new(move |_| super::fazer(move |m| { m.copias.desvios.remove(&k2); })))?, l: l.clone(), vol, som: lado == 0 }) })();
            match r { Ok(d) => { d.volume(); self.copias.desvios.insert(k, d); } Err::<_, windows::core::Error>(e) => { s.remover(&l); log(format!("bypass {}: {e}", p.nome)); self.copias.nao_ap.insert(p.id); } }
        }
        self.publicar_desvios();
    }
    fn publicar_desvios(&self) { SITUACAO.lock().unwrap().desvios = self.copias.desvios.keys().map(|k| k.1.clone()).collect() }
    /// The device's own fader also moves its bypass (10 times a second).
    pub fn volume_desvios(&self) { for d in self.copias.desvios.values() { d.volume() } }
}
impl Desvio {
    /// A mic arrives with its volume already applied; the sound of an output arrives before it.
    fn volume(&self) { unsafe { if self.som { self.l.volume.por(self.vol.GetMasterVolumeLevelScalar().unwrap_or(1.)) } self.l.mudo.store(self.vol.GetMute().is_ok_and(|m| m.as_bool()), Relaxed) } }
}
impl Copias {
    fn vivas(&self) {
        let v: Vec<String> = self.mic.values().map(|f| chave("mic", &f.x)).chain(self.clones.iter().map(|(k, f)| chave(&k.1, &f.x))).collect();
        let mut g = VIVAS.lock().unwrap();
        if *g != v { *g = v; drop(g); MESA.fazer(|_| {}) }
    }
}
fn copiar(pid: u32, ap: &str, x: &str, l: &Arc<Leitor>, nivelar: bool) -> Option<Copia> {
    let (a, b) = (ap.to_string(), x.to_string());
    Copia::abrir(pid, l.clone(), Box::new(move || ganho(&a, &b)), nivelar, None).inspect_err(|e| log(format!("copiar {x} ({pid}) para {ap}: {e}"))).ok()
}
