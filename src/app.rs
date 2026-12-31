//! The window as a whole: which screen, dock, notices, undo, and the pieces talking to each other.
use crate::{Janela, Nav, ajustes::Ajustes, autoeq::AutoEq, cabo::TelaCabo, desfazer::Desfazer, eq::TelaEq, guia::Guia, inicio::Inicio, mixer::TelaMixer, predefs::Predefs};
use fah::{base::{estado, sim}, motor::{self, SOM, ajustes::EQ}, predef};
use slint::{ComponentHandle, Timer};
use std::{cell::{Cell, OnceCell, RefCell}, fmt::Write, rc::Rc, sync::atomic::Ordering::Relaxed, time::Duration};

pub struct App {
    pub ui: slint::Weak<Janela>, pub eq: Rc<TelaEq>, pub mixer: Rc<TelaMixer>, pub inicio: Rc<Inicio>, pub ajustes: Rc<Ajustes>, pub cabo: Rc<TelaCabo>, pub predefs: Rc<Predefs>, pub autoeq: Rc<AutoEq>, pub desfazer: Rc<Desfazer>, pub guia: Rc<Guia>,
    recado: Timer, desliza: Timer, vira: Timer, antes: RefCell<String>, versao: Cell<u64>, saida: RefCell<Option<String>>,
}
thread_local!(static APP: OnceCell<App> = const { OnceCell::new() });
/// The app, from any click handler (nothing before the window is ready).
pub fn app(f: impl FnOnce(&App)) { APP.with(|a| if let Some(a) = a.get() { f(a) }) }

/// SVG path of a line through the points, cut in dashes.
pub fn tracos(pts: impl Iterator<Item = (f64, f64)>, cheio: f64, vazio: f64) -> String {
    let (mut s, mut antes, mut d, passo) = (String::new(), None::<(f64, f64)>, 0., cheio + vazio);
    for p in pts {
        let Some(a) = antes else { let _ = write!(s, "M{:.1} {:.1}", p.0, p.1); antes = Some(p); continue };
        let t = (p.0 - a.0).hypot(p.1 - a.1);
        let mut feito = 0.;
        while feito < t {
            let na: f64 = d % passo;
            let (dentro, falta) = if na < cheio { (true, cheio - na) } else { (false, passo - na) };
            let anda = falta.min(t - feito).max(1e-6);
            feito += anda; d += anda;
            let k = (feito / t).min(1.);
            let _ = write!(s, "{}{:.1} {:.1}", if dentro { 'L' } else { 'M' }, a.0 + (p.0 - a.0) * k, a.1 + (p.1 - a.1) * k);
        }
        antes = Some(p);
    }
    s
}
fn moldura(w: f64, h: f64, r: f64) -> String {
    let (w, h, r) = (w - 1., h - 1., r.min(h / 2.));
    let canto = |cx: f64, cy: f64, a0: f64| (0..=8).map(move |i| { let a = (a0 + 90. * f64::from(i) / 8.).to_radians(); (0.5 + cx + r * a.sin(), 0.5 + cy - r * a.cos()) });
    tracos(canto(w - r, r, 0.).chain(canto(w - r, h - r, 90.)).chain(canto(r, h - r, 180.)).chain(canto(r, r, 270.)).chain([(0.5 + w - r, 0.5)]), 4., 3.)
}

