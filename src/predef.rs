//! Presets of the sound equalizer: what each one holds, locks to devices and programs, favorites, hotkeys, files.
//! Everything works on the saved state "eq2" (same format as the C# FAH), so any copy of the settings keeps working.
use crate::{base::{num, textos}, filtro::{Banda, HZ, Monotona, Resposta, Tipo, coef}, motor::ajustes::tipo};
use serde_json::{Map, Value, json};

pub const FABRICA: [(&str, [i32; 10]); 7] = [("Plano", [0; 10]), ("Graves+", [6, 5, 3, 1, 0, 0, 0, 0, 0, 0]), ("Voz", [-3, -2, -1, 1, 3, 4, 3, 1, 0, -1]), ("Jogo", [2, 1, 0, -1, 0, 2, 4, 5, 3, 1]),
    ("Cinema", [5, 3, 1, 0, -1, 0, 2, 3, 4, 3]), ("Rock", [4, 3, 1, -1, -2, 0, 2, 3, 4, 4]), ("Agudos+", [0, 0, 0, 0, 0, 1, 3, 5, 6, 6])];
pub const MIC: [(&str, [i32; 10]); 6] = [("Plano", [0; 10]), ("Voz clara", [-6, -4, -2, 0, 1, 2, 4, 4, 2, 0]), ("Voz de rádio", [-8, -2, 3, 2, 0, 1, 3, 2, -2, -6]),
    ("Mais grave", [2, 4, 4, 2, 0, -1, 0, 0, 0, -1]), ("Tirar abafado", [-4, -2, -3, -4, -2, 1, 3, 3, 2, 1]), ("Microfone barato", [-10, -6, -1, 1, 2, 3, 2, 1, -1, -4])];
/// Most favorites
pub const MAXF: usize = 6;
pub const MAX_BANDAS: usize = 15;
const CAMPOS: [&str; 9] = ["modo", "pre", "g", "bandas", "bass", "treble", "teto", "preset", "autoeq"];
/// What a preset can hold, each part on its own.
pub const PARTES: [(&str, &[&str]); 4] = [("eq", &["modo", "g", "bandas", "pre"]), ("tom", &["bass", "treble"]), ("lim", &["teto"]), ("aq", &["autoeq"])];
pub const EXTRAS: [&str; 3] = ["tom", "lim", "aq"];

fn campos(k: &str) -> &'static [&'static str] { PARTES.iter().find(|p| p.0 == k).map_or(&[], |p| p.1) }
fn neutro(k: &str) -> Value { match k { "tom" => json!({ "bass": 0, "treble": 0 }), "lim" => json!({ "teto": 0 }), _ => json!({ "autoeq": null }) } }
fn obj<'a>(e: &'a mut Value, k: &str) -> &'a mut Map<String, Value> { if !e[k].is_object() { e[k] = json!({}) } e[k].as_object_mut().unwrap() }
fn chaves(v: &Value) -> Vec<String> { v.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default() }
fn sobrepor(e: &mut Value, s: Value) { if let (Some(m), Value::Object(s)) = (e.as_object_mut(), s) { for (k, v) in s { m.insert(k, v); } } }
fn fabrica(n: &str) -> Option<&'static [i32; 10]> { FABRICA.iter().find(|f| f.0 == n).map(|f| &f.1) }
fn reordenar(e: &mut Value, f: impl FnOnce(&mut Vec<(String, Value)>)) { let m = obj(e, "meus"); let mut l: Vec<_> = std::mem::take(m).into_iter().collect(); f(&mut l); m.extend(l) }
/// Same content, whatever way the numbers were written (0 and 0.0).
fn igual(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| igual(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| igual(v, w))),
        _ => a == b,
    }
}

