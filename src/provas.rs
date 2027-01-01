//! Checks of the screens: "--testar" (real clicks), "--medir", sample spectrum and "--fotos <folder>" (raw RGBA photos of the screens, to compare with the current FAH).
use crate::{Aq, Editor, Eq, Gui, Janela, Mix, Nav, Pd};
use slint::platform::{PointerEventButton as Bt, WindowEvent as W};
use slint::{ComponentHandle, LogicalPosition, Model, RenderingState, Timer, TimerMode};
use std::{cell::{Cell, RefCell}, collections::VecDeque, time::{Duration, Instant}};

/// Test copies keep drawing under other windows, except in "--medir <screen>-coberta".
pub static SEMPRE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn espectro(t: f32) -> ([f32; 64], [f32; 64]) {
    let a = std::array::from_fn(|k| { let k = k as f32; -22. - k * 0.35 + 9. * (t * 3.1 + k * 0.55).sin() + 6. * (t * 5.3 - k * 0.23).cos() });
    (a, std::array::from_fn(|k| a[k] + 4. * (k as f32 / 9.).sin()))
}

pub fn fotografa(ui: &Janela, pasta: String) -> Timer {
    let (tempo, amostra, u, passo) = (Timer::default(), Timer::default(), ui.as_weak(), Cell::new(0));
    tempo.start(TimerMode::Repeated, Duration::from_millis(700), move || {
        let Some(ui) = u.upgrade() else { return };
        let foto = |n: &str| if let Ok(b) = ui.window().take_snapshot() { let _ = std::fs::write(format!("{pasta}/{n}_{}x{}.rgba", b.width(), b.height()), b.as_bytes()); };
        let ir = |t: &str| crate::app::app(|a| a.ir(t));
        match passo.replace(passo.get() + 1) {
            1 => { foto("inicio"); ir("eq"); let t = Instant::now(); amostra.start(TimerMode::Repeated, Duration::from_millis(30), move || { let (a, d) = espectro(t.elapsed().as_secs_f32()); crate::app::app(|x| x.eq.niveis(&a, &d)) }) }
            2 => { foto("eq"); ui.global::<Eq>().invoke_muda_modo(1) }
            3 => { foto("param"); ir("mixer") }
            5 => { foto("mixer"); ui.global::<Mix>().set_pop_x(334.); ui.global::<Mix>().set_pop_y(494.); ui.global::<Mix>().invoke_abre("prog".into(), "som:chrome".into(), "".into(), 0) }
            6 => { foto("mixer-prog"); ui.global::<Mix>().set_pop_x(384.); ui.global::<Mix>().set_pop_y(400.); ui.global::<Mix>().invoke_abre("caixa".into(), "som:tv".into(), "".into(), 0) }
            7 => { foto("mixer-caixa"); ui.global::<Mix>().set_pop_d(152.); ui.global::<Mix>().set_pop_y(330.); ui.global::<Mix>().invoke_abre("fmt".into(), "som:caixa".into(), "".into(), 0) }
            8 => { foto("mixer-info"); ui.global::<Mix>().set_pop_d(1240.); ui.global::<Mix>().set_pop_y(74.); ui.global::<Mix>().invoke_abre("ouvir".into(), "som:".into(), "".into(), 0) }
            9 => { foto("mixer-ouvir"); ui.global::<Mix>().set_pop_x(26.); ui.global::<Mix>().set_pop_d(166.); ui.global::<Mix>().set_pop_y(164.); ui.global::<Mix>().invoke_abre("nome".into(), "som:fone".into(), "".into(), 0) }
            10 => { foto("mixer-nome"); ir("config") }
            11 => { foto("config"); ir("ruido") }
            12 => { foto("ruido"); ir("inicio"); crate::app::app(|a| a.cabo.abrir()) }
            13 => { foto("cabo"); crate::app::app(|a| { a.cabo.esc(); a.ir("eq") }) }
            14 => crate::app::app(|a| { a.abrir_predefs(); a.predefs.escolher("Meu fone") }),
            16 => { foto("predef-dono"); ui.global::<crate::Pd>().set_menu_d(1140.); ui.global::<crate::Pd>().set_menu_y(166.); ui.global::<crate::Pd>().invoke_acao("menu".into(), "".into()) }
            17 => { foto("predef-menu"); ui.global::<crate::Pd>().invoke_acao("fora".into(), "".into()); let _ = ui.window().dispatch_event_with_result(W::PointerScrolled { position: LogicalPosition::new(800., 500.), delta_x: 0., delta_y: -900. }); }
            18 => { foto("predef-baixo"); ui.global::<crate::Pd>().invoke_acao("aba".into(), "1".into()) }
            15 | 19 | 20 | 22 => {}
            21 => { foto("autoeq"); ui.global::<crate::Aq>().invoke_acao("modo".into(), "0".into()); ui.global::<crate::Aq>().set_busca("hd 600".into()); ui.global::<crate::Aq>().invoke_buscou() }
            23 => { foto("autoeq-grafica"); ui.global::<crate::Pd>().invoke_acao("fechar".into(), "".into()); crate::app::app(|a| a.guia.abrir(a)) }
            n @ 24..=37 => if n % 2 == 1 { let i = (n - 25) / 2; foto(&format!("guia{i}")); if i < 6 { ui.global::<Gui>().invoke_vai(i as i32 + 1) } else { let _ = slint::quit_event_loop(); } },
            _ => {}
        }
    });
    tempo
}

