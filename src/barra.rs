//! Wheel over the icon of a program on the taskbar: its volume, the same as the wheel in the Mixer, with a small label over the icon.
//! The wheel never goes on to the taskbar there: with another program that does the same (Windhawk) the volume would move twice.
//! Mouse hook on its own thread; the icons are read by UI Automation when the mouse is over the taskbar, at most once a second.
use fah::{base::{estado, log, sim}, motor::{encerrando, mesa::{MESA, arquivo_de}}, util::agora};
use std::{collections::{HashMap, HashSet}, path::Path, sync::{Mutex, atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering::Relaxed}}};
use windows::{Win32::{Foundation::*, Graphics::Gdi::*, Storage::{EnhancedStorage::PKEY_AppUserModel_ID, Packaging::Appx::GetApplicationUserModelId}, System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::*, Variant::VARIANT},
    UI::{Accessibility::*, HiDpi::*, Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow}, WindowsAndMessaging::*}}, core::{BOOL, BSTR, PCWSTR, PWSTR, w}};

/// Icons on the taskbar and the program with sound of each one (None = no sound now).
static ALVOS: Mutex<Vec<(RECT, Option<String>)>> = Mutex::new(vec![]);
static LIDO: AtomicU64 = AtomicU64::new(0);
static LENDO: AtomicBool = AtomicBool::new(false);
/// Part of a wheel step still to come (touchpads and fine wheels send less than 120 at a time).
static RESTO: AtomicI32 = AtomicI32::new(0);
/// Settings > "Volume na barra".
static LIGADA: AtomicBool = AtomicBool::new(true);
pub fn ligar() { LIGADA.store(sim(&estado("cfg")["rodaBarra"], true), Relaxed) }
const CLASSES: [PCWSTR; 2] = [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")];

pub fn iniciar() {
    ligar();
    std::thread::spawn(|| unsafe {
        if let Err(e) = aviso::criar() { log(format!("barra: aviso do volume: {e}")) }
        if let Err(e) = SetWindowsHookExW(WH_MOUSE_LL, Some(gancho), None, 0) { return log(format!("barra: gancho falhou: {e}")) }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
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
                if let Some((r, x)) = alvo && !encerrando() && na_barra(p) {
                    if velho { ler() }
                    if let Some(x) = x { rodar(r, x, (i.mouseData >> 16) as i16 as i32) }
                    return LRESULT(1)
                }
            }
        }
        CallNextHookEx(None, c, wp, lp)
    }
}
/// 2% a step, like in the Mixer. The work is the mixer thread's: a slow hook would hold the mouse.
fn rodar(onde: RECT, x: String, d: i32) {
    let r = RESTO.load(Relaxed);
    let t = if r.signum() * d.signum() < 0 { d } else { r + d };
    RESTO.store(t % 120, Relaxed);
    if t / 120 != 0 { MESA.fazer(move |m| if let Some((n, v)) = m.roda(&x, t / 120 * 2) { aviso::mostrar(onde, n, v) }) }
}
fn ler() {
    LIDO.store(agora(), Relaxed);
    if LENDO.swap(true, Relaxed) { return }
    std::thread::spawn(|| {
        match montar() { Ok(v) => *ALVOS.lock().unwrap() = v, Err(e) => log(format!("barra: {e}")) }
        LIDO.store(agora(), Relaxed); LENDO.store(false, Relaxed);
    });
}
fn montar() -> windows::core::Result<Vec<(RECT, Option<String>)>> {
    let ok = MESA.perguntar(|m| m.mostrados()).unwrap_or_default();
    let mut r = vec![];
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let cond = ui.CreatePropertyCondition(UIA_ClassNamePropertyId, &VARIANT::from(BSTR::from("Taskbar.TaskListButtonAutomationPeer")))?;
        let mut janelas = None;
        for c in CLASSES {
            let mut h = HWND::default();
            while let Ok(n) = FindWindowExW(None, Some(h), c, None) {
                h = n;
                let l = ui.ElementFromHandle(h)?.FindAll(TreeScope_Descendants, &cond)?;
                for i in 0..l.Length()? {
                    let b = l.GetElement(i)?;
                    let id = b.CurrentAutomationId()?.to_string();
                    let Some(id) = id.strip_prefix("Appid: ") else { continue };
                    r.push((b.CurrentBoundingRectangle()?, do_mixer(id, &ok, &mut janelas)));
                }
            }
        }
    }
    Ok(r)
}
/// Taskbar id -> program: path of the exe; id set on a window or of a packaged app; last, a part of the id equal to the exe name ("com.squirrel.Discord.Discord").
fn do_mixer(id: &str, ok: &HashSet<String>, janelas: &mut Option<HashMap<String, HashSet<String>>>) -> Option<String> {
    if ok.is_empty() { return None }
    let id = id.to_lowercase();
    if id.ends_with(".exe") { return Path::new(&id).file_stem().and_then(|x| ok.get(&*x.to_string_lossy())).cloned() }
    janelas.get_or_insert_with(ids).get(&id).and_then(|x| x.intersection(ok).next()).cloned().or_else(|| id.split(['.', '\\', '_', '-', ' ', '!']).find_map(|p| ok.get(p)).cloned())
}
/// Small label with the name and the volume, over the icon; it takes no focus and no clicks, and leaves by itself.
mod aviso {
    use super::*;
    static JANELA: AtomicIsize = AtomicIsize::new(0);
    static TEXTO: Mutex<(String, i32)> = Mutex::new((String::new(), 0));
    const MOSTRA: u32 = WM_APP + 1;
    const FICA: u32 = 1200;

