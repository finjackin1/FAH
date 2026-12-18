// Mixer engine (28/10, "Mesa de som"): real devices (volume/mute/format, L/R peaks), programs making sound (sessions),
// per-program volume/mute = the Windows session itself (same numbers as the Windows mixer, learn.microsoft.com ISimpleAudioVolume) and
// pin (= per-app default device, IAudioPolicyConfig, undocumented, EarTrumpet-style).
// Runs on its own thread ONLY while the Mixer screen is visible. Program shows after 0.3 s of sound, leaves after 8 s of silence.
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using NAudio.CoreAudioApi;
using NAudio.CoreAudioApi.Interfaces;

namespace FAH.Audio;

public sealed record Fixo(string X, string N, string Lado, string Aparelho);   // exe, shown name, som|mic, device name

public sealed class Mesa
{
    const float Limiar = 0.001f;
    /// <summary>02/11: session level used instead of mute/0 while a copy of the program has its own volume (process loopback carries
    /// the session volume; the copy multiplies back by 1/level). Measured exact by FAH.Testes --piso.</summary>
    public const float Piso = 1e-5f;
    const double Entra = 0.3, Sai = 8;

    /// <summary>Snapshot changed (devices, defaults, volumes, programs in the row) -> UI "mixer".</summary>
    public Action<object>? AoMudar;
    /// <summary>Levels every 100 ms -> UI "mixniv".</summary>
    public Action<object>? AoNivel;
    /// <summary>Name of the device FAH plays to while on (Windows default is the cable then); null = FAH off.</summary>
    public Func<string?>? SaidaFah;
    /// <summary>Real mic FAH records while its mic path is on (Windows default = the cable then): shown as the mic default.</summary>
    public Func<string?>? MicFah;
    /// <summary>31/10: endpoint id of the render side of FAH's mic cable (voice + programs sent into the mic): the mic default's meter shows it.</summary>
    public Func<string?>? CaboMicFah;
    /// <summary>01/11: cable endpoints that stand for FAH's devices (programs play into / record from them): the device fader moves them too. Null = that path is off.</summary>
    public Func<string?>? CaboSomPar, CaboMicPar;
    /// <summary>Pins changed (UI saves them).</summary>
    public Action<List<Fixo>>? AoFixar;
    public Action<string>? Log;
    public List<Fixo> Fixos = [];
    /// <summary>exe path -> PNG data URI of its icon (done by the window: System.Drawing lives there); null = letter.</summary>
    public Func<string, string?>? Icone;
    readonly Dictionary<string, string> icos = [];          // exe name -> data URI ("" = none); kept for the run so pinned programs keep it after closing

    readonly ConcurrentQueue<Action> fila = new();
    readonly AutoResetEvent acorda = new(false);
    volatile bool visivel;
    Thread? fio;

    sealed class Dev { public required MMDevice D; public required string Id, Nome, Lado; public bool Virtual; }
    sealed record Fora(string Id, string Nome, string Lado);
    volatile List<Fora> desativados = [];
    /// <summary>Told to the UI when a turn-off / turn-on fails (plain sentence).</summary>
    public Action<string>? Aviso;
    sealed class Ses { public required AudioSessionControl S; public required uint Pid; public required string X, Lado, DevId, Id; }
    sealed class Prog { public string N = ""; public double Ini, Ult = -99; public bool Visivel; public float Nivel; }

    List<Dev> devs = [];
    List<Ses> sess = [];
    readonly Dictionary<string, Prog> progs = [];           // "lado:exe"
    readonly HashSet<uint> aplicados = [];                  // pids that already got their pin this run
    readonly Stopwatch rel = Stopwatch.StartNew();
    string ultimo = "";

    public void Mostrar(bool on)
    {
        visivel = on;
        if (on) Fio();
        ultimo = "";
        acorda.Set();
    }

    /// <summary>A copy with its own volume needs the floor held even with the Mixer closed.</summary>
    public void Vigiar() { if (HaCopias?.Invoke() == true) Fio(); }

    /// <summary>A copy started/stopped or changed its volume: hold or release the floor now.</summary>
    public void Acordar() { Fio(); acorda.Set(); }

    void Fio() { if (fio != null) return; fio = new Thread(Laco) { IsBackground = true, Name = "mesa" }; fio.SetApartmentState(ApartmentState.MTA); fio.Start(); }

    /// <summary>Commands from the UI run on the mixer thread (same COM apartment as the cached objects).</summary>
    public void Fazer(Action a) { fila.Enqueue(a); acorda.Set(); }

