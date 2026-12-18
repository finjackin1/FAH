// Main window: WebView2 shows the approved screens (ui\index.html). Bridge:
// JS -> C#: chrome.webview.postMessage({tipo, ...});  C# -> JS: {tipo, dados} (ui\base\ponte.js dispatches).
using System.IO;
using System.Runtime.InteropServices;
using FAH.Audio;
using System.Text.Json;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace FAH;

sealed class Janela : JanelaSemMoldura
{
    readonly Motor motor;
    readonly Mesa mesa = new();
    Barra? barra;
    readonly WebView2 web = new() { Dock = DockStyle.Fill, DefaultBackgroundColor = Color.FromArgb(28, 28, 30) };
    readonly System.Windows.Forms.Timer relogio = new() { Interval = 100 };
    readonly NotifyIcon bandeja = new() { Text = "FAH" };
    bool pronto, sair, micIniciado;
    // screens are laid out for 1280x720 CSS px; any window size = same layout zoomed to fit (no scroll ever)
    const float BaseL = 1280, BaseA = 720;
    static readonly Dictionary<string, Size> Tamanhos = new() { ["max"] = new(1440, 810), ["min"] = new(1080, 608) };   // 16:9
    string tam = "max";
    SizeF css;                                        // last normal-window size in CSS px (kept when moving to a monitor with another scale)
    bool dpiMudando;
    Cfg cfg = new();                                  // Settings screen values (estado key "cfg")
    bool escondido;                                   // started by Windows: invisible (Opacity 0) until the page loaded, then hidden
    bool? iconeLig, iconeModo;                        // what the tray icon shows now (switch only on change)
    Icon? iconeCinza;
    readonly List<string> atalhosFalha = [];
    static readonly string[] IdsAtalho = ["ligar", "mic", "preset", "abrir"];   // RegisterHotKey id = index + 1
    bool micAntes;                                    // mic chain was on when the hotkey turned everything off
    string? resultadoAtt;                             // result of the last update (told once, after the page loaded)
    bool procurando, baixando;
    int tentativasAuto;
    static readonly int[] EsperasAuto = [30, 120, 600];
    string? pastaPronta, versaoPronta;
    object estadoAtt = new { estado = "em-dia", versao = (string?)null, pct = 0, erro = (string?)null };

    protected override bool ShowWithoutActivation => escondido;

    public Janela(Motor m, bool oculto = false)
    {
        motor = m;
        cfg = Cfg.De(m.Estado.TryGetValue("cfg", out var c0) ? c0 : null);
        vigia.AoMudar = a => MandarUI("programas", new { abertos = a });
        if (m.Estado.TryGetValue("eq2", out var e2)) EqExtras(e2);
        dormir.Tick += (_, _) => Dormir();
        if (oculto && cfg.Minimizado) { escondido = true; Opacity = 0; }
        if (cfg.Inicio) Configuracoes.AplicarInicio(true);       // also rewrites the path if the folder moved
        resultadoAtt = Atualizador.ResultadoDaUltima();
        Text = "FAH";
        if (m.Estado.TryGetValue("tam", out var t) && t.ValueKind == JsonValueKind.String && Tamanhos.ContainsKey(t.GetString()!)) tam = t.GetString()!;
        FormBorderStyle = FormBorderStyle.None;       // own title bar (ui/base/barra.js); resize borders: JanelaSemMoldura
        // 25/11: the VISIBLE area gets the chosen size (the invisible resize borders go around it), centered on the work area
        // of the monitor under the mouse (what CenterScreen did)
        var s0 = Px(Tamanhos[tam]); var a0 = Screen.FromPoint(Cursor.Position).WorkingArea;
        StartPosition = FormStartPosition.Manual;
        PorVisivel(new Rectangle(Math.Max(a0.X, a0.X + (a0.Width - s0.Width) / 2), Math.Max(a0.Y, a0.Y + (a0.Height - s0.Height) / 2), s0.Width, s0.Height));
        AtualizarMinimo();
        BackColor = Color.FromArgb(28, 28, 30);
        var ico = Path.Combine(Base.Ui, "fah.ico");
        Icon = File.Exists(ico) ? new Icon(ico) : SystemIcons.Application;
        Controls.Add(web);
        AtualizarBandeja();
        bandeja.ContextMenuStrip = new ContextMenuStrip();
        bandeja.ContextMenuStrip.Items.Add("Abrir FAH", null, (_, _) => Mostrar());
        bandeja.ContextMenuStrip.Items.Add("Sair", null, (_, _) => Sair());
        bandeja.MouseClick += (_, e) => { if (e.Button == MouseButtons.Left) Mostrar(); };
        bandeja.Visible = true;
        Resize += (_, _) => { AjustarVisibilidade(); Lembrar(); Zoom(); if (pronto) Mandar("janela", new { max = WindowState == FormWindowState.Maximized, tam }); };
        // other monitor with another scale: Windows' suggested size and the old-scale MinimumSize fought and left the window/zoom wrong
        // until "hold maximize". Now: new-scale minimum, then the same CSS size again, zoom refit
        DpiChanged += (_, _) => { dpiMudando = true; AtualizarMinimo(); BeginInvoke(AjustarDpi); };
        Lembrar();
        motor.AoEnviar = (t, d) => { if (pronto && IsHandleCreated && !(oculta && t is "micvoz" or "micauto")) BeginInvoke(() => Mandar(t, d)); };
        mesa.Log = Base.Log; mesa.SaidaFah = () => motor.SaidaAtual; mesa.MicFah = () => motor.MicAtual; mesa.CaboMicFah = () => motor.CaboMicAtual; /* 01/11 user: 7.1 path untouched, Line 1 no longer follows the fader: mesa.CaboSomPar = () => motor.CaboSomEntrada; */ /* 01/11: mic fader moves only the device (outside writer answers when Line 2 leaves 87.5): mesa.CaboMicPar = () => motor.CaboMicEntrada; */ mesa.Icone = IconePng;
        mesa.AoMudar = d => { if (pronto && IsHandleCreated) BeginInvoke(() => Mandar("mixer", d)); };
        mesa.AoNivel = d => { if (pronto && IsHandleCreated) BeginInvoke(() => Mandar("mixniv", d)); };
        mesa.Aviso = t => MandarUI("aviso", new { tipo = "erro", texto = t });
        mesa.AoFixar = l => motor.Receber("mixfixos", JsonSerializer.SerializeToElement(l));
        if (m.Estado.TryGetValue("mixfixos", out var fx)) try { mesa.Fixos = fx.Deserialize<List<Fixo>>() ?? []; } catch { }
        // 02/11 copies with their own volume: Mesa holds the original's session at the floor, the copy undoes it (MotorCopiaVol)
        mesa.Independente = motor.Independente; mesa.HaCopias = motor.HaCopiasProprias;
        motor.Sessao = x => mesa.Sessao.TryGetValue(x, out var s) ? s : null; motor.AoMudarCopias = mesa.Acordar;
        mesa.Vigiar();
        barra = new Barra(mesa);                      // wheel over a taskbar icon = that program's volume (Mixer programs only)
        relogio.Tick += (_, _) => { AtualizarBandeja(); if (pronto && !oculta && (motor.Ligado || motor.MicLigado)) Mandar("niveis", motor.Niveis()); };
        relogioEsp.Tick += (_, _) => MandarEspectro();
        Load += async (_, _) => await Iniciar();
        // daily backup ~60 s after start, update check ~20 s after start (both off the UI thread / async)
        Task.Run(async () =>
        {
            await Task.Delay(60000);
            while (true)                              // left in the tray for days: next day's backup too (Diario skips if today's exists)
            {
                var c = cfg;
                if (c.BackupDiario) { Configuracoes.Diario(c.BackupQtd); MandarUI("cfginfo", InfoCfg()); }
                await Task.Delay(TimeSpan.FromHours(1));
            }
        });
        Task.Delay(3000).ContinueWith(_ =>
        {
            try { BeginInvoke(() => { if (cfg.AutoAtualizar && Atualizador.EhExeDeVerdade()) _ = Procurar(true); }); } catch { }
        });
    }