/// State of a first run, or an old one brought to today's shape (a section that was off becomes 0 dB).
pub fn arrumar(e: &mut Value, mic: bool) {
    if !e.is_object() {
        let (n, g) = if mic { MIC[1] } else { FABRICA[3] };
        *e = json!({ "modo": "grafico", "pre": 0, "g": g, "bass": 0, "treble": 0, "teto": 0, "preset": n, "sel": 0, "bandas": [{ "t": "grave", "f": 90, "g": 4, "q": 0.7, "on": 1 }, { "t": "pico", "f": 900, "g": -2, "q": 1.4, "on": 1 }, { "t": "pico", "f": 3500, "g": 3, "q": 1, "on": 1 }, { "t": "agudo", "f": 10000, "g": 2, "q": 0.7, "on": 1 }] });
    }
    sem_chaves(e);
    let lista: &[(&str, [i32; 10])] = if mic { &MIC } else { &FABRICA };
    if lista.iter().any(|f| e["preset"] == f.0) && (num(&e["bass"], 0.) != 0. || num(&e["treble"], 0.) != 0.) { if e["alvo"].as_str().is_some_and(|a| !a.is_empty()) { e["bass"] = json!(0); e["treble"] = json!(0) } else { e["preset"] = json!("") } }
    for k in ["meus", "travas", "teclas", "programas"] { obj(e, k); }
    if !e["favs"].is_array() { e["favs"] = json!([]) }
    if !e["alvo"].is_string() { e["alvo"] = json!("") }
}
fn sem_chaves(o: &mut Value) {
    let Some(m) = o.as_object_mut() else { return };
    let mut desl = |k: &str| m.shift_remove(k) == Some(Value::Bool(false));
    let (equ, tom, lim) = (desl("equ"), desl("tone"), desl("limit"));
    if equ { o["pre"] = json!(0); o["g"] = vec![0; 10].into(); for b in o["bandas"].as_array_mut().into_iter().flatten() { b["g"] = json!(0) } if o["modo"] != "param" { o["preset"] = json!("Plano") } }
    if tom { o["bass"] = json!(0); o["treble"] = json!(0) }
    if lim { o["teto"] = json!(0) }
    if o["autoeq"]["on"] == false { o["autoeq"] = Value::Null }
}

pub fn meus(e: &Value) -> Vec<String> { chaves(&e["meus"]) }
pub fn meu(e: &Value, n: &str) -> bool { e["meus"].get(n).is_some() }
pub fn existe(e: &Value, n: &str) -> bool { fabrica(n).is_some() || meu(e, n) }
pub fn partes_de(e: &Value, n: &str) -> Vec<String> { if fabrica(n).is_none() && let p @ Value::Array(_) = &e["meus"][n]["partes"] { return textos(p) } vec!["eq".into(), "tom".into()] }
pub fn som_de(e: &Value, n: &str) -> Value { match fabrica(n) { Some(g) => json!({ "modo": "grafico", "g": g, "bass": 0, "treble": 0 }), None => e["meus"].get(n).cloned().unwrap_or(json!({})) } }
fn tom_ligado(s: &Value) -> bool { num(&s["bass"], 0.).abs() >= 0.01 || num(&s["treble"], 0.).abs() >= 0.01 }
fn liga_em(s: &Value, k: &str) -> bool { match k { "aq" => s["autoeq"]["on"] == true, "tom" => tom_ligado(s), "lim" => num(&s["teto"], 0.) < 0., _ => false } }
fn foto(e: &Value) -> Value { Value::Object(CAMPOS.iter().map(|k| (k.to_string(), e[*k].clone())).collect()) }
/// Sound before the window opened, to go back to it.
pub fn guardar(e: &Value) -> (Value, Value) { (foto(e), e["ultimo"].clone()) }
pub fn voltar(e: &mut Value, f: &(Value, Value)) { carregar(e, f.0.clone()); e["ultimo"] = f.1.clone() }
fn carregar(e: &mut Value, s: Value) { e["autoeq"] = Value::Null; sobrepor(e, s); sem_chaves(e); e["sel"] = json!(0) }
/// Preset over the sound playing now. An effect the user switched off inside it plays as "none".
pub fn sobre(e: &mut Value, n: &str) {
    let mut s = som_de(e, n);
    let parado = s.as_object_mut().and_then(|m| { m.shift_remove("partes"); m.shift_remove("parado") }).unwrap_or(Value::Null);
    let p = partes_de(e, n);
    for k in chaves(&parado) { if EXTRAS.contains(&k.as_str()) && !p.contains(&k) { sobrepor(&mut s, neutro(&k)) } }
    sobrepor(e, s);
    sem_chaves(e);
    e["preset"] = json!(n); e["ultimo"] = json!(n); e["sel"] = json!(0);
}

