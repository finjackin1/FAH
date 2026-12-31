//! Windows around the window: tray icon, global hotkeys, one FAH at a time, start with Windows, programs that are open, file windows, icons.
use crate::app::{App, app};
use fah::{base::{self, estado, log, sim}, motor::{self, MIC, mesa}};
use std::{cell::RefCell, collections::HashSet, path::Path, sync::{Mutex, atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering::Relaxed}}, time::Duration};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Diagnostics::ToolHelp::*, LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi}, Input::KeyboardAndMouse::*, Shell::{Common::COMDLG_FILTERSPEC, *}, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, w},
};
use windows_registry::CURRENT_USER;

/// Runs on the window's thread.
pub fn na_tela(f: impl FnOnce(&App) + Send + 'static) { let _ = slint::invoke_from_event_loop(move || app(f)); }

static JANELA: AtomicIsize = AtomicIsize::new(0);
fn janela() -> HWND { HWND(JANELA.load(Relaxed) as _) }
const BANDEJA: u32 = WM_APP + 1;
static VOLTOU: AtomicU32 = AtomicU32::new(0);

fn icone_bandeja(cinza: bool) -> HICON {
    unsafe { let t = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem());
        LoadImageW(GetModuleHandleW(None).ok().map(Into::into), PCWSTR(if cinza { 2 } else { 1 } as _), IMAGE_ICON, t, t, LR_SHARED).map(|h| HICON(h.0)).unwrap_or_default() }
}
fn nota(cinza: bool, texto: &str) -> NOTIFYICONDATAW {
    let mut n = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: janela(), uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: BANDEJA, hIcon: icone_bandeja(cinza), ..Default::default() };
    for (d, c) in n.szTip.iter_mut().zip(texto.encode_utf16()) { *d = c }
    n
}
/// The icon is gray while the sound does not pass through FAH.
pub fn bandeja(por: bool) {
    let segue = sim(&estado("cfg")["iconeEstado"], true);
    let lig = motor::situacao().saida.is_some();
    let n = nota(segue && !lig, if !segue { "FAH" } else if lig { "FAH — som ligado" } else { "FAH — som desligado" });
    unsafe { let _ = Shell_NotifyIconW(if por { NIM_ADD } else { NIM_MODIFY }, &n); }
}
pub fn tirar_bandeja() { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &nota(false, "")); } }

unsafe extern "system" fn recebe(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            BANDEJA => match lp.0 as u32 & 0xffff {
                WM_LBUTTONUP => na_tela(|_| crate::janela::mostrar()),
                WM_RBUTTONUP => {
                    let Ok(menu) = CreatePopupMenu() else { return LRESULT(0) };
                    let _ = AppendMenuW(menu, MF_STRING, 1, w!("Abrir FAH")); let _ = AppendMenuW(menu, MF_STRING, 2, w!("Sair"));
                    let mut p = POINT::default(); let _ = GetCursorPos(&mut p); let _ = SetForegroundWindow(h);
                    let r = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, h, None);
                    let _ = DestroyMenu(menu);
                    match r.0 { 1 => na_tela(|_| crate::janela::mostrar()), 2 => na_tela(|_| crate::janela::sair("menu da bandeja")), _ => {} }
                }
                _ => {}
            },
            WM_HOTKEY => { let id = wp.0 as i32; na_tela(move |a| atalho(a, id)) }
            // the session really ends: Windows gets its own devices back now
            WM_ENDSESSION if wp.0 != 0 => motor::encerrar("Windows desligando"),
            WM_QUERYENDSESSION => return LRESULT(1),
            _ if m == VOLTOU.load(Relaxed) && m != 0 => bandeja(true),
            _ => return DefWindowProcW(h, m, wp, lp),
        }
        LRESULT(0)
    }
}

/// Tray, hotkeys, open programs. Called on the window's thread.
pub fn iniciar() {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        let c = WNDCLASSW { lpfnWndProc: Some(recebe), hInstance: inst, lpszClassName: w!("FAH-bandeja"), ..Default::default() };
        RegisterClassW(&c);
        // a normal hidden window (not message-only): only those get "session ending" and "taskbar created"
        match CreateWindowExW(WS_EX_TOOLWINDOW, w!("FAH-bandeja"), w!("FAH"), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst), None) { Ok(h) => JANELA.store(h.0 as isize, Relaxed), Err(e) => return log(format!("bandeja: {e}")) }
        VOLTOU.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
    }
    bandeja(true);
    atalhos(); atalhos_preset();
    std::thread::spawn(vigiar_programas);
}

