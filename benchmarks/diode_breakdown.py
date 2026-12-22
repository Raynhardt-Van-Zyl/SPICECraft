#!/usr/bin/env python3
"""Check an empirical reverse-diode model against ngspice 44.2. See diode_breakdown.md."""

import argparse
import math
import os
import subprocess
from dataclasses import dataclass, replace

# Inferred from |I|/g at 27 °C. SPICECraft uses the exact SI constants instead.
K_OVER_Q = 8.6173303372172e-5
GMIN = 1e-18
OMEGA = math.tau * 1000


@dataclass(frozen=True)
class Case:
    name: str
    drive: float = 5.1  # Positive voltage on the cathode side.
    load: float = 0.
    bv: float | None = 5.1
    ibv: float | None = 1e-3
    sat: float = 1e-14
    n: float = 1.
    nbv: float | None = None
    rs: float = 0.
    temp: float = 27.
    tnom: float = 27.
    tcv: float = 0.
    area: float = 1.
    mult: float = 1.
    tt: float = 0.


CASES = (
    Case("clamp", 10., 1000.),
    Case("dialect", 10., 1000., bv=5., sat=1e-12),
    Case("direct"),
    Case("below_BV", 5.05),
    Case("above_BV", 5.15),
    Case("RS10", rs=10.),
    Case("RS100", rs=100.),
    Case("default_IBV", ibv=None),
    Case("IBV_only", bv=None),
    Case("N1.5", n=1.5),
    Case("NBV2", n=1.5, nbv=2.),
    Case("large_IS", sat=1e-6),
    Case("large_IS_N2", sat=1e-6, n=2.),
    Case("before_knee", 4.925, sat=1e-6),
    Case("past_knee", 4.93, sat=1e-6),
    Case("weak_IBV", sat=1e-6, ibv=1e-4),
    Case("weak_past_BV", 5.11, sat=1e-6, ibv=1e-4),
    Case("low_BV_before", 0.075, bv=0.5),
    Case("low_BV_after", 0.08, bv=0.5),
    Case("cold", sat=1e-9, tnom=35., temp=-40.),
    Case("hot", sat=1e-9, tnom=35., temp=100.),
    Case("TCV", tcv=0.001, temp=100.),
    Case("area", sat=1e-6, area=2.),
    Case("parallel", sat=1e-6, mult=2.),
    Case("scaled", rs=10., area=2., mult=3.),
    Case("TT", tt=1e-6),
)


def deck(c):
    terminal = "out" if c.load else "src"
    resistor = f"R1 src out {c.load}" if c.load else ""
    params = dict(IS=c.sat, N=c.n, BV=c.bv, IBV=c.ibv, NBV=c.nbv,
                  RS=c.rs, TNOM=c.tnom, TCV=c.tcv, TT=c.tt)
    model = " ".join(f"{k}={v}" for k, v in params.items() if v is not None)
    return f"""* Reverse diode {c.name}
V1 src 0 DC {c.drive} AC 1
{resistor}
D1 0 {terminal} DZ AREA={c.area} M={c.mult}
.model DZ D({model})
.temp {c.temp}
.options reltol=1e-12 abstol=1e-18 vntol=1e-13 gmin={GMIN}
.control
set numdgt=17
op
let terminal = v({terminal})
let supply = i(v1)
print terminal supply @d1[vd] @d1[id] @d1[gd]
ac lin 1 1000 1000
let yin = -i(v1)
print yin
quit
.endc
.end
"""


def measure(binary, c):
    result = subprocess.run([binary, "-n", "-b"], input=deck(c), text=True,
                            capture_output=True, timeout=10, check=True)
    fields = dict(line.split(" = ", 1) for line in result.stdout.splitlines() if " = " in line)
    try:
        real, imag = map(float, fields["yin"].split(","))
        y = complex(real, imag)
        v, supply, vj, i, g = (float(fields[key]) for key in
                               ("terminal", "supply", "@d1[vd]", "@d1[id]", "@d1[gd]"))
    except (KeyError, ValueError) as exc:
        raise ValueError(f"{c.name} failed\n{result.stdout}\n{result.stderr}") from exc
    check(c, "KCL", supply, i)
    check(c, "load drop", v, c.drive + i * c.load)
    check(c, "RS drop", -v, vj + i * c.rs / (c.area * c.mult))
    return v, vj, i, g, y


