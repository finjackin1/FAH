//! AutoEQ section of the Predefinições window: measured corrections of 8850 headphone measurements (AutoEq project, MIT).
//! What is applied lives in eq2.autoeq {nome, tipo, fonte, eq, forca, pre, b, on}; b already scaled by the strength.
use crate::{Aq, FaderAq, GiroAq, ItemMenu, Janela, LinhaAq, Pd, PontoAq, app::app, predefs::{igualar, modelo, norm}};
use fah::{base::{estado, num, salvar, sim, texto, textos}, filtro::{Banda, HZ, Monotona, Resposta}, predef};
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, platform::Key};
use std::{cell::RefCell, collections::HashMap, fmt::Write, io::{Cursor, Read}, rc::Rc, sync::LazyLock, time::Duration};

struct Fonte { origem: String, tipo: usize, b: &'static str, g: &'static str }
struct Fone { nome: &'static str, k: String, tipo: usize, fontes: Vec<Fonte> }
const TIPO: [(&str, &str, &str); 4] = [("todos", "Todos os tipos", ""), ("over", "Headphone", "over-ear"), ("in", "In-ear", "in-ear"), ("bud", "Earbud", "earbud")];
const PRIOR: [&str; 6] = ["oratory1990", "crinacle", "rtings", "innerfidelity", "super review", "hypethesonics"];
const ALT: f32 = 56.;

/// All headphones, A to Z, best measurement first.
static FONES: LazyLock<Vec<Fone>> = LazyLock::new(|| {
    let mut t = String::new();
    zip::ZipArchive::new(Cursor::new(include_bytes!("../dados/autoeq.zip"))).unwrap().by_index(0).unwrap().read_to_string(&mut t).unwrap();
    let t: &'static str = t.leak();
    let (mut v, mut onde): (Vec<Fone>, HashMap<&str, usize>) = Default::default();
    for l in t.lines() {
        let mut c = l.split('\t');
        let (Some(n), Some(m), Some(b), Some(g)) = (c.next(), c.next(), c.next(), c.next()) else { continue };
        let tipo = if m.contains("in-ear") { 2 } else if m.contains("earbud") { 3 } else { 1 };
        let origem = m.strip_suffix(TIPO[tipo].2).unwrap_or(m).trim().replace("Oratory1990", "oratory1990");
        let i = *onde.entry(n).or_insert_with(|| { v.push(Fone { nome: n, k: norm(n), tipo, fontes: vec![] }); v.len() - 1 });
        v[i].fontes.push(Fonte { origem, tipo, b, g });
    }
    for h in &mut v { h.fontes.sort_by_key(|f| { let o = norm(&f.origem); PRIOR.iter().position(|p| o.starts_with(p)).unwrap_or(99) }); h.tipo = h.fontes[0].tipo }
    v.sort_by(|a, b| a.k.cmp(&b.k));
    v
});
pub fn preparar() { LazyLock::force(&FONES); }

impl Fonte {
    /// Filters [type, Hz, Q, dB] with the strength applied.
    fn filtros(&self, grafica: bool, forca: i32) -> Vec<(&'static str, f64, f64, f64)> {
        let g = |x: f64| if forca >= 100 { x } else { (x * f64::from(forca)).round() / 100. };
        let n = |s: &str| s.parse::<f64>().unwrap_or(0.);
        if grafica { self.g.split(',').zip(HZ).map(|(x, f)| ("pico", f, 1.41, g(n(x)))).collect() }
        else { self.b.split(';').filter_map(|b| { let mut c = b.split(','); Some((match c.next()? { "g" => "grave", "a" => "agudo", _ => "pico" }, n(c.next()?), n(c.next()?), g(n(c.next()?)))) }).collect() }
    }
}
fn bandas(b: &[(&str, f64, f64, f64)]) -> Vec<Banda> { predef::filtros(&json!(b)) }
/// Every word of the search; names that start with it first, then the shorter ones.
fn buscar(t: &str, tipo: usize) -> Vec<usize> {
    let q = norm(t); let q = q.trim();
    let p: Vec<&str> = q.split_whitespace().collect();
    let mut v: Vec<usize> = (0..FONES.len()).filter(|i| { let h = &FONES[*i]; (tipo == 0 || h.tipo == tipo) && p.iter().all(|x| h.k.contains(x)) }).collect();
    if !p.is_empty() { v.sort_by_key(|i| { let h = &FONES[*i]; (!h.k.starts_with(q), h.k.len(), *i) }) }
    v
}
/// Headphone whose model words are all in the name of the output.
fn detectado(saida: &str) -> Option<usize> {
    let limpa = |t: &str| t.replace(['(', ')', '-', '_', ','], " ");
    let n = format!(" {} ", limpa(&norm(saida)));
    (0..FONES.len()).filter(|i| { let k = limpa(&FONES[*i].k); let w: Vec<&str> = k.split_whitespace().skip(1).collect(); !w.is_empty() && w.iter().all(|x| n.contains(&format!(" {x} "))) }).max_by_key(|i| FONES[*i].k.len())
}
fn atual() -> Value { let e = estado("eq2"); if sim(&e["autoeq"]["on"], false) { e["autoeq"].clone() } else { Value::Null } }
fn por(v: Value) { let mut e = estado("eq2"); if e["autoeq"] == v { return } e["autoeq"] = v; salvar("eq2", e); app(|a| a.eq.recarregar(0)) }
fn lista(k: &str) -> Vec<String> { textos(&estado("eq2")[k]) }
fn guardar(k: &str, v: Vec<String>) { let mut e = estado("eq2"); e[k] = json!(v); salvar("eq2", e) }

#[derive(Default)]
struct Estado {
    aberta: bool, itens: Vec<usize>, sel: Option<usize>, fonte: usize, forca: i32, grafica: bool, ponto: usize, tipo: usize, det: Option<usize>, nome_sel: Option<usize>, w: f64, h: f64,
    /// applied at the opening; taken off by "Remover EQ"; screen at the opening (type, listen, mode, search)
    antes: Value, tirado: Option<Value>, abertura: (usize, bool, String, String),
    minis: HashMap<usize, SharedString>,
}
pub struct AutoEq { ui: slint::Weak<Janela>, e: RefCell<Estado>, linhas: Rc<VecModel<LinhaAq>>, prova: Timer }

impl AutoEq {
    pub fn nova(ui: &Janela) -> Rc<Self> {
        let s = Rc::new(Self { ui: ui.as_weak(), e: RefCell::default(), linhas: Rc::default(), prova: Timer::default() });
        let t = ui.global::<Aq>();
        t.set_linhas(ModelRc::from(s.linhas.clone()));
        let r = s.clone(); t.on_buscou(move || { r.menu(); r.montar(true, None) });
        let r = s.clone(); t.on_rolou(move || r.pintar_linhas());
        let r = s.clone(); t.on_escolher(move |i| { r.menu(); r.lembrar_busca(); r.escolher(Some(i as usize)) });
        let r = s.clone(); t.on_acao(move |a, v| r.acao(&a, &v));
        let r = s.clone(); t.on_medidas(move |w, h| { { let mut e = r.e.borrow_mut(); (e.w, e.h) = (w.into(), h.into()) } r.detalhe() });
        let r = s.clone(); t.on_ponto(move |x, y| { use slint::Model; let p = r.t(|t| t.get_pontos()); let d = |p: &PontoAq| (p.x - x).hypot(p.y - y);
            if let Some(q) = p.iter().min_by(|a, b| d(a).total_cmp(&d(b))) && d(&q) < 24. { r.e.borrow_mut().ponto = q.num as usize - 1; r.detalhe() } });
        let r = s.clone(); t.on_roda_forca(move |d| { let f = r.e.borrow().forca; r.forcar(f + d) });
        s
    }
    fn t<T>(&self, f: impl FnOnce(Aq) -> T) -> T { f(self.ui.upgrade().expect("janela").global::<Aq>()) }
    fn menu(&self) { self.t(|t| t.set_menu_fonte(false)); if let Some(ui) = self.ui.upgrade() { ui.global::<Pd>().set_menu(0) } }

