// 18/11 user: "um receiver 7.1 que pegue todas as caixas igual em um som Dolby", layout 9.4.6 at the official Dolby Atmos places (Dolby
// Atmos Home Theater Installation Guidelines: L/R ±22-30, wides ~±60, surrounds ±90-110, rear surrounds ±135-150, top front / top rear
// at 45° elevation (30-55) in line with L/R, top middle overhead). The receiver of the Bancada does all the processing: it gets the raw PC
// sound (8 channels; stereo = FL/FR only) and decodes it for the 15 mains (+ LFE for the 4 subs, Bancada.cs). Slot order (UI = engine):
//   0 L, 1 R, 2 C, 3 Lrs, 4 Rrs, 5 Ls, 6 Rs, 7 Lw, 8 Rw, 9 Ltf, 10 Rtf, 11 Ltm, 12 Rtm, 13 Ltr, 14 Rtr, 15..18 subs
// (0..8 keep the old Largas order, so 2/3/5/7/9 speaker presets and the wiring stay valid).
// Modes (banc.amp.dec):
//   direto  - each source channel to its own speaker only (stereo = L/R), nothing made up;
//   todas   - "All Channel Stereo": the voice steered to the front (L / C / R), every other speaker its side's off-center part + ambience,
//             lower and delayed so the front leads (7.1 is first folded to stereo, ITU-style: Lo = FL + .707 C + .5 SL + .5 BL);
//   surround- upmix like Dolby Surround (stereo: center pulled out of what L and R share, the uncorrelated ambience sent to the sides, the
//             rears and the heights; 7.1: the discrete channels stay on the floor, each pair's ambience goes up); center spread on (music);
//   jogo    - 7.1 kept where the game put it, less ambience upstairs, sharp center (no spread).
// Wides (all but direto / todas): a sound panned between L and Ls is re-panned over L / wide / Ls (constant power), like an Atmos renderer
// placing a position between two speakers. STFT N1024 hop 512 sqrt-Hann (like Largas): every output is one block late.
// Ambience extraction (stereo): per bin, smoothed powers PL, PR and cross X; the 2x2 covariance's small eigenvalue = the ambience power
// each side carries (Avendano / Jot primary-ambient split); the rest is one panned source (angle from the big eigenvector) re-panned over
// L / C / R. Below 150 Hz nothing moves (ramp to 400 Hz). Ambience copies get small delays (side 2.5 ms, rear 5, tops 1.5 / 3.5 / 5) so the
// copies of one signal do not fuse into a phantom between speakers.
namespace FAH.Espacial;

public sealed class Receptor
{
    const int B = Convolucao.B, NF = 2 * B, K = B + 1;
    public const int Mains = 15, Subs = 4, Total = Mains + Subs;
    public enum Modo { Direto, Todas, Surround, Jogo }
    /// <summary>Which side of the stereo picture a slot belongs to: -1 left, 1 right, 0 center / subs (balance, All Channel Stereo).</summary>
    public static readonly int[] Lado = [-1, 1, 0, -1, 1, -1, 1, -1, 1, -1, 1, -1, 1, -1, 1, 0, 0, 0, 0];
    /// <summary>Nominal Dolby places (az, el) of the 15 mains, for the decoder's own geometry.</summary>
    public static readonly (double Az, double El)[] Lugar = [(-30, 0), (30, 0), (0, 0), (-145, 0), (145, 0), (-100, 0), (100, 0), (-60, 0), (60, 0),
        (-35, 40), (35, 40), (-90, 55), (90, 55), (-145, 40), (145, 40)];
    const int L = 0, R = 1, C = 2, Lrs = 3, Rrs = 4, Ls = 5, Rs = 6, Lw = 7, Rw = 8, Ltf = 9, Rtf = 10, Ltm = 11, Rtm = 12, Ltr = 13, Rtr = 14;
    const double PosLarga = (60 - 30) / (100.0 - 30);