// ---- one FAH at a time
/// Some = this is the first one (keep it alive). None = another is open: it was asked to show itself.
pub struct Unica(#[allow(dead_code)] HANDLE);
pub fn unica(quieto: bool) -> Option<Unica> {
    unsafe {
        let m = CreateMutexW(None, true, w!("FAH-instancia-unica")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !quieto { let _ = AllowSetForegroundWindow(ASFW_ANY); if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, w!("FAH-mostrar")) { let _ = SetEvent(e); } }
            return None;
        }
        if let Ok(e) = CreateEventW(None, false, false, w!("FAH-mostrar")) { let e = e.0 as isize; std::thread::spawn(move || loop { WaitForSingleObject(HANDLE(e as _), INFINITE); na_tela(|_| crate::janela::mostrar()) }); }
        Some(Unica(m))
    }
}
pub fn esperar(pid: u32) { unsafe { if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) { WaitForSingleObject(h, 30000); } } }

// ---- hotkeys
const IDS: [&str; 4] = ["ligar", "mic", "preset", "abrir"];
const PRESETS: i32 = 100;
#[derive(Default)]
struct Teclas { falha: Vec<String>, presets: Vec<(String, String)>, falha_preset: Vec<String> }
thread_local!(static TECLAS: RefCell<Teclas> = RefCell::default());
pub fn falhas() -> Vec<String> { TECLAS.with_borrow(|t| t.falha.clone()) }
pub fn falhas_preset() -> Vec<String> { TECLAS.with_borrow(|t| t.falha_preset.clone()) }

