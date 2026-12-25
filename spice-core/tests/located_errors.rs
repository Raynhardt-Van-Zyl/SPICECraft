//! Every import error names the source, the line and the wrong field.
use spice_core::{
    analysis::{MonteCarloAnalysis, TransientStepCounts},
    engine::{AnalysisRequest, SimulationSession},
    export::{write_ac_probe_csv, write_transient_csv_with_counts, write_transient_probe_csv},
    parser::IncludeSources,
    SpicError,
};
use std::{collections::BTreeSet, fs, path::Path};

const DECK: &str = "bench.cir";

fn message(error: SpicError) -> String {
    match error {
        SpicError::Parse(message)
        | SpicError::Circuit(message)
        | SpicError::Analysis(message)
        | SpicError::NodeNotFound(message) => message,
        other => other.to_string(),
    }
}

/// Import and run a deck in one mode. The default mode has no includes.
fn failure(deck: &str, strict: bool) -> Option<SpicError> {
    let session = match strict {
        true => SimulationSession::from_netlist_strict(deck, DECK),
        false => SimulationSession::from_netlist_named(deck, DECK),
    };
    let run = |mut session: SimulationSession| session.run(AnalysisRequest::Infer);
    session.and_then(run).err()
}

/// Both modes refuse the deck at the same line.
fn refused(deck: &str) -> [String; 2] {
    [true, false].map(|strict| {
        let error = failure(deck, strict).unwrap_or_else(|| panic!("{strict} runs\n{deck}"));
        message(error)
    })
}

fn line_of<'a>(message: &'a str, source: &str) -> Option<(usize, &'a str)> {
    let rest = message.strip_prefix(source)?.strip_prefix(':')?;
    let (line, detail) = rest.split_once(": ")?;
    Some((line.parse().ok()?, detail))
}

/// The names in a text, without numbers.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.starts_with(|c: char| c.is_ascii_alphabetic()))
}

#[test]
fn the_wrong_field_is_named_with_its_line() {
    let base = "* t\nV1 a 0 1\nR9 a 0 1k\n";
    for (cards, line, detail) in [
        // The coil is at fault, not the K card that names it.
        (
            "L1 0 1m\nL2 a 0 1m\nK1 L1 L2 .9",
            4,
            "'L1' expects at least 4 fields, got 3",
        ),
        (
            "L1 a 0 1m\nL2 0 1m\nK1 L1 L2 .9",
            5,
            "'L2' expects at least 4 fields, got 3",
        ),
        // The examples of the report.
        (
            "R1 a 0 1,000",
            4,
            "invalid passive value '1,000' for 'R1': expected a finite scalar or parameter \
             expression",
        ),
        (
            ".param p=2 q={p * r}",
            4,
            "invalid .PARAM q='{p * r}': unknown global parameter 'R'",
        ),
        (
            ".tran 10m",
            4,
            ".TRAN requires a time step and stop time in '.tran 10m'",
        ),
        (
            "E1 b 0 a 0 foo\nR1 b 0 1",
            4,
            "invalid gain 'foo' for 'E1': unknown global parameter 'FOO'",
        ),
        (
            ".subckt s p\nR1 p 0 1\n.ends\nX1 a 0 s",
            7,
            "subcircuit 's' instance 'X1' expects 1 pins, got 2",
        ),
        // A field on a continuation line has the line of its own.
        (
            "R1 a 0\n* note\n+ 1,000",
            6,
            "invalid passive value '1,000' for 'R1': expected a finite scalar or parameter \
             expression",
        ),
        (
            ".param p=2 q={p *\n+ r}",
            5,
            "invalid .PARAM q='{p * r}': unknown global parameter 'R'",
        ),
        (
            ".tran 1u\n+ -1m",
            5,
            ".TRAN step and stop time must be positive, got a stop of '-1m'",
        ),
        (
            ".ac dec\n+ 2.5\n+ 1 10",
            5,
            ".AC requires a positive integer point count, got '2.5'",
        ),
        (
            ".noise V(a) V1 dec 1 10\n+ 0.5",
            5,
            "invalid .NOISE frequency bounds, got a stop of '0.5'",
        ),
        (
            ".temp\n+ -300",
            5,
            ".TEMP '-300' must be finite and above absolute zero",
        ),
        (".ic V(a)=1\n+ V(q)=2", 5, "unknown .IC node 'q'"),
        (
            "D1 a 0 Dx\n.model Dx D(N=2 IS=1p\n+ BV=1 IBV=1n\n+ IS=-1p)",
            7,
            "invalid diode parameters in model 'Dx' for 'D1' (BV=1, IBV=0.000000001, NBV=2), \
             check IS=-0.000000000001",
        ),
        ("R1 a 0", 4, "'R1' expects at least 4 fields, got 3"),
        // These cards only fail when the analysis runs.
        (".dc Vq 0 1\n+ 1", 4, "DC target 'Vq' not found"),
        (".tf V(q)\n+ V1", 4, "Node 'q' not found"),
        (
            "H1 h 0\n+ Vq 1\nR1 h 0 1",
            5,
            "controlled source 'H1' references unknown branch 'VQ'",
        ),
        (
            ".param r=1\nR1 a 0 {r}\n.step param r 1\n+ 2 1,0",
            7,
            ".STEP increment must be a finite, representable decimal literal with at most 1024 \
             bytes, got '1,0'",
        ),
        // Node and value are spelled alike, but only the value is wrong.
        (
            "R1 foo 0\n+ foo",
            5,
            "invalid passive value 'foo' for 'R1': unknown global parameter 'FOO'",
        ),
        (".ic V(a)=1\n.ic V(q)=2", 5, "unknown .IC node 'q'"),
        (
            "R1 a 0\n+ '1/0'",
            5,
            "invalid passive value ''1/0'' for 'R1': constant expression has no finite value",
        ),
        // A comment line is no card of the definition.
        (
            "X1 a s\n.subckt s p\n; note\nR1 p 0 1\nR2 p 0 foo\n.ends",
            8,
            ".SUBCKT s: component 'X1.R2': Parse error: invalid passive value 'foo' for 'R2': \
             unknown global parameter 'FOO'",
        ),
        // The definition ends before the card.
        (
            ".subckt s p\nR1 p 0 1\n.ends\nR1 a 0 1,000",
            7,
            "invalid passive value '1,000' for 'R1': expected a finite scalar or parameter \
             expression",
        ),
        (
            ".subckt s p\nR1 p 0 1\n.ende\n.tran 1u",
            7,
            ".TRAN requires a time step and stop time in '.tran 1u'",
        ),
        // No call uses this definition.
        (
            ".subckt s p\nR2 p 0 1\nR1 (p 0 1\n.ends",
            6,
            ".SUBCKT s: invalid field '(p' on 'R1', write nodes as 'a b', '(a b)' or 'a,b' and \
             then a space",
        ),
        (
            "X1 a s\n.subckt s p\nR1 p 0 1\nB1 q 0 V=1+\n+ V(zz)\n.ends",
            8,
            ".SUBCKT s: behavioral source 'X1.B1': voltage reference V(X1.zz) names an unknown \
             node",
        ),
        // Several parameters of one model are wrong.
        (
            "D1 a 0 Dx\n.model Dx D(RS=-1 N=2\n+ IS=-1)",
            6,
            "invalid diode parameters in model 'Dx' for 'D1', check IS=-1 and RS=-1",
        ),
        (
            "Q1 a a 0 Qx\n.model Qx NPN(BF=-1\n+ CJE=-1)",
            6,
            "BJT CJE must be finite and nonnegative in model 'QX', check BF=-1 and CJE=-1",
        ),
        // A node of the instance X1 has the same name.
        (
            "X1 a s\n.subckt s p\nR1 p b 1\nR2 b 0 1\n.ends\nR1 a\n+ X1.b 1k",
            10,
            "subcircuit node name 'X1.b' collides with a top-level node",
        ),
        (
            "E1 c 0 a\n+ x1.B 2\nR1 c 0 1\nX1 a s\n.subckt s p\nR1 p b 1\nR2 b 0 1\n.ends",
            5,
            "subcircuit node name 'x1.B' collides with a top-level node",
        ),
        (
            "X1 a s\nX2\n+ X1.b s\n.subckt s p\nR1 p b 1\nR2 b 0 1\n.ends",
            6,
            "subcircuit node name 'X1.b' collides with a top-level node",
        ),
        (
            ".step temp 50\n+ -300 -50",
            5,
            ".STEP TEMP '-300' must be finite and above absolute zero",
        ),
        (
            ".step temp\n+ -300 50 25",
            5,
            ".STEP TEMP '-300' must be finite and above absolute zero",
        ),
        (
            ".step temp list 50\n+ -300",
            5,
            ".STEP TEMP '-300' must be finite and above absolute zero",
        ),
    ] {
        for message in refused(&format!("{base}{cards}\n.end\n")) {
            assert_eq!(message, format!("{DECK}:{line}: {detail}"), "{cards}");
        }
    }
}

