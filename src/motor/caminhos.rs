//! The two paths. Sound: Windows default = cable -> effects -> real output. Mic: real mic -> effects -> second cable = Windows default mic.
//! A device that leaves: FAH moves to the one used before it; with none left the path waits and comes back by itself.
use super::{Motor, SITUACAO, aparelhos::*, cabos::Cabo, daqui, direto::{self, Direto}, encerrando, fazer, fluxo::{AoPerder, Entrada, Escutas, Saida}, mudar, placa, tela, voz::Teste};
use crate::base::{self, log, salvar, texto, textos};
use serde_json::json;
use std::{os::windows::process::CommandExt, sync::atomic::Ordering::Relaxed, time::Instant};

const FALHA_SOM: &str = "Não deu para ligar o som. Os detalhes ficaram no relatório do FAH.";
const FALHA_MIC: &str = "O microfone não ligou. Os detalhes ficaram no relatório do FAH.";

/// Device in use now + the last 8, most recent first ("saida"/"saidaHist", "mic"/"micHist").
fn lembrar(chave: &str, nome: &str) {
    let h = format!("{chave}Hist");
    let mut l = textos(&base::estado(&h));
    l.retain(|n| n != nome); l.insert(0, nome.into()); l.truncate(8);
    salvar(chave, nome); salvar(&h, json!(l));
}
fn dos_reais(saida: bool) -> Vec<Ponta> { reais(saida).unwrap_or_default() }
fn reais_e_cabos(id: &str) -> Option<Ponta> { listar(true, LIGADO).ok()?.into_iter().find(|p| p.id == id) }
/// Who takes over: the most recent of the history still there, else the first real one.
fn substituto(saida: bool, perdido: &str) -> Option<Ponta> {
    let l: Vec<Ponta> = dos_reais(saida).into_iter().filter(|p| p.nome != perdido).collect();
    textos(&base::estado(if saida { "saidaHist" } else { "micHist" })).iter().find_map(|n| l.iter().find(|p| p.nome == *n)).or(l.first()).cloned()
}

impl Motor {
    pub fn cadeia_faltas(&self) -> u64 { [&self.entrada, &self.entrada_mic].into_iter().flatten().map(|e| e.escutas.faltas()).sum() }
    fn guardar_morte(&mut self) {
        if std::mem::replace(&mut self.guardiao, true) { return }
        if let Err(e) = std::process::Command::new(base::exe()).args(["--guardiao", &std::process::id().to_string()]).creation_flags(0x08000000).spawn() { log(format!("guardião: {e}")) }
    }

