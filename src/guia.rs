//! Tour of the first start: shows once to everybody (new, or updated from any older version), can be left at any moment, and opens again from Ajustes or with F1.
use crate::{Gui, Janela, Nav, app::{App, app}};
use fah::base::{estado, salvar, sim, texto};
use slint::{Color, ComponentHandle, Image, Timer, TimerMode};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

/// Saved as "guia" when seen. A tour worth showing again gets a new name here.
const QUAL: &str = "2.0";
const SOM: Color = Color::from_rgb_u8(0xff, 0x9f, 0x0a);
const MIC: Color = Color::from_rgb_u8(0x3b, 0x9b, 0xff);

/// Screen of each step and its side (0 sound, 1 mic).
const PASSOS: [(&str, i32); 7] = [("inicio", 0), ("inicio", 0), ("inicio", 1), ("eq", 0), ("mixer", 0), ("config", 0), ("inicio", 0)];

macro_rules! ic { ($n:literal) => { Image::load_from_svg_data(include_bytes!(concat!("../ui/icones/", $n, ".svg"))).unwrap_or_default() } }

pub struct Guia { ui: slint::Weak<Janela>, volta: RefCell<Option<(String, i32, i32)>>, lados: Cell<(i32, i32)>, some: Timer }

impl Guia {
    pub fn novo(ui: &Janela) -> Rc<Self> {
        let t = ui.global::<Gui>();
        t.set_total(PASSOS.len() as i32);
        t.on_vai(|i| app(|a| a.guia.ir(a, i)));
        t.on_fecha(|| app(|a| a.guia.fechar(a)));
        Rc::new(Self { ui: ui.as_weak(), volta: RefCell::default(), lados: Cell::default(), some: Timer::default() })
    }
    pub fn aberto(&self) -> bool { self.volta.borrow().is_some() }
    /// Once, the first time the window shows.
    pub fn primeira(&self, a: &App) { if texto("guia").as_deref() != Some(QUAL) { self.abrir(a) } }
    pub fn abrir(&self, a: &App) {
        if self.aberto() { return }
        let n = a.ui(); let n = n.global::<Nav>();
        *self.volta.borrow_mut() = Some((n.get_tela().into(), n.get_ini(), n.get_eqs()));
        self.some.stop();
        { let ui = a.ui(); let m = ui.global::<crate::Mix>(); m.invoke_fecha(); m.set_pop("".into()) }
        self.ir(a, 0);
        if let Some(ui) = self.ui.upgrade() { let t = ui.global::<Gui>(); t.set_saindo(false); t.set_aberto(true) }
    }
    /// Seen or left in the middle: does not open by itself again. FAH goes back to the screen it was on.
    pub fn fechar(&self, a: &App) {
        let Some((tela, ini, eqs)) = self.volta.take() else { return };
        salvar("guia", QUAL);
        self.lados.set((ini, eqs)); a.levar(&tela);
        let u = self.ui.clone();
        if let Some(ui) = u.upgrade() { ui.global::<Gui>().set_saindo(true) }
        self.some.start(TimerMode::SingleShot, Duration::from_millis(320), move || if let Some(ui) = u.upgrade() { let t = ui.global::<Gui>(); t.set_aberto(false); t.set_saindo(false) });
    }
    /// Side Início and Equalizador must be on now.
    pub fn lados(&self) -> (i32, i32) { self.lados.get() }

    pub fn ir(&self, a: &App, i: i32) {
        if !self.aberto() { return }
        let Some(&(tela, lado)) = usize::try_from(i).ok().and_then(|i| PASSOS.get(i)) else { if i > 0 { self.fechar(a) } return };
        self.lados.set((lado, 0)); a.levar(tela);
        let Some(ui) = self.ui.upgrade() else { return };
        let (icone, titulo, txt) = match i {
            0 => (Image::default(), "Bem-vindo ao FAH 2.0", "Som 3D, equalizador e microfone limpo, sem precisar de cabo virtual. Veja em um minuto o que cada aba faz."),
            1 => (ic!("d3"), "Som 3D", "Coloca o som em volta de você no fone, em jogos, filmes e música. A chave no alto, à direita, liga e desliga. Segure a tecla C para ouvir como é sem o FAH."),
            2 => (ic!("ruido"), "Cancelar ruído", "Clique de novo na mesma aba e ela vira para o microfone. Aqui o FAH tira barulho, eco e tosse da sua voz. Clique no nome para ver ao vivo."),
            3 => (ic!("eq"), "Equalizador", "Muda graves, médios e agudos. Em Predefinições ficam os sons prontos e o AutoEQ, que corrige o seu modelo de fone. Clique de novo na aba para o equalizador do microfone."),
            4 => (ic!("mix"), "Mixer", "O volume de cada programa e de cada aparelho. Arraste um programa até um aparelho para ele tocar lá. Clique no nome do aparelho para trocar o nome."),
            5 => (ic!("engr"), "Ajustes", "Atualizações, abrir junto com o Windows e atalhos de teclado. Para ver este passeio de novo, use o botão “Conhecer o FAH” ou aperte F1."),
            _ if sim(&estado("cfg")["xBandeja"], true) => (ic!("b-fechar"), "Fechar não desliga", "O X só esconde o FAH ao lado do relógio, e o som continua tratado. Para sair de verdade, segure o X por 1 segundo."),
            _ => (ic!("b-fechar"), "Tudo pronto", "Minimize para o FAH continuar tratando o som. O X fecha o FAH, e o som do PC volta ao normal."),
        };
        let t = ui.global::<Gui>();
        t.set_icone(icone); t.set_titulo(titulo.into()); t.set_texto(txt.into()); t.set_cor(if lado == 1 { MIC } else { SOM }); t.set_passo(i);
    }
    /// Keyboard while it is open: nothing reaches the screens behind.
    pub fn tecla(&self, a: &App, t: &str) {
        use slint::platform::Key as K;
        let e = |k: K| t == slint::SharedString::from(k).as_str();
        let i = self.ui.upgrade().map_or(0, |ui| ui.global::<Gui>().get_passo());
        if e(K::Escape) { self.fechar(a) } else if e(K::RightArrow) || e(K::Return) || t == " " { self.ir(a, i + 1) } else if e(K::LeftArrow) { self.ir(a, i - 1) }
    }
}
