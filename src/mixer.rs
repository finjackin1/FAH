//! Mixer screen: devices, programs, copies, meters. Shows what the engine sees (motor::mesa) and keeps what the user just moved for a moment,
//! so a slower answer never pulls a control back. Tests and photos use sample data with the same rules.
use crate::{Aparelho, Barrinha, Janela, LinhaPop, Mix, Opcao, Prog, app::app, icones, sistema};
use fah::{predef::primeiro, motor::{self, Situacao, aparelhos::{self, LIGADO}, copias::{self, Vol}, mesa::{self, MESA}}, util::agora};
use slint::{Color, ComponentHandle, Image, Model, ModelRc, VecModel};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::atomic::Ordering::Relaxed};

#[derive(Clone)]
struct Programa { x: String, n: String, v: i32, mudo: bool, fechado: bool, img: Option<Image> }
/// ic: 0 headphones, 1 box, 2 mic. byp: 0 off, 1 on, 2 waiting.
#[derive(Clone)]
struct Disp { id: String, n: String, desc: String, ic: i32, vol: i32, mudo: bool, byp: i32, formato: String, canais: String, fixos: Vec<Programa> }
#[derive(Default, Clone, Copy)]
struct Medida { alvo: f32, n: f32, pk: f32, seg: f32 }
/// One side; `padrao` = the Windows default (past the end = none).
#[derive(Default)]
struct Lado { ds: Vec<Disp>, padrao: usize, soltos: Vec<Programa>, desligados: Vec<(String, String)> }

#[derive(Default)]
struct Mesa {
    lados: [Lado; 2], clones: HashMap<String, Vec<String>>, injeta: Vec<String>, sem_cabo_mic: bool, vols: HashMap<String, Vol>,
    med: HashMap<String, [Medida; 2]>, niv: HashMap<String, f32>, sorte: u32,
    /// false = sample data, nothing goes to the engine
    real: bool, versao: u64, abriu: u64, espera_pad: [Option<(String, u64)>; 2], volta: u32, recente: HashMap<String, u64>, roda: Option<(String, u64)>, saindo: [Vec<(Prog, usize, u64)>; 2],
    /// open window: kind ("" none, prog, caixa, fmt, off, ouvir), device or program key, device it was opened from, copy kind
    pop: (String, String, String, i32), formatos: Vec<aparelhos::Formato>, lidos: bool, ouvindo: [i32; 2], motivo: [String; 2],
}

const LADO: [&str; 2] = mesa::LADOS;
/// What the user moved wins over the engine for this long (ms).
const MEU: u64 = 1200;
/// While the screen opens (ms) things are simply there; only what comes or goes later is animated.
const ABRE: u64 = 700;
/// Longest wait for Windows to confirm a new default device (ms).
const PAD: u64 = 6000;
const OUVIR: [&[(&str, &str, &str)]; 2] = [&[("nada", "Desligado", "Você ouve o som já tratado pelo FAH"), ("sem", "Sem o FAH", "Você ouve o som original do PC, sem equalizador nem efeitos")],
    &[("nada", "Desligado", "Não ouvir nada no fone"), ("voz", "Minha voz", "Você ouve a voz como os outros vão ouvir"), ("sai", "O que sai no microfone", "Sua voz e os programas mandados para o microfone")]];

/// -60..0 dB on 0..1
fn em_db(v: f32) -> f32 { if v > 0.001 { (1. + v.log10() / 3.).min(1.) } else { 0. } }
/// Whole bar in one color: green up to -30 dB, yellow -14, orange -7, red 0.
fn cor_de(n: f32) -> Color {
    const C: [(f32, [f32; 3]); 4] = [(0.5, [48., 209., 88.]), (0.77, [255., 214., 10.]), (0.89, [255., 140., 10.]), (1., [255., 69., 58.])];
    let i = C.iter().position(|c| n <= c.0).unwrap_or(3);
    let (a, b) = (C[i.saturating_sub(1)], C[i]);
    let t = if i == 0 { 0. } else { (n - a.0) / (b.0 - a.0) };
    let m = |j: usize| (a.1[j] + (b.1[j] - a.1[j]) * t).round() as u8;
    Color::from_rgb_u8(m(0), m(1), m(2))
}
fn khz(t: u32) -> String { format!("{} kHz", (f64::from(t) / 1000.).to_string().replace('.', ",")) }
fn canais(c: u16) -> String { match c { 1 => "Mono".into(), 2 => "Estéreo".into(), 6 => "5.1".into(), 8 => "7.1".into(), n => format!("{n} canais") } }

/// Only what changed: rows with the same key stay the same thing on screen (they slide), new ones come in, gone ones leave.
fn poe<T: Clone + PartialEq + 'static, K: PartialEq>(atual: ModelRc<T>, novo: Vec<T>, chave: impl Fn(&T) -> K, troca: impl FnOnce(ModelRc<T>)) {
    let Some(m) = atual.as_any().downcast_ref::<VecModel<T>>() else { return troca(ModelRc::new(VecModel::from(novo))) };
    for i in (0..m.row_count()).rev() { let k = chave(&m.row_data(i).unwrap()); if !novo.iter().any(|n| chave(n) == k) { m.remove(i); } }
    for (i, n) in novo.into_iter().enumerate() {
        match m.row_data(i) { Some(a) if a == n => {} Some(a) if chave(&a) == chave(&n) => m.set_row_data(i, n), _ => {
            if let Some(j) = (i + 1..m.row_count()).find(|j| chave(&m.row_data(*j).unwrap()) == chave(&n)) { m.remove(j); }
            m.insert(i, n) } }
    }
}
fn poe_n<T: Clone + PartialEq + 'static>(atual: ModelRc<T>, novo: Vec<T>, troca: impl FnOnce(ModelRc<T>)) {
    if atual.row_count() != novo.len() || atual.as_any().downcast_ref::<VecModel<T>>().is_none() { return troca(ModelRc::new(VecModel::from(novo))) }
    for (i, v) in novo.into_iter().enumerate() { if atual.row_data(i).as_ref() != Some(&v) { atual.set_row_data(i, v) } }
}

