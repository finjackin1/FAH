//! Everything that moves sound: devices, cables, paths, mixer. One thread ("motor") owns the paths: screens and Windows events send it work.
mod abrigo;
pub mod ajustes;
#[allow(non_snake_case)]
pub mod aparelhos;
pub mod cabos;
mod cabos_uso;
mod caminhos;
mod chamadas;
pub mod copias;
pub mod direto;
pub mod fluxo;
pub mod mesa;
mod nomes;
pub mod placa;
pub mod programa;
pub mod surround;
pub mod tela;
mod uso;
mod vigia;
pub mod voz;

use crate::{base::log, mic, som};
use cabos::{Achado, Cabo};
use std::{collections::{HashMap, HashSet}, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}, mpsc}, time::{Duration, Instant}};

/// What the engine is doing, for the screens and the mixer thread.
#[derive(Clone, Default, Debug)]
pub struct Situacao {
    /// Real output / real mic in use (None = path off)
    pub saida: Option<String>, pub mic: Option<String>,
    /// Playing side of the mic cable; name programs record from
    pub cabo_mic: Option<String>, pub mic_nome: Option<String>,
    pub desvios: Vec<String>,
    pub erro_som: Option<String>, pub erro_mic: Option<String>,
    /// Last cable check (None = still checking)
    pub cabo: Option<Achado>, pub sem_cabo_mic: bool,
    /// Why the cable is not in 7.1 (None = it is, or not checked)
    pub sem71: Option<String>,
    pub ouvir: bool, pub ouvir_sai: bool, pub teste: voz::Teste,
}
pub static SITUACAO: Mutex<Situacao> = Mutex::new(Situacao { saida: None, mic: None, cabo_mic: None, mic_nome: None, desvios: Vec::new(), erro_som: None, erro_mic: None, cabo: None, sem_cabo_mic: false,
    sem71: None, ouvir: false, ouvir_sai: false, teste: voz::Teste::Vazio });
/// Moves when SITUACAO changes.
pub static VERSAO: AtomicU64 = AtomicU64::new(1);
/// Short notices waiting for the window.
pub static AVISOS: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub static ENCERRANDO: AtomicBool = AtomicBool::new(false);
pub static SOM: LazyLock<Arc<som::Painel>> = LazyLock::new(Default::default);
pub static MIC: LazyLock<Arc<mic::Painel>> = LazyLock::new(Default::default);

pub fn situacao() -> Situacao { SITUACAO.lock().unwrap().clone() }
pub fn mudar(f: impl FnOnce(&mut Situacao)) { f(&mut SITUACAO.lock().unwrap()); VERSAO.fetch_add(1, Relaxed); }
pub fn encerrando() -> bool { ENCERRANDO.load(Relaxed) }
/// Tests: the Windows default is a file and no cable is turned on or off.
pub fn simulando() -> bool { aparelhos::simulado(true).is_some() }

