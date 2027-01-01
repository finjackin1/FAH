//! 7.1 of the games without a cable. While a game runs, Windows plays into another output of the PC that nobody listens to, muted and with
//! Windows Sonic: games open 8 channels there, Sonic turns them into 3D for headphones, FAH records it, applies the EQ and plays it on the
//! real output. Any output serves (monitor, optical, other speakers, one that is disabled...): FAH sorts them, proves each one in silence
//! and goes to the next when one fails or goes away. Everything goes back when the game closes.
use super::{Motor, SOM, aparelhos::{DESLIGADO, GUARDA_SOM, LIGADO, Ponta, abrir, com, definir_papel, e_padrao, formato, listar, padrao_papel}, cabos::{Achado, Cabo, Estado, familia}, copias, direto, mesa::{MESA, arquivo_de}, programa::processos};
use crate::{base::{self, log}, util::F32};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, sync::{LazyLock, Mutex, atomic::{AtomicBool, Ordering::Relaxed}, mpsc}, thread::JoinHandle, time::{Duration, Instant}};
use windows::{
    Media::Audio::{SetDefaultSpatialAudioFormatStatus, SpatialAudioDeviceConfiguration, SpatialAudioFormatSubtype},
    Win32::{
        Foundation::{E_FAIL, PROPERTYKEY, RECT},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
        Media::Audio::{AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIO_VOLUME_NOTIFICATION_DATA, IAudioCaptureClient, IAudioClient, IAudioRenderClient, Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl}},
        System::Com::{CLSCTX_ALL, CoTaskMemFree, STGM_READ},
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId},
    },
    core::{Error, GUID, HSTRING, Result, implement},
};

pub const MARCA: &str = "Saída parada";
const ARQ: &str = "tela-71.json";
/// Monitor playing the part of the cable now.
static ATIVA: Mutex<Option<String>> = Mutex::new(None);
/// The next one, already proved and muted with Sonic: if the one in use goes away, the sound jumps straight to it.
static RESERVA: Mutex<Option<(String, bool)>> = Mutex::new(None);
/// Real output whose own spatial sound rests while FAH works on it without a cable.
static LIMPA: Mutex<Option<String>> = Mutex::new(None);
/// Undoes the volume of the monitor (it follows the one of the real output, so the keys and the Windows slider keep working).
pub static GANHO: LazyLock<F32> = LazyLock::new(|| F32::novo(1.));
/// The recording of the output in use gets lower with its volume (not so where the volume is made by the hardware).
static SEGUE: AtomicBool = AtomicBool::new(true);
/// The sound already comes in 3D (a 7.1 game is playing): FAH's 3D rests.
pub static PRONTO: AtomicBool = AtomicBool::new(false);
pub fn ativa(id: &str) -> bool { ATIVA.lock().unwrap().as_deref() == Some(id) }
pub fn em_uso() -> bool { ATIVA.lock().unwrap().is_some() }
/// The monitor in use, seen as a cable. None = not in use, or gone.
pub fn achado(v: &[Ponta]) -> Option<Achado> {
    let p = v.iter().find(|p| p.saida && p.estado == LIGADO && ativa(&p.id))?;
    Some(Achado { estado: Estado::Achou, marca: Some(MARCA), cabo: Some(Cabo { marca: MARCA, tocar: p.clone(), captar: p.clone(), loopback: true }), ..Default::default() })
}
/// FAH leaves the sound: the real output gets its spatial sound back too.
pub fn soltar_tudo() { soltar(); *RESERVA.lock().unwrap() = None; *LIMPA.lock().unwrap() = None; restaurar() }
pub fn reserva() -> Option<String> { RESERVA.lock().unwrap().as_ref().map(|r| r.0.clone()) }
fn assumir(id: &str, segue: bool) { SEGUE.store(segue, Relaxed); *ATIVA.lock().unwrap() = Some(id.into()) }
/// The spare takes over now.
pub fn usar_reserva() -> Option<String> { let (id, s) = RESERVA.lock().unwrap().take()?; assumir(&id, s); Some(id) }
pub fn soltar() { *ATIVA.lock().unwrap() = None; GANHO.por(1.); PRONTO.store(false, Relaxed) }