impl Mesa {
    fn amostra() -> Self {
        let p = |n: &str, v| Programa { x: n.to_lowercase(), n: n.into(), v, mudo: false, fechado: false, img: None };
        let ic = |c: &str| Image::load_from_svg_data(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 48 48"><circle cx="24" cy="24" r="22" fill="{c}"/><path d="M14 19c7-2 14-1 20 2M15 25c6-1.5 11-1 16 1.5M16 31c5-1 9-.5 13 1" stroke="#000" stroke-width="3" fill="none" stroke-linecap="round"/></svg>"##).as_bytes()).ok();
        let d = |id: &str, n: &str, ic, vol, fixos| Disp { id: id.into(), n: n.into(), desc: n.into(), ic, vol, mudo: false, byp: 0, formato: "48 kHz".into(), canais: "Estéreo".into(), fixos };
        Self { lados: [
            Lado { ds: vec![d("fone", "Fone de ouvido", 0, 72, vec![]), d("caixa", "Caixas de som", 1, 40, vec![]), d("tv", "LG HDR 4K", 1, 100, vec![p("Vídeo", 70), p("Steam", 50)])],
                soltos: vec![p("Spotify", 100), Programa { img: ic("#4c8bf5"), ..p("Chrome", 80) }, p("Discord", 100)], ..Default::default() },
            Lado { ds: vec![d("micfone", "Mic do fone", 2, 80, vec![]), d("cam", "Webcam C920", 2, 65, vec![Programa { img: ic("#a970ff"), ..p("OBS", 100) }])], soltos: vec![p("Discord", 100)], ..Default::default() },
        ], sorte: 7, motivo: ["O som não está passando pelo FAH".into(), "Ligue o microfone na tela Início para ouvir".into()], ..Default::default() }
    }

    fn mexeu(&mut self, k: impl Into<String>) { self.recente.insert(k.into(), agora()); }
    fn fresco(&self, k: &str) -> bool { self.recente.get(k).is_some_and(|t| agora() - t < MEU) }
    /// Engine -> screen. true = something changed.
    fn ler(&mut self) -> bool {
        if !self.real { return false }
        let (cl, inj, by) = (copias::clones(), copias::injetados(), [copias::desvios(0), copias::desvios(1)]);
        let s = motor::situacao();
        let v = MESA.versao.load(Relaxed);
        let estado_byp = |l: usize, id: &String| if !by[l].contains(id) { 0 } else if s.desvios.contains(id) { 1 } else { 2 };
        let copias_novas = !self.fresco("copias") && (cl != self.clones || inj != self.injeta);
        let byp_novo = !self.fresco("byp") && (0..2).any(|l| self.lados[l].ds.iter().any(|d| d.byp != estado_byp(l, &d.id)));
        // something moved by the user is about to be free again: the last picture counts once more
        let venceu = self.recente.values().any(|t| agora() - t >= MEU) || self.espera_pad.iter().flatten().any(|(_, t)| agora() - t > PAD);
        self.recente.retain(|_, t| agora() - *t < MEU);
        self.sem_cabo_mic = s.sem_cabo_mic && s.mic.is_none();
        if v == self.versao && !copias_novas && !byp_novo && !venceu { return false }
        self.versao = v;
        if !self.fresco("copias") { (self.clones, self.injeta) = (cl, inj) }
        let r = MESA.retrato.lock().unwrap().clone();
        for l in 0..2 {
            let prog = |m: &Self, p: &mesa::Programa| { let k = format!("{}:{}", LADO[l], p.x); let meu = m.fresco(&k).then(|| m.prog(&k)).flatten();
                Programa { x: p.x.clone(), n: p.n.clone(), v: meu.map_or(p.vol, |m| m.v), mudo: meu.map_or(p.mudo, |m| m.mudo), fechado: !p.aberto, img: icones::icone(&p.exe, &p.x, |a| a.mixer.refazer()) } };
            let presos = self.fresco("fixos");
            let ds: Vec<Disp> = r[l].disps.iter().map(|d| { let k = format!("{}:{}", LADO[l], d.id); let meu = self.lados[l].ds.iter().find(|m| m.id == d.id);
                let vol = meu.filter(|_| self.fresco(&k)).map_or((d.vol, d.mudo), |m| (m.vol, m.mudo));
                Disp { ic: l as i32 * 2, vol: vol.0, mudo: vol.1, byp: if self.fresco("byp") { meu.map_or(0, |m| m.byp) } else { estado_byp(l, &d.id) }, formato: d.formato.map(|f| khz(f.taxa)).unwrap_or_default(), canais: d.formato.map(|f| canais(f.canais)).unwrap_or_default(),
                    fixos: match meu.filter(|_| presos) { Some(m) => m.fixos.clone(), None => d.fixos.iter().map(|p| prog(self, p)).collect() }, id: d.id.clone(), n: d.nome.clone(), desc: d.desc.clone() } }).collect();
            let soltos: Vec<Programa> = if presos { self.lados[l].soltos.clone() } else { r[l].soltos.iter().map(|p| prog(self, p)).collect() };
            // the chosen default stays on screen until Windows confirms it (Bluetooth takes its time), 6 s at most
            let real = r[l].disps.iter().position(|d| d.padrao);
            if self.espera_pad[l].as_ref().is_some_and(|(id, t)| agora() - t > PAD || real.is_some_and(|i| r[l].disps[i].id == *id)) { self.espera_pad[l] = None }
            let padrao = self.espera_pad[l].as_ref().and_then(|(id, _)| ds.iter().position(|d| d.id == *id)).or(real).unwrap_or(usize::MAX);
            // programs that stopped shrink away in their place
            if agora() - self.abriu < ABRE { self.saindo[l].clear() } else { for (i, p) in self.lados[l].soltos.iter().enumerate() { if !soltos.iter().any(|n| n.x == p.x) { let v = Prog { sai: true, ..self.vis_prog(l, p) }; self.saindo[l].push((v, i, agora())) } } }
            let novos: Vec<String> = soltos.iter().map(|p| format!("{}:{}", LADO[l], p.x)).collect();
            self.saindo[l].retain(|s| !novos.iter().any(|k| s.0.k == k.as_str()));
            self.lados[l] = Lado { ds, padrao, soltos, desligados: r[l].desligados.clone() };
        }
        true
    }

    fn lado(k: &str) -> usize { k.starts_with("mic:") as usize }
    fn disp(&self, k: &str) -> Option<&Disp> { let id = k.split_once(':')?.1; self.lados[Self::lado(k)].ds.iter().find(|d| d.id == id) }
    fn disp_mut(&mut self, k: &str) -> Option<&mut Disp> { let id = k.split_once(':')?.1; self.lados[Self::lado(k)].ds.iter_mut().find(|d| d.id == id) }
    fn prog(&self, k: &str) -> Option<&Programa> { let x = k.split_once(':')?.1; let l = &self.lados[Self::lado(k)]; l.soltos.iter().chain(l.ds.iter().flat_map(|d| &d.fixos)).find(|p| p.x == x) }
    fn prog_mut(&mut self, k: &str) -> Option<&mut Programa> { let x = k.split_once(':')?.1; let l = &mut self.lados[Self::lado(k)]; l.soltos.iter_mut().chain(l.ds.iter_mut().flat_map(|d| &mut d.fixos)).find(|p| p.x == x) }
    fn e_padrao(&self, k: &str) -> bool { let l = &self.lados[Self::lado(k)]; l.ds.get(l.padrao).is_some_and(|d| k.ends_with(&d.id)) }
    fn padrao(&self, l: usize) -> Option<&Disp> { self.lados[l].ds.get(self.lados[l].padrao) }

    fn volume(&mut self, k: &str, v: i32) {
        let Some(d) = self.disp_mut(k) else { return };
        if d.vol == v { return }
        d.vol = v; let id = d.id.clone(); self.mexeu(k);
        if self.real { MESA.fazer(move |m| m.volume(&id, v)) }
    }
    fn mudo(&mut self, k: &str) { if let Some(d) = self.disp_mut(k) { d.mudo = !d.mudo; let (id, m) = (d.id.clone(), d.mudo); self.mexeu(k); if self.real { MESA.fazer(move |x| x.mudo(&id, m)) } } }
    fn tornar_padrao(&mut self, k: &str) {
        let (l, real) = (Self::lado(k), self.real);
        let Some(i) = self.lados[l].ds.iter().position(|d| k.ends_with(&d.id)).filter(|i| *i != self.lados[l].padrao) else { return };
        self.lados[l].padrao = i;
        if real { self.espera_pad[l] = Some((self.lados[l].ds[i].id.clone(), agora())) }
        let f = std::mem::take(&mut self.lados[l].ds[i].fixos);      // on the default they need no box: back to the row
        if real {
            for p in &f { let (x, n) = (p.x.clone(), p.n.clone()); MESA.fazer(move |m| m.fixar(l, &x, &n, None)) }
            let id = self.lados[l].ds[i].id.clone();
            motor::fazer(move |m| { m.trocar_padrao(l == 0, &id); MESA.fazer(|m| m.enumerar()) });
        }
        self.lados[l].soltos.extend(f);
        self.mexeu("fixos");
    }
    fn desvio(&mut self, k: &str) {
        let (l, e_pad, real) = (Self::lado(k), self.e_padrao(k), self.real);
        let Some(d) = self.disp_mut(k) else { return };
        let on = d.byp == 0;
        d.byp = if !on { 0 } else if l == 0 && e_pad { 2 } else { 1 };
        let id = d.id.clone(); self.mexeu("byp");
        if real { motor::fazer(move |m| m.desviar(l, &id, on)) }
        if on && l == 1 { app(|a| a.recado("Bypass do microfone ligado: use fone, na caixa de som ele microfona")) }
    }

    // ---- copies
    fn clonado(&self, x: &str, n: &str) -> bool { self.clones.get(x).is_some_and(|c| c.iter().any(|y| y == n)) }
    fn injetado(&self, x: &str) -> bool { self.injeta.iter().any(|y| y == x) }
    fn clonar(&mut self, x: &str, ap: &str, on: bool) {
        let c = self.clones.entry(x.into()).or_default(); c.retain(|y| y != ap); if on { c.push(ap.into()) }
        if c.is_empty() { self.clones.remove(x); }
        self.mexeu("copias");
        if self.real { let (x, ap) = (x.to_string(), ap.to_string()); motor::fazer(move |m| m.clonar(&x, &ap, on)) }
    }
    fn injetar(&mut self, x: &str, on: bool) {
        self.injeta.retain(|y| y != x); if on { self.injeta.push(x.into()) }
        self.mexeu("copias");
        if !self.real { return }
        let y = x.to_string(); motor::fazer(move |m| m.injetar(&y, on));
        let s = motor::situacao();
        if on && s.mic.is_none() {
            motor::fazer(|m| { m.ligar_mic(true); });
            let t = if s.sem_cabo_mic { s.erro_mic.unwrap_or(crate::inicio::SEM_MIC.into()) } else { "Liguei o microfone do FAH: quem está na chamada ouve junto com a sua voz".into() };
            app(|a| a.recado_por(&t, if s.sem_cabo_mic { 5000 } else { 2200 }));
        }
    }
    /// Programs also playing on this device (default mic: the ones sent into the call).
    fn copias_de(&self, l: usize, d: &Disp) -> Vec<Programa> {
        let achar = |x: &String| self.prog(&format!("som:{x}")).cloned().unwrap_or(Programa { x: x.clone(), n: x.clone(), v: 100, mudo: false, fechado: false, img: None });
        if l == 1 { return if self.padrao(1).is_some_and(|p| p.id == d.id) { self.injeta.iter().map(achar).collect() } else { vec![] } }
        let mut v: Vec<&String> = self.clones.iter().filter(|c| c.1.contains(&d.n)).map(|c| c.0).collect(); v.sort(); v.into_iter().map(achar).collect()
    }
    fn ap_de(&self, p: &Prog) -> String { if p.cp == 2 { "mic".into() } else { self.disp(&p.de).map(|d| d.n.clone()).unwrap_or_default() } }
    fn vol_salvo(&self, ap: &str, x: &str) -> Vol { self.vols.get(&copias::chave(ap, x)).copied().unwrap_or_else(|| if self.real { copias::vol(ap, x) } else { Vol::default() }) }
    /// What the copy plays now: its own volume, or the program's while it follows it.
    fn vol_copia(&self, ap: &str, x: &str) -> Vol { let v = self.vol_salvo(ap, x); if v.segue { let p = self.prog(&format!("som:{x}")); Vol { vol: p.map_or(100, |p| p.v), mudo: p.is_some_and(|p| p.mudo), segue: true } } else { v } }
    fn por_copia(&mut self, ap: &str, x: &str, v: Vol) { self.vols.insert(copias::chave(ap, x), v); if self.real { copias::por_vol(ap, x, v) } }

    fn prog_volume(&mut self, p: &Prog, v: i32) {
        let x = p.k.split_once(':').map_or("", |k| k.1).to_string();
        if p.cp > 0 { let ap = self.ap_de(p); return self.por_copia(&ap, &x, Vol { vol: v, mudo: false, segue: false }) }
        let Some(q) = self.prog_mut(&p.k).filter(|q| !q.fechado && q.v != v) else { return };
        q.v = v; self.mexeu(p.k.as_str());
        if self.real { let l = Self::lado(&p.k); MESA.fazer(move |m| m.volume_programa(l, &x, Some(v), None)) }
    }
    fn prog_mudo(&mut self, p: &Prog) {
        let x = p.k.split_once(':').map_or("", |k| k.1).to_string();
        if p.cp > 0 { let ap = self.ap_de(p); let (a, s) = (self.vol_copia(&ap, &x), self.vol_salvo(&ap, &x)); return self.por_copia(&ap, &x, Vol { vol: if a.segue && s.vol == 100 { a.vol } else { s.vol }, mudo: !a.mudo, segue: false }) }
        let Some(q) = self.prog_mut(&p.k).filter(|q| !q.fechado) else { return };
        q.mudo = !q.mudo; let m = q.mudo; self.mexeu(p.k.as_str());
        if self.real { let l = Self::lado(&p.k); MESA.fazer(move |t| t.volume_programa(l, &x, None, Some(m))) }
    }
    fn segue(&mut self, p: &Prog) { let (ap, x) = (self.ap_de(p), p.k[4..].to_string()); let v = self.vol_salvo(&ap, &x); self.por_copia(&ap, &x, Vol { segue: !v.segue, ..v }) }
    fn parar(&mut self, p: &Prog) { let x = p.k[4..].to_string(); if p.cp == 2 { self.injetar(&x, false) } else { let ap = self.ap_de(p); self.clonar(&x, &ap, false) } }

    /// 0 = cannot be dropped here, 1 = can, 2 = where it already is.
    fn aceita(&self, alvo: &str, p: &Prog, alt: bool) -> i32 {
        let x = p.k.split_once(':').map_or("", |k| k.1);
        let (som, cp) = (!p.mic, alt && !p.mic && p.cp == 0);
        if let Some(f) = alvo.strip_prefix("fila:") {
            return if f == "mic" { som && p.cp == 0 && self.padrao(1).is_some() && !self.injetado(x) && !self.sem_cabo_mic || p.mic && !p.de.is_empty() } else { som && !cp && !p.de.is_empty() } as i32
        }
        let (mic, Some(d)) = (Self::lado(alvo) == 1, self.disp(alvo)) else { return 0 };
        if mic && som && p.cp == 0 { return (self.e_padrao(alvo) && !self.injetado(x) && !self.sem_cabo_mic) as i32 }
        if cp { return ((if p.de.is_empty() { !self.e_padrao(alvo) } else { p.de != alvo }) && !self.clonado(x, &d.n)) as i32 }
        if p.cp > 0 {
            let onde = self.lados[0].ds.iter().find(|d| d.fixos.iter().any(|q| q.x == x)).or(self.padrao(0)).map(|d| &d.id);
            return (p.cp == 1 && !mic && p.de != alvo && onde != Some(&d.id) && !self.clonado(x, &d.n)) as i32
        }
        if p.de == alvo { 2 } else { (mic == p.mic && (!p.de.is_empty() || !self.e_padrao(alvo))) as i32 }
    }
    /// Dropped: on a device = only there; with Alt = there too; on the row or the default = follows the default again; on the mic side = into the call; elsewhere = nothing.
    fn soltar(&mut self, p: &Prog, alvo: &str, alt: bool) {
        if alvo.is_empty() || self.aceita(alvo, p, alt) != 1 { return }
        let Some((_, x)) = p.k.split_once(':').map(|(l, x)| (l, x.to_string())) else { return };
        if !p.mic && p.cp == 0 && alvo.contains("mic") && (alvo.starts_with("mic:") || alvo == "fila:mic") { return self.injetar(&x, true) }
        if p.cp > 0 || alt && !p.mic {
            if p.cp > 0 { self.parar(p) }
            if let Some(n) = self.disp(alvo).map(|d| d.n.clone()) { self.clonar(&x, &n, true) }
            return;
        }
        let (l, volta) = (p.mic as usize, alvo.starts_with("fila:") || self.e_padrao(alvo));
        let lado = &mut self.lados[l];
        let lista = std::iter::once(&mut lado.soltos).chain(lado.ds.iter_mut().map(|d| &mut d.fixos)).find_map(|v| v.iter().position(|p| p.x == x).map(|i| v.remove(i)));
        let Some(p) = lista else { return };
        let n = p.n.clone();
        let destino = if volta { lado.soltos.push(p); None } else { let d = lado.ds.iter_mut().find(|d| alvo.ends_with(&d.id)); d.map(|d| { d.fixos.push(p); d.id.clone() }) };
        self.mexeu("fixos");
        if self.real { MESA.fazer(move |m| m.fixar(l, &x, &n, destino.as_deref())) }
    }

    // ---- levels
    fn acaso(&mut self) -> f32 { self.sorte ^= self.sorte << 13; self.sorte ^= self.sorte >> 17; self.sorte ^= self.sorte << 5; self.sorte as f32 / u32::MAX as f32 }
    fn simula(&mut self) {
        for l in 0..2 {
            let mut toca = Vec::new();
            for p in self.lados[l].soltos.clone() { let r = if p.mudo { 0. } else { p.v as f32 / 100. * (0.35 + self.acaso() * 0.55) }; self.niv.insert(format!("{}:{}", LADO[l], p.x), r); toca.push(r) }
            for (i, d) in self.lados[l].ds.clone().into_iter().enumerate() {
                let mut algum = i == self.lados[l].padrao && toca.iter().any(|v| *v > 0.);
                for p in &d.fixos { let r = if p.mudo { 0. } else { p.v as f32 / 100. * (0.35 + self.acaso() * 0.55) }; self.niv.insert(format!("{}:{}", LADO[l], p.x), r); algum |= r > 0. }
                let v = if algum && !d.mudo { d.vol as f32 / 100. * (0.35 + self.acaso() * 0.55) } else { 0. };
                let m = self.med.entry(d.id).or_default();
                (m[0].alvo, m[1].alvo) = (em_db(v), em_db(v * 0.96));
            }
        }
    }
    /// Every ~100 ms.
    fn niveis(&mut self) {
        if !self.real { return self.simula() }
        let n = MESA.niveis.lock().unwrap().clone();
        self.niv = n.prog.iter().enumerate().flat_map(|(l, p)| p.iter().map(move |(x, v)| (format!("{}:{x}", LADO[l]), *v))).collect();
        for d in self.lados.iter().flat_map(|l| &l.ds) { let v = if d.mudo { [0.; 2] } else { n.disp.get(&d.id).copied().unwrap_or_default() }; let m = self.med.entry(d.id.clone()).or_default(); (m[0].alvo, m[1].alvo) = (em_db(v[0]), em_db(v[1])) }
    }
    /// Meters: fast up, slow down, peak line holds 0.8 s then falls.
    fn anda(&mut self, dt: f32) {
        for m in self.med.values_mut().flatten() {
            m.n = if m.alvo > m.n { m.n + (m.alvo - m.n) * (1. - (-dt / 0.035).exp()) } else { m.alvo.max(m.n - dt * 0.6) };
            if m.n >= m.pk { (m.pk, m.seg) = (m.n, 0.8) } else { m.seg -= dt; if m.seg < 0. { m.pk = m.n.max(m.pk - dt * 0.4) } }
        }
    }

    // ---- drawing
    fn vis_prog(&self, l: usize, p: &Programa) -> Prog {
        let k = format!("{}:{}", LADO[l], p.x);
        let som = l == 0;
        Prog { txt: if self.roda.as_ref().is_some_and(|r| r.0 == k) { format!("{}%", p.v) } else { p.n.clone() }.into(), n: p.n.as_str().into(), letra: p.n.chars().next().unwrap_or('?').to_uppercase().to_string().into(), img: p.img.clone().unwrap_or_default(), tem_img: p.img.is_some(),
            mudo: p.mudo, v: p.v, mic: !som, fechado: p.fechado, clonado: som && self.clones.contains_key(&p.x), injetado: som && self.injetado(&p.x), k: k.into(), ..Default::default() }
    }
    fn vis_copia(&self, l: usize, d: &Disp, p: &Programa) -> Prog {
        let cp = l as i32 + 1;
        let v = self.vol_copia(if l == 1 { "mic" } else { &d.n }, &p.x);
        let r = self.roda.as_ref().is_some_and(|r| r.0 == format!("cp{cp}:{}", p.x));
        Prog { cp, v: v.vol, mudo: v.mudo, segue: v.segue, de: format!("{}:{}", LADO[l], d.id).into(), fechado: false, clonado: false, injetado: false, txt: if r { format!("{}%", v.vol) } else { p.n.clone() }.into(), ..self.vis_prog(0, p) }
    }
    fn tudo(&self, l: usize, d: &Disp) -> Vec<Prog> {
        let de = format!("{}:{}", LADO[l], d.id);
        d.fixos.iter().map(|p| Prog { de: de.as_str().into(), ..self.vis_prog(l, p) }).chain(self.copias_de(l, d).iter().map(|p| self.vis_copia(l, d, p))).collect()
    }
    fn vis_disp(&self, l: usize, i: usize) -> Aparelho {
        let d = &self.lados[l].ds[i];
        let pad = i == self.lados[l].padrao;
        let t: Vec<Prog> = if l == 1 && pad { d.fixos.iter().map(|p| self.vis_prog(1, p)).collect() } else { self.tudo(l, d) };
        let pd = self.padrao(0).map_or("som padrão", |d| &d.n);
        let dica = [d.n.clone(), format!("{}{}", ["Saída de som", "Microfone"][l], if pad { " · padrão do Windows" } else { "" }), if d.formato.is_empty() { String::new() } else { format!("Formato: {}", d.formato) }, if d.canais.is_empty() { String::new() } else { format!("Canais: {}", d.canais) }, "Clique para mudar o formato".into()];
        let dica_byp = format!("Bypass\n{}, no volume desta faixa", match (d.byp, l) { (1, 0) => format!("Ligado: o som deste aparelho também sai em {pd}. Clique para desligar"), (1, _) => format!("Ligado: você ouve este microfone em {pd}. Clique para desligar"),
            (2, 0) if pad => "Pausado: este aparelho é o som padrão. Volta quando outro virar o padrão".into(), (2, _) => "Pausado: o aparelho não respondeu. O FAH tenta de novo sozinho".into(),
            (_, 0) => format!("Clique: tudo que toca neste aparelho também sai em {pd}"), _ => format!("Clique: você ouve este microfone em {pd} (use fone para não microfonar)") });
        Aparelho { k: format!("{}:{}", LADO[l], d.id).into(), n: if d.desc.is_empty() { primeiro(&d.n) } else { d.desc.as_str() }.into(), cheio: d.n.as_str().into(), ic: d.ic, vol: d.vol, mudo: d.mudo, byp: d.byp, total: t.len() as i32, dica: dica.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n").into(), dica_byp: dica_byp.into(),
            dica_cx: t.iter().map(|p| format!("{}{}", p.n, if p.cp > 0 { " (também toca aqui)" } else { "" })).collect::<Vec<_>>().join(", ").into(), fixos: ModelRc::new(VecModel::from_iter(t.into_iter().take(4))) }
    }
    fn vis_fila(&self, l: usize) -> Vec<Prog> {
        let mut v: Vec<Prog> = if l == 1 { self.padrao(1).map(|d| self.injeta.iter().map(|x| { let p = self.prog(&format!("som:{x}")).cloned().unwrap_or(Programa { x: x.clone(), n: x.clone(), v: 100, mudo: false, fechado: false, img: None }); self.vis_copia(1, d, &p) }).collect()).unwrap_or_default() } else { vec![] };
        let n = v.len();
        v.extend(self.lados[l].soltos.iter().map(|p| self.vis_prog(l, p)));
        for (p, i, _) in &self.saindo[l] { let i = (n + i).min(v.len()); v.insert(i, p.clone()) }
        v
    }
    fn pinta(&mut self, ui: &Janela) {
        let t = ui.global::<Mix>();
        // the list of programs of a device stays the same object: a new one would cut the drag of the icon under the mouse
        let velhos: Vec<Aparelho> = [t.get_som(), t.get_mic(), t.get_som_p(), t.get_mic_p()].iter().flat_map(|m| m.iter()).collect();
        let disp = |l: usize, i: usize| { let mut a = self.vis_disp(l, i);
            if let Some(v) = velhos.iter().find(|v| v.k == a.k) && let Some(m) = v.fixos.as_any().downcast_ref::<VecModel<Prog>>() { crate::predefs::igualar(m, a.fixos.iter().collect()); a.fixos = v.fixos.clone() } a };
        let tiras = |l: usize| -> Vec<Aparelho> { (0..self.lados[l].ds.len()).filter(|i| *i != self.lados[l].padrao).map(|i| disp(l, i)).collect() };
        let pad = |l: usize| -> Vec<Aparelho> { self.padrao(l).map(|_| disp(l, self.lados[l].padrao)).into_iter().collect() };
        let chave = |a: &Aparelho| a.k.clone();
        poe(t.get_som(), tiras(0), chave, |m| t.set_som(m)); poe(t.get_mic(), tiras(1), chave, |m| t.set_mic(m));
        poe(t.get_som_p(), pad(0), chave, |m| t.set_som_p(m)); poe(t.get_mic_p(), pad(1), chave, |m| t.set_mic_p(m));
        let kp = |p: &Prog| (p.k.clone(), p.cp);
        poe(t.get_toca(), self.vis_fila(0), kp, |m| t.set_toca(m)); poe(t.get_ouve(), self.vis_fila(1), kp, |m| t.set_ouve(m));
        t.set_off_som(self.lados[0].desligados.len() as i32); t.set_off_mic(self.lados[1].desligados.len() as i32);
        t.set_vazio_som(self.lados[0].ds.is_empty()); t.set_vazio_mic(self.lados[1].ds.is_empty()); t.set_lendo(self.real && self.versao == 0);
        let nome = |l: usize| if self.ouvindo[l] == 0 { "Ouvir" } else { OUVIR[l][self.ouvindo[l] as usize].1 };
        t.set_ouvir_som(nome(0).into()); t.set_ouvir_mic(nome(1).into());
        t.set_ouve_som(if self.ouvindo[0] > 0 { 1 } else if self.motivo[0].is_empty() { 0 } else { 2 }); t.set_ouve_mic(if self.ouvindo[1] > 0 { 1 } else if self.motivo[1].is_empty() { 0 } else { 2 });
        t.set_motivo_som(self.motivo[0].as_str().into()); t.set_motivo_mic(self.motivo[1].as_str().into());
        self.pinta_pop(&t);
    }
    fn pinta_pop(&mut self, t: &Mix) {
        let (tipo, k, de, cp) = self.pop.clone();
        let l = Self::lado(&k);
        let (mut linhas, mut opcoes, mut titulo, mut sub, mut sub2) = (vec![], vec![], String::new(), String::new(), String::new());
        match tipo.as_str() {
            "prog" => {
                let p = if cp > 0 { self.disp(&de).and_then(|d| self.tudo(Self::lado(&de), d).into_iter().find(|p| p.k == k.as_str() && p.cp == cp)) } else { self.prog(&k).map(|p| Prog { de: de.as_str().into(), ..self.vis_prog(l, p) }) };
                let Some(p) = p else { return self.fechar(t) };
                if cp > 0 { titulo = if cp == 2 { "Vai no microfone, no volume da sua voz".into() } else { format!("Também toca em {}", self.ap_de(&p)) } }
                linhas.push(LinhaPop { p, nota: "".into() });
            }
            "caixa" => {
                let v = self.disp(&k).map(|d| (d.n.clone(), self.tudo(l, d))).filter(|v| !v.1.is_empty());
                let Some((n, v)) = v else { return self.fechar(t) };
                if v[0].cp == 0 { titulo = format!("Só em {n}"); sub = format!("{} Arraste um para outro aparelho, ou para a fila de baixo para voltar ao padrão.", if l == 1 { "Estes programas ouvem só este microfone." } else { "Estes programas tocam só aqui, mesmo se o padrão mudar." }) }
                if v.iter().any(|p| p.cp > 0) { sub2 = format!("Também em {n}") }
                linhas = v.into_iter().map(|p| LinhaPop { nota: match p.cp { 1 => "toca aqui também", 2 => "vai junto com a sua voz", _ => "" }.into(), p }).collect();
            }
            "fmt" => {
                let Some(d) = self.disp(&k) else { return self.fechar(t) };
                titulo = format!("Formato de {}", primeiro(&d.n));
                sub = format!("O mesmo ajuste das configurações de som do Windows{}", if d.canais.is_empty() { String::new() } else { format!(" · {}", d.canais) });
                let atual = MESA.retrato.lock().unwrap()[l].disps.iter().find(|x| x.id == d.id).and_then(|x| x.formato);
                sub2 = if !self.lidos { "Lendo formatos…".into() } else if self.formatos.is_empty() { format!("{}O aparelho não informou outros formatos.", atual.map(|f| format!("Atual: {} bits · {}. ", f.bits, khz(f.taxa))).unwrap_or_default()) } else { String::new() };
                opcoes = self.formatos.iter().map(|f| Opcao { id: format!("{}|{}", f.bits, f.taxa).into(), n: format!("{} bits · {}", f.bits, khz(f.taxa)).into(), d: if f.bits >= 24 { "estúdio" } else { match f.taxa { 44100 => "CD", 48000 => "DVD", _ => "" } }.into(), on: atual.is_some_and(|a| (a.bits, a.taxa) == (f.bits, f.taxa)) }).collect();
            }
            "nome" => {
                let Some(d) = self.disp(&k) else { return self.fechar(t) };
                titulo = "Nome do aparelho".into(); sub = "Muda também no Windows. Deixe vazio para voltar ao nome original.".into(); sub2 = d.desc.clone();
            }
            "off" => {
                if self.lados[l].desligados.is_empty() { return self.fechar(t) }
                titulo = "Aparelhos desativados".into(); sub = "Estão desligados no Windows e não aparecem no mixer".into();
                opcoes = self.lados[l].desligados.iter().map(|(id, n)| Opcao { id: id.as_str().into(), n: n.as_str().into(), d: "Ativar".into(), on: false }).collect();
            }
            "ouvir" => {
                titulo = "Ouvir no fone".into(); sub = ["Para comparar com o som original", "Use fone para não dar microfonia"][l].into();
                opcoes = OUVIR[l].iter().enumerate().map(|(i, o)| Opcao { id: o.0.into(), n: o.1.into(), d: o.2.into(), on: self.ouvindo[l] == i as i32 }).collect();
            }
            _ => {}
        }
        t.set_pop_titulo(titulo.into()); t.set_pop_sub(sub.into()); t.set_pop_sub2(sub2.into()); t.set_pop_mic(if tipo == "prog" { cp != 1 && (l == 1 || cp == 2) } else { l == 1 }); t.set_pop_usado(tipo == "fmt" && self.e_padrao(&k));
        poe_n(t.get_pop_linhas(), linhas, |m| t.set_pop_linhas(m)); poe_n(t.get_pop_opcoes(), opcoes, |m| t.set_pop_opcoes(m));
        t.set_pop(tipo.into());
    }
    fn fechar(&mut self, t: &Mix) { self.pop = Default::default(); t.set_pop("".into()) }
    fn pinta_niveis(&self, ui: &Janela) {
        let t = ui.global::<Mix>();
        let barras = |l: usize| -> Vec<Barrinha> { let s = &self.lados[l]; let tem = s.padrao < s.ds.len();
            (!tem).then_some(usize::MAX).into_iter().chain(tem.then_some(s.padrao)).chain((0..s.ds.len()).filter(|i| *i != s.padrao)).map(|i| s.ds.get(i))
                .flat_map(|d| d.and_then(|d| self.med.get(&d.id)).copied().unwrap_or_default()).map(|m| Barrinha { n: m.n, pk: m.pk, cor: cor_de(m.n), corp: cor_de(m.pk) }).collect() };
        let nivel = |k: &str| (self.niv.get(k).copied().unwrap_or(0.) * 50.).round() / 50.;
        let progs = |m: ModelRc<Prog>| -> Vec<f32> { m.iter().map(|p| nivel(&p.k)).collect() };
        let caixas = |l: usize| -> Vec<f32> { let s = &self.lados[l]; s.ds.iter().enumerate().filter(|(i, _)| *i != s.padrao).map(|(_, d)| d.fixos.iter().map(|p| nivel(&format!("{}:{}", LADO[l], p.x))).fold(0., f32::max)).collect() };
        poe_n(t.get_med_som(), barras(0), |m| t.set_med_som(m)); poe_n(t.get_med_mic(), barras(1), |m| t.set_med_mic(m));
        poe_n(t.get_niv_toca(), progs(t.get_toca()), |m| t.set_niv_toca(m)); poe_n(t.get_niv_ouve(), progs(t.get_ouve()), |m| t.set_niv_ouve(m));
        poe_n(t.get_niv_cx_som(), caixas(0), |m| t.set_niv_cx_som(m)); poe_n(t.get_niv_cx_mic(), caixas(1), |m| t.set_niv_cx_mic(m));
        let pl = t.get_pop_linhas();
        if pl.row_count() > 0 { poe_n(t.get_pop_niv(), pl.iter().map(|p| nivel(&p.p.k)).collect(), |m| t.set_pop_niv(m)) }
    }
}

pub struct TelaMixer { m: RefCell<Mesa>, tempo: slint::Timer, ui: slint::Weak<Janela> }

impl TelaMixer {
    fn muda(&self, f: impl FnOnce(&mut Mesa)) { let Some(ui) = self.ui.upgrade() else { return }; let mut m = self.m.borrow_mut(); f(&mut m); m.pinta(&ui) }
    pub fn refazer(&self) { self.muda(|m| { m.versao = u64::MAX; m.ler(); }) }
    /// From here on it shows this PC (without this call: sample data).
    pub fn ligar_real(&self) { *self.m.borrow_mut() = Mesa { real: true, ..Default::default() } }
    pub fn mostrar(&self, on: bool) {
        if on && let Some(ui) = self.ui.upgrade() {
            self.m.borrow_mut().abriu = agora();
            ui.global::<Mix>().set_abrindo(true);
            self.tempo.start(slint::TimerMode::SingleShot, std::time::Duration::from_millis(ABRE), move || ui.global::<Mix>().set_abrindo(false));
        }
        if !self.m.borrow().real { return } MESA.mostrar(on); if on { self.refazer() } else { self.muda(|m| m.pop = Default::default()) }
    }
    /// One frame of the meters (only while the screen is open).
    pub fn quadro(&self, dt: f32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut m = self.m.borrow_mut();
        m.volta = m.volta.wrapping_add(1);
        if m.volta % 3 == 0 {
            m.niveis();
            let (ja, n) = (agora(), m.saindo.iter().map(Vec::len).sum::<usize>());
            for s in &mut m.saindo { s.retain(|s| ja - s.2 < 400) }
            let mut mudou = m.saindo.iter().map(Vec::len).sum::<usize>() != n;
            if m.roda.as_ref().is_some_and(|r| ja - r.1 > 1000) { m.roda = None; mudou = true }
            // while something is being dragged the row stays still
            if ui.global::<Mix>().get_arr().is_empty() { mudou |= m.ler() }
            if mudou { m.pinta(&ui) }
        }
        m.anda(dt); m.pinta_niveis(&ui)
    }
    /// The engine changed: what is being heard.
    pub fn situacao(&self, s: &Situacao) {
        let sem = [if s.saida.is_some() { String::new() } else { "O som está desligado: ligue o som na tela Início para comparar".into() },
            if s.mic.is_some() { String::new() } else { s.erro_mic.clone().unwrap_or(if s.sem_cabo_mic { crate::inicio::SEM_MIC } else { "Ligue o microfone na tela Início para ouvir" }.into()) }];
        let mut comp = false; app(|a| comp = a.inicio.comparando());
        let ouv = [comp as i32, if s.ouvir_sai { 2 } else { s.ouvir as i32 }];
        if !self.m.borrow().real { return }
        self.muda(|m| (m.ouvindo, m.motivo) = (ouv, sem));
    }
    /// Esc: stops the drag or closes the open window.
    pub fn tecla(&self, t: &str) -> bool {
        let Some(ui) = self.ui.upgrade().filter(|_| t == slint::SharedString::from(slint::platform::Key::Escape).as_str()) else { return false };
        let g = ui.global::<Mix>();
        if !g.get_arr().is_empty() { g.set_arr("".into()); g.set_alvo("".into()); return true }
        if self.m.borrow().pop.0.is_empty() { return false }
        self.m.borrow_mut().fechar(&g); true
    }

