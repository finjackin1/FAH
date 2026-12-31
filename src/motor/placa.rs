//! Clean mic without a virtual cable: the sound card's own "Stereo Mix" records what the card plays. FAH plays the voice on an output with
//! nothing plugged in (Windows refuses it, the driver does not: kernel streaming, WaveRT pin) and programs record from Stereo Mix.
//! Only while no output of that card is plugged in: with one, the voice would be heard in it and the PC sound would enter the mic.
use super::{aparelhos::{DESLIGADO, LIGADO, Ponta, abrir, formato, listar, simulado}, cabos::{Achado, Cabo, Estado}, fluxo::{Entrada, Escutas, TAXA}};
use crate::base::log;
use std::{sync::{Mutex, atomic::{AtomicBool, Ordering::*, fence}}, time::Duration};
use windows::{
    Win32::{
        Foundation::{CloseHandle, E_FAIL, GENERIC_READ, GENERIC_WRITE, HANDLE, PROPERTYKEY},
        Media::Audio::{DEVICE_STATE_UNPLUGGED, Endpoints::IAudioEndpointVolume}, Media::KernelStreaming::{KSPIN_CONNECT, KsCreatePin},
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        System::{Com::{CLSCTX_ALL, STGM_READ}, IO::DeviceIoControl},
    },
    core::{Error, GUID, HSTRING, Result},
};

pub const MARCA: &str = "Mixagem estéreo";
const SEM_PLUGUE: u32 = DEVICE_STATE_UNPLUGGED.0;
/// The card did not pass the sound this time: not tried again until FAH opens again.
pub static FALHOU: AtomicBool = AtomicBool::new(false);
/// Stereo Mix FAH took: from now on a cable, never a real mic.
static MINHA: Mutex<String> = Mutex::new(String::new());
pub fn minha(id: &str) -> bool { let m = MINHA.lock().unwrap(); !m.is_empty() && *m == id }

pub fn mixagem(p: &Ponta) -> bool { let d = p.desc().to_lowercase(); !p.saida && ["mixagem est", "stereo mix", "stereomix", "mezcla est", "mixage st", "missaggio stereo", "what u hear", "wave out mix"].iter().any(|n| d.starts_with(n)) }
/// Pure choice, tested without Windows.
pub fn escolher(v: &[Ponta]) -> Achado {
    for m in v.iter().filter(|p| mixagem(p) && (p.estado == LIGADO || p.estado == DESLIGADO)) {
        let saidas: Vec<&Ponta> = v.iter().filter(|p| p.saida && p.inter == m.inter).collect();
        if saidas.iter().any(|p| p.estado == LIGADO) { continue }
        let Some(s) = saidas.into_iter().find(|p| p.estado == SEM_PLUGUE) else { continue };
        if m.estado == DESLIGADO { return Achado { estado: Estado::Desativado, marca: Some(MARCA), ids: vec![m.id.clone()], desligados: vec![m.nome.clone()], ..Default::default() } }
        return Achado { estado: Estado::Achou, marca: Some(MARCA), cabo: Some(Cabo { marca: MARCA, tocar: s.clone(), captar: m.clone(), loopback: false }), ..Default::default() }
    }
    Achado::default()
}
pub fn detectar(v: &[Ponta]) -> Achado {
    if FALHOU.load(Relaxed) || simulado(true).is_some() { return Achado::default() }
    let a = escolher(v);
    if let Some(id) = a.cabo.as_ref().map(|c| &c.captar.id).or(a.ids.first()) { *MINHA.lock().unwrap() = id.clone() }
    a
}