    pub fn criar() -> windows::core::Result<()> {
        unsafe {
            let c = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(None)?.into(), lpszClassName: w!("FAH-volume"), ..Default::default() };
            RegisterClassW(&c);
            let h = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, c.lpszClassName, w!("FAH volume"), WS_POPUP, 0, 0, 1, 1, None, None, Some(c.hInstance), None)?;
            SetLayeredWindowAttributes(h, COLORREF(0), 245, LWA_ALPHA)?;
            JANELA.store(h.0 as isize, Relaxed);
        }
        Ok(())
    }
    /// From any thread. The rectangle of the icon goes along with the message.
    pub fn mostrar(onde: RECT, nome: String, v: i32) {
        *TEXTO.lock().unwrap() = (nome, v);
        let h = JANELA.load(Relaxed);
        if h == 0 { return }
        let r = Box::into_raw(Box::new(onde));
        unsafe { if PostMessageW(Some(HWND(h as _)), MOSTRA, WPARAM(0), LPARAM(r as isize)).is_err() { drop(Box::from_raw(r)) } }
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
    /// Over everything, past the preview: it opens (and grows) while the label is already there.
    fn por(h: HWND) {
        let (i, tela, [w, a, vao]) = *AGORA.lock().unwrap();
        let mut pid = 0;
        unsafe { if let Ok(b) = FindWindowW(CLASSES[0], None) { GetWindowThreadProcessId(b, Some(&mut pid)); } }
        let (x, y) = lugar(com_previa(i, tela, a, vao, |y| da_barra((i.left + i.right) / 2, y, pid)), tela, w, a, vao);
        unsafe { let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, w, a, SWP_NOACTIVATE | SWP_SHOWWINDOW); }
    }
    fn fonte(z: i32) -> HFONT { unsafe { CreateFontW(-14 * z / 96, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI")) } }
    fn frase() -> (Vec<u16>, i32) { let t = TEXTO.lock().unwrap(); let n: String = t.0.chars().take(40).collect(); (format!("{n}  {}%", t.1).encode_utf16().collect(), t.1) }
    static ZOOM: AtomicI32 = AtomicI32::new(96);
    unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match m {
                MOSTRA => {
                    let i = *Box::from_raw(lp.0 as *mut RECT);
                    let mon = MonitorFromRect(&i, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                    let _ = GetMonitorInfoW(mon, &mut mi);
                    let (mut dx, mut dy) = (96u32, 96u32);
                    let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
                    let z = dx as i32; ZOOM.store(z, Relaxed);
                    let (mut t, _) = frase();
                    let mut r = RECT::default();
                    let dc = GetDC(Some(h)); let f = fonte(z); let era = SelectObject(dc, f.into());
                    DrawTextW(dc, &mut t, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                    SelectObject(dc, era); let _ = DeleteObject(f.into()); ReleaseDC(Some(h), dc);
                    let (w, a) = ((r.right + 28 * z / 96).max(130 * z / 96), 44 * z / 96);
                    *AGORA.lock().unwrap() = (i, mi.rcMonitor, [w, a, 8 * z / 96]);
                    SetWindowRgn(h, Some(CreateRoundRectRgn(0, 0, w + 1, a + 1, 16 * z / 96, 16 * z / 96)), false);
                    por(h);
                    let _ = InvalidateRect(Some(h), None, false);
                    SetTimer(Some(h), 1, FICA, None);
                    SetTimer(Some(h), 2, 40, None);
                    LRESULT(0)
                }
                WM_TIMER if wp.0 == 2 => { por(h); LRESULT(0) }
                WM_TIMER => { let _ = KillTimer(Some(h), 1); let _ = KillTimer(Some(h), 2); let _ = ShowWindow(h, SW_HIDE); LRESULT(0) }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(h, &mut ps);
                    let mut r = RECT::default(); let _ = GetClientRect(h, &mut r);
                    let z = ZOOM.load(Relaxed); let px = |v: i32| v * z / 96;
                    // drawn apart, then all at once: no flicker while the wheel turns
                    let (md, bm) = (CreateCompatibleDC(Some(dc)), CreateCompatibleBitmap(dc, r.right, r.bottom));
                    let era = SelectObject(md, bm.into());
                    let cor = |r: RECT, c: u32| { let b = CreateSolidBrush(COLORREF(c)); FillRect(md, &r, b); let _ = DeleteObject(b.into()); };
                    cor(r, 0x1E1C1C);
                    let (mut t, v) = frase();
                    let f = fonte(z); let ef = SelectObject(md, f.into());
                    SetBkMode(md, TRANSPARENT); SetTextColor(md, COLORREF(0xFFFFFF));
                    let mut rt = RECT { bottom: r.bottom - px(9), top: px(1), ..r };
                    DrawTextW(md, &mut t, &mut rt, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                    let b = RECT { left: px(14), right: r.right - px(14), top: r.bottom - px(11), bottom: r.bottom - px(7) };
                    cor(b, 0x4A4848);
                    cor(RECT { right: b.left + (b.right - b.left) * v / 100, ..b }, 0x58D130);
                    let _ = BitBlt(dc, 0, 0, r.right, r.bottom, Some(md), 0, 0, SRCCOPY);
                    SelectObject(md, ef); let _ = DeleteObject(f.into()); SelectObject(md, era); let _ = DeleteObject(bm.into()); let _ = DeleteDC(md);
                    let _ = EndPaint(h, &ps);
                    LRESULT(0)
                }
                _ => DefWindowProcW(h, m, wp, lp),
            }
        }
    }
}
fn ids() -> HashMap<String, HashSet<String>> {
    unsafe extern "system" fn cada(h: HWND, l: LPARAM) -> BOOL { unsafe { if IsWindowVisible(h).as_bool() { (*(l.0 as *mut Vec<HWND>)).push(h) } } true.into() }
    let mut v: Vec<HWND> = vec![];
    let mut r: HashMap<String, HashSet<String>> = HashMap::new();
    unsafe {
        let _ = EnumWindows(Some(cada), LPARAM(&mut v as *mut _ as isize));
        for h in v {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let Some(x) = Path::new(&arquivo_de(pid)).file_stem().map(|x| x.to_string_lossy().to_lowercase()) else { continue };
            let da_janela = SHGetPropertyStoreForWindow::<IPropertyStore>(h).and_then(|s| s.GetValue(&PKEY_AppUserModel_ID)).map(|v| v.to_string()).unwrap_or_default();
            let mut b = [0u16; 260]; let mut n = 260;
            let do_pacote = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok().and_then(|p| { let e = GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr()))); let _ = CloseHandle(p); e.is_ok().then(|| String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1)])) });
            for id in [Some(da_janela), do_pacote].into_iter().flatten().filter(|i| !i.is_empty()) { r.entry(id.to_lowercase()).or_default().insert(x.clone()); }
        }
    }
    r
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn programa_do_icone() {
        let ok: HashSet<String> = ["chrome", "discord"].map(String::from).into();
        let mut j = Some(HashMap::from([("chrome.perfil 1".to_string(), HashSet::from(["chrome".to_string()])), ("outro".into(), HashSet::from(["steam".into()]))]));
        for (id, r) in [(r"C:\Program Files\Google\Chrome.exe", Some("chrome")), (r"C:\x\notepad.exe", None), ("com.squirrel.Discord.Discord", Some("discord")), ("Chrome.Perfil 1", Some("chrome")), ("Outro", None)] { assert_eq!(do_mixer(id, &ok, &mut j).as_deref(), r, "{id}") }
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
                if let Some((r, _)) = v.iter().find(|(r, _)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom) { aviso::mostrar(*r, "Teste".into(), 50) }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            return
        }
        let v = montar().unwrap();
        println!("{v:?}");
        let r = v[0].0;
        *ALVOS.lock().unwrap() = vec![(r, Some(x.clone()))];
        LIDO.store(agora() + 60_000, Relaxed);
        let vol = || { let x = x.clone(); MESA.perguntar(move |m| m.roda(&x, 0)).flatten().unwrap().1 };
        let passo = |d: i32| { let i = MSLLHOOKSTRUCT { pt: POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }, mouseData: (d << 16) as u32, ..Default::default() }; let t = std::time::Instant::now(); let r = unsafe { gancho(0, WPARAM(WM_MOUSEWHEEL as usize), LPARAM(&i as *const _ as isize)) }; (r.0, t.elapsed()) };
        let antes = vol();
        let a = passo(-120); let v1 = vol();
        for _ in 0..4 { passo(-30); } let v2 = vol();
        std::thread::sleep(std::time::Duration::from_millis(500));
        if let Ok(f) = std::env::var("FAH_FOTO") && let Ok(mut c) = std::process::Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &f, &(r.left - 200).to_string(), &(r.top - 90).to_string()]).spawn() {
            while let Ok(None) = c.try_wait() { aviso::mostrar(r, "Teste do FAH".into(), v2); std::thread::sleep(std::time::Duration::from_millis(200)) }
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
    /// Read-only: the real taskbar has icons and each one gets an answer.
    #[test] fn le_a_barra_de_verdade() { let v = montar().unwrap(); assert!(v.iter().any(|(r, _)| r.right > r.left), "{} icones", v.len()) }
}
