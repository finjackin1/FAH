//! Início: the effect of one side as a big card with live bars; and the live screen of Cancelar ruído.
use crate::{Ini, Janela, Nav, app::app};
use fah::{base::{estado, salvar_em, sim}, espectro::{NB, Preguicosa}, motor::{self, MIC, SOM, ajustes, cabos::Estado}, predef::curto, util::agora};
use slint::ComponentHandle;
use std::{cell::{Cell, RefCell}, fmt::Write, rc::Rc, sync::atomic::Ordering::Relaxed};

const ONDAS: usize = 40;

struct Barras { alt: [[f32; NB]; 3], pico: [f32; NB], pico_em: [u64; NB], w: f32, h: f32, parado: bool, luz: f32 }
impl Default for Barras { fn default() -> Self { Self { alt: [[0.; NB]; 3], pico: [0.; NB], pico_em: [0; NB], w: 0., h: 0., parado: false, luz: 0. } } }

pub struct Inicio {
    ui: slint::Weak<Janela>, b: RefCell<Barras>, leitura: RefCell<Preguicosa>, lado: Cell<i32>,
    /// "Ligando…", hearing without FAH (key C held / fixed by the Mixer), last moment with sound
    espera: Cell<bool>, comparar: Cell<bool>, fixo: Cell<bool>, som_em: Cell<u64>, tocava: Cell<bool>, ondas: RefCell<[[f32; ONDAS]; 2]>,
}

/// Why the cable cannot be used.
pub fn motivo(s: &motor::Situacao) -> &'static str {
    match s.cabo.as_ref().map(|c| c.estado) { Some(Estado::Desativado) => "O cabo está desligado no Windows", Some(Estado::Servico) => "O som do Windows não respondeu", _ => "Nenhum aparelho de som" }
}
/// Why there is no clean mic, and the two ways to have it.
pub const SEM_MIC: &str = "Para limpar a voz, a placa de som do PC precisa ter Mixagem estéreo e nada plugado nela. Se não tiver, só com o Virtual Audio Cable pago.";
pub fn sem_som(s: &motor::Situacao) -> bool { s.saida.is_none() && s.cabo.as_ref().is_some_and(|c| c.estado != Estado::Achou) }
fn num1(v: f64) -> String { let r = (v * 10.).round() / 10.; if r == 0. { "0".into() } else { r.to_string().replace('.', ",") } }

impl Inicio {
    pub fn novo(ui: &Janela) -> Rc<Self> {
        let s = Rc::new(Self { ui: ui.as_weak(), b: RefCell::default(), leitura: Default::default(), lado: Cell::new(0), espera: Cell::default(), comparar: Cell::default(), fixo: Cell::default(), som_em: Cell::new(0), tocava: Cell::default(), ondas: RefCell::new([[0.; ONDAS]; 2]) });
        let t = ui.global::<Ini>();
        macro_rules! liga { ($on:ident, |$r:ident $(, $a:ident)*| $f:expr) => { { let $r = s.clone(); t.$on(move |$($a),*| { $f; }) } } }
        liga!(on_medidas, |r, w, h| if w > 50. && h > 20. { { let mut b = r.b.borrow_mut(); (b.w, b.h, b.parado) = (w, h, false); } r.barras(0.) });
        liga!(on_chave, |r| r.chave());
        liga!(on_abre, |_r| app(|a| a.ir("ruido")));
        liga!(on_volta, |_r| app(|a| a.ir("inicio")));
        liga!(on_tecla_mudo, |_r| app(|a| { a.ir("config"); a.ajustes.escolher_mudo() }));
        liga!(on_aperta, |r| r.botao());
        s.pintar();
        s
    }
    fn mic(&self) -> bool { self.ui.upgrade().is_some_and(|ui| { let n = ui.global::<Nav>(); n.get_ini() == 1 || n.get_tela() == "ruido" }) }
    fn chave(&self) {
        let (mic, s) = (self.mic(), motor::situacao());
        if mic && s.sem_cabo_mic && s.mic.is_none() { return app(|a| a.recado_por(s.erro_mic.as_deref().unwrap_or(SEM_MIC), 5000)) }
        if !mic && sem_som(&s) { return app(|a| a.recado_por(&motivo(&s), 5000)) }
        let k = if mic { "ruido" } else { "som71" };
        salvar_em("ligado", k, !sim(&estado("ligado")[k], true));
        ajustes::chaves();
        app(|a| a.dock()); self.pintar();
    }
    fn botao(&self) {
        let (mic, s) = (self.mic(), motor::situacao());
        if mic { if s.sem_cabo_mic && s.mic.is_none() { return app(|a| a.cabo.abrir()) } self.esperar(); motor::fazer(|m| { m.ligar_mic(true); }) }
        else if sem_som(&s) { app(|a| a.cabo.abrir()) } else { self.esperar(); motor::fazer(|m| { m.ligar(true); }) }
    }
    fn esperar(&self) { self.espera.set(true); self.pintar(); let v = motor::VERSAO.load(Relaxed); motor::fazer(move |_| { if motor::VERSAO.load(Relaxed) == v { motor::mudar(|_| {}) } }) }

