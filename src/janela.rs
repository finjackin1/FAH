//! The window itself: size, tray, exit.
use crate::{Janela, Moldura, app::app, sistema};
use fah::{base::{estado, salvar, sim, texto}, motor};
use windows::Win32::{Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM}, Graphics::{Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute}, Gdi::*}, UI::{HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI}, Shell::{DefSubclassProc, SetWindowSubclass}, WindowsAndMessaging::*}};
use slint::{ComponentHandle, LogicalSize, PhysicalPosition, winit_030::WinitWindowAccessor};
use std::cell::Cell;

thread_local! {
    /// Where the window was when it went to the tray.
    static LUGAR: Cell<Option<RECT>> = const { Cell::new(None) };
    static VIGIADA: Cell<isize> = const { Cell::new(0) };
    /// Scale of the monitor the window has the size for, and that size when it is one of the two of FAH (not snapped by the user).
    static ESCALA: Cell<u32> = const { Cell::new(0) };
    static MEDIDA: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    static ARRASTANDO: Cell<bool> = const { Cell::new(false) };
}
pub fn tamanho(t: &str) -> (f32, f32) { if t == "min" { (1080., 608.) } else { (1440., 810.) } }
fn tam() -> String { texto("tam").unwrap_or("max".into()) }

/// Size in pixels on a monitor of this scale and free area; what does not fit becomes the small one.
fn medida(t: &str, dpi: u32, area: &RECT) -> (i32, i32) {
    let cabe = |t: &str| { let (l, a) = tamanho(t); ((l * dpi as f32 / 96.) as i32, (a * dpi as f32 / 96.) as i32) };
    let (l, a) = cabe(t);
    if l > area.right - area.left || a > area.bottom - area.top { cabe("min") } else { (l, a) }
}
/// Free area and scale of a monitor.
fn monitor(h: HMONITOR) -> Option<(RECT, u32)> {
    let (mut m, mut e, mut ey) = (MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }, 96, 96);
    unsafe { if !GetMonitorInfoW(h, &mut m).as_bool() { return None } let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut e, &mut ey); }
    Some((m.rcWork, e))
}
fn janela(ui: &Janela) -> Option<HWND> {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    ui.window().with_winit_window(|w| w.window_handle().ok().and_then(|h| if let RawWindowHandle::Win32(h) = h.as_raw() { Some(HWND(h.hwnd.get() as _)) } else { None })).flatten()
}
fn retangulo(h: HWND) -> RECT { let mut r = RECT::default(); let _ = unsafe { GetWindowRect(h, &mut r) }; r }
/// Place and size at once: in two steps the first one could change the monitor.
fn mover(h: HWND, x: i32, y: i32, l: i32, a: i32) {
    unsafe {
        // the invisible frame, when there is one
        let (r, mut c) = (retangulo(h), RECT::default());
        let _ = GetClientRect(h, &mut c);
        let (bl, ba) = (r.right - r.left - c.right, r.bottom - r.top - c.bottom);
        let _ = SetWindowPos(h, None, x - bl / 2, y, l + bl, a + ba, SWP_NOZORDER | SWP_NOACTIVATE);
        ESCALA.set(GetDpiForWindow(h)); MEDIDA.set((r_l(h), r_a(h)));
    }
}
fn r_l(h: HWND) -> i32 { let r = retangulo(h); r.right - r.left }
fn r_a(h: HWND) -> i32 { let r = retangulo(h); r.bottom - r.top }

