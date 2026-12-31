//! The window itself: size, tray, exit.
use crate::{Janela, Moldura, app::app, sistema};
use fah::{base::{estado, salvar, sim, texto}, motor};
use windows::Win32::{Foundation::{HWND, POINT, RECT}, Graphics::{Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute}, Gdi::*}, UI::{HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI}, WindowsAndMessaging::*}};
use slint::{ComponentHandle, PhysicalPosition, winit_030::WinitWindowAccessor};
use std::cell::Cell;

thread_local!(static LUGAR: Cell<Option<PhysicalPosition>> = const { Cell::new(None) });
pub fn tamanho(t: &str) -> (f32, f32) { if t == "min" { (1080., 608.) } else { (1440., 810.) } }

/// Centered on its monitor (first time: the one with the mouse) with one of the two sizes; what does not fit becomes the small one.
/// Works before the window exists: Windows itself only makes it when the event loop runs.
pub fn por_tamanho(ui: &Janela, t: &str) {
    let w = ui.window();
    if w.is_maximized() { w.set_maximized(false) }
    let (mut p, mut m) = (POINT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
    let (mut e, mut ey) = (96, 96);
    unsafe {
        let _ = GetCursorPos(&mut p);
        if w.with_winit_window(|_| ()).is_some() { let (o, z) = (w.position(), w.size()); p = POINT { x: o.x + z.width as i32 / 2, y: o.y + z.height as i32 / 2 } }
        let h = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(h, &mut m).as_bool() { return }
        let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut e, &mut ey);
    }
    let (r, e) = (m.rcWork, e as f32 / 96.);
    let cabe = |t: &str| { let (l, a) = tamanho(t); ((l * e) as i32, (a * e) as i32) };
    let (aw, ah) = (r.right - r.left, r.bottom - r.top);
    let (mut l, mut h) = cabe(t);
    if l > aw || h > ah { (l, h) = cabe("min") }
    w.set_size(slint::PhysicalSize::new(l as u32, h as u32));
    w.set_position(PhysicalPosition::new(r.left + (aw - l) / 2, r.top + (ah - h) / 2));
}
/// Maximize held for 1 s: the other size.
pub fn trocar_tamanho() { let t = if texto("tam").as_deref() == Some("min") { "max" } else { "min" }; salvar("tam", t); app(|a| por_tamanho(&a.ui(), t)) }

pub fn mostrar() {
    app(|a| { let ui = a.ui();
        let nova = !ui.window().is_visible();
        let _ = ui.show();
        if nova { match LUGAR.get() { Some(p) => ui.window().set_position(p), None => por_tamanho(&ui, &texto("tam").unwrap_or("max".into())) } }
        ui.window().with_winit_window(|w| { w.set_minimized(false); w.focus_window(); });
        crate::ritmo(true);
        a.voltou();
    });
    crate::app::App::aquecer();
    enxugar_em(5);
}
/// Goes to the tray: the sound keeps passing, the screens stop.
pub fn esconder() {
    app(|a| { let ui = a.ui(); LUGAR.set(Some(ui.window().position())); a.sumiu(); let _ = ui.hide(); });
    crate::ritmo(false);
    enxugar_em(1);
}
/// Not in the middle of a movement: only after the window has settled.
pub fn enxugar_em(s: u64) { thread_local!(static T: slint::Timer = slint::Timer::default()); T.with(|t| t.start(slint::TimerMode::SingleShot, std::time::Duration::from_secs(s), fah::base::enxugar)) }
pub fn fechar() { if sim(&estado("cfg")["xBandeja"], true) { esconder() } else { sair("fechar") } }
/// The window goes away at once; the rest closes behind.
pub fn sair(motivo: &str) {
    app(|a| { let _ = a.ui().hide(); });
    sistema::tirar_bandeja();
    motor::encerrar(motivo);
    let _ = slint::quit_event_loop();
}

pub fn ligar_moldura(ui: &crate::Janela) {
    let m = ui.global::<Moldura>();
    macro_rules! janela { ($on:ident, |$w:ident| $f:expr) => { { let u = ui.as_weak(); m.$on(move || { if let Some(ui) = u.upgrade() { ui.window().with_winit_window(|$w| { let _ = $f; }); } }) } } }
    janela!(on_arrasta, |w| w.drag_window());
    janela!(on_minimiza, |w| w.set_minimized(true));
    janela!(on_maximiza, |w| w.set_maximized(!w.is_maximized()));
    m.on_troca_tamanho(trocar_tamanho);
    m.on_esconde(fechar);
    m.on_sai(|| sair("X segurado"));
}

/// Nothing of the window can be seen: other solid windows are over all of it. Transparent ones (overlays) do not count.
pub fn coberta(ui: &Janela) -> bool {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Some(h) = ui.window().with_winit_window(|w| w.window_handle().ok().and_then(|h| if let RawWindowHandle::Win32(h) = h.as_raw() { Some(HWND(h.hwnd.get() as _)) } else { None })).flatten() else { return false };
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() { return false }
        let resta = CreateRectRgnIndirect(&r);
        let (mut a, mut vazia) = (h, false);
        while let Ok(w) = GetWindow(a, GW_HWNDPREV) {
            a = w;
            if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || GetWindowLongW(w, GWL_EXSTYLE) as u32 & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP).0 != 0 { continue }
            let (mut oculta, mut q) = (0u32, RECT::default());
            let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&raw mut oculta).cast(), 4);
            if oculta != 0 || DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut q).cast(), size_of::<RECT>() as u32).is_err() { continue }
            // a window with a shape of its own may have holes
            let f = CreateRectRgn(0, 0, 0, 0);
            let forma = GetWindowRgn(w, f); let _ = DeleteObject(f.into());
            if forma != RGN_ERROR { continue }
            let (l, t) = (IsZoomed(w).as_bool(), 8);                       // round corners let a little through
            let q = if l { q } else { RECT { left: q.left + t, top: q.top + t, right: q.right - t, bottom: q.bottom - t } };
            let o = CreateRectRgnIndirect(&q);
            vazia = CombineRgn(Some(resta), Some(resta), Some(o), RGN_DIFF) == NULLREGION;
            let _ = DeleteObject(o.into());
            if vazia { break }
        }
        let _ = DeleteObject(resta.into());
        vazia
    }
}
