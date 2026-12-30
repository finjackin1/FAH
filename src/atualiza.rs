//! Updates: looks at the project's own releases, downloads, checks and swaps FAH.exe (the old one is kept and comes back if anything fails).
use fah::{base::{self, estado, log, sim}, motor::{self, instala, surround::elevado}, rede};
use serde_json::Value;
use std::{fs, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};

const API: &str = "https://api.github.com/repos/finjackin1/FAH-rust/releases/latest";
pub const NOTAS: &str = "https://github.com/finjackin1/FAH-rust/releases/latest";
pub const VERSAO: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Default, PartialEq, Debug)]
pub enum Estado { #[default] Nada, Procurando, EmDia, Baixando(String, u8), Pronta(String), Erro(String) }
static ESTADO: Mutex<Estado> = Mutex::new(Estado::Nada);
static OCUPADO: AtomicBool = AtomicBool::new(false);
pub fn situacao() -> Estado { ESTADO.lock().unwrap().clone() }
fn por(e: Estado) {
    if matches!(e, Estado::EmDia | Estado::Pronta(_) | Estado::Erro(_)) { let (d, h) = base::hora(); base::salvar("attUlt", format!("{d} {}", &h[..5])) }
    *ESTADO.lock().unwrap() = e; motor::mudar(|_| {});
}
fn novo() -> PathBuf { base::raiz().join("FAH.novo.exe") }
fn antigo() -> PathBuf { base::raiz().join("FAH.antigo.exe") }
fn preparado() -> PathBuf { base::pasta("atualizacao").join("FAH.exe") }

fn partes(v: &str) -> Option<[u32; 3]> { let mut p = v.trim().trim_start_matches('v').split('.').map(|x| x.parse().ok()); Some([p.next()??, p.next()??, p.next().unwrap_or(Some(0))?]) }
fn mais_nova(v: &str) -> bool { partes(v) > partes(VERSAO) }
/// Version, address, size and SHA-256 of the Windows zip of a release.
fn ler_release(j: &Value) -> Result<(String, Option<(String, u64, String)>), String> {
    let v = j["tag_name"].as_str().filter(|v| partes(v).is_some()).ok_or("a resposta veio diferente do esperado")?.trim_start_matches('v').to_string();
    let z = j["assets"].as_array().into_iter().flatten().find(|a| a["name"].as_str().is_some_and(|n| n.starts_with("FAH") && n.ends_with("-win-x64.zip")));
    let url = z.and_then(|z| Some((z["browser_download_url"].as_str().filter(|u| u.starts_with("https://github.com/finjackin1/FAH-rust/"))?.to_string(), z["size"].as_u64()?, z["digest"].as_str()?.strip_prefix("sha256:")?.to_string())));
    Ok((v, url))
}

/// sozinho = the check at start: retries while there is no network and installs by itself, once per version, only with the sound off.
pub fn procurar(sozinho: bool) {
    if let Estado::Pronta(_) = situacao() { return }
    if OCUPADO.swap(true, Relaxed) { return }
    std::thread::spawn(move || {
        let mut esperas = [30, 120, 600].into_iter();
        loop {
            por(Estado::Procurando);
            match buscar() {
                Ok(None) => por(Estado::EmDia),
                Ok(Some(v)) => { por(Estado::Pronta(v.clone())); if sozinho { instalar_sozinho(&v) } }
                Err(e) => { log(format!("atualizar: {e}")); por(Estado::Erro(e)); if sozinho && let Some(s) = esperas.next() { std::thread::sleep(Duration::from_secs(s)); if sim(&estado("cfg")["autoAtualizar"], true) { continue } } }
            }
            break;
        }
        OCUPADO.store(false, Relaxed);
    });
}
fn buscar() -> Result<Option<String>, String> {
    let Some(t) = rede::texto(API).map_err(|e| e.to_string())? else { return Ok(None) };                 // nothing published yet
    let (v, z) = ler_release(&serde_json::from_str(&t).map_err(|_| "a resposta veio diferente do esperado")?)?;
    if !mais_nova(&v) { return Ok(None) }
    let (url, tam, soma) = z.ok_or(format!("a versão {v} não tem o arquivo para Windows"))?;
    por(Estado::Baixando(v.clone(), 0));
    let pasta = base::pasta("atualizacao");
    let zip = pasta.join("FAH.zip");
    rede::baixar(&url, &zip, |p| por(Estado::Baixando(v.clone(), p))).map_err(|e| e.to_string())?;
    let d = fs::read(&zip).map_err(|e| e.to_string())?;
    if d.len() as u64 != tam || rede::sha256(&d) != soma { return Err("o arquivo baixado veio com defeito".into()) }
    let aberto = pasta.join("aberto");
    let _ = fs::remove_dir_all(&aberto);
    rede::extrair(&zip, &aberto).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&zip);
    let exe = [aberto.join("FAH.exe"), aberto.join("FAH").join("FAH.exe")].into_iter().find(|p| p.exists()).ok_or("faltou o FAH.exe no arquivo baixado")?;
    fs::rename(exe, preparado()).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&aberto);
    Ok(Some(v))
}
fn parado() -> bool { let s = motor::situacao(); s.saida.is_none() && s.mic.is_none() && !instala::ocupado() }
fn instalar_sozinho(v: &str) {
    let marca = base::pasta("config").join("att-tentada.txt");
    let ja = fs::read_to_string(&marca).is_ok_and(|t| t.trim() == v);
    if !ja && parado() {
        motor::aviso(format!("Instalando a versão {v} do FAH. Ele reabre sozinho em alguns segundos."));
        std::thread::sleep(Duration::from_millis(2500));
        if parado() { let _ = fs::write(marca, v); return crate::sistema::na_tela(|_| instalar()) }
    }
    motor::aviso(format!("A versão {v} do FAH está pronta. Toque em Instalar quando quiser."));
}

