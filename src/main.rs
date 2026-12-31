#![cfg_attr(not(test), windows_subsystem = "windows")]
//! FAH: equalizer, 3D sound and clean microphone for everything Windows plays. The window and what starts it.
mod ajustes;
mod app;
mod atualiza;
mod autoeq;
mod barra;
mod cabo;
mod desfazer;
mod eq;
mod guia;
mod icones;
mod inicio;
mod janela;
mod mixer;
mod predefs;
mod provas;
mod sistema;
slint::include_modules!();

use app::{App, app};
use fah::{base::{self, estado, log, sim, texto}, motor::{self, surround}};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::{event::{ElementState, MouseButton, WindowEvent as Evento}, keyboard::{KeyCode, ModifiersState, PhysicalKey}}};
use slint::{ComponentHandle, Timer, TimerMode, platform::WindowEvent};
use std::{cell::Cell, time::{Duration, Instant}};

/// The 1280x720 layout always fills the window: wider or taller = more room, never less.
fn zoom(w: &slint::Window, larg: u32, alt: u32) {
    if larg < 50 || alt < 50 { return }
    let z = (larg as f32 / 1280.).min(alt as f32 / 720.).clamp(0.5, 3.);
    if (w.scale_factor() - z).abs() > 0.001 { let _ = w.dispatch_event_with_result(WindowEvent::ScaleFactorChanged { scale_factor: z }); }
}

thread_local!(static RELOGIO: (Timer, Cell<Instant>, Cell<u32>, Cell<bool>) = (Timer::default(), Cell::new(Instant::now()), Cell::new(0), Cell::new(false)));
/// The clock of the screens: 30 times a second while the window shows, 4 times a second in the tray (presets still follow programs and outputs).
pub fn ritmo(visivel: bool) {
    RELOGIO.with(|r| r.0.start(TimerMode::Repeated, Duration::from_millis(if visivel { 32 } else { 250 }), move || app(|a| {
        a.olhar();
        let ui = a.ui();
        // every 1/8 s: a window fully behind others draws nothing
        if visivel && RELOGIO.with(|r| r.2.get()) % 4 == 0 { let c = !provas::SEMPRE.load(std::sync::atomic::Ordering::Relaxed) && janela::coberta(&ui); RELOGIO.with(|r| r.3.set(c)) }
        let vendo = visivel && !ui.window().is_minimized() && !RELOGIO.with(|r| r.3.get());
        motor::MIC.vendo.store(vendo && a.mostra_mic(), std::sync::atomic::Ordering::Relaxed);
        let (dt, n) = RELOGIO.with(|r| (r.1.replace(Instant::now()).elapsed().as_secs_f32().min(0.1), r.2.replace(r.2.get().wrapping_add(1))));
        if !vendo { return }
        if n % 4 == 0 { a.desfazer.olhar() }
        // 30 times a second in use; half of it while the user is in another program
        let passo = if provas::SEMPRE.load(std::sync::atomic::Ordering::Relaxed) || ui.window().with_winit_window(|w| w.has_focus()).unwrap_or(true) { 1 } else { 2 };
        let (vez, dt) = (n % passo == 0, dt * passo as f32);
        // the one sliding out keeps moving too
        for t in [a.tela(), a.saindo()] { match t.as_str() {
            "mixer" if vez => a.mixer.quadro(dt),
            "eq" if vez => { a.eq.ouvir(); a.eq.espectro(dt) }
            "inicio" if vez => a.inicio.quadro(dt),
            "ruido" if n % 3 == 0 => a.inicio.ao_vivo_passo(),
            _ => {}
        } }
    })));
}

fn eventos(ui: &Janela) {
    let (u, mods) = (ui.as_weak(), Cell::new(ModifiersState::empty()));
    ui.window().on_winit_window_event(move |w, ev| {
        let mut r = EventResult::Propagate;
        if matches!(ev, Evento::Moved(_) | Evento::Resized(_) | Evento::Focused(_) | Evento::RedrawRequested) && let Some(ui) = u.upgrade() { janela::vigiar(&ui) }
        if matches!(ev, Evento::RedrawRequested) { provas::redesenho() }
        match ev {
            // zoom first, then Slint lays out the new size with it
            Evento::Resized(t) => { zoom(w, t.width, t.height); if let Some(ui) = u.upgrade() { ui.global::<Moldura>().set_maximizada(w.is_maximized()) } }
            // the zoom follows the window size, not the scale of the monitor
            Evento::ScaleFactorChanged { .. } => r = EventResult::PreventDefault,
            Evento::ModifiersChanged(m) => { mods.set(m.state()); app(|a| { a.ajustes.mudou_mods(m.state()); a.predefs.mudou_mods(m.state()) }) }
            Evento::KeyboardInput { event: e, .. } => app(|a| {
                if a.ajustes.gravando() { a.ajustes.tecla(e, mods.get()); r = EventResult::PreventDefault }
                else if a.predefs.gravando() { a.predefs.gravar_tecla(e, mods.get()); r = EventResult::PreventDefault }
                else if e.physical_key == PhysicalKey::Code(KeyCode::KeyC) && a.tela() == "inicio" && mods.get().is_empty() { if e.state == ElementState::Released { a.inicio.soltar() } else if !e.repeat && !a.cabo.aberto() && !a.guia.aberto() { a.inicio.segurar(); } }
                if e.state == ElementState::Pressed { a.desfazer.mexeu(None) }
            }),
            Evento::MouseInput { state, button: MouseButton::Left | MouseButton::Right, .. } => app(|a| a.desfazer.mexeu(Some(*state == ElementState::Pressed))),
            Evento::MouseWheel { .. } => app(|a| a.desfazer.mexeu(None)),
            Evento::Focused(false) => app(|a| { a.inicio.soltar(); a.ajustes.sair(); a.desfazer.mexeu(Some(false)) }),
            _ => {}
        }
        r
    });
    ui.window().on_close_requested(|| { janela::fechar(); slint::CloseRequestResponse::KeepWindowShown });
}

