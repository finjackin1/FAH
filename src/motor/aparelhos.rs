//! Windows sound devices: list, find by name (ids change), default device with a guard file, per-program device, formats.
use crate::base;
use serde_json::json;
use std::{path::PathBuf, ptr::null_mut, sync::Mutex};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::{PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName},
        Foundation::PROPERTYKEY,
        Media::Audio::*,
        System::{Com::*, WinRT::RoGetActivationFactory},
        UI::Shell::PropertiesSystem::IPropertyStore,
    },
    core::{GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, PCWSTR, Result, interface},
};

/// COM on this thread (free threaded; the window thread already has its own kind).
pub fn com() { thread_local!(static C: () = unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }); C.with(|_| ()) }
pub fn enumerador() -> Result<IMMDeviceEnumerator> { com(); unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } }
pub fn abrir(id: &str) -> Result<IMMDevice> { unsafe { enumerador()?.GetDevice(&HSTRING::from(id)) } }
fn fluxo(saida: bool) -> EDataFlow { if saida { eRender } else { eCapture } }

/// One endpoint. `inter` = driver name, the same for both sides of a cable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ponta { pub id: String, pub nome: String, pub inter: String, pub saida: bool, pub estado: u32, pub padrao: bool }
pub const LIGADO: u32 = DEVICE_STATE_ACTIVE.0;
pub const DESLIGADO: u32 = DEVICE_STATE_DISABLED.0;
impl Ponta {
    pub fn cabo(&self) -> bool { super::cabos::familia(&self.inter).is_some() || super::placa::minha(&self.id) || super::tela::ativa(&self.id) }
    /// "Line 1 (Virtual Audio Cable)" -> "Line 1"
    pub fn desc(&self) -> &str { self.nome.strip_suffix(')').and_then(|n| n.strip_suffix(self.inter.as_str())).and_then(|n| n.strip_suffix('(')).map_or(self.nome.as_str(), str::trim) }
}

pub fn id_de(d: &IMMDevice) -> Result<String> { unsafe { let p = d.GetId()?; let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); Ok(s) } }
fn propriedade(p: &IPropertyStore, k: &PROPERTYKEY) -> String { unsafe { p.GetValue(k) }.map(|v| v.to_string().replace(['\r', '\n'], " ").trim().to_string()).unwrap_or_default() }

pub fn listar(saida: bool, estados: u32) -> Result<Vec<Ponta>> {
    unsafe {
        let en = enumerador()?;
        let pad = en.GetDefaultAudioEndpoint(fluxo(saida), eMultimedia).and_then(|d| id_de(&d)).unwrap_or_default();
        let c = en.EnumAudioEndpoints(fluxo(saida), DEVICE_STATE(estados))?;
        let mut v = Vec::new();
        for i in 0..c.GetCount()? {
            let Ok(d) = c.Item(i) else { continue };
            let (Ok(id), Ok(p)) = (id_de(&d), d.OpenPropertyStore(STGM_READ)) else { continue };
            let nome = propriedade(&p, &PKEY_Device_FriendlyName);
            if nome.contains("Hands-Free") { continue }
            v.push(Ponta { padrao: id == pad, inter: propriedade(&p, &PKEY_DeviceInterface_FriendlyName), id, nome, saida, estado: d.GetState().map_or(0, |s| s.0) });
        }
        Ok(v)
    }
}
/// Real devices plugged in now (no cables).
pub fn reais(saida: bool) -> Result<Vec<Ponta>> { Ok(listar(saida, LIGADO)?.into_iter().filter(|p| !p.cabo()).collect()) }
/// Same device for the marks on screen: Windows may add "2- " or a suffix to the name.
pub fn mesmo(nome: &str, alvo: &str) -> bool { !alvo.is_empty() && !nome.is_empty() && (nome == alvo || alvo.starts_with(nome) || nome.starts_with(alvo)) }

