//! FAH turns on only the cable sides it uses and turns the same ones off again: on exit, after a crash (guardian), or when a side is
//! switched off. A cable that was already on before FAH is never touched; one still being the Windows default never goes off.
use super::{ENCERRANDO, Motor, aparelhos::{DESLIGADO, LIGADO, Ponta, abrir, definir_papel, e_padrao, listar, padrao_papel, reais, visivel}, cabos::{self, Achado, Cabo, Estado}, direto, mudar, simulando, surround, tela};
use crate::base::{self, log};
use serde_json::json;
use std::{sync::atomic::Ordering::Relaxed, time::Duration};

const ARQ: &str = "cabos-ligados.json";
fn listados() -> Vec<String> { base::ler_json(&base::dados(ARQ)).map(|v| base::textos(&v)).unwrap_or_default() }
fn gravar(v: Vec<String>) { let a = base::dados(ARQ); if v.is_empty() { let _ = std::fs::remove_file(a); } else { let _ = base::gravar(&a, &json!(v).to_string()); } }
/// true = off now.
fn desligar(id: &str) -> bool {
    if e_padrao(id) { log("cabo ficou ligado: ainda é padrão do Windows"); return false }
    visivel(id, false).inspect_err(|e| log(format!("cabo não desligou: {e}"))).is_ok()
}
pub fn desligar_orfaos() { let v = listados(); if !v.is_empty() && !simulando() { gravar(v.into_iter().filter(|id| !desligar(id)).collect()) } }
fn ativo(id: &str) -> bool { abrir(id).and_then(|d| unsafe { d.GetState() }).is_ok_and(|s| s.0 == LIGADO) }
fn pausa(ms: u64) { std::thread::sleep(Duration::from_millis(ms)) }

impl Motor {
    pub fn adotar_ligados(&mut self) { if !simulando() { self.ligados.extend(listados()) } }
    pub fn fah_ligou(&self, id: &str) -> bool { self.ligados.contains(id) }
    pub fn desligar_ligados(&mut self) { if simulando() || self.ligados.is_empty() { return } self.ligados.retain(|id| !desligar(id)); gravar(self.ligados.iter().cloned().collect()) }

