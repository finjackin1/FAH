// "Abaixar o resto ao falar" (ducking): while you speak, the other programs' sound sessions go down by X dB, back up after you stop.
// Own thread (MTA, 50 ms tick), apart from the Mixer thread. Never touches FAH, call programs (editable list) or muted sessions.
// Safety: the volume each session had is kept in memory AND in usuario\dados\ducking.json while anything is lowered; it is put back on
// release, on switch-off, on exit, and on the next start if FAH died with sessions still down. A user change during the dip wins:
// that session is let go and never written again in this dip.
using System.Diagnostics;
using System.IO;
using System.Text.Json;
using NAudio.CoreAudioApi;

namespace FAH;

sealed class Ducking : IDisposable
{
    public static readonly string[] ForaPadrao = ["Discord", "Teams", "ms-teams", "Zoom", "Telegram", "WhatsApp"];
    const int TiqueMs = 50, FalaMinMs = 150, SilencioMs = 800;
    readonly string arquivo;
    readonly Func<bool> falando;
    readonly Action<string> log;
    readonly Thread th;
    volatile bool vivo = true;
    readonly AutoResetEvent acorda = new(false);   // switched off = the thread sleeps until switched on (no 50 ms tick)
    // settings (any thread)
    volatile bool ligado;
    volatile float alvoDb = -12;
    volatile string[] fora = ForaPadrao;
    /// <summary>Extra test filter: when set, only sessions of these PIDs are touched (tests never touch the user's programs).</summary>
    public volatile uint[]? SoPids;
    // thread state
    sealed class Alvo { public required AudioSessionControl S; public required string Id; public uint Pid; public string Exe = ""; public float Base, Escrito; }
    readonly Dictionary<string, Alvo> alvos = [];
    readonly HashSet<string> soltos = [];          // sessions the user moved during this dip
    readonly Dictionary<uint, string> nomes = [];
    MMDeviceEnumerator? en;
    float g = 1;                                   // current factor
    bool abaixado;
    int falaMs, silMs, desdeLista;
    public bool Abaixado => abaixado;
    public float Fator => g;

    public Ducking(string arquivo, Func<bool> falando, Action<string> log)
    {
        this.arquivo = arquivo; this.falando = falando; this.log = log;
        th = new Thread(Laco) { IsBackground = true, Name = "ducking" };
        th.SetApartmentState(ApartmentState.MTA);
        th.Start();
    }

    public void Configurar(bool on, float db, string[]? foraLista)
    {
        alvoDb = Math.Clamp(db, -40, -1);
        if (foraLista != null) fora = foraLista;
        ligado = on; acorda.Set();
    }

    void Laco()
    {
        try { en = new MMDeviceEnumerator(); RestaurarArquivo(); }
        catch (Exception e) { log("ducking: início: " + e.Message); }
        while (vivo)
        {
            if (ligado || abaixado || alvos.Count > 0) Thread.Sleep(TiqueMs); else { acorda.WaitOne(); falaMs = silMs = 0; }
            try { Passo(); } catch (Exception e) { log("ducking: " + e.Message); }
        }
        try { Soltar(); } catch (Exception e) { log("ducking: saída: " + e.Message); }
        en?.Dispose();
    }

    void Passo()
    {
        bool fala = ligado && falando();
        if (fala) { falaMs += TiqueMs; silMs = 0; } else { silMs += TiqueMs; falaMs = 0; }
        if (!ligado) { if (abaixado || alvos.Count > 0) Soltar(); return; }
        if (!abaixado && falaMs >= FalaMinMs) { abaixado = true; soltos.Clear(); desdeLista = 1000; }   // 1000 = list on this very tick
        else if (abaixado && silMs >= SilencioMs) abaixado = false;
        float alvo = abaixado ? MathF.Pow(10, alvoDb / 20) : 1;
        if (alvo == g && !abaixado) { if (alvos.Count > 0) Limpar(); return; }
        // ramp: down in ~150 ms, up in ~500 ms (in dB, so it sounds even)
        float gDb = 20 * MathF.Log10(g), aDb = 20 * MathF.Log10(alvo), passoDb = alvo < g ? 40f * TiqueMs / 150 : 40f * TiqueMs / 500;
        gDb = gDb > aDb ? Math.Max(aDb, gDb - passoDb) : Math.Min(aDb, gDb + passoDb);
        g = Math.Abs(gDb - aDb) < 0.01f ? alvo : MathF.Pow(10, gDb / 20);
        if (abaixado && (desdeLista += TiqueMs) >= 1000) { Listar(); desdeLista = 0; }   // programs that started sound mid-dip
        Aplicar();
        if (!abaixado && g >= 1) Limpar();
    }