    pub fn abrir(&self) {
        let mut saida = None; app(|a| saida = a.saida());
        let busca = texto("aqbusca").unwrap_or_default();
        { let mut e = self.e.borrow_mut(); let tipo = e.tipo; let (w, h) = (e.w, e.h); let minis = std::mem::take(&mut e.minis);
          *e = Estado { aberta: true, antes: atual(), det: saida.and_then(|s| detectado(&s)), forca: 100, tipo, w, h, minis, abertura: (tipo, sim(&estado("aqVivo"), false), texto("aqmodo").unwrap_or("param".into()), busca.clone()), ..Default::default() } }
        self.t(|t| { t.set_busca(busca.into()); t.set_menu_fonte(false) });
        self.montar(false, None);
    }
    /// Leaving the section: what was only heard goes back.
    pub fn soltar(&self) { if self.e.borrow().aberta { self.prova.stop(); por(self.e.borrow().antes.clone()); self.e.borrow_mut().aberta = false } }

    /// List for the search and type; `fixo` = one picked from history or favorites, shown even outside the search.
    fn montar(&self, topo: bool, fixo: Option<usize>) {
        let b = self.t(|t| t.get_busca()).to_string();
        salvar("aqbusca", b.as_str());
        let (tem, i, tipo, n) = {
            let mut e = self.e.borrow_mut();
            let mut v = buscar(&b, e.tipo);
            let n = v.len();
            if let Some(f) = fixo && !v.contains(&f) { v.insert(0, f) }
            let a = e.antes["nome"].as_str().and_then(|n| v.iter().position(|i| FONES[*i].nome == n));
            let i = fixo.and_then(|f| v.iter().position(|x| *x == f)).unwrap_or(if topo { 0 } else { a.or_else(|| if b.trim().is_empty() { e.det.and_then(|d| v.iter().position(|x| *x == d)) } else { None }).unwrap_or(0) });
            e.itens = v; e.sel = None;
            (!e.itens.is_empty(), i, e.tipo, n)
        };
        self.t(|t| {
            t.set_total(self.e.borrow().itens.len() as i32); t.set_tipo(tipo as i32);
            t.set_tipo_dica(format!("Tipo de fone: {} ({n} {}). Clique para trocar · botão direito para escolher", TIPO[tipo].1, if n == 1 { "fone" } else { "fones" }).into());
            t.set_rola((-(i as f32 - 2.) * ALT).min(0.));
            let q = b.trim();
            t.set_vazio(if tem { String::new() } else if q.is_empty() { "Nenhum fone deste tipo".into() } else { format!("Nenhum fone com “{q}”") }.into());
            t.set_vazio_sub(format!("{}{}", if q.is_empty() { "" } else { "Tente só o modelo, sem a marca (ex.: “HD 600”, “Buds2”). " }, if tipo > 0 { "Ou volte o filtro para Todos." } else { "" }).into());
        });
        self.escolher(tem.then_some(i));
    }
    fn escolher(&self, i: Option<usize>) {
        {
            let mut e = self.e.borrow_mut();
            e.sel = i;
            let f = i.and_then(|i| e.itens.get(i).copied());
            if f.is_some() && f != e.nome_sel {
                e.nome_sel = f; e.ponto = 0;
                let h = &FONES[f.unwrap()];
                let a = e.antes.clone();
                let mesmo = a["nome"] == h.nome;
                e.fonte = if mesmo { h.fontes.iter().position(|x| a["fonte"] == x.origem.as_str()).unwrap_or(0) } else { 0 };
                e.forca = if mesmo { num(&a["forca"], 100.) as i32 } else { 100 };
                e.grafica = if mesmo { a["eq"] == "grafica" } else { texto("aqmodo").as_deref() == Some("grafica") };
            }
            e.tirado = None;
        }
        self.pintar_linhas(); self.detalhe(); self.provar();
    }
    /// Only the rows in view exist.
    fn pintar_linhas(&self) {
        let (rola, busca) = self.t(|t| (-t.get_rola(), norm(&t.get_busca())));
        let favs = lista("aqFavoritos");
        let mut e = self.e.borrow_mut();
        let a = ((rola / ALT) as usize).saturating_sub(3);
        let z = (a + 18).min(e.itens.len());
        let mut v = vec![];
        for i in a..z {
            let id = e.itens[i];
            let h = &FONES[id];
            let curva = e.minis.entry(id).or_insert_with(|| { let r = Resposta::param(&bandas(&h.fontes[0].filtros(false, 100))); let mut p = String::new();
                for i in 0..=36 { let _ = write!(p, "{}{:.1} {:.1}", if i == 0 { 'M' } else { 'L' }, f64::from(i) * 74. / 36., (15. - r.db(20. * 1000f64.powf(f64::from(i) / 36.)) * 1.5).clamp(1., 29.)); } p.into() }).clone();
            // "(ANC off)" goes to the second line: at the end of the name it would be cut
            let (nome, qual) = h.nome.strip_suffix(')').and_then(|n| n.rsplit_once('(')).filter(|(n, _)| !n.trim().is_empty()).map_or((h.nome, ""), |(n, q)| (n.trim_end(), q));
            let k = norm(nome);
            let (x, y) = busca.split_whitespace().next().filter(|_| k.len() == nome.len()).and_then(|p| k.find(p).map(|i| (i, i + p.len()))).unwrap_or((nome.len(), nome.len()));
            let n = h.fontes.len();
            v.push(LinhaAq { i: i as i32, a: nome[..x].into(), m: nome[x..y].into(), z: nome[y..].into(), qual: qual.into(),
                sub: format!("{}{}·{n} {}", if e.det == Some(id) { "Conectado agora · " } else { "" }, if qual.is_empty() { format!("{} ", TIPO[h.tipo].1) } else { String::new() }, if n > 1 { "medições" } else { "medição" }).into(),
                fav: favs.iter().any(|f| f == h.nome), sel: e.sel == Some(i), ap: e.antes["nome"] == h.nome, curva });
        }
        drop(e);
        igualar(&self.linhas, v);
    }
    fn igual_ao_aplicado(&self) -> bool {
        let e = self.e.borrow();
        let Some(h) = e.nome_sel.filter(|_| e.sel.is_some()).map(|i| &FONES[i]) else { return false };
        e.tirado.is_none() && e.antes["nome"] == h.nome && e.antes["fonte"] == h.fontes[e.fonte].origem.as_str() && (e.antes["eq"] == "grafica") == e.grafica && num(&e.antes["forca"], 100.) as i32 == e.forca
    }
    fn detalhe(&self) {
        let igual = self.igual_ao_aplicado();
        let e = self.e.borrow();
        if !e.aberta { return }
        self.t(|t| {
            t.set_vivo(sim(&estado("aqVivo"), false)); t.set_tem_favs(!lista("aqFavoritos").is_empty());
            t.set_removido(e.tirado.is_some()); t.set_pode_tirar(e.tirado.is_some() || !atual().is_null()); t.set_pode(e.tirado.is_some() || (e.sel.is_some() && !igual));
            t.set_existe(e.sel.is_some());
            let Some(h) = e.nome_sel.filter(|_| e.sel.is_some()).map(|i| &FONES[i]) else { return };
            let (f, varias) = (&h.fontes[e.fonte], h.fontes.len() > 1);
            let nome_f = |i: usize| -> SharedString { format!("{}{}", if varias && i == 0 { "★ " } else { "" }, h.fontes[i].origem).into() };
            t.set_nome(h.nome.into());
            t.set_sub(if varias { format!("{} · {} medições · ★ é a recomendada", TIPO[h.tipo].1, h.fontes.len()) } else { format!("{} · medição única", TIPO[h.tipo].1) }.into());
            t.set_uso(e.antes["nome"] == h.nome && (e.antes["eq"] == "grafica") == e.grafica);
            t.set_modo(!e.grafica as i32); t.set_fonte(nome_f(e.fonte)); t.set_fontes(modelo((0..h.fontes.len()).map(nome_f).collect())); t.set_qual_fonte(e.fonte as i32); t.set_forca(e.forca);
            let bs = f.filtros(e.grafica, e.forca);
            let b = bandas(&bs);
            let pre = predef::folga(&b);
            t.set_nota(if e.forca == 0 { "Sem correção: o fone toca como ele é.".into() } else { format!("{}{}O seu equalizador continua valendo por cima.", if e.grafica { "As 10 bandas da EQ gráfica. " } else { "Os filtros da EQ paramétrica: clique num ponto para ver os valores. " }, if pre < 0. { "O pré-amp baixa o volume para não distorcer. " } else { "" }) }.into());
            let lim = if f.filtros(e.grafica, 100).iter().any(|b| b.3.abs() > 15.) { 20. } else { 15. };
            t.set_lim(lim as f32);
            let txt = |v: f64| { let r = (v * 10.).round() / 10. + 0.; format!("{}{}", if r > 0. { "+" } else { "" }, r.to_string().replace('.', ",")) };
            t.set_pre(FaderAq { nome: "Pré-amp".into(), v: pre as f32, txt: txt(pre).into() });
            let (w, hh) = (e.w, e.h);
            if w < 50. || hh < 50. { return }
            let r = Resposta::param(&b);
            let mut c = String::new();
            if e.grafica {
                t.set_faders(modelo(bs.iter().zip(["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"]).map(|(b, n)| FaderAq { nome: n.into(), v: b.3 as f32, txt: txt(b.3).into() }).collect()));
                t.set_pontos(modelo(vec![])); t.set_giros(modelo(vec![]));
                let y = |v: f64| 32. + (lim - v) / (2. * lim) * (hh - 112.);
                let m = Monotona::nova(std::array::from_fn(|i| (i as f64 + 0.5) * w / 10.), std::array::from_fn(|i| y(bs[i].3)));
                for i in 0..=120 { let x = w * f64::from(i) / 120.; let _ = write!(c, "{}{x:.1} {:.1}", if i == 0 { 'M' } else { 'L' }, m.em(x)); }
            } else {
                t.set_faders(modelo(vec![]));
                let x = |f: f64| 22. + (f / 20.).ln() / 1000f64.ln() * (w - 44.);
                let y = |v: f64| hh / 2. - v / lim * (hh / 2. - 24.);
                for i in 0..=180 { let px = w * f64::from(i) / 180.; let _ = write!(c, "{}{px:.1} {:.1}", if i == 0 { 'M' } else { 'L' }, y(r.db((20. * 1000f64.powf((px - 22.) / (w - 44.))).clamp(20., 20000.))).clamp(2., hh - 2.)); }
                let s = e.ponto.min(bs.len() - 1);
                let mut p: Vec<PontoAq> = bs.iter().enumerate().map(|(i, b)| PontoAq { x: x(b.1) as f32, y: y(b.3) as f32, num: i as i32 + 1, sel: i == s }).collect();
                p.sort_by_key(|p| p.sel);
                t.set_pontos(modelo(p));
                let (k, fr, q, g) = bs[s];
                t.set_tipo_ponto(match k { "pico" => 0, "grave" => 1, _ => 2 });
                let hz = if fr >= 1000. { format!("{} kHz", ((fr / 100.).round() / 10.).to_string().replace('.', ",")) } else { format!("{} Hz", fr.round()) };
                let gi = |n: &str, t: String, v: f64, z| GiroAq { nome: n.into(), txt: t.into(), n: v.clamp(0., 1.) as f32, z };
                t.set_giros(modelo(vec![gi("Ganho", format!("{} dB", txt(g)), (g + 15.) / 30., 0.5), gi("Frequência", hz, (fr / 20.).ln() / 1000f64.ln(), 0.), gi("Largura", format!("{q:.2}").replace('.', ","), (q - 0.1) / 9.9, 0.)]));
            }
            t.set_curva(c.into());
        });
    }

