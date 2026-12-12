#!/usr/bin/env python3
"""Computes the numbers and the figures of the letter and writes `index.html`.

    python3 gallery/article/generate.py        (needs numpy and math-core; takes about a minute)

The calculation is the one that the letter describes: the escape rate of an overdamped particle in the
double well U(x) = x^4/4 - x^2/2 from the exact mean first-passage time, Kramers' formula, and a Langevin
simulation as a check. The text of the letter is invented; the numbers in it are computed here.
"""
import math
import os
import re

import math_core
import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))

# ---------------------------------------------------------------- the calculation

def U(x):
    return x**4 / 4 - x**2 / 2


def rate(D, zs_points=600_001, ys_points=20_001):
    """r = 1 / (2 tau), tau the mean first-passage time from the minimum at -1 to the barrier top at 0."""
    zs = np.linspace(-6.0, 0.0, zs_points)
    weight = np.exp(-(U(zs) - U(-1.0)) / D)
    cumulative = np.concatenate([[0.0], np.cumsum((weight[1:] + weight[:-1]) / 2 * np.diff(zs))])
    ys = np.linspace(-1.0, 0.0, ys_points)
    inner = np.interp(ys, zs, cumulative)
    outer = np.exp((U(ys) - U(-1.0)) / D)
    tau = np.trapezoid(outer * inner, ys) / D
    return 1.0 / (2.0 * tau)


def kramers(D):
    return math.sqrt(2.0) / (2.0 * math.pi) * math.exp(-1.0 / (4.0 * D))


def simulate(D, paths=4000, dt=1e-3, seed=7):
    """The mean first-passage time from -1 to 0 of dx = (x - x^3) dt + sqrt(2 D dt) N(0, 1), by Euler-Maruyama."""
    rng = np.random.default_rng(seed)
    x = np.full(paths, -1.0)
    t = np.zeros(paths)
    alive = np.ones(paths, bool)
    while alive.any():
        a = alive
        x[a] += (x[a] - x[a] ** 3) * dt + math.sqrt(2 * D * dt) * rng.standard_normal(a.sum())
        t[a] += dt
        alive &= ~(a & (x >= 0.0))
    tau, error = t.mean(), t.std() / math.sqrt(paths)
    return 1 / (2 * tau), error / tau / (2 * tau)


def bisect(f, low, high):
    for _ in range(60):
        mid = (low + high) / 2
        if f(low) * f(mid) <= 0:
            high = mid
        else:
            low = mid
    return (low + high) / 2


SIM_D = [0.15, 0.2, 0.3, 0.4, 0.5]
# (the simulations take most of the time; delete sim.json to run them again)
import json
cache = os.path.join(HERE, "sim.json")
if os.path.exists(cache):
    simulation = {float(k): tuple(v) for k, v in json.load(open(cache)).items()}
else:
    simulation = {D: simulate(D) for D in SIM_D}
    json.dump({str(k): v for k, v in simulation.items()}, open(cache, "w"))
ratio = lambda D: rate(D) / kramers(D)
d_min = min(np.linspace(0.04, 0.3, 261), key=ratio)
d_cross = bisect(lambda D: ratio(D) - 1.0, 0.15, 0.3)
# the leading correction: (r / r_K - 1) / D for small D
slopes = {D: (ratio(D) - 1) / D for D in (0.0025, 0.005, 0.0075)}
slope = np.polyfit(list(slopes), list(slopes.values()), 1)[1]  # extrapolated to D = 0
# convergence of the quadrature: halving the grids
grid_change = max(abs(rate(D, 300_001, 10_001) / rate(D) - 1) for D in (0.05, 0.1, 0.3))
err_c = lambda D: abs(kramers(D) * (1 - 1.5 * D) / rate(D) - 1)
scan = np.arange(0.004, 0.3, 0.002)
d_5 = next(D for D in scan if err_c(D) > 0.05)
d_1 = next(D for D in scan if err_c(D) > 0.01)
pulls = [abs(simulation[D][0] / rate(D) - 1) for D in SIM_D]

# ---------------------------------------------------------------- the figures (single column: 324 px)

W, H = 324, 200
FONT = 'font-family="TeX Gyre Termes, Times, serif"'


