//! Wheel over the icon of a program on the taskbar: its volume, the same as the wheel in the Mixer, with a small label over the icon.
//! The wheel never goes on to the taskbar there: with another program that does the same (Windhawk) the volume would move twice.
//! Mouse hook on its own thread; the icons are read by UI Automation when the mouse is over the taskbar, at most once a second.
use fah::{base::{estado, log, sim}, motor::{encerrando, mesa::{MESA, MUDOU, RODA, arquivo_de, raiz}, programa::processos}, util::agora};
use std::{collections::HashMap, path::Path, sync::{Mutex, atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed}}};
use windows::{Win32::{Foundation::*, Graphics::Gdi::*, Storage::{EnhancedStorage::PKEY_AppUserModel_ID, Packaging::Appx::GetApplicationUserModelId}, System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::*, Variant::VARIANT},
    UI::{Accessibility::*, HiDpi::*, Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow}, WindowsAndMessaging::*}}, core::{BOOL, BSTR, PCWSTR, PWSTR, w}};

/// Program of an icon. `raizes`: its first processes, so two Braves opened apart are two.
#[derive(Clone, Debug, PartialEq, Default)]
struct Alvo { x: String, raizes: Vec<u32> }
/// Window with a title. ids = what the taskbar may call it; solta = it has no id of its own (the taskbar uses the exe).
#[derive(Clone, Default)]
struct Jan { ids: Vec<String>, solta: bool, x: String, raiz: u32, titulo: String }
/// Icons on the taskbar and the program of each one, if it makes sound or did since it opened (None = no: the wheel does nothing).
static ALVOS: Mutex<Vec<(RECT, Option<Alvo>)>> = Mutex::new(vec![]);
static LIDO: AtomicU64 = AtomicU64::new(0);
static LENDO: AtomicBool = AtomicBool::new(false);
/// Part of a wheel step still to come (touchpads and fine wheels send less than 120 at a time).
static RESTO: AtomicI32 = AtomicI32::new(0);
/// Settings > "Volume na barra".
static LIGADA: AtomicBool = AtomicBool::new(true);
pub fn ligar() { let on = sim(&estado("cfg")["rodaBarra"], true); LIGADA.store(on, Relaxed); RODA.store(on, Relaxed); if on { MUDOU.store(true, Relaxed); MESA.fazer(|_| {}) } }
const CLASSES: [PCWSTR; 2] = [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")];

pub fn iniciar() {
    ligar();
    std::thread::spawn(aviso::cuidar);
    std::thread::spawn(|| unsafe {
        // Windows takes a hook away, without a word, when it answers late a few times (a game using the whole processor): answers first, and is put back every minute
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let mut g = match SetWindowsHookExW(WH_MOUSE_LL, Some(gancho), None, 0) { Ok(g) => g, Err(e) => return log(format!("barra: gancho falhou: {e}")) };
        let refaz = SetTimer(None, 0, 60_000, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if m.message == WM_TIMER && m.hwnd.is_invalid() && m.wParam.0 == refaz { if let Ok(n) = SetWindowsHookExW(WH_MOUSE_LL, Some(gancho), None, 0) { let _ = UnhookWindowsHookEx(g); g = n } continue }
            DispatchMessageW(&m);
        }
    });
}
fn na_barra(p: POINT) -> bool {
    unsafe { let mut b = [0u16; 64]; let n = GetClassNameW(GetAncestor(WindowFromPoint(p), GA_ROOT), &mut b) as usize; CLASSES.iter().any(|c| c.as_wide() == &b[..n]) }
}
unsafe extern "system" fn gancho(c: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if c >= 0 && LIGADA.load(Relaxed) && matches!(wp.0 as u32, WM_MOUSEMOVE | WM_MOUSEWHEEL) {
            let i = &*(lp.0 as *const MSLLHOOKSTRUCT);
            let p = i.pt;
            let velho = agora().saturating_sub(LIDO.load(Relaxed)) > 1000;
            if wp.0 as u32 == WM_MOUSEMOVE { if velho && na_barra(p) { ler() } }
            else {
                let alvo = ALVOS.lock().unwrap().iter().find(|(r, _)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom).cloned();
                if velho && na_barra(p) { ler() }
                if let Some((r, x)) = alvo && !encerrando() && na_barra(p) {
                    if let Some(x) = x { rodar(r, x, (i.mouseData >> 16) as i16 as i32) }
                    return LRESULT(1)
                }
            }
        }
        CallNextHookEx(None, c, wp, lp)
    }
}
/// 2% a step, like in the Mixer. The work is the mixer thread's: a slow hook would hold the mouse.
fn rodar(onde: RECT, a: Alvo, d: i32) {
    let r = RESTO.load(Relaxed);
    let t = if r.signum() * d.signum() < 0 { d } else { r + d };
    RESTO.store(t % 120, Relaxed);
    if t / 120 != 0 { MESA.fazer(move |m| if let Some((_, v)) = m.roda(&a.x, &a.raizes, t / 120 * 2) { aviso::mostrar(onde, v) }) }
}
fn ler() {
    LIDO.store(agora(), Relaxed);
    if LENDO.swap(true, Relaxed) { return }
    std::thread::spawn(|| {
        match montar() { Ok(v) => *ALVOS.lock().unwrap() = v, Err(e) => log(format!("barra: {e}")) }
        LIDO.store(agora(), Relaxed); LENDO.store(false, Relaxed);
    });
}
fn montar() -> windows::core::Result<Vec<(RECT, Option<Alvo>)>> {
    // the mixer thread is busy: what was known goes on
    let Some(ok) = MESA.perguntar(|m| m.com_som()) else { return Ok(ALVOS.lock().unwrap().clone()) };
    let mut r = vec![];
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let cond = ui.CreatePropertyCondition(UIA_ClassNamePropertyId, &VARIANT::from(BSTR::from("Taskbar.TaskListButtonAutomationPeer")))?;
        let mut janelas: Option<Vec<Jan>> = None;
        for c in CLASSES {
            let mut h = HWND::default();
            while let Ok(n) = FindWindowExW(None, Some(h), c, None) {
                h = n;
                let l = ui.ElementFromHandle(h)?.FindAll(TreeScope_Descendants, &cond)?;
                for i in 0..l.Length()? {
                    let b = l.GetElement(i)?;
                    let id = b.CurrentAutomationId()?.to_string();
                    let Some(id) = id.strip_prefix("Appid: ") else { continue };
                    r.push((b.CurrentBoundingRectangle()?, do_mixer(id, &b.CurrentName()?.to_string(), &ok, janelas.get_or_insert_with(janelas_abertas))));
                }
            }
        }
    }
    Ok(r)
}
/// Taskbar icon -> program, only if it is in `ok` (by first process): it makes sound or did since it opened.
/// First the windows of the icon; then sound of the same program, or of the id, that belongs to no window on the screen.
fn do_mixer(id: &str, botao: &str, ok: &HashMap<u32, String>, jans: &[Jan]) -> Option<Alvo> {
    let id = id.to_lowercase();
    let exe = id.ends_with(".exe").then(|| Path::new(&id).file_stem().map(|x| x.to_string_lossy().into_owned())).flatten();
    let mut w: Vec<&Jan> = jans.iter().filter(|j| j.ids.contains(&id)).collect();
    if w.is_empty() && let Some(x) = &exe { w = jans.iter().filter(|j| j.solta && j.x == *x).collect() }
    // "never combine": one button per window, with its title
    let so: Vec<&Jan> = w.iter().copied().filter(|j| botao.starts_with(&j.titulo)).collect();
    if !so.is_empty() { w = so }
    let alvo = |mut r: Vec<u32>| { r.sort(); r.dedup(); let x = ok.get(r.first()?)?.clone(); r.retain(|r| ok[r] == x); Some(Alvo { x, raizes: r }) };
    let sem_janela = |f: &dyn Fn(&str) -> bool| alvo(ok.iter().filter(|(r, x)| f(x) && !jans.iter().any(|j| j.raiz == **r)).map(|o| *o.0).collect());
    alvo(w.iter().map(|j| j.raiz).filter(|r| ok.contains_key(r)).collect())
        .or_else(|| sem_janela(&|x| exe.as_deref() == Some(x) || w.iter().any(|j| j.x == x)))
        .or_else(|| sem_janela(&|x| exe.is_none() && id.split(['.', '\\', '_', '-', ' ', '!']).any(|p| p == x)))
}
/// Small pill with the volume, over the icon (the preview already tells the name); it takes no focus and no clicks, and leaves by itself.
/// To be in front of the window preview it has to be on the layer of the system's own notices: a window gets there when one of Explorer's that is there owns it.
/// Owned windows share the input queue with the owner, so this one has its own thread, which does nothing else, and only exists while it shows.
mod aviso {
    use super::*;
    use windows::{Win32::{Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute}, System::LibraryLoader::GetProcAddress}, core::s};
    static FIO: AtomicU32 = AtomicU32::new(0);
    static VOLUME: AtomicI32 = AtomicI32::new(0);
    const MOSTRA: u32 = WM_APP + 1;
    const FICA: u32 = 1200;
    /// Layer of the system's notices (ZBID_SYSTEM_TOOLS); the preview is on 7 and common programs on 1.
    const CAMADA: u32 = 16;

    pub fn cuidar() {
        unsafe {
            let Ok(eu) = GetModuleHandleW(None) else { return };
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: eu.into(), lpszClassName: w!("FAH-volume"), ..Default::default() });
            let mut m = MSG::default();
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
            FIO.store(GetCurrentThreadId(), Relaxed);
            let mut h = HWND::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                if m.message == MOSTRA && m.hwnd.is_invalid() {
                    let i = *Box::from_raw(m.lParam.0 as *mut RECT);
                    if !IsWindow(Some(h)).as_bool() { h = match criar() { Ok(h) => h, Err(e) => { log(format!("barra: aviso do volume: {e}")); continue } } }
                    mostra(h, i);
                    continue
                }
                DispatchMessageW(&m);
            }
        }
    }
    pub fn camada(h: HWND) -> u32 {
        unsafe {
            let Some(f) = GetModuleHandleW(w!("user32.dll")).ok().and_then(|m| GetProcAddress(m, s!("GetWindowBand"))) else { return 0 };
            let f: unsafe extern "system" fn(HWND, *mut u32) -> BOOL = std::mem::transmute(f);
            let mut b = 0; if f(h, &mut b).as_bool() { b } else { 0 }
        }
    }
    /// Kept off the screen by Windows; what it owns is too.
    pub fn oculta(h: HWND) -> bool { let mut v = 0u32; unsafe { let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut u32 as _, 4); } v != 0 }
    fn dono() -> Option<HWND> {
        let pid = da_barra_pid();
        for c in [w!("ForegroundStaging"), w!("XamlExplorerHostIslandWindow"), w!("ThumbnailDeviceHelperWnd")] {
            let mut h = HWND::default();
            while let Ok(n) = unsafe { FindWindowExW(None, Some(h), c, None) } {
                h = n;
                let mut p = 0; unsafe { GetWindowThreadProcessId(h, Some(&mut p)); }
                if p == pid && camada(h) == CAMADA && !oculta(h) { return Some(h) }
            }
        }
        None
    }
    fn criar() -> windows::core::Result<HWND> {
        unsafe {
            let eu = GetModuleHandleW(None)?;
            let nova = |d| CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("FAH-volume"), w!("FAH volume"), WS_POPUP, 0, 0, 1, 1, d, None, Some(eu.into()), None);
            let d = dono();
            let mut h = nova(d).or_else(|_| nova(None))?;
            // owned but not in front, or hidden: nothing to gain from it
            if d.is_some() && (camada(h) != CAMADA || oculta(h)) { let _ = DestroyWindow(h); h = nova(None)? }
            Ok(h)
        }
    }
    /// From any thread. The rectangle of the icon goes along with the message.
    pub fn mostrar(onde: RECT, v: i32) {
        VOLUME.store(v, Relaxed);
        let t = FIO.load(Relaxed);
        if t == 0 { return }
        let r = Box::into_raw(Box::new(onde));
        unsafe { if PostThreadMessageW(t, MOSTRA, WPARAM(0), LPARAM(r as isize)).is_err() { drop(Box::from_raw(r)) } }
    }
    pub fn lugar(i: RECT, tela: RECT, w: i32, h: i32, vao: i32) -> (i32, i32) {
        let x = ((i.left + i.right - w) / 2).clamp(tela.left + vao, (tela.right - w - vao).max(tela.left + vao));
        (x, if i.top - vao - h >= tela.top { i.top - vao - h } else { i.bottom + vao })
    }
    /// Icon, screen, size and gap of the label now on the screen.
    static AGORA: Mutex<(RECT, RECT, [i32; 3])> = Mutex::new((RECT { left: 0, top: 0, right: 0, bottom: 0 }, RECT { left: 0, top: 0, right: 0, bottom: 0 }, [0; 3]));
    /// The icon with the window preview (or tip) the taskbar opened next to it, so that the label goes past both.
    /// `tem(y)` = something of the taskbar's is there, in the column of the icon.
    pub fn com_previa(i: RECT, tela: RECT, h: i32, vao: i32, tem: impl Fn(i32) -> bool) -> RECT {
        let (cima, passo) = (i.top - tela.top >= tela.bottom - i.bottom, (vao / 2).max(2));
        let (mut r, mut y, mut nada) = (i, if cima { i.top - 1 } else { i.bottom }, 0);
        while nada <= 4 * vao && if cima { y - vao - h >= tela.top } else { y + vao + h <= tela.bottom } {
            if tem(y) { nada = 0; if cima { r.top = y } else { r.bottom = y } } else { nada += passo }
            y += if cima { -passo } else { passo };
        }
        // as far as the screen goes: not a preview
        if if cima { y - vao - h < tela.top } else { y + vao + h > tela.bottom } { i } else { r }
    }
    /// The preview is in a window as big as the screen, over all the others and out of the lists: only a point tells where it is.
    fn da_barra(x: i32, y: i32, pid: u32) -> bool {
        unsafe {
            let h = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
            let mut p = 0; GetWindowThreadProcessId(h, Some(&mut p));
            p == pid && GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
        }
    }
    fn da_barra_pid() -> u32 { let mut p = 0; unsafe { if let Ok(b) = FindWindowW(CLASSES[0], None) { GetWindowThreadProcessId(b, Some(&mut p)); } } p }
    /// In front of the preview, right over the icon. Without the system's layer it goes past the preview, which opens (and grows) while the label is already there.
    fn por(h: HWND) {
        let (i, tela, [w, a, vao]) = *AGORA.lock().unwrap();
        let i = if camada(h) == CAMADA { i } else { let pid = da_barra_pid(); com_previa(i, tela, a, vao, |y| da_barra((i.left + i.right) / 2, y, pid)) };
        let (x, y) = lugar(i, tela, w, a, vao);
        unsafe { let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, w, a, SWP_NOACTIVATE | SWP_SHOWWINDOW); }
    }
    fn mostra(h: HWND, i: RECT) {
        unsafe {
            let mon = MonitorFromRect(&i, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let z = dx as i32;
            let (w, a) = (172 * z / 96, 36 * z / 96);
            *AGORA.lock().unwrap() = (i, mi.rcMonitor, [w, a, 8 * z / 96]);
            pintar(h, w, a, z as f32 / 96., VOLUME.load(Relaxed));
            por(h);
            SetTimer(Some(h), 1, FICA, None);
            SetTimer(Some(h), 2, 40, None);
        }
    }
    /// Coverage (0 to 1) of a text. Drawn 4 times bigger and brought down: small letters keep their shape.
    fn letras(w: i32, a: i32, onde: RECT, fonte: PCWSTR, alto: i32, peso: i32, t: &str, lado: DRAW_TEXT_FORMAT) -> Vec<f32> {
        const G: i32 = 4;
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w * G, biHeight: -a * G, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let Ok(bm) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { let _ = DeleteDC(dc); return vec![0.; (w * a) as usize] };
            let era = SelectObject(dc, bm.into());
            let f = CreateFontW(-alto * G, 0, 0, 0, peso, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, fonte);
            let ef = SelectObject(dc, f.into());
            SetBkMode(dc, TRANSPARENT); SetTextColor(dc, COLORREF(0xFFFFFF));
            let mut r = RECT { left: onde.left * G, top: onde.top * G, right: onde.right * G, bottom: onde.bottom * G };
            DrawTextW(dc, &mut t.encode_utf16().collect::<Vec<_>>(), &mut r, lado | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP);
            let _ = GdiFlush();
            let g = std::slice::from_raw_parts(bits as *const [u8; 4], (w * a * G * G) as usize);
            let v = (0..w * a).map(|i| (0..G * G).map(|k| g[((i / w * G + k / G) * w * G + i % w * G + k % G) as usize][1] as f32).sum::<f32>() / (255 * G * G) as f32).collect();
            SelectObject(dc, ef); let _ = DeleteObject(f.into()); SelectObject(dc, era); let _ = DeleteObject(bm.into()); let _ = DeleteDC(dc);
            v
        }
    }
    /// The pill: speaker, bar and number, in the colors of the FAH (ui/tema.slint). Pixels in premultiplied BGRA, soft edges.
    pub fn desenho(w: i32, a: i32, z: f32, v: i32) -> Vec<[u8; 4]> {
        let px = |n: f32| (n * z).round() as i32;
        let (wf, af) = (w as f32, a as f32);
        let onda = if v == 0 { "\u{E74F}" } else if v < 34 { "\u{E993}" } else if v < 67 { "\u{E994}" } else { "\u{E995}" };
        // Windows 11 has the first; 10, the second, with the same signs
        let fonte = if tem_fonte("Segoe Fluent Icons") { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") };
        let som = letras(w, a, RECT { left: px(13.), top: 0, right: px(31.), bottom: a }, fonte, px(16.), 400, onda, DT_CENTER);
        let num = letras(w, a, RECT { left: w - px(46.), top: 0, right: w - px(15.), bottom: a }, w!("Segoe UI"), px(14.), 600, &v.to_string(), DT_RIGHT);
        // distance to a bar with round ends, turned into coverage
        let barra = |x: f32, y: f32, x0: f32, x1: f32, yc: f32, r: f32| { let dx = x - x.clamp(x0 + r, (x1 - r).max(x0 + r)); (r - (dx * dx + (y - yc) * (y - yc)).sqrt() + 0.5).clamp(0., 1.) };
        let (b0, b1, r) = (40. * z, wf - 48. * z, 2. * z);
        let cheio = b0 + (b1 - b0) * v as f32 / 100.;
        let (fundo, branco, laranja) = ([0x1d as f32, 0x1d as f32, 0x20 as f32], [245., 245., 247.], [255., 159., 10.]);
        (0..w * a).map(|i| {
            let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            let fora = barra(x, y, 0., wf, af / 2., af / 2.);
            let borda = fora - barra(x, y, z, wf - z, af / 2., af / 2. - z);
            let mut c = fundo;
            let mut por = |cor: [f32; 3], q: f32| for k in 0..3 { c[k] += (cor[k] - c[k]) * q };
            por(branco, borda.max(0.) * 0.16);
            por(branco, barra(x, y, b0, b1, af / 2., r) * 0.2);
            if v > 0 { por(laranja, barra(x, y, b0, cheio.max(b0 + 2. * r), af / 2., r)) }
            por(branco, som[i as usize]); por(branco, num[i as usize]);
            [c[2] * fora, c[1] * fora, c[0] * fora, 255. * fora].map(|n| n.round() as u8)
        }).collect()
    }
    fn tem_fonte(n: &str) -> bool {
        unsafe extern "system" fn achou(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, l: LPARAM) -> i32 { unsafe { *(l.0 as *mut bool) = true } 0 }
        let mut l = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
        for (d, s) in l.lfFaceName.iter_mut().zip(n.encode_utf16()) { *d = s }
        let mut tem = false;
        unsafe { let dc = CreateCompatibleDC(None); EnumFontFamiliesExW(dc, &l, Some(achou), LPARAM(&mut tem as *mut _ as isize), 0); let _ = DeleteDC(dc); }
        tem
    }
    fn pintar(h: HWND, w: i32, a: i32, z: f32, v: i32) {
        let p = desenho(w, a, z, v);
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -a, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            if let Ok(bm) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                std::ptr::copy_nonoverlapping(p.as_ptr(), bits as *mut [u8; 4], p.len());
                let era = SelectObject(dc, bm.into());
                let b = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
                if let Err(e) = UpdateLayeredWindow(h, None, None, Some(&SIZE { cx: w, cy: a }), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&b), ULW_ALPHA) { log(format!("barra: desenho do volume: {e}")) }
                SelectObject(dc, era); let _ = DeleteObject(bm.into());
            }
            let _ = DeleteDC(dc);
        }
    }
    unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match m {
                WM_TIMER if wp.0 == 2 => { por(h); LRESULT(0) }
                WM_TIMER => { let _ = KillTimer(Some(h), 1); let _ = KillTimer(Some(h), 2); let _ = DestroyWindow(h); LRESULT(0) }
                _ => DefWindowProcW(h, m, wp, lp),
            }
        }
    }
}
fn janelas_abertas() -> Vec<Jan> {
    unsafe extern "system" fn cada(h: HWND, l: LPARAM) -> BOOL { unsafe { if IsWindowVisible(h).as_bool() { (*(l.0 as *mut Vec<HWND>)).push(h) } } true.into() }
    let (mut v, mut r, p): (Vec<HWND>, Vec<Jan>, _) = (vec![], vec![], processos());
    unsafe {
        let _ = EnumWindows(Some(cada), LPARAM(&mut v as *mut _ as isize));
        for h in v {
            // kept by Windows: asks nothing to the program, which may be stuck
            let mut t = [0u16; 300]; let n = InternalGetWindowText(h, &mut t) as usize;
            if n == 0 || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 { continue }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let Some(x) = Path::new(&arquivo_de(pid)).file_stem().map(|x| x.to_string_lossy().to_lowercase()) else { continue };
            let da_janela = SHGetPropertyStoreForWindow::<IPropertyStore>(h).and_then(|s| s.GetValue(&PKEY_AppUserModel_ID)).map(|v| v.to_string()).unwrap_or_default();
            let mut b = [0u16; 260]; let mut n2 = 260;
            let do_pacote = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok().and_then(|p| { let e = GetApplicationUserModelId(p, &mut n2, Some(PWSTR(b.as_mut_ptr()))); let _ = CloseHandle(p); e.is_ok().then(|| String::from_utf16_lossy(&b[..(n2 as usize).saturating_sub(1)])) });
            let ids: Vec<String> = [Some(da_janela), do_pacote].into_iter().flatten().filter(|i| !i.is_empty()).map(|i| i.to_lowercase()).collect();
            r.push(Jan { solta: ids.is_empty(), ids, x, raiz: raiz(&p, pid), titulo: String::from_utf16_lossy(&t[..n]) });
        }
    }
    r
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn programa_do_icone() {
        let ok = HashMap::from([(1, "brave"), (2, "brave ~youtubemusic"), (3, "discord"), (4, "steam"), (5, "jogo"), (6, "brave")].map(|(r, x)| (r, x.to_string())));
        let j = |ids: &[&str], x: &str, raiz, titulo: &str| Jan { ids: ids.iter().map(|i| i.to_string()).collect(), solta: ids.is_empty(), x: x.into(), raiz, titulo: titulo.into() };
        let js = [j(&["brave"], "brave", 1, "Discord | #geral - Brave"), j(&["brave.music"], "brave", 2, "YouTube Music"), j(&["valve.steam"], "steamwebhelper", 9, "Steam"), j(&["valve.steam"], "steamwebhelper", 9, "Amigos"),
            j(&[], "notepad", 20, "a.txt - Bloco de notas"), j(&[], "jogo", 5, "Jogo"), j(&["edge"], "edge", 30, "Página"), j(&["ff"], "brave", 1, "Um - Brave"), j(&["ff"], "brave", 6, "Dois - Brave")];
        let ve = |id: &str, b: &str| do_mixer(id, b, &ok, &js).map(|a| (a.x, a.raizes));
        let e = |x: &str, r: &[u32]| Some((x.to_string(), r.to_vec()));
        assert_eq!(ve("Brave", "Brave - 1 janela em execução fixado"), e("brave", &[1]));
        assert_eq!(ve("Brave.Music", "YouTube Music - 1 janela em execução"), e("brave ~youtubemusic", &[2]));
        assert_eq!(ve("ff", "Brave - 2 janelas em execução"), e("brave", &[1, 6]));
        assert_eq!(ve("ff", "Dois - Brave - 1 janela em execução"), e("brave", &[6]));
        assert_eq!(ve("Valve.Steam", "Steam - 2 janelas em execução"), e("steam", &[4]));          // sound in another process, without a window
        assert_eq!(ve("com.squirrel.Discord.Discord", "Discord fixado"), e("discord", &[3]));            // in the tray
        assert_eq!(ve(r"C:\\Jogos\\Jogo.exe", "Jogo - 1 janela em execução"), e("jogo", &[5]));
        for id in [r"C:\\x\\Notepad.exe", "edge", "nada", r"C:\\x\\Brave.exe"] { assert_eq!(ve(id, ""), None, "{id}") }
    }
    /// By hand: FAH_RODA=<program playing now, like powershell>. The wheel over a real icon, as if it were that program's, without moving the mouse.
    #[test] fn roda_de_verdade() {
        let Ok(x) = std::env::var("FAH_RODA") else { return };
        unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
        iniciar();
        if let Ok(s) = std::env::var("FAH_ESPERA") {
            // only the label, for the icon under the mouse: to see it next to the preview
            let (v, t) = (montar().unwrap(), std::time::Instant::now());
            while t.elapsed().as_secs() < s.parse().unwrap() {
                let mut p = POINT::default(); let _ = unsafe { GetCursorPos(&mut p) };
                if let Some((r, _)) = v.iter().find(|(r, _)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom) { aviso::mostrar(*r, 50) }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            return
        }
        let v = montar().unwrap();
        println!("{v:?}");
        let r = v[0].0;
        *ALVOS.lock().unwrap() = vec![(r, Some(Alvo { x: x.clone(), ..Default::default() }))];
        LIDO.store(agora() + 60_000, Relaxed);
        let vol = || { let x = x.clone(); MESA.perguntar(move |m| m.roda(&x, &[], 0)).flatten().unwrap().1 };
        let passo = |d: i32| { let i = MSLLHOOKSTRUCT { pt: POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }, mouseData: (d << 16) as u32, ..Default::default() }; let t = std::time::Instant::now(); let r = unsafe { gancho(0, WPARAM(WM_MOUSEWHEEL as usize), LPARAM(&i as *const _ as isize)) }; (r.0, t.elapsed()) };
        let antes = vol();
        let a = passo(-120); let v1 = vol();
        for _ in 0..4 { passo(-30); } let v2 = vol();
        std::thread::sleep(std::time::Duration::from_millis(500));
        if let Ok(f) = std::env::var("FAH_FOTO") && let Ok(mut c) = std::process::Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &f, &(r.left - 200).to_string(), &(r.top - 90).to_string()]).spawn() {
            while let Ok(None) = c.try_wait() { aviso::mostrar(r, v2); std::thread::sleep(std::time::Duration::from_millis(200)) }
        }
        for _ in 0..2 { passo(120); }
        println!("antes {antes} {a:?} -> {v1} -> fino {v2} -> volta {}", vol());
        assert_eq!((a.0, v1, v2, vol()), (1, antes - 2, antes - 4, antes));
    }
    /// The label stays whole on the screen, on the side of the taskbar that is free.
    #[test] fn lugar_do_aviso() {
        let tela = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let em = |l, t, r, b| aviso::lugar(RECT { left: l, top: t, right: r, bottom: b }, tela, 200, 40, 8);
        assert_eq!(em(900, 1032, 944, 1080), (822, 984));                    // below: over the icon
        assert_eq!(em(0, 1032, 44, 1080), (8, 984));                         // corner
        assert_eq!(em(900, 0, 944, 48), (822, 56));                          // bar on top
        // preview open over the icon: the label goes above it; something as tall as the screen changes nothing
        let com = |i: RECT, de: i32, ate: i32| aviso::lugar(aviso::com_previa(i, tela, 40, 8, |y| y >= de && y < ate), tela, 200, 40, 8);
        let i = RECT { left: 900, top: 1032, right: 944, bottom: 1080 };
        assert!((com(i, 860, 1020).1 - 812).abs() <= 4);
        assert_eq!(com(i, 0, 0), (822, 984));
        assert_eq!(com(i, 0, 1080), (822, 984));
        assert_eq!(com(i, 600, 900), (822, 984));                            // far from the bar: another thing
        assert!((com(RECT { top: 0, bottom: 48, ..i }, 60, 260).1 - 268).abs() <= 4);
    }
    /// The bar follows the volume, the corners are empty and everything is drawn. FAH_DESENHO=<folder>: also writes the pixels there.
    #[test] fn desenho_do_volume() {
        for z in [1., 1.5] {
            let (w, a) = ((172. * z) as i32, (36. * z) as i32);
            let cheios = |v| { let p = aviso::desenho(w, a, z, v); assert!(p[0][3] == 0 && p.iter().all(|p| p[..3].iter().all(|c| *c <= p[3]))); p[(a / 2 * w) as usize..((a / 2 + 1) * w) as usize].iter().filter(|p| p[2] > 200 && p[0] < 60).count() as f32 / z };
            let c = [0, 2, 50, 100].map(cheios);
            assert!(c[0] == 0. && c[1] > 0. && (c[2] - 42.).abs() < 3. && (c[3] - 84.).abs() < 3., "{c:?}");
            if let Ok(d) = std::env::var("FAH_DESENHO") { for v in [0, 8, 54, 100] { std::fs::write(format!("{d}/volume-{w}x{a}-{v}.bgra"), aviso::desenho(w, a, z, v).concat()).unwrap() } }
        }
    }
    /// By hand: FAH_NAFRENTE=<picture script>. The label alone over a real icon, on the system's layer, gone by itself and back again.
    #[test] fn aviso_na_frente() {
        let Ok(f) = std::env::var("FAH_NAFRENTE") else { return };
        unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
        std::thread::spawn(aviso::cuidar);
        let r = montar().unwrap()[0].0;
        let espera = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
        let acha = || unsafe { FindWindowW(w!("FAH-volume"), w!("FAH volume")).ok() };
        for _ in 0..2 {
            aviso::mostrar(r, 50); espera(300);
            let h = acha().unwrap(); println!("camada {} oculta {}", aviso::camada(h), aviso::oculta(h)); assert_eq!((aviso::camada(h), aviso::oculta(h)), (16, false));
            if let Ok(mut c) = std::process::Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &f, &(r.left - 200).to_string(), &(r.top - 90).to_string()]).spawn() {
                while let Ok(None) = c.try_wait() { aviso::mostrar(r, 50); espera(200) }
            }
            espera(1500); assert!(unsafe { !IsWindow(Some(h)).as_bool() });
        }
    }
    /// Read-only: the real taskbar has icons and each one gets an answer.
    #[test] fn le_a_barra_de_verdade() { let v = montar().unwrap(); for (_, x) in &v { println!("icone: {x:?}") } assert!(v.iter().any(|(r, _)| r.right > r.left), "{} icones", v.len()) }
}