pub fn trava_de(e: &Value, aparelho: &str) -> Option<String> { e["travas"][aparelho].as_str().filter(|n| !aparelho.is_empty() && existe(e, n)).map(str::to_string) }
/// What plays over the general sound: the newest open program with a preset, else the preset locked to the output. (target, preset)
pub fn fonte(e: &Value, saida: Option<&str>, abertos: &[String]) -> (String, String) {
    for x in abertos.iter().rev() { if let Some(p) = e["programas"][x]["p"].as_str().filter(|p| existe(e, p)) { return (format!("app:{x}"), p.into()) } }
    let alvo = e["alvo"].as_str().unwrap_or_default();
    // engine off (no output): the output's preset stays
    let Some(d) = saida else { return if alvo.starts_with("app:") { Default::default() } else { (alvo.into(), trava_de(e, alvo).unwrap_or_default()) } };
    trava_de(e, d).map_or(Default::default(), |p| (d.into(), p))
}
/// Output or programs changed: the locked preset comes in, or the general sound comes back. true = the sound changed.
pub fn trocar(e: &mut Value, saida: Option<&str>, abertos: &[String], forca: bool) -> bool {
    let (d, p) = fonte(e, saida, abertos);
    let alvo = e["alvo"].as_str().unwrap_or_default().to_string();
    if d == alvo && !forca { return false }
    if alvo.is_empty() && !d.is_empty() { e["geral"] = foto(e) }
    if (!alvo.is_empty() || !d.is_empty()) && e["geral"].is_object() { let g = e["geral"].clone(); carregar(e, g) }
    if d.is_empty() { e.as_object_mut().unwrap().shift_remove("geral"); } else if existe(e, &p) { sobre(e, &p) }
    e["alvo"] = json!(d);
    true
}
/// Preset n is the one playing over the general sound now.
pub fn no_alvo(e: &Value, n: &str, saida: Option<&str>, abertos: &[String]) -> bool { !n.is_empty() && fonte(e, saida, abertos).1 == n }

fn livre(e: &Value, n: &str) -> String {
    let corta = |n: &str, t: usize| n.chars().take(t).collect::<String>();
    let n = corta(n.trim(), 32);
    let n = if n.is_empty() { "Meu preset".into() } else { n };
    let mut x = n.clone();
    let mut k = 2;
    while existe(e, &x) { x = format!("{} {k}", corta(&n, 28)); k += 1 }
    x
}
fn do_som(e: &Value) -> Value {
    let mut p = vec!["eq", "tom"];
    if num(&e["teto"], 0.) < 0. { p.push("lim") }
    if e["autoeq"].is_object() { p.push("aq") }
    let mut s = json!({ "partes": p });
    for k in p { for c in campos(k) { s[*c] = e[*c].clone() } }
    s
}
/// New preset with the sound playing now. Returns its name.
pub fn novo(e: &mut Value, nome: &str) -> String { let n = livre(e, nome); let s = do_som(e); obj(e, "meus").insert(n.clone(), s); e["preset"] = json!(n); e["ultimo"] = json!(n); n }
/// The sound playing now goes over your preset n.
pub fn gravar(e: &mut Value, n: &str) { if meu(e, n) { let s = do_som(e); obj(e, "meus").insert(n.into(), s); e["preset"] = json!(n); e["ultimo"] = json!(n) } }
pub fn duplicar(e: &mut Value, n: &str) -> String {
    let mut s = som_de(e, n);
    if fabrica(n).is_some() { s["partes"] = json!(partes_de(e, n)) }
    let d = livre(e, &format!("{n} (cópia)"));
    let nome = d.clone();
    reordenar(e, |l| { let i = l.iter().position(|x| x.0 == n).map_or(l.len(), |i| i + 1); l.insert(i, (nome, s)) });
    d
}
/// Preset name in favorites, hotkeys, programs and locks: renamed (Some) or taken out (None).
fn outros(e: &mut Value, a: &str, b: Option<&str>) {
    let f: Vec<String> = textos(&e["favs"]).into_iter().filter_map(|x| if x == a { b.map(str::to_string) } else { Some(x) }).collect();
    e["favs"] = json!(f);
    if let Some(t) = obj(e, "teclas").shift_remove(a) && let Some(b) = b { obj(e, "teclas").insert(b.into(), t); }
    let m = obj(e, "programas"); match b { Some(b) => m.values_mut().filter(|r| r["p"] == a).for_each(|r| r["p"] = json!(b)), None => m.retain(|_, r| r["p"] != a) }
    let m = obj(e, "travas"); match b { Some(b) => m.values_mut().filter(|r| **r == a).for_each(|r| *r = json!(b)), None => m.retain(|_, r| r != a) }
}
pub fn renomear(e: &mut Value, a: &str, b: &str) -> Result<(), &'static str> {
    let b = b.trim();
    if !meu(e, a) { return Err("Esse preset não existe mais.") }
    if b.is_empty() { return Err("Digite um nome.") }
    if a == b { return Ok(()) }
    if existe(e, b) { return Err("Já existe um preset com esse nome.") }
    reordenar(e, |l| l.iter_mut().filter(|x| x.0 == a).for_each(|x| x.0 = b.into()));
    outros(e, a, Some(b));
    for k in ["preset", "ultimo"] { if e[k] == a { e[k] = json!(b) } }
    Ok(())
}
pub fn apagar(e: &mut Value, n: &str) { obj(e, "meus").shift_remove(n); outros(e, n, None); if e["preset"] == n { e["preset"] = json!("") } }
/// Undo of delete / overwrite: the lists as they were in `antes`, the sound playing stays.
pub fn repor(e: &mut Value, antes: &Value) { for k in ["meus", "favs", "teclas", "programas", "travas", "preset", "ultimo"] { e[k] = antes[k].clone() } }

