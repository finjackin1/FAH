//! Downloads: text, files with progress, SHA-256, Authenticode signer, unzip.
use crate::base::log;
use std::{fs::File, io::{Read, Write}, path::Path, time::Duration};
use windows::{
    Win32::{
        Foundation::HWND,
        Security::{Cryptography::*, WinTrust::*},
    },
    core::{HSTRING, PCWSTR},
};

pub enum Erro { SemRede, Outro(String) }
impl std::fmt::Display for Erro { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { match self { Erro::SemRede => f.write_str("sem internet"), Erro::Outro(e) => f.write_str(e) } } }

fn agente() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder().tls_config(tls).user_agent("FAH").timeout_connect(Some(Duration::from_secs(20))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(1200))).build().into()
}
/// Ok(None) = the address does not exist (404).
pub fn texto(url: &str) -> Result<Option<String>, Erro> {
    match agente().get(url).call() { Ok(mut r) => r.body_mut().read_to_string().map(Some).map_err(|_| Erro::SemRede), Err(ureq::Error::StatusCode(404)) => Ok(None), Err(ureq::Error::StatusCode(c)) => Err(Erro::Outro(format!("resposta {c}"))), Err(_) => Err(Erro::SemRede) }
}
/// passo(percent) when the size is known.
pub fn baixar(url: &str, para: &Path, mut passo: impl FnMut(u8)) -> Result<(), Erro> {
    let ag = agente();
    // right after logon the network may come up a few seconds late
    let mut n = 0;
    let r = loop { match ag.get(url).call() { Ok(r) => break r, Err(ureq::Error::StatusCode(c)) => return Err(Erro::Outro(format!("resposta {c}"))), Err(e) if n < 5 => { n += 1; log(format!("rede: {e}, tentando de novo")); std::thread::sleep(Duration::from_secs(5)) } Err(_) => return Err(Erro::SemRede) } };
    let total = r.body().content_length().unwrap_or(0);
    let disco = |e: std::io::Error| Erro::Outro(e.to_string());
    let (mut ent, mut sai, mut buf, mut lido, mut ult) = (r.into_body().into_reader(), File::create(para).map_err(disco)?, vec![0u8; 1 << 17], 0u64, 255);
    loop {
        let k = ent.read(&mut buf).map_err(|_| Erro::SemRede)?;
        if k == 0 { break }
        sai.write_all(&buf[..k]).map_err(disco)?;
        lido += k as u64;
        if total > 0 { let p = (lido * 100 / total) as u8; if p != ult { ult = p; passo(p) } }
    }
    if total > 0 && lido != total { return Err(Erro::SemRede) }
    Ok(())
}
pub fn extrair(arq: &Path, para: &Path) -> Result<(), Erro> { let e = |e: String| Erro::Outro(e); zip::ZipArchive::new(File::open(arq).map_err(|x| e(x.to_string()))?).and_then(|mut z| z.extract(para)).map_err(|x| e(x.to_string())) }

pub fn sha256(dados: &[u8]) -> String {
    let mut h = [0u8; 32];
    unsafe { let _ = BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, dados, &mut h); }
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// Name in the certificate when the file's signature is valid (no window, no revocation lookup).
pub fn assinante(arq: &Path) -> Option<String> {
    unsafe {
        let nome = HSTRING::from(arq);
        let mut fi = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(nome.as_ptr()), ..Default::default() };
        let mut d = WINTRUST_DATA { cbStruct: size_of::<WINTRUST_DATA>() as u32, dwUIChoice: WTD_UI_NONE, fdwRevocationChecks: WTD_REVOKE_NONE, dwUnionChoice: WTD_CHOICE_FILE, Anonymous: WINTRUST_DATA_0 { pFile: &mut fi }, dwStateAction: WTD_STATEACTION_VERIFY, dwProvFlags: WTD_REVOCATION_CHECK_NONE, ..Default::default() };
        let mut acao = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let ok = WinVerifyTrust(HWND(-1isize as _), &mut acao, &mut d as *mut _ as _) == 0;
        let r = ok.then(|| {
            let s = WTHelperGetProvSignerFromChain(WTHelperProvDataFromStateData(d.hWVTStateData), 0, false, 0).as_ref()?;
            let c = s.pasCertChain.as_ref()?.pCert;
            let mut b = [0u16; 256];
            let n = CertGetNameStringW(c, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut b)) as usize;
            Some(String::from_utf16_lossy(&b[..n.saturating_sub(1)]))
        }).flatten();
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND(-1isize as _), &mut acao, &mut d as *mut _ as _);
        r
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn soma_e_assinatura() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(assinante(Path::new(r"C:\Windows\explorer.exe")).is_some_and(|n| n.contains("Microsoft")));
        assert!(assinante(&std::env::current_exe().unwrap()).is_none());
    }
}