// ---- undocumented but stable interfaces, the ones EarTrumpet, SoundSwitch and the Sound panel use
const POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
pub unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, d: PCWSTR, f: *mut *mut WAVEFORMATEX) -> HRESULT;
    fn GetDeviceFormat(&self, d: PCWSTR, pad: i32, f: *mut *mut WAVEFORMATEX) -> HRESULT;
    fn ResetDeviceFormat(&self, d: PCWSTR) -> HRESULT;
    pub fn SetDeviceFormat(&self, d: PCWSTR, aparelho: *const u8, mistura: *const u8) -> HRESULT;
    fn GetProcessingPeriod(&self, d: PCWSTR, pad: i32, a: *mut i64, b: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, d: PCWSTR, a: *const i64) -> HRESULT;
    fn GetShareMode(&self, d: PCWSTR, m: *mut u8) -> HRESULT;
    fn SetShareMode(&self, d: PCWSTR, m: *const u8) -> HRESULT;
    fn GetPropertyValue(&self, d: PCWSTR, fx: i32, k: *const u8, v: *mut u8) -> HRESULT;
    pub fn SetPropertyValue(&self, d: PCWSTR, fx: i32, k: *const u8, v: *const u8) -> HRESULT;
    fn SetDefaultEndpoint(&self, d: PCWSTR, papel: i32) -> HRESULT;
    fn SetEndpointVisibility(&self, d: PCWSTR, v: i32) -> HRESULT;
}
pub fn politica() -> Result<IPolicyConfig> { com(); unsafe { CoCreateInstance(&POLICY, None, CLSCTX_ALL) } }

#[interface("ab3d4648-e242-459f-b02f-541c70306324")]
unsafe trait IPorPrograma: IUnknown {
    // IInspectable (3) + 19 slots not used here
    fn v0(&self); fn v1(&self); fn v2(&self); fn v3(&self); fn v4(&self); fn v5(&self); fn v6(&self); fn v7(&self); fn v8(&self); fn v9(&self); fn v10(&self);
    fn v11(&self); fn v12(&self); fn v13(&self); fn v14(&self); fn v15(&self); fn v16(&self); fn v17(&self); fn v18(&self); fn v19(&self); fn v20(&self); fn v21(&self);
    fn SetPersisted(&self, pid: u32, fluxo: i32, papel: i32, id: *mut core::ffi::c_void) -> HRESULT;
}
/// Default device of one program (Settings > Sound > Volume mixer); None = follows Windows again.
pub fn prender(pid: u32, saida: bool, id: Option<&str>) -> Result<()> {
    if simulado(saida).is_some() { return Ok(()) }
    com();
    unsafe {
        let f: IPorPrograma = RoGetActivationFactory(&HSTRING::from("Windows.Media.Internal.AudioPolicyConfig"))?;
        let h = HSTRING::from(id.map_or(String::new(), |id| format!(r"\\?\SWD#MMDEVAPI#{id}#{}", if saida { "{e6327cad-dcec-4949-ae8a-991e976a79d2}" } else { "{2eef81be-33fa-4800-9670-1cd474972c3f}" })));
        for papel in 0..3 { f.SetPersisted(pid, !saida as i32, papel, std::mem::transmute_copy(&h)).ok()? }
        Ok(())
    }
}

/// The part of the name before the "(driver)".
pub const DESC: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 2 };
/// New name of a device, like in the Sound panel.
pub fn renomear(id: &str, nome: &str) -> Result<()> {
    #[repr(C)] struct Pv { vt: u16, r: [u16; 3], p: *const u16, x: u64 }
    let n = HSTRING::from(nome);
    let v = Pv { vt: 31, r: [0; 3], p: n.as_ptr(), x: 0 };                       // VT_LPWSTR
    unsafe { politica()?.SetPropertyValue(PCWSTR(HSTRING::from(id).as_ptr()), 0, &DESC as *const _ as _, &v as *const _ as _).ok() }
}

/// Endpoint on / off, like "Disable" in the Sound panel.
pub fn visivel(id: &str, v: bool) -> Result<()> { if simulado(true).is_some() { return Ok(()) } unsafe { politica()?.SetEndpointVisibility(PCWSTR(HSTRING::from(id).as_ptr()), v as i32).ok() } }

// ---- Windows default. FAH_SIMULAR_PADRAO=<file> (tests): reads and writes that file, Windows untouched.
pub fn simulado(saida: bool) -> Option<PathBuf> { std::env::var_os("FAH_SIMULAR_PADRAO").map(|f| { let mut f = f; if !saida { f.push(".mic") } f.into() }) }
pub fn padrao_papel(saida: bool, papel: i32) -> Option<String> {
    if let Some(f) = simulado(saida) { return std::fs::read_to_string(f).ok() }
    unsafe { enumerador().ok()?.GetDefaultAudioEndpoint(fluxo(saida), ERole(papel)).ok().and_then(|d| id_de(&d).ok()) }
}
pub fn padrao(saida: bool) -> Option<String> { padrao_papel(saida, 1) }
/// Discord and others follow the "communications" default, not the main one.
/// A monitor standing in for a cable takes the main roles only: calls stay on the real output.
fn papeis(id: &str) -> std::ops::Range<i32> { if super::tela::ativa(id) { 0..2 } else { 0..3 } }
pub fn todos_em(id: &str, saida: bool) -> bool { papeis(id).all(|p| padrao_papel(saida, p).is_none_or(|x| x == id)) }
pub fn definir_papel(id: &str, saida: bool, papel: i32) -> Result<()> {
    if let Some(f) = simulado(saida) { if papel == 1 { let _ = std::fs::write(f, id); } return Ok(()) }
    unsafe { politica()?.SetDefaultEndpoint(PCWSTR(HSTRING::from(id).as_ptr()), papel).ok() }
}
pub fn definir(id: &str, saida: bool) -> Result<()> { for p in papeis(id) { definir_papel(id, saida, p)? } Ok(()) }
pub fn e_padrao(id: &str) -> bool { (0..3).any(|p| [true, false].iter().any(|s| padrao_papel(*s, p).as_deref() == Some(id))) }

