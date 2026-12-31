//! Virtual cables found by driver name (the user may rename "Line 1"). VAC, VB-CABLE and Voicemeeter (recorded as loopback).
use super::aparelhos::{DESLIGADO, LIGADO, Ponta, listar, simulado, visivel};
use crate::base::log;
use std::{sync::mpsc, time::Duration};
use windows::{Win32::{Media::Audio::DEVICE_STATE_UNPLUGGED, System::Services::*}, core::w};

/// `tocar` = what programs play into; `captar` = what is recorded from it (loopback: the same endpoint).
#[derive(Clone, Debug, PartialEq)]
pub struct Cabo { pub marca: &'static str, pub tocar: Ponta, pub captar: Ponta, pub loopback: bool }
pub const VAC: &str = "Virtual Audio Cable";
impl Cabo { pub fn vac(&self) -> bool { self.marca == VAC } }

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Estado { #[default] Falta, Desativado, Servico, Achou }
/// `desligados` = sides to turn on (state Desativado), `ids` = their endpoints.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Achado { pub estado: Estado, pub cabo: Option<Cabo>, pub marca: Option<&'static str>, pub desligados: Vec<String>, pub ids: Vec<String>, /** no VAC at all: VAC Lite may be installed for the mic */ pub pode_lite: bool }

pub fn familia(inter: &str) -> Option<&'static str> {
    let n = inter.to_lowercase();
    if n.contains("virtual audio cable") { Some(VAC) } else if n.contains("vb-audio") && n.contains("cable") { Some("VB-CABLE") } else if n.contains("voicemeeter") { Some("Voicemeeter") } else { None }
}
/// VAC Lite by name (whole word: "Satellite" is not it).
pub fn lite(nome: &str) -> bool { nome.split(|c: char| !c.is_alphanumeric()).any(|p| p.eq_ignore_ascii_case("lite")) }
/// "CABLE In 16ch" (VB-CABLE Pack45): an extra side with no pair, hidden.
fn sobra(p: &Ponta) -> bool { familia(&p.inter) == Some("VB-CABLE") && { let d = p.desc().to_lowercase(); d.contains("16ch") || d.contains("16 ch") } }
/// One VAC line only = Lite: stereo and one client, so with another cable around the sound goes to that one.
fn vac_lite(v: &[Ponta]) -> bool { v.iter().filter(|p| p.saida && familia(&p.inter) == Some(VAC)).count() == 1 }

const PREF_SOM: [(&str, &str); 2] = [("Saída", "Saída -_NS"), ("Line 1", "Line 1")];
const PREF_MIC: [(&str, &str); 3] = [("Entrada -_NS", "Entrada"), ("Line 2", "Line 2"), ("CABLE-A Input", "CABLE-A Output")];

fn par(marca: &'static str, v: &[&Ponta], pref: &[(&str, &str)]) -> Option<Cabo> {
    let (toc, cap): (Vec<&Ponta>, Vec<&Ponta>) = v.iter().partition(|p| p.saida);
    let novo = |t: &Ponta, c: &Ponta| Some(Cabo { marca, tocar: t.clone(), captar: c.clone(), loopback: t.id == c.id });
    let ini = |t: &str, i: &str| t.to_lowercase().starts_with(&i.to_lowercase());
    if marca == "Voicemeeter" {
        let t = toc.iter().find(|p| ini(p.desc(), "Voicemeeter Input")).or_else(|| toc.iter().find(|p| p.desc().to_lowercase().contains("input"))).or(toc.first())?;
        return novo(t, t);
    }
    for (pt, pc) in pref {
        if let Some((t, c)) = toc.iter().find(|p| p.desc() == *pt).and_then(|t| cap.iter().find(|c| c.desc() == *pc && c.inter == t.inter).map(|c| (t, c))) { return novo(t, c) }
    }
    for t in &toc {                                                  // "CABLE Input" <-> "CABLE Output"; "Line 2" <-> "Line 2"
        let alvo = t.desc().replace("Input", "Output");
        if let Some(c) = cap.iter().find(|c| c.inter == t.inter && c.desc().eq_ignore_ascii_case(&alvo)).or_else(|| cap.iter().find(|c| c.inter == t.inter && ini(c.desc(), t.desc()))) { return novo(t, c) }
    }
    for t in &toc {                                                  // renamed line: the only pair of its driver
        let cs: Vec<_> = cap.iter().filter(|c| c.inter == t.inter).collect();
        if cs.len() == 1 && toc.iter().filter(|x| x.inter == t.inter).count() == 1 { return novo(t, cs[0]) }
    }
    None
}
fn onde(p: &Ponta) -> String { format!("{} na seção {}", p.desc(), if p.saida { "Saída" } else { "Entrada" }) }

/// Cable for the PC sound (pure choice, tested without Windows).
pub fn escolher(v: &[Ponta]) -> Achado {
    let v: Vec<&Ponta> = v.iter().filter(|p| !sobra(p)).collect();
    let mut marcas = vec![VAC, "VB-CABLE", "Voicemeeter"];
    if vac_lite(&v.iter().map(|p| (*p).clone()).collect::<Vec<_>>()) { marcas.rotate_left(1) }
    let mut off = Achado::default();
    for marca in marcas {
        let fam: Vec<&Ponta> = v.iter().copied().filter(|p| familia(&p.inter) == Some(marca)).collect();
        let ativos: Vec<&Ponta> = fam.iter().copied().filter(|p| p.estado == LIGADO).collect();
        if let Some(c) = par(marca, &ativos, &PREF_SOM) { return Achado { estado: Estado::Achou, marca: Some(marca), cabo: Some(c), ..Default::default() } }
        if off.estado == Estado::Desativado || fam.iter().all(|p| p.estado == LIGADO) { continue }
        // installed but off: names only what is missing from one pair; ids only when FAH can turn that pair on
        let usaveis: Vec<&Ponta> = fam.iter().copied().filter(|p| p.estado == LIGADO || p.estado == DESLIGADO).collect();
        let c = par(marca, &usaveis, &PREF_SOM);
        let mut falta: Vec<&Ponta> = match &c { Some(c) => fam.iter().copied().filter(|p| p.estado != LIGADO && (p.id == c.tocar.id || p.id == c.captar.id)).collect(), None => usaveis.iter().copied().filter(|p| p.estado == DESLIGADO).collect() };
        falta.sort_by_key(|p| !p.saida); falta.truncate(2);
        off = Achado { estado: Estado::Desativado, marca: Some(marca), ids: if c.is_some() { falta.iter().map(|p| p.id.clone()).collect() } else { vec![] }, desligados: falta.iter().map(|p| onde(p)).collect(), ..Default::default() };
    }
    off
}
/// A second pair for the clean voice, never the one the sound uses.
pub fn escolher_mic(v: &[Ponta], som: Option<&Cabo>) -> Achado {
    let livre = |p: &&Ponta| !sobra(p) && som.is_none_or(|c| p.id != c.tocar.id && p.id != c.captar.id);
    for desligados in [false, true] {
        for marca in [VAC, "VB-CABLE"] {
            let fam: Vec<&Ponta> = v.iter().filter(livre).filter(|p| familia(&p.inter) == Some(marca) && (p.estado == LIGADO || desligados && p.estado == DESLIGADO)).collect();
            let Some(c) = par(marca, &fam, &PREF_MIC) else { continue };
            if !desligados { return Achado { estado: Estado::Achou, marca: Some(marca), cabo: Some(c), ..Default::default() } }
            let off: Vec<&Ponta> = fam.into_iter().filter(|p| p.estado == DESLIGADO && (p.id == c.tocar.id || p.id == c.captar.id)).collect();
            return Achado { estado: Estado::Desativado, marca: Some(marca), desligados: off.iter().map(|p| onde(p)).collect(), ids: off.iter().map(|p| p.id.clone()).collect(), ..Default::default() };
        }
    }
    Achado { pode_lite: !v.iter().any(|p| familia(&p.inter) == Some(VAC)), ..Default::default() }
}

fn servico_rodando() -> bool {
    unsafe {
        let Ok(m) = OpenSCManagerW(None, None, SC_MANAGER_CONNECT) else { return true };
        let r = OpenServiceW(m, w!("Audiosrv"), SERVICE_QUERY_STATUS).map(|s| { let mut e = SERVICE_STATUS::default(); let ok = QueryServiceStatus(s, &mut e).is_err() || e.dwCurrentState == SERVICE_RUNNING; let _ = CloseServiceHandle(s); ok });
        let _ = CloseServiceHandle(m);
        r.unwrap_or(true)
    }
}
/// Every endpoint of both sides; None = the Windows sound service did not answer in 3 s (it can hang).
pub fn pontas() -> Option<Vec<Ponta>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let todos = LIGADO | DESLIGADO | DEVICE_STATE_UNPLUGGED.0;
        let r = servico_rodando().then(|| listar(true, todos).and_then(|mut a| { a.extend(listar(false, todos)?); Ok(a) }).ok()).flatten();
        let _ = tx.send(r);
    });
    rx.recv_timeout(Duration::from_secs(3)).ok().flatten()
}
pub fn detectar() -> Achado {
    let Some(v) = pontas() else { return Achado { estado: Estado::Servico, ..Default::default() } };
    if simulado(true).is_none() { for p in v.iter().filter(|p| p.estado == LIGADO && sobra(p)) { log(format!("cabo: escondeu {}: {:?}", p.nome, visivel(&p.id, false).is_ok())) } }
    escolher(&v)
}
pub fn detectar_mic(som: Option<&Cabo>) -> Achado { pontas().map_or(Achado { estado: Estado::Servico, ..Default::default() }, |v| escolher_mic(&v, som)) }