/// Swaps the files and reopens. The settings stay.
pub fn instalar() {
    let r = if !base::instalado() || !preparado().exists() { Err("não tem atualização pronta".to_string()) } else if instala::ocupado() { Err("o FAH está instalando um cabo; tente daqui a pouco".into()) } else {
        trocar(&preparado(), &base::exe()).or_else(|e| { log(format!("trocar: {e}")); let a = format!("--trocar \"{}\"", preparado().display()); if elevado(&base::exe(), &a, 60) == Some(0) { Ok(()) } else { Err("não consegui trocar o arquivo".into()) } }) };
    match r {
        Err(e) => por(Estado::Erro(e)),
        Ok(()) => { base::salvar("atualizado", VERSAO); let _ = std::process::Command::new(base::exe()).args(["--esperar", &std::process::id().to_string()]).spawn(); crate::janela::sair("atualização") }
    }
}
/// A running exe can be renamed, not overwritten: old one aside, new one in place; any failure puts the old one back.
pub fn trocar(de: &Path, exe: &Path) -> Result<(), String> {
    let (n, a) = (novo(), antigo());
    let e = |e: std::io::Error| e.to_string();
    fs::copy(de, &n).map_err(e)?;
    let _ = fs::remove_file(&a);
    if let Err(x) = fs::rename(exe, &a) { let _ = fs::remove_file(&n); return Err(e(x)) }
    if let Err(x) = fs::rename(&n, exe) { let _ = fs::rename(&a, exe); let _ = fs::remove_file(&n); return Err(e(x)) }
    let _ = fs::remove_file(de);
    Ok(())
}
/// First start after a swap: tells once, drops the old file.
pub fn ao_abrir() {
    if antigo().exists() { std::thread::spawn(|| { std::thread::sleep(Duration::from_secs(20)); let _ = fs::remove_file(antigo()); }); }
    if let Some(v) = base::texto("atualizado") { base::salvar("atualizado", Value::Null); motor::aviso(if v == VERSAO { "A atualização não deu certo: o FAH continua na mesma versão.".into() } else { format!("FAH atualizado para a versão {VERSAO}.") }) }
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;
    #[test] fn versoes_e_release() {
        assert!(partes("v1.2.3") > partes("1.2.2") && partes("0.1.0") < partes("0.10") && partes("abc").is_none());
        let j = json!({ "tag_name": "v9.0.1", "assets": [{ "name": "FAH-9.0.1-win-x64.zip", "size": 5, "digest": "sha256:ab", "browser_download_url": "https://github.com/finjackin1/FAH-rust/releases/download/v9.0.1/FAH-9.0.1-win-x64.zip" }] });
        let (v, z) = ler_release(&j).unwrap(); assert_eq!((v.as_str(), z.unwrap().1, mais_nova(&v)), ("9.0.1", 5, true));
        let outro = json!({ "tag_name": "v9.0.1", "assets": [{ "name": "FAH-9-win-x64.zip", "size": 5, "digest": "sha256:ab", "browser_download_url": "https://exemplo.com/x.zip" }] });
        assert!(ler_release(&outro).unwrap().1.is_none() && ler_release(&json!({})).is_err());
    }
}