    static readonly double[] jan = [.. Enumerable.Range(0, NF).Select(i => Math.Sqrt(0.5 - 0.5 * Math.Cos(2 * Math.PI * i / NF)))];
    readonly Fft fft = new(NF);
    readonly double[][] hist = Arr(7, NF), sR = Arr(7, NF), sI = Arr(7, NF);
    readonly double[][] oR = Arr(Mains, NF), oI = Arr(Mains, NF), cauda = Arr(Mains, B);
    readonly double[][] pA = Arr(4, K), pB = Arr(4, K), cR = Arr(4, K), cI = Arr(4, K);   // pair stats: stereo / (FL,FR) (SL,SR) (BL,BR)
    readonly double[][] pF = Arr(2, K), pS = Arr(2, K);                                  // wide split stats L side, R side
    readonly double[] peso = new double[K];
    const int Larg = 5;
    readonly double[] soma = new double[K + 1], sa = new double[K], sb = new double[K], sxr = new double[K], sxi = new double[K];
    // ambience routes (power shares) and delays (samples) for one side: front, side, rear, top front, top middle, top rear
    static readonly int[] RotaE = [L, Ls, Lrs, Ltf, Ltm, Ltr], RotaD = [R, Rs, Rrs, Rtf, Rtm, Rtr];
    static readonly double[] Atraso = [0, 120, 240, 72, 168, 240];
    static readonly double[] PartSurround = [.20, .25, .20, .12, .13, .10], PartJogo = [.35, .27, .20, .07, .06, .05];
    readonly double[][] fase = Arr(12, NF);   // cos / sin of each route's delay per bin
    // 7.1 pair ambience -> tops: (FL,FR) -> top front .7 / middle .3, (SL,SR) -> .3 / .4 / .3, (BL,BR) -> middle .3 / rear .7
    static readonly (int A, double P)[][] RotaAlto = [[(Ltf, .7), (Ltm, .3)], [(Rtf, .7), (Rtm, .3)], [(Ltf, .3), (Ltm, .4), (Ltr, .3)], [(Rtf, .3), (Rtm, .4), (Rtr, .3)],
        [(Ltm, .3), (Ltr, .7)], [(Rtm, .3), (Rtr, .7)]];

    static double[][] Arr(int n, int m) => [.. Enumerable.Range(0, n).Select(_ => new double[m])];

    public Receptor()
    {
        double bin = 48000.0 / NF;
        for (int k = 0; k < K; k++) peso[k] = Math.Clamp((k * bin - 150) / 250, 0, 1);
        for (int r = 0; r < 6; r++)
            for (int k = 0; k < K; k++) { double a = -2 * Math.PI * k * Atraso[r] / NF; fase[2 * r][k] = Math.Cos(a); fase[2 * r + 1][k] = Math.Sin(a); }
    }

    public void Limpar()
    {
        foreach (var g in new[] { hist, pA, pB, cR, cI, pF, pS, cauda }) foreach (var a in g) Array.Clear(a);
    }

    void Suavizar(double[] src, double[] dst)
    {
        soma[0] = 0; for (int k = 0; k < K; k++) soma[k + 1] = soma[k] + src[k];
        for (int k = 0; k < K; k++)
        {
            int w = Math.Max(1, k / Larg), a = Math.Max(0, k - w), b = Math.Min(K - 1, k + w);
            dst[k] = (soma[b + 1] - soma[a]) / (b - a + 1);
        }
    }