    /// <summary>Takes in the sessions playing now (render, all devices) that may be lowered; saves the file if the set grew.</summary>
    void Listar()
    {
        if (en == null) return;
        int eu = Environment.ProcessId; bool novo = false;
        var foraAgora = fora; var so = SoPids;
        foreach (var d in en.EnumerateAudioEndPoints(DataFlow.Render, DeviceState.Active))
        {
            try
            {
                var lst = d.AudioSessionManager; lst.RefreshSessions(); var ss = lst.Sessions;
                for (int i = 0; i < ss.Count; i++)
                {
                    var s = ss[i]; bool fica = false;
                    try
                    {
                        uint pid = s.GetProcessID;
                        if (pid == 0 || pid == eu || s.IsSystemSoundsSession || s.State == NAudio.CoreAudioApi.Interfaces.AudioSessionState.AudioSessionStateExpired) continue;
                        if (so != null && !so.Contains(pid)) continue;
                        string id = s.GetSessionInstanceIdentifier;
                        if (string.IsNullOrEmpty(id) || alvos.ContainsKey(id) || soltos.Contains(id)) continue;
                        string exe = Nome(pid);
                        if (exe == "" || foraAgora.Any(f => exe.Contains(f, StringComparison.OrdinalIgnoreCase))) continue;
                        var sv = s.SimpleAudioVolume;
                        if (sv.Mute) continue;
                        float v = sv.Volume;
                        alvos[id] = new Alvo { S = s, Id = id, Pid = pid, Exe = exe, Base = v, Escrito = v }; fica = novo = true;
                    }
                    catch { }
                    finally { if (!fica) s.Dispose(); }
                }
            }
            catch { }
            finally { d.Dispose(); }
        }
        if (novo) Gravar();
    }

    string Nome(uint pid)
    {
        if (nomes.TryGetValue(pid, out var n)) return n;
        try { using var p = Process.GetProcessById((int)pid); n = p.ProcessName; } catch { n = ""; }
        return nomes[pid] = n;
    }

    void Aplicar()
    {
        List<string>? sair = null;
        foreach (var a in alvos.Values)
        {
            try
            {
                var sv = a.S.SimpleAudioVolume; float agora = sv.Volume;
                if (Math.Abs(agora - a.Escrito) > 0.01f || sv.Mute)
                {   // the user (or the program) moved it: that value is the one they want; let go, never overwrite
                    (sair ??= []).Add(a.Id); soltos.Add(a.Id); continue;
                }
                float v = Math.Clamp(a.Base * g, 0, 1);
                if (Math.Abs(v - agora) > 1e-4f) sv.Volume = v;
                a.Escrito = v;
            }
            catch { (sair ??= []).Add(a.Id); }                          // session gone (program closed)
        }
        if (sair != null) { foreach (var id in sair) { alvos[id].S.Dispose(); alvos.Remove(id); } Gravar(); }
    }

    /// <summary>Everything back to its own volume now (switch-off / exit).</summary>
    void Soltar()
    {
        abaixado = false; g = 1;
        foreach (var a in alvos.Values)
        {
            try { var sv = a.S.SimpleAudioVolume; if (Math.Abs(sv.Volume - a.Escrito) <= 0.01f) sv.Volume = a.Base; } catch { }
        }
        Limpar();
    }

    void Limpar()
    {
        foreach (var a in alvos.Values) try { a.S.Dispose(); } catch { }
        alvos.Clear(); soltos.Clear(); nomes.Clear(); g = 1;
        try { if (File.Exists(arquivo)) File.Delete(arquivo); } catch { }
    }

    sealed record Linha(string Id, uint Pid, string Exe, float Base, float Fator);

    void Gravar()
    {
        try
        {
            if (alvos.Count == 0) { if (File.Exists(arquivo)) File.Delete(arquivo); return; }
            float f = MathF.Pow(10, alvoDb / 20);
            var tmp = arquivo + ".tmp";
            File.WriteAllText(tmp, JsonSerializer.Serialize(alvos.Values.Select(a => new Linha(a.Id, a.Pid, a.Exe, a.Base, f)).ToList()));
            File.Move(tmp, arquivo, true);
        }
        catch (Exception e) { log("ducking: arquivo: " + e.Message); }
    }

    /// <summary>Start: a file left by a crash = sessions may still be down. Each one still alive and still at or below its lowered volume goes back.</summary>
    void RestaurarArquivo()
    {
        if (!File.Exists(arquivo) || en == null) return;
        List<Linha>? lst = null;
        try { lst = JsonSerializer.Deserialize<List<Linha>>(File.ReadAllText(arquivo)); } catch { }
        int feitos = 0;
        if (lst is { Count: > 0 })
        {
            var porId = lst.ToDictionary(l => l.Id);
            foreach (var d in en.EnumerateAudioEndPoints(DataFlow.Render, DeviceState.Active))
            {
                try
                {
                    var lst2 = d.AudioSessionManager; lst2.RefreshSessions(); var ss = lst2.Sessions;
                    for (int i = 0; i < ss.Count; i++)
                    {
                        using var s = ss[i];
                        try
                        {
                            if (!porId.TryGetValue(s.GetSessionInstanceIdentifier ?? "", out var l)) continue;
                            var sv = s.SimpleAudioVolume;
                            float v = sv.Volume;   // only if still inside the dip (lowered or mid-ramp): never undo a user change
                            if (v < l.Base - 0.005f && v >= l.Base * l.Fator - 0.02f) { sv.Volume = l.Base; feitos++; }
                        }
                        catch { }
                    }
                }
                catch { }
                finally { d.Dispose(); }
            }
        }
        try { File.Delete(arquivo); } catch { }
        log($"ducking: volumes devolvidos após queda ({feitos} de {lst?.Count ?? 0})");
    }

    public void Dispose()
    {
        vivo = false; acorda.Set();
        th.Join(2000);
    }
}
