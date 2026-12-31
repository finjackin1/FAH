//! Tests: sound made by the C# FAH, to compare (folder in FAH_REF).
/// None = the sounds are not on this PC: the test is skipped.
pub fn ler(nome: &str) -> Option<Vec<f32>> {
    let b = std::fs::read(std::path::Path::new(&std::env::var_os("FAH_REF")?).join(nome)).ok()?;
    Some(b.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect())
}
/// Error of `a` against `b` in dB; fails above the limit.
pub fn diferenca(nome: &str, a: &[f32], b: &[f32], limite: f64) {
    let e = |f: &dyn Fn(usize) -> f64| (0..a.len()).map(|i| f(i).powi(2)).sum::<f64>();
    let db = 10. * (e(&|i| f64::from(a[i]) - f64::from(b[i])) / e(&|i| f64::from(b[i])) + 1e-30).log10();
    println!("{nome}: {db:.1} dB");
    assert_eq!(a.len(), b.len());
    assert!(db < limite, "{nome}: {db:.1} dB");
}