    /// <summary>x[0..6] = FL FR C BL BR SL SR in (this block); out: x[0..14] = the 15 mains (one block late).</summary>
    public void Bloco(double[][] x, bool multi, Modo modo)
    {
        for (int s = 0; s < 7; s++) { var h = hist[s]; Array.Copy(h, B, h, 0, B); Array.Copy(x[s], 0, h, B, B); }
        for (int s = 0; s < 7; s += 2)
        {   // two input channels per FFT; a pair with nothing in it (stereo in a 7.1 cable: the other channels) is just zero
            int t = s + 1 < 7 ? s + 1 : -1; bool nulo1 = Nulo(hist[s]), nulo2 = t < 0 || Nulo(hist[t]);
            if (nulo1 && nulo2) { Array.Clear(sR[s]); Array.Clear(sI[s]); if (t >= 0) { Array.Clear(sR[t]); Array.Clear(sI[t]); } continue; }
            var h1 = hist[s]; for (int i = 0; i < NF; i++) ta[i] = h1[i] * jan[i];
            if (t >= 0) { var h2 = hist[t]; for (int i = 0; i < NF; i++) tb[i] = h2[i] * jan[i]; } else Array.Clear(tb);
            if (t >= 0) fft.Par(ta, tb, sR[s], sI[s], sR[t], sI[t]); else fft.Par(ta, tb, sR[s], sI[s], tc, td);
        }
        for (int o = 0; o < Mains; o++) { Array.Clear(oR[o]); Array.Clear(oI[o]); }
        if (modo == Modo.Todas) Todas(multi);
        else if (modo == Modo.Direto || multi)
        {
            for (int c = 0; c < 7; c++) for (int k = 0; k < K; k++) { oR[c][k] = sR[c][k]; oI[c][k] = sI[c][k]; }
            if (modo != Modo.Direto && multi)
            {
                double alt = modo == Modo.Jogo ? 0.25 : 0.4;
                Ambiente(L, R, 1, alt, RotaAlto[0], RotaAlto[1]); Ambiente(Ls, Rs, 2, alt, RotaAlto[2], RotaAlto[3]); Ambiente(Lrs, Rrs, 3, alt, RotaAlto[4], RotaAlto[5]);
            }
        }
        else Estereo(modo == Modo.Jogo ? 0.7 : 0.3, modo == Modo.Jogo ? PartJogo : PartSurround);
        if (modo == Modo.Surround || modo == Modo.Jogo) { Larga(L, Ls, Lw, 0); Larga(R, Rs, Rw, 1); }
        for (int o = 0; o < Mains; o += 2)
        {   // two outputs per inverse FFT; an output with an empty spectrum only lets its tail out
            int u = o + 1 < Mains ? o + 1 : -1; bool nulo1 = Nulo(oR[o], oI[o], K), nulo2 = u < 0 || Nulo(oR[u], oI[u], K);
            if (nulo1 && nulo2) { Saida(x[o], cauda[o], null); if (u >= 0) Saida(x[u], cauda[u], null); continue; }
            if (u >= 0) fft.ParInversa(oR[o], oI[o], oR[u], oI[u], ta, tb); else fft.ParInversa(oR[o], oI[o], tc, td, ta, tb);
            Saida(x[o], cauda[o], nulo1 ? null : ta);
            if (u >= 0) Saida(x[u], cauda[u], nulo2 ? null : tb);
        }
    }

    readonly double[] ta = new double[NF], tb = new double[NF], tc = new double[K], td = new double[K];

    static bool Nulo(double[] x) { for (int i = 0; i < x.Length; i++) if (x[i] != 0) return false; return true; }
    static bool Nulo(double[] re, double[] im, int n) { for (int i = 0; i < n; i++) if (re[i] != 0 || im[i] != 0) return false; return true; }

    /// <summary>Overlap-add one output: y = tail + windowed first half; tail = windowed second half (re = null: nothing new, just the tail).</summary>
    static void Saida(double[] y, double[] cd, double[]? re)
    {
        if (re == null) { for (int i = 0; i < B; i++) { y[i] = cd[i]; cd[i] = 0; } return; }
        for (int i = 0; i < B; i++) { y[i] = cd[i] + re[i] * jan[i]; cd[i] = re[B + i] * jan[B + i]; }
    }

    // 19/11 user: in 9.4.6 the voice hit "a barrier around" the listener: the same voice from 15 speakers at 2.5-5.4 m arrived smeared
    // and combed. Now the voice (what L and R share) is steered to the front only (L / C / R); every other speaker gets its side's
    // off-center part + ambience, 4.5 dB down and delayed 1.5-5 ms, so the front wins the precedence effect and the voice stays in front.
    static readonly double[] PartTodas = [1.0 / 6, 1.0 / 6, 1.0 / 6, 1.0 / 6, 1.0 / 6, 1.0 / 6];
    static readonly (int E, int D, int R)[] CopiaTodas = [(Lw, Rw, 3), (Ls, Rs, 1), (Lrs, Rrs, 2), (Ltf, Rtf, 3), (Ltm, Rtm, 4), (Ltr, Rtr, 5)];
    void Todas(bool multi)
    {
        if (multi)
        {   // 7.1 folded to stereo first (ITU-style)
            double[] lr = sR[0], li = sI[0], rr = sR[1], ri = sI[1];
            for (int k = 0; k < K; k++)
            {
                lr[k] = .5 * (lr[k] + .707 * sR[2][k] + .5 * (sR[5][k] + sR[3][k])); li[k] = .5 * (li[k] + .707 * sI[2][k] + .5 * (sI[5][k] + sI[3][k]));
                rr[k] = .5 * (rr[k] + .707 * sR[2][k] + .5 * (sR[6][k] + sR[4][k])); ri[k] = .5 * (ri[k] + .707 * sI[2][k] + .5 * (sI[6][k] + sI[4][k]));
            }
        }
        Estereo(0.1, PartTodas);
        const double g = 0.6;
        foreach (var (e, d, r) in CopiaTodas)
            for (int k = 0; k < K; k++)
            {
                double fc = fase[2 * r][k] * g, fs = fase[2 * r + 1][k] * g, ar = oR[L][k], ai = oI[L][k], br = oR[R][k], bi = oI[R][k];
                oR[e][k] += ar * fc - ai * fs; oI[e][k] += ar * fs + ai * fc;
                oR[d][k] += br * fc - bi * fs; oI[d][k] += br * fs + bi * fc;
            }
    }