/// The two modes have different texts for these.
#[test]
fn the_second_of_two_equal_names_is_reported() {
    let base = "* t\nV1 a 0 1\nR9 a 0 1k\n";
    for (cards, line, name) in [
        (
            "X1 a s r=1\n+ r=1\n.subckt s p r=1\nR1 p 0 {r}\n.ends",
            5,
            "'r' is set twice",
        ),
        // The local model makes the import read the parameters early.
        (
            "X1 a s\n.subckt s p\n.param q=1\n+ q=2\nD1 p 0 Dx\n.model Dx D(N=1)\n.ends",
            7,
            "is declared twice",
        ),
        (
            "X1 a s\n.subckt s p\nR1 p 0 1\n.ends\n.subckt s p\nR1 p 0 1\n.ends",
            8,
            "'s'",
        ),
        ("D1 a 0 Dx\n.model Dx D(N=1)\n.model Dx D(IS=-1)", 6, "'Dx'"),
    ] {
        for message in refused(&format!("{base}{cards}\n.end\n")) {
            assert!(
                message.starts_with(&format!("{DECK}:{line}: ")) && message.contains(name),
                "{message}\n{cards}"
            );
        }
    }

    // Strict import refuses the missing model before.
    let short = format!("{base}D1 a 0\n");
    assert_eq!(
        message(failure(&short, false).unwrap()),
        "bench.cir:4: 'D1' expects at least 4 fields, got 3"
    );
}