/// "--filme <folder>": photos in the middle of the movements between screens.
pub fn filma(ui: &Janela, pasta: String) -> Timer {
    let (tempo, u, n) = (Timer::default(), ui.as_weak(), Cell::new(0usize));
    tempo.start(TimerMode::Repeated, Duration::from_millis(900), move || {
        const Q: [(&str, &str, u64); 7] = [("mixer", "inicio", 70), ("mixer", "inicio", 150), ("inicio", "eq", 90), ("inicio", "inicio", 90), ("inicio", "inicio", 220), ("eq", "eq", 100), ("mixer", "eq", 400)];
        let i = n.replace(n.get() + 1);
        let Some((para, de, ms)) = Q.get(i / 2).copied() else { let _ = slint::quit_event_loop(); return };
        if i % 2 == 0 { return crate::app::app(|a| a.ir(de)) }
        crate::app::app(|a| a.aba(para));
        let (u, pasta) = (u.clone(), pasta.clone());
        Timer::single_shot(Duration::from_millis(ms), move || if let Some(ui) = u.upgrade() && let Ok(b) = ui.window().take_snapshot() { let _ = std::fs::write(format!("{pasta}/f{}_{}x{}.rgba", i / 2, b.width(), b.height()), b.as_bytes()); });
    });
    tempo
}

