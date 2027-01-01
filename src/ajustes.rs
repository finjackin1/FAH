//! Ajustes screen: updates, start with Windows, hotkeys.
use crate::{Aju, Atalho, Janela, atualiza::{self, Estado}, sistema};
use fah::{base::{estado, hora, salvar, salvar_em, sim, texto}, motor::ajustes::{FOLGAS, chaves, folga}};
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, winit_030::winit::{event::{ElementState, KeyEvent}, keyboard::{KeyCode, ModifiersState, PhysicalKey}}};
use std::{cell::RefCell, rc::Rc};

/// Action, full name, short name.
const ACOES: [(&str, &str, &str); 5] = [("ligar", "Ligar / desligar o som e o mic", "Ligar / desligar"), ("mic", "Microfone no mudo", "Mic no mudo"), ("segurar", "Segurar para o mic ficar mudo", "Segurar p/ mudo"),
    ("preset", "Próximo preset do EQ", "Próximo preset"), ("abrir", "Abrir o FAH", "Abrir o FAH")];

#[derive(Default)]
struct Nova { acao: Option<usize>, a: String, k: String, parcial: String, msg: &'static str, grava: i32 }
impl Nova {
    fn segurar(&self) -> bool { self.acao == Some(2) }
    fn pronta(&self) -> bool { self.acao.is_some() && !self.k.is_empty() && (!self.a.is_empty() || self.segurar()) }
}
pub struct Ajustes { ui: slint::Weak<Janela>, n: RefCell<Nova> }

/// Name of a key by its place on the keyboard (same names in every layout).
pub fn nome_tecla(k: &PhysicalKey) -> Option<String> {
    let PhysicalKey::Code(c) = k else { return None };
    let d = format!("{c:?}");
    Some(if let Some(l) = d.strip_prefix("Key") { l.into() } else if let Some(n) = d.strip_prefix("Digit") { n.into() }
        else if let Some(n) = d.strip_prefix("Numpad").filter(|n| n.len() == 1) { format!("Num {n}") }
        else if d.len() < 4 && d.starts_with('F') && d[1..].parse::<u32>().is_ok() { d }
        else { match c { KeyCode::ArrowRight => "→", KeyCode::ArrowLeft => "←", KeyCode::ArrowUp => "↑", KeyCode::ArrowDown => "↓", KeyCode::Space => "Espaço", KeyCode::Enter => "Enter", KeyCode::Tab => "Tab", KeyCode::Insert => "Insert",
            KeyCode::Home => "Home", KeyCode::End => "End", KeyCode::PageUp => "PageUp", KeyCode::PageDown => "PageDown", _ => return None }.into() })
}
pub fn nome_mods(m: ModifiersState) -> String { [(m.control_key(), "Ctrl"), (m.alt_key(), "Alt"), (m.shift_key(), "Shift"), (m.super_key(), "Win")].iter().filter(|x| x.0).map(|x| x.1).collect::<Vec<_>>().join(" + ") }
pub fn capas(t: &str) -> ModelRc<SharedString> { ModelRc::new(VecModel::from_iter(t.split(" + ").filter(|x| !x.is_empty()).map(SharedString::from))) }

/// The action of Ajustes that already uses these keys.
pub fn dono(t: &str) -> Option<&'static str> { let a = estado("cfg")["atalhos"].clone(); ACOES.iter().find(|x| a[x.0] == t).map(|x| x.1) }
/// One combination, one use: takes it away from the actions and from the presets.
pub fn livrar_tecla(t: &str, menos: &str) {
    let mut c = estado("cfg");
    if let Some(a) = c["atalhos"].as_object_mut() { for (k, v) in a.iter_mut() { if k != menos && v == t { *v = json!("") } } }
    salvar("cfg", c);
}

impl Ajustes {
    pub fn novo(ui: &Janela) -> Rc<Self> {
        let mut c = estado("cfg");
        if !c.is_object() { c = json!({}) }
        if !c["atalhos"].is_object() { c["atalhos"] = json!({}) }
        for a in ACOES { if !c["atalhos"][a.0].is_string() { c["atalhos"][a.0] = json!("") } }
        salvar("cfg", c);
        let s = Rc::new(Self { ui: ui.as_weak(), n: RefCell::default() });
        let t = ui.global::<Aju>();
        t.set_acoes(ModelRc::new(VecModel::from_iter(ACOES.iter().map(|a| SharedString::from(a.1)))));
        macro_rules! liga { ($on:ident, |$r:ident $(, $a:ident)*| $f:expr) => { { let $r = s.clone(); t.$on(move |$($a),*| { $f; $r.pintar() }) } } }
        fn troca(k: &str, padrao: bool) { salvar_em("cfg", k, !sim(&estado("cfg")[k], padrao)) }
        liga!(on_auto, |r| troca("autoAtualizar", true));
        liga!(on_muda_inicio, |r| { troca("inicio", false); aplicar_inicio() });
        liga!(on_muda_rapido, |r| { troca("inicioRapido", false); aplicar_inicio() });
        liga!(on_procurar, |r| if let Estado::Pronta(_) = atualiza::situacao() { atualiza::instalar() } else { atualiza::procurar(false) });
        liga!(on_o_que_mudou, |r| sistema::abrir(atualiza::NOTAS));
        liga!(on_muda_roda, |r| { troca("rodaBarra", true); crate::barra::ligar() });
        t.set_folgas(ModelRc::new(VecModel::from_iter(FOLGAS)));
        liga!(on_muda_folga, |r, v| { salvar_em("cfg", "folga", v); chaves() });
        t.on_guia(|| crate::app::app(|a| a.guia.abrir(a)));
        liga!(on_gravar, |r, q| { let mut n = r.n.borrow_mut(); (n.grava, n.msg) = (q, ""); n.parcial.clear(); if q == 1 { n.a.clear() } else { n.k.clear() } r.menu(false) });
        liga!(on_escolher, |r, i| { r.n.borrow_mut().acao = Some(i as usize); r.menu(false) });
        liga!(on_fora, |r| { r.parar(); r.menu(false) });
        liga!(on_guardar, |r| r.guardar());
        liga!(on_tirar, |r, id| { let mut c = estado("cfg"); c["atalhos"][id.as_str()] = json!(""); salvar("cfg", c); sistema::atalhos() });
        s.pintar();
        s
    }
    fn menu(&self, on: bool) { if let Some(ui) = self.ui.upgrade() { ui.global::<Aju>().set_menu(on) } }
    fn parar(&self) { let mut n = self.n.borrow_mut(); n.grava = 0; n.msg = ""; n.parcial.clear() }
    pub fn sair(&self) { self.parar(); self.menu(false) }
    pub fn gravando(&self) -> bool { self.n.borrow().grava != 0 }
    /// Came from "Escolher a tecla" of Cancelar ruído.
    pub fn escolher_mudo(&self) { *self.n.borrow_mut() = Nova { acao: Some(2), grava: 2, ..Default::default() }; self.pintar() }
    fn guardar(&self) {
        let n = std::mem::take(&mut *self.n.borrow_mut());
        let (true, Some(i)) = (n.pronta(), n.acao) else { *self.n.borrow_mut() = n; return };
        let t = [n.a.as_str(), n.k.as_str()].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" + ");
        livrar_tecla(&t, ACOES[i].0);
        let mut e = estado("eq2");
        if let Some(m) = e["teclas"].as_object_mut() { m.retain(|_, v| v != t.as_str()) }
        salvar("eq2", e);
        let mut c = estado("cfg"); c["atalhos"][ACOES[i].0] = json!(t); salvar("cfg", c);
        sistema::atalhos_preset(); sistema::atalhos();
    }
    /// A key while a box is recording. The first box takes only Ctrl/Alt/Shift/Win and is stored when they are released.
    pub fn tecla(&self, e: &KeyEvent, mods: ModifiersState) {
        if e.repeat { return }
        let mut n = self.n.borrow_mut();
        let (m, k) = (nome_mods(mods), nome_tecla(&e.physical_key));
        let modif = matches!(e.physical_key, PhysicalKey::Code(KeyCode::ControlLeft | KeyCode::ControlRight | KeyCode::AltLeft | KeyCode::AltRight | KeyCode::ShiftLeft | KeyCode::ShiftRight | KeyCode::SuperLeft | KeyCode::SuperRight));
        if e.state == ElementState::Released { return }
        n.msg = "";
        match e.physical_key {
            PhysicalKey::Code(KeyCode::Escape) => { n.grava = 0; n.parcial.clear() }
            PhysicalKey::Code(KeyCode::Delete | KeyCode::Backspace) if m.is_empty() => { if n.grava == 1 { n.a.clear() } else { n.k.clear() } n.parcial.clear(); n.grava = 0 }
            _ if n.grava == 1 => if k.is_some() && !modif { n.msg = "Aqui só Ctrl, Alt, Shift ou Win" },
            _ => if let Some(k) = k.filter(|_| !modif) { n.k = k; n.grava = 0 },
        }
        drop(n); self.pintar();
    }
    /// Ctrl/Alt/Shift/Win changed: the whole set counts, and it closes when all are up.
    pub fn mudou_mods(&self, m: ModifiersState) {
        let mut n = self.n.borrow_mut();
        if n.grava != 1 { return }
        let t = nome_mods(m);
        if t.len() > n.parcial.len() { n.parcial = t; n.msg = "" } else if t.is_empty() && !n.parcial.is_empty() { n.a = std::mem::take(&mut n.parcial); n.grava = if n.k.is_empty() { 2 } else { 0 } }
        drop(n); self.pintar();
    }