impl App {
    /// Builds every screen. `prova` = photos and tests: the sound engine is not running.
    pub fn criar(ui: &Janela) {
        let nav = ui.global::<Nav>();
        nav.on_tracejado(|w, h, r| moldura(w.into(), h.into(), r.into()).into());
        nav.on_aba(|t| app(|a| a.aba(&t)));
        nav.on_mudou(|| app(App::mudou_tela));
        for (l, k) in EQ.iter().enumerate() { let mut j = estado(k); predef::arrumar(&mut j, l == 1); fah::base::salvar(k, j) }
        let a = App { ui: ui.as_weak(), eq: TelaEq::nova(ui), mixer: TelaMixer::nova(ui), inicio: Inicio::novo(ui), ajustes: Ajustes::novo(ui), cabo: TelaCabo::nova(ui), predefs: Predefs::nova(ui), autoeq: AutoEq::nova(ui), desfazer: Desfazer::novo(), guia: Guia::novo(ui),
            recado: Timer::default(), desliza: Timer::default(), vira: Timer::default(), antes: RefCell::new("inicio".into()), versao: Cell::new(0), saida: RefCell::default() };
        // starts on the side that has an equalizer in use, sound first
        if !a.eq.aceso(0) && a.eq.aceso(1) { a.eq.trocar_lado(1); nav.set_eqs(1) }
        APP.with(|x| { let _ = x.set(a); });
        app(App::dock);
    }
    pub fn ui(&self) -> Janela { self.ui.upgrade().expect("janela") }
    fn nav<T>(&self, f: impl FnOnce(Nav) -> T) -> T { f(self.ui().global::<Nav>()) }
    pub fn tela(&self) -> String { self.nav(|n| n.get_tela().into()) }
    /// The open screen draws the mic after the noise cancel.
    pub fn mostra_mic(&self) -> bool { self.nav(|n| match n.get_tela().as_str() { "ruido" => true, "inicio" => n.get_ini() == 1, "eq" => n.get_eqs() == 1, _ => false }) }
    pub fn saindo(&self) -> String { self.nav(|n| n.get_sai().into()) }
    /// The new screen slides in from its side of the dock, the old one slides out.
    pub fn ir(&self, t: &str) {
        let (antes, ordem) = (self.tela(), |t: &str| ["inicio", "ruido", "eq", "mixer", "config"].iter().position(|x| *x == t));
        if antes == t { return }
        self.nav(|n| { n.set_sai(antes.as_str().into()); n.set_dir(if ordem(t) > ordem(&antes) { 1 } else { -1 }); n.set_fase(!n.get_fase()); n.set_tela(t.into()) });
        self.desliza.start(slint::TimerMode::SingleShot, Duration::from_millis(330), || app(|a| a.nav(|n| n.set_sai("".into()))));
    }
    /// Sound <-> mic: the screen turns like a card and changes when it is edge-on.
    fn virar(&self, meio: fn(&App)) {
        if self.vira.running() { return }
        self.nav(|n| n.set_vira(true));
        self.vira.start(slint::TimerMode::SingleShot, Duration::from_millis(145), move || app(|a| { meio(a); a.nav(|n| n.set_vira(false)); a.dock() }));
    }

    /// Tour: opens the screen on the side it asks for; already there, turns the card.
    pub fn levar(&self, t: &str) {
        fn lados(a: &App) {
            let (i, e) = a.guia.lados();
            if a.nav(|n| n.get_ini()) != i { a.inicio.soltar(); a.nav(|n| n.set_ini(i)); a.inicio.pintar() }
            if a.eq.lado() as i32 != e { a.nav(|n| n.set_eqs(e)); a.eq.trocar_lado(e as usize) }
        }
        self.fechar_janelas();
        let (i, e) = self.guia.lados();
        if self.tela() != t { lados(self); self.ir(t) } else if (t == "inicio" && self.nav(|n| n.get_ini()) != i) || (t == "eq" && self.eq.lado() as i32 != e) { self.virar(lados) }
        self.dock();
    }

    /// Dock: opens the screen; the open one swaps its side (Início, Equalizador) or closes (Mixer, Ajustes).
    pub fn aba(&self, t: &str) {
        self.fechar_janelas();
        let aberta = self.tela() == t;
        match t {
            "inicio" if aberta => self.virar(|a| { a.inicio.soltar(); let l = 1 - a.nav(|n| n.get_ini()); a.nav(|n| n.set_ini(l)); a.inicio.pintar() }),
            "eq" if aberta => self.virar(|a| { let l = 1 - a.eq.lado(); a.nav(|n| n.set_eqs(l as i32)); a.eq.trocar_lado(l) }),
            _ if aberta => self.ir("inicio"),
            _ => self.ir(t),
        }
        self.dock();
    }
    fn mudou_tela(&self) {
        let (t, antes) = (self.tela(), self.antes.borrow().clone());
        if t == antes { return }
        *self.antes.borrow_mut() = t.clone();
        self.fechar_janelas();
        self.ui().global::<crate::Dica>().set_texto("".into());
        match antes.as_str() { "eq" => self.eq.original(), "inicio" => self.inicio.soltar(), "mixer" => self.mixer.mostrar(false), "config" => self.ajustes.sair(), _ => {} }
        match t.as_str() { "mixer" => self.mixer.mostrar(true), "inicio" | "ruido" => self.inicio.pintar(), "config" => self.ajustes.pintar(), _ => {} }
        self.dock();
    }
    /// The video card prepares each kind of drawing the first time it is used (100 ms on the Mixer): done behind Início, covered by it, right after the window opens.
    pub fn aquecer() {
        thread_local!(static T: (Timer, Cell<usize>) = (Timer::default(), Cell::new(0)));
        T.with(|t| if t.1.get() == 0 && !t.0.running() { t.0.start(slint::TimerMode::Repeated, Duration::from_millis(300), || T.with(|t| {
            let i = t.1.replace(t.1.get() + 1);
            app(|a| { a.nav(|n| n.set_aquece(["mixer", "mixer", "eq", "config", "ruido", "predefs", ""][i].into())); if i == 5 { a.predefs.aquecer() } if a.tela() != "mixer" && i < 3 { a.mixer.mostrar(i < 2); a.ui().global::<crate::Mix>().set_abrindo(false) } });
            if i == 6 { t.0.stop() }
        })) })
    }
    fn fechar_janelas(&self) { if self.predefs.aberta() { self.predefs.fechar() } self.ui().global::<crate::Editor>().set_chave("".into()); self.ui().global::<crate::Eq>().set_menu(false) }
    /// Tabs lit in their colour while the effect / equalizer of their side is on.
    pub fn dock(&self) {
        let l = estado("ligado");
        self.nav(|n| { n.set_efeito(sim(&l[if n.get_ini() == 1 { "ruido" } else { "som71" }], true)); n.set_eq_lig(self.eq.aceso(self.eq.lado())) });
    }
    pub fn eq_mudou(&self) { self.eq.atualizar_nomes(); self.dock() }
    /// Undo wrote older settings: screens and sound follow.
    pub fn desfeito(&self, eqs: &[bool; 2]) {
        for l in 0..2 { if eqs[l] { self.eq.recarregar(l) } }
        crate::sistema::atalhos_preset(); crate::sistema::atalhos();
        self.inicio.pintar(); self.ajustes.pintar(); self.dock();
    }
    /// Back from the tray / gone to it: only the open screen works, and only while seen.
    pub fn voltou(&self) { self.versao.set(0); self.mixer.mostrar(self.tela() == "mixer"); self.guia.primeira(self) }
    pub fn sumiu(&self) { self.inicio.soltar(); self.eq.original(); self.ajustes.sair(); self.mixer.mostrar(false); self.fechar_janelas() }
    /// Hotkey of a preset.
    pub fn usar_preset(&self, n: &str) { if predef::existe(&estado("eq2"), n) { self.eq.preset(0, n); self.recado(&format!("Preset: {n}")) } }
    /// Hotkey "next preset": the ones of FAH, then his own, in a loop.
    pub fn proximo_preset(&self) {
        let e = estado("eq2");
        let l: Vec<String> = predef::FABRICA.iter().map(|x| x.0.to_string()).chain(predef::meus(&e)).collect();
        self.usar_preset(&l[e["preset"].as_str().and_then(|p| l.iter().position(|x| x == p)).map_or(0, |i| (i + 1) % l.len())]);
    }
    pub fn abrir_predefs(&self) { self.predefs.abrir() }