    void Laco()
    {
        int volta = 0;
        while (true)
        {
            if (!visivel)
            {
                Soltar();
                int t = 0;
                while (!visivel)
                {
                    // 02/11: a copy with its own volume needs its original's session held at the floor (Pisos) also with the Mixer closed:
                    // 100 ms check, full pass every 2 s
                    bool copias = HaCopias?.Invoke() == true;
                    acorda.WaitOne(copias ? 100 : presos ? 2000 : Timeout.Infinite); Comandos();
                    if (!visivel && (copias || presos))
                        try { if (!copias || t++ % 20 == 0) Enumerar(); Pisos(); } catch (Exception e) { Log?.Invoke("mixer: " + e.Message); }
                }
                Soltar(); volta = 0;
            }
            Comandos();
            try
            {
                if (volta++ % 10 == 0) { Enumerar(); Despertar(MicFah?.Invoke()); Alinhar(); Instantaneo(); }
                Niveis();
            }
            catch (Exception e) { Log?.Invoke("mixer: " + e.Message); devs = []; volta = 0; }
            acorda.WaitOne(100);
        }
    }

    void Comandos() { while (fila.TryDequeue(out var a)) { try { a(); } catch (Exception e) { Log?.Invoke("mixer: " + e.Message); } } }

    void Soltar()
    {
        foreach (var s in sess) try { s.S.Dispose(); } catch { }
        foreach (var d in devs) try { d.D.Dispose(); } catch { }
        sess = []; devs = []; progs.Clear();
        foreach (var c in vivos.Values) Fechar(c);
        vivos.Clear(); recusou.Clear();
    }

    // 31/10: a capture endpoint's meter only moves while something records from it: while the Mixer is open, every real mic
    // FAH does not record gets a silent capture (data dropped) so its meter follows the voice like the Windows Recording tab.
    readonly Dictionary<string, (WasapiCapture C, MMDevice D)> vivos = [];
    readonly Dictionary<string, double> recusou = [];       // id -> when it failed (exclusive use etc.): retried after 10 s

    static void Fechar((WasapiCapture C, MMDevice D) c) { try { c.C.StopRecording(); } catch { } try { c.C.Dispose(); } catch { } try { c.D.Dispose(); } catch { } }

    void Despertar(string? fahM)
    {
        var quer = devs.Where(d => d.Lado == "mic" && !d.Virtual && !(fahM != null && (d.Nome == fahM || fahM.StartsWith(d.Nome)))).Select(d => d.Id).ToHashSet();
        foreach (var id in vivos.Keys.Where(k => !quer.Contains(k)).ToList()) { Fechar(vivos[id]); vivos.Remove(id); }
        foreach (var id in quer.Where(k => !vivos.ContainsKey(k) && !(recusou.TryGetValue(k, out var t) && Agora - t < 10)))
        {
            MMDevice? d = null;
            try
            {
                using var en = new MMDeviceEnumerator(); d = en.GetDevice(id);
                var c = new WasapiCapture(d, true, 100);
                c.StartRecording(); vivos[id] = (c, d); recusou.Remove(id);
            }
            catch (Exception e) { try { d?.Dispose(); } catch { } if (!recusou.ContainsKey(id)) Log?.Invoke("mixer: medidor do microfone: " + e.Message); recusou[id] = Agora; }
        }
    }

