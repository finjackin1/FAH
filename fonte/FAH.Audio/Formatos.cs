// Device format (Windows Settings > Sound > device > "Format"). Current = IPolicyConfig.GetDeviceFormat; list = what the driver
// takes in exclusive mode (learn.microsoft.com/windows/win32/coreaudio/device-formats); set = SetDeviceFormat (undocumented, the call
// FAH's 7.1 switch and Sunshine use: device side PCM int, mix side float 32). Channel count is never changed here.
using System.Runtime.InteropServices;
using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace FAH.Audio;

public sealed record FormatoAparelho(int Bits, int Taxa, int Canais);

public static class Formatos
{
    static readonly int[] Taxas = [8000, 11025, 16000, 22050, 32000, 44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000];
    // (valid bits, container): 24 bit is packed or inside 32, depending on the driver
    static readonly (int V, int C)[] Larguras = [(16, 16), (24, 24), (24, 32), (32, 32)];

    static (FormatoAparelho F, uint Mascara)? Ler(string id)
    {
        if (Surround71.Pc().GetDeviceFormat(id, 0, out var p) != 0 || p == IntPtr.Zero) return null;
        try
        {
            int tag = (ushort)Marshal.ReadInt16(p), canais = Marshal.ReadInt16(p, 2), taxa = Marshal.ReadInt32(p, 4), bits = Marshal.ReadInt16(p, 14);
            bool ext = tag == 0xFFFE && Marshal.ReadInt16(p, 16) >= 22;
            int validos = ext ? Marshal.ReadInt16(p, 18) : bits;
            uint mascara = ext ? (uint)Marshal.ReadInt32(p, 20) : canais == 1 ? 4u : 3u;
            return (new(validos > 0 ? validos : bits, taxa, canais), mascara);
        }
        finally { Marshal.FreeCoTaskMem(p); }
    }

    public static FormatoAparelho? Atual(string id) => Ler(id)?.F;

    /// <summary>Formats the driver accepts for the current channel count (slow: ~50 probes; not for the UI thread).</summary>
    public static List<FormatoAparelho> Aceitos(string id)
    {
        var lst = new List<FormatoAparelho>();
        if (Ler(id) is not var (atual, mascara)) return lst;
        using var d = Aparelhos.Abrir(id);
        using var ac = d.AudioClient;
        foreach (var taxa in Taxas)
            foreach (var bits in new[] { 16, 24, 32 })
                if (Largura(ac, atual.Canais, mascara, taxa, bits) > 0) lst.Add(new(bits, taxa, atual.Canais));
        return lst;
    }

    /// <summary>Container the driver takes for these bits and rate; 0 = none.</summary>
    static int Largura(AudioClient ac, int canais, uint mascara, int taxa, int bits)
    {
        foreach (var (v, c) in Larguras)
        {
            if (v != bits) continue;
            var h = GCHandle.Alloc(Surround71.Formato(canais, mascara, false, c, taxa, v), GCHandleType.Pinned);
            try { if (ac.IsFormatSupported(AudioClientShareMode.Exclusive, WaveFormat.MarshalFromPtr(h.AddrOfPinnedObject()))) return c; }
            catch { }
            finally { h.Free(); }
        }
        return 0;
    }

    /// <summary>0 = changed; otherwise the HRESULT (-1 = the driver does not take it).</summary>
    public static int Definir(string id, int bits, int taxa)
    {
        if (Ler(id) is not var (atual, mascara)) return -1;
        int c;
        using (var d = Aparelhos.Abrir(id))
        using (var ac = d.AudioClient) c = Largura(ac, atual.Canais, mascara, taxa, bits);
        if (c == 0) return -1;
        return Surround71.Pc().SetDeviceFormat(id, Surround71.Formato(atual.Canais, mascara, false, c, taxa, bits), Surround71.Formato(atual.Canais, mascara, true, 32, taxa));
    }
}