/// Part k in or out of preset n; its values wait in "parado" while it is out.
pub fn parte(e: &mut Value, n: &str, k: &str, on: bool) -> Result<(), &'static str> {
    if !meu(e, n) { return Ok(()) }
    let mut p = partes_de(e, n);
    p.retain(|x| x != k);
    if on { p.push(k.into()) } else if p.is_empty() { return Err("O preset precisa guardar pelo menos uma parte.") }
    let agora: Vec<Value> = campos(k).iter().map(|c| e[*c].clone()).collect();
    let s = &mut e["meus"][n];
    s["partes"] = json!(PARTES.iter().map(|x| x.0).filter(|x| p.iter().any(|y| y == x)).collect::<Vec<_>>());
    let m = s.as_object_mut().unwrap();
    if on {
        let g = m.get_mut("parado").and_then(Value::as_object_mut).and_then(|o| o.shift_remove(k)).unwrap_or(Value::Null);
        if m.get("parado").and_then(Value::as_object).is_some_and(Map::is_empty) { m.shift_remove("parado"); }
        for (c, v) in campos(k).iter().zip(agora) { m.insert(c.to_string(), g.get(*c).cloned().unwrap_or(v)); }
    } else {
        let g: Map<String, Value> = campos(k).iter().filter_map(|c| m.shift_remove(*c).map(|v| (c.to_string(), v))).collect();
        m.entry("parado").or_insert(json!({}))[k] = Value::Object(g);
    }
    Ok(())
}
/// Effects shown as buttons under the preset's graph: those off their default, plus the ones the user switched off.
pub fn efeitos(e: &Value, n: &str) -> Vec<(&'static str, bool)> {
    let Some(s) = e["meus"].get(n) else { return vec![] };
    let p = partes_de(e, n);
    let mut o = vec![];
    if !p.iter().any(|x| x == "eq") { o.push(("eq", false)) }
    for k in EXTRAS { if p.iter().any(|x| x == k) { if liga_em(s, k) { o.push((k, true)) } } else if liga_em(&s["parado"][k], k) { o.push((k, false)) } }
    o
}
pub fn travar(e: &mut Value, aparelho: &str, n: Option<&str>) { let m = obj(e, "travas"); match n { Some(n) => { m.insert(aparelho.into(), json!(n)); } None => { m.shift_remove(aparelho); } } }
pub fn travas(e: &Value, n: &str) -> Vec<String> { e["travas"].as_object().into_iter().flatten().filter(|(_, v)| *v == n).map(|(k, _)| k.clone()).collect() }
pub fn favorito(e: &Value, n: &str) -> bool { textos(&e["favs"]).iter().any(|x| x == n) }
pub fn favoritar(e: &mut Value, n: &str, on: bool) -> Result<(), String> {
    let mut l = textos(&e["favs"]);
    l.retain(|x| x != n);
    if on { if l.len() >= MAXF { return Err(format!("Cabem {MAXF} favoritos. Tire a estrela de um para pôr outra.")) } l.push(n.into()) }
    e["favs"] = json!(l);
    Ok(())
}
/// One key combination, one preset. Returns the preset that lost it. "" = none.
pub fn tecla(e: &mut Value, n: &str, t: &str) -> Option<String> {
    let m = obj(e, "teclas");
    let de = (!t.is_empty()).then(|| m.iter().find(|(k, v)| *k != n && **v == t).map(|(k, _)| k.clone())).flatten();
    if let Some(d) = &de { m.shift_remove(d); }
    if t.is_empty() { m.shift_remove(n); } else { m.insert(n.into(), json!(t)); }
    de
}
pub fn programa(e: &mut Value, x: &str, r: Value) { let m = obj(e, "programas"); if r.is_null() { m.shift_remove(x); } else { m.insert(x.into(), r); } }