    fn formatos(&self, k: String) {
        { let mut m = self.m.borrow_mut(); (m.formatos, m.lidos) = (vec![], !m.real); if !m.real { m.formatos = [(16, 44100), (24, 44100), (16, 48000), (24, 48000), (32, 48000), (24, 96000), (24, 192000)].map(|(bits, taxa)| aparelhos::Formato { bits, taxa, canais: 2 }).into(); return } }
        std::thread::spawn(move || { let f = aparelhos::formatos(&k[4..]); sistema::na_tela(move |a| a.mixer.muda(|m| if m.pop.1 == k { (m.formatos, m.lidos) = (f, true) })) });
    }
    fn opcao(&self, id: &str) {
        let (tipo, k, ..) = self.m.borrow().pop.clone();
        let (l, real) = (Mesa::lado(&k), self.m.borrow().real);
        match tipo.as_str() {
            "fmt" => if let Some((b, t)) = id.split_once('|').and_then(|(b, t)| Some((b.parse::<u16>().ok()?, t.parse::<u32>().ok()?))) && real {
                let id = k[4..].to_string();
                motor::fazer(move |m| if let Some(p) = aparelhos::listar(l == 0, LIGADO).unwrap_or_default().into_iter().find(|p| p.id == id) { if let Some(e) = m.trocar_formato(&p, b, t) { motor::aviso(e) } MESA.fazer(move |m| m.formato_mudou(&id)) });
            },
            "off" => { let id = id.to_string(); if real { MESA.fazer(move |m| if let Err(e) = m.desativar(&id, false) { motor::aviso(e) }) } self.muda(|m| m.pop = Default::default()) }
            "ouvir" => {
                let i = OUVIR[l].iter().position(|o| o.0 == id).unwrap_or(0) as i32;
                if l == 0 { app(|a| a.inicio.fixar(i == 1)) } else if real { motor::fazer(move |m| { if i != 1 { m.ouvir_voz(false) } if i != 2 { m.ouvir_saida(false) } if i == 1 { m.ouvir_voz(true) } if i == 2 { m.ouvir_saida(true) } }) }
                self.muda(|m| { m.ouvindo[l] = i; m.pop = Default::default() })
            }
            _ => {}
        }
    }
    fn renomear(&self, t: &str) {
        let (_, k, ..) = self.m.borrow().pop.clone();
        let (l, id, novo) = (Mesa::lado(&k), k.get(4..).unwrap_or_default().to_string(), t.to_string());
        self.muda(|m| { m.pop = Default::default(); if !m.real && !novo.trim().is_empty() && let Some(d) = m.disp_mut(&k) { (d.n, d.desc) = (novo.trim().into(), novo.trim().into()) } });
        if self.m.borrow().real { motor::fazer(move |m| if let Err(e) = m.renomear(l == 0, &id, &novo) { motor::aviso(e) }) }
    }
    fn desativar(&self) {
        let (_, k, ..) = self.m.borrow().pop.clone();
        let (n, real) = { let m = self.m.borrow(); if m.e_padrao(&k) { return } (m.disp(&k).map(|d| d.n.clone()).unwrap_or_default(), m.real) };
        self.muda(|m| m.pop = Default::default());
        let id = k[4..].to_string();
        if real { MESA.fazer(move |m| match m.desativar(&id, true) { Ok(()) => sistema::na_tela(move |a| a.recado(&format!("{n} desativado. Para ativar de volta, use o botão ao lado do título."))), Err(e) => motor::aviso(e) }) }
    }

