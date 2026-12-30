//! Cable screen: covers the window while there is no usable cable, shows what is being installed and the one action needed.
use crate::{BotaoCabo, Cab, Janela, LinhaCabo, atualiza::{self, Estado as Att}, sistema};
use fah::motor::{self, Situacao, cabos::Estado, instala::{self, Fase}};
use slint::{ComponentHandle, Image, ModelRc, Timer, TimerMode, VecModel};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

const SITES: [&str; 3] = ["https://vb-audio.com/Cable/", "https://vac.muzychenko.net/en/download.htm", "https://vb-audio.com/Voicemeeter/banana.htm"];
const FALHOU: &str = "O instalador do VB-CABLE falhou.";
type Linha = (i32, String);

pub struct TelaCabo { ui: slint::Weak<Janela>, manual: Cell<bool>, procura: Cell<bool>, servico: Cell<bool>, tempo: Timer, some: Timer, ult: RefCell<Situacao> }

macro_rules! ic { ($n:literal) => { { slint::Image::load_from_svg_data(include_bytes!(concat!("../ui/icones/cb-", $n, ".svg"))).unwrap_or_default() } } }

struct Cena { icone: Image, t: &'static str, p: String, pct: Option<u8>, gira: bool, cor: i32, linhas: [Linha; 4], bts: Vec<(&'static str, bool)>, manual: bool, fecha: bool }

