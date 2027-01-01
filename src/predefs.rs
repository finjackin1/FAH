//! Predefinições window: list of presets, details of the chosen one, "Quando ele entra", files. Texts and rules are those of the C# FAH (eq-presets.js).
use crate::{EfeitoPd, Ficha, ItemMenu, ItemPd, Janela, Pd, ajustes::{capas, nome_mods, nome_tecla}, app::{app, tracos}, icones::icone, sistema::{self, Arquivo}};
use fah::{base::{estado, num, salvar, sim}, filtro::{Banda, Resposta}, motor::aparelhos, predef};
use serde_json::{Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, platform::Key, winit_030::winit::{event::{ElementState, KeyEvent}, keyboard::{KeyCode, ModifiersState, PhysicalKey}}};
use std::{cell::RefCell, rc::Rc, time::Duration};

type Programa = (String, String, String);
#[derive(Default)]
struct Janelinha {
    aberta: bool, aba: i32, sel: String, vivo_mudou: bool, saida_mudou: bool, novo: bool,
    /// at the opening: chosen preset, "Aplicar ao selecionar", sound, target
    antes: Option<(String, bool, (Value, Value), Value)>,
    /// lists before the last action, for "Desfazer"
    desfaz: Option<(Value, String)>,
    grava: bool, parcial: String, msg: String, escolhendo: bool, progs: Option<Vec<Programa>>,
}
pub struct Predefs { ui: slint::Weak<Janela>, j: RefCell<Janelinha>, lista: Rc<VecModel<ItemPd>>, aviso: Timer }

/// Rows that did not change keep their place on screen (hover and double clicks survive).
pub fn igualar<T: Clone + PartialEq + 'static>(m: &VecModel<T>, novo: Vec<T>) {
    use slint::Model;
    if m.row_count() != novo.len() { return m.set_vec(novo) }
    for (i, n) in novo.into_iter().enumerate() { if m.row_data(i).as_ref() != Some(&n) { m.set_row_data(i, n) } }
}
pub fn modelo<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> { ModelRc::new(VecModel::from(v)) }
/// Lower case, no accents.
pub fn norm(t: &str) -> String {
    t.to_lowercase().chars().map(|c| match c { 'á' | 'à' | 'â' | 'ã' | 'ä' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'í' | 'ì' | 'î' | 'ï' => 'i', 'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' => 'o', 'ú' | 'ù' | 'û' | 'ü' => 'u', 'ç' => 'c', 'ñ' => 'n', c => c }).collect()
}
pub fn db(v: f64) -> String { let r = (v * 10.).round() / 10.; format!("{}{}", if r > 0. { "+" } else if r < 0. { "−" } else { "" }, r.abs().to_string().replace('.', ",")) }
const NOME: [(&str, &str, i32, &str); 4] = [("eq", "Equalizador", 0, "ajusta o volume de cada faixa de frequência do som."), ("tom", "Graves e agudos", 1, "realça ou reduz os graves e os agudos, por cima do equalizador."),
    ("lim", "Limite", 2, "não deixa o som passar de um volume máximo, para não estourar."), ("aq", "AutoEQ", 3, "correção medida do seu fone, aplicada por cima do seu equalizador.")];
fn nome(k: &str) -> &'static str { NOME.iter().find(|n| n.0 == k).map_or("", |n| n.1) }
fn valor(k: &str, s: &Value) -> String {
    match k {
        "tom" => format!("Graves {} dB, agudos {} dB", db(num(&s["bass"], 0.)), db(num(&s["treble"], 0.))),
        "lim" => if num(&s["teto"], 0.) >= 0. { "Desligado".into() } else { format!("Teto {} dB", db(num(&s["teto"], 0.))) },
        "aq" => match s["autoeq"]["nome"].as_str() { Some(n) => { let f = num(&s["autoeq"]["forca"], 100.); if f < 100. { format!("{n}, {f} %") } else { n.into() } } None => "Sem AutoEQ".into() },
        _ => "Sem equalizador".into(),
    }
}
fn tracejado(b: &[Banda], w: f64, h: f64) -> String { let r = Resposta::param(b); tracos((0..=160).map(|i| { let x = w * i as f64 / 160.; (x, h / 2. - r.db(20. * 1000f64.powf(x / w)) / 15. * (h / 2. - 2.)) }), 6., 5.) }