thread_local!(static VOLTA: Cell<Option<Instant>> = const { Cell::new(None) });
pub fn redesenho() { if let Some(n) = VOLTA.take() { println!("comeca a desenhar em {} ms", n.elapsed().as_millis()); Timer::single_shot(Duration::ZERO, move || println!("1o quadro pronto {} ms depois de abrir", n.elapsed().as_millis())) } }
/// "--entrar <screen>": how smooth it is to open a screen, coming from Início: the first time and the next ones.
pub fn entra(ui: &Janela, tela: &str, nasceu: Instant) -> Timer {
    type Q = (f32, f32, f32);                                              // since it was opened, since the last frame, drawing
    let (tela, t0, antes, ult) = (tela.to_string(), std::rc::Rc::new(Cell::new(nasceu)), Cell::new(Instant::now()), Cell::new(Instant::now()));
    let v: std::rc::Rc<RefCell<Vec<Q>>> = Default::default();
    let ms = |t: Instant| t.elapsed().as_secs_f32() * 1000.;
    let (w, z) = (v.clone(), t0.clone());
    let _ = ui.window().set_rendering_notifier(move |e, _| match e {
        RenderingState::BeforeRendering => antes.set(Instant::now()),
        RenderingState::AfterRendering => { if z.get() == nasceu && w.borrow().is_empty() { println!("janela desenhada {:.0} ms depois de abrir o programa", ms(nasceu)) } w.borrow_mut().push((ms(z.get()), ms(ult.replace(Instant::now())), ms(antes.get()))) }
        _ => {}
    });
    let (tempo, n) = (Timer::default(), Cell::new(0));
    tempo.start(TimerMode::Repeated, Duration::from_millis(1500), move || {
        let i = n.replace(n.get() + 1);
        if i < 4 { return }                                                 // past the opening, when the memory was already given back
        if i % 2 == 0 { v.borrow_mut().clear(); t0.set(Instant::now()); crate::app::app(|a| if tela == "predefs" { a.abrir_predefs() } else { a.aba(&tela) }); return }
        let q = v.borrow(); let l: Vec<&Q> = q.iter().filter(|q| q.0 < 700.).collect();
        println!("entrada {}: 1o quadro em {:.0} ms; {} quadros em 0,7 s; mais de 25 ms: {}; pior {:.0} ms; desenho pior {:.1} ms; comeco {:?}", (i - 3) / 2 + 1, l[0].0, l.len(), l.iter().filter(|q| q.1 > 25.).count(), l.iter().skip(1).fold(0f32, |a, q| a.max(q.1)), l.iter().fold(0f32, |a, q| a.max(q.2)), l.iter().take(12).map(|q| (q.1 as i32, q.2 as i32)).collect::<Vec<_>>());
        crate::app::app(|a| { a.predefs.fechar(); a.ir("inicio") });
        if i >= 13 { let _ = slint::quit_event_loop(); }
    });
    tempo
}
/// "--medir <screen>": time between frames and time to draw one, printed after 15 s.
pub fn mede(ui: &Janela, tela: &str) {
    let (tela, some) = tela.split_once('-').map_or((tela, ""), |(a, b)| (a, b));
    crate::app::app(|a| a.ir(tela));
    match some { "bandeja" => { Timer::single_shot(Duration::from_secs(4), crate::janela::esconder); Timer::single_shot(Duration::from_secs(13), || { VOLTA.set(Some(Instant::now())); crate::janela::mostrar(); println!("mostrar levou {} ms", VOLTA.get().unwrap().elapsed().as_millis()) }) }, "min" => { let u = ui.as_weak(); Timer::single_shot(Duration::from_secs(4), move || u.unwrap().window().set_minimized(true)) } _ => {} }
    // moving sound for the bars, silent: it only feeds the screen
    std::thread::spawn(|| { let (e, mut n) = (&fah::motor::SOM.esp, 0u32);
        // the voice path runs too, so the numbers are the ones of the whole program
        let p = std::sync::Arc::new(fah::mic::Painel::default()); p.ruido.store(true, std::sync::atomic::Ordering::Relaxed); p.dorme.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut voz = fah::mic::Cadeia::nova(p);
        loop {
        let x: Vec<f32> = (0..480).map(|_| { n = n.wrapping_add(1); let t = n as f32 / 48000.; (1..24).map(|k| (t * 45. * 1.33f32.powi(k) * 6.283).sin() * (0.5 + 0.5 * (t * (2. + k as f32)).sin()) * 0.05).sum() }).collect();
        voz.processar(&mut x.iter().flat_map(|v| [*v, *v]).collect::<Vec<_>>());
        e.antes(x.iter().copied()); e.meio(x.iter().copied()); e.depois(x.iter().map(|v| v * 1.3), 0); std::thread::sleep(Duration::from_millis(10));
    } });
    let (ini, antes, ult) = (Instant::now(), Cell::new(Instant::now()), Cell::new(Instant::now()));
    let v: RefCell<(Vec<f32>, Vec<f32>)> = RefCell::default();
    let r = ui.window().set_rendering_notifier(move |e, _| match e {
        RenderingState::BeforeRendering => antes.set(Instant::now()),
        RenderingState::AfterRendering if ini.elapsed().as_secs() >= 3 => {
            let mut v = v.borrow_mut();
            v.0.push(ult.replace(Instant::now()).elapsed().as_secs_f32() * 1000.); v.1.push(antes.get().elapsed().as_secs_f32() * 1000.);
            if ini.elapsed().as_secs() >= 15 {
                let p = |l: &mut Vec<f32>| { l.remove(0); l.sort_by(f32::total_cmp); let n = l.len(); format!("mediana {:.1} ms, 99% ate {:.1}, pior {:.1}", l[n / 2], l[n * 99 / 100], l[n - 1]) };
                println!("{} quadros; intervalo: {}; desenho: {}", v.0.len(), p(&mut v.0), p(&mut v.1));
                let _ = slint::quit_event_loop();
            }
        }
        _ => {}
    });
    println!("aviso de quadro: {r:?}");
    // some drawing modes give no frame notice: leave anyway
    Timer::single_shot(Duration::from_secs(16), || { let _ = slint::quit_event_loop(); });
}

