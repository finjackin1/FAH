// Mixer "Formato" (bits and sample rate of a device = the Windows setting). Windows drops open streams of a device whose format
// changes (AUDCLNT_E_DEVICE_INVALIDATED), so FAH closes the path using it first and opens it again right after.
using FAH.Audio;

namespace FAH;

sealed partial class Motor
{
    public void FormatoLista(string id) => EnviarFormato(id, null);

    void EnviarFormato(string id, string? erro)
    {
        try
        {
            var atual = Formatos.Atual(id);
            var lista = Formatos.Aceitos(id).Select(f => new[] { f.Bits, f.Taxa }).ToList();
            Enviar("mixfmt", new { id, bits = atual?.Bits ?? 0, taxa = atual?.Taxa ?? 0, canais = atual?.Canais ?? 0, lista, erro });
        }
        catch (Exception e) { Log("formato: " + e.Message); Enviar("mixfmt", new { id, bits = 0, taxa = 0, canais = 0, lista = new List<int[]>(), erro = "Não deu para ler os formatos deste aparelho." }); }
    }

    readonly object travaFormato = new();

    public void TrocarFormato(string id, int bits, int taxa)
    {
        string? erro = null;
        lock (travaFormato)
        {
            try
            {
                var a = Aparelhos.Listar(true).Concat(Aparelhos.Listar(false)).FirstOrDefault(x => x.Id == id);
                if (a == null || a.Virtual) return;
                bool Mesmo(string? n) => n != null && (a.Nome == n || n.StartsWith(a.Nome));
                bool som = a.Saida && Mesmo(SaidaAtual), mic = !a.Saida && fluxoMic != null && Mesmo(MicAtual);
                bool ouvia = leitorOuvir != null, ouviaSai = fluxoSai != null;
                if (som) lock (trava) Fechar();                  // Windows default stays on the cable (as when the output is swapped)
                if (mic) lock (trava) FecharMic();
                try
                {
                    int hr = Formatos.Definir(id, bits, taxa);
                    if (hr != 0) { Log($"formato {a.Nome} {bits} bits {taxa} Hz: 0x{hr:x8}"); erro = "O aparelho não aceitou esse formato."; }
                    else Log($"formato de {a.Nome}: {bits} bits, {taxa} Hz");
                }
                finally
                {
                    if (som) { Thread.Sleep(300); Ligar(true); }
                    if (mic) { Thread.Sleep(300); LigarMicCom(a); if (ouvia) Ouvir(true); if (ouviaSai) OuvirSaida(true); }
                }
            }
            catch (Exception e) { Log("formato: " + e.Message); erro = "Não deu para trocar o formato."; }
        }
        EnviarFormato(id, erro);
    }
}
