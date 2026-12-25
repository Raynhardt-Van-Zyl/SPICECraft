# Decks from other people

These 20 circuits show how SPICECraft treats decks that nobody of this project wrote or tuned.
[`external_check.py`](scripts/external_check.py) gives each one to SPICECraft and compares the
results with ngspice 44.2. The aim is an honest picture, so decks that fail stay in the set.

## The decks

| Kind | Deck | Circuit | Author | License |
|---|---|---|---|---|
| Amplifier | [rca3040](scripts/external/rca3040) | RCA 3040 wideband amplifier, 11 bipolar transistors | [University of California, Berkeley](https://ptolemy.berkeley.edu/projects/embedded/pubs/downloads/spice/spice3f5.tar.gz) | Berkeley |
| Amplifier | [mosamp2](scripts/external/mosamp2) | NMOS operational amplifier with 27 level 2 transistors as a follower | [University of California, Berkeley](https://ptolemy.berkeley.edu/projects/embedded/pubs/downloads/spice/spice3f5.tar.gz) | Berkeley |
| Amplifier | [class_ab](scripts/external/class_ab) | Class AB audio stage with driver, two bias diodes and an 8 ohm load | [Leonardo Araujo dos Santos](https://github.com/leonardoaraujosantos/learning_ngspice/blob/83590b91e0fc9922b74099d50218076960d8da60/circuits/04_amplificadores/classe_ab_push_pull.cir) | MIT |
| Amplifier | [inverting_amp](scripts/external/inverting_amp) | Inverting operational amplifier with a gain of 10 | [Yuval Levental](https://github.com/ylevental/eda-portfolio/blob/a5642e03fba9554d089cd59820a2d6307c9c458e/qucs-s-opamp-amplifier/inverting_amp.cir) | MIT |
| Filter | [sallen_key](scripts/external/sallen_key) | Sallen-Key low-pass filter of second order, 1 kHz | [X3lyz3](https://github.com/X3lyz3/embedded-engineering-handbook/blob/7bd671cd9ae91941816acd73b04cc6f54488f39e/simulations/sallen_key_lpf_1khz.cir) | CC0-1.0 |
| Filter | [butterworth](scripts/external/butterworth) | LC ladder low-pass filter of fourth order, 1 kHz | [Liguha](https://github.com/Liguha/Python-WDF/blob/26888a945f810f1e39d8faa52b13ca8f79550164/benchmark/simulation/spice_circuits/butterworth_lowpass_4.cir) | MIT |
| Filter | [twin_t](scripts/external/twin_t) | Twin-T notch filter, 1 kHz | [Liguha](https://github.com/Liguha/Python-WDF/blob/26888a945f810f1e39d8faa52b13ca8f79550164/benchmark/simulation/spice_circuits/twin_t_notch.cir) | MIT |
| Filter | [kick_drum](scripts/external/kick_drum) | Bridged-T filter that rings after a step, as in a drum machine | [Harnesser](https://github.com/Harnesser/tiny-spice-rs/blob/50e98fd7da028ec8525b476721211a7566725cfc/ngspice/drum-machine/kick_drum.spi) | Unlicense |
| Power | [buck_load_step](scripts/external/buck_load_step) | Buck converter, 28 V to 5 V, with a load step from 0.3 A to 3 A | [Lakshan Divakar](https://github.com/Lakshan-D/spacecraft-buck-converter/blob/f5ffd2f332e02cdea1c761027ab57454b35eaa59/spice/buck_load_step.cir) | MIT |
| Power | [flyback](scripts/external/flyback) | Flyback converter from 24 V with coupled inductors | [Luiz Carlos Gili and Pulsim contributors](https://github.com/lgili/Pulsim/blob/e292ab0cc8460c5c8c651b5f77416ffc38fb8f8a/benchmarks/spice/ngspice/flyback_converter.cir) | MIT |
| Power | [half_wave_rectifier](scripts/external/half_wave_rectifier) | Half-wave rectifier with a resistive load, 100 V and 50 Hz | [Gobal Krishnan V](https://github.com/engineer-e/Design-and-Simulation-of-Power-Conversion/blob/42f93ff1a3c23fe51170aa3a6503db09fa375a1c/half_wave_rectifier/code_arrangement_form1/half_wave_rectifier.cir) | BSD-3-Clause |
| Power | [triac_dimmer](scripts/external/triac_dimmer) | Phase dimmer for 120 V mains with DIAC and TRIAC models | [IPrometheusI](https://github.com/IPrometheusI/Dimmer/blob/632ddb3c891562cc9963710fd258427f289bf9cb/Simulaciones/ngspice/dimmer_original.cir) | CC-BY-4.0 |
| Sensor | [thermistor_transmitter](scripts/external/thermistor_transmitter) | 4-20 mA transmitter for a thermistor with regulator, amplifiers and 5 bipolar transistors | [Control System Integrators LLC](https://github.com/ControlSystemIntegrators/Therm_temp_4_20_xmtr/blob/56893f00feb0b1ebdfe9aa8de1cef05631a4554e/sim/device_level.cir) | MIT |
| Sensor | [photodiode_pixel](scripts/external/photodiode_pixel) | Pixel of a camera with photodiode, reset switch and JFET follower | [Tom Sander](https://github.com/TechnicToms/pushbroom-camera/blob/33abc1c7217784512ae9313abe325ee110c341d6/sim/pixel_3t.cir) | MIT |
| Sensor | [thermocouple_frontend](scripts/external/thermocouple_frontend) | Amplifiers for a thermocouple and a photodiode with operational amplifier macromodels | [Roshan Wang](https://github.com/spinnyballs/Tessera/blob/1763a0ddaa767d17f27d55a7cc008a9c7c3e718b/docs/designs/dual-fan-demo/dual_fan_frontend_ac.cir) | CC-BY-4.0 |
| Sensor | [pt1000_settling](scripts/external/pt1000_settling) | Input filter of a PT1000 probe that settles after the bias is on | [Resident-X](https://github.com/Resident-X/brew-state/blob/1738096312f54a256c1a6989ad78493b1e614ee5/hardware/sunbeam-em7000/main-board/circuit-proof/E_pt_settling.cir) | MIT |
| Oscillator | [colpitts](scripts/external/colpitts) | Colpitts oscillator with one bipolar transistor, about 1 MHz | [Leonardo Araujo dos Santos](https://github.com/leonardoaraujosantos/learning_ngspice/blob/83590b91e0fc9922b74099d50218076960d8da60/circuits/03_osciladores/colpitts_bc548.cir) | MIT |
| Oscillator | [timer_555](scripts/external/timer_555) | Astable 555 timer with a behavioral model and an LED, 1.4 Hz | [Yuval Levental](https://github.com/ylevental/eda-portfolio/blob/a5642e03fba9554d089cd59820a2d6307c9c458e/librepcb-555-timer/555_astable.cir) | MIT |
| Oscillator | [relaxation_oscillator](scripts/external/relaxation_oscillator) | Relaxation oscillator with one comparator for a class D amplifier | [MaxonXOXO](https://github.com/MaxonXOXO/Class-D-amp/blob/690c616b762abb8b3059d5b50335576425520327/simulations/stage9_relaxation_osc.cir) | MIT |
| Oscillator | [plasma_relaxation](scripts/external/plasma_relaxation) | Relaxation oscillator with a resistance that falls when the voltage breaks down | [Alex Lindsay and Carly Anderson](https://github.com/lindsayad/ngspiceInputFiles/blob/56f259a0674438549905fc8d79c118add4ce69eb/myRC.cir) | CC0-1.0 |

Each folder holds the original files and the license of their source.
[`decks.json`](scripts/external/decks.json) records the address with the commit, the retrieval
date, the author, the license and the SHA-256 of each file. No file was changed. Two license
files were not copied from the folder of the deck: the Berkeley notice comes from the
[download page](https://ptolemy.berkeley.edu/projects/embedded/pubs/downloads/spice/index.htm)
of Spice3, and Tessera names CC BY 4.0 for its `docs` folder without the text of the license.

### How they were chosen

The 20 decks were chosen by kind of circuit, four of each kind, before SPICECraft ran on any of
them. The person who chose knew the list of supported features, but did not use it: no deck was
taken or left because of a feature. The candidates came from searches of public repositories.
A deck had to

- have a license that permits copies in this MIT repository, read at the source
- be a complete circuit in the author's own text, without a model from a manufacturer
- run in ngspice 44.2 without a change of the circuit.

At most two decks come from one source. Eleven of them are from 2025 or 2026 and small. So the
set says more about decks that people write today than about large industrial circuits.

`relaxation_oscillator` is written for LTspice. ngspice reads its `if()` function only with the
setting `ngbehavior=ltpsa`, which the script gives for this deck.
`plasma_relaxation` belongs to the oscillators by its circuit, but with the values in the file
it settles at 7 V in ngspice.

## The limits

The limits were written on 2026-12-25 02:08 UTC, before the first run of SPICECraft on these decks.
A result agrees if every measurement of the deck is within its limit.

| Measurement | Allowed difference from ngspice | Reason |
|---|---|---|
| Bias and DC sweep | 0.1% of the value plus 100 µV | `RELTOL` is 0.001 by default in both programs |
| AC gain | 0.5% of the value plus 1e−6 of the largest gain of the signal | 0.1 mV of bias changes a transconductance by 0.4%. The second part is for deep notches |
| AC phase | 0.3° | 0.5% of a complex value is 0.29° |
| Transient value, mean, RMS, maximum and minimum | 1% of the largest voltage of the signal | Several times `RELTOL`, because errors of time steps add up |
| Peak-to-peak value | 2% of itself | Two extreme values, each with 1% |
| Time of an event | 1% of the time since the start of the window | A crossing moves with the error of the voltage |
| Frequency of an oscillator | 0.5% | The trapezoidal rule makes a period 0.13% too long with 50 steps in a period |

SPICECraft runs with the analysis card of the deck and its default settings. The ngspice value
comes from a finer run: `RELTOL=1e-5`, `ABSTOL=1e-14`, `VNTOL=1e-8`, `CHGTOL=1e-16`, and a
transient step that is at most as long as in the deck. Half of that step changes no value by more
than 1% of its limit, except in `relaxation_oscillator` (3%) and `triac_dimmer` (21%).

With its default settings, ngspice itself misses the limits in two decks. In `colpitts` the step
of the deck allows only 10 points in a period: ngspice gives 1.26 MHz, and 1.09 MHz with fine
steps. In `rca3040` it gives a swing of 2.98 V instead of 3.25 V.