/// "Alto-falantes (VK S1)" -> "Alto-falantes": the part the user gives.
pub fn primeiro(n: &str) -> &str { n.trim_end().strip_suffix(')').and_then(|x| x.rfind(" (").map(|i| x[..i].trim())).filter(|x| !x.is_empty()).unwrap_or(n) }
/// Names Windows gives to anything: they say nothing about the device.
const COMUNS: [&str; 29] = ["alto-falantes", "alto-falante", "alto falantes", "fones de ouvido", "fone de ouvido", "fones de ouvido com microfone", "saída digital", "saída de linha", "áudio digital", "áudio digital (hdmi)", "áudio digital (s/pdif)", "microfone", "headset", "microfone do headset", "conjunto de microfones", "entrada", "entrada de linha",
    "speakers", "speaker", "headphones", "headphone", "earphones", "digital output", "digital audio (s/pdif)", "digital audio (hdmi)", "line out", "microphone", "headset microphone", "line in"];
/// Name to show: the one the user gave ("Meu fone (JBL Flip 7)" -> "Meu fone"), or the device's while it has none ("Alto-falantes (JBL Flip 7)" ->
/// "JBL Flip 7"). Whole when another known one would get the same.
pub fn curto(n: &str, outros: &[String]) -> String {
    fn meio(n: &str) -> &str {
        let p = primeiro(n);
        if p == n || !COMUNS.contains(&p.to_lowercase().as_str()) { return p }
        n[p.len()..].trim().strip_prefix('(').and_then(|x| x.strip_suffix(')')).map(str::trim).filter(|x| !x.is_empty()).unwrap_or(n)
    }
    let m = meio(n);
    if outros.iter().any(|x| x != n && meio(x) == m) { n.into() } else { m.into() }
}

fn bandas(v: &Value) -> Vec<Banda> { v.as_array().into_iter().flatten().map(|b| Banda { t: tipo(&b["t"]), f: num(&b["f"], 1000.), g: num(&b["g"], 0.), q: num(&b["q"], 1.), on: crate::base::sim(&b["on"], true) }).collect() }
/// AutoEQ filters ([[type, Hz, Q, dB]]) as bands.
pub fn filtros(v: &Value) -> Vec<Banda> { v.as_array().into_iter().flatten().map(|b| Banda { t: tipo(&b[0]), f: num(&b[1], 1000.), q: num(&b[2], 1.), g: num(&b[3], 0.), on: true }).filter(|b| !b.t.passa()).collect() }
/// SVG path of a correction over w x h, `esc` dB from the middle to `h/2 - mg`.
pub fn caminho_filtros(b: &[Banda], w: f64, h: f64, esc: f64, mg: f64) -> String {
    let r = Resposta::param(b);
    linha(w, 80, |x| h / 2. - r.db(20. * 1000f64.powf(x / w)) / esc * (h / 2. - mg))
}
fn linha(w: f64, n: usize, y: impl Fn(f64) -> f64) -> String { use std::fmt::Write; let mut s = String::new(); for i in 0..=n { let x = w * i as f64 / n as f64; let _ = write!(s, "{}{x:.1} {:.1}", if i == 0 { 'M' } else { 'L' }, y(x)); } s }
/// Response of a preset for the list and the details.
pub fn curva(e: &Value, n: &str, w: f64, h: f64) -> String {
    let s = som_de(e, n);
    let y = |g: f64| h / 2. - g / 15. * (h / 2. - 2.);
    let lx = |f: f64| (f / 20.).ln() / 1000f64.ln() * w;
    let mono = (s["modo"] != "param" && s["g"].is_array()).then(|| Monotona::nova(std::array::from_fn(|i| lx(HZ[i])), std::array::from_fn(|i| y(num(&s["g"][i], 0.)))));
    let r = Resposta::param(&bandas(&s["bandas"]));
    let tom = tom_resposta(num(&s["bass"], 0.), num(&s["treble"], 0.));
    linha(w, 80, |x| { let f = 20. * 1000f64.powf(x / w); (mono.as_ref().map_or_else(|| y(r.db(f)), |m| m.em(x)) - tom.db(f) / 15. * (h / 2. - 2.)).clamp(-h, 2. * h) })
}
/// Bass and treble knobs: low pass 90 Hz Q 0.8 and high pass 10 kHz Q 0.6 in parallel.
fn tom_resposta(graves: f64, agudos: f64) -> Resposta { Resposta::param(&[Banda { t: Tipo::PassaBaixa, f: 90., g: graves, q: 0.8, on: true }, Banda { t: Tipo::PassaAlta, f: 10000., g: agudos, q: 0.6, on: true }]) }
/// Headroom of a correction: its highest point, 1 decimal, as a cut.
pub fn folga(b: &[Banda]) -> f64 {
    let k: Vec<_> = b.iter().map(|b| coef(b.t, b.f, b.q, b.g)).collect();
    if k.is_empty() { return 0. }
    let r = Resposta::serie(k);
    let m = (0..=60).map(|i| r.db(20. * 1000f64.powf(i as f64 / 60.))).fold(0., f64::max);
    -(m * 10.).round() / 10. + 0.
}