type Tarefa = Box<dyn FnOnce(&mut Motor) + Send>;
static CANAL: Mutex<Option<mpsc::Sender<(Instant, Tarefa)>>> = Mutex::new(None);
/// Work for the engine thread, now or later (dropped when the engine is not running, as in screen tests).
pub fn fazer(f: impl FnOnce(&mut Motor) + Send + 'static) { daqui(0, f) }
pub fn daqui(ms: u64, f: impl FnOnce(&mut Motor) + Send + 'static) { if let Some(c) = &*CANAL.lock().unwrap() { let _ = c.send((Instant::now() + Duration::from_millis(ms), Box::new(f))); } }

/// Starts the engine: sound and mic come on by themselves.
pub fn iniciar() {
    let (tx, rx) = mpsc::channel();
    *CANAL.lock().unwrap() = Some(tx);
    ajustes::aplicar_tudo();
    let _ = std::thread::Builder::new().name("motor".into()).spawn(move || { aparelhos::com(); let mut m = Motor::novo(); m.abrir_tudo(); m.laco(rx) });
}
/// Exit: Windows gets its own devices back first, then everything closes. Waits up to 8 s; the guardian finishes the rest.
pub fn encerrar(motivo: &str) {
    if ENCERRANDO.swap(true, Relaxed) { return }
    log(format!("saída ({motivo})"));
    crate::base::descarregar();
    if CANAL.lock().unwrap().is_none() { return }
    std::thread::spawn(|| { std::thread::sleep(Duration::from_secs(8)); log("saída travou: encerrando à força"); std::process::exit(1) });
    let (tx, rx) = mpsc::channel();
    fazer(move |m| { m.devolver_padroes(); let _ = tx.send(()); m.fechar_tudo(); let _ = tx.send(()); });
    // a stuck audio call must not keep Windows on the cable
    if rx.recv_timeout(Duration::from_millis(2500)).is_err() { log("motor ocupado: devolvendo daqui"); aparelhos::com(); aparelhos::GUARDA_SOM.devolver(); aparelhos::GUARDA_MIC.devolver(); abrigo::recolher(); direto::soltar_tudo(); tela::soltar_tudo(); }
    let _ = rx.recv_timeout(Duration::from_secs(7));
    mesa::MESA.soltar_pisos();
    log("saída: pronto");
}

pub struct Motor {
    cabo: Option<Cabo>, cabo_mic: Option<Cabo>,
    /// Sound without a cable; `saida` runs the effects then, and `entrada` stays empty
    direto: Option<direto::Direto>,
    saida: Option<fluxo::Saida>, entrada: Option<fluxo::Entrada>, saida_mic: Option<fluxo::Saida>, entrada_mic: Option<fluxo::Entrada>,
    cadeia_som: Arc<Mutex<som::Cadeia>>, cadeia_mic: Arc<Mutex<mic::Cadeia>>,
    /// Grows each time a path opens: a late "device lost" of an old path is ignored
    vez: u64, vez_som: u64, vez_mic: u64,
    som_espera: bool, mic_espera: bool, cabo_caiu: bool, mic_caiu: bool, perda_som: Option<Instant>, perda_mic: Option<Instant>, escolhida_falhou: Option<String>,
    ligados: HashSet<String>, recusados: HashSet<String>, parados: HashMap<&'static str, Vec<String>>, vigia_ate: Instant,
    novo_padrao: [Option<String>; 2], tratar_em: [Option<Instant>; 2], guardiao: bool,
    /// Games in 7.1 through a muted monitor, when there is no cable
    jogos: tela::Jogos,
    /// Muted output where the programs play while a recorder is open
    abrigo: Option<abrigo::Abrigo>, cuidado: abrigo::Cuidado,
    copias: copias::Copias, chamadas: chamadas::Chamadas, ouvir: Option<voz::Ouvindo>, ouvir_sai: Option<voz::Ouvindo>,
    /// Extra output for listening while the main sound is off
    saida_ouvir: Option<fluxo::Saida>, uso_mic: Option<Arc<()>>, faltas: u64, _avisos: Option<vigia::Registro>,
}

impl Motor {
    fn novo() -> Self {
        Self { cabo: None, cabo_mic: None, direto: None, saida: None, entrada: None, saida_mic: None, entrada_mic: None, cadeia_som: Arc::new(Mutex::new(som::Cadeia::nova(SOM.clone()))), cadeia_mic: Arc::new(Mutex::new(mic::Cadeia::nova(MIC.clone()))),
            vez: 0, vez_som: 0, vez_mic: 0, som_espera: false, mic_espera: false, cabo_caiu: false, mic_caiu: false, perda_som: None, perda_mic: None, escolhida_falhou: None,
            ligados: Default::default(), recusados: Default::default(), parados: Default::default(), vigia_ate: Instant::now() + Duration::from_secs(30), novo_padrao: [None, None], tratar_em: [None, None], guardiao: false,
            jogos: Default::default(), abrigo: None, cuidado: Default::default(), copias: Default::default(), chamadas: Default::default(), ouvir: None, ouvir_sai: None, saida_ouvir: None, uso_mic: None, faltas: 0, _avisos: None }
    }
    fn abrir_tudo(&mut self) {
        self.conferir_nomes();                                                   // renamed in Windows while FAH was closed
        self.adotar_ligados();
        chamadas::soltar_orfas();
        abrigo::assumir();
        direto::soltar_tudo();
        if tela::pendente() { aparelhos::GUARDA_SOM.devolver(); tela::restaurar() }
        self.ligar(false);
        self.ligar_mic(false);
        self._avisos = vigia::Registro::novo().inspect_err(|e| log(format!("vigiar aparelhos: {e}"))).ok();
        self.acertar_copias();
    }

    fn laco(&mut self, rx: mpsc::Receiver<(Instant, Tarefa)>) {
        let mut fila: Vec<(Instant, Tarefa)> = Vec::new();
        let ja = Instant::now();
        let (mut copias, mut chamadas, mut saude, mut direto, mut jogos) = (ja, ja, ja, ja, ja);
        loop {
            let agora = Instant::now();
            // next moment something is due; a steady PC with nothing copied wakes every 2 s
            let mut ate = self.vigia_ate.min(chamadas).min(saude).min(jogos);
            if self.ha_copias() { ate = ate.min(copias) }
            if self.direto.is_some() { ate = ate.min(direto) }
            if self.ha_desvios() { ate = ate.min(agora + Duration::from_millis(100)) }
            for t in self.tratar_em.iter().flatten() { ate = ate.min(*t) }
            if let Some(t) = fila.iter().map(|f| f.0).min() { ate = ate.min(t) }
            match rx.recv_timeout(ate.saturating_duration_since(agora)) { Ok(t) => { fila.push(t); fila.extend(rx.try_iter()) } Err(mpsc::RecvTimeoutError::Disconnected) => return, _ => {} }
            let agora = Instant::now();
            let mut i = 0;
            while i < fila.len() { if fila[i].0 <= agora { (fila.remove(i).1)(self) } else { i += 1 } }
            if encerrando() { continue }
            self.volume_desvios();
            for l in 0..2 { if self.tratar_em[l].is_some_and(|t| t <= agora) { self.tratar_em[l] = None; self.tratar(l == 0) } }
            if copias <= agora { copias = agora + Duration::from_millis(1500); if self.ha_copias() { self.acertar_copias() } }
            if chamadas <= agora { chamadas = agora + Duration::from_secs(2); if self.abrigo.is_none() && abrigo::pendente() { abrigo::recolher(); } if self.entrada.is_some() && !tela::em_uso() && let Some(id) = self.saida.as_ref().map(|s| s.id.clone()) { self.prender_chamadas(&id) } }
            if direto <= agora { direto = agora + Duration::from_secs(2); self.acertar_direto() }
            if jogos <= agora { self.vigiar_jogos(); jogos = Instant::now() + self.jogos.passo() }
            if saude <= agora { saude = agora + Duration::from_secs(15); self.saude() }
            if self.vigia_ate <= agora { self.vigia_ate = agora + Duration::from_secs(30); self.vigiar_cabos() }
        }
    }
    /// One log line only when something went wrong.
    fn saude(&mut self) {
        let f = self.cadeia_faltas();
        if f > self.faltas { log(format!("saúde: faltou som {} vezes em 15 s", f - self.faltas)) }
        self.faltas = f;
        if let Some(e) = MIC.erro.lock().unwrap().take() { log(format!("cancelar ruído não abriu: {e}")); self.aviso("O cancelamento de ruído não abriu neste PC. A voz passa sem ele.") }
    }
    pub fn aviso(&self, t: impl Into<String>) { aviso(t) }
}
pub fn aviso(t: impl Into<String>) { AVISOS.lock().unwrap().push(t.into()); VERSAO.fetch_add(1, Relaxed); }

/// "FAH.exe --guardiao <pid>": waits for that FAH to end; if it died, gives back what it had changed in Windows.
pub fn guardiao(pid: u32) {
    use windows::Win32::System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    unsafe { if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) { WaitForSingleObject(h, INFINITE); } }
    std::thread::sleep(Duration::from_millis(500));
    for g in [&aparelhos::GUARDA_SOM, &aparelhos::GUARDA_MIC] { if g.devolver() { log("guardião devolveu um padrão do Windows") } }
    abrigo::recolher();
    if !aparelhos::GUARDA_SOM.pendente() { tela::restaurar() }                 // before they go off: a device that is off cannot be changed
    if !aparelhos::GUARDA_SOM.pendente() && !aparelhos::GUARDA_MIC.pendente() { cabos_uso::desligar_orfaos() }
    chamadas::soltar_orfas();
    direto::soltar_tudo();
    abrigo::esperar_devolver(pid);
}