    void Enumerar()
    {
        foreach (var s in sess) try { s.S.Dispose(); } catch { }
        foreach (var d in devs) try { d.D.Dispose(); } catch { }
        var nd = new List<Dev>(); var ns = new List<Ses>();
        Padroes();
        using var en = new MMDeviceEnumerator();
        int eu = Environment.ProcessId;
        bool refez = false;                         // one stale name re-read per pass (no 0.9 s pass every 15 s)
        foreach (var (fluxo, lado) in new[] { (DataFlow.Render, "som"), (DataFlow.Capture, "mic") })
            foreach (var d in en.EnumerateAudioEndPoints(fluxo, DeviceState.Active))
            {
                // each property read costs ~50 ms on some PCs (29/10: 9 endpoints = 0.9 s, meters froze every second): cached 15 s
                string id = d.ID;
                if (!cache.TryGetValue(id, out var cn) || (!refez && Agora - cn.T > 15 && (refez = true))) cache[id] = cn = (Aparelhos.Nome(d), Aparelhos.EhCabo(d), Agora);
                string nome = cn.Nome;
                if (nome.Contains("Hands-Free")) { d.Dispose(); continue; }
                nd.Add(new Dev { D = d, Id = id, Nome = nome, Lado = lado, Virtual = cn.Virtual });
                try
                {
                    var lst = d.AudioSessionManager; lst.RefreshSessions(); var ss = lst.Sessions;
                    for (int i = 0; i < ss.Count; i++)
                    {
                        var s = ss[i]; uint pid = s.GetProcessID;
                        if (pid == 0 || pid == eu || s.IsSystemSoundsSession || s.State == AudioSessionState.AudioSessionStateExpired) { s.Dispose(); continue; }
                        var (x, n, cam) = Programa(pid, s.DisplayName);
                        if (x == "") { s.Dispose(); continue; }
                        if (!icos.ContainsKey(x)) { string ic = ""; try { if (cam != "") ic = Icone?.Invoke(cam) ?? ""; } catch { } icos[x] = ic; }
                        string sid = ""; try { sid = s.GetSessionInstanceIdentifier; } catch { }
                        ns.Add(new Ses { S = s, Pid = pid, X = x, Lado = lado, DevId = d.ID, Id = sid });
                        if (!progs.TryGetValue(lado + ":" + x, out var p)) progs[lado + ":" + x] = p = new Prog();
                        p.N = n;
                    }
                }
                catch { }
            }
        devs = nd; sess = ns;
        // 14/12: devices turned off in the Sound panel (Disabled) are listed apart so the mixer can turn them back on; cables and Hands-Free never
        var no = new List<Fora>();
        foreach (var (fluxo, lado) in new[] { (DataFlow.Render, "som"), (DataFlow.Capture, "mic") })
            foreach (var d in en.EnumerateAudioEndPoints(fluxo, DeviceState.Disabled))
                try
                {
                    string id = d.ID;
                    if (!cache.TryGetValue(id, out var cn)) cache[id] = cn = (Aparelhos.Nome(d), Aparelhos.EhCabo(d), Agora);
                    if (!cn.Virtual && !cn.Nome.Contains("Hands-Free")) no.Add(new Fora(id, cn.Nome, lado));
                }
                catch { }
                finally { d.Dispose(); }
        desativados = no;
        foreach (var k in logico.Keys.Where(k => !sess.Any(s => s.Id == k)).ToList()) logico.Remove(k);
        foreach (var s in sess) Reaplicar(s.Pid, s.X, s.Lado);
        foreach (var k in progs.Keys.ToList()) if (!sess.Any(s => s.Lado + ":" + s.X == k)) progs.Remove(k);
    }

    readonly Dictionary<string, (string Nome, bool Virtual, double T)> cache = [];
    static readonly Dictionary<uint, (string, string, string)> nomes = [];
    static (string x, string n, string cam) Programa(uint pid, string disp)
    {
        if (nomes.TryGetValue(pid, out var r)) return r;
        string x = "", n = "", cam = Caminho(pid);
        try { using var p = Process.GetProcessById((int)pid); x = p.ProcessName; } catch { }
        try { if (cam != "") n = FileVersionInfo.GetVersionInfo(cam).FileDescription ?? ""; } catch { }
        if (!string.IsNullOrWhiteSpace(disp) && !disp.StartsWith('@')) n = disp;
        if (string.IsNullOrWhiteSpace(n)) n = x.Length > 0 ? char.ToUpper(x[0]) + x[1..] : x;
        return nomes[pid] = (x, n.Trim(), cam);
    }

    /// <summary>Exe path; limited query works on elevated and 32-bit processes too (MainModule does not).</summary>
    static string Caminho(uint pid)
    {
        var h = OpenProcess(0x1000, false, pid); if (h == IntPtr.Zero) return "";
        try { var b = new System.Text.StringBuilder(1024); int n = b.Capacity; return QueryFullProcessImageNameW(h, 0, b, ref n) ? b.ToString() : ""; }
        finally { CloseHandle(h); }
    }
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint acesso, bool herda, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool QueryFullProcessImageNameW(IntPtr h, int f, System.Text.StringBuilder b, ref int n);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    string Ico(string x) => icos.GetValueOrDefault(x, "");

    /// <summary>Windows keeps pins per program, but a program started before the pin may not have it: give it once per pid.</summary>
    void Reaplicar(uint pid, string x, string lado)
    {
        var f = Fixos.FirstOrDefault(f => f.X == x && f.Lado == lado);
        if (f == null || !aplicados.Add(pid)) return;
        var d = devs.FirstOrDefault(d => d.Lado == lado && d.Nome == f.Aparelho);
        if (d != null) try { PorPrograma.Definir(pid, lado == "mic", d.Id); } catch (Exception e) { Log?.Invoke($"fixar {x} ({pid}): " + e.Message); }
    }