impl Predefs {
    pub fn nova(ui: &Janela) -> Rc<Self> {
        let s = Rc::new(Self { ui: ui.as_weak(), j: RefCell::default(), lista: Rc::default(), aviso: Timer::default() });
        let t = ui.global::<Pd>();
        t.set_lista(ModelRc::from(s.lista.clone()));
        let r = s.clone(); t.on_buscou(move || { r.menu(0); r.pintar_lista() });
        let r = s.clone(); t.on_escolher(move |n| r.escolher(&n));
        let r = s.clone(); t.on_acao(move |a, v| r.acao(&a, &v));
        t.on_tecla_de(|k, busca| { let mut u = false; app(|a| u = if a.predefs.j.borrow().aba == 1 { a.autoeq.tecla(&k) } else { a.predefs.tecla_em(&k, false, busca) }); u });
        s
    }
    fn t<T>(&self, f: impl FnOnce(Pd) -> T) -> T { f(self.ui.upgrade().expect("janela").global::<Pd>()) }
    pub fn aberta(&self) -> bool { self.j.borrow().aberta }
    pub fn gravando(&self) -> bool { self.j.borrow().grava }
    fn saida() -> Option<String> { let mut r = None; app(|a| r = a.saida()); r }
    fn sel(&self) -> String { self.j.borrow().sel.clone() }

    pub fn abrir(&self) {
        if self.aberta() { return }
        std::thread::spawn(crate::autoeq::preparar);
        let e = estado("eq2");
        let n = |k: &str| e[k].as_str().filter(|n| predef::existe(&e, n)).map(str::to_string);
        let sel = n("preset").or(n("ultimo")).or(predef::meus(&e).first().cloned()).unwrap_or(predef::FABRICA[0].0.into());
        *self.j.borrow_mut() = Janelinha { aberta: true, antes: Some((sel.clone(), sim(&estado("eqpVivo"), false), predef::guardar(&e), e["alvo"].clone())), sel, ..Default::default() };
        self.t(|t| { t.set_busca("".into()); t.set_menu(0); t.set_renomeia(false); t.set_aviso("".into()); t.set_aba(0); t.set_rola(0.); t.set_aberta(true) });
        self.pintar(); self.ver();
    }
    /// Closing without "Usar este preset" puts back the sound that was only heard.
    /// Fills the window without opening it, see App::aquecer.
    pub fn aquecer(&self) {
        if self.aberta() { return }
        *self.j.borrow_mut() = Janelinha { aberta: true, sel: predef::FABRICA[0].0.into(), ..Default::default() };
        self.pintar();
        *self.j.borrow_mut() = Janelinha::default();
    }
    pub fn fechar(&self) {
        if !self.aberta() { return }
        if self.j.borrow().aba == 1 { app(|a| a.autoeq.soltar()) }
        self.devolver();
        self.sumir();
    }
    fn sumir(&self) { *self.j.borrow_mut() = Janelinha::default(); self.aviso.stop(); self.t(|t| { t.set_aberta(false); t.set_escrevendo(false); t.set_menu(0); t.set_renomeia(false) }); if let Some(ui) = self.ui.upgrade() { ui.global::<crate::Dica>().set_texto("".into()) } }
    /// Back to the sound of the opening, unless a device or program took over meanwhile.
    fn devolver(&self) {
        let j = self.j.borrow();
        let mut e = estado("eq2");
        if let Some(a) = &j.antes && j.vivo_mudou && !j.saida_mudou && e["alvo"] == a.3 { predef::voltar(&mut e, &a.2); drop(j); Self::por(e) } else { drop(j) }
        self.j.borrow_mut().vivo_mudou = false;
    }
    fn por(e: Value) { salvar("eq2", e); app(|a| a.eq.recarregar(0)) }
    /// A change in the lists: what plays follows when it is about the preset or device in use.
    fn mexer<T>(&self, conteudo: Option<&str>, f: impl FnOnce(&mut Value) -> T) -> T {
        let mut e = estado("eq2");
        let (s, ab) = (Self::saida(), sistema::abertos());
        let antes = predef::fonte(&e, s.as_deref(), &ab);
        let r = f(&mut e);
        let depois = predef::fonte(&e, s.as_deref(), &ab);
        let mut toca = false;
        if antes != depois || conteudo.is_some_and(|n| depois.1 == n) { toca = predef::trocar(&mut e, s.as_deref(), &ab, true); if antes != depois { self.j.borrow_mut().saida_mudou = true } }
        else if let Some(n) = conteudo && e["preset"] == n { predef::sobre(&mut e, n); toca = true }
        if toca { Self::por(e) } else { salvar("eq2", e); app(|a| a.eq_mudou()) }
        r
    }
    fn com_volta<T>(&self, conteudo: Option<&str>, f: impl FnOnce(&mut Value) -> T) -> T { let g = (estado("eq2"), self.sel()); let r = self.mexer(conteudo, f); self.j.borrow_mut().desfaz = Some(g); r }