    /// Turns on the sides that are off and waits for Windows. On failure the first answer stays, so the screen names the side.
    fn ligar_par(&mut self, a: Achado, detectar: impl Fn() -> Achado) -> Achado {
        if simulando() || a.desligados.is_empty() || a.ids.is_empty() || !matches!(a.estado, Estado::Desativado | Estado::Achou) { return a }
        let k = a.ids.join(",");
        if self.recusados.contains(&k) { return a }
        self.ligados.extend(a.ids.iter().cloned());
        gravar(self.ligados.iter().cloned().collect());                       // written first: a crash still gets them off
        if a.ids.iter().all(|id| visivel(id, true).inspect_err(|e| log(format!("cabo não ligou: {e}"))).is_ok()) {
            for _ in 0..6 { pausa(250); let b = detectar(); if let Some(c) = &b.cabo && b.desligados.is_empty() { log(format!("ligado para usar: {}", if c.placa() { &c.captar.nome } else { &c.tocar.nome })); return b } }
        }
        self.recusados.insert(k);
        a
    }
    /// Cable check of the sound side.
    pub fn conferir_cabo(&mut self) -> Achado {
        let a = if direto::escolhido() && !tela::em_uso() { Achado::default() } else { self.ligar_par(cabos::detectar(), cabos::detectar) };
        if tela::em_uso() && a.estado != Estado::Servico && !a.cabo.as_ref().is_some_and(Cabo::tela) { tela::soltar() }          // the monitor is gone
        // no cable, or one Windows does not let FAH turn on: the sound goes without it
        if a.estado != Estado::Servico { direto::SOZINHO.store(!simulando() && a.estado != Estado::Achou, Relaxed) }
        if direto::sem_cabo() {
            let a = Achado { estado: Estado::Achou, marca: Some(direto::MARCA), ..Default::default() };
            self.cabo = None;
            mudar(|s| { s.sem71 = Some("Sem cabo, o som é estéreo e o Som 3D parte dele. O 7.1 liga sozinho em jogos que mandam 7.1, se o PC tiver outra saída de som sem uso.".into()); s.cabo = Some(a.clone()) });
            return a
        }
        let nome = |c: &Option<Cabo>| c.as_ref().map(|c| c.tocar.nome.clone());
        if nome(&a.cabo) != nome(&self.cabo) || a.cabo.is_none() { log(format!("cabo: {:?} {}", a.estado, nome(&a.cabo).unwrap_or_default())) }
        self.cabo = a.cabo.clone();
        mudar(|s| { s.cabo = Some(a.clone()); if tela::em_uso() { s.sem71 = None } });
        a
    }
    pub fn achar_cabo_mic(&mut self) -> Option<Cabo> {
        let som = self.cabo.clone();
        // one that Windows does not turn on gives way to the next
        let mut cabo = None;
        for _ in 0..3 {
            let (s, r) = (som.clone(), self.recusados.clone());
            let a = self.ligar_par(cabos::detectar_mic(som.as_ref(), &r), move || cabos::detectar_mic(s.as_ref(), &r));
            cabo = a.cabo;
            if cabo.is_some() || a.ids.is_empty() { break }
        }
        let ok = cabo.is_some();
        mudar(|s| s.sem_cabo_mic = !ok);
        cabo
    }
    /// Real devices of one side; with none on, the one used last (or any) that is disabled in Windows is turned on.
    pub fn acordar_reais(&mut self, saida: bool) -> Vec<Ponta> {
        let l = reais(saida).unwrap_or_default();
        if !l.is_empty() || simulando() { return l }
        let hist = base::textos(&base::estado(if saida { "saidaHist" } else { "micHist" }));
        let mut off: Vec<Ponta> = listar(saida, DESLIGADO).unwrap_or_default().into_iter().filter(|p| !p.cabo() && !super::placa::mixagem(p) && !self.recusados.contains(&p.id)).collect();
        off.sort_by_key(|p| hist.iter().position(|n| *n == p.nome).unwrap_or(usize::MAX));
        for p in off {
            self.ligados.insert(p.id.clone());
            gravar(self.ligados.iter().cloned().collect());
            if visivel(&p.id, true).is_ok() { for _ in 0..6 { pausa(250); let l = reais(saida).unwrap_or_default(); if !l.is_empty() { log(format!("aparelho ligado para usar: {}", p.nome)); return l } } }
            self.recusados.insert(p.id);
        }
        vec![]
    }
    /// Turns on an output for FAH's own use. Windows may jump to it: each role stays where it was.
    pub fn acordar_saida(&mut self, p: &Ponta) -> bool {
        let antes: Vec<_> = (0..3).map(|i| padrao_papel(true, i)).collect();
        self.ligados.insert(p.id.clone());
        gravar(self.ligados.iter().cloned().collect());
        if visivel(&p.id, true).is_err() { return false }
        let ok = (0..8).any(|_| { pausa(250); ativo(&p.id) });
        for (i, a) in antes.iter().enumerate() { if let Some(a) = a && padrao_papel(true, i as i32).as_ref() != Some(a) { let _ = definir_papel(a, true, i as i32); } }
        if ok { log(format!("aparelho ligado para usar: {}", p.nome)) }
        ok
    }
    /// Off again now, not only on exit.
    pub fn desligar_lado(&mut self, id: &str) { if self.ligados.contains(id) && desligar(id) { self.ligados.remove(id); gravar(self.ligados.iter().cloned().collect()) } }
    pub fn estacionar(&mut self, lado: &'static str, c: Option<Cabo>) {
        let Some(c) = c.filter(|c| !c.loopback) else { return };
        if ENCERRANDO.load(Relaxed) || simulando() { return }
        let ids: Vec<String> = [c.tocar.id, c.captar.id].into_iter().filter(|id| self.fah_ligou(id)).collect();
        if ids.is_empty() { return }
        for id in &ids { desligar(id); }
        self.parados.insert(lado, ids);
    }
    pub fn desestacionar(&mut self, lado: &str) {
        let Some(ids) = self.parados.remove(lado) else { return };
        for id in &ids { let _ = visivel(id, true); }
        for _ in 0..12 { if ids.iter().all(|id| ativo(id)) { return } pausa(250) }
        log(format!("cabo do {lado} não voltou a tempo"));
    }

    /// Cable always in 7.1, checked before FAH opens it (nothing plays through it yet). A refused question is not asked again at start.
    pub fn garantir71(&mut self, c: &Cabo) {
        let m = surround::motivo(c);
        let mut falta = m.clone();
        if m.is_none() && !surround::pronto(c) && !simulando() {
            if base::texto("cabo71falhou").as_deref() == Some(&c.tocar.id) { falta = Some(surround::SEM_ADMIN.into()) } else {
                self.aviso("O FAH está colocando o cabo em 7.1. Se o Windows pedir permissão, aceite.");
                let r = surround::ligar(c);
                log(format!("cabo 7.1: {r:?}"));
                if r.is_ok() { base::salvar("cabo71falhou", serde_json::Value::Null) } else if r.as_ref().is_err_and(|e| e == surround::SEM_ADMIN) { base::salvar("cabo71falhou", c.tocar.id.clone()) }
                falta = r.err();
            }
        }
        mudar(|s| s.sem71 = falta);
    }
    /// Button on the 3D card: asks again.
    pub fn tentar71(&mut self) {
        base::salvar("cabo71falhou", serde_json::Value::Null);
        let tinha = self.entrada.is_some();
        self.fechar_som();
        if tinha { if let Some(c) = self.cabo.clone().filter(Cabo::vac) { self.garantir71(&c) } self.ligar(true); } else { self.ligar(false); }
    }
}