    // ---- 02/11 floor: a copy with its own volume must keep hearing its program while the original is muted/at 0.
    // Logical volume (what the user set, what the Mixer shows) is kept per session; the physical one is the floor form of it while
    // Independente(x): muted/0 -> Piso unmuted, the copy multiplies back by 1/physical (Sessao). Anything else = changed outside FAH.
    /// <summary>exe -> a live copy of its sound has its own volume (not following, not muted, above 0).</summary>
    public Func<string, bool>? Independente;
    /// <summary>Any copy (device or mic) running: the hidden loop keeps a fast pass.</summary>
    public Func<bool>? HaCopias;
    /// <summary>exe -> (physical volume, physical mute, logical volume, logical mute) of its playing sound session; any thread.</summary>
    public readonly ConcurrentDictionary<string, (float Qf, bool Mf, float Ql, bool Ml)> Sessao = new(StringComparer.OrdinalIgnoreCase);
    readonly Dictionary<string, (float Q, bool M)> logico = [];

    bool Indep(Ses s) => s.Lado == "som" && Independente?.Invoke(s.X) == true;
    static (float Q, bool M) Forma((float Q, bool M) l, bool indep) => indep ? (l.M ? Piso : Math.Max(l.Q, Piso), false) : l;
    static bool Igual((float Q, bool M) a, (float Q, bool M) b) => a.M == b.M && Math.Abs(a.Q - b.Q) <= .002f;

    (float Q, bool M) Ler(Ses s)
    {
        var sv = s.S.SimpleAudioVolume; (float Q, bool M) f = (sv.Volume, sv.Mute);
        if (s.Id != "" && logico.TryGetValue(s.Id, out var l) && (Igual(f, Forma(l, true)) || Igual(f, Forma(l, false)))) return l;
        if (s.Id != "") logico[s.Id] = f;
        return f;
    }

    void Escrever(Ses s, float? q, bool? m)
    {
        var l = Ler(s); l = (q ?? l.Q, m ?? l.M);
        if (s.Id != "") logico[s.Id] = l;
        var f = Forma(l, Indep(s)); var sv = s.S.SimpleAudioVolume;
        if (Math.Abs(sv.Volume - f.Q) > 1e-7f) sv.Volume = f.Q;
        if (sv.Mute != f.M) sv.Mute = f.M;
    }

    /// <summary>Every pass: physical = floor form of logical (copy started/stopped, own volume moved); publishes Sessao.</summary>
    bool presos;                                            // some session is at its floor form now (a pass must release it)
    void Pisos()
    {
        bool pr = false;
        foreach (var s in sess) if (s.Lado == "som")
            try
            {
                var l = Ler(s); var f = Forma(l, Indep(s)); var sv = s.S.SimpleAudioVolume; pr |= f != l;
                if (sv.Mute != f.M || Math.Abs(sv.Volume - f.Q) > (f.Q < .01f ? 1e-7f : .002f)) Escrever(s, null, null);
            }
            catch { }
        presos = pr;
        Publicar();
    }