// ---- which output
fn dado(id: &str, fmtid: u128, pid: u32) -> String {
    let k = PROPERTYKEY { fmtid: GUID::from_u128(fmtid), pid };
    unsafe { abrir(id).and_then(|d| d.OpenPropertyStore(STGM_READ)).and_then(|p| p.GetValue(&k)) }.map(|v| v.to_string()).unwrap_or_default()
}
/// Programs that pass the sound on to the real output: going through them, it would be heard twice.
const REPASSAM: [&str; 6] = ["voicemeeter", "sonar", "wave link", "nahimic", "elgato", "voicemod"];
/// How good an output is to stay muted, from what Windows says about it (0 = best, None = never). `forma` 9 = HDMI / DisplayPort, 8 = optical;
/// `via` = the bus it hangs on.
fn nota(forma: &str, via: &str, inter: &str) -> Option<u8> {
    let (via, n) = (via.to_uppercase(), inter.to_lowercase());
    if via.starts_with("BTHHF") || REPASSAM.iter().any(|x| n.contains(x)) { return None }
    Some(match forma {
        _ if familia(inter).is_some() => 5,                                          // somebody may be recording it
        _ if via.starts_with("BTH") => 6,                                            // spends radio and battery
        "9" => 0, "8" => 1,
        _ if via == "ROOT" || via == "SWD" => 2,                                     // virtual, like the one of Steam
        _ if via == "USB" => 4,
        _ => 3,
    })
}
/// Pure choice, best first: never the output in use, a Windows default or one the user gave a job; then the ones that are on, then the kind,
/// then the ones FAH never played to.
fn ordenar(v: &[Ponta], atual: &str, ocupados: &[String], usados: &[String], nota: impl Fn(&Ponta) -> Option<u8>) -> Vec<Ponta> {
    let mut l: Vec<_> = v.iter().filter(|p| p.saida && !p.padrao && p.id != atual && !ocupados.iter().any(|o| *o == p.id || *o == p.nome || *o == p.inter)).filter_map(|p| Some(((p.estado != LIGADO, nota(p)?, usados.contains(&p.nome)), p))).collect();
    l.sort_by_key(|x| x.0);
    l.into_iter().map(|x| x.1.clone()).collect()
}
/// Changes when devices come or go: time to look again.
pub fn retrato(atual: &str) -> String { listar(true, LIGADO | DESLIGADO).unwrap_or_default().iter().fold(atual.to_string(), |s, p| s + "|" + &p.id + if p.estado == LIGADO { "+" } else { "-" }) }

fn config(id: &str) -> Result<SpatialAudioDeviceConfiguration> { com(); SpatialAudioDeviceConfiguration::GetForDeviceId(&HSTRING::from(format!(r"\\?\SWD#MMDEVAPI#{id}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}"))) }
fn espacial(id: &str, formato: &HSTRING) -> Result<()> {
    if config(id)?.SetDefaultSpatialAudioFormatAsync(formato)?.join()?.Status()? == SetDefaultSpatialAudioFormatStatus::Succeeded { Ok(()) } else { Err(Error::new(E_FAIL, "o Windows não mudou o som espacial")) }
}
fn volume(id: &str) -> Result<IAudioEndpointVolume> { unsafe { abrir(id)?.Activate(CLSCTX_ALL, None) } }

/// Short tone, only on the left side channel, into the muted output at this volume: how much of it the recording gets.
fn tom(id: &str, vol: f32) -> Result<f32> {
    unsafe {
        let v = volume(id)?;
        v.SetMasterVolumeLevelScalar(vol, &MEU)?;
        // some (Bluetooth speakers) lose the mute when the volume changes: those would be heard
        let muda = || -> Result<()> { if v.GetMute()?.as_bool() { Ok(()) } else { Err(Error::new(E_FAIL, "não fica muda")) } };
        v.SetMute(true, &MEU)?;
        std::thread::sleep(Duration::from_millis(80));
        muda()?;
        let (o, c): (IAudioClient, IAudioClient) = (abrir(id)?.Activate(CLSCTX_ALL, None)?, abrir(id)?.Activate(CLSCTX_ALL, None)?);
        let p = o.GetMixFormat()?;
        let w = p.read_unaligned();
        let (canais, taxa) = (w.nChannels as usize, w.nSamplesPerSec);
        let r = o.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 4_000_000, 0, p, None);
        CoTaskMemFree(Some(p as _));
        r?;
        if w.wBitsPerSample != 32 { return Err(Error::new(E_FAIL, "formato diferente")) }
        // no conversion asked: an output that does not take 8 channels says so here
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 3_000_000, 0, formato(8, 0x63F, true, 32, taxa, 32).as_ptr() as _, None)?;
        let (grava, toca): (IAudioCaptureClient, IAudioRenderClient) = (o.GetService()?, c.GetService()?);
        let n = c.GetBufferSize()?;
        let b = std::slice::from_raw_parts_mut(toca.GetBuffer(n)? as *mut f32, n as usize * 8);
        for (i, q) in b.chunks_exact_mut(8).enumerate() { q.fill(0.); q[6] = 0.03 * (i as f32 * 1000. * std::f32::consts::TAU / taxa as f32).sin() }
        toca.ReleaseBuffer(n, 0)?;
        o.Start()?; c.Start()?;
        let mut pico = 0f32;
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(20));
            while grava.GetNextPacketSize()? > 0 {
                let (mut d, mut q, mut fl) = (std::ptr::null_mut(), 0, 0);
                grava.GetBuffer(&mut d, &mut q, &mut fl, None, None)?;
                if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 && !d.is_null() { for i in 0..q as usize * canais { pico = pico.max((d as *const f32).add(i).read_unaligned().abs()) } }
                grava.ReleaseBuffer(q)?;
            }
        }
        let _ = (c.Stop(), o.Stop());
        muda()?;
        Ok(pico)
    }
}
/// true = the recording follows the volume. `queda` = what Windows says the low volume takes away (1 = nothing).
fn segue(cheio: f32, baixo: f32, queda: f32) -> Option<bool> {
    if cheio < 0.002 { return None }
    let r = baixo / cheio;
    if r > 0.8 { Some(false) } else if r > queda * 0.6 && r < queda * 1.6 { Some(true) } else { None }
}
/// Muted, does the sound of a side channel reach the recording? Each driver does it its own way, so FAH measures.
fn provar(id: &str) -> Result<bool> {
    let (cheio, baixo) = (tom(id, 1.)?, tom(id, 0.3)?);
    let queda = 10f32.powf(unsafe { volume(id)?.GetMasterVolumeLevel()? } / 20.);
    let r = segue(cheio, baixo, queda);
    log(format!("7.1 sem cabo: prova {cheio:.4} e {baixo:.4} (queda {queda:.3}) -> {}", match r { Some(true) => "serve", Some(false) => "serve, volume por fora", None => "não serve" }));
    r.ok_or_else(|| Error::new(E_FAIL, "o som não chega na gravação"))
}