    pub fn pintar(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (t, c, n) = (ui.global::<Aju>(), estado("cfg"), self.n.borrow());
        t.set_automatico(sim(&c["autoAtualizar"], true)); t.set_inicio(sim(&c["inicio"], false)); t.set_rapido(sim(&c["inicioRapido"], false)); t.set_roda(sim(&c["rodaBarra"], true)); t.set_folga(folga());
        t.set_grava(n.grava); t.set_t1(capas(if n.grava == 1 { &n.parcial } else { &n.a })); t.set_t2(n.k.as_str().into()); t.set_msg(n.msg.into());
        t.set_acao(n.acao.map_or(-1, |a| a as i32)); t.set_pronto(n.pronta()); t.set_falta(n.acao.is_some() && !n.k.is_empty() && n.a.is_empty() && !n.segurar());
        let falha = sistema::falhas();
        t.set_lista(ModelRc::new(VecModel::from_iter(ACOES.iter().filter_map(|a| { let k = c["atalhos"][a.0].as_str().filter(|k| !k.is_empty())?; Some(Atalho { id: a.0.into(), nome: a.2.into(), teclas: capas(k), falha: falha.iter().any(|f| f == a.0) }) }))));
        // update card
        let v = atualiza::VERSAO;
        let quando = texto("attUlt").map(|q| { let (d, h) = q.split_once(' ').unwrap_or((&q, "")); let hoje = hora().0; if d == hoje { format!("Procurado hoje, {h}") } else { let p: Vec<&str> = d.split('-').collect(); format!("Procurado {}", p.iter().rev().copied().collect::<Vec<_>>().join("/")) } });
        let e = atualiza::situacao();
        let (tit, ver, sub, bt, ic, barra) = match &e {
            Estado::Nada => ("FAH".into(), v, quando.unwrap_or("Ainda não procurou".into()), "Procurar atualizações", 0, 0),
            Estado::Procurando => ("FAH".into(), v, "Procurando…".into(), "Procurando…", 2, 30),
            Estado::EmDia => (format!("FAH {v} em dia"), "", quando.unwrap_or_default(), "Procurar de novo", 0, 0),
            Estado::Baixando(n, p) => (format!("Baixando a {n}"), "", format!("{p}%"), "Baixando…", 2, *p as i32),
            Estado::Pronta(n) => (format!("Versão {n} pronta"), "", if fah::base::instalado() { "O FAH fecha, troca e abre de novo. Seus ajustes ficam." } else { "Esta cópia não se troca sozinha: baixe a nova no GitHub." }.into(), "Instalar e reiniciar", 1, 0),
            Estado::Erro(e) => ("Não deu para procurar".into(), "", e.clone(), "Tentar de novo", 0, 0),
        };
        t.set_titulo(tit.into()); t.set_versao(ver.into()); t.set_sub(sub.into()); t.set_botao(bt.into()); t.set_ic_botao(ic); t.set_ocupado(ic == 2); t.set_barra(barra as f32 / 100.);
        t.set_pronta(matches!(e, Estado::Pronta(_))); t.set_notas(matches!(e, Estado::Pronta(_))); t.set_em_dia(e == Estado::EmDia); t.set_erro(matches!(e, Estado::Erro(_))); t.set_pode(fah::base::instalado());
    }
}
pub fn aplicar_inicio() { let c: Value = estado("cfg"); let i = sim(&c["inicio"], false); sistema::inicio(i, i && sim(&c["inicioRapido"], false)) }

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn nomes_das_teclas() {
        let n = |c| nome_tecla(&PhysicalKey::Code(c));
        assert_eq!([n(KeyCode::KeyM), n(KeyCode::Digit7), n(KeyCode::Numpad3), n(KeyCode::F12), n(KeyCode::ArrowUp)].map(Option::unwrap), ["M", "7", "Num 3", "F12", "↑"]);
        assert_eq!((n(KeyCode::ControlLeft), n(KeyCode::NumpadAdd), n(KeyCode::Fn)), (None, None, None));
        assert_eq!(nome_mods(ModifiersState::CONTROL | ModifiersState::SHIFT), "Ctrl + Shift");
        for t in ["M", "Num 3", "F12", "↑"] { assert!(sistema::analisar(&format!("Ctrl + {t}"), false).is_some()) }
    }
}