/// "Ctrl + Alt + F" -> modifiers and key. sozinha = a lone key is fine (the held one).
pub fn analisar(t: &str, sozinha: bool) -> Option<(u32, u32)> {
    let p: Vec<&str> = t.split(" + ").map(str::trim).filter(|x| !x.is_empty()).collect();
    let (k, ms) = p.split_last()?;
    let mods = ms.iter().try_fold(0, |a, m| Some(a | match m.to_lowercase().as_str() { "ctrl" => 2, "alt" => 1, "shift" => 4, "win" => 8, _ => return None }))?;
    if mods == 0 && !sozinha { return None }
    let b = k.as_bytes();
    let vk = match *k {
        _ if b.len() == 1 && b[0].is_ascii_alphanumeric() => b[0].to_ascii_uppercase().into(),
        "→" => 0x27, "←" => 0x25, "↑" => 0x26, "↓" => 0x28, "Espaço" => 0x20, "Enter" => 0x0D, "Tab" => 9, "Backspace" => 8, "Insert" => 0x2D, "Delete" => 0x2E, "Home" => 0x24, "End" => 0x23, "PageUp" => 0x21, "PageDown" => 0x22,
        _ => if let Some(n) = k.strip_prefix("Num ").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n < 10) { 0x60 + n } else { 0x6F + k.strip_prefix(['F', 'f'])?.parse::<u32>().ok().filter(|n| (1..=24).contains(n))? },
    };
    Some((mods, vk))
}
fn registrar(id: i32, t: &str) -> bool { analisar(t, false).is_some_and(|(m, k)| unsafe { RegisterHotKey(Some(janela()), id, HOT_KEY_MODIFIERS(m) | MOD_NOREPEAT, k).is_ok() }) }
/// Keys of the Ajustes screen; run again after each change.
pub fn atalhos() {
    if JANELA.load(Relaxed) == 0 { return }
    let a = estado("cfg")["atalhos"].clone();
    let mut falha = vec![];
    for (i, id) in IDS.iter().enumerate() {
        unsafe { let _ = UnregisterHotKey(Some(janela()), i as i32 + 1); }
        if let Some(t) = a[id].as_str().filter(|t| !t.is_empty()) && !registrar(i as i32 + 1, t) { log(format!("atalho {id} ({t}): não registrou")); falha.push(id.to_string()) }
    }
    segurar(a["segurar"].as_str().and_then(|t| analisar(t, true)));
    if !falha.is_empty() { let n: Vec<&str> = falha.iter().filter_map(|i| a[i].as_str()).collect(); motor::aviso(format!("Atalho em uso por outro programa: {}. Escolha outras teclas em Configurações.", n.join(", "))) }
    TECLAS.with_borrow_mut(|t| t.falha = falha);
}
/// Keys of the presets.
pub fn atalhos_preset() {
    if JANELA.load(Relaxed) == 0 { return }
    let l: Vec<(String, String)> = estado("eq2")["teclas"].as_object().into_iter().flatten().filter_map(|(n, t)| Some((n.clone(), t.as_str().filter(|t| !t.is_empty())?.to_string()))).take(64).collect();
    TECLAS.with_borrow_mut(|t| {
        if t.presets == l { return }
        for i in 0..t.presets.len() { unsafe { let _ = UnregisterHotKey(Some(janela()), PRESETS + i as i32); } }
        t.falha_preset = l.iter().enumerate().filter(|(i, x)| !registrar(PRESETS + *i as i32, &x.1)).map(|(_, x)| x.0.clone()).collect();
        t.presets = l;
    });
}
/// "Segurar para o mic ficar mudo": Windows hotkeys have no key-up, so the key is looked at every 10 ms, only while one is set.
fn segurar(k: Option<(u32, u32)>) {
    static TECLA: AtomicU64 = AtomicU64::new(0);
    let v = k.map_or(0, |(m, k)| u64::from(m) << 32 | u64::from(k));
    if TECLA.swap(v, Relaxed) != 0 || v == 0 { return }
    std::thread::spawn(|| {
        let d = |vk: u32| unsafe { GetAsyncKeyState(vk as i32) < 0 };
        loop {
            let v = TECLA.load(Relaxed);
            if v == 0 { MIC.segura.store(false, Relaxed); return }
            let (m, k) = ((v >> 32) as u32, v as u32);
            MIC.segura.store(d(k) && (m & 2 == 0 || d(0x11)) && (m & 1 == 0 || d(0x12)) && (m & 4 == 0 || d(0x10)) && (m & 8 == 0 || d(0x5B) || d(0x5C)), Relaxed);
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}
fn atalho(a: &App, id: i32) {
    static MIC_ANTES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if id >= PRESETS { if let Some((n, _)) = TECLAS.with_borrow(|t| t.presets.get((id - PRESETS) as usize).cloned()) { a.usar_preset(&n) } return }
    match IDS.get(id as usize - 1) {
        // all off (remembering the mic) or back on
        Some(&"ligar") => { let s = motor::situacao();
            if s.saida.is_some() || s.mic.is_some() { MIC_ANTES.store(s.mic.is_some(), Relaxed); motor::fazer(|m| { m.desligar(); m.desligar_mic() }) }
            else { motor::fazer(|m| { m.ligar(true); if MIC_ANTES.load(Relaxed) { m.ligar_mic(true); } }) } }
        Some(&"mic") => { let m = !MIC.mudo.load(Relaxed); MIC.mudo.store(m, Relaxed); a.recado(if m { "Microfone no mudo" } else { "Microfone ligado de novo" }) }
        Some(&"preset") => a.proximo_preset(),
        Some(&"abrir") => crate::janela::mostrar(),
        _ => {}
    }
}

// ---- programs that switch a preset: names only, every 2 s, only while there is a rule
static ABERTOS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Oldest first.
pub fn abertos() -> Vec<String> { ABERTOS.lock().unwrap().clone() }
fn processos() -> HashSet<String> {
    let mut r = HashSet::new();
    unsafe {
        let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return r };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(h, &mut p).is_ok();
        while ok {
            let n = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let s = String::from_utf16_lossy(&p.szExeFile[..n]).to_lowercase();
            r.insert(s.strip_suffix(".exe").map(str::to_string).unwrap_or(s));
            ok = Process32NextW(h, &mut p).is_ok();
        }
        let _ = CloseHandle(h);
    }
    r
}
fn vigiar_programas() {
    loop {
        let regras: Vec<String> = estado("eq2")["programas"].as_object().into_iter().flatten().map(|(k, _)| k.to_lowercase()).collect();
        let vivos = if regras.is_empty() { HashSet::new() } else { processos() };
        let mut a = ABERTOS.lock().unwrap();
        let antes = a.clone();
        a.retain(|x| regras.contains(x) && vivos.contains(x));
        for r in regras { if vivos.contains(&r) && !a.contains(&r) { a.push(r) } }
        if *a != antes { na_tela(|a| a.reavaliar(false)) }
        drop(a);
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Programs with a window now: process name, name people know, file.
pub fn com_janela() -> Vec<(String, String, String)> {
    unsafe extern "system" fn cada(h: HWND, l: LPARAM) -> windows::core::BOOL {
        unsafe { let v = &mut *(l.0 as *mut Vec<u32>); let mut p = 0; if IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 { GetWindowThreadProcessId(h, Some(&mut p)); if p != std::process::id() && !v.contains(&p) { v.push(p) } } }
        true.into()
    }
    let mut v: Vec<u32> = vec![];
    unsafe { let _ = EnumWindows(Some(cada), LPARAM(&mut v as *mut _ as isize)); }
    let mut r: Vec<(String, String, String)> = vec![];
    for p in v { let a = mesa::arquivo_de(p); if let Some(x) = programa(&a) && !r.iter().any(|y| y.0 == x.0) { r.push(x) } }
    r.sort_by_key(|x| x.1.to_lowercase());
    r
}
pub fn programa(arq: &str) -> Option<(String, String, String)> {
    let x = Path::new(arq).file_stem()?.to_string_lossy().into_owned();
    Some((x.to_lowercase(), mesa::nome_do_exe(arq).unwrap_or(x), arq.into()))
}

// ---- file windows (own thread, so the sound screens keep moving); None = cancelled
pub enum Arquivo { Abrir, Salvar(String) }
pub fn escolher(titulo: &'static str, filtro: (&'static str, &'static str), q: Arquivo, pronto: impl FnOnce(&App, String) + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let salvar = matches!(q, Arquivo::Salvar(_));
        let r = (|| -> windows::core::Result<String> {
            let d: IFileDialog = CoCreateInstance(if salvar { &FileSaveDialog } else { &FileOpenDialog }, None, CLSCTX_ALL)?;
            d.SetTitle(&HSTRING::from(titulo))?;
            let (a, b) = (HSTRING::from(filtro.0), HSTRING::from(filtro.1));
            d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(a.as_ptr()), pszSpec: PCWSTR(b.as_ptr()) }])?;
            if let Arquivo::Salvar(n) = &q { d.SetFileName(&HSTRING::from(n.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "")))?; d.SetDefaultExtension(&HSTRING::from(filtro.1.trim_start_matches("*.")))?; }
            d.Show(None)?;
            let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); Ok(s)
        })();
        if let Ok(s) = r { na_tela(move |a| pronto(a, s)) }
    });
}
pub fn abrir(url: &str) { unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL); } }