    pub fn recado(&self, t: &str) { self.recado_por(t, 2200) }
    pub fn recado_por(&self, t: &str, ms: u64) {
        self.nav(|n| n.set_recado(t.into()));
        let u = self.ui.clone();
        self.recado.start(slint::TimerMode::SingleShot, Duration::from_millis(ms), move || if let Some(ui) = u.upgrade() { ui.global::<Nav>().set_recado("".into()) });
    }

    /// Every 16 ms while the program runs: what the engine changed since last time.
    pub fn olhar(&self) {
        let v = motor::VERSAO.load(Relaxed);
        if self.versao.replace(v) == v { return }
        for t in std::mem::take(&mut *motor::AVISOS.lock().unwrap()) { self.recado_por(&t, 5000) }
        let s = motor::situacao();
        if s.saida.is_none() && SOM.desviar.load(Relaxed) { SOM.desviar.store(false, Relaxed); }
        if *self.saida.borrow() != s.saida { *self.saida.borrow_mut() = s.saida.clone(); self.reavaliar(false); crate::sistema::bandeja(false) }
        self.inicio.pintar(); self.cabo.motor(&s); self.mixer.situacao(&s); self.ajustes.pintar();
    }
    /// The preset that belongs to this output or open program (presets with "Quando ele entra").
    pub fn reavaliar(&self, forca: bool) {
        let mut j = estado("eq2");
        if predef::trocar(&mut j, self.saida.borrow().as_deref(), &crate::sistema::abertos(), forca) { fah::base::salvar("eq2", j); self.eq.recarregar(0) }
    }
    pub fn saida(&self) -> Option<String> { self.saida.borrow().clone() }

    /// Keyboard, when no text box has it. true = used.
    pub fn tecla(&self, t: &str, ctrl: bool, shift: bool) -> bool {
        let e = |k: slint::platform::Key| t == slint::SharedString::from(k).as_str();
        if self.cabo.aberto() { if e(slint::platform::Key::Escape) { self.cabo.esc() } return true }
        if self.guia.aberto() { self.guia.tecla(self, t); return true }
        if e(slint::platform::Key::F1) { self.guia.abrir(self); return true }
        if self.predefs.aberta() { return self.predefs.tecla(t, ctrl) }
        if ctrl && t.eq_ignore_ascii_case("z") { if shift { self.desfazer.refaz() } else { self.desfazer.desfaz() } return true }
        if ctrl && t.eq_ignore_ascii_case("y") { self.desfazer.refaz(); return true }
        let tela = self.tela();
        if tela == "eq" && self.eq.tecla(t, ctrl) { return true }
        if tela == "mixer" && self.mixer.tecla(t) { return true }
        if e(slint::platform::Key::Escape) && tela != "inicio" { self.ir("inicio"); return true }
        false
    }
}