fn main() -> Result<(), slint::PlatformError> {
    let nasceu = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    let tem = |a: &str| args.iter().any(|x| x == a);
    let depois = |a: &str| args.iter().position(|x| x == a).and_then(|i| args.get(i + 1)).cloned();
    std::panic::set_hook(Box::new(|e| log(format!("QUEDA: {e}"))));
    // helper copies of the same exe
    if let Some(p) = depois("--guardiao").and_then(|p| p.parse().ok()) { motor::guardiao(p); return Ok(()) }
    if let Some(n) = depois("--surround71-admin").and_then(|n| n.parse().ok()) { std::process::exit(surround::parte_admin(n)) }
    if let Some(p) = depois("--trocar") { std::process::exit(atualiza::trocar(p.as_ref(), &base::exe()).map_or_else(|e| { log(format!("trocar: {e}")); 1 }, |()| 0)) }
    if let Some(p) = depois("--esperar").and_then(|p| p.parse().ok()) { sistema::esperar(p) }

    let (prova, bandeja) = (["--testar", "--fotos", "--medir", "--entrar", "--filme"].iter().any(|a| tem(a)), tem("--bandeja"));
    provas::SEMPRE.store(prova && !args.iter().any(|a| a.ends_with("-coberta")), std::sync::atomic::Ordering::Relaxed);
    let _unica = if prova { None } else { match sistema::unica(bandeja) { Some(u) => Some(u), None => return Ok(()) } };
    // the window needs its own kind of COM on this thread: first of all, or the engine chooses another one and no window opens
    unsafe { let _ = windows::Win32::System::Ole::OleInitialize(None); }
    if !prova { log(format!("FAH {} abriu", atualiza::VERSAO)); motor::iniciar() }

    // the default table for a million textures costs 32 MB of memory; the screens use a few dozen
    let mut video = slint::wgpu_30::WGPUSettings::default();
    video.backends = slint::wgpu_30::wgpu::Backends::DX12;
    video.device_required_limits.max_non_sampler_bindings = 2048;
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("skia".into()).require_wgpu_30(slint::wgpu_30::WGPUConfiguration::Automatic(video)).select()?;
    let ui = Janela::new()?;
    App::criar(&ui);
    if !prova { app(|a| a.mixer.ligar_real()) }
    ui.on_tecla(|t, ctrl, shift| { let mut r = false; app(|a| r = a.tecla(&t, ctrl, shift)); r });
    janela::ligar_moldura(&ui);
    eventos(&ui);

    let tam = texto("tam").unwrap_or("max".into());
    if prova && std::env::var_os("FAH_PONTO").is_none() { let l = depois("--largura").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1280); ui.window().set_size(slint::PhysicalSize::new(l, l * 9 / 16)) } else { janela::por_tamanho(&ui, &tam) }
    if !(bandeja && sim(&estado("cfg")["minimizado"], true)) { ui.show()?; ritmo(true); App::aquecer(); if !prova { app(|a| a.guia.primeira(a)) } } else { ritmo(false) }
    janela::enxugar_em(5);
    let _provas = depois("--fotos").map(|p| provas::fotografa(&ui, p)).or_else(|| tem("--testar").then(|| provas::testa(&ui))).or_else(|| depois("--entrar").map(|t| provas::entra(&ui, &t, nasceu)));
    let _filme = depois("--filme").map(|p| provas::filma(&ui, p));
    if let Some(t) = depois("--medir") { provas::mede(&ui, &t) }
    if !prova {
        sistema::iniciar(); barra::iniciar(); ajustes::aplicar_inicio(); atualiza::ao_abrir();
        if sim(&estado("cfg")["autoAtualizar"], true) { Timer::single_shot(Duration::from_secs(3), || atualiza::procurar(true)) }
    }
    if let Err(e) = slint::run_event_loop_until_quit() { log(format!("tela: {e}")); return Err(e) }
    if !prova { sistema::tirar_bandeja(); motor::encerrar("saída"); base::descarregar() }
    Ok(())
}
