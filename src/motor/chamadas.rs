//! Call programs play straight on the real output, outside FAH (centered voice, no room): pinned like a Mixer pin while FAH plays.
use super::{Motor, aparelhos::prender, mesa::MESA, programa::{base, processos}};
use crate::base::{self as guarda, log};
use serde_json::json;
use std::collections::HashSet;

const CHAMADAS: [&str; 14] = ["discord", "discordptb", "discordcanary", "teamspeak", "ts3client_win64", "slack", "teams", "ms-teams", "zoom", "skype", "whatsapp", "whatsapp.root", "telegram", "signal"];
const ARQ: &str = "chamadas-presas.json";
pub fn e_chamada(x: &str) -> bool { CHAMADAS.iter().any(|c| c.eq_ignore_ascii_case(x)) }
/// Programs the user pinned in the Mixer keep their device.
pub fn fixado(x: &str) -> bool { MESA.fixos.lock().unwrap().iter().any(|f| f.lado == "som" && base(&f.x).eq_ignore_ascii_case(base(x))) }

#[derive(Default)]
pub struct Chamadas { presas: std::collections::HashMap<u32, String>, recusadas: HashSet<u32> }

impl Motor {
    /// Also right before Windows moves to the cable: a call already open changes device only on that move, not on the pin.
    pub fn prender_chamadas(&mut self, id: &str) {
        let ps: Vec<_> = processos().into_iter().filter(|p| e_chamada(&p.2) && !fixado(&p.2)).collect();
        let c = &mut self.chamadas;
        let antes = c.presas.len();
        c.presas.retain(|pid, _| ps.iter().any(|p| p.0 == *pid)); c.recusadas.retain(|pid| ps.iter().any(|p| p.0 == *pid));
        let mut mudou = c.presas.len() != antes;
        for (pid, _, _) in ps {
            if c.recusadas.contains(&pid) || c.presas.get(&pid).is_some_and(|d| d == id) { continue }
            if prender(pid, true, Some(id)).is_ok() { c.presas.insert(pid, id.into()); mudou = true } else { c.recusadas.insert(pid); }
        }
        if mudou { gravar(c.presas.keys().copied()) }
    }
    pub fn soltar_chamadas(&mut self) { if !self.chamadas.presas.is_empty() { soltar(self.chamadas.presas.drain().map(|p| p.0).collect()) } }
}
fn gravar(v: impl Iterator<Item = u32>) { let _ = guarda::gravar(&guarda::dados(ARQ), &json!(v.collect::<Vec<_>>()).to_string()); }
fn soltar(pids: Vec<u32>) {
    let ps = processos();
    for pid in &pids { if ps.iter().any(|p| p.0 == *pid && e_chamada(&p.2) && !fixado(&p.2)) { let _ = prender(*pid, true, None); } }
    let _ = std::fs::remove_file(guarda::dados(ARQ));
}
/// Guardian or next start: FAH died with calls pinned.
pub fn soltar_orfas() { if let Some(v) = guarda::ler_json(&guarda::dados(ARQ)) { let p: Vec<u32> = serde_json::from_value(v).unwrap_or_default(); log(format!("chamadas soltas: {}", p.len())); soltar(p) } }
