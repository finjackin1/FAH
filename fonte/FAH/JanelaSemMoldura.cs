// Borderless window with Windows 11's own resize borders (25/11).
// The page fills the whole VISIBLE window (the X cell is the real top-right corner); left/right/bottom resize happens in the
// invisible borders OUTSIDE it, like every Windows 11 window, so nothing covers the page (scrollbars keep their full width).
// Top edge: strip inside the title bar's drag area (barra.js -> "redim"); top corners also from the side borders' top end.
// Sources: learn.microsoft.com WM_NCCALCSIZE / Custom Window Frame Using DWM / DWMWINDOWATTRIBUTE.
using System.Runtime.InteropServices;

namespace FAH;

abstract class JanelaSemMoldura : Form
{
    /// <summary>Smallest visible size, CSS px.</summary>
    protected static readonly Size MinimoCss = new(800, 450);

    protected override CreateParams CreateParams
    {
        // WS_MINIMIZEBOX: taskbar click minimizes; WS_THICKFRAME: native resize borders (invisible, outside) + snap;
        // WS_CAPTION: without it DWM paints 1 px of light frame fill outside the page on left/right/bottom (white line, 25/11);
        // with it DWM's visible frame is only the border (DWMWA_BORDER_COLOR = none below). No caption is drawn: WM_NCCALCSIZE
        // leaves no top non-client area (same as Windows Terminal: WS_OVERLAPPEDWINDOW + top removed in WM_NCCALCSIZE)
        get { var c = base.CreateParams; c.Style |= 0xC00000 | 0x20000 | 0x40000; return c; }
    }

    protected Size Px(Size css) { float e = DeviceDpi / 96f; return new Size((int)Math.Round(css.Width * e), (int)Math.Round(css.Height * e)); }

    /// <summary>Invisible borders around the visible area (normal state): left, right, bottom; top = 0 (the title bar is the top edge).</summary>
    protected Padding Moldura() => Moldura(IsHandleCreated ? Handle : IntPtr.Zero);
    Padding Moldura(IntPtr h) { int dpi = h != IntPtr.Zero ? (int)GetDpiForWindow(h) : DeviceDpi; return MolduraDpi(dpi > 0 ? dpi : DeviceDpi); }
    static Padding MolduraDpi(int dpi)
    {
        int p = GetSystemMetricsForDpi(92, (uint)dpi);                                         // SM_CXPADDEDBORDER
        int x = GetSystemMetricsForDpi(32, (uint)dpi) + p, y = GetSystemMetricsForDpi(33, (uint)dpi) + p;   // SM_CXSIZEFRAME / SM_CYSIZEFRAME
        return new Padding(x, 0, x, y);
    }

    /// <summary>Window size for a visible size (normal state).</summary>
    protected Size ComMoldura(Size visivel) { var b = Moldura(); return new Size(visivel.Width + b.Horizontal, visivel.Height + b.Bottom); }

    /// <summary>Visible size (= client size; before the window exists WinForms' ClientSize assumes a top border too, so it is derived from Size).</summary>
    protected Size TamanhoVisivel { get { if (IsHandleCreated) return ClientSize; var b = Moldura(); return new Size(Width - b.Horizontal, Height - b.Bottom); } }

    /// <summary>Visible area on screen (= client area).</summary>
    protected Rectangle Visivel => RectangleToScreen(ClientRectangle);

    /// <summary>Puts the visible area at r (screen coords), normal state.</summary>
    protected void PorVisivel(Rectangle r) { var b = Moldura(); Bounds = new Rectangle(r.X - b.Left, r.Y, r.Width + b.Horizontal, r.Height + b.Bottom); }