// ---- files ----
pub fn exportar(e: &Value, ns: &[String]) -> String {
    let l: Vec<Value> = ns.iter().filter_map(|n| { let mut o = json!({ "nome": n }); sobrepor(&mut o, e["meus"].get(n)?.clone()); Some(o) }).collect();
    serde_json::to_string_pretty(&json!({ "fah": "presets", "v": 1, "presets": l })).unwrap_or_default()
}
#[derive(Default, Debug, PartialEq)]
pub struct Importados { pub nomes: Vec<String>, pub iguais: usize }
fn limite(v: &Value, a: f64, b: f64, d: f64) -> Value { json!(num(v, d).clamp(a, b)) }
/// Only known parts and fields, numbers inside the screen's ranges.
fn limpo(s: &Value) -> Option<Value> {
    let p = textos(&s["partes"]);
    let p: Vec<&str> = PARTES.iter().map(|x| x.0).filter(|k| p.iter().any(|x| x == k)).collect();
    if p.is_empty() { return None }
    let tom = |o: &Value| (limite(&o["bass"], -10., 10., 0.), limite(&o["treble"], -10., 10., 0.));
    let aq = |o: &Value| if o["autoeq"]["b"].is_array() { o["autoeq"].clone() } else { Value::Null };
    let mut v = json!({ "partes": p });
    if p.contains(&"eq") {
        let g = s["g"].as_array().filter(|g| g.len() == 10)?;
        v["modo"] = json!(if s["modo"] == "param" { "param" } else { "grafico" });
        v["g"] = g.iter().map(|x| limite(x, -15., 15., 0.)).collect();
        v["bandas"] = s["bandas"].as_array().into_iter().flatten().filter(|b| matches!(b["t"].as_str(), Some("pico" | "grave" | "agudo" | "pb" | "pa"))).take(MAX_BANDAS)
            .map(|b| json!({ "t": b["t"], "f": limite(&b["f"], 20., 20000., 1000.), "g": limite(&b["g"], -15., 15., 0.), "q": limite(&b["q"], 0.1, 10., 1.), "on": crate::base::sim(&b["on"], false) as i32 })).collect();
        v["pre"] = limite(&s["pre"], -15., 15., 0.);
    }
    if p.contains(&"tom") { (v["bass"], v["treble"]) = tom(s) }
    if p.contains(&"lim") { v["teto"] = limite(&s["teto"], -12., 0., 0.) }
    if p.contains(&"aq") { v["autoeq"] = aq(s) }
    for k in EXTRAS.iter().filter(|k| !p.contains(k) && s["parado"][**k].is_object()) {
        let o = &s["parado"][*k];
        let g = match *k { "tom" => { let t = tom(o); json!({ "bass": t.0, "treble": t.1 }) } "lim" => json!({ "teto": limite(&o["teto"], -12., 0., 0.) }), _ => { let a = aq(o); if a.is_null() { continue } json!({ "autoeq": a }) } };
        if !v["parado"].is_object() { v["parado"] = json!({}) }
        v["parado"][*k] = g;
    }
    Some(v)
}
pub fn importar(e: &mut Value, txt: &str) -> Result<Importados, &'static str> {
    let j: Value = serde_json::from_str(txt.trim_start_matches('\u{feff}')).unwrap_or_default();
    let Some(l) = j["presets"].as_array().filter(|_| j["fah"] == "presets") else { return Err("Esse arquivo não é de presets do FAH.") };
    let mut r = Importados::default();
    for s in l {
        let Some(v) = limpo(s) else { continue };
        let n = s["nome"].as_str().map(|n| n.trim().chars().take(32).collect::<String>()).filter(|n| !n.is_empty()).unwrap_or("Importado".into());
        if e["meus"].get(&n).and_then(limpo).is_some_and(|ja| igual(&ja, &v)) { r.iguais += 1; continue }
        let n = livre(e, &n);
        obj(e, "meus").insert(n.clone(), v);
        r.nomes.push(n);
    }
    Ok(r)
}
/// Peace / Equalizer APO text ("Preamp: X dB", "Filter N: ON PK Fc F Hz Gain G dB Q Q") -> user preset, already playing. Ok((name, bands, lines left out)).
pub fn importar_peace(e: &mut Value, txt: &str, nome: &str) -> Result<(String, usize, usize), &'static str> {
    let n = |s: &str| -> Option<f64> { s.trim_end_matches(|c: char| !c.is_ascii_digit()).replace(',', ".").parse().ok() };
    let (mut pre, mut achou, mut fora, mut bandas) = (0., false, 0, vec![]);
    for l in txt.lines() {
        let Some((k, resto)) = l.trim().split_once(':') else { continue };
        let k = k.trim().to_ascii_lowercase();
        let p: Vec<&str> = resto.split_whitespace().collect();
        if k == "preamp" { if let Some(v) = p.first().and_then(|v| n(v)) { pre += v; achou = true } continue }
        if !k.strip_prefix("filter").is_some_and(|r| r.trim().chars().all(|c| c.is_ascii_digit())) || p.len() < 2 { continue }
        let (on, t) = (p[0].to_ascii_uppercase(), p[1].to_ascii_uppercase());
        if !matches!(on.as_str(), "ON" | "OFF") || t == "NONE" { continue }
        let v = |c: &str| p.iter().skip(2).position(|x| x.eq_ignore_ascii_case(c)).and_then(|i| p.get(i + 3)).and_then(|x| n(x));
        // their LP/HP cut above/below Fc: the closest here is a -15 dB pass band of the other side
        let t = match t.as_str() { "PK" | "PEQ" | "MODAL" => "pico", "LS" | "LSC" | "LSQ" => "grave", "HS" | "HSC" | "HSQ" => "agudo", "LP" | "LPQ" => "pa", "HP" | "HPQ" => "pb", _ => "" };
        let (Some(f), true) = (v("Fc"), !t.is_empty() && bandas.len() < MAX_BANDAS) else { fora += 1; continue };
        let passa = matches!(t, "pb" | "pa");
        bandas.push(json!({ "t": t, "f": f.round().clamp(20., 20000.), "g": if passa { -15. } else { v("Gain").unwrap_or(0.).clamp(-15., 15.) }, "q": v("Q").unwrap_or(if t == "pico" { 1. } else { 0.7 }).clamp(0.1, 10.), "on": (on == "ON") as i32 }));
    }
    if bandas.is_empty() { return Err(if achou { "Esse arquivo só tem o pré-amp, sem nenhum filtro para importar." } else { "Não achei filtros do Peace ou do Equalizer APO nesse arquivo." }) }
    let nm = livre(e, &nome.trim().chars().take(24).collect::<String>());
    let total = bandas.len();
    let mut s = json!({ "partes": ["eq"], "modo": "param", "g": e["g"], "bandas": bandas, "pre": f64::clamp(pre, -15., 15.) });
    obj(e, "meus").insert(nm.clone(), s.clone());
    s.as_object_mut().unwrap().shift_remove("partes");
    sobrepor(e, s);
    e["sel"] = json!(0); e["preset"] = json!(nm); e["ultimo"] = json!(nm);
    Ok((nm, total, fora))
}