/// Some fields are only wrong for the result of a run.
#[test]
fn a_report_or_analysis_that_fails_names_its_card() {
    let base = "* t\nV1 a 0 SIN(0 1 1k) AC 1\nR9 a b 1k\nC9 b 0 1n\n";
    for (cards, line, detail) in [
        (".tran 10u 2m\n.four 1k V(q)", 6, "'q'"),
        (
            ".tran 10u 100u\n.four 1k V(b)",
            6,
            "Fourier analysis requires at least one complete fundamental cycle in '.four 1k V(b)'",
        ),
        (
            ".tran 10u 2m\n.meas tran x max V(b)\n.meas tran y max V(b)\n+ from=1 to=2",
            8,
            "FROM=1 and TO=2 must define an increasing interval within the recorded interval [0, \
             0.002] in '.meas tran y max V(b) from=1 to=2'",
        ),
        (
            ".tran 10u 2m\n.meas tran x max V(b)\n.meas tran x min V(b)",
            7,
            "duplicate .MEAS name 'x'",
        ),
        (
            ".tran 10u 2m\n.meas tran x max V(b)\n.meas tran x max V(b)",
            7,
            "duplicate .MEAS name 'x'",
        ),
        (
            ".tran 10u 2m\n.meas tran x max V(b)\n.meas ac y max V(b)",
            7,
            ".MEAS 'y' does not match the selected analysis",
        ),
        (
            ".ac dec 1 1 10\n.meas ac x when\n+ VDB(b)=-9",
            7,
            "WHEN VDB(b)=-9 CROSS=1 not found in the recorded interval",
        ),
        (
            ".ac dec 1 1 10\n.meas ac x max VDB(b)\n.meas ac y max\n+ VDB(q)",
            8,
            "'q'",
        ),
        // The run has no better name for the fault than its own card.
        (
            ".dc temp 0 -300 -300",
            5,
            "temperature must be finite and above absolute zero (-273.15 °C) in '.dc temp 0 \
             -300 -300'",
        ),
        (
            ".tran 1u 1k",
            5,
            "transient sine V1 cannot be resolved within the 100000 step limit. Shorten the run, \
             or raise the limit with --tran-max-steps (in Rust with \
             SimulationSession::set_transient_max_steps)",
        ),
        // The device has the wrong value, not the analysis that found it.
        (
            ".tran 10u 2m uic\nC1 a 0 1n\n+ IC=3",
            6,
            "inconsistent .TRAN UIC voltage for 'C1': expected 3 V, got 0 V",
        ),
    ] {
        for message in refused(&format!("{base}{cards}\n.end\n")) {
            assert_eq!(message, format!("{DECK}:{line}: {detail}"), "{cards}");
        }
    }

    // The default mode has its own model for a missing one, but cannot sweep it.
    let deck = "V1 a 0 1\nR1 a 0 {r}\nD1 a 0\n+ DY\n.param r=1\n.step param r 1 2 1\n";
    assert_eq!(
        message(failure(deck, false).unwrap()),
        "bench.cir:4: parameter sweep requires a declared .MODEL for 'DY'"
    );
    // The parameter is at fault, not the device or the other card with its name.
    for (cards, line, detail) in [
        (
            ".param q={1/r1}\n.step param r1 1 -1 -1",
            4,
            "parameter sweep .PARAM 'Q' has no finite result at R1=0",
        ),
        (
            ".param\n.step param r1 1 2 1",
            4,
            "parameter sweep requires a value in each .PARAM declaration in '.param'",
        ),
    ] {
        for message in refused(&format!("V1 a 0 1\n.param r1=1\nR1 a 0 {{r1}}\n{cards}\n")) {
            assert_eq!(message, format!("{DECK}:{line}: {detail}"));
        }
    }
    // The model card is at fault, not the device that uses it.
    let deck = "V1 a 0 1\nD1 a 0 Dx\n.model Dx D(IS=1p\n+ N={1/r})\n.param r=1\n\
                .step param r 1 -1 -1\n";
    for message in refused(deck) {
        assert_eq!(
            message,
            "bench.cir:4: parameter sweep .MODEL 'Dx' parameter 'N' has no finite result"
        );
    }
}

