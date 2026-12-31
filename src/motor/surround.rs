//! Cable in 7.1 without opening the VAC panel: channel range in the driver, then the Windows format of both sides.
//! When Windows keeps the old format list: registry + driver restart in an elevated copy of FAH (one question). Full VAC only.
use super::{aparelhos::{LIGADO, Ponta, formato, formato_atual, listar, politica}, cabos::{Cabo, lite}};
use crate::base::log;
use std::{path::Path, time::{Duration, Instant}};
use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::*,
        Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE},
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING},
        System::{IO::DeviceIoControl, Threading::{GetExitCodeProcess, WaitForSingleObject}},
        UI::{Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW}, WindowsAndMessaging::SW_HIDE},
    },
    core::{GUID, HSTRING, PCWSTR, w},
};

const PRODUTO: GUID = GUID::from_u128(0x83ed7f0e_2028_4956_b0b4_39c76fdaef1d);
const API: &str = r"\0d13c528-a6fc-47f1-8fee-c5dd46f1fbb1";
pub const SEM_ADMIN: &str = "Precisa da permissão de administrador (o Windows pergunta uma vez)";

/// Path of the driver's control device; None = full VAC not installed (Lite has another product id). reiniciar = restarts the driver.
fn api(reiniciar: bool) -> Option<String> {
    unsafe {
        let l = SetupDiGetClassDevsW(Some(&PRODUTO), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
        let r = (|| {
            let mut d = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            SetupDiEnumDeviceInterfaces(l, None, &PRODUTO, 0, &mut d).ok()?;
            let mut buf = vec![0u32; 520];
            let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*det).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut di = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            SetupDiGetDeviceInterfaceDetailW(l, &d, Some(det), 2080, None, Some(&mut di)).ok()?;
            if reiniciar {
                let p = SP_PROPCHANGE_PARAMS { ClassInstallHeader: SP_CLASSINSTALL_HEADER { cbSize: size_of::<SP_CLASSINSTALL_HEADER>() as u32, InstallFunction: DIF_PROPERTYCHANGE }, StateChange: DICS_PROPCHANGE, Scope: DICS_FLAG_GLOBAL, HwProfile: 0 };
                SetupDiSetClassInstallParamsW(l, Some(&di), Some(&p.ClassInstallHeader), size_of::<SP_PROPCHANGE_PARAMS>() as u32).and_then(|_| SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, l, Some(&di))).inspect_err(|e| log(format!("reiniciar o cabo: {e}"))).ok()?;
            }
            Some(PCWSTR(&raw const (*det).DevicePath as *const u16).to_string().ok()? + API)
        })();
        let _ = SetupDiDestroyDeviceInfoList(l);
        r
    }
}