    void Publicar()
    {
        var feitos = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var s in sess.Where(s => s.Lado == "som").OrderByDescending(Ativa))
        {
            if (feitos.Contains(s.X)) continue;
            try { var sv = s.S.SimpleAudioVolume; var l = Ler(s); Sessao[s.X] = (sv.Volume, sv.Mute, l.Q, l.M); feitos.Add(s.X); } catch { }
        }
        foreach (var k in Sessao.Keys) if (!feitos.Contains(k)) Sessao.TryRemove(k, out _);
    }

    /// <summary>FAH closing: sessions held at the floor get their real volume/mute back (Windows remembers it per program).</summary>
    public void SoltarPisos(int ms = 1500)
    {
        Independente = null;
        if (fio == null) return;
        var t = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Fazer(() => { foreach (var s in sess) if (s.Lado == "som") try { Escrever(s, null, null); } catch { } t.TrySetResult(); });
        t.Task.Wait(ms);
    }

    static bool Ativa(Ses s) { try { return s.S.State == AudioSessionState.AudioSessionStateActive; } catch { return false; } }

    double Agora => rel.Elapsed.TotalSeconds;

    void Niveis()
    {
        double t = Agora;
        foreach (var p in progs.Values) p.Nivel = 0;
        foreach (var s in sess)
        {
            float v = 0; try { v = s.S.AudioMeterInformation.MasterPeakValue; } catch { }
            var p = progs[s.Lado + ":" + s.X]; p.Nivel = Math.Max(p.Nivel, v);
        }
        bool mudou = false;
        // a muted program with an open stream stays in the row (it may read silent): it can always be unmuted here
        var calados = sess.Where(s => Ativa(s) && Calado(s)).Select(s => s.Lado + ":" + s.X).ToHashSet();
        foreach (var (k, p) in progs)
        {
            if (p.Nivel > Limiar) { if (t - p.Ult > 1) p.Ini = t; p.Ult = t; if (!p.Visivel && t - p.Ini >= Entra) { p.Visivel = true; mudou = true; } }
            else if (calados.Contains(k)) { p.Ult = t; if (!p.Visivel) { p.Visivel = true; mudou = true; } }
            else if (p.Visivel && t - p.Ult > Sai) { p.Visivel = false; mudou = true; }
        }
        var d = new Dictionary<string, float[]>();
        foreach (var dv in devs)
        {
            try { var pv = dv.D.AudioMeterInformation.PeakValues; float l = pv.Count > 0 ? pv[0] : 0, r = pv.Count > 1 ? pv[1] : l; d[dv.Id] = [MathF.Round(l, 3), MathF.Round(r, 3)]; }
            catch { d[dv.Id] = [0, 0]; }
        }
        // the mic FAH records: show what the call hears (processed voice + programs sent into the mic) = its cable's render side
        string? fahM = MicFah?.Invoke(), cabo = CaboMicFah?.Invoke();
        if (fahM != null && cabo != null && d.TryGetValue(cabo, out var nc))
            foreach (var m in devs.Where(x => x.Lado == "mic" && !x.Virtual && (x.Nome == fahM || fahM.StartsWith(x.Nome)))) d[m.Id] = [nc.Max(), nc.Max()];
        AoNivel?.Invoke(new { d, a = progs.ToDictionary(k => k.Key, k => MathF.Round(k.Value.Nivel, 3)) });
        Pisos();
        if (mudou || VolMudou()) Instantaneo();
    }

    bool Calado(Ses s) { try { return Ler(s).M; } catch { return false; } }

    /// <summary>31/10: volumes changed elsewhere (Windows mixer, Windhawk, keys) reach the UI within 100 ms, not on the next 1 s pass.</summary>
    string sigVol = "";
    bool VolMudou()
    {
        var b = new System.Text.StringBuilder();
        foreach (var dv in devs) try { var ev = dv.D.AudioEndpointVolume; b.Append((int)Math.Round(ev.MasterVolumeLevelScalar * 100)).Append(ev.Mute ? 'm' : ','); } catch { b.Append('?'); }
        foreach (var s in sess) try { var sv = s.S.SimpleAudioVolume; b.Append((int)Math.Round(sv.Volume * 100)).Append(sv.Mute ? 'm' : ';'); } catch { b.Append('?'); }
        var n = b.ToString(); if (n == sigVol) return false;
        sigVol = n; return true;
    }

    /// <summary>The program's volume exactly as the Windows volume mixer holds it (session volume): the session playing now, else the
    /// one on the default device. aberto = false: no session (program closed), nothing to read or change.</summary>
    (int v, bool m, bool aberto) VolProg(string lado, string x)
    {
        foreach (var s in sess.Where(s => s.Lado == lado && s.X == x).OrderByDescending(Ativa).ThenByDescending(s => s.DevId == (lado == "mic" ? padM : padS)))
            try { var (q, mq) = Ler(s); return ((int)Math.Round(q * 100), mq, true); } catch { }
        return (100, false, false);
    }

    string? padS, padM;                                     // Windows default endpoint ids, read each full pass

    void Instantaneo()
    {
        string? fah = SaidaFah?.Invoke(), fahM = MicFah?.Invoke();
        Padroes();
        object Lado(string lado) => devs.Where(d => d.Lado == lado && !d.Virtual).Select(d =>
        {
            int vol = 100; bool m = false; string f = "", c = "";
            try { var ev = d.D.AudioEndpointVolume; vol = (int)Math.Round(ev.MasterVolumeLevelScalar * 100); m = ev.Mute; } catch { }
            (f, c) = Formato(d);
            bool p = EmUso(d, fah, fahM);
            return new
            {
                id = d.Id, n = d.Nome, t = lado == "som" ? "Saída" : "Microfone", ic = lado == "som" ? "fone" : "mic", p = p ? 1 : 0, f, c, vol, m = m ? 1 : 0,
                fixos = Fixos.Where(x => x.Lado == lado && x.Aparelho == d.Nome).Select(x => { var (v, mm, ab) = VolProg(lado, x.X); return new { x = x.X, n = x.N, lado, v, m = mm ? 1 : 0, fechado = ab ? 0 : 1, ic = Ico(x.X) }; }).ToList(),
            };
        }).ToList();
        var soltos = progs.Where(k => k.Value.Visivel).Select(k => { var (lado, x) = (k.Key[..3], k.Key[4..]); return (lado, x, k.Value.N); })
            .Where(p => !Fixos.Any(f => f.X == p.x && f.Lado == p.lado))
            .Select(p => { var (v, m, _) = VolProg(p.lado, p.x); return new { x = p.x, n = p.N, p.lado, v, m = m ? 1 : 0, ic = Ico(p.x) }; }).ToList();
        var off = desativados.Select(o => new { id = o.Id, n = o.Nome, lado = o.Lado }).ToList();
        var snap = new { som = Lado("som"), mic = Lado("mic"), soltos, fah = fah != null, fahMic = fahM != null, off };
        var j = System.Text.Json.JsonSerializer.Serialize(snap);
        if (j == ultimo) return;
        ultimo = j; AoMudar?.Invoke(snap);
    }

    /// <summary>The device the FAH plays/records on (or the Windows default while the FAH is off): the one shown as the default.</summary>
    bool EmUso(Dev d, string? fah, string? fahM) => d.Lado == "som" ? (fah != null ? d.Nome == fah || fah.StartsWith(d.Nome) : d.Id == padS) : fahM != null ? d.Nome == fahM || fahM.StartsWith(d.Nome) : d.Id == padM;

    /// <summary>Turns a device off / on like the Sound panel's "Disable / Enable" (IPolicyConfig.SetEndpointVisibility). The device in use
    /// (FAH or Windows default) is never turned off: the sound or the mic would vanish under it.</summary>
    public void Desativar(string id, bool desativar) => Fazer(() =>
    {
        string? fah = SaidaFah?.Invoke(), fahM = MicFah?.Invoke();
        Padroes();
        if (desativar) { var d = Achar(id); if (d == null) return; if (EmUso(d, fah, fahM) || d.Virtual) { Aviso?.Invoke("Este aparelho está em uso: escolha outro como padrão antes de desativar."); return; } }
        int hr; try { hr = PadraoWindows.Visivel(id, !desativar); } catch (Exception e) { hr = e.HResult; }
        if (hr != 0) { Log?.Invoke($"mixer: {(desativar ? "desativar" : "ativar")} aparelho falhou: 0x{hr:x8}"); Aviso?.Invoke(desativar ? "O Windows não deixou desativar este aparelho." : "O Windows não deixou ativar este aparelho."); return; }
        fmts.Remove(id); recusou.Remove(id);
        if (vivos.Remove(id, out var c)) Fechar(c);
        ultimo = ""; Enumerar(); Instantaneo();
        // the state flips a moment after the call (turn-on most of all): look again, so the list does not wait for the next full pass
        Task.Delay(700).ContinueWith(_ => Fazer(() => { Enumerar(); Instantaneo(); }));
    });

    // device format (the Windows "Format" setting): snapshots run up to 10/s, so read again only after 5 s
    readonly Dictionary<string, (string F, string C, double T)> fmts = [];
    (string, string) Formato(Dev d)
    {
        if (fmts.TryGetValue(d.Id, out var o) && Agora - o.T < 5) return (o.F, o.C);
        string f = "", c = "";
        try { if (Formatos.Atual(d.Id) is { } w) { f = $"{w.Bits} bits · {w.Taxa / 1000.0:0.###} kHz".Replace('.', ','); c = w.Canais switch { 1 => "Mono", 2 => "Estéreo", 6 => "5.1", 8 => "7.1", var n => n + " canais" }; } } catch { }
        fmts[d.Id] = (f, c, Agora); return (f, c);
    }

    /// <summary>A device's format was just changed: read it again now (and reopen its silent meter capture).</summary>
    public void FormatoMudou(string id) => Fazer(() =>
    {
        fmts.Remove(id); recusou.Remove(id);
        if (vivos.Remove(id, out var c)) Fechar(c);
        ultimo = ""; Enumerar(); Instantaneo();
    });

    void Padroes()
    {
        padS = padM = null;
        try { using var en = new MMDeviceEnumerator(); padS = en.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia).ID; } catch { }
        try { using var en = new MMDeviceEnumerator(); padM = en.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Multimedia).ID; } catch { }
    }

    /// <summary>Processes of a program making sound now (any thread: reads the last pass' snapshot).</summary>
    public uint[] Pids(string lado, string x) => [.. sess.Where(s => s.Lado == lado && s.X == x).Select(s => s.Pid).Distinct()];

    // ---- commands (called through Fazer)
    Dev? Achar(string id) => devs.FirstOrDefault(d => d.Id == id);

    public void Volume(string id, int vol) => Fazer(() =>
    {
        var d = Achar(id); if (d == null) return;
        float x = Math.Clamp(vol, 0, 100) / 100f; d.D.AudioEndpointVolume.MasterVolumeLevelScalar = x;
        if (Par(d) is { } c) c.D.AudioEndpointVolume.MasterVolumeLevelScalar = x;
    });

    /// <summary>The cable that goes with this device while FAH routes through it; null = none.</summary>
    Dev? Par(Dev d)
    {
        if (d.Virtual) return null;
        string? fah = d.Lado == "som" ? SaidaFah?.Invoke() : MicFah?.Invoke();
        if (fah == null || !(d.Nome == fah || fah.StartsWith(d.Nome))) return null;
        return (d.Lado == "som" ? CaboSomPar?.Invoke() : CaboMicPar?.Invoke()) is { } id ? Achar(id) : null;
    }

    /// <summary>Device and cable start equal, once per pair: not a continuous copy, which would undo Windows keys and can fight other programs (ping-pong seen 01/11).</summary>
    readonly HashSet<string> alinhados = [];
    void Alinhar()
    {
        foreach (var d in devs) if (Par(d) is { } c && alinhados.Add(d.Id + "|" + c.Id))
            try { float x = d.D.AudioEndpointVolume.MasterVolumeLevelScalar; if (Math.Abs(c.D.AudioEndpointVolume.MasterVolumeLevelScalar - x) > .004f) c.D.AudioEndpointVolume.MasterVolumeLevelScalar = x; } catch { }
    }
    public void Mudo(string id, bool m) => Fazer(() => { var d = Achar(id); if (d != null) d.D.AudioEndpointVolume.Mute = m; Instantaneo(); });

    /// <summary>Volume / mute of a program, written straight to its Windows sessions (the Windows mixer shows the same; Windows remembers it).</summary>
    public void VolumePrograma(string lado, string x, int? vol, bool? m) => Fazer(() => VolProgAgora(lado, x, vol, m));

    /// <summary>Taskbar wheel (Barra): sound program volume +- passo %, read and written in one queued step (fast wheel loses no notch).</summary>
    public void Rolar(string x, int passo) { Fio(); Fazer(() =>
    {
        if (!visivel && !sess.Any(s => s.Lado == "som" && s.X == x)) Enumerar();
        if (!sess.Any(s => s.Lado == "som" && s.X == x)) return;
        var (v, _, _) = VolProg("som", x);
        VolProgAgora("som", x, Math.Clamp(v + passo, 0, 100), null);
    }); }

    /// <summary>Taskbar: sound programs the Mixer shows now (row or pinned, with a session). Mixer closed = sessions playing now.</summary>
    public HashSet<string> Elegiveis(int ms = 1500)
    {
        var t = new TaskCompletionSource<HashSet<string>>(TaskCreationOptions.RunContinuationsAsynchronously);
        Fio(); Fazer(() =>
        {
            if (!visivel) Enumerar();
            var h = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var s in sess.Where(s => s.Lado == "som"))
            {
                bool ok = Fixos.Any(f => f.Lado == "som" && f.X == s.X);
                if (!ok && visivel) ok = progs.TryGetValue("som:" + s.X, out var p) && p.Visivel;
                if (!ok && !visivel) try { ok = s.S.State == AudioSessionState.AudioSessionStateActive; } catch { }
                if (ok) h.Add(s.X);
            }
            t.TrySetResult(h);
        });
        return t.Task.Wait(ms) ? t.Task.Result : [];
    }

    /// <summary>vol = 0..100 as in the Windows volume mixer; applied to every session of the program.</summary>
    void VolProgAgora(string lado, string x, int? vol, bool? m)
    {
        if (!visivel && !sess.Any(s => s.Lado == lado && s.X == x)) Enumerar();   // Mixer closed: session list may be empty
        float? q = vol is { } v ? Math.Clamp(v, 0, 100) / 100f : null;
        foreach (var s in sess.Where(s => s.Lado == lado && s.X == x)) try { Escrever(s, q, m); } catch { }
        Publicar();
        if (m != null) Instantaneo();
    }

    /// <summary>Pin a program to a device (id) or give it back to the default (id null). Running processes switch now.</summary>
    public void Fixar(string lado, string x, string n, string? id) => Fazer(() =>
    {
        var d = id == null ? null : Achar(id);
        Fixos.RemoveAll(f => f.X == x && f.Lado == lado);
        if (d != null) Fixos.Add(new Fixo(x, n, lado, d.Nome));
        // browsers have many processes; Windows refuses the sandboxed ones (E_INVALIDARG) while the audio one accepts: log only if none took it
        int ok = 0, nao = 0; string? erro = null;
        foreach (var pid in PidsDe(x))
        {
            try { PorPrograma.Definir(pid, lado == "mic", d?.Id); ok++; } catch (Exception e) { nao++; erro = e.Message; }
            aplicados.Add(pid);
        }
        if (ok == 0 && nao > 0) Log?.Invoke($"fixar {x}: nenhum dos {nao} processos aceitou ({erro})");
        if (progs.TryGetValue(lado + ":" + x, out var p) && d == null) { p.Visivel = true; p.Ult = Agora; }   // back in the row at once
        AoFixar?.Invoke(Fixos);
        Instantaneo();
    });

    static IEnumerable<uint> PidsDe(string x)
    {
        Process[] ps; try { ps = Process.GetProcessesByName(x); } catch { yield break; }
        foreach (var p in ps) { yield return (uint)p.Id; p.Dispose(); }
    }
}