    pub fn nova(ui: &Janela) -> Rc<Self> {
        let s = Rc::new(Self { m: RefCell::new(Mesa::amostra()), tempo: Default::default(), ui: ui.as_weak() });
        let t = ui.global::<Mix>();
        macro_rules! liga { ($on:ident, |$e:ident $(, $a:ident)*| $corpo:expr) => { { let s = s.clone(); t.$on(move |$($a),*| s.muda(|$e| { $corpo; })) } } }
        let pc = |v: f32| v.round().clamp(0., 100.) as i32;
        liga!(on_volume, |m, k, v| m.volume(&k, pc(v)));
        liga!(on_mudo, |m, k| m.mudo(&k));
        liga!(on_bypass, |m, k| m.desvio(&k));
        liga!(on_padrao, |m, k| { m.pop = Default::default(); m.tornar_padrao(&k) });
        liga!(on_prog_volume, |m, p, v| m.prog_volume(&p, pc(v)));
        liga!(on_prog_roda, |m, p, v| { m.prog_volume(&p, pc(v)); m.roda = Some((if p.cp > 0 { format!("cp{}:{}", p.cp, &p.k[4..]) } else { p.k.to_string() }, agora())) });
        liga!(on_prog_mudo, |m, p| m.prog_mudo(&p));
        liga!(on_segue, |m, p| m.segue(&p));
        liga!(on_parar, |m, p| m.parar(&p));
        liga!(on_solta, |m, p, alvo, alt| m.soltar(&p, &alvo, alt));
        liga!(on_fecha, |m| m.pop = Default::default());
        { let s = s.clone(); t.on_aceita(move |k, p, alt| if p.k.is_empty() { 0 } else { s.m.try_borrow().map_or(0, |m| m.aceita(&k, &p, alt)) }); }
        { let s = s.clone(); t.on_opcao(move |id| s.opcao(&id)); }
        { let s = s.clone(); t.on_renomear(move |n| s.renomear(&n)); }
        { let s = s.clone(); t.on_desativar(move || s.desativar()); }
        let r = s.clone();
        t.on_abre(move |tipo, k, de, cp| {
            if tipo == "ouvir" { let (l, m) = (Mesa::lado(&k), r.m.borrow()); if m.ouvindo[l] == 0 && !m.motivo[l].is_empty() { let t = m.motivo[l].clone(); drop(m); return app(|a| a.recado_por(&t, 5000)) } }
            let novo = (tipo.to_string(), k.to_string(), de.to_string(), cp);
            let igual = r.m.borrow().pop == novo;
            r.m.borrow_mut().pop = if igual { Default::default() } else { novo };
            if tipo == "fmt" && !igual { r.formatos(k.into()) }
            r.muda(|_| {})
        });
        s.muda(|_| {});
        s
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    fn fixos(m: &Mesa, l: usize, id: &str) -> Vec<String> { m.lados[l].ds.iter().find(|d| d.id == id).unwrap().fixos.iter().map(|p| p.x.clone()).collect() }
    fn p(m: &Mesa, k: &str, de: &str) -> Prog { Prog { de: de.into(), ..m.vis_prog(Mesa::lado(k), m.prog(k).unwrap()) } }
    #[test] fn fixar_mover_e_voltar() {
        let mut m = Mesa::amostra();
        m.soltar(&p(&m, "som:spotify", ""), "som:tv", false);
        assert_eq!(fixos(&m, 0, "tv"), ["vídeo", "steam", "spotify"]);
        m.soltar(&p(&m, "som:vídeo", "som:tv"), "som:caixa", false);
        assert_eq!(fixos(&m, 0, "caixa"), ["vídeo"]);
        m.soltar(&p(&m, "som:vídeo", "som:caixa"), "fila:som", false);
        assert!(fixos(&m, 0, "caixa").is_empty() && m.lados[0].soltos.iter().any(|p| p.x == "vídeo"));
        m.soltar(&p(&m, "som:steam", "som:tv"), "", false);                 // dropped nowhere = nothing changes
        m.soltar(&p(&m, "som:chrome", ""), "som:fone", false);              // a loose one already plays on the default
        assert_eq!(fixos(&m, 0, "tv"), ["steam", "spotify"]);
        assert!(m.lados[0].soltos.iter().any(|p| p.x == "chrome"));
    }
    #[test] fn copiar_e_mandar_para_a_chamada() {
        let mut m = Mesa::amostra();
        m.soltar(&p(&m, "som:spotify", ""), "som:tv", true);
        assert!(m.clonado("spotify", "LG HDR 4K") && m.lados[0].soltos.len() == 3 && fixos(&m, 0, "tv").len() == 2);
        assert_eq!(m.aceita("som:tv", &p(&m, "som:spotify", ""), true), 0);
        let tv = m.tudo(0, m.disp("som:tv").unwrap());
        assert_eq!((tv.len(), tv[2].cp, tv[2].segue), (3, 1, true));
        m.prog_volume(&tv[2], 30);
        assert_eq!((m.vol_copia("LG HDR 4K", "spotify").vol, m.prog("som:spotify").unwrap().v), (30, 100));
        m.soltar(&tv[2], "som:caixa", false);                               // a copy moves
        assert!(m.clonado("spotify", "Caixas de som") && !m.clonado("spotify", "LG HDR 4K"));
        m.soltar(&p(&m, "som:chrome", ""), "fila:mic", false);
        let f = m.vis_fila(1);
        assert_eq!((f.len(), f[0].cp, f[0].n.as_str()), (2, 2, "Chrome"));
        m.soltar(&f[0], "fila:som", false);
        assert!(m.injeta.is_empty());
        assert_eq!(m.aceita("som:tv", &p(&m, "mic:discord", ""), false), 0);
    }
    #[test] fn novo_padrao_devolve_os_fixos() {
        let mut m = Mesa::amostra();
        m.tornar_padrao("som:tv");
        assert_eq!(m.lados[0].padrao, 2);
        assert!(fixos(&m, 0, "tv").is_empty() && m.lados[0].soltos.len() == 5);
    }
    #[test] fn medidor() { assert_eq!(em_db(1.), 1.); assert_eq!(em_db(0.), 0.); assert!((em_db(0.1) - 2. / 3.).abs() < 1e-5); assert_eq!(cor_de(0.3), Color::from_rgb_u8(48, 209, 88)); }
}