    /// <summary>Stereo upmix: center steering (width w: 0 = hard center, 1 = keeps the L/R phantom) + ambience over the room by shares.</summary>
    void Estereo(double w, double[] parte)
    {
        const double al = 0.8;
        double[] lr = sR[0], li = sI[0], rr = sR[1], ri = sI[1], pa = pA[0], pb = pB[0], xr = cR[0], xi = cI[0];
        for (int k = 0; k < K; k++)
        {
            pa[k] = al * pa[k] + (1 - al) * (lr[k] * lr[k] + li[k] * li[k]);
            pb[k] = al * pb[k] + (1 - al) * (rr[k] * rr[k] + ri[k] * ri[k]);
            xr[k] = al * xr[k] + (1 - al) * (lr[k] * rr[k] + li[k] * ri[k]);
            xi[k] = al * xi[k] + (1 - al) * (li[k] * rr[k] - lr[k] * ri[k]);
        }
        Suavizar(pa, sa); Suavizar(pb, sb); Suavizar(xr, sxr); Suavizar(xi, sxi);
        double[] gq = new double[6]; for (int r = 0; r < 6; r++) gq[r] = Math.Sqrt(parte[r]);
        for (int k = 0; k < K; k++)
        {
            double PL = sa[k] + 1e-30, PR = sb[k] + 1e-30, avg = 0.5 * (PL + PR), dif = 0.5 * (PL - PR);
            double mag2 = sxr[k] * sxr[k] + sxi[k] * sxi[k], raiz = Math.Sqrt(dif * dif + mag2);
            double amb = Math.Max(0, avg - raiz), pk = peso[k];
            double gaL = Math.Sqrt(Math.Min(1, amb / PL)) * pk, gaR = Math.Sqrt(Math.Min(1, amb / PR)) * pk;
            double kdL = Math.Sqrt(1 - gaL * gaL), kdR = Math.Sqrt(1 - gaR * gaR);
            double dLr = lr[k] * kdL, dLi = li[k] * kdL, dRr = rr[k] * kdR, dRi = ri[k] * kdR;
            double th = Math.Clamp(0.5 * Math.Atan2(2 * sxr[k], PL - PR), 0, Math.PI / 2), cs = Math.Cos(th), sn = Math.Sin(th);
            double sr = cs * dLr + sn * dRr, si = cs * dLi + sn * dRi;          // the panned source
            double qr = sn * dLr - cs * dRr, qi = sn * dLi - cs * dRi;          // what does not fit it (stays where it was)
            double p = th / (Math.PI / 2), gL, gC, gR;
            if (p <= 0.5) { double t = p / 0.5 * Math.PI / 2; gL = Math.Cos(t); gC = Math.Sin(t); gR = 0; }
            else { double t = (p - 0.5) / 0.5 * Math.PI / 2; gL = 0; gC = Math.Cos(t); gR = Math.Sin(t); }
            double we = 1 - (1 - w) * pk;
            gL = (1 - we) * gL + we * cs; gR = (1 - we) * gR + we * sn; gC *= 1 - we;
            double n = Math.Sqrt(gL * gL + gC * gC + gR * gR) + 1e-30; gL /= n; gC /= n; gR /= n;
            oR[L][k] = gL * sr + sn * qr; oI[L][k] = gL * si + sn * qi;
            oR[R][k] = gR * sr - cs * qr; oI[R][k] = gR * si - cs * qi;
            oR[C][k] = gC * sr; oI[C][k] = gC * si;
            if (gaL <= 1e-6 && gaR <= 1e-6) continue;
            double aLr = lr[k] * gaL, aLi = li[k] * gaL, aRr = rr[k] * gaR, aRi = ri[k] * gaR;
            for (int r = 0; r < 6; r++)
            {
                double fc = fase[2 * r][k], fs = fase[2 * r + 1][k], g = gq[r];
                oR[RotaE[r]][k] += g * (aLr * fc - aLi * fs); oI[RotaE[r]][k] += g * (aLr * fs + aLi * fc);
                oR[RotaD[r]][k] += g * (aRr * fc - aRi * fs); oI[RotaD[r]][k] += g * (aRr * fs + aRi * fc);
            }
        }
    }

