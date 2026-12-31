//! Cable screen: covers the window while there is no usable cable, shows what FAH found and the one action needed. FAH never installs cables.
use crate::{BotaoCabo, Cab, Janela, LinhaCabo, atualiza::{self, Estado as Att}, sistema};
use fah::motor::{self, Situacao, cabos::Estado, direto};
use slint::{ComponentHandle, Image, ModelRc, Timer, TimerMode, VecModel};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

const SITE: &str = "https://vac.muzychenko.net/en/";
type Linha = (i32, String);

pub struct TelaCabo { ui: slint::Weak<Janela>, manual: Cell<bool>, procura: Cell<bool>, servico: Cell<bool>, tempo: Timer, some: Timer, ult: RefCell<Situacao> }

macro_rules! ic { ($n:literal) => { { slint::Image::load_from_svg_data(include_bytes!(concat!("../ui/icones/cb-", $n, ".svg"))).unwrap_or_default() } } }

struct Cena { icone: Image, t: &'static str, p: String, gira: bool, cor: i32, linhas: [Linha; 4], bts: Vec<(&'static str, bool)>, manual: bool, fecha: bool }

impl TelaCabo {
    pub fn nova(ui: &Janela) -> Rc<Self> {
        let s = Rc::new(Self { ui: ui.as_weak(), manual: Cell::default(), procura: Cell::default(), servico: Cell::default(), tempo: Timer::default(), some: Timer::default(), ult: RefCell::default() });
        let t = ui.global::<Cab>();
        let r = s.clone();
        t.on_aperta(move |b| match b.as_str() {
            "verificar" | "tentar" => r.verificar(),
            "semcabo" => motor::fazer(|m| m.por_sem_cabo(true)),
            "comcabo" => motor::fazer(|m| m.por_sem_cabo(false)),
            "config" => sistema::abrir("ms-settings:sound"),
            _ => r.fechar(),
        });
        t.on_site(|_| sistema::abrir(SITE));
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

    /// The engine changed something: opens by itself when there is no cable, closes when done.
    pub fn motor(self: &Rc<Self>, s: &Situacao) {
        *self.ult.borrow_mut() = s.clone();
        let Some(c) = &s.cabo else { return };
        let precisa = c.estado != Estado::Achou;
        if self.aberto() || (precisa && s.saida.is_none()) { self.mostrar(s) }
    }
    fn cena(&self, s: &Situacao) -> Cena {
        let espera = || (0, "Na fila".to_string());
        let traco = || (0, "Depois do cabo".to_string());
        let att = |procura: bool| match atualiza::situacao() {
            Att::Nada => if procura { (1, "Procurando…".into()) } else { (0, "—".into()) }, Att::Procurando => (1, "Procurando…".into()), Att::EmDia => (2, "Em dia".into()),
            Att::Baixando(_, p) => (1, format!("Baixando {p}%")), Att::Pronta(_) => (2, "Nova versão pronta".to_string()), Att::Erro(_) => (3, "Não consegui".into()) };
        let direto = direto::sem_cabo();
        let marca = || s.cabo.as_ref().and_then(|c| c.marca).unwrap_or("Cabo virtual").to_string();
        let mic = || if s.sem_cabo_mic && s.mic.is_none() { (3, if direto { "Falta um cabo" } else { "Falta outro cabo" }.into()) } else if s.erro_mic.is_some() && s.mic.is_none() { (3, "Não ligou".into()) } else { (2, if s.mic.is_some() { "Ligado" } else { "Pronto" }.to_string()) };
        let s71 = || if s.sem71.is_none() { (2, "Ligado".to_string()) } else { (3, "Só estéreo".into()) };
        let c = |icone, t, p: &str, linhas| Cena { icone, t, p: p.into(), gira: false, cor: 0, linhas, bts: vec![], manual: false, fecha: false };
        if self.procura.get() || s.cabo.is_none() { return Cena { gira: true, ..c(ic!("cabo"), "Preparando o FAH", "Procurando cabos, microfone, 7.1 e atualização. Não precisa fazer nada.", [(1, "Procurando…".into()), espera(), espera(), att(true)]) } }
        let mal = |icone, t, p: &str, linha: &str, bts: Vec<(&'static str, bool)>, manual| Cena { cor: 2, bts, manual, ..c(icone, t, p, [(4, linha.to_string()), traco(), traco(), att(false)]) };
        let a = s.cabo.as_ref().unwrap();
        let est = if self.servico.get() { Estado::Servico } else { a.estado };
        match est {
            Estado::Servico => mal(ic!("aviso"), "O som do Windows não respondeu", "O serviço de áudio do Windows está parado ou travado. Clique em Tentar de novo. Se continuar, reinicie o PC.", "Sem resposta", vec![("tentar", true)], false),
            Estado::Desativado => {
                let n: Vec<String> = a.desligados.iter().map(|x| format!("“{}”", x.rfind(" (").map_or(x.as_str(), |i| &x[..i]))).collect();
                mal(ic!("ajuste"), "O cabo está bloqueado no Windows", &format!("Achei o {}, mas o Windows não deixou o FAH ligar. Abra as configurações de som, ache {} e clique em Permitir.", a.marca.unwrap_or("cabo virtual"), if n.is_empty() { "“CABLE Input” e “CABLE Output”".into() } else { n.join(" e ") }), "Desativado", vec![("config", true), ("verificar", false), ("semcabo", false)], false)
            }
            Estado::Falta => mal(ic!("aviso"), "Nenhum cabo encontrado", "O FAH não achou um cabo virtual. Dá para usar o som sem cabo.", "Nenhum", vec![("semcabo", true), ("verificar", false)], true),
            Estado::Achou if self.manual.get() => {
                let mut bts = vec![("verificar", false)];
                if direto::escolhido() { bts.push(("comcabo", false)) } else if !direto && !motor::tela::em_uso() { bts.push(("semcabo", false)) }
                let texto = if motor::tela::em_uso() { "O jogo passa em 7.1 por outra saída do PC, muda, sem cabo. Tudo volta ao normal quando ele fechar." } else if direto && s.sem_cabo_mic { "O som passa pelo FAH sem cabo. Para limpar o microfone e receber 7.1 dos jogos, o FAH recomenda o Virtual Audio Cable, na versão paga." } else if direto { "O som passa pelo FAH sem cabo nenhum." }
                    else if s.sem_cabo_mic { s.erro_mic.as_deref().unwrap_or("O som já passa pelo FAH. Falta um segundo cabo para o microfone.") } else { "O que o FAH achou neste PC e o que funciona com isso." };
                Cena { bts, manual: true, ..c(ic!("cabo"), "Cabos do FAH", texto, [(2, marca()), mic(), s71(), att(false)]) } }
            Estado::Achou if direto => Cena { cor: 1, fecha: true, ..c(ic!("ok"), "Tudo pronto", if s.sem_cabo_mic { "O som do PC passa pelo FAH sem cabo. Só o microfone precisa de um." } else { "Abrindo o FAH…" }, [(2, marca()), mic(), s71(), att(false)]) },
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
        t.set_icone(c.icone); t.set_titulo(c.t.into()); t.set_texto(c.p.into()); t.set_gira(c.gira); t.set_cor(c.cor); t.set_manual(c.manual);
        t.set_linhas(ModelRc::new(VecModel::from_iter(["Cabo virtual", "Microfone", "Som 7.1", "Atualização"].iter().zip(c.linhas).map(|(n, (st, x))| LinhaCabo { nome: (*n).into(), texto: x.into(), st }))));
        t.set_botoes(ModelRc::new(VecModel::from_iter(c.bts.iter().map(|(id, forte)| BotaoCabo { id: (*id).into(), forte: *forte, ic: match *id { "tentar" | "verificar" => 1, "config" => 2, _ => 0 },
            nome: match *id { "tentar" => "Tentar de novo", "verificar" => "Verificar de novo", "config" => "Abrir configurações de som", "semcabo" => "Usar sem cabo", "comcabo" => "Usar com cabo", _ => "Voltar" }.into() }))));
        t.set_saindo(false); t.set_aberto(true);
        if c.fecha { let r = self.clone(); self.some.start(TimerMode::SingleShot, Duration::from_millis(1600), move || r.fechar()) }
    }
}