    // ---- sound
    /// Sound on, with or without a cable.
    fn som_ligado(&self) -> bool { self.entrada.is_some() || self.direto.is_some() }
    pub fn ligar(&mut self, religar: bool) -> bool {
        if self.som_ligado() { return true }
        if encerrando() { return false }
        if !religar && GUARDA_SOM.devolver() { log("padrão do Windows devolvido (a última sessão caiu)") }
        self.cabo_caiu = false;
        self.desestacionar("som");
        let achado = self.conferir_cabo();
        if direto::sem_cabo() { return self.ligar_direto(religar) }
        self.largar_abrigo();
        let Some(cabo) = achado.cabo else { mudar(|s| s.erro_som = None); return false };
        // the one the user picked, else the Windows default, else the last one, else any
        let l = if religar { dos_reais(true) } else { self.acordar_reais(true) };
        let (escolhida, ultima) = (texto("saidaEscolhida").filter(|n| self.escolhida_falhou.as_ref() != Some(n) && !cabo.tela()), texto("saida"));
        let achar = |n: &Option<String>| l.iter().find(|p| Some(&p.nome) == n.as_ref());
        let Some(s) = achar(&escolhida).or(l.iter().find(|p| p.padrao)).or(achar(&ultima)).or(l.first()).cloned() else {
            self.som_espera = true;
            mudar(|s| s.erro_som = None);
            log("nenhuma saída de som real: esperando uma");
            self.aviso("Sem saída de som. O FAH volta sozinho quando você conectar uma.");
            return false
        };
        self.som_espera = false;
        if !religar && !cabo.tela() { self.garantir71(&cabo) }
        match self.abrir_som(&cabo, &s) {
            Ok(()) => { mudar(|x| { x.saida = Some(s.nome.clone()); x.erro_som = None }); log(format!("som: {} ({} canais) -> {}", cabo.captar.nome, self.entrada.as_ref().map_or(0, |e| e.canais), s.nome)); true }
            Err(e) => { self.fechar_som(); GUARDA_SOM.devolver(); log(format!("o som não ligou: {e}")); mudar(|x| x.erro_som = Some(amigo(&e, false).unwrap_or(FALHA_SOM).into())); false }
        }
    }
    /// Without a cable: the output is always the Windows default, where the programs already play.
    fn ligar_direto(&mut self, religar: bool) -> bool {
        let (l, ultima) = (if religar { dos_reais(true) } else { self.acordar_reais(true) }, texto("saida"));
        let Some(s) = l.iter().find(|p| p.padrao).or(l.iter().find(|p| Some(&p.nome) == ultima.as_ref())).or(l.first()).cloned() else {
            self.largar_abrigo();
            self.som_espera = true;
            mudar(|s| s.erro_som = None);
            log("nenhuma saída de som real: esperando uma");
            self.aviso("Sem saída de som. O FAH volta sozinho quando você conectar uma.");
            return false
        };
        if self.abrigo.as_ref().is_some_and(|a| a.id == s.id) { self.largar_abrigo() }          // the user wants to hear this one now
        self.som_espera = false;
        self.soltar_chamadas();
        self.largar_reserva(None);
        tela::limpar(&s.id);
        if !s.padrao { let _ = definir(&s.id, true).inspect_err(|e| log(format!("sair do cabo: {e}"))); }
        self.vez += 1; self.vez_som = self.vez;
        let (vez, cadeia) = (self.vez, self.cadeia_som.clone());
        let r = Saida::abrir_com(&s, Some(Box::new(move |x, lr| cadeia.lock().unwrap_or_else(|e| e.into_inner()).processar(x, lr))),
            Box::new(move |e| { log(format!("saída parou: {e}")); daqui(500, move |m| if m.vez_som == vez && m.direto.is_some() { let n = m.saida.as_ref().map(|s| s.nome.clone()).unwrap_or_default(); m.fechar_som(); m.saida_perdida(&n) }) }))
            .and_then(|o| Direto::novo(&s.id).map(|d| (o, d)));
        match r {
            Ok((o, d)) => {
                (self.saida, self.direto) = (Some(o), Some(d));
                self.guardar_morte();
                if texto("saida").as_deref() != Some(&s.nome) || textos(&base::estado("saidaHist")).is_empty() { lembrar("saida", &s.nome) }
                mudar(|x| { x.saida = Some(s.nome.clone()); x.erro_som = None });
                log(format!("som sem cabo: {}", s.nome));
                self.acertar_direto();
                true
            }
            Err(e) => { self.fechar_som(); self.largar_abrigo(); log(format!("o som não ligou: {e}")); mudar(|x| x.erro_som = Some(amigo(&e, false).unwrap_or(FALHA_SOM).into())); false }
        }
    }
    pub fn acertar_direto(&mut self) {
        if self.direto.is_none() { return }
        self.cuidar_abrigo();
        let (Some(d), Some(s)) = (&mut self.direto, &self.saida) else { return };
        for x in d.acertar(s, self.abrigo.as_ref()) { log(format!("sem cabo: {x} fica sem efeitos")); self.aviso(format!("O Windows não deixa o FAH tratar o som de {}. Ele toca direto, sem efeitos.", super::programa::bonito(&x))) }
    }
    fn abrir_som(&mut self, cabo: &Cabo, s: &Ponta) -> windows::core::Result<()> {
        self.largar_reserva(Some(&s.id));
        self.vez += 1; self.vez_som = self.vez;
        let vez = self.vez;
        let saida = Saida::abrir(s, Box::new(move |e| { log(format!("saída parou: {e}")); daqui(500, move |m| if m.vez_som == vez && m.entrada.is_some() { let n = m.saida.as_ref().map(|s| s.nome.clone()).unwrap_or_default(); m.fechar_som(); m.saida_perdida(&n) }) }))?;
        let (cadeia, l) = (self.cadeia_som.clone(), saida.leitor(30));
        self.saida = Some(saida);
        self.entrada = Some(Entrada::abrir(&cabo.captar, cabo.loopback, Some(Box::new(move |x, lr| cadeia.lock().unwrap_or_else(|e| e.into_inner()).processar(x, lr))), Escutas::com(l),
            Box::new(move |e| { log(format!("cabo do som parou: {e}")); fazer(move |m| if m.vez_som == vez && m.entrada.is_some() { m.cabo_perdido() }) }))?);
        if texto("saida").as_deref() != Some(&s.nome) || textos(&base::estado("saidaHist")).is_empty() { lembrar("saida", &s.nome) }
        if cabo.tela() { self.jogos.espelho = None; self.jogos.espelho = Some(tela::Espelho::novo(&cabo.tocar.id, &s.id)) } else { self.prender_chamadas(&s.id) }
        GUARDA_SOM.trocar(&cabo.tocar.id, self.fah_ligou(&cabo.tocar.id).then_some(&s.id))?;       // a cable that already was the default stays so on exit
        self.guardar_morte();
        Ok(())
    }
    pub fn fechar_som(&mut self) {
        self.vez_som = 0;
        self.parar_ouvir();
        self.soltar_desvios();
        self.direto = None;                                  // first: the programs are heard again
        self.entrada = None; self.saida = None; self.jogos.espelho = None;
        mudar(|s| s.saida = None);
    }
    /// The user turned the sound off: Windows plays straight again.
    pub fn desligar(&mut self) {
        (self.cabo_caiu, self.som_espera) = (false, false);
        let c = self.entrada.is_some().then(|| self.cabo.clone()).flatten();
        self.largar_abrigo(); self.fechar_som(); self.soltar_chamadas(); GUARDA_SOM.devolver(); tela::soltar_tudo();
        mudar(|s| s.erro_som = None);
        self.estacionar("som", c);
    }
    /// Straight to the spare output, with the real one still playing: no pause, and the game stays in 7.1.
    fn pular_para_reserva(&mut self) -> bool {
        let Some(id) = self.entrada.as_ref().and_then(|_| tela::usar_reserva()) else { return false };
        let (Some(p), Some(s)) = (reais_e_cabos(&id), self.saida.as_ref().map(|s| s.id.clone())) else { tela::soltar(); return false };
        let (vez, cadeia, escutas) = (self.vez_som, self.cadeia_som.clone(), self.entrada.as_ref().unwrap().escutas.clone());
        self.jogos.espelho = None;
        self.jogos.espelho = Some(tela::Espelho::novo(&id, &s));                           // its volume first: the game is heard at the right level
        let r = GUARDA_SOM.trocar(&id, self.fah_ligou(&id).then_some(&s)).and_then(|_| Entrada::abrir(&p, true, Some(Box::new(move |x, lr| cadeia.lock().unwrap_or_else(|e| e.into_inner()).processar(x, lr))), escutas,
            Box::new(move |e| { log(format!("cabo do som parou: {e}")); fazer(move |m| if m.vez_som == vez && m.entrada.is_some() { m.cabo_perdido() }) })));
        match r {
            Ok(e) => { self.entrada = Some(e); log(format!("a saída do 7.1 sumiu: já passou para {}", p.nome)); self.trocou_de_tela(&id); self.conferir_cabo(); true }
            Err(e) => { log(format!("a reserva não abriu: {e}")); tela::soltar(); false }
        }
    }
    fn cabo_perdido(&mut self) {
        if self.cabo.as_ref().is_some_and(Cabo::tela) && self.pular_para_reserva() { return }
        self.fechar_som(); GUARDA_SOM.devolver();
        self.cabo_caiu = true;
        let ha = self.conferir_cabo().cabo.is_some();
        if direto::sem_cabo() { self.ligar(true); return }     // the cable is gone: the sound goes on without it
        mudar(|s| s.erro_som = ha.then(|| "O cabo virtual do FAH parou de enviar som. Clique para tentar de novo.".into()));
    }
    /// The real output is gone (path already closed).
    fn saida_perdida(&mut self, perdido: &str) {
        if dos_reais(true).iter().any(|p| p.nome == perdido) {
            // still listed (driver reset): one retry, never a loop
            if self.perda_som.is_none_or(|t| t.elapsed().as_secs() > 15) { self.perda_som = Some(Instant::now()); self.ligar(true); return }
            GUARDA_SOM.devolver();
            return mudar(|s| s.erro_som = Some("A saída de som parou de funcionar. Clique para tentar de novo.".into()));
        }
        if direto::sem_cabo() && !dos_reais(true).is_empty() {
            if self.ligar(true) && let Some(n) = super::situacao().saida { self.aviso(format!("{perdido} saiu. O som passou para {n}.")) }
            return
        }
        let Some(p) = substituto(true, perdido) else {
            GUARDA_SOM.devolver();
            self.som_espera = true;
            mudar(|s| s.erro_som = None);
            return self.aviso("Sem saída de som. O FAH volta sozinho quando você conectar uma.")
        };
        lembrar("saida", &p.nome);
        GUARDA_SOM.novo_original(&p.id);
        if self.ligar(true) { self.aviso(format!("{perdido} saiu. O som passou para {}.", p.nome)) }
    }
    /// Playing on a stand-in and the picked output is back: the sound returns to it.
    fn voltar_escolhida(&mut self) {
        if direto::sem_cabo() || tela::em_uso() { return }   // Windows itself goes back to its default
        let (Some(nome), Some(atual)) = (texto("saidaEscolhida"), self.saida.as_ref().map(|s| s.nome.clone())) else { return };
        let Ok(l) = reais(true) else { return };
        let Some(p) = l.into_iter().find(|p| p.nome == nome) else { self.escolhida_falhou = None; return };
        if atual == nome || self.escolhida_falhou.as_ref() == Some(&nome) { return }
        GUARDA_SOM.novo_original(&p.id);
        self.fechar_som();
        self.ligar(true);
        if self.saida.as_ref().is_some_and(|s| s.nome == nome) { return self.aviso(format!("{nome} conectou. O som voltou para ela.")) }
        self.escolhida_falhou = Some(nome);
        self.fechar_som();
        self.ligar(true);
    }
    /// Devices came or went: a path whose device vanished without telling, and paths waiting for one.
    pub fn recuperar_aparelhos(&mut self) {
        self.conferir_nomes();
        let sumiu = |saida: bool, n: Option<String>| n.filter(|n| { let falta = || reais(saida).is_ok_and(|l| !l.iter().any(|p| p.nome == *n)); falta() && { std::thread::sleep(std::time::Duration::from_millis(1500)); falta() } });
        let (so, mi) = (sumiu(true, self.saida.as_ref().map(|s| s.nome.clone())), sumiu(false, self.entrada_mic.as_ref().map(|e| e.nome.clone())));
        if encerrando() { return }
        if let Some(n) = so { self.fechar_som(); self.saida_perdida(&n) } else if self.som_espera && !dos_reais(true).is_empty() { self.ligar(false); }
        if let Some(n) = mi { self.mic_perdido(&n) } else if self.mic_espera && !dos_reais(false).is_empty() { self.ligar_mic(false); }
        self.voltar_escolhida();
    }

