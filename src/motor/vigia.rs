//! Windows events: default device changed (by the user or by itself), devices and cables coming and going.
use super::{Motor, aparelhos::*, cabos::{self, Estado}, direto, encerrando, fazer, mesa::{MESA, MUDOU}, mudar, situacao, tela};
use crate::base::log;
use std::{sync::atomic::Ordering::Relaxed, time::{Duration, Instant}};
use windows::{Win32::{Foundation::PROPERTYKEY, Media::Audio::*}, core::{PCWSTR, Result, implement}};

#[implement(IMMNotificationClient)]
struct Aviso;
fn aparelho_mudou() -> Result<()> { MUDOU.store(true, Relaxed); MESA.fazer(|_| {}); fazer(|m| m.vigia_ate = Instant::now() + Duration::from_millis(1500)); Ok(()) }     // Windows sends several per change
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
    /// The name, changed in the Windows settings (also by FAH itself: then there is nothing left to do).
    fn OnPropertyValueChanged(&self, _: &PCWSTR, k: &PROPERTYKEY) -> Result<()> { if *k == super::aparelhos::DESC && !encerrando() { fazer(|m| m.conferir_nomes()) } Ok(()) }
}
pub struct Registro { en: IMMDeviceEnumerator, c: IMMNotificationClient }
impl Registro { pub fn novo() -> Result<Self> { let (en, c) = (enumerador()?, Aviso.into()); unsafe { en.RegisterEndpointNotificationCallback(&c)? } Ok(Self { en, c }) } }
impl Drop for Registro { fn drop(&mut self) { unsafe { let _ = self.en.UnregisterEndpointNotificationCallback(&self.c); } } }

impl Motor {
    fn cabo_do_lado(&self, som: bool) -> Option<String> { if som { self.entrada.as_ref()?; Some(self.cabo.as_ref()?.tocar.id.clone()) } else { Some(self.cabo_mic.as_ref()?.captar.id.clone()) } }
    /// Another device became the Windows default: a real one turns into FAH's device, and Windows goes back to the cable either way.
    pub fn tratar(&mut self, som: bool) {
        if som && self.direto.is_some() { return self.tratar_direto() }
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
    /// Without a cable FAH follows the Windows default. A cable just installed for the mic never keeps the sound.
    fn tratar_direto(&mut self) {
        self.novo_padrao[0] = None;
        let (Some(atual), Some(novo)) = (self.saida.as_ref().map(|s| s.id.clone()), padrao(true)) else { return };
        if novo == atual { return }
        if tela::e_volta(&novo) { log("o monitor voltou e o Windows foi para ele: desfeito"); return tela::desfazer(&novo, &atual) }
        if reais(true).is_ok_and(|l| l.iter().any(|p| p.id == novo)) { log("o Windows mudou de saída: o FAH vai junto"); self.fechar_som(); self.ligar(true); }
        else { log("o padrão do Windows foi para um cabo: voltou"); let _ = definir(&atual, true).inspect_err(|e| log(format!("{e}"))); }
    }
    /// Every 30 s and 1.5 s after a device event.
    pub fn vigiar_cabos(&mut self) {
        self.recuperar_aparelhos();
        if tela::pendente() && !tela::em_uso() { tela::restaurar() }              // the monitor was away
        let mut mudou = false;
        if !self.parados.contains_key("som") {
            let mut a = cabos::detectar();
            if a.cabo.is_none() && self.cabo.is_some() && a.estado != Estado::Servico { std::thread::sleep(Duration::from_secs(3)); a = cabos::detectar() }     // endpoints blink in driver updates
            let ids = |c: &Option<cabos::Cabo>| c.as_ref().map(|c| (c.tocar.id.clone(), c.captar.id.clone()));
            let antes = situacao().cabo.map(|c| c.estado);
            if direto::sem_cabo() { mudou = a.cabo.is_some() || !a.ids.is_empty() && !self.recusados.contains(&a.ids.join(",")) }      // a cable showed up
            else if a.estado != Estado::Servico && (Some(a.estado) != antes || ids(&a.cabo) != ids(&self.cabo)) { mudou = true }
            else if self.cabo_caiu && self.entrada.is_none() && a.cabo.is_some() { self.ligar(false); }
        }
        // something was plugged into the card, or a real cable showed up
        if let Some(c) = self.cabo_mic.clone().filter(cabos::Cabo::placa) {
            let a = cabos::detectar_mic(self.cabo.as_ref(), &self.recusados);
            if a.estado != Estado::Servico && a.cabo.as_ref().map(|c| &c.captar.id) != Some(&c.captar.id) {
                log("o microfone saiu da Mixagem estéreo");
                self.fechar_mic(); GUARDA_MIC.devolver();
                let ok = self.ligar_mic(false);
                if self.cabo_mic.as_ref().is_none_or(|n| n.captar.id != c.captar.id) { self.desligar_lado(&c.captar.id) }
                if !ok { self.aviso("Algo foi plugado na placa de som. O microfone voltou a passar direto, sem limpeza.") }
            }
        }
        if !mudou && (self.sem_cabo_mic() || self.mic_caiu && self.entrada_mic.is_none()) && { let a = cabos::detectar_mic(self.cabo.as_ref(), &self.recusados); a.cabo.is_some() || !a.ids.is_empty() } {
            if self.sem_cabo_mic() { mudou = true } else { self.ligar_mic(false); }
        }
        if mudou { log("os cabos mudaram"); self.refazer_cabo(); mudar(|_| {}) }
    }
}
