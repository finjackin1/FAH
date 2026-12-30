//! Ctrl+Z / Ctrl+Y for every saved setting, back to the moment FAH opened. A whole drag is one step.
use crate::app::app;
use fah::{base::{estado, salvar}, motor::ajustes};
use serde_json::Value;
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};

const CHAVES: [&str; 5] = ["eq2", "eqmic", "ligado", "vm", "cfg"];
/// Not settings: chosen band, search history
const SOLTAS: [&str; 3] = ["sel", "aqBuscas", "aqRecentes"];
const ESPERA: Duration = Duration::from_millis(350);

#[derive(Default)]
struct Hist { passos: Vec<Value>, i: usize, mexeu: bool, baixo: bool, pend: Option<(Value, Instant)> }
pub struct Desfazer(RefCell<Hist>);

fn foto() -> Value { Value::Object(CHAVES.iter().map(|k| { let mut v = estado(k); if let Some(o) = v.as_object_mut() { for s in SOLTAS { o.shift_remove(s); } } (k.to_string(), v) }).collect()) }

impl Desfazer {
    pub fn novo() -> Rc<Self> { Rc::new(Self(RefCell::new(Hist { passos: vec![foto()], ..Default::default() }))) }
    /// First click or key: from here on changes are steps (what FAH sets by itself while opening is not).
    pub fn mexeu(&self, baixo: Option<bool>) { self.olhar(); let mut h = self.0.borrow_mut(); h.mexeu = true; if let Some(b) = baixo { h.baixo = b } }
    /// ~8 times a second.
    pub fn olhar(&self) {
        let f = foto();
        let mut h = self.0.borrow_mut();
        if !h.mexeu { h.passos[0] = f; return }
        let i = h.i;
        if h.passos[i] == f { h.pend = None; return }
        match &h.pend { Some((p, _)) if *p != f => h.pend = Some((f, Instant::now())), None => h.pend = Some((f, Instant::now())), Some((_, t)) => if !h.baixo && t.elapsed() >= ESPERA { h.fecha() } }
    }
    fn por(&self, antes: &Value) {
        let v = { let h = self.0.borrow(); h.passos[h.i].clone() };
        for k in CHAVES {
            if v[k] == antes[k] { continue }
            let (mut novo, agora) = (v[k].clone(), estado(k));
            if let Some(o) = novo.as_object_mut() { for s in SOLTAS { if let Some(x) = agora.get(s) { o.insert(s.into(), x.clone()); } } }
            salvar(k, novo);
        }
        ajustes::chaves();
        app(|a| a.desfeito(&["eq2", "eqmic"].map(|k| v[k] != antes[k])));
    }
    pub fn desfaz(&self) {
        let antes = { let mut h = self.0.borrow_mut(); if h.baixo { return } h.fecha_ja(foto()); if h.i == 0 { drop(h); return app(|a| a.recado("Já está como quando o FAH abriu")) } h.i -= 1; h.passos[h.i + 1].clone() };
        self.por(&antes);
        let i = self.0.borrow().i;
        app(|a| a.recado(if i > 0 { "Desfeito" } else { "Desfeito · de volta ao início" }));
    }
    pub fn refaz(&self) {
        let antes = { let mut h = self.0.borrow_mut(); if h.baixo { return } h.fecha_ja(foto()); if h.i + 1 >= h.passos.len() { drop(h); return app(|a| a.recado("Nada para refazer")) } h.i += 1; h.passos[h.i - 1].clone() };
        self.por(&antes);
        app(|a| a.recado("Refeito"));
    }
}
impl Hist {
    fn fecha(&mut self) { if let Some((f, _)) = self.pend.take() { self.passos.truncate(self.i + 1); self.passos.push(f); if self.passos.len() > 300 { self.passos.remove(0); } self.i = self.passos.len() - 1 } }
    fn fecha_ja(&mut self, f: Value) { if self.passos[self.i] != f { self.pend = Some((f, Instant::now())); self.fecha() } else { self.pend = None } }
}