fn guardados() -> Map<String, Value> { match base::ler_json(&base::dados(ARQ)) { Some(Value::Object(m)) => m, _ => Map::new() } }
fn guardar(m: Map<String, Value>) { let a = base::dados(ARQ); if m.is_empty() { let _ = std::fs::remove_file(a); } else { let _ = base::gravar(&a, &Value::Object(m).to_string()); } }
pub fn pendente() -> bool { base::dados(ARQ).exists() }
/// Muted, with Windows Sonic. How it was goes to disk first.
fn preparar(id: &str, real: &str, provado: Option<bool>) -> Result<bool> {
    let (c, v) = (config(id)?, volume(id)?);
    if !c.IsSpatialAudioSupported()? { return Err(Error::new(E_FAIL, "não aceita o Windows Sonic")) }
    unsafe {
        let mut m = guardados();
        if !m.contains_key(id) { m.insert(id.into(), json!({ "espacial": c.DefaultSpatialAudioFormat()?.to_string() })); }
        // it may be there already, only for the spatial sound FAH paused on it as the real output
        if m[id]["vol"].is_null() { m[id]["vol"] = json!(v.GetMasterVolumeLevelScalar()?); m[id]["mudo"] = json!(v.GetMute()?.as_bool()); }
        m[id]["real"] = real.into();
        guardar(m);
        v.SetMute(true, &MEU)?;
    }
    let sonic = SpatialAudioFormatSubtype::WindowsSonic()?;
    espacial(id, &sonic)?;
    for _ in 0..20 {
        if config(id)?.ActiveSpatialAudioFormat()?.to_string().eq_ignore_ascii_case(&sonic.to_string()) {
            return match provado { Some(s) => Ok(s), None => provar(id) }
        }
        std::thread::sleep(Duration::from_millis(50))
    }
    Err(Error::new(E_FAIL, "o Windows Sonic não ligou"))
}
/// Only muted, to shelter programs while a recorder is open. How it was goes to disk first.
pub fn calar(id: &str) -> Result<()> {
    let v = volume(id)?;
    let mut m = guardados();
    unsafe {
        if !m.contains_key(id) { m.insert(id.into(), json!({})); }
        if m[id]["vol"].is_null() { m[id]["vol"] = json!(v.GetMasterVolumeLevelScalar()?); m[id]["mudo"] = json!(v.GetMute()?.as_bool()); }
        guardar(m);
        v.SetMute(true, &MEU)?;
        std::thread::sleep(Duration::from_millis(80));
        if v.GetMute()?.as_bool() { Ok(()) } else { Err(Error::new(E_FAIL, "não fica muda")) }
    }
}
/// The real output with Windows Sonic (or Dolby...) on takes 7.1, but FAH only hears the two front channels of it: the spatial sound of
/// the output rests while there is no cable, FAH has its own.
pub fn limpar(id: &str) {
    if super::simulando() { return }
    let nada = "{00000000-0000-0000-0000-000000000000}";
    let r = (|| {
        let f = config(id)?.DefaultSpatialAudioFormat()?.to_string();
        *LIMPA.lock().unwrap() = Some(id.into());
        if f.is_empty() || f == nada { return Ok(()) }
        let mut m = guardados();
        m.entry(id).or_insert_with(|| json!({ "espacial": f }));
        guardar(m);
        log("som espacial do Windows em pausa na saída: o FAH faz o 3D");
        espacial(id, &HSTRING::from(nada))
    })();
    if let Err(e) = r { log(format!("som espacial da saída: {e}")) }
}
/// It took another job: what it was goes back when that ends.
fn nao_limpa(id: &str) { let mut l = LIMPA.lock().unwrap(); if l.as_deref() == Some(id) { *l = None } }
/// Windows went to a monitor that just came back (it remembers the last one it was put on): not a choice of the user.
pub fn e_volta(id: &str) -> bool { !ativa(id) && guardados().get(id).is_some_and(|e| !e["real"].is_null()) }
/// Only the roles that went to the monitor go back: the calls device of the user stays where it was.
pub fn desfazer(id: &str, real: &str) { let mut m = guardados(); if m.contains_key(id) { m[id]["real"] = real.into(); guardar(m); } restaurar() }
/// Monitors as they were; one that is away stays in the file for later. Only after Windows left them.
pub fn restaurar() {
    let mut m = guardados();
    if m.is_empty() { return }
    let Ok(l) = listar(true, LIGADO) else { return };
    let (n, limpa, reserva) = (m.len(), LIMPA.lock().unwrap().clone(), reserva());
    m.retain(|id, e| {
        // changes to a device that is away do not stick
        if ativa(id) || super::abrigo::ativo(id) || limpa.as_ref() == Some(id) || reserva.as_ref() == Some(id) || !l.iter().any(|p| p.id == *id) { return true }
        let r = (|| unsafe {
            if let Some(f) = e["espacial"].as_str() { espacial(id, &HSTRING::from(f))? }
            if e["vol"].is_null() { return Ok(()) }
            if let Some(r) = e["real"].as_str().filter(|r| l.iter().any(|p| p.id == *r)) { for p in 0..3 { if padrao_papel(true, p).as_ref() == Some(id) { definir_papel(r, true, p)? } } }
            let v = volume(id)?;
            v.SetMasterVolumeLevelScalar(base::num(&e["vol"], 1.) as f32, &MEU)?;
            v.SetMute(base::sim(&e["mudo"], false), &MEU)
        })();
        log(match &r { Ok(_) => "7.1 sem cabo: aparelho devolvido como estava".into(), Err(e) => format!("7.1 sem cabo: o aparelho ainda não voltou: {e}") });
        r.is_err()
    });
    if m.len() != n { guardar(m) }
}