def check(c, name, actual, expected, tolerance=1e-8):
    if not math.isfinite(actual) or not math.isclose(
        actual, expected, rel_tol=tolerance, abs_tol=1e-20
    ):
        raise ValueError(f"{c.name} {name} measured {actual}, expected {expected}")


def predict(c, vj):
    """Evaluate at the measured internal voltage, independently checking both drops."""
    t = K_OVER_Q * (c.temp + 273.15)
    tn = K_OVER_Q * (c.tnom + 273.15)
    s = c.sat * c.area * math.exp((3 * math.log(t / tn) + 1.11 * (1 / tn - 1 / t)) / c.n)
    b = (c.nbv or c.n) * t
    knee = math.inf
    if c.bv is not None:
        bv = c.bv - c.tcv * (c.temp - c.tnom)
        ratio = (c.ibv or 1e-3) / s
        knee = bv
        if ratio > bv / t:
            lo, hi = bv - b * math.log1p(ratio), bv
            for _ in range(60):
                x = (lo + hi) / 2
                if x - bv + b * math.log1p(ratio - x / t) > 0:
                    hi = x
                else:
                    lo = x
            knee = (lo + hi) / 2
    if vj >= -3 * c.n * t:
        current = s * math.expm1(vj / (c.n * t))
        slope = (current + s) / (c.n * t)
    elif -vj <= math.nextafter(knee, math.inf):
        # Python and ngspice parse 5.1 one ulp apart at exact equality.
        tail = (3 * c.n * t / (-vj * math.e)) ** 3
        current, slope = -s * (1 - tail), -3 * s * tail / vj
    else:
        current = -s * math.exp((-vj - knee) / b)
        slope = -current / b
    return c.mult * (current + GMIN * vj), c.mult * (slope + GMIN)


def derivatives(binary, case, g):
    # Perturb signed terminal voltage, the negative of the source voltage.
    h = 2e-4
    samples = [measure(binary, replace(case, drive=case.drive - k * h))[-1].real
               for k in (-2, -1, 0, 1, 2)]
    p, q, r, s, t = samples
    second = (p - 8 * q + 8 * s - t) / (12 * h)
    third = (-p + 16 * q - 30 * r + 16 * s - t) / (12 * h * h)
    b = K_OVER_Q * (case.temp + 273.15)
    a = 1 / (1 + case.rs * g)
    check(case, "second derivative", second, -g * a**3 / b, 2e-6)
    check(case, "third derivative", third, g * a**4 * (3 * a - 2) / b**2, 2e-6)
    return second, third


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ngspice", default=os.environ.get("NGSPICE", "ngspice"))
    parser.add_argument("--deck", choices=[c.name for c in CASES], help="print one input and exit")
    args = parser.parse_args()
    if args.deck:
        print(deck(next(c for c in CASES if c.name == args.deck)), end="")
        return

    version = subprocess.check_output([args.ngspice, "-v"], text=True, timeout=10)
    if "ngspice-44.2 " not in version:
        raise ValueError(f"expected ngspice 44.2, got {version}")
    rows = ["case,Vc_V,Vj_V,Id_A,gj_S,Yin_real_S,Yin_imag_S,I2_A_per_V2,I3_A_per_V3"]
    for c in CASES:
        v, vj, i, g, y = measure(args.ngspice, c)
        current, slope = predict(c, vj)
        check(c, "I", i, current)
        check(c, "g", g, slope)
        yj = complex(slope, OMEGA * c.tt * slope)
        expected = yj / (1 + (c.load + c.rs / (c.area * c.mult)) * yj)
        check(c, "real Y", y.real, expected.real)
        check(c, "imag Y", y.imag, expected.imag)
        values = [v, vj, i, g, y.real, y.imag]
        if c.name in ("direct", "RS10", "RS100"):
            values.extend(derivatives(args.ngspice, c, g))
        fields = [f"{x:.12g}" for x in values]
        rows.append(",".join([c.name] + fields + [""] * (8 - len(fields))))
    print("\n".join(rows))


if __name__ == "__main__":
    main()