    /// <summary>Minimum window size = minimum visible size + invisible borders, at the current scale.</summary>
    protected void AtualizarMinimo() => MinimumSize = ComMoldura(Px(MinimoCss));

    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        int v = 1; DwmSetWindowAttribute(Handle, 33, ref v, 4);                     // DWMWA_WINDOW_CORNER_PREFERENCE = DONOTROUND (square, X reaches the corner)
        v = unchecked((int)0xFFFFFFFE); DwmSetWindowAttribute(Handle, 34, ref v, 4); // DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE (no extra line around the page)
        SetWindowPos(Handle, IntPtr.Zero, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020);   // NOSIZE|NOMOVE|NOZORDER|NOACTIVATE|FRAMECHANGED
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x83)      // WM_NCCALCSIZE: client = window minus the invisible borders (maximized/minimized: the whole window)
        {
            if (!IsZoomed(m.HWnd) && !IsIconic(m.HWnd))
            {
                var b = Moldura(m.HWnd); var r = Marshal.PtrToStructure<RECT>(m.LParam);   // rgrc[0] / the RECT: same place for both wParam cases
                r.L += b.Left; r.R -= b.Right; r.B -= b.Bottom; Marshal.StructureToPtr(r, m.LParam, false);
            }
            m.Result = IntPtr.Zero; return;
        }
        if (m.Msg == 0x84 && Borda(m.HWnd, m.LParam) is int ht) { m.Result = ht; return; }   // WM_NCHITTEST in the invisible borders
        // WM_GETDPISCALEDSIZE (monitor with another scale): the system would scale the window with a caption-style frame
        // (WS_CAPTION) -> page shrinks a few px per move; here: visible size scaled linearly + our borders at the new DPI
        if (m.Msg == 0x2E4 && !IsZoomed(m.HWnd) && !IsIconic(m.HWnd))
        {
            int nd = (int)(long)m.WParam, od = (int)GetDpiForWindow(m.HWnd);
            if (nd > 0 && od > 0)
            {
                var c = ClientSize; var b = MolduraDpi(nd);
                Marshal.WriteInt32(m.LParam, 0, (int)Math.Round(c.Width * (double)nd / od) + b.Horizontal);
                Marshal.WriteInt32(m.LParam, 4, (int)Math.Round(c.Height * (double)nd / od) + b.Bottom);
                m.Result = 1; return;
            }
        }
        base.WndProc(ref m);
        if (m.Msg == 0x24) MaxInfo(m.HWnd, m.LParam);                                       // WM_GETMINMAXINFO
    }

    /// <summary>Which resize edge a screen point is on (null = visible area / not normal state).</summary>
    int? Borda(IntPtr h, IntPtr lp)
    {
        if (IsZoomed(h) || IsIconic(h)) return null;
        long v = (long)lp; int x = (short)(v & 0xFFFF), y = (short)((v >> 16) & 0xFFFF);
        GetWindowRect(h, out var w); var b = Moldura(h);
        bool esq = x < w.L + b.Left, dir = x >= w.R - b.Right, baixo = y >= w.B - b.Bottom;
        if (!esq && !dir && !baixo) return null;
        int c = b.Bottom + b.Bottom;                                   // corner reach along each edge (2 x border, like the system's)
        bool cima = y < w.T + c, fundo = y >= w.B - c;
        if (esq) return cima ? 13 : fundo ? 16 : 10;                   // HTTOPLEFT / HTBOTTOMLEFT / HTLEFT
        if (dir) return cima ? 14 : fundo ? 17 : 11;                   // HTTOPRIGHT / HTBOTTOMRIGHT / HTRIGHT
        return x < w.L + c ? 16 : x >= w.R - c ? 17 : 15;              // bottom: HTBOTTOMLEFT / HTBOTTOMRIGHT / HTBOTTOM
    }

    // maximize = work area of the monitor the window is on now (MaximizedBounds was absolute coords of the monitor at click time,
    // wrong on a secondary monitor); maximized has no invisible borders (WM_NCCALCSIZE), so the page = the work area exactly
    void MaxInfo(IntPtr h, IntPtr p)
    {
        var tela = Screen.FromHandle(h); Rectangle b = tela.Bounds, a = tela.WorkingArea; var min = ComMoldura(Px(MinimoCss));
        Marshal.WriteInt32(p, 8, a.Width); Marshal.WriteInt32(p, 12, a.Height);                    // ptMaxSize
        Marshal.WriteInt32(p, 16, a.Left - b.Left); Marshal.WriteInt32(p, 20, a.Top - b.Top);      // ptMaxPosition (monitor-relative)
        Marshal.WriteInt32(p, 24, min.Width); Marshal.WriteInt32(p, 28, min.Height);               // ptMinTrackSize
    }

    [StructLayout(LayoutKind.Sequential)] struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] static extern int GetSystemMetricsForDpi(int i, uint dpi);
    [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
    [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr h, int a, ref int v, int n);
}