    pub fn avisar(&self, t: &str, volta: bool) {
        if !volta { self.j.borrow_mut().desfaz = None }
        self.t(|p| { p.set_aviso(t.into()); p.set_aviso_volta(volta) });
        let u = self.ui.clone();
        self.aviso.start(TimerMode::SingleShot, Duration::from_secs(8), move || { if let Some(ui) = u.upgrade() { ui.global::<Pd>().set_aviso("".into()) } app(|a| a.predefs.j.borrow_mut().desfaz = None) });
    }
    fn menu(&self, m: i32) { self.t(|t| t.set_menu(m)) }
    pub fn abrir_menu(&self, m: i32, titulo: &str, itens: Vec<ItemMenu>) { self.t(|t| { t.set_menu_t(titulo.into()); t.set_menu_i(modelo(itens)); t.set_menu(m) }) }

    fn tocar(&self, n: &str) { let mut e = estado("eq2"); predef::sobre(&mut e, n); Self::por(e) }
    pub fn escolher(&self, n: &str) {
        if !self.nome_pronto() { return }
        if !predef::existe(&estado("eq2"), n) { return }
        { let mut j = self.j.borrow_mut(); if j.sel != n { j.grava = false; j.escolhendo = false } j.sel = n.into() }
        self.menu(0);
        if sim(&estado("eqpVivo"), false) { self.tocar(n); self.j.borrow_mut().vivo_mudou = true }
        self.pintar();
    }

