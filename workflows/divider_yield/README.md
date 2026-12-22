# Estimate voltage-divider yield

The [divider](divider.cir) produces a nominal 5 V from a 10 V supply and
two 1 kΩ resistors. How often does the output stay at or below 5.1 V when
the supply and both resistors vary independently by up to ±5%?

Use Python 3.8 or later and a SPICECraft CLI with seeded Monte Carlo
support. Run from the repository root.

```sh
cargo build --locked --release --bin spicecraft
python3 workflows/divider_yield/divider_yield.py --workers 1
python3 workflows/divider_yield/divider_yield.py --workers 4
```

Both runs should print the same result.

```text
Verified 1024 trials with seed 42 and ±5% variation
Yield   70.61%  (723/1024 at or below 5.1 V)
V(out)  4.555141 to 5.456263 V
```

Use `--binary PATH` for an existing executable. Change the study with
`--runs`, `--seed`, `--tolerance` (a fraction) and `--upper-limit` (volts).
The percentage estimates yield under the assumed uniform variation.
A low output still passes this one-sided test.

The [client](divider_yield.py) runs the CLI in strict mode and requires a
successful exit. It checks the CSV header, trial count, order, seed, tolerance,
limit and every pass flag. It independently walks the SplitMix64 sequence
in deck order, applying `1 + tolerance × (2u − 1)` to Vin, Rup and Rdown.
It compares each signed voltage with
`(Vin / Rup) / (1 / Rup + 1 / Rdown + 1e-12)` including the 1 pS shunt.
Changing the deck or component order requires updating this calculation.
Failures exit nonzero and suppress the summary.

Run the client tests without a simulator using
`python3 -B -m unittest discover -s workflows/divider_yield`.