def axes(x0, x1, y0, y1, xticks, yticks, xlabel, ylabel, left=44, right=10, top=8, bottom=34, xfmt=str, yfmt=str):
    px = lambda x: left + (x - x0) / (x1 - x0) * (W - left - right)
    py = lambda y: H - bottom - (y - y0) / (y1 - y0) * (H - top - bottom)
    parts = [f'<rect x="{left}" y="{top}" width="{W - left - right}" height="{H - top - bottom}" fill="none" stroke="#000" stroke-width="0.8"/>']
    for x in xticks:
        parts.append(f'<line x1="{px(x):.1f}" y1="{H - bottom}" x2="{px(x):.1f}" y2="{H - bottom - 4}" stroke="#000" stroke-width="0.8"/>')
        parts.append(f'<text x="{px(x):.1f}" y="{H - bottom + 13}" font-size="10" text-anchor="middle" {FONT}>{xfmt(x)}</text>')
    for y in yticks:
        parts.append(f'<line x1="{left}" y1="{py(y):.1f}" x2="{left + 4}" y2="{py(y):.1f}" stroke="#000" stroke-width="0.8"/>')
        parts.append(f'<text x="{left - 5}" y="{py(y) + 3.5:.1f}" font-size="10" text-anchor="end" {FONT}>{yfmt(y)}</text>')
    parts.append(f'<text x="{(left + W - right) / 2:.1f}" y="{H - 5}" font-size="11" text-anchor="middle" font-style="italic" {FONT}>{xlabel}</text>')
    parts.append(f'<text x="11" y="{(top + H - bottom) / 2:.1f}" font-size="11" text-anchor="middle" font-style="italic" transform="rotate(-90 11 {(top + H - bottom) / 2:.1f})" {FONT}>{ylabel}</text>')
    return px, py, "".join(parts)


def polyline(points, **style):
    path = " ".join(f"{x:.1f},{y:.1f}" for x, y in points)
    attrs = " ".join(f'{k.replace("_", "-")}="{v}"' for k, v in style.items())
    return f'<polyline points="{path}" fill="none" {attrs}/>'


def figure_potential():
    px, py, frame = axes(-1.6, 1.6, -0.32, 0.48, [-1, 0, 1], [], "x", "U(x)", left=14, xfmt=lambda x: {-1: "−1", 0: "0", 1: "1"}[x])
    xs = np.linspace(-1.6, 1.6, 200)
    curve = polyline([(px(x), py(U(x))) for x in xs], stroke="#000", stroke_width="1.6")
    marks = "".join(f'<circle cx="{px(x):.1f}" cy="{py(U(x)):.1f}" r="3.2" fill="#000"/>' for x in (-1.0, 1.0))
    # the barrier height: U(0) - U(-1) = 1/4, a double arrow under the top of the barrier, where nothing
    # else is, with a dashed line that carries the level of the minimum over to it
    level = f'<line x1="{px(-1):.1f}" y1="{py(-0.25):.1f}" x2="{px(0):.1f}" y2="{py(-0.25):.1f}" stroke="#555" stroke-width="0.8" stroke-dasharray="3 2"/>'
    bx = px(0)
    height = (f'<line x1="{bx:.1f}" y1="{py(-0.25):.1f}" x2="{bx:.1f}" y2="{py(0.0):.1f}" stroke="#000" stroke-width="1"/>'
              f'<polygon points="{bx:.1f},{py(0.0):.1f} {bx - 2.5:.1f},{py(0.0) + 6:.1f} {bx + 2.5:.1f},{py(0.0) + 6:.1f}" fill="#000"/>'
              f'<polygon points="{bx:.1f},{py(-0.25):.1f} {bx - 2.5:.1f},{py(-0.25) - 6:.1f} {bx + 2.5:.1f},{py(-0.25) - 6:.1f}" fill="#000"/>'
              f'<text x="{bx + 7:.1f}" y="{py(-0.17) + 4:.1f}" font-size="10" {FONT}>ΔU = 1/4</text>')
    # x_a is above its minimum, inside the well; x_b above the top of the barrier
    labels = (f'<text x="{px(-1):.1f}" y="{py(-0.25) - 11:.1f}" font-size="11" text-anchor="middle" font-style="italic" {FONT}>x<tspan font-size="8" dy="2">a</tspan></text>'
              f'<text x="{px(0):.1f}" y="{py(0) - 7:.1f}" font-size="11" text-anchor="middle" font-style="italic" {FONT}>x<tspan font-size="8" dy="2">b</tspan></text>')
    return f'<svg viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" aria-label="The double well potential">{frame}{level}{curve}{marks}{height}{labels}</svg>'