    // ---- hearing without FAH
    pub fn comparando(&self) -> bool { self.comparar.get() }
    fn comparar(&self, on: bool) { if self.comparar.replace(on) != on { SOM.desviar.store(on, Relaxed); self.pintar() } }
    /// Mixer > Ouvir > "Sem o FAH": stays until turned off.
    pub fn fixar(&self, on: bool) { self.fixo.set(on); self.comparar(on) }
    pub fn segurar(&self) -> bool { if !self.mic() && motor::situacao().saida.is_some() { self.comparar(true); true } else { false } }
    pub fn soltar(&self) { if !self.fixo.get() { self.comparar(false) } }

    /// Texts and buttons of the card.
    pub fn pintar(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (t, s, mic, l) = (ui.global::<Ini>(), motor::situacao(), self.mic(), estado("ligado"));
        self.espera.set(self.espera.get() && if mic { s.mic.is_none() && s.erro_mic.is_none() } else { s.saida.is_none() && s.erro_som.is_none() });
        if s.saida.is_none() && self.comparar.get() { self.fixo.set(false); self.comparar.set(false); SOM.desviar.store(false, Relaxed) }
        if self.lado.replace(mic as i32) != mic as i32 { let mut b = self.b.borrow_mut(); let (w, h) = (b.w, b.h); *b = Barras { w, h, ..Default::default() } }
        t.set_lado(mic as i32);
        t.set_ligado(sim(&l[if mic { "ruido" } else { "som71" }], true));
        let on = t.get_ligado();
        let nome_de = |n: Option<String>, vazio: &str| n.map_or(vazio.to_string(), |n| curto(&n, &[]));
        let padrao = |saida: bool| motor::aparelhos::padrao(saida).and_then(|id| motor::mesa::MESA.retrato.lock().unwrap()[!saida as usize].disps.iter().find(|d| d.id == id).map(|d| d.nome.clone()));
        let (mut botao, mut ic) = ("", 0);
        let (nome, linha, etiqueta, aparelho, sub, erro);
        if mic {
            let lig = s.mic.is_some();
            let falta = s.sem_cabo_mic && !lig;
            (nome, linha) = ("Cancelar ruído", if on { "Automático" } else { "Desligado: a voz passa direto" });
            etiqueta = if lig { "Sua voz" } else { "Microfone" };
            aparelho = nome_de(s.mic.clone().or_else(|| padrao(false)), "Seu microfone");
            erro = s.erro_mic.is_some() && !lig && !falta;
            sub = if self.espera.get() { "Ligando…" } else if falta { "A limpeza não funciona neste PC. O microfone segue normal" } else if erro { "O microfone não ligou" } else if lig { "Limpando a sua voz para as chamadas e jogos" } else { "Desligado: os programas ouvem o seu microfone direto, sem limpeza" }.to_string();
            if falta { botao = "Ver o que fazer" } else if !lig { botao = "Ligar o microfone"; ic = 2 }
        } else {
            let (lig, sem) = (s.saida.is_some(), sem_som(&s));
            let toca = self.tocando(&s);
            self.tocava.set(toca);
            (nome, linha) = ("Som 3D", if motor::tela::em_uso() { "7.1 do jogo, pelo Windows Sonic" } else if s.sem71.is_none() { "Com caixas no alto e atrás de você" } else if motor::direto::sem_cabo() { "Pronto para música, vídeo e jogos" } else { "Seu cabo só passa estéreo" });
            etiqueta = if self.comparar.get() { "Sem o FAH" } else if !lig { "Desligado" } else if toca { "Tocando agora" } else { "Pronto" };
            aparelho = nome_de(s.saida.clone().or_else(|| padrao(true)), "Seu fone");
            erro = s.erro_som.is_some() && !lig && !sem;
            sub = if self.espera.get() { "Ligando…".into() } else if sem { format!("{}: o som vai direto para o fone", motivo(&s)) } else if erro { format!("O som não ligou: {}", s.erro_som.clone().unwrap_or_default()) }
                else if !lig { "Desligado: o Windows toca direto no fone".into() } else if self.comparar.get() { if self.fixo.get() { "Ouvindo sem o FAH. Para voltar: Mixer › Ouvir › Desligado." } else { "Ouvindo sem o FAH. Solte para voltar." }.into() }
                else if toca { format!("Som tocando → {aparelho}") } else { format!("Nada tocando · pronto em {aparelho}") };
            botao = if sem { "Ver o que fazer" } else if erro { "Tentar de novo" } else if !lig { ic = 1; "Ligar o som" } else { "" };
        }
        t.set_nome(nome.into()); t.set_linha(linha.into()); t.set_etiqueta(etiqueta.into()); t.set_aparelho(aparelho.into()); t.set_sub(sub.into()); t.set_erro(erro);
        t.set_botao(botao.into()); t.set_botao_forte(!botao.is_empty()); t.set_botao_ic(ic);
        if ui.global::<Nav>().get_tela() == "ruido" { self.ao_vivo(&ui) }
    }
    fn tocando(&self, s: &motor::Situacao) -> bool { s.saida.is_some() && self.som_em.get() > 0 && agora() - self.som_em.get() < 1500 }