#[cfg(test)]
mod testes {
    use super::*;
    fn novo_estado() -> Value { let mut e = Value::Null; arrumar(&mut e, false); e }
    #[test] fn trava_entra_e_o_geral_volta() {
        let mut e = novo_estado();
        e["bass"] = json!(3); e["preset"] = json!("");
        travar(&mut e, "Fone (X)", Some("Rock"));
        assert!(trocar(&mut e, Some("Fone (X)"), &[], false));
        assert_eq!((e["preset"].as_str(), num(&e["bass"], 9.), num(&e["g"][0], 0.)), (Some("Rock"), 0., 4.));
        // a program wins over the device, closing it gives the device's preset back
        programa(&mut e, "jogo", json!({ "p": "Voz", "nome": "Jogo" }));
        trocar(&mut e, Some("Fone (X)"), &["jogo".into()], false); assert_eq!(e["preset"], "Voz");
        trocar(&mut e, Some("Fone (X)"), &[], false); assert_eq!(e["preset"], "Rock");
        assert!(!trocar(&mut e, None, &[], false));
        trocar(&mut e, Some("Outro"), &[], false);
        assert_eq!((num(&e["bass"], 9.), e["alvo"].as_str(), e.get("geral")), (3., Some(""), None));
    }
    #[test] fn partes_desligadas_guardam_o_valor() {
        let mut e = novo_estado();
        e["bass"] = json!(5); e["teto"] = json!(-3);
        let n = novo(&mut e, "Meu");
        assert_eq!(efeitos(&e, &n), [("tom", true), ("lim", true)]);
        parte(&mut e, &n, "tom", false).unwrap();
        assert_eq!(efeitos(&e, &n), [("tom", false), ("lim", true)]);
        sobre(&mut e, &n); assert_eq!(num(&e["bass"], 9.), 0.);
        parte(&mut e, &n, "tom", true).unwrap(); sobre(&mut e, &n);
        assert_eq!((num(&e["bass"], 9.), e["meus"][&n].get("parado")), (5., None));
    }
    #[test] fn nomes_seguem_o_preset_e_desfazer_volta() {
        let mut e = novo_estado();
        let a = novo(&mut e, "A"); novo(&mut e, "B");
        travar(&mut e, "D", Some(&a)); tecla(&mut e, &a, "Ctrl + 1"); favoritar(&mut e, &a, true).unwrap();
        renomear(&mut e, "A", "C").unwrap();
        assert_eq!((meus(&e), travas(&e, "C"), favorito(&e, "C"), e["teclas"]["C"].as_str()), (vec!["C".to_string(), "B".into()], vec!["D".to_string()], true, Some("Ctrl + 1")));
        assert!(renomear(&mut e, "C", "Rock").is_err());
        let antes = e.clone(); apagar(&mut e, "C"); assert_eq!((meus(&e).len(), travas(&e, "C").len()), (1, 0));
        repor(&mut e, &antes); assert_eq!(e, antes);
        assert_eq!(duplicar(&mut e, "C"), "C (cópia)"); assert_eq!(meus(&e)[1], "C (cópia)");
        assert_eq!(tecla(&mut e, "B", "Ctrl + 1").as_deref(), Some("C"));
    }
    #[test] fn arquivo_vai_e_volta() {
        let mut e = novo_estado(); novo(&mut e, "A"); e["bass"] = json!(2); novo(&mut e, "B");
        let t = exportar(&e, &meus(&e));
        assert_eq!(importar(&mut e, &t).unwrap(), Importados { nomes: vec![], iguais: 2 });
        let mut f = novo_estado(); assert_eq!(importar(&mut f, &t).unwrap().nomes, ["A", "B"]);
        assert!(importar(&mut f, "{}").is_err());
        let r = importar_peace(&mut f, "Preamp: -3,5 dB\nFilter 1: ON PK Fc 105 Hz Gain -4.2 dB Q 0,70\nFilter 2: OFF None\nFilter 3: ON HP Fc 30 Hz\nFilter 4: ON XX Fc 5 Hz", "Peace").unwrap();
        assert_eq!(r, ("Peace".into(), 2, 1));
        assert_eq!((num(&f["pre"], 0.), num(&f["bandas"][0]["g"], 0.), num(&f["bandas"][0]["q"], 0.), f["bandas"][1]["t"].as_str()), (-3.5, -4.2, 0.7, Some("pb")));
    }
    #[test] fn nome_curto() {
        let v = |n: &str| curto(n, &[]);
        assert_eq!((v("Alto-falantes (CX31993+MAX97220 PRO)"), v("AMPDAC (CX31993+MAX97220 PRO)"), v("AOC (AMD High Definition Audio Device)")), ("CX31993+MAX97220 PRO".into(), "AMPDAC".into(), "AOC".into()));
        assert_eq!((v("Alto-falantes (Realtek(R) Audio)"), v("Áudio digital (S/PDIF) (Placa X)"), v("Fone")), ("Realtek(R) Audio".into(), "Placa X".into(), "Fone".into()));
        let l = ["Alto-falantes (JBL Flip 7)".to_string(), "Fone (AMD)".into(), "Fone (USB)".into()];
        assert_eq!((curto(&l[0], &l), curto(&l[1], &l), curto("Fone", &l)), ("JBL Flip 7".into(), "Fone (AMD)".into(), "Fone".into()));
    }
}