    /// <summary>7.1 pair (a, b): its uncorrelated share (x alt) moves up to the tops (constant power), on the output spectra.</summary>
    void Ambiente(int a, int b, int q, double alt, (int A, double P)[] ra, (int A, double P)[] rb)
    {
        const double al = 0.8;
        double[] ar = oR[a], ai = oI[a], br = oR[b], bi = oI[b], pa = pA[q], pb = pB[q], xr = cR[q], xi = cI[q];
        for (int k = 0; k < K; k++)
        {
            pa[k] = al * pa[k] + (1 - al) * (ar[k] * ar[k] + ai[k] * ai[k]);
            pb[k] = al * pb[k] + (1 - al) * (br[k] * br[k] + bi[k] * bi[k]);
            xr[k] = al * xr[k] + (1 - al) * (ar[k] * br[k] + ai[k] * bi[k]);
            xi[k] = al * xi[k] + (1 - al) * (ai[k] * br[k] - ar[k] * bi[k]);
        }
        Suavizar(pa, sa); Suavizar(pb, sb); Suavizar(xr, sxr); Suavizar(xi, sxi);
        for (int k = 0; k < K; k++)
        {
            if (peso[k] <= 0) continue;
            double pp = sa[k] * sb[k], sm = sa[k] + sb[k] + 1e-30;
            double coh = Math.Min(1, Math.Sqrt((sxr[k] * sxr[k] + sxi[k] * sxi[k]) / (pp + 1e-30)));
            double g2 = Math.Clamp((1 - coh) * (2 * Math.Sqrt(pp) / sm) * alt * peso[k], 0, 1);
            if (g2 <= 1e-6) continue;
            double fica = Math.Sqrt(1 - g2), sai = Math.Sqrt(g2);
            Mover(ar, ai, k, fica, sai, ra); Mover(br, bi, k, fica, sai, rb);
        }
    }

    void Mover(double[] re, double[] im, int k, double fica, double sai, (int A, double P)[] rota)
    {
        double vr = re[k] * sai, vi = im[k] * sai;
        foreach (var (j, p) in rota) { double g = Math.Sqrt(p); oR[j][k] += g * vr; oI[j][k] += g * vi; }
        re[k] *= fica; im[k] *= fica;
    }

    /// <summary>Outputs f (front), s (side) -> f, s and wide w: the part panned between them re-panned over the three.</summary>
    void Larga(int f, int s, int w, int q)
    {
        const double a = 0.7;
        double[] fRe = oR[f], fIm = oI[f], sRe = oR[s], sIm = oI[s], lF = pF[q], lS = pS[q], oW = oR[w], iW = oI[w];
        for (int k = 0; k < K; k++)
        {
            lF[k] = a * lF[k] + (1 - a) * (fRe[k] * fRe[k] + fIm[k] * fIm[k]);
            lS[k] = a * lS[k] + (1 - a) * (sRe[k] * sRe[k] + sIm[k] * sIm[k]);
        }
        Suavizar(lF, sa); Suavizar(lS, sb);
        for (int k = 0; k < K; k++)
        {
            double phi = Math.Atan2(Math.Sqrt(sb[k]), Math.Sqrt(sa[k])), cs = Math.Cos(phi), sn = Math.Sin(phi);
            double pr = cs * fRe[k] + sn * sRe[k], pi = cs * fIm[k] + sn * sIm[k];
            double rr = sn * fRe[k] - cs * sRe[k], ri = sn * fIm[k] - cs * sIm[k];
            double p = phi / (Math.PI / 2), aF, aW, aS;
            if (p <= PosLarga) { double t = p / PosLarga * Math.PI / 2; aF = Math.Cos(t); aW = Math.Sin(t); aS = 0; }
            else { double t = (p - PosLarga) / (1 - PosLarga) * Math.PI / 2; aF = 0; aW = Math.Cos(t); aS = Math.Sin(t); }
            fRe[k] = aF * pr + sn * rr; fIm[k] = aF * pi + sn * ri;
            sRe[k] = aS * pr - cs * rr; sIm[k] = aS * pi - cs * ri;
            oW[k] += aW * pr; iW[k] += aW * pi;
        }
    }
}