def figure_rates():
    Ds = np.geomspace(0.04, 0.6, 70)
    exact = [rate(D) for D in Ds]
    px, py, frame = axes(0.0, 7.0, -4.2, -0.4, [0, 2, 4, 6], [-4, -3, -2, -1], "ΔU/D", '<tspan font-style="normal">log</tspan><tspan font-style="normal" font-size="8" dy="2">10</tspan><tspan dy="-2"> r</tspan>', xfmt=str, yfmt=lambda y: f"{y:.0f}".replace("-", "−"))
    x = lambda D: 1 / (4 * D)
    solid = polyline([(px(x(D)), py(math.log10(r))) for D, r in zip(Ds, exact)], stroke="#000", stroke_width="1.4")
    dashes = polyline([(px(x(D)), py(math.log10(kramers(D)))) for D in Ds], stroke="#000", stroke_width="1.2", stroke_dasharray="5 3")
    dots = "".join(f'<circle cx="{px(x(D)):.1f}" cy="{py(math.log10(simulation[D][0])):.1f}" r="3" fill="#fff" stroke="#000" stroke-width="1.1"/>' for D in SIM_D)
    key = (f'<line x1="{px(3.6):.1f}" y1="{py(-0.75):.1f}" x2="{px(4.5):.1f}" y2="{py(-0.75):.1f}" stroke="#000" stroke-width="1.4"/>'
           f'<text x="{px(4.65):.1f}" y="{py(-0.75) + 3.5:.1f}" font-size="10" {FONT}>exact</text>'
           f'<line x1="{px(3.6):.1f}" y1="{py(-1.1):.1f}" x2="{px(4.5):.1f}" y2="{py(-1.1):.1f}" stroke="#000" stroke-width="1.2" stroke-dasharray="5 3"/>'
           f'<text x="{px(4.65):.1f}" y="{py(-1.1) + 3.5:.1f}" font-size="10" {FONT}>Kramers</text>'
           f'<circle cx="{px(4.05):.1f}" cy="{py(-1.45):.1f}" r="3" fill="#fff" stroke="#000" stroke-width="1.1"/>'
           f'<text x="{px(4.65):.1f}" y="{py(-1.45) + 3.5:.1f}" font-size="10" {FONT}>simulation</text>')
    return f'<svg viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" aria-label="Escape rate against barrier height over noise strength">{frame}{solid}{dashes}{dots}{key}</svg>'


def figure_ratio():
    Ds = np.linspace(0.01, 0.5, 120)
    px, py, frame = axes(0.0, 0.5, 0.8, 1.5, [0, 0.1, 0.2, 0.3, 0.4, 0.5], [0.8, 1.0, 1.2, 1.4], "D", 'r / r<tspan font-size="8" dy="2">K</tspan>', xfmt=lambda x: f"{x:g}", yfmt=lambda y: f"{y:.1f}")
    one = f'<line x1="{px(0):.1f}" y1="{py(1):.1f}" x2="{px(0.5):.1f}" y2="{py(1):.1f}" stroke="#777" stroke-width="0.7" stroke-dasharray="2 2"/>'
    curve = polyline([(px(D), py(ratio(D))) for D in Ds], stroke="#000", stroke_width="1.4")
    line = polyline([(px(D), py(1 - 1.5 * D)) for D in np.linspace(0, 0.3, 40)], stroke="#000", stroke_width="1.1", stroke_dasharray="1.5 2.5")
    dots = "".join(f'<circle cx="{px(D):.1f}" cy="{py(simulation[D][0] / kramers(D)):.1f}" r="3" fill="#fff" stroke="#000" stroke-width="1.1"/>' for D in SIM_D)
    key = (f'<line x1="{px(0.05):.1f}" y1="{py(1.43):.1f}" x2="{px(0.1):.1f}" y2="{py(1.43):.1f}" stroke="#000" stroke-width="1.4"/>'
           f'<text x="{px(0.11):.1f}" y="{py(1.43) + 3.5:.1f}" font-size="10" {FONT}>exact</text>'
           f'<line x1="{px(0.05):.1f}" y1="{py(1.33):.1f}" x2="{px(0.1):.1f}" y2="{py(1.33):.1f}" stroke="#000" stroke-width="1.1" stroke-dasharray="1.5 2.5"/>'
           f'<text x="{px(0.11):.1f}" y="{py(1.33) + 3.5:.1f}" font-size="10" {FONT}>1 − 3D/2</text>'
           f'<circle cx="{px(0.075):.1f}" cy="{py(1.23):.1f}" r="3" fill="#fff" stroke="#000" stroke-width="1.1"/>'
           f'<text x="{px(0.11):.1f}" y="{py(1.23) + 3.5:.1f}" font-size="10" {FONT}>simulation</text>')
    return f'<svg viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" aria-label="Ratio of the exact rate to the Kramers rate">{frame}{one}{curve}{line}{dots}{key}</svg>'


