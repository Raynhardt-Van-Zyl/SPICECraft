use super::{compare, ngspice, ngspice_output};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

/// A file in the folder where ngspice runs, which finds it by its name.
struct Shared(String);

impl Shared {
    fn new(extension: &str) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let process = std::process::id();
        Self(format!("reference-{process}-{number}.{extension}"))
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(&self.0)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.path());
    }
}

fn command(deck: &str, args: &[&str]) -> String {
    let input = Shared::new("cir");
    fs::write(input.path(), deck).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .args(args)
        .arg(input.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn write_raw(deck: &str) -> Shared {
    let file = Shared::new("raw");
    command(deck, &["--strict", "--raw", file.path().to_str().unwrap()]);
    file
}

const CIRCUIT: &str = ".TITLE Prüfstand (RLC)\nV1 in 0 DC 2 AC 1 SIN(2 1 200k)\nR1 in out 1k\n\
    L1 out y 1m\nRy y x 1k\nVs x 0 0\nC1 out 0 1n\nE1 e 0 out 0 3\nRe e net(1) 1k\nRn net(1) 0 1k\n";

#[test]
#[ignore = "requires ngspice"]
fn the_load_command_reads_every_plot_of_a_raw_file() {
    let cards = [
        ".op",
        ".ac lin 2 100k 200k",
        ".dc V1 2 -1 -1.5",
        ".tran 0.1u 1u",
    ];
    let deck = format!("{CIRCUIT}{}\n", cards.join("\n"));
    let file = write_raw(&deck);
    let load = format!("load {}", file.0);
    let table = |card: &str| -> Vec<Vec<String>> {
        let csv = command(&format!("{CIRCUIT}{card}\n"), &[]);
        let rows = csv
            .lines()
            .map(|row| row.split(',').map(str::to_owned).collect());
        rows.collect()
    };
    let cell = |table: &[Vec<String>], row: usize, column: &str| -> f64 {
        let position = table[0].iter().position(|name| name == column);
        table[row][position.unwrap()].parse().unwrap()
    };
    // Seventeen digits identify a binary64 number, so nothing may differ.
    let exact = |label: &str, value, reference| compare(label, reference, value, 0., 0.);

    let bias = table(cards[0]);
    // Only a plot that is selected can have a quoted vector.
    let select = format!("{load}\nsetplot op1");
    let vectors = ["v(out)", "v(e)", "\"v(net(1))\""];
    let loaded = ngspice("* Reader\n", &select, vectors);
    for (node, value) in ["out", "e", "net(1)"].into_iter().zip(loaded) {
        exact(
            &format!("RAW .OP v({node}) (V)"),
            cell(&bias, 1, node),
            value,
        );
    }

    let response = table(cards[1]);
    let loaded = ngspice(
        "* Reader\n",
        &load,
        [
            "real(ac1.frequency[1])",
            "mag(ac1.v(out)[0])",
            "ph(ac1.v(out)[0])*180/pi",
            "mag(ac1.v(out)[1])",
            "ph(ac1.v(out)[1])*180/pi",
        ],
    );
    exact(
        "RAW .AC frequency (Hz)",
        cell(&response, 2, "Frequency (Hz)"),
        loaded[0],
    );
    for (row, polar) in [(1, &loaded[1..3]), (2, &loaded[3..5])] {
        for (value, column) in polar.iter().zip(["out_mag (V)", "out_phase (deg)"]) {
            // ngspice computes the magnitude and phase in its own way.
            let expected = cell(&response, row, column);
            compare(&format!("RAW .AC {column}"), *value, expected, 0., 1e-14);
        }
    }

    let sweep = table(cards[2]);
    let axis = ngspice(
        "* Reader\n",
        &format!("{load}\nsetplot dc1"),
        ["length(v(out))", "\"v(v-sweep)\"[2]"],
    );
    exact("RAW .DC samples", 3., axis[0]);
    exact("RAW .DC axis (V)", cell(&sweep, 3, "Source (V1)"), axis[1]);
    let loaded = ngspice(
        "* Reader\n",
        &load,
        ["dc1.v(e)[0]", "dc1.v(e)[1]", "dc1.v(e)[2]"],
    );
    for (row, value) in loaded.into_iter().enumerate() {
        exact("RAW .DC v(e) (V)", cell(&sweep, row + 1, "e"), value);
    }

    let trace = table(cards[3]);
    let last = trace.len() - 1;
    let loaded = ngspice(
        "* Reader\n",
        &load,
        [
            "length(tran1.time)".into(),
            format!("tran1.time[{}]", last - 1),
            format!("tran1.v(out)[{}]", last / 2),
            format!("tran1.v(out)[{}]", last - 1),
        ],
    );
    exact("RAW .TRAN samples", last as f64, loaded[0]);
    exact(
        "RAW .TRAN end (s)",
        cell(&trace, last, "Time (s)"),
        loaded[1],
    );
    exact(
        "RAW .TRAN v(out) (V)",
        cell(&trace, last / 2 + 1, "out"),
        loaded[2],
    );
    exact(
        "RAW .TRAN end v(out) (V)",
        cell(&trace, last, "out"),
        loaded[3],
    );
}

#[test]
#[ignore = "requires ngspice"]
fn ngspice_knows_the_title_the_plots_and_every_unit() {
    let deck = format!(
        "{CIRCUIT}.op\n.ac lin 2 100k 200k\n.dc V1 0 1 1 R1 1k 2k 1k\n.dc temp 0 50 50\n\
         .tran 0.1u 1u\n.noise v(out) V1 lin 2 1k 2k\n.tf v(out) V1\n.pz in 0 out 0 vol pz\n"
    );
    let file = write_raw(&deck);
    // ngspice numbers the plots that follow a second .DC plot with 2 as well.
    for (plot, title, samples, units) in [
        (
            "op1",
            "analysis 1 of 8 (.OP): Prüfstand (RLC)",
            "real, 1 long",
            &[
                "v(in) voltage",
                "v(net(1)) voltage",
                "i(V1) current",
                "i(E1) current",
            ][..],
        ),
        (
            "ac1",
            "analysis 2 of 8 (.AC): Prüfstand (RLC)",
            "complex, 2 long",
            &["frequency frequency", "v(out) voltage", "i(L1) current"],
        ),
        (
            "dc1",
            "analysis 3 of 8 (.DC): Prüfstand (RLC)",
            "real, 4 long",
            &["v(V1-sweep) voltage", "R1-sweep res-sweep", "i(Vs) current"],
        ),
        (
            "dc2",
            "analysis 4 of 8 (.DC): Prüfstand (RLC)",
            "real, 2 long",
            &["temp-sweep temp-sweep", "v(e) voltage"],
        ),
        (
            "tran2",
            "analysis 5 of 8 (.TRAN): Prüfstand (RLC)",
            "real, ",
            &["time time", "v(out) voltage", "i(L1) current"],
        ),
        (
            "noise2",
            "analysis 6 of 8 (.NOISE): Prüfstand (RLC)",
            "real, 2 long",
            &["frequency frequency", "onoise_spectrum voltage-density"],
        ),
        (
            "tf2",
            "analysis 7 of 8 (.TF): Prüfstand (RLC)",
            "real, 1 long",
            &["transfer_function notype", "V1#input_impedance impedance"],
        ),
        (
            "pz2",
            "analysis 8 of 8 (.PZ): Prüfstand (RLC)",
            "complex, 1 long",
            &["pole(1) pole", "zero(1) zero"],
        ),
    ] {
        let commands = format!(
            "load {}\nsetplot {plot}\necho begin\ndisplay\nquit\n",
            file.0
        );
        let input = format!("* Reader\n.control\n{commands}.endc\n.end\n");
        let output = ngspice_output(&input, plot);
        let text = String::from_utf8(output.stdout).unwrap();
        let (_, shown) = text.split_once("begin").unwrap();
        assert!(shown.contains(&format!("Title: {title}\n")), "{shown}");
        for unit in units {
            let (name, unit) = unit.split_once(' ').unwrap();
            let found = shown.lines().find_map(|line| {
                let rest = line.trim_start().strip_prefix(name)?;
                rest.trim_start().strip_prefix(": ")
            });
            let found = found.unwrap_or_else(|| panic!("no {name} in {shown}"));
            assert!(
                found.starts_with(&format!("{unit}, {samples}")),
                "{name}: {found}"
            );
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn branch_currents_have_the_sign_of_ngspice() {
    let cards = ".op\n.ac lin 1 200k 200k\n.dc V1 0 2 2\n.tran 10n 2u 0 10n\n";
    let file = write_raw(&format!("{CIRCUIT}{cards}"));
    // ngspice simulates the same deck first and then loads the RAW file.
    let both = |vectors: [&str; 5]| {
        let deck = format!("{CIRCUIT}{cards}");
        let analysis = format!("run\nload {}", file.0);
        let own = vectors.map(|vector| vector.replace('@', "1"));
        let loaded = vectors.map(|vector| vector.replace('@', "2"));
        let own = ngspice(&deck, &analysis, own);
        own.into_iter().zip(ngspice(&deck, &analysis, loaded))
    };
    // The shunts of 1 pS at every node draw a few picoampere.
    for (branch, unit) in [("v1", "V1"), ("l1", "L1"), ("e1", "E1"), ("vs", "Vs")] {
        let current = format!("i({branch})");
        let vectors = [
            format!("op@.{current}"),
            format!("real(ac@.{current})"),
            format!("imag(ac@.{current})"),
            format!("dc@.{current}[1]"),
            format!("tran@.{current}[length(tran@.{current})-1]"),
        ];
        let labels = [
            ".OP",
            ".AC real part",
            ".AC imaginary part",
            ".DC at 2 V",
            ".TRAN at 2 us",
        ];
        let limits = [
            (1e-11, 1e-8),
            (1e-11, 1e-8),
            (1e-11, 1e-8),
            (1e-11, 1e-8),
            (50e-9, 0.),
        ];
        let values = both(vectors.each_ref().map(String::as_str));
        for ((label, (absolute, relative)), (own, loaded)) in
            labels.into_iter().zip(limits).zip(values)
        {
            compare(
                &format!("RAW {label} I({unit}) (A)"),
                loaded,
                own,
                absolute,
                relative,
            );
        }
    }
}