#[cfg(test)]
mod testes {
    use super::*;
    fn p(desc: &str, inter: &str, saida: bool, estado: u32) -> Ponta { Ponta { id: format!("{desc}|{inter}|{saida}"), nome: format!("{desc} ({inter})"), inter: inter.into(), saida, estado, padrao: false } }
    fn vac(l: &str, e: u32) -> [Ponta; 2] { [p(l, VAC, true, e), p(l, VAC, false, e)] }
    #[test] fn acha_os_dois_cabos() {
        let v: Vec<Ponta> = vac("Line 1", 1).into_iter().chain(vac("Line 2", 1)).collect();
        let a = escolher(&v); assert_eq!(a.cabo.as_ref().unwrap().tocar.desc(), "Line 1");
        assert_eq!(escolher_mic(&v, a.cabo.as_ref()).cabo.unwrap().captar.desc(), "Line 2");
    }
    #[test] fn nomes_do_fah_vem_primeiro() {
        let v = [p("Line 1", VAC, true, 1), p("Line 1", VAC, false, 1), p("Saída", VAC, true, 1), p("Saída -_NS", VAC, false, 1)];
        assert_eq!(escolher(&v).cabo.unwrap().captar.desc(), "Saída -_NS");
    }
    #[test] fn um_lado_desligado() {
        let mut v = vac("Line 1", 1).to_vec(); v[1].estado = DESLIGADO; v.extend(vac("Line 2", DESLIGADO));
        let a = escolher(&v); assert_eq!((a.estado, a.ids.len(), a.desligados[0].as_str()), (Estado::Desativado, 1, "Line 1 na seção Entrada"));
        assert_eq!(escolher_mic(&vac("Line 2", DESLIGADO), None).ids.len(), 2);
    }
    #[test] fn lite_cede_o_som_ao_outro_cabo() {
        let mut v = vac("Line 1", 1).to_vec(); v.extend([p("CABLE Input", "VB-Audio Virtual Cable", true, 1), p("CABLE Output", "VB-Audio Virtual Cable", false, 1), p("CABLE In 16ch", "VB-Audio Virtual Cable", true, 1)]);
        let a = escolher(&v); assert_eq!(a.marca, Some("VB-CABLE")); assert_eq!(escolher_mic(&v, a.cabo.as_ref()).marca, Some(VAC));
    }
    #[test] fn sem_cabo_e_voicemeeter() {
        assert_eq!(escolher(&[p("Alto-falantes", "Realtek", true, 1)]).estado, Estado::Falta);
        assert!(escolher_mic(&[], None).pode_lite);
        assert!(escolher(&[p("Voicemeeter Input", "VB-Audio Voicemeeter VAIO", true, 1)]).cabo.unwrap().loopback);
        assert!(lite("Virtual Audio Cable Lite") && !lite("Satellite"));
    }
}
