//! Windows events: default device changed (by the user or by itself), devices and cables coming and going.
use super::{Motor, aparelhos::*, cabos::{self, Estado}, encerrando, fazer, instala, mesa::MUDOU, mudar, situacao};
use crate::base::log;
use std::{sync::atomic::Ordering::Relaxed, time::{Duration, Instant}};
use windows::{Win32::{Foundation::PROPERTYKEY, Media::Audio::*}, core::{PCWSTR, Result, implement}};

#[implement(IMMNotificationClient)]
struct Aviso;
fn aparelho_mudou() -> Result<()> { MUDOU.store(true, Relaxed); fazer(|m| m.vigia_ate = Instant::now() + Duration::from_millis(1500)); Ok(()) }     // Windows sends several per change
impl IMMNotificationClient_Impl for Aviso_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> { aparelho_mudou() }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> { aparelho_mudou() }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> { aparelho_mudou() }
    fn OnDefaultDeviceChanged(&self, fluxo: EDataFlow, papel: ERole, id: &PCWSTR) -> Result<()> {
        let id = if id.is_null() { String::new() } else { unsafe { id.to_string() }.unwrap_or_default() };
        MUDOU.store(true, Relaxed);
        if id.is_empty() || encerrando() { return Ok(()) }
        let l = (fluxo != eRender) as usize;
        fazer(move |m| { if papel == eMultimedia { m.novo_padrao[l] = Some(id) } m.tratar_em[l] = Some(Instant::now() + Duration::from_millis(400)) });
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> { Ok(()) }
}
pub struct Registro { en: IMMDeviceEnumerator, c: IMMNotificationClient }
impl Registro { pub fn novo() -> Result<Self> { let (en, c) = (enumerador()?, Aviso.into()); unsafe { en.RegisterEndpointNotificationCallback(&c)? } Ok(Self { en, c }) } }
impl Drop for Registro { fn drop(&mut self) { unsafe { let _ = self.en.UnregisterEndpointNotificationCallback(&self.c); } } }

impl Motor {
    fn cabo_do_lado(&self, som: bool) -> Option<String> { if som { self.entrada.as_ref()?; Some(self.cabo.as_ref()?.tocar.id.clone()) } else { Some(self.cabo_mic.as_ref()?.captar.id.clone()) } }
    /// Another device became the Windows default: a real one turns into FAH's device, and Windows goes back to the cable either way.
    pub fn tratar(&mut self, som: bool) {
        let Some(cabo) = self.cabo_do_lado(som) else { return };
        let novo = self.novo_padrao[!som as usize].take().filter(|id| *id != cabo && padrao(som).as_ref() == Some(id)).and_then(|id| listar(som, LIGADO).ok()?.into_iter().find(|p| p.id == id));
        match novo {
            Some(p) if !p.cabo() => {
                log(format!("o Windows passou para {}: vira o aparelho do FAH", p.nome));
                self.trocar_padrao(som, &p.id);
                let _ = self.cabo_do_lado(som).filter(|c| !todos_em(c, som)).map(|c| definir(&c, som));
            }
            _ => if !todos_em(&cabo, som) { log("o padrão do Windows saiu do cabo: voltou para ele"); let _ = definir(&cabo, som).inspect_err(|e| log(format!("{e}"))); }
        }
    }
    /// Every 30 s and 1.5 s after a device event. Never installs a cable from here.
    pub fn vigiar_cabos(&mut self) {
        if instala::ocupado() { return }
        self.recuperar_aparelhos();
        let mut mudou = false;
        if !self.parados.contains_key("som") {
            let mut a = cabos::detectar();
            if a.cabo.is_none() && self.cabo.is_some() && a.estado != Estado::Servico { std::thread::sleep(Duration::from_secs(3)); a = cabos::detectar() }     // endpoints blink in driver updates
            let ids = |c: &Option<cabos::Cabo>| c.as_ref().map(|c| (c.tocar.id.clone(), c.captar.id.clone()));
            let antes = situacao().cabo.map(|c| c.estado);
            if a.estado != Estado::Servico && (Some(a.estado) != antes || ids(&a.cabo) != ids(&self.cabo)) { mudou = true }
            else if self.cabo_caiu && self.entrada.is_none() && a.cabo.is_some() { self.ligar(false); }
        }
        if !mudou && (self.sem_cabo_mic() || self.mic_caiu && self.entrada_mic.is_none()) && cabos::detectar_mic(self.cabo.as_ref()).cabo.is_some() {
            if self.sem_cabo_mic() { mudou = true } else { self.ligar_mic(false); }
        }
        if mudou { log("os cabos mudaram"); self.instalou = true; self.refazer_cabo(); mudar(|_| {}) }
    }
}
