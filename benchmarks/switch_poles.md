# Fast dynamics after a switch transition

The [threshold study](switch_events.md) locates the instant of a conductance
change. A circuit with a very small RC time constant can still ring
numerically when the integrator returns to its normal step size. A switched
100 fF capacitor on a 1 V supply previously peaked at 1.818 V.
The new adaptive restart resolved its rise with a peak absolute error of
48 µV on this fixture.

## Reproduce

Use Python 3.10 or later. The baseline already locates the switch edge.
The candidate adds the bounded restart. The script can also check a
single build by omitting `--baseline`.

```sh
git worktree add --detach ../pole-before 68839460781df974b4b6e783c1b520a752550ccf
git worktree add --detach ../pole-after b490886da939c3e7c6c7e143c4e795346944a853
(cd ../pole-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../pole-after && cargo build --release --locked --bin spicecraft --target-dir target)
python3 -B benchmarks/switch_poles.py \
  --baseline ../pole-before/target/release/spicecraft \
  --binary ../pole-after/target/release/spicecraft
```

## Method

[switch_poles.py](switch_poles.py) drives the gate with a 200 ns linear
ramp. The switch closes at 0.525 V on a rising gate, or opens at 0.475 V
on a falling gate. The exact crossing is 105 ns in either direction. The
charging and discharging circuits use the same resistances and exponential
solution as the [threshold study](switch_events.md#reference-and-error-limits)
with a 1 V supply and variable capacitance. The time constant after the
edge ranges from about 100 fs to 100 ps. The run ends 10 ps after crossing.

Check every saved voltage and report the maximum error against the exact
solution. Excursion measures the largest voltage outside the interval
between the old and new equilibria. Limits are 1 mV on error and 0.1 mV
on excursion. Allow up to 3,000 total attempts with default settings.
The separate 1 fs run allows 12,000 attempts since the last 10 ps alone
can contain 10,000 such steps. Both runs use an initial step of 2 ns.

## Results

| Switch | C (fF) | Build | Minimum | Peak error (mV) | Excursion (mV) | Accepted | Rejected |
| --- | ---: | --- | --- | ---: | ---: | ---: | ---: |
| close | 100 | baseline | 2 ps | 818.058180 | 818.058178 | 821 | 20 |
| close | 100 | candidate | 2 ps | 0.047681 | 0.000000 | 1107 | 20 |
| close | 100 | candidate | 1 fs | 0.047681 | 0.000033 | 1445 | 20 |
| close | 1000 | baseline | 2 ps | 135.333628 | 0.005000 | 820 | 20 |
| close | 1000 | candidate | 2 ps | 0.035973 | 0.000000 | 1112 | 20 |
| close | 1000 | candidate | 1 fs | 0.005682 | 0.000000 | 3646 | 20 |
| close | 10000 | baseline | 2 ps | 1.231440 | 0.000000 | 821 | 20 |
| close | 10000 | candidate | 2 ps | 0.009460 | 0.000000 | 1079 | 20 |
| close | 10000 | candidate | 1 fs | 0.000477 | 0.000000 | 5292 | 20 |
| close | 100000 | baseline | 2 ps | 0.002973 | 0.000000 | 821 | 20 |
| close | 100000 | candidate | 2 ps | 0.000048 | 0.000000 | 1043 | 20 |
| close | 100000 | candidate | 1 fs | 0.000048 | 0.000000 | 1495 | 20 |
| open | 100 | baseline | 2 ps | 408.477099 | 408.477098 | 1019 | 20 |
| open | 100 | candidate | 2 ps | 0.185751 | 0.000000 | 1231 | 20 |
| open | 100 | candidate | 1 fs | 0.185751 | 0.000025 | 1533 | 20 |
| open | 1000 | baseline | 2 ps | 67.654964 | 0.000000 | 1018 | 20 |
| open | 1000 | candidate | 2 ps | 0.018575 | 0.000000 | 1259 | 20 |
| open | 1000 | candidate | 1 fs | 0.018575 | 0.000000 | 3373 | 20 |
| open | 10000 | baseline | 2 ps | 0.615089 | 0.000000 | 1019 | 20 |
| open | 10000 | candidate | 2 ps | 0.004230 | 0.000000 | 1227 | 20 |
| open | 10000 | candidate | 1 fs | 0.001858 | 0.000000 | 3258 | 20 |
| open | 100000 | baseline | 2 ps | 0.001340 | 0.000000 | 1019 | 20 |
| open | 100000 | candidate | 2 ps | 0.000186 | 0.000000 | 1190 | 20 |
| open | 100000 | candidate | 1 fs | 0.000186 | 0.000000 | 1389 | 20 |

## Cost and limits

The 100 fF closing case needed 286 extra accepted intervals at default
settings. Frequent switching can consume the 100,000-step run budget.
An isolated, stationary passive network can terminate the restart early.
For a separate grounded 1 kΩ and 100 pF load and a switch driven by
`PULSE(0 1 250n 0 0 500n 1u)`, both builds produced identical CSV over
500 µs with 27,459 accepted intervals and 453 rejections. Roundoff in
a biased network can prevent this shortcut.

The accuracy figures apply to these inputs and sample times. An edge can
fall elsewhere in its final bracket on a different grid. The recovery
window uses elapsed time and a finite step budget. It cannot guarantee
a bound on local error or resolve an arbitrarily fast pole. Repeat a
study with finer settings and check peak errors as well as endpoints.
