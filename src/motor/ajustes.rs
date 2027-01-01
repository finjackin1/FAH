//! Saved settings -> what the sound threads use.
use super::{MIC, SOM};
use crate::{base::{estado, num, sim}, filtro::{Banda, Tipo}, som::equalizador::Ajuste};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// "B" of the A/B button: that side plays with its equalizer off.
pub static ORIGINAL: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
pub const EQ: [&str; 2] = ["eq2", "eqmic"];

pub fn tipo(t: &Value) -> Tipo { match t.as_str() { Some("grave") => Tipo::Grave, Some("agudo") => Tipo::Agudo, Some("pb") => Tipo::PassaBaixa, Some("pa") => Tipo::PassaAlta, _ => Tipo::Pico } }
/// Screen state -> equalizer and limiter ceiling (0 = off). Far-off values from a broken file are held to sane limits.
pub fn ler_eq(v: &Value) -> (Ajuste, f64) {
    let n = |o: &Value, k: &str, p: f64| num(&o[k], p);
    let banda = |t, f: f64, q: f64, g: f64, on| Banda { t, f: f.clamp(10., 22000.), g: g.clamp(-30., 30.), q: q.clamp(0.05, 20.), on };
    let vazio = vec![];
    let lista = |v: &'_ Value| v.as_array().unwrap_or(&vazio).clone();
    let bandas = if v["modo"].as_str() != Some("param") { let g = lista(&v["g"]); Ajuste::barras(&std::array::from_fn(|i| g.get(i).map_or(0., |x| num(x, 0.)).clamp(-30., 30.))) }
        else { lista(&v["bandas"]).iter().map(|b| banda(tipo(&b["t"]), n(b, "f", 1000.), n(b, "q", 1.), n(b, "g", 0.), sim(&b["on"], true))).collect() };
    // autoeq: {on, pre, b: [[type, Hz, Q, dB]]} = headphone correction with its own preamp
    let aq = &v["autoeq"];
    let on = sim(&aq["on"], false) && aq["b"].is_array();
    let correcao = if on { lista(&aq["b"]).iter().filter(|b| matches!(b[0].as_str(), Some("grave" | "agudo" | "pico"))).map(|b| banda(tipo(&b[0]), num(&b[1], 1000.), num(&b[2], 1.), num(&b[3], 0.), true)).collect() } else { vec![] };
    (Ajuste { pre: n(v, "pre", 0.).clamp(-24., 24.), graves: n(v, "bass", 0.).clamp(-15., 15.), agudos: n(v, "treble", 0.).clamp(-15., 15.), bandas, correcao, correcao_pre: if on { n(aq, "pre", 0.).clamp(-30., 30.) } else { 0. } }, n(v, "teto", 0.).clamp(-30., 0.))
}
/// Pushes one side's equalizer state to the sound.
pub fn eq(lado: usize, v: &Value) {
    let (mut a, teto) = ler_eq(v);
    let ligado = lado == 0 || sim(&estado("ligado")["eqmic"], true);
    if ORIGINAL[lado].load(Relaxed) { a.bandas.clear(); a.correcao.clear(); (a.correcao_pre, a.graves, a.agudos) = (0., 0., 0.) }
    if !ligado { a = Ajuste::default() }
    let pre = a.pre_db() as f32;
    if lado == 0 { SOM.teto.por(teto as f32); SOM.esp.pre.por(pre); *SOM.eq.lock().unwrap() = Some(a) }
    else { MIC.teto.por(if teto < 0. { teto as f32 } else { -1. }); MIC.esp_eq.pre.por(pre); *MIC.eq.lock().unwrap() = Some(a) }
}
/// Room for the equalizer, chosen in Ajustes: 6 dB until the user says otherwise.
pub const FOLGAS: [i32; 5] = [0, -3, -6, -9, -12];
pub fn folga() -> i32 { let v = num(&estado("cfg")["folga"], -6.); FOLGAS.into_iter().min_by_key(|f| ((f64::from(*f) - v).abs() * 10.) as i64).unwrap_or(-6) }
/// Switches ("ligado") and voice tools ("vm").
pub fn chaves() {
    let (l, vm) = (estado("ligado"), estado("vm"));
    let eqm = sim(&l["eqmic"], true);
    SOM.folga.por(folga() as f32);
    SOM.d3.store(sim(&l["som71"], true), Relaxed);
    MIC.ruido.store(sim(&l["ruido"], true), Relaxed);
    MIC.corte.store(eqm && sim(&vm["corte"], true), Relaxed);
    MIC.sss.por(if eqm { (num(&vm["sss"], 40.) / 100.).clamp(0., 1.) as f32 } else { 0. });
}
pub fn aplicar_tudo() { chaves(); for l in 0..2 { eq(l, &estado(EQ[l])) } }

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;
    #[test] fn le_o_estado_da_tela() {
        let (a, t) = ler_eq(&json!({ "modo": "param", "pre": -99, "bandas": [{ "t": "pa", "f": 5, "g": 3.5, "q": 0.7, "on": 0 }], "teto": -6, "autoeq": { "on": true, "pre": -4.7, "b": [["grave", 105, 0.7, -1.6], ["x", 1, 1, 1]] } }));
        assert_eq!((a.pre, a.bandas[0], t, a.correcao.len(), a.correcao_pre), (-24., Banda { t: Tipo::PassaAlta, f: 10., g: 3.5, q: 0.7, on: false }, -6., 1, -4.7));
        let (a, t) = ler_eq(&Value::Null); assert_eq!((a.bandas.len(), t), (10, 0.));
        let (a, _) = ler_eq(&json!({ "g": [1, 2], "autoeq": { "on": false, "pre": -9, "b": [["pico", 1, 1, 1]] } })); assert_eq!((a.bandas[1].g, a.bandas[2].g, a.correcao_pre, a.correcao.len()), (2., 0., 0., 0));
    }
}
