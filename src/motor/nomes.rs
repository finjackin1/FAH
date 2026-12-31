//! Names of the devices. FAH remembers a device by name (its id changes when the driver is installed again), so a new name, given in the
//! Mixer or in Windows, takes along all that was saved with the old one: locked EQ, pinned programs, copies, chosen output.
use super::{Motor, SITUACAO, aparelhos::{self, DESLIGADO, LIGADO, Ponta, listar}, copias, mesa::{LADOS, MESA}, mudar, placa, simulando};
use crate::base::{self, estado, log, salvar};
use serde_json::{Map, Value, json};

/// Every state, unplugged ones too: a device renamed in Windows while away.
const TODOS: u32 = 15;

/// One saved key with `a` changed to `b`. None = nothing of it there. `som` = the device is an output.
fn levar(chave: &str, v: &Value, som: bool, a: &str, b: &str) -> Option<Value> {
    let mut n = v.clone();
    let nome = |v: &mut Value| if v == a { *v = json!(b) };
    match (chave, som) {
        ("saida" | "saidaEscolhida", true) | ("mic", false) => nome(&mut n),
        ("saidaHist", true) | ("micHist", false) => if let Some(l) = n.as_array_mut() { l.iter_mut().for_each(nome); let mut visto = vec![]; l.retain(|x| !visto.contains(x) && { visto.push(x.clone()); true }) },
        ("eq2", true) | ("eqmic", false) => {
            if n["alvo"] == a { n["alvo"] = json!(b) }
            if let Some(t) = n.get_mut("travas").and_then(Value::as_object_mut) && let Some(p) = t.shift_remove(a) { t.insert(b.into(), p); }
        }
        ("clones", true) => for l in n.as_object_mut()?.values_mut().filter_map(Value::as_array_mut) { l.iter_mut().for_each(nome) },
        ("copiavol", true) => { let m = n.as_object_mut()?; *m = std::mem::take(m).into_iter().map(|(k, v)| (match k.rsplit_once('|') { Some((ap, x)) if ap == a => copias::chave(b, x), _ => k }, v)).collect() }
        ("mixfixos", _) => for f in n.as_array_mut()?.iter_mut().filter(|f| f["Lado"] == LADOS[!som as usize]) { if f["Aparelho"] == a { f["Aparelho"] = json!(b) } },
        _ => {}
    }
    (n != *v).then_some(n)
}
const CHAVES: [&str; 10] = ["saida", "saidaEscolhida", "saidaHist", "mic", "micHist", "eq2", "eqmic", "clones", "copiavol", "mixfixos"];

/// The name typed, as Windows can take it. Err = sentence for the screen.
fn limpo(t: &str) -> Result<String, &'static str> {
    let t: String = t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > 40 { return Err("Nome grande demais: use até 40 letras.") }
    // words FAH and Windows use to know what a device is
    if t.contains("Hands-Free") || placa::mixagem(&Ponta { nome: t.clone(), ..Default::default() }) { return Err("Esse nome confunde o Windows. Escolha outro.") }
    Ok(t)
}