    fn correcao(&self) -> Value {
        let e = self.e.borrow();
        let Some(h) = e.nome_sel.filter(|_| e.sel.is_some() && e.forca > 0).map(|i| &FONES[i]) else { return Value::Null };
        let b = h.fontes[e.fonte].filtros(e.grafica, e.forca);
        json!({ "nome": h.nome, "tipo": TIPO[h.tipo].0, "fonte": h.fontes[e.fonte].origem, "eq": if e.grafica { "grafica" } else { "param" }, "forca": e.forca, "pre": predef::folga(&bandas(&b)), "b": b, "on": true })
    }
    /// "Ouvir ao selecionar": the chosen one plays, a moment after the last change.
    fn provar(&self) {
        self.prova.stop();
        if !sim(&estado("aqVivo"), false) || self.e.borrow().sel.is_none() { return }
        self.prova.start(TimerMode::SingleShot, Duration::from_millis(120), || app(|a| { let c = a.autoeq.correcao(); por(c); a.autoeq.detalhe() }));
    }
    pub fn forcar(&self, v: i32) { let v = v.clamp(0, 100); { let mut e = self.e.borrow_mut(); if e.forca == v { return } e.forca = v; e.tirado = None } self.detalhe(); self.provar() }
    fn lembrar_busca(&self) {
        let b = self.t(|t| t.get_busca()).trim().to_string();
        if b.chars().count() < 2 { return }
        let mut l = lista("aqBuscas"); l.retain(|x| x.to_lowercase() != b.to_lowercase()); l.insert(0, b); l.truncate(5); guardar("aqBuscas", l);
    }
    fn tipo(&self, t: usize) { self.e.borrow_mut().tipo = t; self.montar(true, None) }