    // ---- tray icon follows the sound engine (gray = off)
    void AtualizarBandeja()
    {
        bool lig = motor.Ligado, modo = cfg.IconeEstado;
        if (iconeLig == lig && iconeModo == modo) return;
        iconeLig = lig; iconeModo = modo;
        bandeja.Icon = modo && !lig ? iconeCinza ??= Cinza(Icon ?? SystemIcons.Application) : Icon;
        bandeja.Text = modo ? (lig ? "FAH — som ligado" : "FAH — som desligado") : "FAH";
    }

    static Icon Cinza(Icon ic)
    {
        try
        {
            int t = Math.Max(32, SystemInformation.SmallIconSize.Width);
            using var orig = new Icon(ic, t, t); using var src = orig.ToBitmap();
            using var cinza = new Bitmap(src.Width, src.Height, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
            for (int y = 0; y < src.Height; y++)
                for (int x = 0; x < src.Width; x++)
                {
                    var p = src.GetPixel(x, y); int g = (int)(p.R * .299 + p.G * .587 + p.B * .114);
                    cinza.SetPixel(x, y, Color.FromArgb(p.A, g, g, g));
                }
            return Icon.FromHandle(cinza.GetHicon());       // one icon for the whole run: the handle is never freed
        }
        catch (Exception e) { Base.Log("ícone cinza: " + e.Message); return ic; }
    }

    // ---- global hotkeys
    [DllImport("user32.dll", SetLastError = true)] static extern bool RegisterHotKey(IntPtr h, int id, uint mods, uint vk);
    [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr h, int id);

    void SoltarAtalhos() { for (int i = 1; i <= IdsAtalho.Length; i++) UnregisterHotKey(Handle, i); }

    void RegistrarAtalhos()
    {
        if (!IsHandleCreated) return;
        SoltarAtalhos(); atalhosFalha.Clear();
        for (int i = 0; i < IdsAtalho.Length; i++)
        {
            string id = IdsAtalho[i], s = cfg.Atalhos.GetValueOrDefault(id, "");
            if (s == "") continue;
            var a = Configuracoes.Analisar(s);
            if (a == null) { atalhosFalha.Add(id); Base.Log($"atalho {id} ({s}): teclas inválidas"); continue; }
            if (!RegisterHotKey(Handle, i + 1, a.Value.Mods | 0x4000, a.Value.Vk))   // 0x4000 = MOD_NOREPEAT
            {
                int err = Marshal.GetLastWin32Error();     // 1409 = ERROR_HOTKEY_ALREADY_REGISTERED (another program owns the keys)
                atalhosFalha.Add(id); Base.Log($"atalho {id} ({s}): não registrou, erro {err}");
            }
            else Base.Log($"atalho {id} ({s}): registrado");
        }
        ArmarSegurar();
        AvisarAtalhos();
    }

    // ---- "Segurar para mudo": RegisterHotKey has no key-up, so the held key is polled with GetAsyncKeyState every 10 ms
    // (global key state, the key still reaches the focused program). Runs only while a key is set.
    [DllImport("user32.dll")] static extern short GetAsyncKeyState(int vk);
    System.Threading.Timer? seguraTimer;
    (uint Mods, uint Vk)? seguraTecla;
    bool seguraBaixo;

    void ArmarSegurar()
    {
        string s = cfg.Atalhos.GetValueOrDefault("segurar", "");
        var k = s == "" ? null : Configuracoes.Analisar(s, true);
        if (s != "" && k == null) Base.Log($"atalho segurar ({s}): teclas inválidas");
        if (k == seguraTecla) return;
        seguraTecla = k;
        seguraTimer?.Dispose(); seguraTimer = null;
        if (seguraBaixo) { seguraBaixo = false; motor.Momentaneo("micsegura", JsonSerializer.SerializeToElement(false)); }
        if (k == null) return;
        Base.Log($"atalho segurar ({s}): armado");
        seguraTimer = new System.Threading.Timer(_ => VerSegurar(), null, 0, 10);
    }

    void VerSegurar()
    {
        if (seguraTecla is not { } k) return;
        static bool D(int vk) => GetAsyncKeyState(vk) < 0;
        bool baixo = D((int)k.Vk)
            && ((k.Mods & 2) == 0 || D(0x11)) && ((k.Mods & 1) == 0 || D(0x12)) && ((k.Mods & 4) == 0 || D(0x10))
            && ((k.Mods & 8) == 0 || D(0x5B) || D(0x5C));
        if (baixo == seguraBaixo) return;
        seguraBaixo = baixo;
        motor.Momentaneo("micsegura", JsonSerializer.SerializeToElement(baixo));
        MandarUI("micsegura", baixo);
    }

    /// <summary>Hotkeys another program owns: one notice on the screen (Settings shows "Em uso" next to each).</summary>
    void AvisarAtalhos()
    {
        if (!pronto || atalhosFalha.Count == 0) return;
        var nomes = atalhosFalha.Select(id => cfg.Atalhos.GetValueOrDefault(id, ""));
        MandarUI("aviso", new { texto = "Atalho em uso por outro programa: " + string.Join(", ", nomes) + ". Escolha outras teclas em Configurações." });
    }

    protected override void OnHandleCreated(EventArgs e) { base.OnHandleCreated(e); RegistrarAtalhos(); RegistrarAtalhosPreset(); }
    protected override void OnHandleDestroyed(EventArgs e) { SoltarAtalhos(); SoltarAtalhosPreset(); base.OnHandleDestroyed(e); }

    // ---- 04/12 preset hotkeys and program rules of the Som EQ preset manager (eq-presets.js), read from the eq2 state the page saves.
    // Peace: "attach a hotkey to your configuration to activate it quickly within other software (a game for example)".
    const int IdPreset = 100, MaxPreset = 64;               // RegisterHotKey ids 100.. (the Settings ones are 1..4)
    List<(string Nome, string Tecla)> atalhosPre = [];
    string assinaturaPre = "";
    int registradosPre;
    readonly List<string> atalhosPreFalha = [];
    readonly VigiaProgramas vigia = new();

    void EqExtras(JsonElement eq)
    {
        if (eq.ValueKind != JsonValueKind.Object) return;
        var at = new List<(string, string)>();
        if (eq.TryGetProperty("teclas", out var a) && a.ValueKind == JsonValueKind.Object)
            foreach (var p in a.EnumerateObject())
                if (p.Value.ValueKind == JsonValueKind.String && p.Value.GetString() is { Length: > 0 } s) at.Add((p.Name, s));
        string sig = string.Join("\n", at.Select(x => x.Item1 + "\t" + x.Item2));
        if (sig != assinaturaPre) { assinaturaPre = sig; atalhosPre = at; RegistrarAtalhosPreset(); }
        var r = new List<string>();
        if (eq.TryGetProperty("programas", out var pr) && pr.ValueKind == JsonValueKind.Object) foreach (var p in pr.EnumerateObject()) r.Add(p.Name);
        vigia.Regras(r);
    }

    void SoltarAtalhosPreset() { for (int i = 0; i < registradosPre; i++) UnregisterHotKey(Handle, IdPreset + i); registradosPre = 0; }

    void RegistrarAtalhosPreset()
    {
        if (!IsHandleCreated) return;
        SoltarAtalhosPreset(); atalhosPreFalha.Clear();
        registradosPre = Math.Min(atalhosPre.Count, MaxPreset);
        for (int i = 0; i < registradosPre; i++)
        {
            var (nome, s) = atalhosPre[i]; var k = Configuracoes.Analisar(s);
            if (k == null || !RegisterHotKey(Handle, IdPreset + i, k.Value.Mods | 0x4000, k.Value.Vk))   // 0x4000 = MOD_NOREPEAT
            {
                atalhosPreFalha.Add(nome); Base.Log($"atalho do preset {nome} ({s}): não registrou");
            }
        }
        if (pronto) Mandar("eqatalhos", new { falha = atalhosPreFalha.ToArray() });
    }

    // programs with a window now, for "Adicionar programa": rule key (process name), name people know (file description), exe, icon
    void ListarProgramas() => Task.Run(() =>
    {
        var l = new Dictionary<string, object>(StringComparer.OrdinalIgnoreCase); int eu = Environment.ProcessId;
        foreach (var p in System.Diagnostics.Process.GetProcesses())
            using (p)
                try
                {
                    if (p.Id == eu || p.MainWindowHandle == IntPtr.Zero || string.IsNullOrEmpty(p.MainWindowTitle) || l.ContainsKey(p.ProcessName)) continue;
                    string? arq = null; try { arq = p.MainModule?.FileName; } catch { }   // elevated / protected: no path, no icon
                    l[p.ProcessName] = Programa(p.ProcessName, arq);
                }
                catch { }
        MandarUI("listaprogramas", new { itens = l.Values.ToArray() });
    });

    static object Programa(string proc, string? arq)
    {
        string nome = proc;
        try
        {
            if (arq != null)
            {
                var v = System.Diagnostics.FileVersionInfo.GetVersionInfo(arq);
                nome = !string.IsNullOrWhiteSpace(v.FileDescription) ? v.FileDescription.Trim() : !string.IsNullOrWhiteSpace(v.ProductName) ? v.ProductName.Trim() : proc;
            }
        }
        catch { }
        string? ico = null; try { if (arq != null) ico = IconePng(arq); } catch { }
        return new { x = proc.ToLowerInvariant(), nome, arq, ico };
    }

    void ProcurarPrograma()
    {
        using var dlg = new OpenFileDialog { Title = "Escolher programa", Filter = "Programas (*.exe)|*.exe", InitialDirectory = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles) };
        if (dlg.ShowDialog(this) != DialogResult.OK) return;
        string arq = dlg.FileName;
        Task.Run(() => MandarUI("programaescolhido", Programa(Path.GetFileNameWithoutExtension(arq), arq)));
    }

