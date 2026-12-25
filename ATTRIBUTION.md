# Attribution

The initial SPICECraft kernel comes from the MIT-licensed rs-SPICE `spice-core` Engine at
revision `6d6d7076ba8501e5128a4f6b70c768c87d5f097b`, copyright (c) 2026 SPICE Contributors.
The source snapshot includes the parser, native netlist and assembler, circuit and device
implementation, solvers, analysis and Engine APIs, CSV and raw result exporters, and their
tests and Rust examples. The original copyright and permission notice are in [LICENSE](LICENSE).

## Model values of the 2N3904 and the 2N3906

Tests use the values under "Spice Model" on page 2 of two data sheets of Fairchild
Semiconductor, both Rev A of 2001:

| Data sheet | SHA-256 of the PDF |
| --- | --- |
| [2N3904 / MMBT3904 / PZT3904, NPN General Purpose Amplifier](https://ece-classes.usc.edu/ee459/library/datasheets/2N3904.pdf) | `39b20929e3d2d854604cfed0c12a54eb44afba411972beb79507aab64186ef6a` |
| [2N3906 / MMBT3906 / PZT3906, PNP General Purpose Amplifier](https://ece-classes.usc.edu/ee459/library/datasheets/2N3906.pdf) | `0173a9cdd84dfe57e6894aafc68cd39f22727c339dc14b0c341a3e9c5bedc0fe` |

The files [2n3904.cir](spice-core/tests/common/2n3904.cir) and
[2n3906.cir](spice-core/tests/common/2n3906.cir) have all 27 values of each data sheet as
printed. Some tests use the library card of the 2N3904, which has `Ise=6.734f` where the data
sheet prints `Ise=6.734`. It is known here only from a copy with the note "Fairchild pid=23
case=TO92" in [course notes of 2017](https://upload.wikimedia.org/wikiversity/en/2/21/Topo.4.A.Spice.20170810.pdf)
(SHA-256 `58d620f80ee1b0a0fac4aca7e767111f83914b80b2d1601f29425859eafc7e91`).

No licence statement for the model values was found. They are not claimed under the MIT
licence of this repository.