    pub fn acao(&self, a: &str, v: &str) {
        if !matches!(a, "tecla" | "fora") { self.parar_tecla() }
        if !matches!(a, "nome" | "sem-nome" | "cancelar" | "fechar") && !self.nome_pronto() { return }
        let n = self.sel();
        match a {
            "fora" => { self.menu(0); self.parar_tecla() }
            "fechar" => self.fechar(),
            "aba" => self.aba(v.parse().unwrap_or(0)),
            "item" => { self.menu(0); self.item(v) }
            "usar" => { let e = estado("eq2"); if !predef::existe(&e, &n) { return } if e["preset"] != n.as_str() { self.tocar(&n) } self.sumir(); app(|a| a.recado(&format!("Preset: {n}"))) }
            "cancelar" => {
                self.devolver(); self.menu(0); self.t(|t| { t.set_renomeia(false); t.set_busca("".into()) });
                let (sel, vivo) = { let mut j = self.j.borrow_mut(); j.escolhendo = false; let Some(a) = &j.antes else { return }; let r = (a.0.clone(), a.1); if predef::existe(&estado("eq2"), &r.0) { j.sel = r.0.clone() } r };
                let _ = sel; salvar("eqpVivo", vivo); self.pintar(); self.ver();
            }
            "vivo" => {
                let on = !sim(&estado("eqpVivo"), false); salvar("eqpVivo", on);
                if on { if estado("eq2")["preset"] != n.as_str() && predef::existe(&estado("eq2"), &n) { self.tocar(&n); self.j.borrow_mut().vivo_mudou = true } } else { self.devolver() }
                self.pintar();
            }
            "fav" => { let mut e = estado("eq2"); let on = !predef::favorito(&e, v); let r = predef::favoritar(&mut e, v, on); salvar("eq2", e); app(|a| a.eq_mudou()); if let Err(t) = r { self.avisar(&t, false) } self.pintar() }
            "favs" => { let e = estado("eq2"); self.abrir_menu(3, "Favoritos", fah::base::textos(&e["favs"]).into_iter().filter(|n| predef::existe(&e, n)).map(|n| ItemMenu { id: format!("ph:{n}").into(), ic: 6, n: n.into(), ..Default::default() }).collect()) }
            "menu" => self.menu_acoes(),
            "novo" => { let n = self.com_volta(None, |e| predef::novo(e, "Meu preset")); self.j.borrow_mut().desfaz = None; self.nasceu(n) }
            "renomear" => self.renomear(false),
            "nome" => { self.nome_pronto(); }
            "sem-nome" => { self.t(|t| { t.set_renomeia(false); t.set_escrevendo(false) }); self.pintar() }
            "importar" => sistema::escolher("Importar presets", ("Presets", "*.fahpreset;*.json;*.txt"), Arquivo::Abrir, |a, p| a.predefs.importar(&p)),
            "efeito" => {
                let on = !predef::efeitos(&estado("eq2"), &n).iter().any(|x| x.0 == v && x.1);
                match self.com_volta(Some(&n), |e| predef::parte(e, &n, v, on)) { Ok(()) => self.avisar(&format!("{} {} em “{n}”", nome(v), if on { "ligado" } else { "desligado" }), true), Err(t) => self.avisar(t, false) }
                self.pintar();
            }
            "desfazer" => {
                let Some((antes, sel)) = self.j.borrow_mut().desfaz.take() else { return };
                let toca = estado("eq2")["preset"].as_str().unwrap_or("").to_string();
                let mudou = antes["meus"][&toca] != estado("eq2")["meus"][&toca] && predef::meu(&antes, &toca);
                self.mexer(Some(&toca).filter(|_| mudou).map(|x| x.as_str()), |e| predef::repor(e, &antes));
                sistema::atalhos_preset(); self.j.borrow_mut().sel = sel; self.t(|t| t.set_aviso("".into())); self.pintar(); self.ver();
            }
            "tecla" => { let g = self.gravando(); self.parar_tecla(); if !g { let mut j = self.j.borrow_mut(); j.grava = true; j.parcial.clear(); j.msg.clear() } self.pintar() }
            "semtecla" => { let mut e = estado("eq2"); predef::tecla(&mut e, &n, ""); salvar("eq2", e); sistema::atalhos_preset(); self.pintar() }
            "addap" => self.menu_aparelhos(),
            "tirarap" => { self.com_volta(None, |e| predef::travar(e, v, None)); self.avisar(&format!("“{}” não usa mais “{n}”", predef::curto(v, &[])), true); self.pintar() }
            "addprog" => {
                { let mut j = self.j.borrow_mut(); j.escolhendo = true; j.progs = None }
                self.pintar();
                std::thread::spawn(|| { let l = sistema::com_janela(); sistema::na_tela(move |a| { a.predefs.j.borrow_mut().progs = Some(l); a.predefs.pintar() }) });
            }
            "fimprog" => { self.j.borrow_mut().escolhendo = false; self.pintar() }
            "procurar" => sistema::escolher("Escolher programa", ("Programas", "*.exe"), Arquivo::Abrir, |a, p| if let Some(p) = sistema::programa(&p) { a.predefs.por_programa(p) }),
            "poeprog" => { let p = self.j.borrow().progs.iter().flatten().find(|p| p.0 == v).cloned(); if let Some(p) = p { self.por_programa(p) } }
            "tirarprog" => { let q = estado("eq2")["programas"][v]["nome"].as_str().unwrap_or(v).to_string(); self.com_volta(None, |e| predef::programa(e, v, Value::Null)); self.avisar(&format!("“{q}” não troca mais o preset"), true); self.pintar() }
            _ => {}
        }
    }
    fn item(&self, id: &str) {
        let n = self.sel();
        if let Some(p) = id.strip_prefix("ph:") { self.t(|t| t.set_busca("".into())); self.escolher(p); return self.ver() }
        if let Some(x) = id.strip_prefix("ap:") {
            self.com_volta(None, |e| predef::travar(e, x, Some(&n)));
            self.avisar(&format!("Em “{}”, o FAH usa “{n}”", predef::curto(x, &[])), true);
            return self.pintar();
        }
        if id.starts_with("aq") { return app(|a| a.autoeq.item(id)) }
        let exporta = |ns: Vec<String>, nome: &str| { let t = predef::exportar(&estado("eq2"), &ns); sistema::escolher("Exportar presets", ("Presets do FAH", "*.fahpreset"), Arquivo::Salvar(nome.into()), move |a, p| {
            let ok = std::fs::write(&p, t).is_ok(); let q = std::path::Path::new(&p).file_name().unwrap_or_default().to_string_lossy().into_owned();
            a.predefs.avisar(&if ok { format!("Salvo em “{q}”") } else { "Não consegui salvar o arquivo.".into() }, false) }) };
        match id {
            "renomear" => self.renomear(false),
            "sobrescrever" => { self.com_volta(None, |e| predef::gravar(e, &n)); self.avisar(&format!("“{n}” agora tem o som atual"), true); self.pintar() }
            "duplicar" => { let d = self.mexer(None, |e| predef::duplicar(e, &n)); self.nasceu(d) }
            "exportar1" => exporta(vec![n.clone()], &n),
            "todos" => exporta(predef::meus(&estado("eq2")), "Presets do FAH"),
            "apagar" => self.apagar(),
            _ => {}
        }
    }
    fn nasceu(&self, n: String) { self.j.borrow_mut().sel = n; self.t(|t| t.set_busca("".into())); self.pintar(); self.ver(); self.renomear(true) }
    fn apagar(&self) {
        let n = self.sel(); let l = predef::meus(&estado("eq2"));
        let Some(i) = l.iter().position(|x| *x == n) else { return };
        self.com_volta(None, |e| predef::apagar(e, &n));
        sistema::atalhos_preset();
        let r = predef::meus(&estado("eq2"));
        self.j.borrow_mut().sel = r.get(i.min(r.len().saturating_sub(1))).cloned().unwrap_or(predef::FABRICA[0].0.into());
        self.pintar(); self.ver(); self.avisar(&format!("“{n}” excluído"), true);
    }
    fn renomear(&self, novo: bool) {
        let n = self.sel();
        if !predef::meu(&estado("eq2"), &n) { return }
        self.j.borrow_mut().novo = novo;
        self.t(|t| { t.set_novo_nome(n.as_str().into()); t.set_sub_erro(false); if novo { t.set_sub("Dê um nome. Enter salva.".into()) } t.set_renomeia(true) });
    }
    /// Name being typed: saved. false = refused, the box stays open.
    fn nome_pronto(&self) -> bool {
        if !self.t(|t| t.get_renomeia()) { return true }
        let (n, b) = (self.sel(), self.t(|t| t.get_novo_nome()).to_string());
        let b: String = b.trim().chars().take(32).collect();
        let mut e = estado("eq2");
        if let Err(m) = predef::renomear(&mut e, &n, &b) { self.t(|t| { t.set_sub(m.into()); t.set_sub_erro(true) }); return false }
        salvar("eq2", e); sistema::atalhos_preset(); app(|a| a.eq_mudou());
        self.j.borrow_mut().sel = b; self.t(|t| { t.set_renomeia(false); t.set_escrevendo(false) }); self.pintar(); true
    }
    fn menu_acoes(&self) {
        let (e, n) = (estado("eq2"), self.sel());
        let (meu, nm) = (predef::meu(&e, &n), predef::meus(&e).len());
        let i = |id: &str, ic, n: &str, tec: &str| ItemMenu { id: id.into(), ic, n: n.into(), sub: "".into(), tec: tec.into() };
        let mut l = vec![];
        if meu { l.push(i("renomear", 0, "Renomear", "F2")); l.push(i("sobrescrever", 1, "Sobrescrever com o som atual", "")) }
        l.push(i("duplicar", 2, "Duplicar", ""));
        if meu { l.push(i("exportar1", 3, "Exportar este preset…", "")) }
        if nm > meu as usize { l.push(i("todos", 3, &format!("Exportar {} ({nm})…", if meu { "todos os meus" } else { "os meus" }), "")) }
        if meu { l.push(i("-", 0, "", "")); l.push(i("apagar", 4, "Excluir", "Delete")) }
        self.abrir_menu(1, "", l);
    }
    fn menu_aparelhos(&self) {
        let (e, n, s) = (estado("eq2"), self.sel(), Self::saida());
        let on: Vec<String> = aparelhos::reais(true).unwrap_or_default().into_iter().map(|p| p.nome).collect();
        let mut l: Vec<String> = s.iter().cloned().chain(on.iter().cloned()).chain(fah::base::textos(&estado("saidaHist"))).chain(e["travas"].as_object().into_iter().flatten().map(|x| x.0.clone())).collect();
        let mut visto = std::collections::HashSet::new();
        l.retain(|a| !a.is_empty() && e["travas"][a] != n.as_str() && visto.insert(a.clone()));
        let itens: Vec<ItemMenu> = l.iter().map(|a| { let u = e["travas"][a].as_str().filter(|t| predef::existe(&e, t));
            ItemMenu { id: format!("ap:{a}").into(), ic: 5, n: predef::curto(a, &l).into(), sub: format!("{}{}", if s.as_ref() == Some(a) { "Tocando agora" } else if on.contains(a) { "Conectado" } else { "Desconectado" }, u.map_or(String::new(), |t| format!(" · hoje usa “{t}”"))).into(), tec: "".into() } }).collect();
        if itens.is_empty() { self.abrir_menu(2, "Nenhum outro aparelho de som encontrado.", vec![]) } else { self.abrir_menu(2, "Escolha o aparelho", itens) }
    }
    fn por_programa(&self, p: Programa) {
        if !self.aberta() { return }
        let n = self.sel();
        self.com_volta(None, |e| predef::programa(e, &p.0, json!({ "p": n, "nome": p.1, "arq": p.2 })));
        self.j.borrow_mut().escolhendo = false;
        self.pintar(); self.avisar(&format!("Com “{}” aberto, o FAH usa “{n}”", p.1), true);
    }
    fn importar(&self, arq: &str) {
        if !self.aberta() { return }
        let Ok(b) = std::fs::read(arq) else { return self.avisar("Não consegui ler esse arquivo.", false) };
        let txt = String::from_utf8_lossy(&b).into_owned();
        let mut e = estado("eq2");
        if txt.trim_start_matches('\u{feff}').trim_start().starts_with('{') {
            let r = match predef::importar(&mut e, &txt) { Ok(r) => r, Err(t) => return self.avisar(t, false) };
            salvar("eq2", e);
            if let Some(n) = r.nomes.first() { self.j.borrow_mut().sel = n.clone(); self.t(|t| t.set_busca("".into())) }
            self.pintar(); self.ver();
            let ja = match r.iguais { 0 => String::new(), 1 => ". 1 já estava aqui".into(), k => format!(". {k} já estavam aqui") };
            return self.avisar(&match r.nomes.len() { 0 if r.iguais > 0 => "Esses presets já estavam aqui.".into(), 0 => "Não achei presets que o FAH consiga usar nesse arquivo.".into(), 1 => format!("Importei “{}”{ja}", r.nomes[0]), k => format!("Importei {k} presets{ja}") }, false);
        }
        let nome = std::path::Path::new(arq).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        match predef::importar_peace(&mut e, &txt, &nome) {
            Ok((n, ..)) => { Self::por(e); self.j.borrow_mut().sel = n.clone(); self.t(|t| t.set_busca("".into())); self.pintar(); self.ver(); self.avisar(&format!("Importei “{n}” do Peace / Equalizer APO. Ele já está tocando"), false) }
            Err(t) => self.avisar(t, false),
        }
    }
    fn aba(&self, v: i32) {
        if self.j.borrow().aba == v { return }
        self.menu(0);
        if v == 1 { self.devolver() } else { app(|a| a.autoeq.soltar()) }
        { let mut j = self.j.borrow_mut(); j.aba = v; j.escolhendo = false }
        self.t(|t| t.set_aviso("".into()));
        if v == 1 { app(|a| a.autoeq.abrir()) }
        self.t(|t| t.set_aba(v));
        self.pintar();
    }