/// What the Windows default was before FAH, on disk: given back on exit, by the guardian after a crash, or at the next start.
pub struct Guarda { arq: &'static str, saida: bool, trava: Mutex<()> }
pub static GUARDA_SOM: Guarda = Guarda { arq: "padrao-original.json", saida: true, trava: Mutex::new(()) };
pub static GUARDA_MIC: Guarda = Guarda { arq: "padrao-mic-original.json", saida: false, trava: Mutex::new(()) };
impl Guarda {
    fn lado(&self) -> &'static str { if self.saida { "som" } else { "microfone" } }
    pub fn pendente(&self) -> bool { base::dados(self.arq).exists() }
    /// Puts Windows on the cable; the first time, writes down each role as it was. `real` = goes there when a role was already on
    /// the cable (a cable must never stay as the user's default).
    pub fn trocar(&self, id: &str, real: Option<&str>) -> Result<()> {
        let _t = self.trava.lock();
        let papeis: Vec<Option<String>> = (0..3).map(|p| match padrao_papel(self.saida, p) { Some(o) if o != id || real.is_none() => Some(o), _ => real.map(str::to_string) }).collect();
        if !self.pendente() && papeis.iter().any(Option::is_some) {
            let um = papeis[1].clone().or_else(|| papeis.iter().flatten().next().cloned());
            let _ = base::gravar(&base::dados(self.arq), &json!({ "saida": um, "papeis": papeis }).to_string());
        }
        if padrao(self.saida).as_deref() != Some(id) || !todos_em(id, self.saida) { definir(id, self.saida)? }
        Ok(())
    }
    /// The user picked another device while FAH runs: exit goes back to this one.
    pub fn novo_original(&self, id: &str) {
        let _t = self.trava.lock();
        if self.pendente() { let _ = base::gravar(&base::dados(self.arq), &json!({ "saida": id, "papeis": [Some(id.to_string()), Some(id.to_string()), if super::tela::em_uso() { padrao_papel(self.saida, 2) } else { Some(id.to_string()) }] }).to_string()); }
    }
    pub fn devolver(&self) -> bool {
        let _t = self.trava.lock();
        if !self.pendente() { return false }
        let arq = base::dados(self.arq);
        if let Some(r) = base::ler_json(&arq) {
            let (mut tentou, mut voltou) = (0, 0);
            for p in [0usize, 2, 1] {                       // main role last: the one most programs follow
                let Some(id) = r["papeis"].get(p).unwrap_or(&r["saida"]).as_str().filter(|s| !s.is_empty()) else { continue };
                tentou += 1;
                match definir_papel(id, self.saida, p as i32) { Ok(_) => voltou += 1, Err(e) => base::log(format!("padrão {} papel {p} não voltou: {e}", self.lado())) }
            }
            if tentou > 0 && voltou == 0 { return false }   // sound service down: the file stays for the next try
        }
        let _ = std::fs::remove_file(arq);
        true
    }
}

// ---- device format (Settings > Sound > device > Format)
/// WAVEFORMATEXTENSIBLE, 40 bytes. bits = container; validos = bits used.
pub fn formato(canais: u16, mascara: u32, flutua: bool, bits: u16, taxa: u32, validos: u16) -> [u8; 40] {
    let mut b = [0u8; 40];
    let mut o = 0;
    let mut por = |x: &[u8]| { b[o..o + x.len()].copy_from_slice(x); o += x.len() };
    let bloco = canais * bits / 8;
    por(&0xFFFEu16.to_le_bytes()); por(&canais.to_le_bytes()); por(&taxa.to_le_bytes()); por(&(taxa * bloco as u32).to_le_bytes()); por(&bloco.to_le_bytes()); por(&bits.to_le_bytes());
    por(&22u16.to_le_bytes()); por(&validos.to_le_bytes()); por(&mascara.to_le_bytes());
    por(&[if flutua { 3 } else { 1 }, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
    b
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Formato { pub bits: u16, pub taxa: u32, pub canais: u16 }

fn formato_de(id: &str) -> Option<(Formato, u32)> {
    unsafe {
        let mut p = null_mut();
        if politica().ok()?.GetDeviceFormat(PCWSTR(HSTRING::from(id).as_ptr()), 0, &mut p).is_err() || p.is_null() { return None }
        let w = p.read_unaligned();
        let ext = (w.wFormatTag == 0xFFFE && w.cbSize >= 22).then(|| (p as *const WAVEFORMATEXTENSIBLE).read_unaligned());
        CoTaskMemFree(Some(p as _));
        let v = ext.map_or(w.wBitsPerSample, |e| { let v = e.Samples.wValidBitsPerSample; if v > 0 { v } else { w.wBitsPerSample } });
        Some((Formato { bits: v, taxa: w.nSamplesPerSec, canais: w.nChannels }, ext.map_or(if w.nChannels == 1 { 4 } else { 3 }, |e| e.dwChannelMask)))
    }
}
pub fn formato_atual(id: &str) -> Option<Formato> { formato_de(id).map(|f| f.0) }

/// Container the driver takes for these bits and rate.
fn largura(ac: &IAudioClient, canais: u16, mascara: u32, taxa: u32, bits: u16) -> Option<u16> {
    let tentar: &[u16] = match bits { 16 => &[16], 24 => &[24, 32], _ => &[32] };
    tentar.iter().copied().find(|&c| unsafe { ac.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, formato(canais, mascara, false, c, taxa, bits).as_ptr() as _, None).is_ok() })
}
/// What the driver accepts with the same channels (slow: about 40 questions).
pub fn formatos(id: &str) -> Vec<Formato> {
    let (Some((a, m)), Ok(ac)) = (formato_de(id), abrir(id).and_then(|d| unsafe { d.Activate::<IAudioClient>(CLSCTX_ALL, None) })) else { return vec![] };
    let mut v = Vec::new();
    for taxa in [8000, 11025, 16000, 22050, 32000, 44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000] {
        for bits in [16, 24, 32] { if largura(&ac, a.canais, m, taxa, bits).is_some() { v.push(Formato { bits, taxa, canais: a.canais }) } }
    }
    v
}
pub fn definir_formato(id: &str, bits: u16, taxa: u32) -> Result<()> {
    let nao = || windows::core::Error::from_hresult(AUDCLNT_E_UNSUPPORTED_FORMAT);
    let (a, m) = formato_de(id).ok_or_else(nao)?;
    let ac: IAudioClient = unsafe { abrir(id)?.Activate(CLSCTX_ALL, None)? };
    let c = largura(&ac, a.canais, m, taxa, bits).ok_or_else(nao)?;
    drop(ac);
    if simulado(true).is_some() { return Ok(()) }
    unsafe { politica()?.SetDeviceFormat(PCWSTR(HSTRING::from(id).as_ptr()), formato(a.canais, m, false, c, taxa, bits).as_ptr(), formato(a.canais, m, true, 32, taxa, 32).as_ptr()).ok() }
}

/// Plain sentence for a known cause; the raw error only goes to the log.
pub fn amigo(e: &windows::core::Error, mic: bool) -> Option<&'static str> {
    Some(match e.code() {
        AUDCLNT_E_DEVICE_IN_USE | AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => "Outro programa está usando esse aparelho em modo exclusivo.",
        AUDCLNT_E_UNSUPPORTED_FORMAT => "Esse aparelho usa um formato que o FAH não aceita.",
        windows::Win32::Foundation::E_ACCESSDENIED if mic => "O Windows bloqueou o microfone. Abra Configurações > Privacidade > Microfone e permita apps da área de trabalho.",
        _ => return None,
    })
}

#[cfg(test)]
mod testes {
    use super::*;
    /// Only reads this PC.
    #[test] fn le_os_aparelhos_deste_pc() {
        let v = [listar(true, LIGADO | DESLIGADO).unwrap(), listar(false, LIGADO | DESLIGADO).unwrap()].concat();
        for p in &v { println!("{} {} estado {} padrao {} cabo {:?} {:?}", if p.saida { "S" } else { "E" }, p.nome, p.estado, p.padrao, super::super::cabos::familia(&p.inter), formato_atual(&p.id)) }
        assert!(v.iter().any(|p| p.padrao && p.saida));
    }
    #[test] fn formato_em_bytes() { let f = formato(8, 0x63F, false, 32, 48000, 32); assert_eq!((f[2], u32::from_le_bytes(f[8..12].try_into().unwrap()), f[12], f[20], f[21], f[24]), (8, 1536000, 32, 0x3F, 6, 1)) }
}
