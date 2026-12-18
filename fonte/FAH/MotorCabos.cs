// Cable state (user 13/11): FAH turns on ONLY the pair it will use (Som pair, Mic pair) and, on exit, every cable goes back to the
// state it had before FAH: one FAH turned on (was disabled) goes off again, one that was already on stays on. The ids FAH turned on
// live in usuario\dados\cabos-ligados.json (written before turning on), so a crash still gets them off: the guardian process, or the
// next exit. A cable that is a Windows default at exit is never turned off (Windows would be left with no sound). No admin needed (31/10).
// Old versions turned every used cable off on exit and listed them in cabos-desligados.json: those are turned back on once (migration).
using System.IO;
using System.Text.Json;
using FAH.Audio;

namespace FAH;

sealed partial class Motor
{
    static string ArqCabosAntigo => Path.Combine(Base.Dados, "cabos-desligados.json");
    static string ArqCabos => Path.Combine(Base.Dados, "cabos-ligados.json");

    readonly HashSet<string> ladoRecusado = [];   // side Windows would not turn on: not retried this run (each try costs up to 1.5 s)
    readonly HashSet<string> ligadosPeloFah = []; // cable endpoints that were disabled and FAH turned on: off again on exit

    bool FahLigou(string id) { lock (ligadosPeloFah) return ligadosPeloFah.Contains(id); }

    /// <summary>Turns endpoints on, listing them on disk first (crash safety). HRESULT of the first failure, 0 = all on.</summary>
    int LigarCabos(string[] ids)
    {
        lock (ligadosPeloFah) { foreach (var x in ids) ligadosPeloFah.Add(x); GravarLigados(); }
        int hr = 0;
        foreach (var x in ids) { int h; try { h = PadraoWindows.Visivel(x, true); } catch (Exception e) { h = e.HResult; } if (h != 0 && hr == 0) hr = h; }
        return hr;
    }

    // caller holds the lock on ligadosPeloFah
    void GravarLigados()
    {
        try { if (ligadosPeloFah.Count == 0) File.Delete(ArqCabos); else File.WriteAllText(ArqCabos, JsonSerializer.Serialize(ligadosPeloFah)); }
        catch (Exception e) { Log("cabos ligados: " + e.Message); }
    }

    /// <summary>Disabled sides of the pair FAH will use: turns them on and waits for Windows to show it. Nothing else is turned on.
    /// Any failure = the check's original answer, so the veil names the side to turn on by hand.</summary>
    Achado LigarOutroLado(Achado a) => LigarPar(a, () => Cabos.Detectar(), "som");

    /// <summary>Same for the mic pair (second cable).</summary>
    Achado DetectarMicLigando(Cabo? som) => LigarPar(Cabos.DetectarMic(som), () => Cabos.DetectarMic(som), "microfone");

    Achado LigarPar(Achado a, Func<Achado> detectar, string lado)
    {
        if (Environment.GetEnvironmentVariable("FAH_SIMULAR_PADRAO") != null) return a;
        string[] ids = a.Ligar is { } um ? [um] : a.Estado == "desativado" ? a.DesativadosIds : [];
        if (ids.Length == 0) return a;
        string id = string.Join(",", ids);
        lock (ladoRecusado) if (ladoRecusado.Contains(id)) return a;
        int hr = LigarCabos(ids);
        if (hr == 0)
        {
            var l = Cabos.Log; Cabos.Log = null;
            try
            {
                for (int i = 0; i < 6; i++)
                {
                    Thread.Sleep(250);
                    var b = detectar();
                    if (b.Cabo != null) { Log($"cabo do {lado}: ligou para usar: {b.Cabo.Tocar.Nome} -> {b.Cabo.Captar.Nome}"); return b; }
                }
            }
            finally { Cabos.Log = l; }
        }
        lock (ladoRecusado) ladoRecusado.Add(id);
        Log($"cabo do {lado}: não ligou ({string.Join(" + ", a.Desativados)}): 0x{hr:x8}");
        return a;
    }

    /// <summary>Start, before any cable lookup: old versions' list turned back on (migration); a crashed run's list adopted, so this
    /// run's exit turns those off.</summary>
    void AtivarCabos()
    {
        if (Environment.GetEnvironmentVariable("FAH_SIMULAR_PADRAO") != null) return;
        if (File.Exists(ArqCabosAntigo))
        {
            try
            {
                var ids = JsonSerializer.Deserialize<string[]>(File.ReadAllText(ArqCabosAntigo)) ?? [];
                foreach (var id in ids) { int hr = PadraoWindows.Visivel(id, true); if (hr != 0) Log($"cabo não ativou: 0x{hr:x8}"); }
                Log($"cabos desligados por versão antiga do FAH religados ({ids.Length})");
            }
            catch (Exception e) { Log("religar cabos antigos: " + e.Message); }
            try { File.Delete(ArqCabosAntigo); } catch { }
        }
        try
        {
            if (File.Exists(ArqCabos) && JsonSerializer.Deserialize<string[]>(File.ReadAllText(ArqCabos)) is { Length: > 0 } ids)
                lock (ligadosPeloFah) foreach (var id in ids) ligadosPeloFah.Add(id);
        }
        catch (Exception e) { Log("cabos ligados: " + e.Message); }
    }

    /// <summary>Exit, after the Windows defaults were given back: cables FAH turned on go off again.</summary>
    void DesativarCabos()
    {
        if (Environment.GetEnvironmentVariable("FAH_SIMULAR_PADRAO") != null) return;
        lock (ligadosPeloFah)
        {
            if (ligadosPeloFah.Count == 0) return;
            int n = ligadosPeloFah.Count;
            foreach (var id in ligadosPeloFah.ToArray())
            {
                if (DesligarCabo(id, Log)) ligadosPeloFah.Remove(id);
            }
            GravarLigados();
            Log($"cabos que o FAH ligou desligados de novo ({n - ligadosPeloFah.Count}/{n})");
        }
    }

    /// <summary>Off, unless it is a Windows default (restore failed: turning it off would leave Windows with no sound).</summary>
    static bool DesligarCabo(string id, Action<string> log)
    {
        try
        {
            if (PadraoWindows.EPadrao(id)) { log("cabo ficou ligado: ainda é padrão do Windows"); return false; }
            int hr = PadraoWindows.Visivel(id, false);
            if (hr != 0) log($"cabo não desligou: 0x{hr:x8}");
            return hr == 0;
        }
        catch (Exception e) { log("desligar cabo: " + e.Message); return false; }
    }

    /// <summary>Guardian (FAH died): once the defaults are back, the cables FAH turned on go off.</summary>
    static void DesligarCabosOrfaos()
    {
        try
        {
            if (!File.Exists(ArqCabos) || JsonSerializer.Deserialize<string[]>(File.ReadAllText(ArqCabos)) is not { Length: > 0 } ids) return;
            var resto = ids.Where(id => !DesligarCabo(id, Base.Log)).ToArray();
            if (resto.Length == 0) File.Delete(ArqCabos); else File.WriteAllText(ArqCabos, JsonSerializer.Serialize(resto));
            Base.Log($"guardião desligou os cabos que o FAH ligou ({ids.Length - resto.Length}/{ids.Length})");
        }
        catch (Exception e) { Base.Log("guardião cabos: " + e.Message); }
    }
}