/// <summary>Per-app default device (Settings > Sound > Volume mixer > app). Undocumented Windows 10 21H2+/11 interface, same as EarTrumpet.</summary>
public static class PorPrograma
{
    const string Token = @"\\?\SWD#MMDEVAPI#", Saida = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}", Entrada = "#{2eef81be-33fa-4800-9670-1cd474972c3f}";
    static IPolicy? fab;

    static IPolicy Fab()
    {
        if (fab != null) return fab;
        var nome = "Windows.Media.Internal.AudioPolicyConfig";
        Marshal.ThrowExceptionForHR(WindowsCreateString(nome, nome.Length, out var h));
        try
        {
            var iid = new Guid("ab3d4648-e242-459f-b02f-541c70306324");
            Marshal.ThrowExceptionForHR(RoGetActivationFactory(h, ref iid, out var p));
            fab = (IPolicy)Marshal.GetObjectForIUnknown(p); Marshal.Release(p);
            return fab;
        }
        finally { WindowsDeleteString(h); }
    }

    /// <summary>id null = back to following the Windows default. All 3 roles: call apps (Discord) play on the communications one (31/10).</summary>
    public static void Definir(uint pid, bool mic, string? id)
    {
        var f = Fab(); IntPtr h = IntPtr.Zero;
        if (id != null) { var s = Token + id + (mic ? Entrada : Saida); Marshal.ThrowExceptionForHR(WindowsCreateString(s, s.Length, out h)); }
        try { foreach (var papel in new[] { 0, 1, 2 }) Marshal.ThrowExceptionForHR(f.SetPersistedDefaultAudioEndpoint(pid, mic ? 1 : 0, papel, h)); }   // eConsole, eMultimedia, eCommunications
        finally { if (h != IntPtr.Zero) WindowsDeleteString(h); }
    }

    /// <summary>Pinned device id of a process ("" = follows default).</summary>
    public static string Ler(uint pid, bool mic)
    {
        Marshal.ThrowExceptionForHR(Fab().GetPersistedDefaultAudioEndpoint(pid, mic ? 1 : 0, 1, out var h));
        if (h == IntPtr.Zero) return "";
        try { var s = Marshal.PtrToStringUni(WindowsGetStringRawBuffer(h, out _)) ?? ""; return s.StartsWith(Token) ? s[Token.Length..].Split('#')[0] : s; }
        finally { WindowsDeleteString(h); }
    }

    [DllImport("combase.dll", CharSet = CharSet.Unicode)] static extern int WindowsCreateString(string s, int n, out IntPtr h);
    [DllImport("combase.dll")] static extern int WindowsDeleteString(IntPtr h);
    [DllImport("combase.dll")] static extern IntPtr WindowsGetStringRawBuffer(IntPtr h, out uint n);
    [DllImport("combase.dll")] static extern int RoGetActivationFactory(IntPtr nome, ref Guid iid, out IntPtr fab);

    [ComImport, Guid("ab3d4648-e242-459f-b02f-541c70306324"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPolicy
    {
        // IInspectable
        void GetIids(); void GetRuntimeClassName(); void GetTrustLevel();
        // 19 slots we do not use
        void a1(); void a2(); void a3(); void a4(); void a5(); void a6(); void a7(); void a8(); void a9(); void a10();
        void a11(); void a12(); void a13(); void a14(); void a15(); void a16(); void a17(); void a18(); void a19();
        [PreserveSig] int SetPersistedDefaultAudioEndpoint(uint pid, int fluxo, int papel, IntPtr id);
        [PreserveSig] int GetPersistedDefaultAudioEndpoint(uint pid, int fluxo, int papel, out IntPtr id);
        [PreserveSig] int ClearAllPersistedApplicationDefaultEndpoints();
    }
}
