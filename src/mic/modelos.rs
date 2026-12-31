//! The three neural models, inside the program in ONNX Runtime's own format (half the memory of .onnx, same result): DPDFNet-2 48 kHz (Ceva, Apache-2.0), Silero VAD (MIT) and FAH's own cough / laugh model.
use ort::{Error, environment::Environment, session::{InMemorySession, Session}, value::TensorRef};
use std::sync::OnceLock;

/// The file inside the program, used in place (the numbers need their alignment).
macro_rules! arquivo { ($a:literal) => { { #[repr(C, align(64))] struct A<T: ?Sized>([u8; 0], T); static X: &A<[u8]> = &A([], *include_bytes!(concat!("../../dados/", $a))); &X.1 } } }

type R<T> = Result<T, Error>;

fn ambiente() -> R<&'static Environment> {
    static AMB: OnceLock<Environment> = OnceLock::new();
    Ok(match AMB.get() { Some(a) => a, None => { let a = ort::init().with_name("FAH").with_telemetry(false).build()?; AMB.get_or_init(|| a) } })
}
fn abrir(bytes: &'static [u8]) -> R<InMemorySession<'static>> {
    // no memory pool: it only kept 7 MB more
    Session::builder(ambiente()?)?.with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])?
        .with_intra_threads(1)?.with_inter_threads(1)?.with_intra_op_spinning(false)?.commit_from_memory_directly(bytes)
}

/// Noise cleaning, one spectrum of 481 bins (re, im) at a time. It carries its own memory from one call to the next.
pub struct Limpeza { s: InMemorySession<'static>, inicio: Vec<f32>, estado: Vec<f32> }
impl Limpeza {
    pub fn nova() -> R<Self> {
        let s = abrir(arquivo!("dpdfnet2_48khz_hr.ort"))?;
        let inicio = {
            let m = s.metadata()?;
            let ler = |k: &str| m.custom(k).unwrap_or_default();
            let num = |k: &str| ler(k).trim().parse::<usize>().map_err(|e| Error::new(format!("{k}: {e}")));
            let lista = |k: &str| ler(k).split(',').filter_map(|v| v.trim().parse().ok()).collect::<Vec<f32>>();
            let mut v = vec![0.; num("state_size")?];
            let (erb, espec, n) = (lista("erb_norm_init"), lista("spec_norm_init"), num("erb_norm_state_size")?);
            v[..erb.len()].copy_from_slice(&erb); v[n..n + espec.len()].copy_from_slice(&espec);
            v
        };
        Ok(Self { s, estado: inicio.clone(), inicio })
    }
    pub fn zerar(&mut self) { self.estado.copy_from_slice(&self.inicio) }
    pub fn rodar(&mut self, spec: &mut [f32]) -> R<()> {
        let r = self.s.run(ort::inputs![TensorRef::from_array_view(([1usize, 1, 481, 2], &*spec))?, TensorRef::from_array_view(([self.estado.len()], &*self.estado))?])?;
        spec.copy_from_slice(r[0].try_extract_tensor::<f32>()?.1);
        self.estado.copy_from_slice(r[1].try_extract_tensor::<f32>()?.1);
        drop(r);
        // its memory feeds the next call: one broken number would silence the mic for good
        if spec.iter().chain(&self.estado).any(|v| !v.is_finite()) { spec.fill(0.); self.zerar(); return Err(Error::new("resultado inválido")) }
        Ok(())
    }
}

pub struct Vad { s: InMemorySession<'static>, estado: [f32; 256] }
impl Vad {
    pub fn novo() -> R<Self> { Ok(Self { s: abrir(arquivo!("silero_vad.ort"))?, estado: [0.; 256] }) }
    pub fn zerar(&mut self) { self.estado.fill(0.) }
    pub fn rodar(&mut self, x: &[f32]) -> R<f32> {
        let r = self.s.run(ort::inputs!["input" => TensorRef::from_array_view(([1usize, x.len()], x))?, "state" => TensorRef::from_array_view(([2usize, 1, 128], &self.estado[..]))?,
            "sr" => ort::value::Tensor::from_array(((), vec![16000i64]))?])?;
        self.estado.copy_from_slice(r["stateN"].try_extract_tensor::<f32>()?.1);
        let p = r["output"].try_extract_tensor::<f32>()?.1[0];
        drop(r);
        if !p.is_finite() || self.estado.iter().any(|v| !v.is_finite()) { self.zerar(); return Err(Error::new("resultado inválido")) }
        Ok(p)
    }
}

/// (cough, laugh) scores of half a second.
pub struct Tosse(InMemorySession<'static>);
impl Tosse {
    pub fn nova() -> R<Self> { Ok(Self(abrir(arquivo!("tosse.ort"))?)) }
    pub fn rodar(&mut self, fbank: &[f32]) -> R<(f32, f32)> {
        let r = self.0.run(ort::inputs![TensorRef::from_array_view(([1usize, fbank.len() / 80, 80], fbank))?])?;
        let z = r[0].try_extract_tensor::<f32>()?.1;
        let sig = |v: f32| 1. / (1. + (-v).exp());
        Ok((sig(z[0]), sig(z[1])))
    }
}