// ---- volume: the keys move the Windows default, which is the monitor now
const MEU: GUID = GUID::from_u128(0x6b1c5a1e_0fa8_4c8e_9d63_71f0fa71f071);
enum Ev { Mudou { monitor: bool, vol: f32, mudo: bool }, Fim }
#[implement(IAudioEndpointVolumeCallback)]
struct Ouve { monitor: bool, tx: mpsc::Sender<Ev> }
impl IAudioEndpointVolumeCallback_Impl for Ouve_Impl {
    fn OnNotify(&self, p: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> { let d = unsafe { p.read_unaligned() }; if d.guidEventContext != MEU { let _ = self.tx.send(Ev::Mudou { monitor: self.monitor, vol: d.fMasterVolume, mudo: d.bMuted.as_bool() }); } Ok(()) }
}
/// Monitor and real output with the same volume; the monitor stays muted.
pub struct Espelho { tx: mpsc::Sender<Ev>, fio: Option<JoinHandle<()>> }
impl Drop for Espelho { fn drop(&mut self) { let _ = self.tx.send(Ev::Fim); if let Some(f) = self.fio.take() { let _ = f.join(); } } }
impl Espelho {
    pub fn novo(monitor: &str, real: &str) -> Self {
        let (tx, rx) = mpsc::channel();
        let (t, m, r) = (tx.clone(), monitor.to_string(), real.to_string());
        let (pronto, espera) = mpsc::channel();
        let fio = std::thread::Builder::new().name("volume".into()).spawn(move || { com(); if let Err(e) = Self::laco(&m, &r, t, rx, pronto) { log(format!("volume do monitor: {e}")) } }).ok();
        let _ = espera.recv_timeout(Duration::from_secs(2));                          // the gain is right before the first sound
        Self { tx, fio }
    }
    fn laco(m: &str, r: &str, tx: mpsc::Sender<Ev>, rx: mpsc::Receiver<Ev>, pronto: mpsc::Sender<()>) -> Result<()> {
        unsafe {
            let (mon, real) = (volume(m)?, volume(r)?);
            // never at the top: "volume up" there changes nothing and would look like the mute key
            let teto = |v: f32| v.min(0.98);
            let por = |v: f32| -> Result<()> { mon.SetMasterVolumeLevelScalar(teto(v), &MEU)?; mon.SetMute(true, &MEU)?; GANHO.por(if SEGUE.load(Relaxed) { 10f32.powf(-mon.GetMasterVolumeLevel()? / 20.).clamp(1., 5000.) } else { 1. }); Ok(()) };
            let (mut v, mut mexeu) = (real.GetMasterVolumeLevelScalar()?, None::<Instant>);
            mon.SetMute(true, &MEU)?;
            por(v)?;
            let _ = pronto.send(());
            let (cm, cr): (IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback) = (Ouve { monitor: true, tx: tx.clone() }.into(), Ouve { monitor: false, tx }.into());
            mon.RegisterControlChangeNotify(&cm)?;
            real.RegisterControlChangeNotify(&cr)?;
            while let Ok(Ev::Mudou { monitor, vol, mudo }) = rx.recv() {
                if monitor && !mudo { let _ = mon.SetMute(true, &MEU); }                                   // first of all: nobody hears the monitor
                let era = if monitor { teto(v) } else { v };
                let (mut vol, mut outro) = (vol, (vol - era).abs() > 0.004);
                // volume up also unmutes, told just before or just after the new volume: only an unmute alone is the mute key
                if monitor && !mudo && !outro { match rx.recv_timeout(Duration::from_millis(80)) { Ok(Ev::Mudou { monitor: true, vol: n, .. }) if (n - era).abs() > 0.004 => { let _ = mon.SetMute(true, &MEU); (vol, outro) = (n, true) } Ok(Ev::Fim) => break, _ => {} } }
                let _ = (|| {
                    if monitor {
                        if outro { (v, mexeu) = (vol, Some(Instant::now())); real.SetMasterVolumeLevelScalar(v, &MEU)?; if !mudo { real.SetMute(false, &MEU)? } por(v)? }
                        else if !mudo && mexeu.is_none_or(|t| t.elapsed().as_millis() > 300) { real.SetMute(!real.GetMute()?.as_bool(), &MEU)? }           // the mute key
                    } else if outro { v = vol; por(v)? }
                    Result::Ok(())
                })();
            }
            let _ = mon.UnregisterControlChangeNotify(&cm);
            let _ = real.UnregisterControlChangeNotify(&cr);
            Ok(())
        }
    }
}

// ---- games
/// Folders where stores put one folder per game.
const LOJAS: [&str; 12] = [r"\steamapps\common\", r"\epic games\", r"\riot games\", r"\xboxgames\", r"\gog galaxy\games\", r"\gog games\", r"\ea games\", r"\origin games\", r"\ubisoft game launcher\games\", r"\rockstar games\", r"\games\", r"\jogos\"];
const NAO_PASTA: [&str; 9] = ["launcher", "wallpaper_engine", "steamvr", "soundpad", "steamworks shared", "obs studio", "riot client", "voicemod", "social club"];
const NAO_EXE: [&str; 14] = ["launcher", "crash", "redist", "setup", "unins", "anticheat", "battleye", "beservice", "helper", "update", "install", "overlay", "webview", "cef"];
/// Fullscreen, but not games.
const NAO_JOGO: &[&str] = &["steam", "galaxyclient", "battle.net", "eadesktop", "upc", "ubisoftconnect", "playnite.fullscreenapp", "discord", "explorer", "chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "zen", "vlc", "mpv", "mpc-hc", "mpc-hc64", "mpc-be64", "potplayermini64", "wmplayer", "microsoft.media.player", "stremio", "plex", "kodi", "netflix", "disneyplus", "spotify", "applicationframehost", "obs64", "code", "devenv", "powerpnt", "acrobat", "acrord32", "photos", "mstsc", "vmware", "vmconnect", "virtualboxvm", "parsecd", "moonlight", "anydesk", "rustdesk", "teamviewer", "lockapp", "searchhost", "shellexperiencehost", "slideshow", "wallpaper64"];

/// Files that games carry next to the exe, wherever they are installed.
const PISTAS: [&str; 13] = ["steam_api64.dll", "steam_api.dll", "unityplayer.dll", "gameassembly.dll", "eossdk-win64-shipping.dll", "galaxy64.dll", "microsoftgame.config", "xaudio2_9redist.dll", "fmod.dll", "fmodex64.dll", "fmodex.dll", "bink2w64.dll", "d3d12\\d3d12core.dll"];
fn tem_pista(pasta: &str) -> bool { PISTAS.iter().any(|p| std::path::Path::new(pasta).join(p).exists()) }
/// Folder of the game an exe (lower case) belongs to; `sabidas` = learned ones.
fn raiz(exe: &str, sabidas: &Map<String, Value>, pista: impl Fn(&str) -> bool) -> Option<String> {
    let (pasta, arq) = exe.rsplit_once('\\')?;
    if NAO_EXE.iter().any(|n| arq.contains(n)) { return None }
    for l in LOJAS {
        let Some(i) = exe.find(l).map(|i| i + l.len()) else { continue };
        let Some(f) = exe[i..].find('\\') else { continue };
        if NAO_PASTA.contains(&&exe[i..i + f]) { return None }
        return Some(exe[..=i + f].into())
    }
    let p = format!("{pasta}\\");
    if sabidas.contains_key(&p) { return Some(p) }
    let nome = arq.strip_suffix(".exe").unwrap_or(arq);
    if exe.contains(r"\windows\") || NAO_JOGO.contains(&nome) { return None }
    (nome.ends_with("-shipping") || pista(pasta)).then_some(p)
}
fn sabidas() -> Map<String, Value> { base::estado("jogos71").as_object().cloned().unwrap_or_default() }
fn hoje() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400) }
/// A stereo game is tried again two weeks later: the user may have changed its sound options.
fn tentar(v: Option<&str>, hoje: u64) -> bool { v.and_then(|v| v.strip_prefix("nao")).is_none_or(|d| d.trim_start_matches(':').parse().is_ok_and(|d: u64| hoje.saturating_sub(d) >= 14)) }
/// "sim" = sends 7.1, "nao:<day>" = stereo only, "tentar" = seen in full screen.
fn anotar(r: &str, v: &str) { let mut m = sabidas(); m.insert(r.into(), v.into()); base::salvar("jogos71", Value::Object(m)) }

/// Program that covers a whole screen right now.
fn cheia() -> Option<u32> {
    unsafe {
        let h = GetForegroundWindow();
        let (mut r, mut i, mut pid) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }, 0);
        GetWindowRect(h, &mut r).ok()?;
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut i).ok().ok()?;
        GetWindowThreadProcessId(h, Some(&mut pid));
        (r == i.rcMonitor && pid != 0 && pid != std::process::id()).then_some(pid)
    }
}