    /// ~30/s while Início is on screen.
    pub fn quadro(&self, dt: f32) {
        let mic = self.mic();
        if !mic { if SOM.pico.tomar() > 0.003 { self.som_em.set(agora()) } if self.tocando(&motor::situacao()) != self.tocava.get() { self.pintar() } }
        self.barras(dt);
    }
    fn barras(&self, dt: f32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let t = ui.global::<Ini>();
        let mic = self.mic();
        let mut leitura = self.leitura.borrow_mut();
        let l = leitura.abrir();
        let lido = if mic { l.ruido(&MIC.esp_ruido) } else { l.par(&SOM.esp, true) };
        let norm = |db: f32| ((db + 66.) / 60.).clamp(0., 1.);
        let mut b = self.b.borrow_mut();
        if b.w == 0. { return }
        let (mut vivas, mut soma, ja) = (false, 0., agora());
        let nc = t.get_ligado();
        for k in 0..NB {
            let metas = lido.as_ref().map_or([0.; 3], |[a, d]| if mic { let f = norm(a[k]); [f, f, norm(a[k] + if nc { d[k] } else { 0. })] } else { [norm(a[k]), norm(d[k]), 0.] });
            for (i, m) in metas.into_iter().enumerate() { let x = &mut b.alt[i][k]; *x = if m > *x { *x + (m - *x) * 0.7 } else { m.max(*x - 0.8 * dt) }; vivas |= *x > 0. }
            let topo = b.alt[0][k].max(b.alt[1][k]);
            soma += topo;
            if topo >= b.pico[k] { b.pico[k] = topo; b.pico_em[k] = ja } else if ja - b.pico_em[k] > 700 { b.pico[k] = topo.max(b.pico[k] - 0.3 * dt) }
            vivas |= b.pico[k] > 0.02;
        }
        let luz = if vivas { 0.2 + 0.8 * (soma / NB as f32 * 2.).min(1.) } else { 0. };
        b.luz += (luz - b.luz) * (1. - (-dt / 0.09).exp());
        if b.luz < 0.005 { b.luz = 0. }
        t.set_luz((b.luz * 100.).round() / 100.);
        if !vivas && b.parado { return }
        b.parado = !vivas;
        t.set_silencio(!vivas as i32 as f32);
        let (vao, h) = (5., b.h);
        let lw = (b.w - vao * (NB - 1) as f32) / NB as f32;
        // on whole pixels: sharp and cheaper to draw
        let z = ui.window().scale_factor();
        let px = |v: f32| (v * z).round() / z;
        let mut s: [String; 4] = Default::default();
        for k in 0..NB {
            let x = k as f32 * (lw + vao); let (x, lw) = (px(x), px(lw));
            if !vivas { let _ = write!(s[3], "M{:.2} {:.2}a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z", x + lw / 2. - 2., h - 2.); continue }
            // the lowest bar has rounded feet hidden by the axis: plain boxes
            let mut caixa = |i: usize, de: f32, ate: f32| { let _ = write!(s[i], "M{x:.2} {:.2}h{lw:.2}V{:.2}h-{lw:.2}Z", px(h - ate * h), px(h - de * h)); };
            let a = b.alt[0][k].max(0.02);
            let topo = a.max(b.alt[1][k]);
            caixa(0, 0., a);
            if mic { if b.alt[2][k] - topo > 0.02 { caixa(1, topo, b.alt[2][k]) } } else if topo - a > 0.02 { caixa(1, a, topo) }
            if b.pico[k] > 0.02 { let y = px(h - b.pico[k] * h); let _ = write!(s[2], "M{x:.2} {y:.2}h{lw:.2}v2h-{lw:.2}Z"); }
        }
        let [a, m, p, q] = s;
        if vivas { t.set_base(a.into()); t.set_mais(m.into()); t.set_picos(p.into()) } else { t.set_pontos(q.into()) }
    }

