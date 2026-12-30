//! Wheel over the taskbar: the volume change itself is another program's (Windhawk "Taskbar Volume Control Per-App"); FAH only gates it.
//! Over the icon of a program the Mixer does not show the wheel is swallowed; over one it shows it passes untouched.
//! Mouse hook on its own thread; the icons are read by UI Automation when the mouse is over the taskbar, at most once a second.
use fah::{base::log, motor::mesa::{MESA, arquivo_de}, util::agora};
use std::{collections::{HashMap, HashSet}, path::Path, sync::{Mutex, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}}};
use windows::{Win32::{Foundation::*, Storage::{EnhancedStorage::PKEY_AppUserModel_ID, Packaging::Appx::GetApplicationUserModelId}, System::{Com::*, Threading::*, Variant::VARIANT},
    UI::{Accessibility::*, Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow}, WindowsAndMessaging::*}}, core::{BOOL, BSTR, PCWSTR, PWSTR, w}};

/// Icons on the taskbar; true = the Mixer shows this program.
static ALVOS: Mutex<Vec<(RECT, bool)>> = Mutex::new(vec![]);
static LIDO: AtomicU64 = AtomicU64::new(0);
static LENDO: AtomicBool = AtomicBool::new(false);
const CLASSES: [PCWSTR; 2] = [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")];

pub fn iniciar() {
    std::thread::spawn(|| unsafe {
        if let Err(e) = SetWindowsHookExW(WH_MOUSE_LL, Some(gancho), None, 0) { return log(format!("barra: gancho falhou: {e}")) }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {}
    });
}
fn na_barra(p: POINT) -> bool {
    unsafe { let mut b = [0u16; 64]; let n = GetClassNameW(GetAncestor(WindowFromPoint(p), GA_ROOT), &mut b) as usize; CLASSES.iter().any(|c| c.as_wide() == &b[..n]) }
}
unsafe extern "system" fn gancho(c: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if c >= 0 && matches!(wp.0 as u32, WM_MOUSEMOVE | WM_MOUSEWHEEL) {
            let p = (*(lp.0 as *const MSLLHOOKSTRUCT)).pt;
            let velho = agora().saturating_sub(LIDO.load(Relaxed)) > 1000;
            if wp.0 as u32 == WM_MOUSEMOVE { if velho && na_barra(p) { ler() } }
            else {
                let alvo = ALVOS.lock().unwrap().iter().find(|(r, _)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom).map(|a| a.1);
                if let Some(ok) = alvo && na_barra(p) { if velho { ler() } if !ok { return LRESULT(1) } }
            }
        }
        CallNextHookEx(None, c, wp, lp)
    }
}
fn ler() {
    LIDO.store(agora(), Relaxed);
    if LENDO.swap(true, Relaxed) { return }
    std::thread::spawn(|| {
        match montar() { Ok(v) => *ALVOS.lock().unwrap() = v, Err(e) => log(format!("barra: {e}")) }
        LIDO.store(agora(), Relaxed); LENDO.store(false, Relaxed);
    });
}
fn montar() -> windows::core::Result<Vec<(RECT, bool)>> {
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
fn do_mixer(id: &str, ok: &HashSet<String>, janelas: &mut Option<HashMap<String, HashSet<String>>>) -> bool {
    if ok.is_empty() { return false }
    let id = id.to_lowercase();
    if id.ends_with(".exe") { return Path::new(&id).file_stem().is_some_and(|x| ok.contains(&*x.to_string_lossy())) }
    janelas.get_or_insert_with(ids).get(&id).is_some_and(|x| !x.is_disjoint(ok)) || id.split(['.', '\\', '_', '-', ' ', '!']).any(|p| ok.contains(p))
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
        for (id, r) in [(r"C:\Program Files\Google\Chrome.exe", true), (r"C:\x\notepad.exe", false), ("com.squirrel.Discord.Discord", true), ("Chrome.Perfil 1", true), ("Outro", false)] { assert_eq!(do_mixer(id, &ok, &mut j), r, "{id}") }
    }
    /// Read-only: the real taskbar has icons and each one gets an answer.
    #[test] fn le_a_barra_de_verdade() { let v = montar().unwrap(); assert!(v.iter().any(|(r, _)| r.right > r.left), "{} icones", v.len()) }
}
