//! User folders beside the exe (portable), log file, saved settings (estado.json, same format as the C# FAH).
use serde_json::{Map, Value, json};
use std::{fs, io::Write, path::{Path, PathBuf}, sync::{LazyLock, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};
use windows::Win32::System::SystemInformation::GetLocalTime;

pub fn exe() -> PathBuf { std::env::current_exe().unwrap_or_default() }
pub fn raiz() -> PathBuf { exe().parent().map(Path::to_path_buf).unwrap_or_default() }
/// Built program in its folder (not a run from target\): only this one touches "start with Windows" and updates.
pub fn instalado() -> bool { !raiz().components().any(|c| c.as_os_str() == "target") }

/// usuario\ beside the exe; when that is read-only (Program Files), %LOCALAPPDATA%\FAH, as in the C# FAH (1.x); the ones
/// before 2.0 in Rust used \FAH-rust: who has settings there stays there.
static USUARIO: LazyLock<PathBuf> = LazyLock::new(|| {
    if let Some(p) = std::env::var_os("FAH_USUARIO") { return p.into() }                    // tests
    let u = raiz().join("usuario");
    // up to 1.1 the settings sat loose beside the exe
    let (solta, nova) = (raiz().join("config").join("estado.json"), u.join("config").join("estado.json"));
    if solta.exists() && !nova.exists() { let _ = fs::create_dir_all(u.join("config")).and_then(|_| fs::copy(&solta, &nova)); }
    let prova = u.join("config").join(".escrita");
    if fs::create_dir_all(u.join("config")).and_then(|_| fs::write(&prova, "")).is_ok() { let _ = fs::remove_file(prova); return u }
    if u.join("config").join("estado.json").exists() { return u }                            // saved settings are here: never hide them
    let l = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    let velha = l.join("FAH-rust");
    if velha.join("config").join("estado.json").exists() { velha } else { l.join("FAH") }
});
pub fn pasta(nome: &str) -> PathBuf { let p = USUARIO.join(nome); let _ = fs::create_dir_all(&p); p }
pub fn dados(arq: &str) -> PathBuf { pasta("dados").join(arq) }

/// "2026-12-30", "23:59:59.123"
pub fn hora() -> (String, String) {
    let t = unsafe { GetLocalTime() };
    (format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay), format!("{:02}:{:02}:{:02}.{:03}", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds))
}

pub fn log(t: impl AsRef<str>) {
    static TRAVA: Mutex<()> = Mutex::new(());
    let _t = TRAVA.lock();
    let arq = pasta("relatorios").join("fah.log");
    if fs::metadata(&arq).is_ok_and(|m| m.len() > 2_000_000) { let _ = fs::rename(&arq, arq.with_extension("antigo.log")); }
    let (d, h) = hora();
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(arq) { let _ = writeln!(f, "{d} {h} {}", t.as_ref()); }
}

/// Whole file or nothing: a crash while writing never leaves half a file.
pub fn gravar(arq: &Path, texto: &str) -> std::io::Result<()> { let tmp = arq.with_extension("tmp"); fs::write(&tmp, texto)?; fs::rename(tmp, arq) }
pub fn ler_json(arq: &Path) -> Option<Value> { serde_json::from_str(fs::read_to_string(arq).ok()?.trim_start_matches('\u{feff}')).ok() }

pub fn arq_estado() -> PathBuf { pasta("config").join("estado.json") }
static ESTADO: LazyLock<Mutex<Map<String, Value>>> = LazyLock::new(|| {
    let mut m = match ler_json(&arq_estado()) { Some(Value::Object(m)) => m, _ => Map::new() };
    m.remove("micmudo");                                  // the mic mute never survives a restart
    Mutex::new(m)
});

/// One saved key ("eq2", "cfg"...); Null = never saved.
pub fn estado(chave: &str) -> Value { ESTADO.lock().unwrap().get(chave).cloned().unwrap_or(Value::Null) }
pub fn texto(chave: &str) -> Option<String> { estado(chave).as_str().map(str::to_string) }
/// Saves one key (Null = forgets it). In use at once; the file is written half a second after the last change.
pub fn salvar(chave: &str, v: impl Into<Value>) {
    let v = v.into();
    let mut m = ESTADO.lock().unwrap();
    if m.get(chave).unwrap_or(&Value::Null) == &v { return }
    if v.is_null() { m.shift_remove(chave); } else { m.insert(chave.into(), v); }
    drop(m);
    if SUJO.swap(true, Relaxed) { return }
    std::thread::spawn(|| { std::thread::sleep(Duration::from_millis(500)); descarregar() });
}
static SUJO: AtomicBool = AtomicBool::new(false);
/// Writes what is waiting now (also on exit).
pub fn descarregar() {
    static VEZ: Mutex<()> = Mutex::new(());
    let _v = VEZ.lock();
    if !SUJO.swap(false, Relaxed) { return }
    let t = serde_json::to_string(&*ESTADO.lock().unwrap()).unwrap_or_default();
    if let Err(e) = gravar(&arq_estado(), &t) { log(format!("gravar estado: {e}")) }
}
/// One field inside an object key: salvar_em("cfg", "xBandeja", true).
pub fn salvar_em(chave: &str, campo: &str, v: impl Into<Value>) {
    let mut o = estado(chave);
    if !o.is_object() { o = json!({}) }
    o[campo] = v.into();
    salvar(chave, o)
}

/// Old files write switches as true/false or 1/0.
pub fn sim(v: &Value, padrao: bool) -> bool { v.as_bool().or_else(|| v.as_f64().map(|n| n != 0.)).unwrap_or(padrao) }
pub fn num(v: &Value, padrao: f64) -> f64 { v.as_f64().filter(|n| n.is_finite()).unwrap_or(padrao) }
pub fn textos(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect() }

/// What only the opening needed (models, window, video driver) goes back to Windows; pages still in use come back by themselves.
pub fn enxugar() { unsafe { use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize}; let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX); } }