struct Vac { h: HANDLE, versao: u32 }
impl Drop for Vac { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.h); } } }
impl Vac {
    fn abrir(escrita: bool) -> Option<Self> {
        let c = api(false)?;
        let h = unsafe { CreateFileW(&HSTRING::from(c), GENERIC_READ.0 | if escrita { GENERIC_WRITE.0 } else { 0 }, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok()?;
        let mut v = Self { h, versao: 0 };
        v.versao = [7u32, 6, 8, 5].into_iter().find(|n| v.pedir(0x801, 1, &[*n], &mut [0; 20]))?;
        Some(v)
    }
    fn pedir(&self, func: u32, acesso: u32, ent: &[u32], sai: &mut [u32]) -> bool {
        let n = size_of_val(sai) as u32;
        unsafe { DeviceIoControl(self.h, 0x22 << 16 | acesso << 14 | func << 2, Some(ent.as_ptr() as _), size_of_val(ent) as u32, (n > 0).then_some(sai.as_mut_ptr() as _), n, Some(&mut 0), None).is_ok() }
    }
    /// Cable 1: numbers 3..8 = rate, bits and channels (min max each); 19 / 20 = streams recording / playing.
    fn info(&self) -> Option<[u32; 82]> { let mut o = [0; 82]; self.pedir(0x802, 1, &[self.versao, 0], &mut o).then_some(o) }
}
fn livre(s: u64) { let t = Instant::now(); while t.elapsed() < Duration::from_secs(s) && Vac::abrir(false).and_then(|v| v.info()).is_some_and(|i| i[19] + i[20] > 0) { std::thread::sleep(Duration::from_millis(300)) } }

fn definir(id: &str, bits_max: u32) -> bool {
    let h = HSTRING::from(id);
    let Ok(pc) = politica() else { return false };
    [32u16, 24, 16].into_iter().filter(|b| u32::from(*b) <= bits_max.max(16)).any(|b| unsafe { pc.SetDeviceFormat(PCWSTR(h.as_ptr()), formato(8, 0x63F, false, b, 48000, b).as_ptr(), formato(8, 0x63F, true, 32, 48000, 32).as_ptr()).is_ok() })
}
fn alto_falantes(id: &str) {
    #[repr(C)] struct Pv { vt: u16, r: [u16; 3], v: u32, _p: [u32; 3] }
    let (k, v) = ((GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e), 3u32), Pv { vt: 19, r: [0; 3], v: 0x63F, _p: [0; 3] });      // physical speakers, VT_UI4
    if let Ok(pc) = politica() { unsafe { let _ = pc.SetPropertyValue(PCWSTR(HSTRING::from(id).as_ptr()), 0, &k as *const _ as _, &v as *const _ as _); } }
}
fn canais(p: &Ponta) -> u16 { formato_atual(&p.id).map_or(0, |f| f.canais) }
pub fn pronto(c: &Cabo) -> bool { canais(&c.tocar) == 8 && canais(&c.captar) == 8 }

/// Full VAC on this PC: the only cable that takes 7.1.
pub fn completo() -> bool { api(false).is_some() }
/// Why games cannot send 7.1 through this cable (None = they can).
pub fn motivo(c: &Cabo) -> Option<String> {
    if !c.vac() { return Some(format!("O {} só passa estéreo. Para os jogos mandarem 7.1, instale o Virtual Audio Cable (versão completa). O Som 3D continua funcionando a partir do estéreo.", c.marca)) }
    if lite(&c.tocar.nome) { return Some("O Virtual Audio Cable Lite só passa estéreo. A versão completa recebe 7.1 dos jogos. O Som 3D continua funcionando a partir do estéreo.".into()) }
    api(false).is_none().then(|| "Este Virtual Audio Cable não deixa o FAH mudar para 7.1. Se for a versão Lite, ela só passa estéreo; se for a completa, reinstale o Virtual Audio Cable. O Som 3D continua funcionando a partir do estéreo.".into())
}

/// Puts both sides in 7.1. Err = sentence for the log (SEM_ADMIN when the question was refused). Nobody may be using the cable.
pub fn ligar(c: &Cabo) -> Result<(), String> {
    let (mut t, mut p) = (c.tocar.id.clone(), c.captar.id.clone());
    let info = Vac::abrir(false).and_then(|v| v.info());
    let bits = info.map_or(32, |i| i[6]);
    if info.is_some_and(|i| i[8] < 8) && let Some((v, i)) = Vac::abrir(true).and_then(|v| v.info().map(|i| (v, i))) { v.pedir(0x806, 2, &[v.versao, 0, i[3], i[4], i[5], i[6], 1, 8], &mut []); }
    let os_dois = |t: &str, p: &str| definir(t, bits) && definir(p, bits);
    let mut ok = os_dois(&t, &p);
    if !ok { livre(6); ok = os_dois(&t, &p) }
    if !ok {
        if !admin("--surround71-admin 8") { return Err(SEM_ADMIN.into()) }
        std::thread::sleep(Duration::from_secs(3));
        let achar = |v: &Ponta| listar(v.saida, LIGADO).ok()?.into_iter().find(|x| x.nome == v.nome).map(|x| x.id);
        (t, p) = achar(&c.tocar).zip(achar(&c.captar)).ok_or("o cabo sumiu depois de reiniciar o driver")?;
        livre(6);
        ok = os_dois(&t, &p);
    }
    alto_falantes(&t);
    if ok { Ok(()) } else { Err("o Windows não aceitou o cabo em 7.1".into()) }
}

/// Runs a hidden elevated copy of FAH and waits (Windows asks once). false = refused or failed.
fn admin(args: &str) -> bool { elevado(&crate::base::exe(), args, 60) == Some(0) }
pub fn elevado(exe: &Path, args: &str, seg: u32) -> Option<u32> {
    let (e, a) = (HSTRING::from(exe), HSTRING::from(args));
    let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS, lpVerb: w!("runas"), lpFile: PCWSTR(e.as_ptr()), lpParameters: PCWSTR(a.as_ptr()), nShow: SW_HIDE.0, ..Default::default() };
    unsafe {
        ShellExecuteExW(&mut i).inspect_err(|e| log(format!("administrador recusado: {e}"))).ok()?;
        WaitForSingleObject(i.hProcess, seg * 1000);
        let mut r = 1;
        let _ = GetExitCodeProcess(i.hProcess, &mut r); let _ = CloseHandle(i.hProcess);
        Some(r)
    }
}
/// In the elevated copy: registry + driver restart. 0 = done.
pub fn parte_admin(canais: u32) -> i32 {
    for b in [r"SYSTEM\CurrentControlSet\Services\VirtualAudioCable_83ed7f0e\Parameters", r"SOFTWARE\EuMus Design\Virtual Audio Cable\4"] {
        if let Err(e) = windows_registry::LOCAL_MACHINE.create(format!(r"{b}\Cable 1")).and_then(|k| k.set_u32("Maximum number of channels", canais)) { log(format!("registro do cabo: {e}")); return 2 }
    }
    if api(true).is_some() { 0 } else { 3 }
}

#[cfg(test)]
mod testes {
    use super::*;
    /// Reads the driver of this PC, changes nothing.
    #[test] fn le_o_cabo_deste_pc() {
        let Some(v) = Vac::abrir(false) else { return };
        let i = v.info().unwrap();
        println!("VAC api {} faixa {:?} gravando {} tocando {}", v.versao, &i[3..9], i[19], i[20]);
        assert!(i[8] == 8 && i[4] >= 48000);
        let c = super::super::cabos::detectar().cabo.unwrap();
        assert!(motivo(&c).is_none() && pronto(&c));
    }
}