/// Driver path of an endpoint: "{2}.\\?\hdaudio#...\rearlineoutwave3".
fn caminho(id: &str) -> Option<String> {
    let k = PROPERTYKEY { fmtid: GUID::from_u128(0x233164c8_1b2c_4c7d_bc68_b671687a2567), pid: 1 };
    let s = unsafe { abrir(id).ok()?.OpenPropertyStore(STGM_READ).ok()?.GetValue(&k).ok()? }.to_string();
    s.find(r"\\?\").map(|i| s[i..].to_string())
}

const CONEXAO: u128 = 0x1d58c920_ac9b_11cf_a5d6_28db04c10000;
const RT: u128 = 0xa855a48c_2f78_4729_9051_1968746b9eef;
const AUDIO: u128 = 0x45ffaaa0_6e1b_11d0_bcf2_444553540000;
const PINO: u128 = 0x8c134960_51ad_11cf_878a_94f801c10000;
fn guid(g: u128) -> [u8; 16] { let g = GUID::from_u128(g); let mut b = [0; 16]; b[..4].copy_from_slice(&g.data1.to_le_bytes()); b[4..6].copy_from_slice(&g.data2.to_le_bytes()); b[6..8].copy_from_slice(&g.data3.to_le_bytes()); b[8..].copy_from_slice(&g.data4); b }
fn n(v: &[u32]) -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() }
struct Alca(HANDLE);
impl Drop for Alca { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
impl Alca {
    /// Kernel streaming property: fl 1 = get, 2 = set.
    fn pedir(&self, grupo: u128, id: u32, fl: u32, mais: &[u8], o: &mut [u8]) -> Result<()> {
        let e = [&guid(grupo)[..], &n(&[id, fl]), mais].concat();
        unsafe { DeviceIoControl(self.0, 0x2F0003, Some(e.as_ptr() as _), e.len() as u32, Some(o.as_mut_ptr() as _), o.len() as u32, Some(&mut 0), None) }
    }
}

/// Playing pin: a ring the card reads by itself, 48 kHz 16 bits stereo. The pin closes before its filter.
pub struct Pino { pino: Alca, _filtro: Alca, buf: *mut i16, pub quadros: usize }
impl Pino {
    pub fn abrir(caminho: &str) -> Result<Self> {
        let falta = |t: &str| Error::new(E_FAIL, t);
        unsafe {
            let f = Alca(CreateFileW(&HSTRING::from(caminho), GENERIC_READ.0 | GENERIC_WRITE.0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)?);
            let mut o = [0; 4];
            f.pedir(PINO, 1, 1, &n(&[0, 0]), &mut o)?;
            let mut ler = |p: u32, id: u32| f.pedir(PINO, id, 1, &n(&[p, 0]), &mut o).map_or(0, |_| u32::from_le_bytes(o));
            let total = ler(0, 1);
            let p = (0..total).find(|p| ler(*p, 2) == 1 && matches!(ler(*p, 7), 1 | 3)).ok_or(falta("a placa não tem pino de som"))?;      // sound goes in, opened by programs
            let c = [&guid(0x1a8766a0_62ce_11cf_a5d6_28db04c10000)[..], &n(&[1, 0]), &guid(0x4747b320_62ce_11cf_a5d6_28db04c10000), &n(&[0, 0, p, 0, 0, 0, 0x4000_0000, 1]),      // looped, normal priority
                &n(&[104, 0, 4, 0]), &guid(0x73647561_0000_0010_8000_00aa00389b71), &guid(0x00000001_0000_0010_8000_00aa00389b71), &guid(0x05589f81_c356_11ce_bf01_00aa0055595a), &formato(2, 3, false, 16, TAXA as u32, 16)].concat();
            let c: Vec<u64> = c.chunks(8).map(|b| { let mut x = [0; 8]; x[..b.len()].copy_from_slice(b); u64::from_le_bytes(x) }).collect();       // 8 byte aligned
            let mut h = HANDLE::default();
            let e = KsCreatePin(f.0, c.as_ptr() as *const KSPIN_CONNECT, GENERIC_READ.0 | GENERIC_WRITE.0, &mut h);
            if e != 0 { return Err(Error::from_hresult(windows::core::HRESULT::from_win32(e))) }
            let pino = Alca(h);
            let mut b = [0; 16];
            pino.pedir(RT, 1, 1, &n(&[0, 0, 16384, 0]), &mut b)?;
            let (buf, quadros) = (u64::from_le_bytes(b[..8].try_into().unwrap()) as *mut i16, u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize / 4);
            if buf.is_null() || quadros < 1024 { return Err(falta("a placa não deu o espaço do som")) }
            let r = Self { pino, _filtro: f, buf, quadros };
            r.escrever(0, &vec![0.; quadros * 2]);
            Ok(r)
        }
    }
    fn estado(&self, e: u32) -> Result<()> { self.pino.pedir(CONEXAO, 0, 2, &[], &mut e.to_le_bytes()) }
    pub fn tocar(&self) -> Result<()> { (1..=3).try_for_each(|e| self.estado(e)) }
    /// Frame the card is playing now.
    pub fn lugar(&self) -> Result<usize> { let mut o = [0; 16]; self.pino.pedir(AUDIO, 5, 1, &[], &mut o)?; Ok(u64::from_le_bytes(o[..8].try_into().unwrap()) as usize / 4 % self.quadros) }
    pub fn escrever(&self, de: usize, lr: &[f32]) {
        for (i, x) in lr.iter().enumerate() { unsafe { self.buf.add((de * 2 + i) % (self.quadros * 2)).write_volatile((x.clamp(-1., 1.) * 32767.) as i16) } }
        fence(SeqCst);
    }
}
impl Drop for Pino { fn drop(&mut self) { for e in [2, 1, 0] { let _ = self.estado(e); } } }

/// The card gives the voice back lower than it went in: the level of Stereo Mix itself makes up for it.
fn nivelar(id: &str, falta: f32) {
    let r = (|| unsafe {
        let v: IAudioEndpointVolume = abrir(id)?.Activate(CLSCTX_ALL, None)?;
        let (mut min, mut max, mut passo) = (0., 0., 0.);
        v.GetVolumeRange(&mut min, &mut max, &mut passo)?;
        let (era, quer) = (v.GetMasterVolumeLevel()?, (v.GetMasterVolumeLevel()? + falta).clamp(min, max));
        if (quer - era).abs() > 1. { v.SetMasterVolumeLevel(quer, std::ptr::null())?; log(format!("Mixagem estéreo: {era:.1} -> {quer:.1} dB")) }
        Ok::<_, Error>(())
    })();
    if let Err(e) = r { log(format!("nível da Mixagem estéreo: {e}")) }
}
/// Which output of the card Stereo Mix really hears: a short tone on each one (nothing is plugged in, so nobody hears it).
pub fn provar(c: &Cabo) -> Result<String> {
    let ouve = std::sync::Arc::new(Escutas::default());
    let _e = Entrada::abrir(&c.captar, false, None, ouve.clone(), Box::new(|_| {}))?;
    let pausa = |ms| std::thread::sleep(Duration::from_millis(ms));
    for s in listar(true, SEM_PLUGUE)?.into_iter().filter(|p| p.inter == c.tocar.inter) {
        let Some(k) = caminho(&s.id) else { continue };
        let r = (|| {
            let p = Pino::abrir(&k)?;
            pausa(150); ouve.pico.tomar(); pausa(60);
            let antes = ouve.pico.tomar();
            p.escrever(0, &(0..p.quadros).flat_map(|i| [0.03 * (i as f32 * std::f32::consts::TAU / 48.).sin(); 2]).collect::<Vec<_>>());
            p.tocar()?;
            pausa(250);
            Ok::<_, Error>((antes, ouve.pico.tomar()))
        })();
        log(format!("microfone sem cabo: {} -> {r:?}", s.nome));
        if let Ok((a, d)) = r && d > 0.001 && d > a * 4. { nivelar(&c.captar.id, 20. * (0.03 / d).log10()); return Ok(k) }
    }
    Err(Error::new(E_FAIL, "a Mixagem estéreo não ouviu a placa"))
}

#[cfg(test)]
mod testes {
    use super::*;
    fn p(nome: &str, inter: &str, saida: bool, estado: u32) -> Ponta { Ponta { id: format!("{nome}{saida}"), nome: format!("{nome} ({inter})"), inter: inter.into(), saida, estado, padrao: false } }
    #[test] fn so_com_a_placa_sem_nada_plugado() {
        let r = "Realtek(R) Audio";
        let mut v = vec![p("Mixagem estéreo", r, false, DESLIGADO), p("Alto-falantes", r, true, SEM_PLUGUE), p("Alto-falantes", "VK S1", true, LIGADO)];
        let a = escolher(&v); assert_eq!((a.estado, a.ids.len()), (Estado::Desativado, 1));
        v[0].estado = LIGADO; assert_eq!(escolher(&v).cabo.unwrap().tocar.inter, r);
        v.push(p("Fones", r, true, LIGADO)); assert!(escolher(&v).cabo.is_none());
        assert!(escolher(&[p("Microfone", r, false, LIGADO), p("Alto-falantes", r, true, SEM_PLUGUE)]).cabo.is_none());
    }
}