/// The card at fault starts with `>`. The other cards are right, but many of
/// them contain the same names: a node or a parameter can have the name of a
/// device, and reports, start voltages and sweeps name both.
const RUN_FAILURES: &[(&str, &str)] = &[
    // A device refers to a missing one.
    (
        "'H1' references unknown branch",
        "V1 a 0 1\n>H1 b 0 VX 1\nR1 b 0 1\n.tran 1u 1m\n.meas tran x max I(H1)\n\
         .meas tran y max V(b)\n.ic V(b)=0",
    ),
    (
        "'H1' references unknown branch",
        "V1 a 0 1\n.ac dec 1 1 10\n.meas ac x max VM(H1)\n>H1 H1 0 VX 1\nR1 H1 0 1",
    ),
    (
        "'H1' references unknown branch",
        "V1 a 0 1\n>H1 b 0 VX 1\nR1 b 0 1\n.ic V(b)=1\n.op",
    ),
    (
        "'F1' references unknown branch",
        "V1 a 0 1\n.tf V(F1) V1\n>F1 F1 0 VX 1\nR1 F1 a 1",
    ),
    (
        "'F1' references unknown branch",
        "V1 a 0 1\n.param f1=1\n.step param f1 1 2 1\n>F1 b 0 VX 1\nR1 b a {f1}",
    ),
    (
        "'W1' references unknown sense branch",
        "V1 a 0 1\nR1 a b 1\n>W1 b 0 R1 Sx\n.model Sx CSW(IT=1 RON=1)\n.tran 1u 1m\n\
         .meas tran x max V(b)\n.meas tran y max I(W1)",
    ),
    (
        "'B1': non-affine",
        "V1 a 0 1\n>B1 b 0 V=V(a)*V(a)\nR1 b 0 1\n.tran 1u 1m\n.meas tran x max I(B1)",
    ),
    (
        "'B1': voltage reference V(q)",
        "V1 a 0 1\n>B1 b 0 V=V(q)\nR1 b 0 1\n.dc V1 0 1 1\n.meas dc x max I(B1)",
    ),
    (
        "'B1': current reference I(Vq)",
        "V1 a 0 1\nR1 b 0 1\n>B1 b 0 V=I(Vq)\n.tran 1u 1m\n.four 1k V(b)",
    ),
    (
        "'X1.H1' requires",
        "V1 a 0 1\nX1 b s\nR1 b 0 1\n.tran 1u 1m\n.meas tran x max I(X1.H1)\n.subckt s p\n\
         >H1 p 0 VX 1\n.ends",
    ),
    // Start voltages.
    (
        "expected 2 V, got 1 V",
        "V1 a 0 1\nR1 a b 1k\nC1 b 0 1n\n.meas tran x max V(a)\n.tran 1u 1m\n>.ic V(a)=2",
    ),
    (
        "expected 2 V, got 1 V",
        "V1 a 0 1\nR1 a b 1k\nC1 b 0 1n\n.ic V(a)=1\n.tran 1u 1m\n>.ic V(b)=0 V(A)=2",
    ),
    (
        "expected 2 V, got 1 V",
        "V1 a 0 1\nR1 a b 1k\nC1 b 0 1n\n.tran 1u 1m\n.ic V(a)=1 V(b)=0\n>+ V(a)=2",
    ),
    (
        "invalid .IC",
        "V1 a 0 1\nR1 a 0 1k\n.ic V(0)=0\n>.ic V(0)=1",
    ),
    (
        "UIC voltage for 'C1'",
        "V1 C1 0 1\n>C1 C1 0 1n IC=3\n.tran 1u 1m uic\n.meas tran x max V(C1)\n.ic V(C1)=1",
    ),
    // The request is wrong, not the device that it names.
    (
        "must be an independent",
        "V1 a 0 1\nR1 a C1 1\nC1 C1 0 1n\n.ic V(C1)=0\n>.dc C1 0 1 1\n.meas dc x max V(C1)",
    ),
    (
        "'Vq' not found",
        "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n>.dc Vq 0 1 1\n.meas dc x max I(V1)",
    ),
    (
        "element 'R1'",
        "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n>.dc R1 0 1 1\n.meas dc x max I(V1)",
    ),
    (
        "resistor 'R1'",
        "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n>.dc V1 0 1 1 R1 -1 1 1",
    ),
    ("'R1'", "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n>.tf V(b) R1"),
    ("'R1'", "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n>.tf I(R1) V1"),
    (
        "'q'",
        "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n.ic V(b)=0\n>.tf V(b,q) V1",
    ),
    (
        "'R1'",
        "V1 a 0 AC 1\nR1 a b 1\nR2 b 0 1\n>.noise V(b) R1 dec 1 1 10",
    ),
    (
        "'q'",
        "V1 a 0 AC 1\nR1 a b 1\nR2 b 0 1\n>.noise V(q) V1 dec 1 1 10",
    ),
    (
        "'q'",
        "V1 a 0 AC 1\nR1 a b 1\nR2 b 0 1\n>.noise V(b,q) V1 dec 1 1 10",
    ),
    ("'q'", "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n>.sens V(q)"),
    ("'R1'", "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n>.sens I(R1)"),
    ("'q'", "V1 a 0 1\nR1 a b 1\nR2 b 0 1\n>.pz a 0 q 0 vol pz"),
    // The missing node has the name of a device.
    ("'R1'", "V1 a 0 1\nR1 a 0 1\n>.tf V(R1) V1"),
    ("'R1'", "V1 a 0 AC 1\nR1 a 0 1\n>.noise V(R1) V1 dec 1 1 10"),
    ("'R1'", "V1 a 0 1\nR1 a 0 1\n>.sens V(R1)"),
    (".SENS requires one", "Vsense a 0 1\nR1 a 0 1\n>.sens foo"),
    // The output node of an analysis has the name of the device at fault.
    (
        "resistor 'R1'",
        "V1 a 0 AC 1\n>R1 a R1 -1\nR2 R1 0 3\n.noise V(R1) V1 dec 1 1 10",
    ),
    (
        "source 'B1'",
        "V1 a 0 1\nR1 a B1 1\n>B1 B1 0 V=V(a)*V(a)\n.pz a 0 B1 0 vol pz",
    ),
    (
        "source 'B1'",
        "V1 a 0 1 DISTOF1 1\nR1 a B1 1\n>B1 B1 0 I=V(a)*V(a)\n.disto dec 1 1 10\n\
         .print disto V(B1)",
    ),
    (
        "'q'",
        "V1 a 0 1 DISTOF1 1\nR1 a 0 1\n.disto dec 1 1 10\n>.print disto V(q)",
    ),
    (
        "distortion reference",
        "V1 a 0 1 DISTOF1 1\nR1 a 0 1\nR2 r2 0 1\n.disto dec 1 1 10\n>.print disto V(r2)",
    ),
    // Without a .PRINT card the reference is the node 'out'.
    (
        "distortion reference",
        "R1 out 0 1\nV1 a 0 1 DISTOF1 1\nR3 a 0 1\n>.disto dec 1 1 10",
    ),
    (
        "Non-finite transfer result",
        "V1 a 0 0\nR3 a 0 1\nG1 R1 0 a 0 1.5e296\nG2 0 R2 a 0 1.5e296\nR1 R1 0 1e200\n\
         R2 R2 0 1e200\n>.tf V(R1,R2) V1",
    ),
    // The analysis asks for too many steps.
    (
        "sine V1",
        "V1 V1 0 SIN(0 1 1k)\nR1 V1 0 1\n.ic V(V1)=0\n.temp 30\n>.tran 1u 1k\n\
         .meas tran x max I(V1)",
    ),
    (
        "pulse V1",
        "V1 V1 0 PULSE(0 1 0 1n 1n 1u 2u)\nR1 V1 0 1\n.ic V(V1)=0\n>.tran 1u 1k\n\
         .four 1k V(V1)",
    ),
    // Temperatures.
    (
        "absolute zero",
        "V1 a 0 1\nD1 a 0 Dx\n.model Dx D(N=1)\n.temp 30\n.meas dc x max I(V1)\n\
         >.dc temp -280 0 280",
    ),
    (
        "absolute zero",
        "V1 a 0 1\nD1 a 0 Dx\n.model Dx D(N=1)\n>.temp -300\n.op",
    ),
    // The device is at fault, even if it only fails at the temperature.
    (
        "resistor 'R1' of 0.0",
        "V1 a 0 1\n>R1 a b 0\nR2 b 0 1\n.temp 27\n.op",
    ),
    (
        "resistor 'R1' of 0.0",
        "V1 a 0 1\n.temp 27\nR2 b 0 1\n>R1 a b 0\n.tran 1u 1m\n.meas tran x max I(R1)",
    ),
    (
        "resistor 'R1' of 0.0",
        "V1 a 0 AC 1\n>R1 a b {x}\nR2 b 0 1\n.param x=0\n.temp 27\n.ac dec 1 1 10",
    ),
    (
        "resistor 'R1' of 0.0",
        "V1 a 0 1\n>R1 a b 0\nR2 b 0 1\n.step temp 0 50 50",
    ),
    (
        "resistor 'R1' of 1e-320",
        "V1 a 0 1\n>R1 a b 1e-320\nR2 b 0 1\n.dc temp 0 50 50\n.meas dc x max V(b)",
    ),
    (
        "resistor 'X1.R1' of 0.0",
        "V1 a 0 1\nR1 a 0 1\nX1 a s\n.temp 27\n.op\n.subckt s p\n>R1 p 0 0\n.ends",
    ),
    (
        "same sign at 100",
        "V1 a 0 1\n>R1 a b 1 TC=-.02\nR2 b 0 1\n.temp 100\n.op",
    ),
    (
        "same sign at 100",
        "V1 a 0 1\n>R1 a b 1 TC=-.02\nR2 b 0 1\n.step temp 0 100 50",
    ),
    (
        "same sign at 100",
        "V1 a 0 1\n>R1 a b 1 TC=-.02\nR2 b 0 1\n.dc temp 0 100 50",
    ),
    (
        "same sign at",
        "V1 a 0 1\n>R1 a 0 1 TC=-.02\n.param t=1\n.temp {t}\n.step param t 0 100 50",
    ),
    (
        "for 'D1'",
        "V1 a 0 1\n>D1 a 0 Dx\n.model Dx D(N=1)\n.temp -272\n.op",
    ),
    (
        "'D1' model out of range at -272",
        "V1 a 0 1\n>D1 a 0 Dx\n.model Dx D(N=1)\n.ic V(a)=0\n.step temp -272 0 272",
    ),
    (
        "'D1' model out of range at -272",
        "V1 a 0 1\n>D1 a 0 Dx\n.model Dx D(N=1)\n.dc V1 0 1 1 temp -272 0 272",
    ),
    (
        "'D1' model out of range at -272",
        "V1 a 0 1\n>D1 a 0 Dx\n.model Dx D(N=1)\n.dc temp -272 0 272 V1 0 1 1",
    ),
    // A name can contain an apostrophe, and another device its first part.
    (
        "source 'B1'': non-affine",
        "V1 a 0 1\nB1 b 0 I=V(b)\nR1 b 0 1\n>B1' c 0 I=V(c)*V(c)\nR2 c 0 1",
    ),
    (
        "source 'B1': non-affine",
        "V1 a 0 1\n>B1 b 0 I=V(b)*V(b)\nR1 b 0 1\nB1' c 0 I=V(c)\nR2 c 0 1",
    ),
    (
        "UIC voltage for 'C1''",
        "V1 a 0 1\nC1 a 0 1n IC=1\n>C1' a 0 1n IC=3\n.tran 1u 1m uic",
    ),
    (
        "'F1'' references unknown",
        "V1 a 0 1\nF1 b 0 V1 1\nR1 b 0 1\n>F1' b 0 VX 1\n.op",
    ),
    (
        "'R1'' of 0.0",
        "V1 a 0 1\nR1 a b 1\n>R1' b 0 0\n.temp 30\n.op",
    ),
    (
        "'H'1' references unknown",
        "V1 a 0 1\nH b 0 V1 1\nR1 b 0 1\n>H'1 c 0 VX 1\nR2 c 0 1\n.op",
    ),
    // One name starts with another one and a dot.
    (
        "source 'B1.2': non-affine",
        "V1 a 0 1\n>B1.2 b 0 V=V(a)*V(a)\nR1 b c 1\nB1 c 0 V=V(a)",
    ),
    (
        "source 'B1.2': non-affine",
        "V1 a 0 1\nB1 c 0 V=V(a)\n>B1.2 b 0 V=V(a)*V(a)\nR1 b c 1",
    ),
    (
        ".TEMP",
        "V1 a 0 1\nR1 a 0 {t+400}\n.param t=1\n>.temp {t}\n.step param t 1 -300 -301",
    ),
    // Sweeps of a parameter with the name of a device.
    (
        "'R1': resistance",
        "V1 a 0 1\n.param r1=1\n>R1 a 0 {r1}\n.step param r1 1 0 -1\n.ic V(a)=0",
    ),
    (
        "source 'I1'",
        "V1 a 0 1\n.param v1=1\nR1 a 0 {v1}\nR2 b 0 1\n>I1 b 0 {v1} AC 1\n.step param v1 1 2 1",
    ),
    (
        "'R1' is not declared",
        "V1 a 0 1\n.param q=1\nR1 a 0 {q}\n>.step param R1 1 2 1",
    ),
    (
        "'R1' is not used",
        "V1 a 0 1\n.param r1=1\nR1 a 0 1\n>.step param R1 1 2 1",
    ),
    (
        "repeated .PARAM 'R'",
        "V1 a 0 1\n.param r=1k\n.param s=1\n>.param r=2k\nR1 a 0 {r}\n.step param r 1 2 1",
    ),
    (
        "found '.TRAN'",
        "V1 a 0 1\n.param r=1k\nR1 a 0 {r}\n>.tran 1u 1m\n.step param r 1 2 1",
    ),
    (
        "increment must advance",
        "V1 a 0 1\n.param r=1k\nR1 a 0 {r}\n.op\n>.step param r 1 2 -1",
    ),
    (
        "only one .STEP",
        "V1 a 0 1\n.param r=1k\nR1 a 0 {r}\n.step param r 1 2 1\n>.step param r 1 3 1",
    ),
    (
        "only one .STEP",
        "V1 a 0 1\nR1 a 0 1\n.step temp 1 2 1\n>.step temp 1 3 1",
    ),
    (
        "supports DC",
        "V1 a 0 1\nR1 a 0 1\n.tran 1u 1m\n>.step temp 1 3 1",
    ),
    (
        "only one .STEP",
        "V1 a 0 1\nR1 a 0 1\n.step V1 1 2 1\n>.step temp 1 3 1",
    ),
    (
        "unsupported .STEP",
        "V1 a 0 1\nR1 a 0 1\n.op\n>.step V1 1 3 1",
    ),
    // Reports.
    (
        "current for 'r1' at sample",
        "V1 a 0 1\nR1 a 0 1\n.tran 1u 1m\n.meas tran y max V(a)\n>.meas tran x max I(R1)",
    ),
    (
        "current for 'r1' at sample",
        "V1 a 0 1\nR1 a 0 1\n.dc V1 0 1 1\n.meas dc y max I(V1)\n>.meas dc x find I(R1) at=1",
    ),
    (
        "current for 'r1' at AC sample",
        "V1 a 0 AC 1\nR1 a 0 1\n.ac dec 1 1 10\n.meas ac y max VM(a)\n>.meas ac x max IM(R1)",
    ),
    (
        "'q'",
        "V1 a 0 1\nR1 a 0 1\n.tran 1u 1m\n.meas tran y max V(a)\n>.meas tran x max V(a,q)",
    ),
    (
        "one .FOUR",
        "V1 a 0 1\nR1 a 0 1\n.tran 1u 1m\n.four 1k V(a)\n>.four 1k V(a)",
    ),
    (
        "one .TRAN",
        "V1 a 0 1\nR1 a 0 1\n.dc V1 0 1 1\n>.four 1k V(a)",
    ),
    (
        "cannot combine",
        "V1 a 0 1\nR1 a 0 1\n.tran 1u 1m\n.four 1k V(a)\n>.meas tran x max V(a)",
    ),
    (
        ".MEAS requires one",
        "V1 a 0 1\nR1 a 0 1\n.tf V(a) V1\n>.meas tran x max V(a)",
    ),
    (
        "'b'",
        "V1 a 0 1\nR1 a 0 1\n.tran 1u 1m\n.ic V(a)=1\n>.four 1k V(b)",
    ),
];

