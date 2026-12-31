//! Icons of programs, as Windows shows them. A Start menu / desktop shortcut may carry its own icon (what the user sees): that one first.
use fah::motor::aparelhos::com;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::{cell::RefCell, collections::HashMap, path::Path, sync::LazyLock};
use windows::{
    Win32::{
        Foundation::MAX_PATH, Graphics::Gdi::*, Storage::FileSystem::WIN32_FIND_DATAW,
        System::{Com::{CLSCTX_ALL, CoCreateInstance, IPersistFile, STGM_READ}, Environment::ExpandEnvironmentStringsW},
        UI::{Shell::{IShellLinkW, ShellLink}, WindowsAndMessaging::*},
    },
    core::{HSTRING, Interface},
};

const TAM: i32 = 64;
type Pixels = SharedPixelBuffer<Rgba8Pixel>;

fn pixels(ic: HICON) -> Option<Pixels> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: TAM, biHeight: -TAM, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let velho = SelectObject(dc, bmp.into());
        let ok = DrawIconEx(dc, 0, 0, ic, TAM, TAM, 0, None, DI_NORMAL).is_ok();
        let _ = GdiFlush();
        let mut b = Pixels::new(TAM as u32, TAM as u32);
        let o = std::slice::from_raw_parts(bits as *const [u8; 4], (TAM * TAM) as usize);
        // very old icons have no alpha: what was painted is solid
        let sem = o.iter().all(|p| p[3] == 0);
        for (d, s) in b.make_mut_slice().iter_mut().zip(o) { *d = Rgba8Pixel::new(s[2], s[1], s[0], if sem && s[..3] != [0; 3] { 255 } else { s[3] }) }
        SelectObject(dc, velho); let _ = DeleteObject(bmp.into()); let _ = DeleteDC(dc);
        ok.then_some(b)
    }
}
fn extrair(arq: &str, ind: i32) -> Option<Pixels> {
    let mut nome = [0u16; MAX_PATH as usize];
    let w: Vec<u16> = arq.encode_utf16().collect();
    if w.len() >= nome.len() { return None }
    nome[..w.len()].copy_from_slice(&w);
    let mut h = [HICON::default()];
    unsafe {
        if PrivateExtractIconsW(&nome, ind, TAM, TAM, Some(&mut h), None, 0) == 0 || h[0].is_invalid() { return None }
        let p = pixels(h[0]); let _ = DestroyIcon(h[0]); p
    }
}

/// target exe (lower case) -> icon file and index, of the shortcuts that have an icon of their own
static ATALHOS: LazyLock<HashMap<String, (String, i32)>> = LazyLock::new(|| {
    let mut r = HashMap::new();
    com();
    let v = |k: &str| std::env::var(k).unwrap_or_default();
    for p in [format!(r"{}\Microsoft\Windows\Start Menu", v("APPDATA")), format!(r"{}\Microsoft\Windows\Start Menu", v("PROGRAMDATA")), format!(r"{}\Desktop", v("USERPROFILE")), format!(r"{}\Desktop", v("PUBLIC"))] { pasta(Path::new(&p), &mut r, 0) }
    r
});
fn pasta(p: &Path, r: &mut HashMap<String, (String, i32)>, fundo: u32) {
    for f in std::fs::read_dir(p).into_iter().flatten().flatten() {
        let c = f.path();
        if c.is_dir() { if fundo < 6 { pasta(&c, r, fundo + 1) } }
        else if c.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) && let Some((alvo, ic)) = atalho(&c) { r.entry(alvo).or_insert(ic); }
    }
}
fn atalho(arq: &Path) -> Option<(String, (String, i32))> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(arq), STGM_READ).ok()?;
        let texto = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
        let (mut b, mut ind) = ([0u16; 1024], 0);
        l.GetIconLocation(&mut b, &mut ind).ok()?;
        let n = ExpandEnvironmentStringsW(&HSTRING::from(texto(&b)), None) as usize;
        let mut e = vec![0u16; n + 1]; ExpandEnvironmentStringsW(&HSTRING::from(texto(&b)), Some(&mut e));
        let ic = texto(&e);
        if ic.is_empty() || !Path::new(&ic).exists() { return None }
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, &mut WIN32_FIND_DATAW::default(), 0).ok()?;
        let alvo = texto(&b).to_lowercase();
        alvo.ends_with(".exe").then_some((alvo, (ic, ind)))
    }
}

thread_local!(static PRONTOS: RefCell<HashMap<String, Option<Image>>> = RefCell::default());
/// The icon when it is ready; the first call for a file asks for it in the background and `chegou` runs when it is here.
pub fn icone(exe: &str, chegou: fn(&crate::app::App)) -> Option<Image> {
    if exe.is_empty() { return None }
    PRONTOS.with_borrow_mut(|m| if let Some(i) = m.get(exe) { i.clone() } else {
        m.insert(exe.into(), None);
        let e = exe.to_string();
        std::thread::spawn(move || {
            let p = ATALHOS.get(&e.to_lowercase()).and_then(|(a, i)| extrair(a, *i)).or_else(|| extrair(&e, 0));
            if let Some(p) = p { crate::sistema::na_tela(move |a| { PRONTOS.with_borrow_mut(|m| m.insert(e, Some(Image::from_rgba8(p)))); chegou(a) }) }
        });
        None
    })
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test] fn tira_icone_do_explorer() {
        let p = extrair(r"C:\Windows\explorer.exe", 0).unwrap();
        assert!(p.as_slice().iter().any(|p| p.a == 255) && p.as_slice().iter().any(|p| p.a == 0));
        assert!(extrair(r"C:\nada.exe", 0).is_none());
    }
}