    void Icones(JsonElement arqs)
    {
        var l = arqs.ValueKind == JsonValueKind.Array ? arqs.EnumerateArray().Where(x => x.ValueKind == JsonValueKind.String).Select(x => x.GetString()!).Distinct().Take(64).ToList() : [];
        Task.Run(() =>
        {
            var r = new Dictionary<string, string>();
            foreach (var a in l) try { if (File.Exists(a) && IconePng(a) is { } png) r[a] = png; } catch { }
            MandarUI("icones", r);
        });
    }

    // preset export: the page has no file access, so the save window is here
    void SalvarArquivo(string nome, string texto)
    {
        nome = string.Concat(nome.Split(Path.GetInvalidFileNameChars())).Trim();
        using var dlg = new SaveFileDialog
        {
            Title = "Exportar presets", Filter = "Presets do FAH (*.fahpreset)|*.fahpreset", DefaultExt = "fahpreset", AddExtension = true,
            InitialDirectory = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), FileName = nome == "" ? "Presets do FAH" : nome,
        };
        if (dlg.ShowDialog(this) != DialogResult.OK) return;
        try { File.WriteAllText(dlg.FileName, texto, new System.Text.UTF8Encoding(false)); Mandar("arquivosalvo", new { ok = true, nome = Path.GetFileName(dlg.FileName) }); }
        catch (Exception e) { Base.Log("exportar presets: " + e.Message); Mandar("arquivosalvo", new { ok = false }); }
    }

    void Atalho(int id)
    {
        if (id >= IdPreset && id < IdPreset + registradosPre) { if (pronto) Mandar("atalho", new { acao = "usar", nome = atalhosPre[id - IdPreset].Nome }); return; }
        switch (id >= 1 && id <= IdsAtalho.Length ? IdsAtalho[id - 1] : "")
        {
            case "ligar": AtalhoLigar(); break;
            case "mic": AtalhoMic(); break;
            case "preset": if (pronto) Mandar("atalho", new { acao = "preset" }); break;
            case "abrir": Mostrar(); break;
        }
    }

    /// <summary>Everything off (sound + mic chain, remembering which was on) or back on.</summary>
    void AtalhoLigar()
    {
        bool s = motor.Ligado, mc = motor.MicLigado;
        if (s || mc)
        {
            micAntes = mc;
            Task.Run(() => { try { if (s) motor.Desligar(); if (mc) motor.DesligarMic(); } catch (Exception e) { Base.Log("atalho ligar: " + e.Message); } });
        }
        else
        {
            bool volta = micAntes;
            Task.Run(() => { try { motor.Ligar(); if (volta) motor.LigarMic(); } catch (Exception e) { Base.Log("atalho ligar: " + e.Message); } });
        }
    }

    /// <summary>Mute inside FAH's mic chain (key "micmudo"): the voice going into the cable is silenced; no Windows device is touched.</summary>
    void AtalhoMic()
    {
        bool mudo = !(motor.Estado.TryGetValue("micmudo", out var v) && v.ValueKind == JsonValueKind.True);
        motor.Receber("micmudo", JsonSerializer.SerializeToElement(mudo));
        MandarUI("micmudo", mudo);
        MandarUI("aviso", new { texto = mudo ? "Microfone no mudo" : "Microfone ligado de novo" });
    }

    // ---- Settings (cfg) and info for the screen
    void AplicarCfg(JsonElement valor)
    {
        cfg = Cfg.De(valor);
        Configuracoes.AplicarInicio(cfg.Inicio);
        Configuracoes.AplicarInicioRapido(cfg.Inicio && cfg.InicioRapido);
        RegistrarAtalhos();
        AtualizarBandeja();
        if (pronto) EnviarInfo();
    }

    object InfoCfg() => new
    {
        versao = Atualizador.VersaoTexto, inicio = Configuracoes.InicioAtivo(), atalhosFalha = atalhosFalha.ToArray(),
        podeAtualizar = Atualizador.EhExeDeVerdade(), ultimoBackup = Configuracoes.UltimoBackup(),
    };

    void EnviarInfo() => Mandar("cfginfo", InfoCfg());

    /// <summary>Message to the page from any thread.</summary>
    void MandarUI(string tipo, object dados)
    {
        try { if (IsHandleCreated && !IsDisposed) BeginInvoke(() => Mandar(tipo, dados)); } catch { }
    }

    // ---- backup
    void Backup(string acao)
    {
        if (acao == "exportar")
        {
            using var dlg = new SaveFileDialog
            {
                Title = "Salvar backup do FAH", Filter = "Backup do FAH (*.zip)|*.zip", DefaultExt = "zip", AddExtension = true,
                InitialDirectory = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), FileName = $"FAH-backup-{DateTime.Now:yyyy-MM-dd}.zip",
            };
            if (dlg.ShowDialog(this) != DialogResult.OK) return;
            var destino = dlg.FileName;
            Task.Run(() =>
            {
                try { Configuracoes.Exportar(destino); MandarUI("aviso", new { texto = "Backup salvo." }); }
                catch (Exception e) { Base.Log("backup exportar: " + e.Message); MandarUI("aviso", new { tipo = "erro", texto = "Não consegui salvar o backup." }); }
            });
        }
        else if (acao == "importar")
        {
            using var dlg = new OpenFileDialog
            {
                Title = "Escolher backup do FAH", Filter = "Backup do FAH (*.zip)|*.zip",
                InitialDirectory = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
            };
            if (dlg.ShowDialog(this) != DialogResult.OK) return;
            if (!Configuracoes.EhBackup(dlg.FileName)) { Mandar("aviso", new { tipo = "erro", texto = "Esse arquivo não é um backup do FAH." }); return; }
            try
            {
                Configuracoes.PrepararImportacao(dlg.FileName);
                System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(Environment.ProcessPath!, $"--esperar {Environment.ProcessId}") { UseShellExecute = false });
                Base.Log("backup importar: reiniciando");
                Sair();
            }
            catch (Exception e)
            {
                Base.Log("backup importar: " + e.Message); Configuracoes.CancelarImportacao();
                Mandar("aviso", new { tipo = "erro", texto = "Não consegui usar esse backup." });
            }
        }
    }

    // ---- updater
    void Att(string estado, string? versao = null, int pct = 0, string? erro = null)
    {
        estadoAtt = new { estado, versao, pct, erro };
        Mandar("atualizacao", estadoAtt);
    }

    async Task Procurar(bool auto)
    {
        if (procurando) { Mandar("atualizacao", estadoAtt); return; }
        if (pastaPronta != null && Directory.Exists(pastaPronta)) { Att("pronta", versaoPronta); return; }
        procurando = true;
        try
        {
            Att("procurando");
            var (info, erro) = await Task.Run(Atualizador.UltimaAsync);
            if (info == null)
            {
                Att("erro", null, 0, erro);
                if (auto && tentativasAuto < EsperasAuto.Length)   // started with Windows: network often not up yet at +3 s (clean-PC test 06/11)
                {
                    int s = EsperasAuto[tentativasAuto++];
                    Base.Log($"atualizar: tento de novo em {s} s");
                    _ = Task.Delay(s * 1000).ContinueWith(_ => { try { BeginInvoke(() => { if (cfg.AutoAtualizar) _ = Procurar(true); }); } catch { } });
                }
                return;
            }
            if (!Atualizador.EhMaisNova(info.Version)) { Att("em-dia", info.Version); return; }
            if (info.ZipUrl == null) { Att("erro", info.Version, 0, "a versão " + info.Version + " não tem o arquivo para Windows"); return; }
            int ult = -1; baixando = true; Att("baixando", info.Version);
            var (pasta, e2) = await Task.Run(() => Atualizador.BaixarAsync(info, (b, t) =>
            {
                if (t <= 0) return;
                int p = (int)Math.Clamp(b * 100 / t, 0, 100);
                if (p == ult) return;
                ult = p;
                try { BeginInvoke(() => { if (baixando) Att("baixando", info.Version, p); }); } catch { }
            }));
            baixando = false;
            if (pasta == null) { Att("erro", info.Version, 0, e2); return; }
            pastaPronta = pasta; versaoPronta = info.Version;
            Att("pronta", info.Version);
            if (auto)                                     // 05/11 user: at start, update installs on its own (FAH reopens, sound back in a few s)
            {
                string arqTag = Path.Combine(Base.Config, "att-tentada.txt");
                string? tentada = null; try { tentada = File.ReadAllText(arqTag).Trim(); } catch { }
                bool parado = !motor.Ligado && !motor.MicLigado && !motor.InstalandoCabo;   // never cut a VB-CABLE install
                if (!parado || tentada == info.Version)   // sound running, or this version was already tried on its own: user installs by the button
                {
                    Mandar("aviso", new { texto = $"A versão {info.Version} do FAH está pronta. Toque em Instalar quando quiser." });
                    return;
                }
                Mandar("aviso", new { texto = $"Instalando a versão {info.Version} do FAH. Ele reabre sozinho em alguns segundos." });
                await Task.Delay(2500);
                if (motor.Ligado || motor.MicLigado || motor.InstalandoCabo)       // sound came on (or cable install began) during the wait
                {
                    Mandar("aviso", new { texto = $"A versão {info.Version} do FAH está pronta. Toque em Instalar quando quiser." });
                    return;
                }
                try { File.WriteAllText(arqTag, info.Version); } catch { }
                Instalar();
            }
        }
        catch (Exception e) { baixando = false; Base.Log("atualizar: " + e.Message); Att("erro", null, 0, "não consegui procurar atualização"); }
        finally { procurando = false; }
    }

    void Instalar()
    {
        if (!Atualizador.EhExeDeVerdade()) { Att("erro", versaoPronta, 0, "só funciona no FAH instalado"); return; }
        if (pastaPronta == null || !Directory.Exists(pastaPronta)) { Att("erro", null, 0, "não tem atualização pronta"); return; }
        var (ok, erro) = Atualizador.Trocar(pastaPronta);
        if (!ok) { Att("erro", versaoPronta, 0, erro); return; }
        Sair();                                           // normal exit: Windows default sound goes back
    }

    // startup timing in the log: ms since the process started (where the window "takes long to draw": engine, WebView2 cold start or the page)
    static void Tempo(string quando) => Base.Log($"tempo: {quando} +{(DateTime.Now - System.Diagnostics.Process.GetCurrentProcess().StartTime).TotalMilliseconds:0} ms");

    async Task Iniciar()
    {
        try
        {
            Tempo("janela carregou");
            var env = await CoreWebView2Environment.CreateAsync(null, Base.Pasta("webview"));
            Tempo("webview: ambiente criado");
            await web.EnsureCoreWebView2Async(env);
            Tempo("webview: pronto para navegar");
        }
        catch (Exception e)
        {
            Base.Log("webview: " + e);
            bool faltando = e is WebView2RuntimeNotFoundException || e.InnerException is WebView2RuntimeNotFoundException;
            if (faltando)
            {
                var r = MessageBox.Show("O FAH precisa do \"Microsoft Edge WebView2 Runtime\" para mostrar a tela, e ele não está neste PC.\n\nQuer abrir a página da Microsoft para baixar? Depois de instalar, abra o FAH de novo.",
                    "FAH", MessageBoxButtons.YesNo, MessageBoxIcon.Warning);
                if (r == DialogResult.Yes)
                    try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("https://go.microsoft.com/fwlink/p/?LinkId=2124703") { UseShellExecute = true }); }
                    catch (Exception x) { Base.Log("webview: abrir página: " + x.Message); }
            }
            else MessageBox.Show("O FAH não conseguiu montar a tela. O motivo ficou gravado no arquivo fah.log, na pasta usuario\\relatorios.", "FAH", MessageBoxButtons.OK, MessageBoxIcon.Error);
            sair = true; Close();                     // normal exit path: Motor.Dispose gives the Windows default back
            return;
        }
        var cw = web.CoreWebView2; nucleoWeb = cw;
        cw.Settings.AreDefaultContextMenusEnabled = false;
        cw.Settings.IsStatusBarEnabled = false;
        cw.Settings.IsZoomControlEnabled = false;     // Ctrl+wheel would break the fit
        cw.Settings.AreDevToolsEnabled = Environment.GetEnvironmentVariable("FAH_DEVTOOLS") == "1";
        // 14/12: "fah.local" made the first page wait ~2.3 s (WebView2 tries to resolve a .local name and times out: WebView2Feedback #2381); *.localhost is loopback by definition (RFC 6761), no lookup
        cw.SetVirtualHostNameToFolderMapping("fah.localhost", Base.Ui, CoreWebView2HostResourceAccessKind.Allow);
        // saved state goes in before any screen script runs (modules read App.estado when they register)
        await cw.AddScriptToExecuteOnDocumentCreatedAsync("window.FAH_SALVO=" + JsonSerializer.Serialize(motor.Estado) + ";window.FAH_DEV=" + (Base.Dev ? "true" : "false") + ";window.FAH_ZERO=" + (Base.Zero ? "true" : "false") + ";window.FAH_DISP=" + JsonSerializer.Serialize(Dispositivos()) + ";");
        cw.WebMessageReceived += (_, e) => Recebeu(e.WebMessageAsJson);
        cw.ContentLoading += (_, _) => Tempo("página: começou a chegar");
        cw.DOMContentLoaded += (_, _) => Tempo("página: montada (DOM)");
        cw.NavigationCompleted += (_, _) => { Tempo("página: carregada"); pronto = true; Zoom(); Mandar("janela", new { max = WindowState == FormWindowState.Maximized, tam }); motor.Status(); motor.CaboStatus(); motor.PaginaPronta(); relogio.Start(); if (!micIniciado) { micIniciado = true; Task.Run(motor.MicInicio); } else motor.StatusMic();
            EnviarInfo();
            Mandar("programas", new { abertos = vigia.Abertos }); Mandar("eqatalhos", new { falha = atalhosPreFalha.ToArray() }); AvisarAtalhos();
            if (escondido) { escondido = false; Hide(); Opacity = 1; }       // started by Windows: the page is up, now go to the tray
            AjustarVisibilidade();                                          // hidden from the start (no VisibleChanged ever fires) = suspend now
            if (resultadoAtt != null)
            {
                Mandar("aviso", resultadoAtt == "" ? (object)new { texto = $"FAH atualizado para a versão {Atualizador.VersaoTexto}." } : new { tipo = "erro", texto = "A atualização não deu certo: " + resultadoAtt + "." });
                resultadoAtt = null;
            }
        };
        cw.Navigate("https://fah.localhost/index.html");
    }

    void Mandar(string tipo, object dados)
    {
        if (suspenso)
        {
            if (!Acordam.Contains(tipo) || nucleoWeb == null) { Reter(tipo, dados); return; }
            retido.Remove(tipo);                       // goes now: an older copy must not land again when the window shows
            try { nucleoWeb.Resume(); } catch (Exception e) { Base.Log("webview: não acordou: " + e.Message); }
            dormir.Stop(); dormir.Start();
        }
        try { web.CoreWebView2?.PostWebMessageAsJson(JsonSerializer.Serialize(new { tipo, dados })); }
        catch (Exception e) { Base.Log("ponte: " + e.Message); }
    }

    // 02/12 idle CPU: the page cost ~1.5 % of this PC hidden in the tray (two WebView2 processes, 10 level messages/s, animations). Hidden or
    // minimised = page hidden + TrySuspend (WebView2 docs: IsVisible false first; it resumes by itself when visible again) and nothing is posted;
    // what the page missed (last state of each kind, notices in order) goes in one go when the window is back. Level meters are not kept.
    bool suspenso;
    Microsoft.Web.WebView2.Core.CoreWebView2? nucleoWeb;
    volatile bool oculta;
    readonly Dictionary<string, object> retido = [];
    readonly List<(string, object)> avisos = [];

    bool EstaOculta => !Visible || WindowState == FormWindowState.Minimized;

    // 04/12 hidden in the tray some messages need the page to act now, not when the window shows: a preset hotkey, a program with a
    // preset opening or closing, the output switching (a preset locked to it). Wake it, post, give it time to send the new sound
    // (ponte.js sends at once while hidden), then suspend again: the pattern TrySuspendAsync's docs give ("call Resume() and then
    // TrySuspendAsync() periodically for an invisible WebView so that the invisible WebView can sync up with latest data").
    static readonly HashSet<string> Acordam = ["atalho", "programas", "motor"];
    readonly System.Windows.Forms.Timer dormir = new() { Interval = 3000 };

    void Dormir()
    {
        dormir.Stop();
        if (!suspenso || !oculta || nucleoWeb == null) return;
        try { _ = nucleoWeb.TrySuspendAsync().ContinueWith(t => { if (t.IsFaulted) Base.Log("webview: não voltou a suspender: " + t.Exception?.GetBaseException().Message); }); }
        catch (Exception e) { Base.Log("webview: não voltou a suspender: " + e.Message); }
    }

    void Reter(string tipo, object dados)
    {
        if (tipo is "niveis" or "micvoz" or "micauto" or "mixniv" or "espectro") return;
        if (tipo == "aviso") { if (avisos.Count < 20) avisos.Add((tipo, dados)); return; }
        retido[tipo] = dados;
    }

    Microsoft.Web.WebView2.Core.CoreWebView2Controller? ctrl;
    void Controlador(bool visivel)
    {
        ctrl ??= typeof(WebView2).GetFields(System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance)
            .FirstOrDefault(f => f.FieldType == typeof(Microsoft.Web.WebView2.Core.CoreWebView2Controller))?.GetValue(web) as Microsoft.Web.WebView2.Core.CoreWebView2Controller;
        if (ctrl != null) ctrl.IsVisible = visivel; else Base.Log("webview: controlador não achado");
    }

    void AjustarVisibilidade()
    {
        oculta = EstaOculta;
        if (oculta) motor.SoltarAB();                 // a hidden window can not be holding the A/B button
        relogio.Interval = oculta ? 1000 : 100;
        PorEspectro();
        if (!pronto || nucleoWeb == null) return;
        try
        {
            if (oculta && !suspenso)
            {
                suspenso = true;
                Controlador(false);                        // controller.IsVisible = false first: TrySuspend needs it (the WinForms control does not do it for a hidden form)
                _ = nucleoWeb.TrySuspendAsync().ContinueWith(t => { if (t.IsFaulted) Base.Log("webview: não suspendeu: " + t.Exception?.GetBaseException().ToString().Replace((char)10, (char)32) + $" [disp={web.IsDisposed} handle={web.IsHandleCreated} vis={web.Visible}]"); else if (!t.Result) Base.Log("webview: o Windows não deixou suspender"); });
            }
            else if (!oculta && suspenso)
            {
                suspenso = false; dormir.Stop();
                Controlador(true);
                try { nucleoWeb.Resume(); } catch { }
                foreach (var (t, d) in retido.ToList()) Mandar(t, d);
                retido.Clear();
                foreach (var (t, d) in avisos.ToList()) Mandar(t, d);
                avisos.Clear();
                Mandar("janela", new { max = WindowState == FormWindowState.Maximized, tam });
            }
        }
        catch (Exception e) { Base.Log("webview: visibilidade: " + e.Message); }
    }

    protected override void OnVisibleChanged(EventArgs e) { base.OnVisibleChanged(e); AjustarVisibilidade(); }

    // 02/12 Início bars: spectrum before/after the equalizer, only for the view on screen and only while the window shows.
    // "som" / "mic" = around the equalizer (Início Som tab, Equalizador screens); "micetapas" = Início Microfone tab (06/12): voice leaving,
    // dB taken by Cancelar ruído, dB added by Reforçar voz {f, n, r}
    readonly System.Windows.Forms.Timer relogioEsp = new() { Interval = 30 };
    readonly int[] espAntes = new int[Espectro.Bandas], espDepois = new int[Espectro.Bandas];
    string espLado = "";
    Espectro? esp;

    void PorEspectro()
    {
        esp = EstaOculta || espLado == "" ? null : new Espectro { Auto = espLado == "som", Etapas = espLado == "micetapas" };   // EstaOculta: also right for a start in the tray
        motor.Som.Medidor = espLado == "som" ? esp : null;
        motor.Mic.Medidor = espLado is "mic" or "micetapas" ? esp : null;
        relogioEsp.Enabled = esp != null;
    }

    void MandarEspectro()
    {
        if (!pronto || oculta || esp == null) return;
        if (esp.Etapas) { if (esp.LerEtapas(espAntes, espDepois)) Mandar("espectro", new { f = espAntes, n = espDepois }); }
        else if (esp.Ler(espAntes, espDepois)) Mandar("espectro", new { a = espAntes, d = espDepois });
    }

    void Recebeu(string json)
    {
        try
        {
            var r = JsonDocument.Parse(json).RootElement;
            switch (r.GetProperty("tipo").GetString())
            {
                case "estado": { string chave = r.GetProperty("chave").GetString()!; var valor = r.GetProperty("valor"); motor.Receber(chave, valor); if (chave == "cfg") AplicarCfg(valor); else if (chave == "eq2") EqExtras(valor); break; }
                case "programas?": ListarProgramas(); break;
                case "programa-procurar": ProcurarPrograma(); break;
                case "icones?": Icones(r.TryGetProperty("arqs", out var ia) ? ia : default); break;
                case "salvararquivo": SalvarArquivo(Txt(r, "nome"), Txt(r, "texto")); break;
                case "backup": Backup(Txt(r, "acao")); break;
                case "atualizar": { string ac = Txt(r, "acao"); if (ac == "procurar") _ = Procurar(false); else if (ac == "instalar") Instalar(); break; }
                case "ligar": Task.Run(motor.Ligar); break;
                case "cabo71": { bool on = r.GetProperty("on").GetBoolean(); Task.Run(() => motor.Cabo71(on)); break; }
                case "cabo71?": Task.Run(() => motor.Cabo71Status()); break;
                case "desligar": Task.Run(motor.Desligar); break;
                case "micligar": Task.Run(motor.LigarMic); break;
                case "micdesligar": Task.Run(motor.DesligarMic); break;
                case "micouvirsai": { bool on = r.GetProperty("on").GetBoolean(); Task.Run(() => motor.OuvirSaida(on)); break; }
                case "micouvir": { bool on = r.GetProperty("on").GetBoolean(); Task.Run(() => motor.Ouvir(on)); break; }
                case "micteste": motor.GravarTeste(); break;
                case "mictocar": { string l = Txt(r, "lado"); motor.TocarTeste(l == "" ? null : l); break; }
                case "micouvirvol": { double v = r.TryGetProperty("v", out var x) && x.ValueKind == JsonValueKind.Number ? x.GetDouble() : 1; motor.OuvirVolume(v); break; }
                case "mic?": motor.StatusMic(); break;
                case "chamadaslimpas?": motor.StatusChamadasLimpas(); break;
                case "minhavoz": motor.Momentaneo(r.GetProperty("tipo").GetString()!, r.Clone()); break;   // Microfone module command (enroll voice)
                case "clonar": { string x = Txt(r, "x"), ap = Txt(r, "ap"); bool on = r.GetProperty("on").GetBoolean(); Task.Run(() => motor.Clonar(x, ap, on)); break; }
                case "clones?": motor.StatusClones(); motor.StatusCopiaVol(); motor.StatusBypass(); break;
                case "bypass": { string lado = Txt(r, "lado"), id = Txt(r, "id"); bool on = r.GetProperty("on").GetBoolean(); Task.Run(() => motor.Bypass(lado, id, on)); break; }
                case "copiavol": { string x = Txt(r, "x"), ap = Txt(r, "ap"); int? vol = r.TryGetProperty("vol", out var cv) && cv.ValueKind == System.Text.Json.JsonValueKind.Number ? cv.GetInt32() : null;
                    bool? B(string k) => r.TryGetProperty(k, out var e) ? e.ValueKind switch { System.Text.Json.JsonValueKind.True => true, System.Text.Json.JsonValueKind.False => false, System.Text.Json.JsonValueKind.Number => e.GetDouble() != 0, _ => null } : null;
                    bool? cm = B("m"), cs = B("segue"); Task.Run(() => motor.VolumeCopia(ap, x, vol, cm, cs)); break; }
                case "micinjetar": { string x = Txt(r, "x"); bool on = r.GetProperty("on").GetBoolean(); Task.Run(() => motor.Injetar(x, on)); break; }
                case "comparar": motor.Som.Desviar = r.GetProperty("on").GetBoolean(); break;
                case "ab": motor.AB(r); break;
                case "espectro": espLado = Txt(r, "lado"); PorEspectro(); break;
                case "arrastar": ReleaseCapture(); SendMessage(Handle, 0xA1, 2, 0); break;    // WM_NCLBUTTONDOWN, HTCAPTION
                case "minimizar": WindowState = FormWindowState.Minimized; break;
                case "maximizar": WindowState = WindowState == FormWindowState.Maximized ? FormWindowState.Normal : FormWindowState.Maximized; break;
                case "tamanho": TrocarTamanho(r.TryGetProperty("tam", out var q) ? q.GetString() : null); break;
                case "esconder": if (cfg.XBandeja) Hide(); else Sair(); break;
                case "sair": Sair(); break;
                case "redim": if (WindowState == FormWindowState.Normal) { ReleaseCapture(); SendMessage(Handle, 0xA1, r.GetProperty("ht").GetInt32(), 0); } break;   // WM_NCLBUTTONDOWN, HTTOP/HTTOPLEFT (top strip in the title bar, barra.js; the other edges are native, JanelaSemMoldura)
                case "mixer": mesa.Mostrar(r.GetProperty("on").GetBoolean()); break;
                case "mixvol": mesa.Volume(Txt(r, "id"), r.GetProperty("vol").GetInt32()); break;
                case "mixmudo": mesa.Mudo(Txt(r, "id"), r.GetProperty("m").GetBoolean()); break;
                case "mixapp": mesa.VolumePrograma(Txt(r, "lado"), Txt(r, "x"), r.TryGetProperty("vol", out var av) ? av.GetInt32() : null, r.TryGetProperty("m", out var am) ? am.GetBoolean() : null); break;
                case "mixfmt?": { string id = Txt(r, "id"); Task.Run(() => motor.FormatoLista(id)); break; }
                case "mixfmt": { string id = Txt(r, "id"); int bits = r.GetProperty("bits").GetInt32(), taxa = r.GetProperty("taxa").GetInt32(); Task.Run(() => { motor.TrocarFormato(id, bits, taxa); mesa.FormatoMudou(id); }); break; }
                case "mixfixar": mesa.Fixar(Txt(r, "lado"), Txt(r, "x"), Txt(r, "n"), r.TryGetProperty("id", out var fi) && fi.ValueKind == JsonValueKind.String ? fi.GetString() : null); break;
                case "mixativar": { string id = Txt(r, "id"); bool desativar = r.GetProperty("desativar").GetBoolean(); mesa.Desativar(id, desativar); break; }
                case "mixpadrao": { bool mic = Txt(r, "lado") == "mic"; string id = Txt(r, "id"); Task.Run(() => { motor.TrocarPadrao(mic, id); mesa.Fazer(() => { }); }); break; }
                case "cabo?": Task.Run(motor.RefazerCabo); break;
                case "cabo-instalar": Task.Run(motor.InstalarCabo); break;
                case "cabo-mic-instalar": Task.Run(motor.InstalarCaboMic); break;
                case "abrir": Abrir(Txt(r, "url")); break;
                case "zero": if (Base.Dev) Base.PorZero(r.GetProperty("on").GetBoolean()); break;
                case "cursor": PorCursor(r.GetProperty("x").GetDouble(), r.GetProperty("y").GetDouble()); break;
                case "log": Base.Log("ui: " + r.GetProperty("texto").GetString()); break;
            }
        }
        catch (Exception e) { Base.Log("mensagem da tela: " + e.Message); }
    }

    // cable veil: vendor sites and Windows sound settings only (never any URL from the page)
    static readonly string[] Sites = ["https://vb-audio.com/", "https://vac.muzychenko.net/", "ms-settings:sound", "https://github.com/finjackin1/FAH/releases"];

    static void Abrir(string url)
    {
        if (!Sites.Any(url.StartsWith)) { Base.Log("abrir recusado: " + url); return; }
        try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(url) { UseShellExecute = true }); }
        catch (Exception e) { Base.Log("abrir " + url + ": " + e.Message); }
    }

    static string Txt(JsonElement r, string k) => r.GetProperty(k).GetString() ?? "";

    /// <summary>This PC's real devices for the screens (cables and hidden sides left out).</summary>
    static object Dispositivos()
    {
        object Lista(bool saida) => Aparelhos.Listar(saida).Where(a => !a.Virtual).Select((a, i) => new
        {
            id = (saida ? "s" : "m") + i, n = a.Nome, t = saida ? "Saída" : "Microfone", f = 1, p = a.Padrao ? 1 : 0,
            ic = saida ? "fone" : "mic", vol = Volume(a.Id),
        }).ToList();
        try { return new { som = Lista(true), mic = Lista(false) }; }
        catch (Exception e) { Base.Log("aparelhos: " + e.Message); return new { som = Array.Empty<object>(), mic = Array.Empty<object>() }; }
    }

    static int Volume(string id)
    {
        try { using var d = Aparelhos.Abrir(id); return (int)Math.Round(d.AudioEndpointVolume.MasterVolumeLevelScalar * 100); }
        catch { return 100; }
    }

    /// <summary>Zoom so the 1280x720 layout fills the window (wider/taller window = more room, never less).</summary>
    void Zoom()
    {
        if (WindowState == FormWindowState.Minimized) return;
        var c = TamanhoVisivel; float e = DeviceDpi / 96f, l = c.Width / e, a = c.Height / e;
        if (l < 50 || a < 50) return;
        var z = Math.Clamp(Math.Min(l / BaseL, a / BaseA), .5, 3);
        if (Math.Abs(web.ZoomFactor - z) > .001) web.ZoomFactor = z;
    }

    /// <summary>Hold maximize (or Settings > Janela): Máx. 1440x810 / Mín. 1080x608, centered; small screen falls back to Mín.</summary>
    void TrocarTamanho(string? novo)
    {
        tam = novo != null && Tamanhos.ContainsKey(novo) ? novo : tam == "max" ? "min" : "max";
        var area = Screen.FromHandle(Handle).WorkingArea; var s = Px(Tamanhos[tam]);
        if (s.Width > area.Width || s.Height > area.Height) { tam = "min"; s = Px(Tamanhos[tam]); }
        if (WindowState != FormWindowState.Normal) WindowState = FormWindowState.Normal;
        PorVisivel(new Rectangle(area.Left + (area.Width - s.Width) / 2, area.Top + (area.Height - s.Height) / 2, s.Width, s.Height));
        motor.Receber("tam", JsonSerializer.SerializeToElement(tam));
        Mandar("janela", new { max = false, tam });
    }

    void Lembrar()
    {
        if (dpiMudando || WindowState != FormWindowState.Normal) return;
        var c = TamanhoVisivel; float e = DeviceDpi / 96f; css = new SizeF(c.Width / e, c.Height / e);
    }

    void AjustarDpi()
    {
        if (WindowState == FormWindowState.Normal && css.Width > 50)
        {
            var area = Screen.FromHandle(Handle).WorkingArea; float e = DeviceDpi / 96f;
            int w = Math.Min((int)Math.Round(css.Width * e), area.Width), h = Math.Min((int)Math.Round(css.Height * e), area.Height);
            var v = Visivel; var meio = new Point(v.Left + v.Width / 2, v.Top + v.Height / 2);
            PorVisivel(new Rectangle(Math.Clamp(meio.X - w / 2, area.Left, area.Right - w), Math.Clamp(meio.Y - h / 2, area.Top, area.Bottom - h), w, h));
        }
        dpiMudando = false; Lembrar();
        web.PerformLayout(); Zoom(); web.Invalidate();
        if (pronto) Mandar("janela", new { max = WindowState == FormWindowState.Maximized, tam });
    }

    // 25/11 also called when FAH.exe is opened again (second instance signals "FAH-mostrar", see Programa): comes out of the tray to the front
    internal void Mostrar() { if (escondido) { escondido = false; Opacity = 1; } Show(); if (WindowState == FormWindowState.Minimized) WindowState = FormWindowState.Normal; BringToFront(); Activate(); SetForegroundWindow(Handle); }
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);

    // 25/11 (como o FCC): a janela some na hora e o resto fecha por trás; antes ela ficava parada no meio da animação do X até o motor parar
    void Sair() { sair = true; barra?.Parar(); Hide(); BeginInvoke(Close); }

    // borderless window + native resize borders outside the page: JanelaSemMoldura (NCCALCSIZE/NCHITTEST/GETMINMAXINFO)
    protected override void WndProc(ref Message m)
    {
        // logoff/shutdown/restart (02/11): Windows may kill FAH before the normal exit runs, so the defaults go back now
        // WM_ENDSESSION with wParam != 0 = the session really ends (QUERYENDSESSION could still be cancelled and left FAH half-closed)
        if (m.Msg == 0x16 && m.WParam != IntPtr.Zero) { try { motor.DevolverPadroes("Windows desligando"); } catch { } try { mesa.SoltarPisos(); } catch { } }
        if (m.Msg == 0x312) { Atalho((int)m.WParam); return; }                     // WM_HOTKEY
        base.WndProc(ref m);
    }

    /// <summary>Program icon for the Mixer: 48 px from the exe (generic exe icon when it has none), as PNG data URI.</summary>
    static string? IconePng(string exe)
    {
        // a Start menu / desktop shortcut pointing to this exe may carry its own icon (what the user sees): that one first
        Icon? ic = null;
        if (Atalhos().TryGetValue(exe.ToLowerInvariant(), out var at)) try { ic = Icon.ExtractIcon(at.Arq, at.Ind, 48); } catch { }
        ic ??= Icon.ExtractIcon(exe, 0, 48) ?? Icon.ExtractAssociatedIcon(exe);
        using var _ = ic;
        if (ic == null) return null;
        using var bmp = ic.ToBitmap(); using var ms = new MemoryStream(); bmp.Save(ms, System.Drawing.Imaging.ImageFormat.Png);
        return "data:image/png;base64," + Convert.ToBase64String(ms.ToArray());
    }

    /// <summary>Shortcuts (Start menu + desktop, user and all users): target exe -> icon file/index. Read once per run.</summary>
    static Dictionary<string, (string Arq, int Ind)>? atalhos;
    static Dictionary<string, (string Arq, int Ind)> Atalhos()
    {
        if (atalhos != null) return atalhos;
        var r = new Dictionary<string, (string, int)>();
        try
        {
            dynamic sh = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell")!)!;
            var pastas = new[] { Environment.SpecialFolder.StartMenu, Environment.SpecialFolder.CommonStartMenu, Environment.SpecialFolder.DesktopDirectory, Environment.SpecialFolder.CommonDesktopDirectory }
                .Select(Environment.GetFolderPath).Where(Directory.Exists);
            foreach (var pa in pastas)
                foreach (var f in Directory.EnumerateFiles(pa, "*.lnk", SearchOption.AllDirectories))
                    try
                    {
                        dynamic l = sh.CreateShortcut(f); string alvo = l.TargetPath, loc = l.IconLocation;
                        if (string.IsNullOrEmpty(alvo) || !alvo.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) continue;
                        int v = loc.LastIndexOf(','); string arq = Environment.ExpandEnvironmentVariables(v > 0 ? loc[..v] : loc).Trim();
                        int ind = v > 0 && int.TryParse(loc[(v + 1)..], out var i) ? i : 0;
                        if (arq == "" || !File.Exists(arq)) continue;                      // no own icon: the exe's is the same
                        r.TryAdd(alvo.ToLowerInvariant(), (arq, ind));
                    }
                    catch { }
        }
        catch { }
        return atalhos = r;
    }

    // the page's CSS px (x, y) -> screen: x DPI scale x page zoom, from the WebView's top-left
    void PorCursor(double x, double y)
    {
        double k = DeviceDpi / 96.0 * web.ZoomFactor; var p = web.PointToScreen(new Point((int)Math.Round(x * k), (int)Math.Round(y * k)));
        SetCursorPos(p.X, p.Y);
    }
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern bool ReleaseCapture();
    [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, int msg, int w, int l);

    protected override void OnFormClosing(FormClosingEventArgs e)
    {
        if (!sair && e.CloseReason == CloseReason.UserClosing)       // Alt+F4 = same as the X
        {
            if (cfg.XBandeja) { e.Cancel = true; Hide(); return; }
            sair = true; barra?.Parar();
        }
        Hide();                                                   // disappears at once; the shutdown below runs behind
        bandeja.Visible = false;
        relogio.Stop(); relogioEsp.Stop(); dormir.Stop(); vigia.Dispose();
        try { mesa.SoltarPisos(); } catch { }                    // originals held at the floor get their real volume back
        base.OnFormClosing(e);
    }
}