    // ---- hotkey of the preset
    fn parar_tecla(&self) { let g = { let mut j = self.j.borrow_mut(); j.parcial.clear(); j.msg.clear(); std::mem::take(&mut j.grava) }; if g { self.pintar() } }
    pub fn mudou_mods(&self, m: ModifiersState) { if self.gravando() { let t = nome_mods(m); self.j.borrow_mut().parcial = if t.is_empty() { t } else { t + " + …" }; self.pintar() } }
    pub fn gravar_tecla(&self, e: &KeyEvent, m: ModifiersState) {
        if e.state == ElementState::Released || e.repeat { return }
        let (m, n) = (nome_mods(m), self.sel());
        match e.physical_key {
            PhysicalKey::Code(KeyCode::Escape) => return self.parar_tecla(),
            PhysicalKey::Code(KeyCode::Delete | KeyCode::Backspace) if m.is_empty() => { let mut e = estado("eq2"); predef::tecla(&mut e, &n, ""); salvar("eq2", e); sistema::atalhos_preset(); return self.parar_tecla() }
            _ => {}
        }
        let Some(k) = nome_tecla(&e.physical_key) else { return };
        let msg = |t: String| { { let mut j = self.j.borrow_mut(); j.msg = t; j.parcial.clear() } self.pintar() };
        if m.is_empty() { return msg("Use Ctrl, Alt, Shift ou Win junto com a tecla.".into()) }
        let t = format!("{m} + {k}");
        if let Some(d) = crate::ajustes::dono(&t) { return msg(format!("{t} já é o atalho “{d}” dos Ajustes. Escolha outras.")) }
        let mut s = estado("eq2");
        let de = predef::tecla(&mut s, &n, &t);
        salvar("eq2", s); sistema::atalhos_preset(); self.parar_tecla();
        if let Some(d) = de { self.avisar(&format!("{t} saiu do “{d}” e agora troca para “{n}”"), false) }
    }

