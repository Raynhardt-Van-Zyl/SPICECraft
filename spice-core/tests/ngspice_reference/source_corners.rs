use super::{compare_measures_within, AnalysisKind};

/// Ramps into storage without a series resistance between them. Its current
/// or voltage has to change at once at every corner. The jump of a `PWL`
/// source is missing here because ngspice 44.2 itself rings after it. The mean
/// and RMS join the samples on both sides of a corner by a straight line, so
/// the pulses need short steps.
#[test]
#[ignore = "requires ngspice"]
fn storage_follows_source_ramps() {
    let decks = [
        (
            "* 1 GV/s ramp into a capacitor\nV1 a 0 PULSE(0 1 1u 1n 1n 1 2)\n\
             C1 a 0 1u\nR1 a 0 1\n.tran 1u 200u\n",
            "I(V1) FROM=10u TO=200u",
        ),
        (
            "* Pulses into a capacitor\nV1 a 0 PULSE(0 5 0 100n 100n 5u 10u)\n\
             C1 a 0 1n\nR1 a 0 1k\n.tran 1n 20u 0 1n\n",
            "I(V1) FROM=0 TO=20u",
        ),
        (
            "* Current ramps into an inductor\nI1 0 a PWL(0 0 1u 1m 3u 1m 4u -1m 10u -1m)\n\
             L1 a b 1m\nR1 b 0 1k\n.tran 1n 10u 0 1n\n",
            "V(a) FROM=0 TO=10u",
        ),
    ];
    for (deck, window) in decks {
        let queries = ["AVG", "RMS", "MIN", "MAX"].map(|kind| format!("{kind} {window}"));
        compare_measures_within(
            deck,
            AnalysisKind::Tran,
            queries.each_ref().map(String::as_str),
            5e-3,
        );
    }
}