# ---------------------------------------------------------------- MathML

_converter = math_core.LatexToMathML()


def tex(latex, display=False):
    """The MathML of a formula, from its LaTeX: `math-core` writes the markup, so that an equation
    is written in the notation that a physicist knows and not as MathML by hand.

    It targets MathML Core, the subset that browsers implement, so there is no `semantics` wrapper
    and no TeX annotation around the result."""
    return _converter.convert_with_local_state(latex, displaystyle=display)


# A negative space in front of the integral, as `\!` does in LaTeX, and the limits above and below it
# as `\limits` asks for. The engine sets the operator's own space on either side and does not take it
# away from the grown glyph, so the gap between the integral and what follows it is too wide by itself.
DINT = r"\!\int\limits"


def equation(latex):
    """A display equation: the `<math>` element of the LaTeX, as a block."""
    return tex(latex, display=True)


def symbol(latex):
    """An inline symbol or expression, as an inline `<math>` element."""
    return tex(latex)


EQ1 = equation(r"\frac{\mathrm{d}x}{\mathrm{d}t} = -U'(x) + \sqrt{2D}\,\xi(t)")
EQ2 = equation(r"U(x) = \frac{x^4}{4} - \frac{x^2}{2}")
EQ3 = equation(
    r"r_K = \frac{\sqrt{U''(x_a)|U''(x_b)|}}{2\pi}\,e^{-\Delta U/D}"
)
EQ3B = equation(r"r_K = \frac{\sqrt{2}}{2\pi}\,e^{-1/(4D)}")
EQ4 = equation(
    r"\tau(x_0) = \frac{1}{D}" + DINT + r"_{x_0}^{0}\mathrm{d}y\;e^{U(y)/D}"
    + DINT + r"_{-\infty}^{y}\mathrm{d}z\;e^{-U(z)/D}"
)
EQ5 = equation(r"r = \frac{1}{2\tau(-1)}")
EQ6 = equation(r"\frac{r}{r_K} = 1 - \frac{3}{2}D + O(D^2)")
EQ7 = equation(r"r_c = r_K\left(1 - \frac{3}{2}D\right)")
CORR = symbol(r"\langle \xi(t)\xi(t')\rangle = \delta(t-t')")

# The inline symbols of the prose, one `<math>` each.
M_U = symbol(r"U(x)")
M_D = symbol(r"D")
M_dU = symbol(r"\Delta U")
M_dU_D = symbol(r"\Delta U/D")
M_dU_eq = symbol(r"\Delta U = 1/4")
M_xa = symbol(r"x_a")
M_xb = symbol(r"x_b")
M_x0 = symbol(r"x_0")
M_r = symbol(r"r")
M_rK = symbol(r"r_K")
M_r_over_rK = symbol(r"r/r_K")
M_rc = symbol(r"r_c")
M_inf = symbol(r"\infty")
M_h = symbol(r"10^{-3}")
UPP = symbol(r"U''")
M_SIGN = symbol(r"-1")
M_PM1 = symbol(r"\pm 1")
M_TO_INF = symbol(r"\to \infty")
M_ARROW_0 = symbol(r"\to 0")
M_APPROX = symbol(r"\approx")
MINUS = symbol(r"-")
MINUS_3D_2 = symbol(r"-3D/2")
M_GRID_HI = symbol(r"6\times 10^{5}")
M_GRID_LO = symbol(r"2\times 10^{4}")
M_75_H = symbol(r"7.5\times 10^{-3}")
M_STEP = symbol(r"10^{-3}")
M_GRID_CHANGE = None  # filled in from the computed value below
M_ONE_MINUS_3D_2 = symbol(r"1-3D/2")

# ---------------------------------------------------------------- the table

