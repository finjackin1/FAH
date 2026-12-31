//! No virtual cable: FAH downloads VB-CABLE and installs it silently (one Windows question). For the mic: VAC Lite, free, whose own
//! setup the user clicks through. Signers are checked. Never in tests, never two at once.
use super::{Motor, aparelhos::com, cabos::{self, Estado}, fazer, mudar, simulando, situacao, surround::elevado};
use crate::{base::{self, log}, rede::{self, Erro}};
use std::{path::Path, sync::atomic::{AtomicBool, Ordering::Relaxed}, time::Duration};

const URL_VB: &str = "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip";       // pack 4.5, checked 05/11/2026
const URL_LITE: &str = "https://software.muzychenko.net/freeware/vac471lite.zip";                     // 4.71 Lite, checked 06/11/2026
const FALHOU_VB: &str = "O instalador do VB-CABLE falhou.";
const FALHOU_LITE: &str = "O instalador do Virtual Audio Cable Lite falhou.";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fase { #[default] Nada, Baixando(Option<u8>), Instalando, Conferindo, MicBaixando(Option<u8>), MicInstalando, MicConferindo }
static OCUPADO: AtomicBool = AtomicBool::new(false);
pub fn ocupado() -> bool { OCUPADO.load(Relaxed) }
fn fase(f: Fase) { mudar(|s| s.instala = f) }
/// Waits for the engine thread to finish the piece.
fn no_motor(f: impl FnOnce(&mut Motor) + Send + 'static) { let (tx, rx) = std::sync::mpsc::channel(); fazer(move |m| { f(m); let _ = tx.send(()); }); let _ = rx.recv_timeout(Duration::from_secs(60)); }
fn em_fundo(f: impl FnOnce() + Send + 'static) {
    if OCUPADO.swap(true, Relaxed) { return }
    std::thread::spawn(move || { com(); f(); OCUPADO.store(false, Relaxed); fase(Fase::Nada) });
}

/// Cable for the PC sound; then, once ever, the one for the mic.
pub fn som() {
    if simulando() { return mudar(|s| s.instala_erro = Some("Simulação: o FAH não instala cabos.".into())) }
    em_fundo(|| {
        mudar(|s| { s.instala_erro = None; s.reiniciar = false });
        let r = pacote(URL_VB, "vbcable", if cfg!(target_arch = "aarch64") { "VBCABLE_Setup_arm64.exe" } else { "VBCABLE_Setup_x64.exe" }, &["BUREL VINCENT", "VB-Audio"], "-i -h", Fase::Baixando, Fase::Instalando);
        let codigo = match r { Ok(c) => c, Err(e) => { let t = e.unwrap_or(FALHOU_VB.into()); return mudar(|s| s.instala_erro = Some(t)) } };
        fase(Fase::Conferindo);
        for _ in 0..15 { std::thread::sleep(Duration::from_secs(1)); if cabos::detectar().estado != Estado::Falta { break } }
        no_motor(|m| m.refazer_cabo());
        let s = situacao();
        if s.cabo.as_ref().is_some_and(|c| c.estado == Estado::Falta) { return mudar(|s| if codigo == 0 { s.reiniciar = true } else { s.instala_erro = Some(FALHOU_VB.into()) }) }
        let marca = base::dados("vac-lite-auto");
        if s.sem_cabo_mic && s.pode_lite && !marca.exists() { let _ = std::fs::write(marca, base::hora().0); lite() }
    })
}
/// Button of the mic notice.
pub fn mic() {
    if simulando() { return mudar(|s| s.instala_mic_erro = Some("Simulação: o FAH não instala cabos.".into())) }
    em_fundo(lite)
}
fn lite() {
    mudar(|s| s.instala_mic_erro = None);
    // never setup.exe: it only starts setup64.exe and exits, and the folder would be deleted under the open installer
    let r = pacote(URL_LITE, "vaclite", if cfg!(target_arch = "aarch64") { "setup64a.exe" } else { "setup64.exe" }, &["Muzychenko Evgenii"], "", Fase::MicBaixando, Fase::MicInstalando);
    let codigo = match r { Ok(c) => c, Err(e) => { let t = e.unwrap_or(FALHOU_LITE.into()); return mudar(|s| s.instala_mic_erro = Some(t)) } };
    fase(Fase::MicConferindo);
    let som = situacao().cabo.and_then(|c| c.cabo);
    if (0..20).any(|_| { std::thread::sleep(Duration::from_secs(1)); cabos::detectar_mic(som.as_ref()).cabo.is_some() }) { return no_motor(|m| m.refazer_cabo()) }
    mudar(|s| s.instala_mic_erro = Some(if codigo == 0 { "O Virtual Audio Cable Lite foi instalado, mas o Windows só mostra o cabo depois de reiniciar o PC." } else { "O Virtual Audio Cable Lite não foi instalado. Se você fechou o instalador, clique em Instalar cabo do microfone de novo." }.into()));
}

/// Download, unzip, check who signed, run as administrator and wait. Ok(exit code); Err(None) = the general failure text.
fn pacote(url: &str, nome: &str, exe: &str, quem: &[&str], args: &str, baixando: fn(Option<u8>) -> Fase, instalando: Fase) -> Result<u32, Option<String>> {
    let dir = base::pasta("baixados").join(nome);
    let _ = std::fs::remove_dir_all(&dir);
    let r = (|| {
        std::fs::create_dir_all(&dir).map_err(|e| { log(e.to_string()); None })?;
        let zip = dir.join("pacote.zip");
        fase(baixando(None));
        log(format!("instala cabo: baixando {url}"));
        rede::baixar(url, &zip, |p| fase(baixando(Some(p)))).and_then(|_| rede::extrair(&zip, &dir)).map_err(|e| { log(format!("instala cabo: {e}")); matches!(e, Erro::SemRede).then(|| "Sem internet para baixar o cabo virtual.".to_string()) })?;
        let exe = dir.join(exe);
        let dono = rede::assinante(&exe);
        log(format!("instala cabo: assinado por {dono:?}"));
        if !dono.is_some_and(|d| quem.iter().any(|q| d.to_lowercase().starts_with(&q.to_lowercase()))) { return Err(Some("O instalador baixado não tem a assinatura do fabricante. Não instalei.".into())) }
        fase(instalando);
        let c = elevado(&exe, args, u32::MAX / 1000).ok_or(Some("O Windows não deu permissão para instalar.".to_string()))?;
        log(format!("instala cabo: instalador terminou, código {c}"));
        Ok(c)
    })();
    limpar(&dir);
    r
}
fn limpar(d: &Path) { let _ = std::fs::remove_dir_all(d); }