    /// Keys while the window is open and no text box has them.
    pub fn tecla(&self, t: &str, _ctrl: bool) -> bool {
        if self.j.borrow().aba == 1 { let mut u = false; app(|a| u = a.autoeq.tecla(t)); return u }
        self.tecla_em(t, true, false)
    }
    fn tecla_em(&self, t: &str, sozinha: bool, _busca: bool) -> bool {
        let e = |k: Key| t == SharedString::from(k).as_str();
        if self.t(|t| t.get_renomeia()) { return false }
        if self.t(|t| t.get_menu()) != 0 && e(Key::Escape) { self.menu(0); return true }
        if e(Key::Escape) { self.fechar(); return true }
        if e(Key::Return) { self.acao("usar", ""); return true }
        if e(Key::F2) { self.acao("renomear", ""); return true }
        if e(Key::Delete) && sozinha { self.apagar(); return true }
        let d: i64 = if e(Key::DownArrow) { 1 } else if e(Key::UpArrow) { -1 } else { return sozinha };
        let l = self.nomes();
        if !l.is_empty() { let i = l.iter().position(|x| *x == self.sel()).map_or(0, |i| (i as i64 + d).clamp(0, l.len() as i64 - 1) as usize); self.escolher(&l[i]); self.ver() }
        true
    }