/// "--testar": real pointer events inside the window (never the user's mouse), then checks the result.
pub fn testa(ui: &Janela) -> Timer {
    type Passo = Box<dyn Fn(&Janela)>;
    let mut p: VecDeque<Passo> = VecDeque::new();
    let em = |x: f32, y: f32| LogicalPosition::new(x, y);
    macro_rules! ev { ($e:expr) => { p.push_back(Box::new(move |ui| { let _ = ui.window().dispatch_event_with_result($e); })) } }
    macro_rules! clica { ($x:expr, $y:expr, $b:expr) => { ev!(W::PointerMoved { position: em($x, $y) }); ev!(W::PointerPressed { position: em($x, $y), button: $b }); ev!(W::PointerReleased { position: em($x, $y), button: $b }) } }
    macro_rules! arrasta { ($x:expr, $y:expr, $x2:expr, $y2:expr) => { ev!(W::PointerMoved { position: em($x, $y) }); ev!(W::PointerPressed { position: em($x, $y), button: Bt::Left });
        for i in 1..=5 { let k = i as f32 / 5.; ev!(W::PointerMoved { position: em($x + ($x2 - $x) * k, $y + ($y2 - $y) * k) }) } ev!(W::PointerReleased { position: em($x2, $y2), button: Bt::Left }) } }
    macro_rules! tecla { ($t:expr) => { ev!(W::KeyPressed { text: $t.into() }); ev!(W::KeyReleased { text: $t.into() }) } }
    macro_rules! confere { ($n:expr, |$ui:ident| $c:expr) => { p.push_back(Box::new(|$ui: &Janela| println!("{} {}", if $c { "ok   " } else { "FALHA" }, $n))) } }
    macro_rules! espera { ($n:expr) => { for _ in 0..$n { p.push_back(Box::new(|_| {})) } } }
    fn g(ui: &Janela, i: usize) -> f32 { ui.global::<Eq>().get_faixas().row_data(i).unwrap().v }
    fn nomes(ui: &Janela, i: usize) -> i32 { ui.global::<Mix>().get_som().row_data(i).unwrap().total }
    // clicks all over Início while other screens are prepared behind it: nothing of them may react, and the keyboard stays with the window
    p.push_back(Box::new(|_| crate::app::App::aquecer()));
    for i in 0..60 { clica!(100. + (i % 12) as f32 * 95., 240. + (i / 12) as f32 * 70., Bt::Left); }
    confere!("nada escondido recebe clique", |ui| { let m = ui.global::<Mix>(); m.get_pop().is_empty() && m.get_som_p().iter().all(|d| d.k == "som:fone" && !d.mudo && d.vol == 72) && ui.global::<Nav>().get_tela() == "inicio" && !ui.global::<Pd>().get_aberta() });
    espera!(20); confere!("teclado continua na janela", |ui| !ui.global::<Pd>().get_escrevendo() && ui.global::<Nav>().get_aquece().is_empty());
    p.push_back(Box::new(|_| crate::app::app(|a| a.ir("eq")))); espera!(15);
    arrasta!(230., 351., 230., 204.); confere!("arrastar slider 31 ate +15", |ui| g(ui, 0) == 15.);
    ev!(W::PointerScrolled { position: em(230., 300.), delta_x: 0., delta_y: -60. }); confere!("rodinha desce 0,5", |ui| g(ui, 0) == 14.5);
    clica!(307., 480., Bt::Middle); confere!("botao do meio zera", |ui| g(ui, 1) == 0.);
    clica!(384., 374., Bt::Right); confere!("botao direito abre a caixa", |ui| ui.global::<Editor>().get_chave() == "g.2");
    espera!(3); for c in ["-", "3", ",", "5"] { tecla!(c); } tecla!(slint::platform::Key::Return);
    confere!("valor digitado -3,5", |ui| g(ui, 2) == -3.5 && ui.global::<Editor>().get_chave().is_empty());
    clica!(860., 140., Bt::Left); confere!("Mover tudo liga", |ui| ui.global::<Eq>().get_grupo());
    arrasta!(384., 414., 384., 460.); confere!("grupo desce junto", |ui| g(ui, 2) < -6. && g(ui, 0) < 12.);
    tecla!(slint::platform::Key::Escape); confere!("Esc desliga o grupo", |ui| !ui.global::<Eq>().get_grupo());
    clica!(744., 140., Bt::Left); confere!("A/B vai ao B", |ui| ui.global::<Eq>().get_no_b()); clica!(744., 140., Bt::Left); confere!("A/B volta ao A", |ui| !ui.global::<Eq>().get_no_b());
    arrasta!(1050., 274., 1050., 234.); confere!("botao Graves sobe", |ui| ui.global::<Eq>().get_graves().n > 0.65);
    clica!(1196., 140., Bt::Left); espera!(25); confere!("Zerar", |ui| (0..10).all(|i| g(ui, i) == 0.) && ui.global::<Eq>().get_graves().n == 0.5);
    p.push_back(Box::new(|ui| ui.global::<Eq>().invoke_muda_modo(1))); espera!(15);
    clica!(500., 250., Bt::Left); confere!("clique cria ponto", |ui| ui.global::<Eq>().get_pontos().row_count() == 5);
    espera!(25); arrasta!(500., 250., 640., 300.); confere!("arrastar o ponto", |ui| { let q = ui.global::<Eq>().get_pontos().row_data(4).unwrap(); println!("  ponto {} {}", q.x, q.y); (q.x - 448.).abs() < 3. && (q.y - 128.).abs() < 6. });
    clica!(362., 586., Bt::Left); confere!("tipo passa-baixa", |ui| ui.global::<Eq>().get_tipo() == 3);
    tecla!(slint::platform::Key::Delete); espera!(25); confere!("Delete apaga o ponto", |ui| ui.global::<Eq>().get_pontos().row_count() == 4);
    fn lado(ui: &Janela) -> i32 { ui.global::<Nav>().get_eqs() }
    p.push_back(Box::new(|_| crate::app::app(|a| a.ir("eq")))); espera!(16); confere!("deslize acabou", |ui| ui.global::<Nav>().get_sai().is_empty());
    clica!(580., 685., Bt::Left); espera!(16); confere!("Equalizador de novo vira para o microfone", |ui| lado(ui) == 1 && !ui.global::<Nav>().get_vira());
    clica!(580., 685., Bt::Left); espera!(16); confere!("e volta para o som", |ui| lado(ui) == 0 && !ui.global::<Nav>().get_vira());
    clica!(700., 685., Bt::Left); confere!("aba Mixer", |ui| ui.global::<Nav>().get_tela() == "mixer"); espera!(16);
    arrasta!(557., 238., 557., 334.); confere!("volume a 0", |ui| ui.global::<Mix>().get_som_p().row_data(0).unwrap().vol == 0);
    clica!(549., 390., Bt::Left); confere!("mudo", |ui| ui.global::<Mix>().get_som_p().row_data(0).unwrap().mudo);
    arrasta!(246., 536., 96., 300.); confere!("arrastar programa para Caixas", |ui| nomes(ui, 0) == 1 && ui.global::<Mix>().get_toca().row_count() == 2); espera!(3);
    if std::env::var("FAH_VER").is_ok() { espera!(15); p.push_back(Box::new(|ui| { let b = ui.window().take_snapshot().unwrap(); let _ = std::fs::write(format!("{}/ver_{}x{}.rgba", std::env::var("FAH_VER").unwrap(), b.width(), b.height()), b.as_bytes()); })) }
    clica!(89., 428., Bt::Left); espera!(3); confere!("clique no icone abre a caixa", |ui| !ui.global::<Mix>().get_pop().is_empty()); clica!(700., 440., Bt::Left); espera!(12);
    ev!(W::PointerMoved { position: em(89., 428.) }); ev!(W::PointerPressed { position: em(89., 428.), button: Bt::Left }); ev!(W::PointerMoved { position: em(120., 460.) }); ev!(W::PointerMoved { position: em(200., 520.) }); ev!(W::PointerMoved { position: em(334., 560.) });
    ev!(W::PointerReleased { position: em(334., 560.), button: Bt::Left });
    espera!(4); confere!("e de volta para a fila", |ui| nomes(ui, 0) == 0 && ui.global::<Mix>().get_toca().row_count() == 3);
    clica!(334., 536., Bt::Right); confere!("volume do programa abre", |ui| !ui.global::<Mix>().get_pop().is_empty());
    clica!(700., 440., Bt::Left); confere!("clique fora fecha", |ui| ui.global::<Mix>().get_pop().is_empty());
    clica!(570., 136., Bt::Left); espera!(3); confere!("clique no nome abre a troca", |ui| ui.global::<Mix>().get_pop() == "nome");
    for c in ["c", "3", " ", "z"] { tecla!(c); } espera!(3); confere!("letras vao para o nome, nao para os atalhos", |ui| ui.global::<Mix>().get_pop() == "nome" && ui.global::<Nav>().get_tela() == "mixer");
    tecla!(slint::platform::Key::Return); espera!(3); confere!("nome novo no aparelho", |ui| ui.global::<Mix>().get_pop().is_empty() && ui.global::<Mix>().get_som_p().row_data(0).unwrap().n == "c3 z");
    clica!(570., 136., Bt::Left); espera!(3); tecla!("x"); tecla!(slint::platform::Key::Escape); espera!(3); confere!("Esc deixa o nome como estava", |ui| ui.global::<Mix>().get_pop().is_empty() && ui.global::<Mix>().get_som_p().row_data(0).unwrap().n == "c3 z" && ui.global::<Nav>().get_tela() == "mixer");
    clica!(96., 146., Bt::Left); confere!("tornar padrao", |ui| ui.global::<Mix>().get_som_p().row_data(0).unwrap().n == "Caixas de som");
    // tips: gone with the mouse, even when it leaves before they show
    clica!(700., 440., Bt::Left); espera!(3); ev!(W::PointerMoved { position: em(1223., 20.) }); espera!(3); ev!(W::PointerMoved { position: em(640., 560.) }); espera!(32);
    confere!("balao nao aparece depois que o mouse sai", |ui| ui.global::<crate::Dica>().get_texto().is_empty());
    ev!(W::PointerMoved { position: em(1223., 20.) }); espera!(32); confere!("balao aparece e fica", |ui| ui.global::<crate::Dica>().get_texto().starts_with("MAXIMIZAR"));
    if std::env::var("FAH_VER").is_ok() { p.push_back(Box::new(|ui| { let b = ui.window().take_snapshot().unwrap(); let _ = std::fs::write(format!("{}/balao_{}x{}.rgba", std::env::var("FAH_VER").unwrap(), b.width(), b.height()), b.as_bytes()); })) }
    ev!(W::PointerMoved { position: em(640., 560.) }); espera!(2); confere!("e some com o mouse", |ui| ui.global::<crate::Dica>().get_texto().is_empty());
    // presets window
    fn pd(ui: &Janela) -> Pd<'_> { ui.global::<Pd>() }
    fn aq(ui: &Janela) -> Aq<'_> { ui.global::<Aq>() }
    fn eq2() -> serde_json::Value { fah::base::estado("eq2") }
    let enter = slint::platform::Key::Return;
    p.push_back(Box::new(|_| crate::app::app(|a| a.ir("eq")))); espera!(20);
    clica!(110., 140., Bt::Left); espera!(25); confere!("Predefinicoes abre", |ui| pd(ui).get_aberta());
    clica!(160., 289., Bt::Left); confere!("escolhe Festa", |ui| pd(ui).get_nome() == "Festa" && eq2()["preset"] != "Festa"); espera!(4);
    clica!(309., 289., Bt::Left); confere!("estrela da linha", |_ui| fah::predef::favorito(&eq2(), "Festa")); espera!(4);
    clica!(380., 148., Bt::Left); espera!(4); confere!("Novo preset pede o nome", |ui| pd(ui).get_renomeia() && pd(ui).get_nome() == "Meu preset");
    for c in ["A", "b", "c"] { tecla!(c); } tecla!(enter); espera!(4); confere!("nome digitado", |ui| pd(ui).get_nome() == "Abc" && !pd(ui).get_renomeia() && fah::predef::meu(&eq2(), "Abc"));
    tecla!(slint::platform::Key::Delete); espera!(4); confere!("Delete exclui", |ui| !fah::predef::meu(&eq2(), "Abc") && pd(ui).get_aviso_volta());
    p.push_back(Box::new(|ui| pd(ui).invoke_acao("desfazer".into(), "".into()))); confere!("Desfazer traz de volta", |ui| fah::predef::meu(&eq2(), "Abc") && pd(ui).get_nome() == "Abc");
    p.push_back(Box::new(|ui| pd(ui).invoke_escolher("Meu fone".into()))); espera!(4);
    clica!(497., 409., Bt::Left); espera!(2); confere!("tira graves do preset", |_ui| fah::predef::efeitos(&eq2(), "Meu fone").iter().any(|e| e.0 == "tom" && !e.1));
    clica!(298., 678., Bt::Left); espera!(2); confere!("Aplicar ao selecionar toca", |ui| pd(ui).get_vivo() && eq2()["preset"] == "Meu fone");
    clica!(960., 678., Bt::Left); espera!(2); confere!("Cancelar devolve", |ui| !pd(ui).get_vivo() && eq2()["preset"] != "Meu fone" && pd(ui).get_aberta());
    p.push_back(Box::new(|ui| pd(ui).invoke_escolher("Rock".into()))); espera!(2);
    clica!(1088., 678., Bt::Left); espera!(4); confere!("Usar este preset", |ui| !pd(ui).get_aberta() && eq2()["preset"] == "Rock");
    clica!(110., 140., Bt::Left); espera!(25); clica!(266., 82., Bt::Left); espera!(40); confere!("AutoEQ abre", |ui| pd(ui).get_aba() == 1 && aq(ui).get_total() > 5000);
    clica!(230., 149., Bt::Left); espera!(3); for c in ["h", "d", " ", "6", "0", "0"] { tecla!(c); } espera!(4); confere!("busca hd 600", |ui| aq(ui).get_nome() == "Sennheiser HD 600");
    tecla!(slint::platform::Key::DownArrow); espera!(2); confere!("seta desce", |ui| aq(ui).get_linhas().row_data(1).unwrap().sel); tecla!(slint::platform::Key::UpArrow); espera!(2);
    clica!(1106., 678., Bt::Left); espera!(3); confere!("Aplicar EQ", |ui| eq2()["autoeq"]["nome"] == "Sennheiser HD 600" && aq(ui).get_uso() && !aq(ui).get_pode());
    clica!(393., 678., Bt::Left); espera!(3); clica!(1090., 678., Bt::Left); espera!(3); confere!("Remover EQ", |_ui| eq2()["autoeq"].is_null());
    tecla!(slint::platform::Key::Escape); espera!(4); confere!("Esc fecha", |ui| !pd(ui).get_aberta());
    // X: a click only hides, even much later; only holding it leaves
    thread_local!(static X: Cell<(u32, u32)> = const { Cell::new((0, 0)) });
    p.push_back(Box::new(|ui| { let m = ui.global::<crate::Moldura>(); m.on_esconde(|| X.set((X.get().0 + 1, X.get().1))); m.on_sai(|| X.set((X.get().0, X.get().1 + 1))) }));
    for _ in 0..2 { clica!(1260., 20., Bt::Left); espera!(70); } confere!("X clicado so esconde", |_ui| { println!("  escondeu e saiu: {:?}", X.get()); X.get() == (2, 0) });
    ev!(W::PointerMoved { position: em(1260., 20.) }); ev!(W::PointerPressed { position: em(1260., 20.), button: Bt::Left }); espera!(30); ev!(W::PointerMoved { position: em(640., 560.) }); ev!(W::PointerReleased { position: em(640., 560.), button: Bt::Left }); espera!(70);
    confere!("soltar antes de 1 s, fora do X, nao faz nada", |_ui| X.get() == (2, 0));
    ev!(W::PointerMoved { position: em(1260., 20.) }); ev!(W::PointerPressed { position: em(1260., 20.), button: Bt::Left }); espera!(70); ev!(W::PointerReleased { position: em(1260., 20.), button: Bt::Left }); espera!(3);
    confere!("X segurado sai, uma vez", |_ui| X.get() == (2, 1));
    // tour: from Ajustes and F1, every step, leaving in the middle, nothing behind reacts
    fn gui(ui: &Janela) -> Gui<'_> { ui.global::<Gui>() }
    fn em_tela(ui: &Janela) -> (String, i32, i32) { let n = ui.global::<Nav>(); (n.get_tela().into(), n.get_ini(), n.get_eqs()) }
    fn visto() -> serde_json::Value { fah::base::estado("guia") }
    confere!("passeio nao abre sozinho nos testes", |ui| !gui(ui).get_aberto() && visto().is_null());
    p.push_back(Box::new(|_| crate::app::app(|a| a.ir("config")))); espera!(18);
    // room for the equalizer: 6 dB from the start, each button, back to 6
    confere!("folga do som comeca em -6", |ui| { fah::motor::ajustes::aplicar_tudo(); ui.global::<crate::Aju>().get_folga() == -6 && fah::motor::SOM.folga.ler() == -6. });
    for (x, v) in [(303., 0), (345., -3), (429., -9), (471., -12), (387., -6)] { clica!(x, 409., Bt::Left); espera!(6); p.push_back(Box::new(move |ui: &Janela| println!("{} botao da folga {v}", if ui.global::<crate::Aju>().get_folga() == v && fah::motor::SOM.folga.ler() == v as f32 { "ok   " } else { "FALHA" }))); }
    clica!(230., 461., Bt::Left); espera!(16); confere!("botao de Ajustes abre o passeio", |ui| gui(ui).get_aberto() && gui(ui).get_passo() == 0 && em_tela(ui).0 == "inicio");
    clica!(700., 685., Bt::Left); confere!("aba atras do passeio nao reage", |ui| em_tela(ui).0 == "inicio" && gui(ui).get_passo() == 0);
    clica!(800., 470., Bt::Left); espera!(18); confere!("Ver o passeio vai ao Som 3D", |ui| gui(ui).get_passo() == 1 && em_tela(ui).0 == "inicio" && em_tela(ui).1 == 0);
    clica!(460., 685., Bt::Left); espera!(18); confere!("clique na aba acesa avanca para o microfone", |ui| gui(ui).get_passo() == 2 && em_tela(ui).1 == 1);
    tecla!(slint::platform::Key::RightArrow); espera!(18); confere!("seta vai ao Equalizador", |ui| gui(ui).get_passo() == 3 && em_tela(ui).0 == "eq" && em_tela(ui).2 == 0);
    tecla!(slint::platform::Key::RightArrow); espera!(18); confere!("depois o Mixer", |ui| em_tela(ui).0 == "mixer");
    tecla!("3"); tecla!(slint::platform::Key::LeftArrow); espera!(18); confere!("seta volta um passo", |ui| gui(ui).get_passo() == 3 && em_tela(ui).0 == "eq");
    tecla!(slint::platform::Key::Escape); espera!(20); confere!("Esc pula, guarda e volta para Ajustes", |ui| !gui(ui).get_aberto() && visto() == "2.0" && em_tela(ui) == ("config".into(), 0, 0));
    p.push_back(Box::new(|_| crate::app::app(|a| a.ir("mixer")))); espera!(18);
    tecla!(slint::platform::Key::F1); espera!(16); confere!("F1 abre o passeio", |ui| gui(ui).get_aberto());
    for _ in 0..7 { tecla!(slint::platform::Key::Return); espera!(3); } espera!(24); confere!("ate o fim, rapido, volta para o Mixer", |ui| !gui(ui).get_aberto() && em_tela(ui) == ("mixer".into(), 0, 0) && ui.global::<Nav>().get_sai().is_empty() && !ui.global::<Nav>().get_vira());
    tecla!(slint::platform::Key::F1); espera!(16); clica!(445., 470., Bt::Left); espera!(20); confere!("Agora nao fecha", |ui| !gui(ui).get_aberto() && em_tela(ui).0 == "mixer");
    p.push_back(Box::new(|_| { let _ = slint::quit_event_loop(); }));
    let (t, u, p) = (Timer::default(), ui.as_weak(), RefCell::new(p));
    t.start(TimerMode::Repeated, Duration::from_millis(25), move || { let f = p.borrow_mut().pop_front(); if let (Some(f), Some(ui)) = (f, u.upgrade()) { f(&ui) } });
    t
}