    /// Every 100 ms on the Cancelar ruído screen: before / after strips and what it adjusted by itself.
    pub fn ao_vivo_passo(&self) {
        { let mut o = self.ondas.borrow_mut(); for (l, p) in [&MIC.pico_ent, &MIC.pico].into_iter().enumerate() { o[l].rotate_left(1); o[l][ONDAS - 1] = p.tomar() } }
        if let Some(ui) = self.ui.upgrade() { self.ao_vivo(&ui) }
    }
    fn ao_vivo(&self, ui: &Janela) {
        let t = ui.global::<Ini>();
        let o = self.ondas.borrow();
        let (lw, lh) = (t.get_onda_w(), t.get_onda_h());
        let desenho = |h: &[f32; ONDAS]| { let mut s = String::new(); let q = lw / ONDAS as f32;
            for (i, p) in h.iter().enumerate() { let a = ((20. * (p + 1e-6).log10() + 60.) / 60. * lh).clamp(0.04 * lh, lh); let g = 0.216 * q; let _ = write!(s, "M{:.1} {:.1}h{:.1}v{a:.1}h-{:.1}Z", i as f32 * q + g / 2., (lh - a) / 2., q - g, q - g); } s };
        t.set_onda_a(desenho(&o[0]).into()); t.set_onda_d(desenho(&o[1]).into());
        // background drop: the quiet quarter of the last 4 s
        let mut ix: Vec<usize> = (0..ONDAS).filter(|i| o[0][*i] > 1e-4).collect();
        ix.sort_by(|a, b| o[0][*a].total_cmp(&o[0][*b])); ix.truncate(10);
        let e = |h: &[f32; ONDAS]| ix.iter().map(|i| h[*i] * h[*i]).sum::<f32>() / ix.len() as f32 + 1e-12;
        let db = if ix.len() < 5 { 0. } else { 10. * (e(&o[0]) / e(&o[1])).log10() };
        t.set_menos(if db >= 1. { format!("−{} dB de ruído", db.round()) } else { String::new() }.into());
        let vivo = motor::situacao().mic.is_some() && t.get_ligado();
        let snr = MIC.voz.ler() - MIC.piso.ler();
        t.set_ambiente(if !vivo || !snr.is_finite() || MIC.voz.ler() == 0. { "Ouvindo…" } else if snr >= 30. { "Silencioso" } else if snr >= 15. { "Um pouco de barulho" } else { "Barulhento" }.into());
        let g = f64::from(MIC.ganho.ler());
        t.set_volume(if vivo { format!("{}{} dB", if g >= 0.05 { "+" } else { "" }, num1(g)) } else { "—".into() }.into());
        t.set_tosses(if vivo { format!("{} · {}", MIC.tosses.load(Relaxed), MIC.risos.load(Relaxed)) } else { "—".into() }.into());
    }
}