    fn filtrados(&self, e: &Value) -> (Vec<String>, Vec<String>, String) {
        let b = self.t(|t| t.get_busca()).to_string();
        let q = norm(&b);
        let ok = |n: &String| q.split_whitespace().all(|x| norm(n).contains(x));
        (predef::meus(e).into_iter().filter(ok).collect(), predef::FABRICA.iter().map(|f| f.0.to_string()).filter(ok).collect(), b.trim().into())
    }
    fn nomes(&self) -> Vec<String> { let (a, b, _) = self.filtrados(&estado("eq2")); a.into_iter().chain(b).collect() }
    /// Chosen row in view.
    fn ver(&self) {
        use slint::Model;
        let (mut y, sel) = (70f32, self.sel());
        for i in 0..self.lista.row_count() { let Some(l) = self.lista.row_data(i) else { break }; let h = match l.tipo { 0 if i == 0 => 26., 0 => 31., 2 => 48., _ => 56. };
            if l.tipo == 1 && l.n == sel.as_str() { self.t(|t| { let (r, v) = (t.get_rola(), t.get_altura() + 71.); if y + r < 71. { t.set_rola(71. - y) } else if y + h + r > v { t.set_rola(v - y - h) } }); return }
            y += h }
    }
    fn pintar_lista(&self) {
        let e = estado("eq2");
        let (m, f, b) = self.filtrados(&e);
        let (sel, toca) = (self.sel(), e["preset"].as_str().unwrap_or("").to_string());
        let titulo = |n: &str, tipo| ItemPd { tipo, n: n.into(), ..Default::default() };
        let linha = |n: &String| {
            let tv: Vec<String> = predef::travas(&e, n).iter().map(|a| predef::curto(a, &[])).collect();
            let ex: Vec<&str> = predef::efeitos(&e, n).iter().filter(|x| x.1).map(|x| nome(x.0)).collect();
            ItemPd { tipo: 1, n: n.as_str().into(), sub: if !tv.is_empty() { tv.join(", ") } else if !ex.is_empty() { format!("+ {}", ex.join(", ")) } else { String::new() }.into(),
                fav: predef::favorito(&e, n), trava: tv.join(", ").into(), curva: predef::curva(&e, n, 60., 30.).into(), sel: *n == sel, ap: *n == toca }
        };
        let mut l = vec![];
        if !m.is_empty() || b.is_empty() { l.push(titulo("Seus presets", 0)); if m.is_empty() { l.push(titulo("Nenhum ainda. Ajuste o som e clique em Novo preset.", 2)) } l.extend(m.iter().map(&linha)) }
        if !f.is_empty() { l.push(titulo("Do FAH", 0)); l.extend(f.iter().map(&linha)) }
        if l.is_empty() { l.push(titulo(&format!("Nenhum preset com “{b}”"), 2)) }
        igualar(&self.lista, l);
        self.t(|t| t.set_tem_favs(fah::base::textos(&e["favs"]).iter().any(|n| predef::existe(&e, n))));
    }
    pub fn pintar(&self) {
        if !self.aberta() || self.j.borrow().aba == 1 { return }
        self.pintar_lista();
        let (e, n) = (estado("eq2"), self.sel());
        let (meu, s, j) = (predef::meu(&e, &n), predef::som_de(&e, &n), self.j.borrow());
        let partes = predef::partes_de(&e, &n);
        let tem = |k: &str| partes.iter().any(|p| p == k);
        let ab = sistema::abertos();
        let chegou: fn(&crate::app::App) = |a| a.predefs.pintar();
        let ficha = |id: &str, n: &str, dica: String, arq: &str, on| { let i = icone(arq, "", chegou); Ficha { id: id.into(), n: n.into(), dica: dica.into(), tem_img: i.is_some(), img: i.unwrap_or_default(), on } };
        self.t(|t| {
            t.set_existe(predef::existe(&e, &n)); t.set_nome(n.as_str().into()); t.set_meu(meu);
            if !t.get_renomeia() { t.set_sub(if meu { "Seu preset" } else { "Preset do FAH: só muda o Equalizador. Para guardar mais coisas, duplique." }.into()); t.set_sub_erro(false) }
            t.set_fav(predef::favorito(&e, &n)); t.set_uso(e["preset"] == n.as_str());
            t.set_curva(predef::curva(&e, &n, 666., 134.).into());
            t.set_curva_aq(if tem("aq") && s["autoeq"]["b"].is_array() { tracejado(&predef::filtros(&s["autoeq"]["b"]), 666., 134.) } else { String::new() }.into());
            let pre = num(&s["pre"], 0.);
            t.set_pre(if tem("eq") && pre.abs() >= 0.005 { format!("{} dB", db(pre)) } else { String::new() }.into());
            t.set_efeitos(modelo(predef::efeitos(&e, &n).into_iter().map(|(k, on)| { let d = NOME.iter().find(|x| x.0 == k).unwrap();
                let v = valor(k, if on || k == "eq" { &s } else { &s["parado"][k] });
                EfeitoPd { k: k.into(), ic: d.2, on, dica: format!("{}: {}\n{v}. {}", d.1, d.3, if on { "Ligado neste preset: clique para tirar." } else { "Desligado neste preset: clique para voltar." }).into() } }).collect()));
            let tecla = e["teclas"][&n].as_str().unwrap_or("");
            let falhou = !j.grava && sistema::falhas_preset().contains(&n);
            t.set_tecla(capas(tecla)); t.set_tecla_st(if j.grava { 2 } else if falhou { 3 } else { !tecla.is_empty() as i32 });
            t.set_tecla_txt(if j.parcial.is_empty() { "Aperte as teclas…" } else { &j.parcial }.into());
            t.set_tecla_sub(if j.grava { if j.msg.is_empty() { "Ctrl, Alt, Shift ou Win + uma tecla. Esc cancela, Delete tira." } else { &j.msg } } else if falhou { "Outro programa já usa essas teclas. Escolha outras." } else { "Troca para este preset de qualquer lugar, até dentro de jogos." }.into());
            t.set_aps(modelo(predef::travas(&e, &n).iter().map(|a| ficha(a, &predef::curto(a, &[]), a.clone(), "", false)).collect()));
            t.set_prs(modelo(e["programas"].as_object().into_iter().flatten().filter(|(_, r)| r["p"] == n.as_str()).map(|(x, r)| ficha(x, r["nome"].as_str().unwrap_or(x), String::new(), r["arq"].as_str().unwrap_or(""), ab.contains(x))).collect()));
            t.set_escolhendo(j.escolhendo); t.set_procurando(j.progs.is_none());
            if j.escolhendo { t.set_progs(modelo(j.progs.iter().flatten().filter(|p| e["programas"][&p.0]["p"] != n.as_str()).map(|p| ficha(&p.0, &p.1, e["programas"][&p.0]["p"].as_str().map_or(String::new(), |o| format!("Hoje usa “{o}”")), &p.2, false)).collect())) }
            t.set_vivo(sim(&estado("eqpVivo"), false));
            t.set_pode(predef::existe(&e, &n) && (e["preset"] != n.as_str() || j.vivo_mudou));
        });
    }
}