    /// Main device picked in the Mixer or in Windows. While FAH is on, Windows stays on the cable and FAH's own device moves.
    pub fn trocar_padrao(&mut self, som: bool, id: &str) {
        let Some(p) = dos_reais(som).into_iter().find(|p| p.id == id) else { return };
        if som { self.escolhida_falhou = None; salvar("saidaEscolhida", p.nome.clone()) }
        if som && self.direto.is_some() {
            if let Err(e) = definir(id, true) { log(format!("trocar padrão: {e}")) }
            self.fechar_som();
            self.ligar(true);
        } else if som && self.entrada.is_some() {
            GUARDA_SOM.novo_original(id);
            lembrar("saida", &p.nome);
            self.fechar_som();
            self.ligar(true);
        } else if !som && self.entrada_mic.is_some() {
            lembrar("mic", &p.nome);
            GUARDA_MIC.novo_original(id);
            self.trocar_mic(Some(p));
        } else if let Err(e) = definir(id, som) { log(format!("trocar padrão: {e}")) }
        super::mesa::MESA.fazer(|m| { m.enumerar(); });
        log(format!("aparelho principal ({}) trocado", if som { "som" } else { "microfone" }));
    }
    /// New format of a device; the path using it closes for a moment (a format cannot change while somebody plays).
    pub fn trocar_formato(&mut self, p: &Ponta, bits: u16, taxa: u32) -> Option<&'static str> {
        let e = |n: Option<&String>| n.is_some_and(|n| mesmo(&p.nome, n));
        let (som, mic) = (p.saida && e(self.saida.as_ref().map(|s| &s.nome)), !p.saida && e(self.entrada_mic.as_ref().map(|s| &s.nome)));
        let ouvia = (self.ouvir.is_some(), self.ouvir_sai.is_some());
        if som { self.fechar_som() }
        if mic { self.fechar_mic() }
        let r = definir_formato(&p.id, bits, taxa).inspect_err(|e| log(format!("formato {} {bits} bits {taxa} Hz: {e}", p.nome)));
        if som || mic { std::thread::sleep(std::time::Duration::from_millis(300)) }
        if som { self.ligar(true); }
        if mic { self.ligar_mic_em(Some(p.clone()), true); self.voltar_a_ouvir(ouvia) }
        r.err().map(|_| "O aparelho não aceitou esse formato.")
    }

    // ---- mic
    pub fn ligar_mic(&mut self, religar: bool) -> bool { self.ligar_mic_em(None, religar) }
    fn ligar_mic_em(&mut self, qual: Option<Ponta>, religar: bool) -> bool {
        if self.entrada_mic.is_some() { return true }
        if encerrando() { return false }
        if !religar && GUARDA_MIC.devolver() { log("microfone padrão do Windows devolvido (a última sessão caiu)") }
        self.mic_caiu = false;
        self.desestacionar("mic");
        if self.cabo.is_none() { self.conferir_cabo(); }
        let Some(cabo) = self.achar_cabo_mic() else { let c = self.cabo.clone(); mudar(|s| s.erro_mic = Some(sem_segundo(c.as_ref()).into())); return false };
        let l = if religar { dos_reais(false) } else { self.acordar_reais(false) };
        let ultimo = texto("mic");
        let Some(p) = qual.or_else(|| l.iter().find(|p| p.padrao).or(l.iter().find(|p| Some(&p.nome) == ultimo.as_ref())).or(l.first()).cloned()) else {
            self.mic_espera = true;
            mudar(|s| s.erro_mic = None);
            log("nenhum microfone real: esperando um");
            self.aviso("Sem microfone. O FAH volta sozinho quando você conectar um.");
            return false
        };
        self.mic_espera = false;
        match self.abrir_mic(&cabo, &p) {
            Ok(()) => {
                lembrar("mic", &p.nome); salvar("micliga", true);
                mudar(|s| { s.mic = Some(p.nome.clone()); s.cabo_mic = Some(cabo.tocar.id.clone()); s.mic_nome = Some(cabo.captar.nome.clone()); s.erro_mic = None });
                log(format!("microfone: {} ({} canais, {} Hz) -> {}", p.nome, self.entrada_mic.as_ref().map_or(0, |e| e.canais), self.entrada_mic.as_ref().map_or(0, |e| e.taxa), cabo.tocar.nome));
                let uso = std::sync::Arc::new(());
                super::uso::vigiar(cabo.captar.id.clone(), super::MIC.clone(), std::sync::Arc::downgrade(&uso));
                self.uso_mic = Some(uso);
                self.cabo_mic = Some(cabo);
                self.acertar_copias();
                true
            }
            Err(e) if cabo.placa() => {
                self.fechar_mic(); GUARDA_MIC.devolver(); log(format!("microfone sem cabo não deu: {e}"));
                placa::FALHOU.store(true, Relaxed);
                self.desligar_lado(&cabo.captar.id);
                self.ligar_mic_em(Some(p), religar)                     // another cable, if there is one
            }
            Err(e) => { self.fechar_mic(); GUARDA_MIC.devolver(); log(format!("o microfone não ligou: {e}")); mudar(|s| s.erro_mic = Some(amigo(&e, true).unwrap_or(FALHA_MIC).into())); false }
        }
    }
    fn abrir_mic(&mut self, cabo: &Cabo, p: &Ponta) -> windows::core::Result<()> {
        self.vez += 1; self.vez_mic = self.vez;
        let vez = self.vez;
        let perder: AoPerder = Box::new(move |e| { log(format!("cabo do microfone parou: {e}")); fazer(move |m| if m.vez_mic == vez { m.fechar_mic(); GUARDA_MIC.devolver(); m.mic_caiu = true; mudar(|s| s.erro_mic = Some("O cabo virtual do microfone foi desconectado.".into())) }) });
        let saida = if cabo.placa() { Saida::abrir_placa(&cabo.tocar, placa::provar(cabo)?, perder)? } else { Saida::abrir(&cabo.tocar, perder)? };
        let (cadeia, l) = (self.cadeia_mic.clone(), saida.leitor(30));
        self.saida_mic = Some(saida);
        self.entrada_mic = Some(Entrada::abrir(p, false, Some(Box::new(move |_, lr| cadeia.lock().unwrap_or_else(|e| e.into_inner()).processar(lr))), Escutas::com(l),
            Box::new(move |e| { log(format!("microfone parou: {e}")); daqui(500, move |m| if m.vez_mic == vez { let n = m.entrada_mic.as_ref().map(|s| s.nome.clone()).unwrap_or_default(); m.mic_perdido(&n) }) }))?);
        GUARDA_MIC.trocar(&cabo.captar.id, Some(&p.id))?;             // exit always gives the real mic back
        self.guardar_morte();
        Ok(())
    }
    pub fn fechar_mic(&mut self) {
        self.vez_mic = 0;
        self.ouvir_voz(false); self.ouvir_saida(false);
        self.soltar_injecoes();
        self.uso_mic = None; self.entrada_mic = None; self.saida_mic = None; self.cabo_mic = None;
        mudar(|s| { s.mic = None; s.cabo_mic = None; s.mic_nome = None; if matches!(s.teste, Teste::Gravando(_)) { s.teste = Teste::Vazio } });
    }
    pub fn desligar_mic(&mut self) {
        (self.mic_caiu, self.mic_espera) = (false, false);
        let c = self.cabo_mic.clone();
        self.fechar_mic(); GUARDA_MIC.devolver();
        self.estacionar("mic", c);
        salvar("micliga", false);
        mudar(|s| s.erro_mic = None);
    }
    fn trocar_mic(&mut self, p: Option<Ponta>) -> bool {
        let ouvia = (self.ouvir.is_some(), self.ouvir_sai.is_some());
        self.fechar_mic();
        let ok = self.ligar_mic_em(p, true);
        self.voltar_a_ouvir(ouvia);
        ok
    }
    fn voltar_a_ouvir(&mut self, o: (bool, bool)) { if o.0 { self.ouvir_voz(true) } if o.1 { self.ouvir_saida(true) } }
    fn mic_perdido(&mut self, perdido: &str) {
        if dos_reais(false).iter().any(|p| p.nome == perdido) {
            if self.perda_mic.is_none_or(|t| t.elapsed().as_secs() > 15) { self.perda_mic = Some(Instant::now()); self.trocar_mic(None); return }
            self.fechar_mic(); GUARDA_MIC.devolver();
            return mudar(|s| s.erro_mic = Some("O microfone parou de funcionar. Clique para tentar de novo.".into()));
        }
        let Some(p) = substituto(false, perdido) else {
            self.fechar_mic(); GUARDA_MIC.devolver();
            self.mic_espera = true;
            mudar(|s| s.erro_mic = None);
            return self.aviso("Sem microfone. O FAH volta sozinho quando você conectar um.")
        };
        GUARDA_MIC.novo_original(&p.id);
        let nome = p.nome.clone();
        if self.trocar_mic(Some(p)) { self.aviso(format!("{perdido} saiu. O microfone passou para {nome}.")) }
    }

    // ---- both
    /// Cable screen "Verificar de novo" and the watcher: detects again and changes only what depends on it. Sound the user turned off stays off.
    pub fn refazer_cabo(&mut self) {
        if encerrando() { return }
        let (sem, ruim) = (direto::sem_cabo(), super::situacao().cabo.is_none_or(|c| c.estado != super::cabos::Estado::Achou));
        let (tinha, aberto) = (self.cabo.is_some(), self.entrada.is_some().then(|| self.cabo.as_ref().map(|c| c.tocar.id.clone())).flatten());
        let novo = self.conferir_cabo().cabo.map(|c| c.tocar.id);
        if direto::sem_cabo() {
            if aberto.is_some() { self.fechar_som(); GUARDA_SOM.devolver(); }
            if aberto.is_some() || self.cabo_caiu || ruim { self.ligar(true); }
            if self.sem_cabo_mic() { self.ligar_mic(false); }
        } else if let Some(novo) = novo {
            let mic = self.cabo_mic.as_ref().is_some_and(|c| c.tocar.id == novo);
            if mic { self.fechar_mic(); GUARDA_MIC.devolver(); }             // the mic's cable is the sound's now
            if aberto.as_ref().is_some_and(|a| *a != novo) { self.fechar_som(); GUARDA_SOM.devolver(); self.ligar(false); }
            else if self.direto.is_some() { self.fechar_som(); self.ligar(false); }                 // a cable showed up: everything it can do
            else if !tinha && aberto.is_none() && !sem { self.ligar(false); }
            if mic || self.sem_cabo_mic() { self.ligar_mic(false); }
        }
    }
    pub fn sem_cabo_mic(&self) -> bool { self.entrada_mic.is_none() && SITUACAO.lock().unwrap().sem_cabo_mic }

    pub fn devolver_padroes(&mut self) { self._avisos = None; GUARDA_SOM.devolver(); GUARDA_MIC.devolver(); log("saída: padrão do Windows devolvido"); }
    pub fn fechar_tudo(&mut self) {
        super::voz::PARAR.fetch_add(1, Relaxed);
        self.fechar_copias(); self.fechar_mic(); self.largar_abrigo(); self.fechar_som(); self.soltar_chamadas();
        GUARDA_SOM.devolver(); GUARDA_MIC.devolver();
        tela::soltar_tudo();                                 // before they go off
        self.desligar_ligados();
    }
}

/// What solves a missing path for the mic.
fn sem_segundo(som: Option<&Cabo>) -> &'static str {
    if som.is_some() { "Falta um segundo cabo para o microfone. No painel do Virtual Audio Cable, mude Cables para 2 e clique em Set." }
    else { "Para limpar a voz, a placa de som do PC precisa ter Mixagem estéreo e nada plugado nela. Se não tiver, só com o Virtual Audio Cable pago." }
}