#[test]
fn an_innocent_card_with_the_same_name_is_not_blamed() {
    let mut wrong = String::new();
    for (text, cards) in RUN_FAILURES {
        let line = 2 + cards
            .lines()
            .position(|card| card.starts_with('>'))
            .unwrap();
        let deck = format!("* t\n{}\n.end\n", cards.replacen('>', "", 1));
        for strict in [true, false] {
            let found = failure(&deck, strict).map_or("no error".into(), message);
            if line_of(&found, DECK).map(|(line, _)| line) != Some(line) || !found.contains(text) {
                wrong += &format!("expected line {line} and '{text}', got '{found}'\n{deck}\n");
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Then only the text of the error helps.
#[test]
fn an_error_that_leads_to_no_single_card_has_no_line() {
    // The default mode accepts two devices with one name.
    let deck = "V1 a 0 1\nC1 a 0 1n IC=1\nC1 a 0 1n IC=3\n.tran 1u 1m uic\n";
    assert_eq!(
        message(failure(deck, false).unwrap()),
        "inconsistent .TRAN UIC voltage for 'C1': expected 3 V, got 1 V"
    );
    // Here the second one is too many.
    let deck = "V1 a 0 1\nV1 b 0 1\nR1 a b 1\n.op\n";
    assert_eq!(
        message(failure(deck, false).unwrap()),
        "bench.cir:2: ambiguous branch current for duplicate device 'V1'"
    );
    // The deck is right, but not the circuit that it became.
    let deck = "V1 a 0 1\nC1 a 0 1n IC=1\n.tran 1u 1m uic\n";
    let mut session = SimulationSession::from_netlist_strict(deck, DECK).unwrap();
    let mut other = SimulationSession::from_netlist("C1 a 0 1n IC=3\n").unwrap();
    let elements = session.circuit_mut().elements_mut();
    elements.append(other.circuit_mut().elements_mut());
    assert_eq!(
        message(session.run(AnalysisRequest::Infer).err().unwrap()),
        "inconsistent .TRAN UIC voltage for 'C1': expected 3 V, got 1 V"
    );
}

/// A named deck gets the list of further refused cards too.
#[test]
fn every_refused_card_of_one_name_is_listed_after_the_first() {
    let deck = "V1 a 0 1\nT1 a 0 b 0 50 1n\nR1 b 0 1\n.subckt s a b\nT1 a 0 b 0 50 1n\n.ends\n";
    assert_eq!(
        message(failure(deck, false).unwrap()),
        "bench.cir:2: 'T1': transmission lines (T and O cards) are not supported (lines 2 and 5)"
    );
}

#[test]
fn a_reached_step_limit_is_at_the_analysis_card() {
    let deck = "V1 a 0 1\nR1 a 0 1\n.ic V(a)=1\n.temp 30\n.tran 1u 1m\n.meas tran x max I(V1)\n";
    let mut session = SimulationSession::from_netlist_strict(deck, DECK).unwrap();
    session.set_transient_max_steps(Some(3)).unwrap();
    let error = message(session.run(AnalysisRequest::Infer).err().unwrap());
    assert!(
        error.starts_with("bench.cir:5: transient reached the 3 step limit"),
        "{error}"
    );
}

/// The study has no card. Its node and options are not in the deck.
#[test]
fn a_monte_carlo_study_names_the_device_but_not_for_a_wrong_request() {
    let failed_with = |cards: &str, node: &str, runs: usize, tolerance: f64| {
        let deck = format!("V1 a 0 1\nR1 a b 1\nR2 b 0 1\n{cards}\n.op\n");
        let mut session = SimulationSession::from_netlist_strict(&deck, DECK).unwrap();
        let study = MonteCarloAnalysis::new()
            .with_runs(runs)
            .with_tolerance(tolerance);
        let result = session.run_seeded_monte_carlo(&study, node, None, 1);
        message(result.err().unwrap())
    };
    let failed = |cards: &str, node: &str, runs: usize| failed_with(cards, node, runs, 0.);
    assert_eq!(
        failed("H1 c 0 VX 1", "b", 2),
        "bench.cir:4: controlled source 'H1' references unknown branch 'VX'"
    );
    assert_eq!(failed("", "R1", 2), "R1");
    assert_eq!(
        failed("", "b", 0),
        "Monte Carlo analysis requires at least one run"
    );
    assert_eq!(
        failed("R3 b 0 0", "b", 2),
        "bench.cir:4: zero trial resistance for element 'R3'"
    );
    // The tolerance is a fraction. With 5 the values are wrong, not the devices.
    let error = failed_with("", "b", 200, 5.);
    assert!(
        error.starts_with("trial value reverses the sign of resistor 'R"),
        "{error}"
    );
}

/// Only the first resistor is wrong. Its name leads to two cards.
#[test]
fn a_device_with_a_repeated_name_gives_no_line_at_a_temperature() {
    let deck = "V1 a 0 1\nR1 a b 0\nR1 b c 1\nR2 c 0 1\n.temp 27\n.op\n";
    let error = message(failure(deck, false).unwrap());
    assert!(
        error.starts_with("bench.cir: resistor 'R1' of 0.0 Ω"),
        "{error}"
    );
}

/// The writers with probes run the analysis card on their own.
#[test]
fn a_probe_writer_names_the_card_but_not_for_a_wrong_probe() {
    let failed = |cards: &str, probe: &str| {
        let deck = format!("V1 a 0 1\nC1 a 0 1n\n+ IC=3\n{cards}\n");
        let session = SimulationSession::from_netlist_strict(&deck, DECK).unwrap();
        let mut output = Vec::new();
        let result = match (cards.starts_with(".ac"), probe) {
            (true, _) => write_ac_probe_csv(&mut output, &session, &[probe]),
            (false, "") => {
                let mut counts = TransientStepCounts::default();
                write_transient_csv_with_counts(&mut output, &session, &mut counts)
            }
            (false, _) => write_transient_probe_csv(&mut output, &session, &[probe]),
        };
        result.unwrap_err().to_string()
    };
    // Without a probe the whole table is written.
    for probe in ["V(a)", ""] {
        assert_eq!(
            failed(".tran 1u 1m uic", probe),
            "Analysis error: bench.cir:2: inconsistent .TRAN UIC voltage for 'C1': \
             expected 3 V, got 1 V"
        );
    }
    // Without an AC source the node is at 0 V. The probe is not in the deck.
    assert_eq!(
        failed(".ac dec 1 1 10", "VDB(a)"),
        "Analysis error: zero voltage has no finite dB level or defined phase at AC sample 0"
    );
}

#[test]
fn a_deck_without_devices_is_named() {
    for message in refused("* t\n.op\n.end\n") {
        assert_eq!(message, "bench.cir: netlist contains no components");
    }
    let error = SimulationSession::from_netlist("* t\n.op\n").err().unwrap();
    assert_eq!(message(error), "netlist contains no components");
}

#[test]
fn a_definition_names_the_instance_that_failed() {
    let deck = "* t
V1 a 0 1
X1 a outer v=0
.subckt outer p v=1
R1 p 0 1k
X2 p
+ inner v={v}
.ends
.subckt inner p v=1
.param w={1/v}
R1 p 0
+ {w}
D1 p 0 Dx
.model Dx D(N=2
+ IS={v})
F1 0 p Vsense 1
Vsense p 0 0
.ends
";
    for (from, to, expected) in [
        (
            "",
            "",
            "10: .SUBCKT inner: subcircuit instance 'X1.X2': invalid parameter W='{1/v}'",
        ),
        (
            ".param w={1/v}",
            ".param w=1",
            "15: .SUBCKT inner: invalid diode parameters in model 'Dx' for 'X1.X2.D1', check IS=0",
        ),
        (
            "v={v}",
            "u={v}",
            "7: .SUBCKT outer: subcircuit 'inner' has no parameter 'u'",
        ),
        (
            "p\n+ inner",
            "p 0\n+ inner",
            "7: .SUBCKT outer: subcircuit 'inner' instance 'X1.X2' expects 1 pins, got 2",
        ),
        ("outer v=0", "outer v=0 p", "3: invalid parameter v='0 p'"),
        (
            "outer v=0\n",
            "outer v=1 0 0\n",
            "3: invalid parameter v='1 0 0'",
        ),
        (
            "outer p v=1",
            "outer p\n+ p v=1",
            "3: subcircuit 'outer' instance 'X1' expects 2 pins, got 1",
        ),
    ] {
        let deck = deck.replacen(from, to, 1);
        for message in refused(&deck) {
            // The default mode also names the call.
            let message = message.replace("subcircuit instance 'X1': ", "").replace(
                "subcircuit instance 'X1.X2': subcircuit 'i",
                "subcircuit 'i",
            );
            let expected = expected.to_string();
            assert!(
                message.starts_with(&format!("{DECK}:{expected}")),
                "{message}\n{expected}"
            );
        }
    }

    // A message without the path gets it at the end.
    let deck = "* t\nV1 a 0 1\nX1 a s\n.subckt s p r=1\nQ1 p p 0 Qx\n\
                .model Qx NPN(BF=100\n+ CJE={-r})\n.ends\n";
    for message in refused(deck) {
        assert_eq!(
            message,
            "bench.cir:7: .SUBCKT s: BJT CJE must be finite and nonnegative in model 'Qx', \
             check CJE=-1 (instance X1.Q1)"
        );
    }
}

#[test]
fn an_included_card_names_its_source_and_every_caller() {
    let refused = |deck: &str, parts: &[(&str, &str)]| {
        let mut includes = IncludeSources::new();
        for (name, text) in parts {
            includes.insert(name, *text).unwrap();
        }
        let session = SimulationSession::from_netlist_strict_with_includes(deck, DECK, &includes);
        let run = |mut session: SimulationSession| session.run(AnalysisRequest::Infer);
        message(session.and_then(run).err().unwrap())
    };
    let library = ("lib/top.inc", "* top\n\n.include cell.inc\n");
    for (cell, expected) in [
        (
            ".subckt cell p\nR1 p 0\n+ 1,000\n.ends\n",
            "lib/cell.inc:3: .SUBCKT cell: component 'X1.R1': Parse error: invalid passive value \
             '1,000' for 'R1': expected a finite scalar or parameter expression (included from lib/top.inc:3, bench.cir:3)",
        ),
        (
            ".subckt cell p\nD1 p 0 Dx\n.ends\n.model Dx D(N=1\n+ RS=-1)\n",
            "lib/cell.inc:5: invalid diode parameters in model 'Dx' for 'X1.D1', check RS=-1 \
             (included from lib/top.inc:3, bench.cir:3)",
        ),
        (
            ".param x=1\n+ y=z\n",
            "lib/cell.inc:2: invalid .PARAM y='z': unknown global parameter 'Z' \
             (included from lib/top.inc:3, bench.cir:3)",
        ),
        (
            ".subckt cell p\nR1 p b 1k\nR2 b 0 1k\n.ends\nR1 a\n+ X1.b 1k\n",
            "lib/cell.inc:6: subcircuit node name 'X1.b' collides with a top-level node \
             (included from lib/top.inc:3, bench.cir:3)",
        ),
        // Only the run finds this one. The deck measures the device.
        (
            ".subckt cell p\nR1 p 0 1\n.ends\nH1 b 0\n+ VX 1\nR1 b 0 1\n",
            "lib/cell.inc:5: controlled source 'H1' references unknown branch 'VX' \
             (included from lib/top.inc:3, bench.cir:3)",
        ),
        // ANALYSES.md shows this text.
        (
            ".subckt cell p\n\n\nI1 p 0 EXP(0 1)\n.ends\n",
            "lib/cell.inc:4: .SUBCKT cell: subcircuit element 'X1.I1': Parse error: unsupported \
             waveform 'EXP', use SIN, PULSE or PWL (included from lib/top.inc:3, bench.cir:3)",
        ),
    ] {
        let deck = "V1 a 0 1\nX1 a cell\n.include lib/top.inc\n.tran 1u 1m\n\
                    .meas tran x max I(H1)\n.meas tran y max V(b)\n";
        let actual = refused(deck, &[library, ("lib/cell.inc", cell)]);
        assert_eq!(actual, expected);
    }
}

#[test]
fn a_deck_without_a_name_gives_the_line() {
    let error = SimulationSession::from_netlist("V1 a 0 1\nR1 a 0\n+ foo\n").err();
    assert_eq!(
        error.unwrap().to_string(),
        "Parse error: line 3: invalid passive value 'foo' for 'R1': unknown global parameter 'FOO'"
    );
    // A message with a line keeps its text.
    let error = SimulationSession::from_netlist("V1 a 0 1\n.if (1)\n").err();
    assert_eq!(
        error.unwrap().to_string(),
        "Parse error: unsupported directive '.IF' on line 2"
    );
    // Dropping the source text keeps the lines.
    let prepared = spice_core::parser::parse_prepared_netlist("V1 a 0 1\nR1 a 0\n+ 0 IC=2\n");
    assert!(prepared.is_err());
    let prepared =
        spice_core::parser::parse_prepared_netlist("V1 a 0 1\nX1 a\n+ s\n.subckt s\n.ends\n");
    let session = SimulationSession::from_prepared(prepared.unwrap().without_source_text());
    assert_eq!(
        message(session.err().unwrap()),
        "line 3: subcircuit 's' instance 'X1' expects 0 pins, got 1"
    );
}

/// Forms that no deck of DIALECT.md combines: a private node of a call beside
/// devices of the deck, and reports that depend on the result.
const MORE_DECKS: [&str; 3] = [
    "V1 a 0 1
R1 a c 1k
E1 e 0 c 0 2
R2 e 0 1k
X1 c s r=1k
.subckt s p r=1
R1 p b {r}
R2 b 0 1k
.ends
.tran 1m 2m
.meas tran x max V(c) from=1m to=2m
.meas tran y find V(c) at=1m
",
    "V1 a 0 SIN(0 1 1k) AC 1
R1 a c 1k
C1 c 0 1u
.ac dec 5 10 1k
.meas ac x when VDB(c)=-3
.meas ac y max VM(c) from=10 to=1k
",
    "V1 a 0 1
R1 a c 1k TC=0.001
D1 c 0 Dx
.model Dx D(IS=1p N=1)
.step temp -20 50 10
",
];

/// Damage each field of each card in the decks that DIALECT.md runs.
#[test]
fn every_damaged_field_of_the_dialect_decks_has_a_file_and_a_line() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dialect/v1");
    let mut decks: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|end| end == "cir"))
        .collect();
    decks.sort();
    let decks = decks
        .iter()
        .map(|path| (false, fs::read_to_string(path).unwrap()))
        .chain(MORE_DECKS.map(|deck| (true, deck.to_owned())));
    let mut tried = BTreeSet::new();
    let mut located = [0, 0];
    let mut accepted = [0, 0];
    for (is_more, text) in decks {
        let text = text.trim_start_matches('\u{feff}');
        if text.contains("* REJECT ") {
            continue;
        }
        let cards: Vec<_> = text.lines().filter(|line| !line.starts_with('*')).collect();
        for (at, card) in cards.iter().enumerate() {
            let fields: Vec<_> = card.split_whitespace().collect();
            if fields.is_empty() || fields[0].eq_ignore_ascii_case(".end") {
                continue;
            }
            // Write each field of the card on a line of its own.
            let damage = |field: usize, new: Option<&str>| {
                let mut fields = fields.clone();
                match new {
                    Some(new) => fields[field] = new,
                    None => drop(fields.remove(field)),
                }
                let mut deck = String::from("* damaged\n");
                for (index, card) in cards.iter().enumerate() {
                    if index == at {
                        deck.push_str(&fields.join("\n+ "));
                    } else {
                        deck.push_str(card);
                    }
                    deck.push('\n');
                }
                deck
            };
            let kind = match card.strip_prefix('.') {
                Some(_) => fields[0].to_ascii_lowercase(),
                None => card[..1].to_ascii_uppercase(),
            };
            for (field, old) in fields.iter().enumerate().skip(1) {
                for new in [
                    Some("1,000"),
                    Some("foo"),
                    Some("@"),
                    Some("-1"),
                    Some("0"),
                    Some("-300"),
                    Some("X1.b"),
                    None,
                ] {
                    // One card of each kind and shape is enough.
                    let shape = (is_more, kind.clone(), field, fields.len(), new);
                    if old == &new.unwrap_or_default() || !tried.insert(shape) {
                        continue;
                    }
                    let deck = damage(field, new);
                    for strict in [true, false] {
                        let Some(error) = failure(&deck, strict) else {
                            accepted[usize::from(strict)] += 1;
                            continue;
                        };
                        // These describe a state of the whole circuit.
                        if matches!(
                            error,
                            SpicError::ConvergenceFailed { .. }
                                | SpicError::SingularMatrix
                                | SpicError::Solver(_)
                        ) {
                            continue;
                        }
                        let message = message(error);
                        let Some((line, detail)) = line_of(&message, DECK) else {
                            panic!("no line in '{message}'\n{deck}");
                        };
                        let first = at + 2;
                        let last = first + fields.len() - 1;
                        let wrong = new.unwrap_or(old);
                        // Two cards can disagree, such as a call and a definition.
                        // Then the one that is reported shares a name with the other.
                        let reported = deck.lines().nth(line - 1).unwrap();
                        let shares_a_name = words(detail).chain(words(reported)).any(|word| {
                            card.split_whitespace().skip(1).any(|field| {
                                words(field).any(|name| name.eq_ignore_ascii_case(word))
                            })
                        });
                        // Only the K card makes an inductance of zero wrong.
                        let is_coupled = kind == "L"
                            && wrong == "0"
                            && detail.contains("'L1' must have finite positive inductance");
                        assert!(
                            (first..=last).contains(&line) || shares_a_name || is_coupled,
                            "'{message}' is not about line {}\n{deck}",
                            first + field
                        );
                        if (first..=last).contains(&line)
                            && detail.contains(&format!("'{wrong}'"))
                            && ["1,000", "@", "-300", "X1.b"].contains(&wrong)
                        {
                            assert_eq!(line, first + field, "'{message}'\n{deck}");
                        }
                        located[usize::from(strict)] += 1;
                    }
                }
            }
        }
    }
    println!("located {located:?}, accepted {accepted:?} (default, strict)");
    assert!(located.iter().all(|&count| count > 600), "{located:?}");
}