struct Jogo { raiz: String, tela: String, /** it already had its sound open: stereo now says nothing about it */ tarde: bool, desde: Instant, abriu: Option<Instant>, sete: bool }
#[derive(Default)]
pub struct Jogos { vistos: HashMap<u32, (String, String, Option<String>)>, ignorados: HashSet<String>, /** outputs that failed the proof */ ruins: HashSet<String>, /** gone during this game */ perdidas: HashSet<String>, provadas: HashMap<String, bool>, /** devices when none served */ sem: Option<String>, jogo: Option<Jogo>, cheia: (u32, u32), pub espelho: Option<Espelho> }
impl Jogos { /** how often to look: quickly only until the game shows how it plays */ pub fn passo(&self) -> Duration { Duration::from_millis(if self.jogo.as_ref().is_some_and(|j| !j.sete) { 250 } else { 1000 }) } }

impl Motor {
    /// Every second: a game that opens takes the sound to the idle output, if possible before it opens its own; when it closes, all goes back.
    pub fn vigiar_jogos(&mut self) {
        if super::simulando() { return }
        let (ps, sab) = (processos(), sabidas());
        let g = &mut self.jogos;
        g.vistos.retain(|pid, v| ps.iter().any(|p| p.0 == *pid && p.2 == v.0));
        for (pid, _, x) in &ps {
            if g.vistos.contains_key(pid) { continue }
            let exe = arquivo_de(*pid).to_lowercase();
            let r = raiz(&exe, &sab, tem_pista);
            g.vistos.insert(*pid, (x.clone(), exe, r));
        }
        let vivas: HashSet<String> = g.vistos.values().filter_map(|v| v.2.clone()).collect();
        g.ignorados.retain(|r| vivas.contains(r));
        if vivas.is_empty() { g.perdidas.clear(); g.sem = None }
        let quer = SOM.d3.load(Relaxed);
        if let Some(j) = &mut g.jogo {
            let r = j.raiz.clone();
            // the output went away: the next one takes its place. Or the user turned the sound off
            if self.entrada.is_none() || !self.cabo.as_ref().is_some_and(Cabo::tela) { if self.direto.is_some() { g.perdidas.insert(j.tela.clone()); } return self.sair_da_tela() }
            if !vivas.contains(&r) { log("7.1 sem cabo: o jogo fechou"); return self.sair_da_tela() }
            if !quer { return self.sair_da_tela() }
            let ss = direto::sessoes_de(&self.cabo.as_ref().unwrap().tocar.id);
            PRONTO.store(ss.iter().any(|s| s.canais() > 2 && s.ativa()), Relaxed);
            let dele: Vec<u32> = ss.iter().filter(|s| s.ativa() && g.vistos.get(&s.pid).is_some_and(|v| v.2.as_ref() == Some(&r))).map(|s| s.canais()).collect();
            if !dele.is_empty() { j.abriu.get_or_insert_with(Instant::now); }
            if !j.sete && dele.iter().any(|c| *c > 2) { j.sete = true; anotar(&r, "sim"); log(format!("7.1 sem cabo: o jogo manda {} canais", dele.iter().max().unwrap())); self.aviso("O jogo está em 7.1.") }
            else if !j.sete && j.abriu.is_some_and(|t| t.elapsed().as_secs() >= 20) { 
                log("7.1 sem cabo: o jogo só manda estéreo");
                if !j.tarde { anotar(&r, &format!("nao:{}", hoje())) } else if sab.get(&r).and_then(Value::as_str) == Some("sim") { self.aviso("Para ouvir em 7.1, feche e abra o jogo.") }
                self.jogos.ignorados.insert(r); self.sair_da_tela();
                return
            }
            else if !j.sete && j.abriu.is_none() && j.desde.elapsed().as_secs() >= 180 { log("7.1 sem cabo: o jogo não abriu som"); g.ignorados.insert(r); return self.sair_da_tela() }
            if self.jogos.jogo.as_ref().is_some_and(|j| j.sete) { self.cuidar_da_reserva() }
            return
        }
        let (Some(_), Some(saida)) = (&self.direto, self.saida.as_ref().map(|s| s.id.clone())) else { return };
        if !quer { return }
        if let Some(r) = vivas.into_iter().find(|r| !g.ignorados.contains(r) && tentar(sab.get(r).and_then(Value::as_str), hoje())) && g.sem.as_ref().is_none_or(|s| *s != retrato(&saida)) { return self.entrar_na_tela(r, &saida) }
        // nothing says it is a game, but it fills the screen and has sound: from now on it is one
        let Some(pid) = cheia() else { g.cheia = (0, 0); return };
        g.cheia = if g.cheia.0 == pid { (pid, g.cheia.1 + 1) } else { (pid, 1) };
        if g.cheia.1 == 10 && let Some((x, exe, None)) = g.vistos.get(&pid) && !NAO_JOGO.iter().any(|n| n.eq_ignore_ascii_case(super::programa::base(x))) && !super::chamadas::e_chamada(x)
            && direto::sessoes_de(&saida).iter().chain(&super::abrigo::id().map(|a| direto::sessoes_de(&a)).unwrap_or_default()).any(|s| s.pid == pid && s.ativa()) && let Some((p, _)) = exe.rsplit_once('\\') { 
            let r = format!("{p}\\");
            log(format!("7.1 sem cabo: {x} parece jogo"));
            anotar(&r, "tentar");
            if let Some(v) = g.vistos.get_mut(&pid) { v.2 = Some(r) }
        }
    }
    /// Outputs that can stay muted for a game, best first.
    pub fn livres(&self, atual: &str) -> Vec<Ponta> {
        let g = &self.jogos;
        let mut ocupados: Vec<String> = MESA.fixos.lock().unwrap().iter().filter(|f| f.lado == "som").map(|f| f.aparelho.clone()).collect();
        ocupados.extend(copias::desvios(0));
        ocupados.extend(g.ruins.iter().chain(&g.perdidas).cloned());
        // the way of the mic: Stereo Mix hears the whole card
        if let Some(c) = &self.cabo_mic { ocupados.push(c.tocar.id.clone()); if c.placa() { ocupados.push(c.tocar.inter.clone()) } }
        const LUGAR: (u128, u32) = (0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c, 2);                 // same physical device
        let aqui = dado(atual, LUGAR.0, LUGAR.1);
        ordenar(&listar(true, LIGADO | DESLIGADO).unwrap_or_default(), atual, &ocupados, &base::textos(&base::estado("saidaHist")), |p| {
            let via = dado(&p.id, 0xa45c254e_df1c_4efd_8020_67d146a850e0, 24);
            let n = nota(&dado(&p.id, 0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e, 0), &via, &p.inter)?;
            let junto = (via.starts_with("USB") || via.starts_with("BTH")) && !aqui.is_empty() && dado(&p.id, LUGAR.0, LUGAR.1) == aqui;
            (!junto && !e_padrao(&p.id) && !(p.estado == LIGADO && direto::sessoes_de(&p.id).iter().any(|s| s.ativa()))).then_some(n)
        })
    }
    /// The first output that really works, ready.
    fn arrumar(&mut self, saida: &str) -> Option<(Ponta, bool)> {
        for p in self.livres(saida).into_iter().take(5) {
            let r = if p.estado == LIGADO || self.acordar_saida(&p) { preparar(&p.id, saida, self.jogos.provadas.get(&p.id).copied()) } else { Err(Error::new(E_FAIL, "o Windows não ligou")) };
            match r {
                Ok(s) => { self.jogos.provadas.insert(p.id.clone(), s); return Some((p, s)) }
                Err(e) => { log(format!("7.1 sem cabo: {} não serve: {e}", p.nome)); restaurar(); self.desligar_lado(&p.id); self.jogos.ruins.insert(p.id); }
            }
        }
        None
    }
    /// Keeps a spare ready while a 7.1 game runs.
    fn cuidar_da_reserva(&mut self) {
        let Some(saida) = self.saida.as_ref().map(|s| s.id.clone()) else { return };
        if let Some(r) = reserva() {
            if listar(true, LIGADO).is_ok_and(|l| !l.iter().any(|p| p.id == r)) { self.jogos.perdidas.insert(r); *RESERVA.lock().unwrap() = None; self.jogos.sem = None }
            return
        }
        if self.jogos.sem.as_ref().is_some_and(|s| *s == retrato(&saida)) { return }
        match self.arrumar(&saida) {
            Some((p, s)) => { log(format!("7.1 sem cabo: {} fica de reserva", p.nome)); *RESERVA.lock().unwrap() = Some((p.id, s)); self.jogos.sem = None }
            None => self.jogos.sem = Some(retrato(&saida)),
        }
    }
    /// The output in use is gone: the spare is in its place.
    pub fn trocou_de_tela(&mut self, nova: &str) { if let Some(j) = &mut self.jogos.jogo { let velha = std::mem::replace(&mut j.tela, nova.into()); self.jogos.perdidas.insert(velha); } self.jogos.sem = None }
    /// The user picked the spare to listen to: it goes back to normal.
    pub fn largar_reserva(&mut self, so: Option<&str>) {
        let Some(r) = reserva().filter(|r| so.is_none_or(|s| s == r)) else { return };
        *RESERVA.lock().unwrap() = None;
        nao_limpa(&r);
        restaurar();
        if so.is_none() { self.desligar_lado(&r) }
    }
    fn entrar_na_tela(&mut self, r: String, saida: &str) {
        self.largar_abrigo();                                 // there every program already plays whole
        let g = &self.jogos;
        let tarde = direto::sessoes_de(saida).iter().any(|s| g.vistos.get(&s.pid).is_some_and(|v| v.2.as_ref() == Some(&r)));
        let Some((m, s)) = self.arrumar(saida) else { log("7.1 sem cabo: nenhuma saída sem uso serve agora"); self.jogos.sem = Some(retrato(saida)); return };
        log(format!("7.1 sem cabo: um jogo {}, o som passa por {}", if tarde { "já estava aberto" } else { "abriu" }, m.nome));
        assumir(&m.id, s);
        self.fechar_som();
        self.jogos.jogo = Some(Jogo { raiz: r, tela: m.id.clone(), tarde, desde: Instant::now(), abriu: None, sete: false });
        if !self.ligar(true) || !self.cabo.as_ref().is_some_and(Cabo::tela) { self.jogos.ruins.insert(m.id); self.fechar_som(); self.sair_da_tela(); if self.direto.is_none() { self.ligar(true); } }
    }
    /// Windows back on the real output first, the idle one as it was after that.
    fn sair_da_tela(&mut self) {
        let tela = self.jogos.jogo.take().map(|j| j.tela);
        if let Some(t) = &tela { nao_limpa(t) }
        let tocava = self.entrada.is_some() && self.cabo.as_ref().is_some_and(Cabo::tela);
        if tocava { self.fechar_som(); GUARDA_SOM.devolver(); }
        if em_uso() { soltar() }
        self.jogos.espelho = None;
        self.largar_reserva(None);
        restaurar();
        if let Some(t) = tela { self.desligar_lado(&t) }
        if tocava { self.ligar(true); }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    fn p(nome: &str, padrao: bool) -> Ponta { Ponta { id: nome.into(), nome: nome.into(), inter: "AMD".into(), saida: true, estado: LIGADO, padrao } }
    /// Reads this PC, changes nothing.
    #[test] fn saidas_deste_pc() {
        for p in listar(true, LIGADO | DESLIGADO).unwrap() {
            let (f, v) = (dado(&p.id, 0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e, 0), dado(&p.id, 0xa45c254e_df1c_4efd_8020_67d146a850e0, 24));
            println!("{} | estado {} | forma {f} via {v} | nota {:?} | lugar {}", p.nome, p.estado, nota(&f, &v, &p.inter), dado(&p.id, 0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c, 2));
        }
    }
    #[test] fn escolhe_a_saida_parada() {
        let d = |nome: &str, e: u32| Ponta { estado: e, ..p(nome, false) };
        let v = [p("JBL", true), d("USB", 1), d("Tela A", 1), d("Tela B", 1), d("Tela C", 2), d("Dona", 1)];
        let n = |p: &Ponta| if p.nome.starts_with("Tela") { Some(0) } else if p.nome == "Dona" { None } else { Some(4) };
        let e = |atual: &str, oc: &[&str], us: &[&str]| { let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>(); ordenar(&v, atual, &s(oc), &s(us), n).into_iter().map(|p| p.nome).collect::<Vec<_>>() };
        assert_eq!(e("JBL", &[], &["Tela A"]), ["Tela B", "Tela A", "USB", "Tela C"]);           // the ones that are on come first, never the default
        assert_eq!(e("Tela B", &["Tela A"], &[]), ["USB", "Tela C"]);
        assert!(e("JBL", &["AMD"], &[]).is_empty());                                             // the whole card is busy with the mic
    }
    #[test] fn nota_de_cada_tipo() {
        let l = [("9", "HDAUDIO", "AMD High Definition Audio Device"), ("8", "HDAUDIO", "Realtek(R) Audio"), ("1", "ROOT", "Steam Streaming Speakers"), ("1", "HDAUDIO", "Realtek(R) Audio"), ("1", "USB", "VK S1"), ("1", "ROOT", "VB-Audio Virtual Cable"), ("1", "BTHENUM", "JBL Flip 7")];
        assert_eq!(l.map(|(f, v, i)| nota(f, v, i).unwrap()), [0, 1, 2, 3, 4, 5, 6]);
        for (v, i) in [("BTHHFENUM", "JBL"), ("ROOT", "VB-Audio Voicemeeter VAIO"), ("ROOT", "SteelSeries Sonar Virtual Audio Device")] { assert_eq!(nota("1", v, i), None) }
    }
    #[test] fn prova_do_volume() {
        assert_eq!(segue(0.03, 0.005, 0.17), Some(true));
        assert_eq!(segue(0.03, 0.03, 0.17), Some(false));                                        // compensating here would be far too loud
        assert_eq!(segue(0., 0., 0.17), None);
        assert_eq!(segue(0.03, 0.0001, 0.17), None);
    }
    #[test] fn jogo_estereo_volta_a_ser_tentado() {
        assert_eq!([None, Some("sim"), Some("tentar"), Some("nao:100"), Some("nao:80"), Some("nao")].map(|v| tentar(v, 100)), [true, true, true, false, true, false]);
    }
    #[test] fn reconhece_jogo_pela_pasta() {
        let m = Map::from_iter([(r"d:\meus\jogo x\".to_string(), Value::from("tentar"))]);
        let r = |s: &str| raiz(s, &m, |p| p == r"e:\coisas\solto");
        assert_eq!(r(r"e:\coisas\solto\a.exe").as_deref(), Some(r"e:\coisas\solto\"));                     // the files next to it say so
        assert_eq!(r(r"e:\x\binaries\win64\x-win64-shipping.exe").as_deref(), Some(r"e:\x\binaries\win64\"));
        assert_eq!(r(r"e:\coisas\solto\steam.exe"), None);
        assert_eq!(r(r"c:\steam\steamapps\common\half-life\bin\win64\hl.exe").as_deref(), Some(r"c:\steam\steamapps\common\half-life\"));
        assert_eq!(r(r"d:\meus\jogo x\x.exe").as_deref(), Some(r"d:\meus\jogo x\"));
        for n in [r"c:\steam\steamapps\common\wallpaper_engine\wallpaper64.exe", r"c:\program files\epic games\launcher\portal\binaries\win64\epic.exe", r"c:\steam\steamapps\common\jogo\crashhandler.exe", r"c:\windows\explorer.exe", r"d:\games\solto.exe", ""] { assert_eq!(r(n), None, "{n}") }
    }
}