impl TelaCabo {
    pub fn nova(ui: &Janela) -> Rc<Self> {
        let s = Rc::new(Self { ui: ui.as_weak(), manual: Cell::default(), procura: Cell::default(), servico: Cell::default(), tempo: Timer::default(), some: Timer::default(), ult: RefCell::default() });
        let t = ui.global::<Cab>();
        let r = s.clone();
        t.on_aperta(move |b| match b.as_str() {
            "verificar" => r.verificar(),
            "tentar" => if r.servico.get() || r.ult.borrow().cabo.as_ref().is_some_and(|c| c.estado == Estado::Servico) { r.verificar() } else { instala::som() },
            "micinst" => instala::mic(),
            "config" => sistema::abrir("ms-settings:sound"),
            _ => r.fechar(),
        });
        t.on_site(|i| sistema::abrir(SITES[i.clamp(0, 2) as usize]));
        s
    }
    pub fn aberto(&self) -> bool { self.ui.upgrade().is_some_and(|ui| { let t = ui.global::<Cab>(); t.get_aberto() && !t.get_saindo() }) }
    /// From Ajustes or a button of Início: how things are now, closes back to where it came from.
    pub fn abrir(self: &Rc<Self>) { self.manual.set(true); let s = motor::situacao(); self.mostrar(&s) }
    pub fn esc(self: &Rc<Self>) { if self.manual.get() { self.fechar() } }
    fn fechar(self: &Rc<Self>) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.manual.set(false); self.procura.set(false); self.tempo.stop();
        ui.global::<Cab>().set_saindo(true);
        let u = self.ui.clone();
        self.some.start(TimerMode::SingleShot, Duration::from_millis(360), move || if let Some(ui) = u.upgrade() { let t = ui.global::<Cab>(); t.set_aberto(false); t.set_saindo(false); t.set_mais(false) });
    }
    /// Looks again: at least 0.8 s of "Procurando", silent for 6 s = Windows sound service stuck.
    fn verificar(self: &Rc<Self>) {
        if self.procura.replace(true) { return }
        self.servico.set(false);
        let s = motor::situacao(); self.mostrar(&s);
        let r = self.clone();
        self.tempo.start(TimerMode::SingleShot, Duration::from_secs(6), move || { r.procura.set(false); r.servico.set(true); let s = motor::situacao(); r.mostrar(&s) });
        motor::daqui(800, |m| { m.refazer_cabo(); sistema::na_tela(|a| a.cabo.achou()) });
    }
    fn achou(self: &Rc<Self>) { if self.procura.replace(false) { self.tempo.stop(); let s = motor::situacao(); self.mostrar(&s) } }

    /// The engine changed something: opens by itself when there is no cable, follows the install, closes when done.
    pub fn motor(self: &Rc<Self>, s: &Situacao) {
        *self.ult.borrow_mut() = s.clone();
        let Some(c) = &s.cabo else { return };
        let precisa = c.estado != Estado::Achou || s.instala != Fase::Nada;
        if self.aberto() || (precisa && s.saida.is_none()) { self.mostrar(s) }
    }
    fn cena(&self, s: &Situacao) -> Cena {
        let espera = || (0, "Na fila".to_string());
        let traco = || (0, "Depois do cabo".to_string());
        let att = |procura: bool| match atualiza::situacao() {
            Att::Nada => if procura { (1, "Procurando…".into()) } else { (0, "—".into()) }, Att::Procurando => (1, "Procurando…".into()), Att::EmDia => (2, "Em dia".into()),
            Att::Baixando(_, p) => (1, format!("Baixando {p}%")), Att::Pronta(_) => (2, "Nova versão pronta".to_string()), Att::Erro(_) => (3, "Não consegui".into()) };
        let marca = || s.cabo.as_ref().and_then(|c| c.marca).unwrap_or("Cabo virtual").to_string();
        let mic = || if s.sem_cabo_mic && s.mic.is_none() { (3, "Falta outro cabo".into()) } else if s.erro_mic.is_some() && s.mic.is_none() { (3, "Não ligou".into()) } else { (2, if s.mic.is_some() { "Ligado" } else { "Pronto" }.to_string()) };
        let s71 = || if s.sem71.is_none() { (2, "Ligado".to_string()) } else { (3, "Só estéreo".into()) };
        let c = |icone, t, p: &str, linhas| Cena { icone, t, p: p.into(), pct: None, gira: false, cor: 0, linhas, bts: vec![], manual: false, fecha: false };
        let baixa = |p: Option<u8>| (1, p.map_or("Baixando…".to_string(), |p| format!("Baixando {p}%")));
        if self.procura.get() || s.cabo.is_none() { return Cena { gira: true, ..c(ic!("cabo"), "Preparando o FAH", "Procurando cabos, microfone, 7.1 e atualização. Não precisa fazer nada.", [(1, "Procurando…".into()), espera(), espera(), att(true)]) } }
        match s.instala {
            Fase::Baixando(p) => return Cena { pct: Some(p.unwrap_or(0)), ..c(ic!("baixa"), "Instalando o cabo virtual", "Não achei nenhum cabo neste PC, então o FAH está baixando o VB-CABLE, que é grátis.", [baixa(p), espera(), espera(), att(false)]) },
            Fase::Instalando => return Cena { pct: Some(100), ..c(ic!("escudo"), "Aceite o pedido do Windows", "O Windows vai perguntar se pode instalar o VB-CABLE. Clique em Sim. Se aparecer “Instalar software de dispositivo”, clique em Instalar.", [(1, "Instalando…".into()), espera(), espera(), att(false)]) },
            Fase::Conferindo => return Cena { gira: true, ..c(ic!("cabo"), "Quase lá", "VB-CABLE instalado. Esperando o Windows mostrar o cabo.", [(1, "Conferindo…".into()), espera(), espera(), att(false)]) },
            Fase::MicBaixando(p) => return Cena { pct: Some(p.unwrap_or(0)), ..c(ic!("baixa"), "Instalando o cabo do microfone", "O som do PC já tem cabo. Agora o FAH está baixando o Virtual Audio Cable Lite, que é grátis, para o microfone.", [(2, marca()), baixa(p), espera(), att(false)]) },
            Fase::MicInstalando => return Cena { pct: Some(100), ..c(ic!("escudo"), "Instale o cabo do microfone", "Clique em Sim no pedido do Windows. Na janela do Virtual Audio Cable, aceite a licença, deixe a pasta como está e confirme. O FAH continua sozinho quando terminar.", [(2, marca()), (1, "Instalando…".into()), espera(), att(false)]) },
            Fase::MicConferindo => return Cena { gira: true, ..c(ic!("mic"), "Quase lá", "Cabo do microfone instalado. Esperando o Windows mostrar o cabo.", [(2, marca()), (1, "Conferindo…".into()), espera(), att(false)]) },
            Fase::Nada => {}
        }
        let mal = |icone, t, p: &str, linha: &str, bts: Vec<(&'static str, bool)>, manual| Cena { cor: 2, bts, manual, ..c(icone, t, p, [(4, linha.to_string()), traco(), traco(), att(false)]) };
        let a = s.cabo.as_ref().unwrap();
        let est = if self.servico.get() { Estado::Servico } else { a.estado };
        match est {
            Estado::Servico => mal(ic!("aviso"), "O som do Windows não respondeu", "O serviço de áudio do Windows está parado ou travado. Clique em Tentar de novo. Se continuar, reinicie o PC.", "Sem resposta", vec![("tentar", true)], false),
            Estado::Desativado => {
                let n: Vec<String> = a.desligados.iter().map(|x| format!("“{}”", x.rfind(" (").map_or(x.as_str(), |i| &x[..i]))).collect();
                mal(ic!("ajuste"), "O cabo está bloqueado no Windows", &format!("Achei o {}, mas o Windows não deixou o FAH ligar. Abra as configurações de som, ache {} e clique em Permitir.", a.marca.unwrap_or("cabo virtual"), if n.is_empty() { "“CABLE Input” e “CABLE Output”".into() } else { n.join(" e ") }), "Desativado", vec![("config", true), ("verificar", false)], false)
            }
            Estado::Falta if s.reiniciar => mal(ic!("reinicia"), "Reinicie o PC", "O VB-CABLE foi instalado, mas o Windows só mostra o cabo depois de reiniciar. O FAH abre sozinho na volta.", "Falta reiniciar", vec![("verificar", true)], false),
            Estado::Falta => match s.instala_erro.as_deref() {
                None => Cena { gira: true, ..c(ic!("cabo"), "Preparando o FAH", "Procurando cabos, microfone, 7.1 e atualização. Não precisa fazer nada.", [(1, "Procurando…".into()), espera(), espera(), att(true)]) },
                Some(e) if e.to_lowercase().contains("internet") => mal(ic!("semnet"), "Sem internet para baixar o cabo", "O FAH precisa de um cabo virtual e tentou baixar o VB-CABLE, mas não conseguiu. Ligue a internet e clique em Tentar de novo.", "Sem internet", vec![("tentar", true)], true),
                Some(e) if e.to_lowercase().contains("permiss") => mal(ic!("escudo"), "O Windows não deixou instalar", "Para instalar o cabo virtual o Windows pede permissão. Clique em Tentar de novo e responda Sim.", "Sem permissão", vec![("tentar", true)], true),
                Some(e) => mal(ic!("aviso"), "O instalador do cabo falhou", &format!("{}Tente de novo. Se não der, instale um destes cabos pelo site e o FAH acha sozinho.", if e == FALHOU { String::new() } else { format!("{e} ") }), "Falhou", vec![("tentar", true)], true),
            },
            Estado::Achou if self.manual.get() => { let falta = s.sem_cabo_mic && s.pode_lite;
                Cena { bts: if falta { vec![("micinst", true), ("verificar", false)] } else { vec![("verificar", false)] }, manual: true,
                    ..c(ic!("cabo"), "Cabos do FAH", s.instala_mic_erro.as_deref().unwrap_or(if falta { "O som do PC já passa pelo FAH. O microfone precisa de um segundo cabo, e o FAH instala um grátis." } else { "O que o FAH achou neste PC e o que funciona com isso." }), [(2, marca()), mic(), s71(), att(false)]) } }
            Estado::Achou if s.sem_cabo_mic => Cena { cor: 1, fecha: true, ..c(ic!("ok"), "Pronto, com um cabo", "O som do PC já passa pelo FAH. O microfone precisa de um segundo cabo e fica desligado.", [(2, marca()), mic(), s71(), att(false)]) },
            Estado::Achou => Cena { cor: 1, fecha: true, ..c(ic!("ok"), "Tudo pronto", "Abrindo o FAH…", [(2, marca()), mic(), s71(), att(false)]) },
        }
    }
    fn mostrar(self: &Rc<Self>, s: &Situacao) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (t, mut c) = (ui.global::<Cab>(), self.cena(s));
        if c.fecha && !t.get_aberto() { return }
        if self.manual.get() { c.bts.push(("voltar", false)) }
        self.some.stop();
        t.set_icone(c.icone); t.set_titulo(c.t.into()); t.set_texto(c.p.into()); t.set_anel(c.pct.map_or(0., |p| f32::from(p) / 100.)); t.set_gira(c.gira); t.set_cor(c.cor); t.set_manual(c.manual);
        t.set_linhas(ModelRc::new(VecModel::from_iter(["Cabo virtual", "Microfone", "Som 7.1", "Atualização"].iter().zip(c.linhas).map(|(n, (st, x))| LinhaCabo { nome: (*n).into(), texto: x.into(), st }))));
        t.set_botoes(ModelRc::new(VecModel::from_iter(c.bts.iter().map(|(id, forte)| BotaoCabo { id: (*id).into(), forte: *forte, ic: match *id { "tentar" | "verificar" => 1, "config" => 2, "micinst" => 3, _ => 0 },
            nome: match *id { "tentar" => "Tentar de novo", "verificar" => "Verificar de novo", "config" => "Abrir configurações de som", "micinst" => "Instalar cabo do microfone", _ => "Voltar" }.into() }))));
        t.set_saindo(false); t.set_aberto(true);
        if c.fecha { let r = self.clone(); self.some.start(TimerMode::SingleShot, Duration::from_millis(1600), move || r.fechar()) }
    }
}