    fn acao(&self, a: &str, v: &str) {
        let n: i32 = v.parse::<f64>().map_or(0, |v| v as i32);
        if a != "forca" { self.menu() }
        let abre = |t: &str, i: Vec<ItemMenu>| app(|a| a.predefs.abrir_menu(3, t, i));
        let fone = |pre: &str, n: &str| ItemMenu { id: format!("aq{pre}:{n}").into(), ic: match FONES.iter().find(|h| h.nome == n).map_or(1, |h| h.tipo) { 2 => 7, 3 => 8, _ => 5 }, n: n.into(), ..Default::default() };
        let achar = |l: Vec<String>| l.into_iter().filter(|n| FONES.iter().any(|h| h.nome == n));
        match a {
            "tipo" => { let t = if v.is_empty() { (self.e.borrow().tipo + 1) % 4 } else { n as usize }; self.tipo(t) }
            "tipos" => app(|a| a.predefs.abrir_menu(4, "", vec![])),
            "buscas" => { let l = lista("aqBuscas"); if !l.is_empty() { abre("Pesquisas recentes", l.iter().map(|b| ItemMenu { id: format!("aqb:{b}").into(), ic: 9, n: b.as_str().into(), ..Default::default() }).collect()) } }
            "favs" => abre("Favoritos", achar(lista("aqFavoritos")).map(|n| fone("h", &n)).collect()),
            "hist" => {
                let mut i = vec![];
                if let Some(d) = self.e.borrow().det { i.push(ItemMenu { sub: "Conectado agora".into(), ..fone("h", FONES[d].nome) }) }
                i.extend(achar(lista("aqRecentes")).take(3).map(|n| fone("h", &n)));
                if i.is_empty() { abre("Nenhum fone aplicado ainda", i) } else { abre("Aplicados por último", i) }
            }
            "fav" => { let Some(h) = self.e.borrow().itens.get(n as usize).map(|i| FONES[*i].nome) else { return };
                let mut l = lista("aqFavoritos"); if l.iter().any(|x| x == h) { l.retain(|x| x != h) } else { l.insert(0, h.into()) } guardar("aqFavoritos", l); self.pintar_linhas(); self.detalhe() }
            "modo" => { salvar("aqmodo", if n == 0 { "grafica" } else { "param" }); { let mut e = self.e.borrow_mut(); e.grafica = n == 0; e.ponto = 0; e.tirado = None } self.detalhe(); self.provar() }
            "fonte" => { { let mut e = self.e.borrow_mut(); e.fonte = n as usize; e.ponto = 0; e.tirado = None } self.detalhe(); self.provar() }
            "forca" => self.forcar(n),
            "vivo" => { let on = !sim(&estado("aqVivo"), false); salvar("aqVivo", on); if on { self.provar() } else { self.prova.stop(); por(self.e.borrow().antes.clone()) } self.detalhe() }
            "tirar" => { self.prova.stop(); let t = self.e.borrow_mut().tirado.take(); match t { Some(v) => por(v), None => { self.e.borrow_mut().tirado = Some(atual()); por(Value::Null) } } self.detalhe() }
            "cancelar" => {
                self.prova.stop();
                let (antes, a) = { let mut e = self.e.borrow_mut(); e.tirado = None; e.nome_sel = None; e.tipo = e.abertura.0; (e.antes.clone(), e.abertura.clone()) };
                salvar("aqVivo", a.1); salvar("aqmodo", a.2); self.t(|t| t.set_busca(a.3.into())); por(antes); self.montar(false, None);
            }
            "usar" => self.usar(),
            _ => {}
        }
    }
    fn usar(&self) {
        self.prova.stop();
        self.lembrar_busca();
        let (tirou, igual, sel) = (self.e.borrow().tirado.is_some(), self.igual_ao_aplicado(), self.e.borrow().sel);
        if !tirou && sel.is_none() { return }
        let c = if tirou { Value::Null } else { self.correcao() };
        if !igual {
            por(c.clone());
            let txt = match c["nome"].as_str() {
                Some(n) => { let mut l = lista("aqRecentes"); l.retain(|x| x != n); l.insert(0, n.into()); l.truncate(6); guardar("aqRecentes", l); format!("AutoEQ ligado: {n} ({})", if c["eq"] == "grafica" { "gráfica" } else { "paramétrica" }) }
                None => "AutoEQ removido".into(),
            };
            app(|a| a.recado_por(&txt, 3200));
        }
        // the section shows itself again with the new state
        { let mut e = self.e.borrow_mut(); e.antes = c; e.tirado = None }
        self.pintar_linhas(); self.detalhe();
    }
    /// Picked from a pop-up under the search.
    pub fn item(&self, id: &str) {
        if let Some(b) = id.strip_prefix("aqb:") { self.t(|t| t.set_busca(b.into())); return self.montar(true, None) }
        if let Some(f) = id.strip_prefix("aqh:").and_then(|n| FONES.iter().position(|h| h.nome == n)) { self.e.borrow_mut().tipo = 0; self.montar(false, Some(f)) }
    }
    pub fn tecla(&self, t: &str) -> bool {
        let k = |k: Key| t == SharedString::from(k).as_str();
        let pop = self.ui.upgrade().is_some_and(|u| u.global::<Pd>().get_menu() != 0);
        if k(Key::Escape) { if pop || self.t(|t| t.get_menu_fonte()) { self.menu() } else { app(|a| a.predefs.fechar()) } return true }
        if k(Key::Return) { if self.t(|t| t.get_menu_fonte()) { self.menu() } else if self.t(|t| t.get_pode()) { self.usar() } return true }
        let d: i64 = if k(Key::DownArrow) { 1 } else if k(Key::UpArrow) { -1 } else if k(Key::PageDown) { 8 } else if k(Key::PageUp) { -8 } else { return false };
        let (n, i) = { let e = self.e.borrow(); (e.itens.len() as i64, e.sel.unwrap_or(0) as i64) };
        if self.t(|t| t.get_menu_fonte()) { let f = { let e = self.e.borrow(); (e.fonte as i64 + d.signum()).clamp(0, e.nome_sel.map_or(1, |h| FONES[h].fontes.len()) as i64 - 1) }; self.e.borrow_mut().fonte = f as usize; self.detalhe(); self.provar(); return true }
        if n > 0 { let i = (i + d).clamp(0, n - 1); let y = i as f32 * ALT;
            self.t(|t| { let (r, v) = (-t.get_rola(), t.get_altura()); if y < r { t.set_rola(-y) } else if y + ALT > r + v { t.set_rola(v - y - ALT) } });
            self.escolher(Some(i as usize)) }
        true
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn dados_e_busca() {
        assert_eq!(FONES.iter().map(|h| h.fontes.len()).sum::<usize>(), 8850);
        assert!(FONES.iter().flat_map(|h| &h.fontes).all(|f| f.filtros(true, 100).len() == 10 && !f.filtros(false, 100).is_empty()));
        let n = |t: &str| FONES[buscar(t, 0)[0]].nome;
        assert_eq!((n("hd 600"), n("SENNHEISER HD 600")), ("Sennheiser HD 600", "Sennheiser HD 600"));
        assert!(buscar("hd 600", 2).iter().all(|i| FONES[*i].tipo == 2));
        assert!(buscar("nada disso existe", 0).is_empty());
        assert_eq!(detectado("Fones de ouvido (Galaxy Buds2 Pro)").map(|i| FONES[i].nome.contains("Buds2 Pro")), Some(true));
        assert_eq!(detectado("Alto-falantes (JBL Flip 7)"), None);
    }
    #[test] fn forca_baixa_os_filtros() {
        let f = &FONES[buscar("1Custom SA02", 0)[0]].fontes[0];
        assert_eq!(f.filtros(false, 100)[0], ("grave", 105., 0.7, 5.5));
        assert_eq!(f.filtros(false, 50)[0].3, 2.75);
        assert_eq!(predef::folga(&bandas(&f.filtros(false, 100))), -5.7);
        assert_eq!(predef::folga(&bandas(&f.filtros(false, 0))), 0.);
    }
}