/// Centered on its monitor (first time: the one with the mouse) with one of the two sizes.
pub fn por_tamanho(ui: &Janela, t: &str) {
    let w = ui.window();
    if w.is_maximized() { w.set_maximized(false) }
    let h = janela(ui);
    let m = unsafe { match h {
        Some(h) => MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST),
        None => { let mut p = POINT::default(); let _ = GetCursorPos(&mut p); if let Ok(q) = std::env::var("FAH_PONTO") && let Some((x, y)) = q.split_once(',') { p = POINT { x: x.parse().unwrap_or(0), y: y.parse().unwrap_or(0) } } MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) }
    } };
    let Some((r, e)) = monitor(m) else { return };
    let (l, a) = medida(t, e, &r);
    let (x, y) = (r.left + (r.right - r.left - l) / 2, r.top + (r.bottom - r.top - a) / 2);
    match h {
        Some(h) => { vigiar(ui); mover(h, x, y, l, a) }
        // Windows makes the window on the main monitor and scales it on the way to this one: the size goes without the scale
        None => { let z = e as f32 / 96.; w.set_size(LogicalSize::new(l as f32 / z, a as f32 / z)); w.set_position(PhysicalPosition::new(x, y)) }
    }
}
/// From the first event of each window on (Windows makes another one after the tray).
pub fn vigiar(ui: &Janela) {
    let Some(h) = janela(ui) else { return };
    if VIGIADA.replace(h.0 as isize) == h.0 as isize { return }
    ARRASTANDO.set(false);
    unsafe {
        let _ = SetWindowSubclass(h, Some(vigia), 1, 0);
        ESCALA.set(GetDpiForWindow(h));
        if !IsZoomed(h).as_bool() { MEDIDA.set((r_l(h), r_a(h))) }
    }
}
/// The window keeps its size while it is dragged; the size for the other monitor comes once, on release. Changing it on the way
/// (what the window library does) moves the window back over the first monitor, and it goes on forever.
unsafe extern "system" fn vigia(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    const ACERTA: u32 = WM_APP + 0x3A;
    unsafe {
        match m {
            WM_ENTERSIZEMOVE => ARRASTANDO.set(true),
            WM_EXITSIZEMOVE => { ARRASTANDO.set(false); let _ = PostMessageW(Some(h), ACERTA, WPARAM(0), LPARAM(0)); }
            WM_DPICHANGED => { let _ = PostMessageW(Some(h), ACERTA, WPARAM(0), LPARAM(0)); return LRESULT(0) }
            WM_SIZE if w.0 as u32 == SIZE_RESTORED && ESCALA.get() != GetDpiForWindow(h) => { let _ = PostMessageW(Some(h), ACERTA, WPARAM(0), LPARAM(0)); }
            ACERTA => { acertar(h); return LRESULT(0) }
            _ => {}
        }
        DefSubclassProc(h, m, w, l)
    }
}
/// The window is on a monitor of another scale: its size there, whole inside it, under the mouse that brought it.
fn acertar(h: HWND) {
    unsafe {
        let dpi = GetDpiForWindow(h);
        if ARRASTANDO.get() || IsZoomed(h).as_bool() || IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() || dpi == ESCALA.get() || ESCALA.get() == 0 { return }
        let Some((area, _)) = monitor(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)) else { return };
        let r = retangulo(h);
        let (l, a) = (r.right - r.left, r.bottom - r.top);
        let (nl, na) = if (l, a) == MEDIDA.get() { medida(&tam(), dpi, &area) } else { (l * dpi as i32 / ESCALA.get() as i32, a * dpi as i32 / ESCALA.get() as i32) };
        let (nl, na) = (nl.min(area.right - area.left), na.min(area.bottom - area.top));
        let mut p = POINT::default(); let _ = GetCursorPos(&mut p);
        if p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom { p = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 } }
        let (x, y) = encaixe(r, p, (nl, na), &area);
        mover(h, x, y, nl, na);
    }
}
/// New corner: the point of the window under the mouse stays there, and nothing goes out of the area.
fn encaixe(r: RECT, p: POINT, (l, a): (i32, i32), area: &RECT) -> (i32, i32) {
    let x = p.x - ((p.x - r.left) as i64 * l as i64 / (r.right - r.left).max(1) as i64) as i32;
    let y = p.y - ((p.y - r.top) as i64 * a as i64 / (r.bottom - r.top).max(1) as i64) as i32;
    (x.clamp(area.left, (area.right - l).max(area.left)), y.clamp(area.top, (area.bottom - a).max(area.top)))
}
/// Maximize held for 1 s: the other size.
pub fn trocar_tamanho() { let t = if texto("tam").as_deref() == Some("min") { "max" } else { "min" }; salvar("tam", t); app(|a| por_tamanho(&a.ui(), t)) }

pub fn mostrar() {
    app(|a| { let ui = a.ui();
        let nova = !ui.window().is_visible();
        let _ = ui.show();
        if nova { match (LUGAR.get(), janela(&ui)) { (Some(r), Some(h)) if !ui.window().is_maximized() => { vigiar(&ui); mover(h, r.left, r.top, r.right - r.left, r.bottom - r.top) } (Some(_), Some(_)) => {} _ => por_tamanho(&ui, &tam()) } }
        ui.window().with_winit_window(|w| { w.set_minimized(false); w.focus_window(); });
        crate::ritmo(true);
        a.voltou();
    });
    crate::app::App::aquecer();
    enxugar_em(5);
}
/// Goes to the tray: the sound keeps passing, the screens stop.
pub fn esconder() {
    app(|a| { let ui = a.ui(); if let Some(h) = janela(&ui) && !ui.window().is_maximized() { LUGAR.set(Some(retangulo(h))) } a.sumiu(); let _ = ui.hide(); });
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
    let Some(h) = janela(ui) else { return false };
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

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn tamanho_e_lugar_em_cada_monitor() {
        let (um, dois) = (RECT { left: 0, top: 0, right: 1920, bottom: 1032 }, RECT { left: 0, top: 1080, right: 1920, bottom: 2088 });
        assert_eq!((medida("max", 96, &um), medida("min", 96, &um)), ((1440, 810), (1080, 608)));
        assert_eq!(medida("max", 144, &dois), (1620, 912));                  // 2160 x 1215 does not fit
        // from the 150% one up to the 100% one, held by the bar: smaller, the mouse still over the bar
        let r = RECT { left: 100, top: 200, right: 1720, bottom: 1112 };
        let (x, y) = encaixe(r, POINT { x: 910, y: 220 }, (1080, 608), &um);
        assert_eq!((x, y), (370, 207));
        // down to the 150% one near its corner: whole inside it
        assert_eq!(encaixe(RECT { left: 1200, top: 1700, right: 2280, bottom: 2308 }, POINT { x: 1300, y: 1710 }, (1620, 912), &dois), (300, 1176));
    }
}
