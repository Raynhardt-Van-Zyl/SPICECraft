# Attribution

The initial SPICECraft kernel comes from the MIT-licensed rs-SPICE `spice-core` Engine at
revision `6d6d7076ba8501e5128a4f6b70c768c87d5f097b`, copyright (c) 2026 SPICE Contributors.
The source snapshot includes the parser, native netlist and assembler, circuit and device
implementation, solvers, analysis and Engine APIs, CSV and raw result exporters, and their
tests and Rust examples. The original copyright and permission notice are in [LICENSE](LICENSE).

The 20 decks in [scripts/external](scripts/external) are unchanged files of other authors under
their own licenses. [EXTERNAL.md](EXTERNAL.md#the-decks) names the author, the source and the
license of each one, and each folder has the text of its license. The
[three macromodels in the tests](EXTERNAL.md#macromodels-in-the-tests) are our own work under the
license of this repository.