impl Motor {
    /// Compares the names now with the last ones seen.
    pub fn conferir_nomes(&mut self) {
        if simulando() { return }
        let mut sei = match estado("nomes") { Value::Object(m) => m, _ => Map::new() };
        for som in [true, false] {
            let v = listar(som, TODOS).unwrap_or_default();
            for p in v.iter().filter(|p| !p.nome.is_empty() && !p.cabo()) {
                if let Some(a) = sei.get(&p.id).and_then(Value::as_str).filter(|a| *a != p.nome) { self.renomeado(som, p, a, v.iter().any(|x| x.id != p.id && x.nome == a)) }
                sei.insert(p.id.clone(), json!(p.nome));
            }
        }
        salvar("nomes", sei);
    }
    /// `dois` = another device still has the old name: what was saved stays with it.
    fn renomeado(&mut self, som: bool, p: &Ponta, a: &str, dois: bool) {
        let b = p.nome.as_str();
        log(format!("aparelho com nome novo: {a} -> {b}"));
        if !dois {
            for c in CHAVES { if let Some(n) = levar(c, &estado(c), som, a, b) { salvar(c, n) } }
            if som { copias::renomear(a, b) }
            for f in MESA.fixos.lock().unwrap().iter_mut().filter(|f| f.lado == LADOS[!som as usize] && f.aparelho == a) { f.aparelho = b.into() }
        }
        if som { if let Some(s) = self.saida.as_mut().filter(|s| s.id == p.id) { s.nome = b.into() } } else if let Some(e) = self.entrada_mic.as_mut().filter(|e| e.id == p.id) { e.nome = b.into() }
        let (saida, mic) = (self.saida.as_ref().map(|s| s.nome.clone()), self.entrada_mic.as_ref().map(|e| e.nome.clone()));
        let mudou = { let s = SITUACAO.lock().unwrap(); s.saida != saida && s.saida.as_deref() == Some(a) || s.mic != mic && s.mic.as_deref() == Some(a) };
        if mudou { mudar(|s| { if s.saida.is_some() { s.saida = saida } if s.mic.is_some() { s.mic = mic } }) }
        MESA.fazer(|m| m.nome_mudou());
    }
    /// Mixer: a name of the user's, in Windows too. Empty = the one it had. Err = sentence for the screen.
    pub fn renomear(&mut self, som: bool, id: &str, novo: &str) -> Result<(), &'static str> {
        const NAO: &str = "O Windows não deixou mudar o nome deste aparelho.";
        let mut novo = limpo(novo)?;
        self.conferir_nomes();
        let l = listar(som, LIGADO | DESLIGADO).map_err(|_| NAO)?;
        let p = l.iter().find(|p| p.id == id).ok_or("O aparelho não está mais aqui.")?;
        let origem = estado("nomesDeFabrica")[id].as_str().map(str::to_string);
        if novo.is_empty() { novo = origem.clone().ok_or("Escreva um nome.")? }
        if novo == p.desc() { return Ok(()) }
        if l.iter().any(|x| x.id != p.id && x.inter == p.inter && x.desc() == novo) { return Err("Já existe um aparelho com esse nome.") }
        aparelhos::renomear(id, &novo).map_err(|e| { log(format!("renomear {}: {e}", p.nome)); NAO })?;
        if origem.is_none() { base::salvar_em("nomesDeFabrica", id, p.desc()) }
        self.conferir_nomes();
        if listar(som, LIGADO | DESLIGADO).is_ok_and(|l| l.iter().any(|x| x.id == id && x.desc() == novo)) { Ok(()) } else { log(format!("renomear {}: o nome não mudou", p.nome)); Err(NAO) }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn o_que_foi_salvo_vai_junto() {
        let (a, b) = ("Fone (X)", "Meu fone (X)");
        let v = |c, v: Value, som| levar(c, &v, som, a, b);
        assert_eq!(v("saida", json!(a), true), Some(json!(b)));
        assert_eq!(v("saida", json!("Outro"), true), None);
        assert_eq!(v("mic", json!(a), true), None);                          // an output never touches the mic
        assert_eq!(v("saidaHist", json!([b, a, "C"]), true), Some(json!([b, "C"])));
        assert_eq!(v("eq2", json!({ "alvo": a, "travas": { a: "Rock", "C": "Pop" }, "preset": a }), true), Some(json!({ "alvo": b, "travas": { b: "Rock", "C": "Pop" }, "preset": a })));
        assert_eq!(v("clones", json!({ "spotify": ["C", a] }), true), Some(json!({ "spotify": ["C", b] })));
        assert_eq!(v("copiavol", json!({ "Fone (X)|spotify": 1, "mic|spotify": 2 }), true), Some(json!({ "Meu fone (X)|spotify": 1, "mic|spotify": 2 })));
        let f = |x: &str, l: &str| json!({ "X": "x", "N": "x", "Lado": l, "Aparelho": x });
        assert_eq!(v("mixfixos", json!([f(a, "som"), f(a, "mic")]), true), Some(json!([f(b, "som"), f(a, "mic")])));
        for c in CHAVES { assert_eq!(levar(c, &Value::Null, true, a, b), None) }
    }
    #[test] fn nome_digitado() {
        assert_eq!(limpo("  Fone \t da  sala\n").as_deref(), Ok("Fone da sala"));
        assert!(limpo(&"x".repeat(41)).is_err() && limpo("Mixagem estéreo").is_err() && limpo("").is_ok());
    }
    /// By hand: FAH_RENOMEAR=<id of an output>. Changes the name in Windows and puts it back.
    #[test] fn renomeia_de_verdade() {
        let Ok(id) = std::env::var("FAH_RENOMEAR") else { return };
        let ver = || listar(true, TODOS).unwrap().into_iter().find(|p| p.id == id).unwrap();
        let antes = ver();
        let r = aparelhos::renomear(&id, "Teste do FAH");
        let meio = ver();
        let v = aparelhos::renomear(&id, antes.desc());
        println!("{} -> {r:?} {} -> {v:?} {}", antes.nome, meio.nome, ver().nome);
        assert_eq!((meio.desc(), ver().nome), ("Teste do FAH", antes.nome));
    }
}