def table_rows():
    rows = []
    for D in (0.05, 0.1, 0.15, 0.2, 0.3, 0.5):
        r, rk = rate(D), kramers(D)
        sim = f"{simulation[D][0]:.4f}" if D in simulation else "—"
        rows.append(f"<tr><td>{D:.2f}</td><td>{r:.4f}</td><td>{rk:.4f}</td><td>{r / rk:.3f}</td><td>{sim}</td></tr>")
    return "".join(rows)


def table2_rows():
    rows = []
    for D in (0.01, 0.02, 0.05, 0.1, 0.15):
        r, rk = rate(D), kramers(D)
        rows.append(f"<tr><td>{D:.2f}</td><td>{1 / (4 * D):.1f}</td><td>{100 * (rk / r - 1):+.1f}</td><td>{100 * (rk * (1 - 1.5 * D) / r - 1):+.1f}</td></tr>".replace("-", "−"))
    return "".join(rows)


# ---------------------------------------------------------------- the document

TEMPLATE = open(os.path.join(HERE, "template.html")).read()
numbers = {
    "FIG1": figure_potential(),
    "FIG2": figure_rates(),
    "FIG3": figure_ratio(),
    "TABLE": table_rows(),
    "EQ1": EQ1, "EQ2": EQ2, "EQ3": EQ3, "EQ3B": EQ3B, "EQ4": EQ4, "EQ5": EQ5, "EQ6": EQ6,
    "M_U": M_U, "M_D": M_D, "M_dU_D": M_dU_D, "M_dU_eq": M_dU_eq,
    "M_xa": M_xa, "M_xb": M_xb, "M_x0": M_x0, "M_r": M_r, "M_rK": M_rK,
    "M_r_over_rK": M_r_over_rK, "M_rc": M_rc, "M_inf": M_inf, "M_h": M_h,
    "M_dU": M_dU, "DU_04": "0.4", "SIM_STEP": M_STEP,
    "M_SIGN": M_SIGN, "M_PM1": M_PM1, "M_TO_INF": M_TO_INF, "M_ARROW_0": M_ARROW_0,
    "M_APPROX": M_APPROX, "MINUS": MINUS, "MINUS_3D_2": MINUS_3D_2,
    "M_GRID_HI": M_GRID_HI, "M_GRID_LO": M_GRID_LO, "M_75_H": M_75_H, 
    "M_ONE_MINUS_3D_2": M_ONE_MINUS_3D_2,
    "D_MIN": f"{d_min:.2f}", "R_MIN": f"{ratio(d_min):.3f}", "OVER_MAX": f"{100 * (1 / ratio(d_min) - 1):.0f}",
    "D_CROSS": f"{d_cross:.2f}", "R_HALF": f"{ratio(0.5):.2f}", "UNDER_HALF": f"{100 * (1 - 1 / ratio(0.5)):.0f}",
    "SLOPE": f"{slope:.2f}".replace("-", "−"),
        "SIM_AGREE": f"{100 * max(pulls):.0f}",
    "DU_OVER_D_LO": f"{1 / (4 * 0.6):.1f}",
    "DU_D_MIN": f"{1 / (4 * d_min):.1f}", "DU_D_CROSS": f"{1 / (4 * d_cross):.1f}",
    "EQ7": EQ7, "CORR": CORR, "UPP": UPP, "TABLE2": table2_rows(), "D_5": f"{d_5:.2f}", "D_1": f"{d_1:.3f}".rstrip("0"),
}
# The grid change is a computed number, but it is set as a formula: it was the last piece of maths in
# the prose that was written as HTML ("2×10<sup>−11</sup>") and not as MathML.
_mantissa, _exponent = (r"%.0e" % grid_change).split("e")
numbers["M_GRID_CHANGE"] = symbol(r"%s\times 10^{%d}" % (_mantissa, int(_exponent)))

for name, value in numbers.items():
    TEMPLATE = TEMPLATE.replace(f"@@{name}@@", value)

# `\(…\)` in the template is a piece of maths: it goes through the same converter, so that no part of
# the letter is left as HTML text in the middle of a formula.
TEMPLATE = re.sub(r"\\\((.*?)\\\)", lambda m: symbol(m.group(1)), TEMPLATE, flags=re.S)

open(os.path.join(HERE, "index.html"), "w").write(TEMPLATE)
print({k: v for k, v in numbers.items() if len(v) < 40})
