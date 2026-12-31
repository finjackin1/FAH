//! Is some program recording FAH's mic cable? When nobody is, the noise model rests.
use super::aparelhos::abrir;
use crate::mic::Painel;
use std::{sync::{Arc, Weak, atomic::Ordering::Relaxed}, time::Duration};
use windows::{Win32::{Media::Audio::*, System::Com::CLSCTX_ALL}, core::Result};

fn gravando(m: &IAudioSessionManager2) -> Result<bool> {
    unsafe { let l = m.GetSessionEnumerator()?; for i in 0..l.GetCount()? { if l.GetSession(i)?.GetState()? == AudioSessionStateActive { return Ok(true) } } }
    Ok(false)
}
/// Looks 10 times a second (once a second while somebody records) until `vivo` goes away. In doubt the model works.
pub fn vigiar(id: String, p: Arc<Painel>, vivo: Weak<()>) {
    let _ = std::thread::Builder::new().name("uso-mic".into()).spawn(move || {
        let mut m: Option<IAudioSessionManager2> = None;
        while vivo.strong_count() > 0 {
            if m.is_none() { m = abrir(&id).and_then(|d| unsafe { d.Activate(CLSCTX_ALL, None) }).ok() }
            let r = m.as_ref().map(gravando);
            if matches!(r, Some(Err(_))) { m = None }
            let falando = { let s = super::situacao(); s.ouvir || s.ouvir_sai || s.teste != super::voz::Teste::Vazio };
            p.dorme.store(matches!(r, Some(Ok(false))) && !falando && !p.vendo.load(Relaxed), Relaxed);
            // the end of a recording can be noticed late; its start cannot. In steps, so it ends soon when the mic closes
            for _ in 0..if matches!(r, Some(Ok(true))) { 10 } else { 1 } { if vivo.strong_count() > 0 { std::thread::sleep(Duration::from_millis(100)) } }
        }
    });
}