// ---- start with Windows (same entry as the C# FAH, whose place this one takes)
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const ESPERA: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize";
const MARCA: &str = r"Software\FAH";
/// The ones in Rust before 2.0.
const VELHA: &str = "FAH-rust";
pub fn inicio(on: bool, rapido: bool) {
    if !base::instalado() { return }
    let r = (|| -> windows_registry::Result<()> {
        let k = CURRENT_USER.create(RUN)?;
        let v = format!("\"{}\" --bandeja", base::exe().display());
        let atual = k.get_string("FAH").ok();
        // off: an entry of a FAH in another folder stays
        if on && atual.as_deref() != Some(&v) { k.set_string("FAH", &v)? } else if !on && atual.is_some_and(|a| a.eq_ignore_ascii_case(&v)) { k.remove_value("FAH")? }
        if k.get_string(VELHA).is_ok() { k.remove_value(VELHA)? }
        if let Ok(m) = CURRENT_USER.options().read().write().open(format!(r"Software\{VELHA}")) && m.get_u32("InicioRapido") == Ok(1) { CURRENT_USER.create(MARCA)?.set_u32("InicioRapido", 1)?; m.remove_value("InicioRapido")? }
        // Explorer waits before it opens the programs of the start: written only while the switch is on, and only our own values are removed
        if on && rapido {
            let s = CURRENT_USER.create(ESPERA)?;
            if s.get_u32("StartupDelayInMSec").ok() != Some(0) || s.get_u32("WaitForIdleState").ok() != Some(0) { s.set_u32("StartupDelayInMSec", 0)?; s.set_u32("WaitForIdleState", 0)?; CURRENT_USER.create(MARCA)?.set_u32("InicioRapido", 1)? }
        } else if CURRENT_USER.open(MARCA).and_then(|m| m.get_u32("InicioRapido")).ok() == Some(1) {
            let s = CURRENT_USER.create(ESPERA)?; let _ = s.remove_value("StartupDelayInMSec"); let _ = s.remove_value("WaitForIdleState");
            CURRENT_USER.create(MARCA)?.remove_value("InicioRapido")?
        }
        Ok(())
    })();
    if let Err(e) = r { log(format!("iniciar com o Windows: {e}")) }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn teclas() {
        assert_eq!(analisar("Ctrl + Alt + F", false), Some((3, 0x46)));
        assert_eq!(analisar("Ctrl + F12", false), Some((2, 0x7B)));
        assert_eq!(analisar("Shift + Win + Num 7", false), Some((12, 0x67)));
        assert_eq!((analisar("F5", false), analisar("F5", true)), (None, Some((0, 0x74))));
        assert_eq!((analisar("Ctrl + ç", false), analisar("", true), analisar("Alt + →", false)), (None, None, Some((1, 0x27))));
    }
}
