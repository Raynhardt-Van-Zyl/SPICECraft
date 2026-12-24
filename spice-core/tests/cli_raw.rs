//! RAW files from the command line. The reader below follows the description
//! of the ASCII format in the ngspice manual and shares no code with the
//! writer. The CSV tables of the same decks are the reference.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Folder(PathBuf);

impl Folder {
    fn new(test: &str) -> Self {
        let name = format!("spicecraft-raw-{test}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.0).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Write the deck as RAW and read it back.
    fn raw(&self, args: &[&str], deck: &str) -> Vec<Plot> {
        let input = self.write("deck.cir", deck);
        let target = self.0.join("out.raw");
        let output = raw_cli(args, &target, &input);
        assert!(
            output.status.success() && output.stdout.is_empty() && output.stderr.is_empty(),
            "{output:?}"
        );
        assert_eq!(self.names(), ["deck.cir", "out.raw"]);
        read_plots(&fs::read_to_string(target).unwrap())
    }

    fn csv(&self, args: &[&str], deck: &str) -> Table {
        let input = self.write("table.cir", deck);
        let output = cli(args, &[&input]);
        assert!(output.status.success(), "{output:?}");
        fs::remove_file(input).unwrap();
        Table::read(&String::from_utf8(output.stdout).unwrap())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(args: &[&str], paths: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spicecraft"))
        .args(args)
        .args(paths)
        .output()
        .unwrap()
}

fn raw_cli(args: &[&str], target: &Path, input: &Path) -> Output {
    cli(&[args, &["--raw"]].concat(), &[target, input])
}

fn error(output: &Output) -> &str {
    assert!(output.stdout.is_empty());
    std::str::from_utf8(&output.stderr).unwrap()
}

/// One plot. A real value has no imaginary part.
#[derive(Debug)]
struct Plot {
    title: String,
    name: String,
    variables: Vec<(String, String)>,
    points: Vec<Vec<(f64, Option<f64>)>>,
}

impl Plot {
    fn column(&self, name: &str) -> usize {
        let mut names = self.variables.iter();
        let found = names.position(|(variable, _)| variable == name);
        found.unwrap_or_else(|| panic!("no {name} in {:?}", self.variables))
    }

    fn real(&self, name: &str) -> Vec<f64> {
        let column = self.column(name);
        let value = |point: &Vec<(f64, Option<f64>)>| {
            assert_eq!(point[column].1, None);
            point[column].0
        };
        self.points.iter().map(value).collect()
    }

    fn unit(&self, name: &str) -> &str {
        &self.variables[self.column(name)].1
    }
}

fn read_plots(text: &str) -> Vec<Plot> {
    let mut lines = text.lines().peekable();
    let mut plots = Vec::new();
    while lines.peek().is_some() {
        let mut header = |key: &str| {
            let line = lines.next().unwrap();
            let value = line.strip_prefix(key).unwrap_or_else(|| panic!("{line}"));
            value.trim().to_owned()
        };
        let title = header("Title:");
        header("Date:");
        let name = header("Plotname:");
        let is_complex = match header("Flags:").as_str() {
            "real" => false,
            "complex" => true,
            flags => panic!("{flags}"),
        };
        let columns: usize = header("No. Variables:").parse().unwrap();
        let count: usize = header("No. Points:").parse().unwrap();
        assert_eq!(header("Variables:"), "");
        let variables = (0..columns)
            .map(|index| {
                let line = lines.next().unwrap();
                let fields: Vec<_> = line.split('\t').collect();
                let ["", number, name, unit] = fields[..] else {
                    panic!("{line}");
                };
                assert_eq!(number, index.to_string());
                (name.to_owned(), unit.to_owned())
            })
            .collect();
        assert_eq!(lines.next(), Some("Values:"));
        let mut points = Vec::new();
        for index in 0..count {
            let mut point = Vec::new();
            for column in 0..columns {
                let (before, value) = lines.next().unwrap().split_once('\t').unwrap();
                let number = if column == 0 {
                    index.to_string()
                } else {
                    String::new()
                };
                assert_eq!(before.trim(), number);
                point.push(match value.split_once(',') {
                    Some((re, im)) if is_complex => {
                        (re.parse().unwrap(), Some(im.parse().unwrap()))
                    }
                    _ => {
                        assert!(!is_complex, "{value}");
                        (value.parse().unwrap(), None)
                    }
                });
            }
            assert_eq!(lines.next(), Some(""));
            points.push(point);
        }
        plots.push(Plot {
            title,
            name,
            variables,
            points,
        });
    }
    plots
}

struct Table {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Table {
    fn read(text: &str) -> Self {
        // No name in these decks has a comma except in a quoted axis.
        let mut lines = text.lines();
        let header = lines.next().unwrap();
        let header = header.replace(", ohm)", " ohm)").replace(", V)", " V)");
        let split = |line: &str| line.split(',').map(str::to_owned).collect();
        Self {
            header: split(&header),
            rows: lines.map(split).collect(),
        }
    }

    fn column(&self, index: usize) -> Vec<f64> {
        let value = |row: &Vec<String>| row[index].parse().unwrap();
        self.rows.iter().map(value).collect()
    }

    fn named(&self, name: &str) -> Vec<f64> {
        let mut names = self.header.iter();
        self.column(names.position(|column| column == name).unwrap())
    }
}

/// Every value must be the same binary number.
fn same(actual: &[f64], expected: &[f64], name: &str) {
    let bits = |values: &[f64]| values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(actual), bits(expected), "{name}");
}

fn close(actual: &[f64], expected: &[f64], limit: f64, name: &str) {
    assert_eq!(actual.len(), expected.len(), "{name}");
    for (a, b) in actual.iter().zip(expected) {
        assert!((a - b).abs() <= limit, "{name}: {a:e} and {b:e}");
    }
}

/// Compare the axes and node voltages of a plot with its table.
fn compare_nodes(plot: &Plot, table: &Table, scales: &[(&str, &str)]) {
    for (index, (name, unit)) in scales.iter().enumerate() {
        assert_eq!(plot.variables[index], (name.to_string(), unit.to_string()));
        same(&plot.real(name), &table.column(index), name);
    }
    let nodes = &table.header[scales.len()..];
    for (index, node) in nodes.iter().enumerate() {
        let name = format!("v({node})");
        assert_eq!(plot.column(&name), scales.len() + index);
        assert_eq!(plot.unit(&name), "voltage");
        same(&plot.real(&name), &table.named(node), &name);
    }
    for (name, unit) in &plot.variables[scales.len() + nodes.len()..] {
        assert!(name.starts_with("i(") && unit == "current", "{name} {unit}");
    }
}

const CIRCUIT: &str = ".TITLE Clamp\nV1 in 0 DC 1 AC 1 SIN(1 1 200k)\nR1 in Out 1k TC1=1m\n\
    D1 Out 0 DM\nC1 Out 0 1n\nL1 Out x 1m\nRx x net(1) 2k\nVs net(1) 0 0\n\
    Bv b 0 V={2*V(Out)}\nRb b 0 1k\n\
    S1 Out s in 0 SW\nRs s 0 10k\n.model SW SW(VT=.8 VH=.2 RON=1 ROFF=1G)\n\
    .model DM D(IS=1e-14)\n";
const SWEEP: &str = "DC transfer characteristic";

#[test]
fn every_plot_has_the_values_and_units_of_its_csv_table() {
    let folder = Folder::new("tables");
    let voltage = ("v(v-sweep)", "voltage");
    let nested = [("v(V1-sweep)", "voltage"), ("Rx-sweep", "res-sweep")];
    let celsius = ("temp-sweep", "temp-sweep");
    type Variables<'a> = &'a [(&'a str, &'a str)];
    let cards: [(&str, &str, Variables); 7] = [
        (".op", "Operating Point", &[]),
        (".dc V1 1.5 -1 -0.25", SWEEP, &[voltage]),
        (".dc V1 0 1 0.5 Rx 1k 3k 1k", SWEEP, &nested),
        (".dc temp -40 85 125", SWEEP, &[celsius]),
        (".dc Rx 1k 2k 500", SWEEP, &[("res-sweep", "res-sweep")]),
        (".tran 20n 2u", "Transient Analysis", &[("time", "time")]),
        (".op", "Operating Point", &[]),
    ];
    let deck = format!("{CIRCUIT}{}\n", cards.map(|(card, ..)| card).join("\n"));
    for args in [&["--strict"][..], &["--workers", "3"]] {
        let plots = folder.raw(args, &deck);
        assert_eq!(plots.len(), cards.len());
        for (index, (plot, (card, name, scales))) in plots.iter().zip(cards).enumerate() {
            assert_eq!(plot.name, name);
            let directive = card.split(' ').next().unwrap().to_uppercase();
            let title = format!("analysis {} of 7 ({directive}): Clamp", index + 1);
            assert_eq!(plot.title, title);
            compare_nodes(
                plot,
                &folder.csv(args, &format!("{CIRCUIT}{card}\n")),
                scales,
            );
            // Voltage sources, inductors and B sources in the order of the deck.
            let names: Vec<_> = plot.variables.iter().map(|(name, _)| name).collect();
            assert!(names.ends_with(&[
                &"i(V1)".into(),
                &"i(L1)".into(),
                &"i(Vs)".into(),
                &"i(Bv)".into()
            ]));
        }
    }

    let source = "I1 0 out 1m\nR1 out 0 1k\n.dc I1 -1m 1m 1m\n";
    let plots = folder.raw(&[], source);
    assert_eq!(plots[0].title, "untitled");
    let current = ("i(i-sweep)", "current");
    compare_nodes(&plots[0], &folder.csv(&[], source), &[current]);
}

#[test]
fn steps_have_the_values_of_their_csv_table_for_any_worker_count() {
    let folder = Folder::new("steps");
    let linear = "V1 in 0 6\nR1 in out {r}\nR2 out 0 2k TC1=1m\n.param r=1k\n";
    let diode = format!("{linear}D1 out 0 DM\n.model DM D(IS=1e-14)\n");
    for deck in [linear, &diode] {
        for (card, scale) in [
            (".step param r list 3k 1k 2k", ("r", "notype")),
            (".step temp 0 100 25", ("temp-sweep", "temp-sweep")),
        ] {
            let deck = format!("{deck}.op\n{card}\n");
            for args in [&[][..], &["--workers", "3"]] {
                let plots = folder.raw(args, &deck);
                assert_eq!(plots.len(), 1);
                assert_eq!(plots[0].name, SWEEP);
                compare_nodes(&plots[0], &folder.csv(args, &deck), &[scale]);
                // The source feeds r and its own 1 pS shunt.
                let resistance = match scale.0 {
                    "r" => plots[0].real("r"),
                    _ => vec![1e3; 5],
                };
                let (input, out) = (plots[0].real("v(in)"), plots[0].real("v(out)"));
                let expected: Vec<_> = (0..input.len())
                    .map(|i| (out[i] - input[i]) / resistance[i] - 1e-12 * input[i])
                    .collect();
                close(&plots[0].real("i(V1)"), &expected, 1e-15, "i(V1)");
            }
        }
    }
}

#[test]
fn complex_plots_agree_with_the_magnitudes_phases_and_projections_of_the_csv() {
    let folder = Folder::new("complex");
    let deck = format!("{CIRCUIT}.ac dec 3 1k 10Meg\n");
    let plots = folder.raw(&["--workers", "2"], &deck);
    let [plot] = &plots[..] else {
        panic!("{plots:?}");
    };
    assert_eq!((&*plot.title, &*plot.name), ("Clamp", "AC Analysis"));
    let part = |name: &str, imaginary: bool| -> Vec<f64> {
        let column = plot.column(name);
        let value = |point: &Vec<(f64, Option<f64>)>| {
            let (re, im) = point[column];
            if imaginary {
                im.unwrap()
            } else {
                re
            }
        };
        plot.points.iter().map(value).collect()
    };
    let table = folder.csv(&[], &deck);
    assert_eq!(
        plot.variables[0],
        ("frequency".into(), "frequency".to_owned())
    );
    same(&part("frequency", false), &table.column(0), "frequency");
    same(
        &part("frequency", true),
        &vec![0.; table.rows.len()],
        "axis",
    );
    for node in ["in", "Out", "x", "net(1)", "b", "s"] {
        let name = format!("v({node})");
        assert_eq!(plot.unit(&name), "voltage");
        let (re, im) = (part(&name, false), part(&name, true));
        let pairs = || re.iter().zip(&im);
        let magnitude: Vec<_> = pairs().map(|(re, im)| re.hypot(*im)).collect();
        let phase: Vec<_> = pairs().map(|(re, im)| im.atan2(*re).to_degrees()).collect();
        same(
            &magnitude,
            &table.named(&format!("{node}_mag (V)")),
            &format!("{name} magnitude"),
        );
        same(
            &phase,
            &table.named(&format!("{node}_phase (deg)")),
            &format!("{name} phase"),
        );
    }
    for branch in ["V1", "L1", "Vs", "Bv"] {
        let name = format!("i({branch})");
        assert_eq!(plot.unit(&name), "current");
        let probes = ["IR", "II"].map(|kind| format!("{kind}({branch})"));
        let args = ["--ac-probe", &probes[0], "--ac-probe", &probes[1]];
        let table = folder.csv(&args, &deck);
        same(&part(&name, false), &table.column(1), &name);
        same(&part(&name, true), &table.column(2), &name);
    }
}

#[test]
fn currents_flow_into_the_first_terminal_of_every_branch() {
    let folder = Folder::new("currents");
    let deck = format!("{CIRCUIT}.dc V1 0.5 1.5 0.5\n.tran 20n 2u\n");
    let plots = folder.raw(&[], &deck);
    let sweep = &plots[0];
    let [input, out, x, b] = ["v(in)", "v(Out)", "v(x)", "v(b)"].map(|name| sweep.real(name));
    let ohm = |a: &[f64], b: &[f64], ohms: f64| -> Vec<f64> {
        a.iter().zip(b).map(|(a, b)| (a - b) / ohms).collect()
    };
    let ground = [0.; 3];
    // Shunts of 1 pS draw at most 3 pA in total from the voltages below.
    for (name, expected) in [
        ("i(V1)", ohm(&out, &input, 1e3)),
        ("i(L1)", ohm(&x, &ground, 2e3)),
        ("i(Vs)", ohm(&x, &ground, 2e3)),
        ("i(Bv)", ohm(&ground, &b, 1e3)),
    ] {
        close(&sweep.real(name), &expected, 4e-12, name);
    }
    for branch in ["V1", "L1", "Vs", "Bv"] {
        let name = format!("I({branch})");
        let args = ["--tran-probe", &name];
        let table = folder.csv(&args, &format!("{CIRCUIT}.tran 20n 2u\n"));
        same(
            &plots[1].real(&format!("i({branch})")),
            &table.column(1),
            &name,
        );
    }
    // A sweep of the inductor deck without any branch has voltages alone.
    let plain = folder.raw(&[], "I1 0 a 1\nR1 a 0 1\n.op\n");
    assert_eq!(plain[0].variables, [("v(a)".into(), "voltage".into())]);
}

#[test]
fn noise_transfer_and_pole_zero_plots_keep_the_csv_values() {
    let folder = Folder::new("reports");
    let circuit = "V1 in 0 AC 1\nR1 in out 1k\nR2 out m 3k\nVm m 0 0\nC1 out 0 1n\n";
    let cards = [
        ".noise v(out) V1 dec 1 1k 100k",
        ".tf v(out) V1",
        ".tf v(in,out) V1",
        ".tf i(Vm) V1",
        ".pz in 0 out 0 vol pz",
        ".pz in 0 in out vol pz",
    ];
    let single = |card: &str| format!("{circuit}{card}\n");
    let plots = folder.raw(&["--strict"], &single(&cards.join("\n")));
    assert_eq!(plots.len(), 6);

    let noise = &plots[0];
    assert_eq!(noise.name, "Noise Spectral Density Curves");
    let table = folder.csv(&[], &single(cards[0]));
    assert_eq!(table.header[1], "Output noise (V/sqrt(Hz))");
    for (index, (name, unit)) in [
        ("frequency", "frequency"),
        ("onoise_spectrum", "voltage-density"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(noise.unit(name), unit);
        same(&noise.real(name), &table.column(index), name);
    }

    let outputs = [
        "output_impedance_at_v(out)",
        "output_impedance_at_v(in,out)",
        "Vm#output_impedance",
    ];
    for ((plot, card), output) in plots[1..4].iter().zip(&cards[1..4]).zip(outputs) {
        assert_eq!(plot.name, "Transfer Function");
        let row = &folder.csv(&[], &single(card)).rows[0];
        // The last three fields are numbers, whatever the output is called.
        for (name, unit, text) in [
            ("transfer_function", "notype", &row[row.len() - 3]),
            ("V1#input_impedance", "impedance", &row[row.len() - 2]),
            (output, "impedance", &row[row.len() - 1]),
        ] {
            assert_eq!(plot.unit(name), unit);
            same(&plot.real(name), &[text.parse().unwrap()], name);
        }
    }

    for (plot, card) in plots[4..].iter().zip(&cards[4..]) {
        assert_eq!(plot.name, "Pole-Zero Analysis");
        let table = folder.csv(&[], &single(card));
        assert_eq!(plot.variables.len(), table.rows.len());
        let mut number = 0;
        for (index, row) in table.rows.iter().enumerate() {
            let is_first = index == 0 || table.rows[index - 1][0] != row[0];
            number = if is_first { 1 } else { number + 1 };
            let name = format!("{}({number})", row[0]);
            assert_eq!(plot.variables[index], (name, row[0].clone()));
            let (re, im) = plot.points[0][index];
            assert_eq!(re, row[1].parse::<f64>().unwrap());
            assert_eq!(im, Some(row[2].parse().unwrap()));
        }
    }
}

#[test]
fn titles_and_names_keep_their_characters_on_one_line() {
    let folder = Folder::new("names");
    let title = "Prüfstand 試験 \"5 V\", 'x' Values: 3\tTitle:";
    let deck = format!(".TITLE {title}\nV1 v(a) 0 2\nR1 v(a) net#1+b 1k\nR2 net#1+b 0 1k\n");
    let plots = folder.raw(&["--strict"], &deck);
    assert_eq!(plots[0].title, title.replace('\t', " "));
    let names: Vec<_> = plots[0].variables.iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["v(v(a))", "v(net#1+b)", "i(V1)"]);

    // Readers take 511 bytes of a line. A long title loses its end, and a
    // long name cannot be shortened without a risk of two equal names.
    let deck = format!(
        ".TITLE {}\nV1 a 0 2\nR1 a 0 1k\n.op\n.op\n",
        "é".repeat(500)
    );
    let plots = folder.raw(&[], &deck);
    assert!(plots[1].title.starts_with("analysis 2 of 2 (.OP): éé"));
    assert!(plots[1].title.ends_with("é..."));
    assert!(plots[1].title.len() <= 403);
    let named = |length: usize| format!("V1 {0} 0 2\nR1 {0} 0 1k\n", "n".repeat(length));
    folder.raw(&[], &named(490));
    let input = folder.write("deck.cir", &named(600));
    let output = raw_cli(&[], &folder.0.join("long.raw"), &input);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error(&output),
        "spicecraft: a name of 603 bytes is too long for a RAW file\n"
    );
    assert_eq!(folder.names(), ["deck.cir", "out.raw"]);
}

#[test]
fn a_failed_analysis_leaves_the_earlier_file_and_no_other() {
    let folder = Folder::new("failure");
    let target = folder.write("out.raw", "earlier results");
    let input = folder.write(
        "deck.cir",
        &format!("{CIRCUIT}.op\n.dc V9 0 1 1\n.ac lin 2 1 2\n.tf v(missing) V1\n"),
    );
    let output = raw_cli(&[], &target, &input);
    assert_eq!(output.status.code(), Some(1));
    let text = error(&output);
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert_eq!(
        lines[0],
        "spicecraft: analysis 2 of 4 (.DC): Analysis error: DC target 'V9' not found"
    );
    assert!(lines[1].starts_with("spicecraft: analysis 4 of 4 (.TF): "));
    assert_eq!(
        lines[2],
        format!(
            "spicecraft: 2 of 4 analyses failed, {} is not written",
            target.display()
        )
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "earlier results");
    assert_eq!(folder.names(), ["deck.cir", "out.raw"]);

    // A single analysis has the message of its CSV output.
    for deck in [
        "V1 a 0 1\n.dc V9 0 1 1\n",
        "V1 a 0 1\nV2 a 0 2\nR1 a 0 1\n",
        "R1 a 0 1\nR2 a 0 1\n.pz a 0 a 0 cur pz\n",
    ] {
        let input = folder.write("deck.cir", deck);
        let raw = raw_cli(&[], &target, &input);
        assert_eq!(raw.status.code(), Some(1));
        let csv = cli(&[], &[&input]);
        if csv.status.success() {
            assert!(error(&raw).contains("no poles and zeros"), "{raw:?}");
        } else {
            assert_eq!(raw.stderr, csv.stderr);
        }
        assert_eq!(fs::read_to_string(&target).unwrap(), "earlier results");
        assert_eq!(folder.names(), ["deck.cir", "out.raw"]);
    }

    // A complete run replaces the file.
    let input = folder.write("deck.cir", "V1 a 0 1\nR1 a 0 1\n");
    assert!(raw_cli(&[], &target, &input).status.success());
    assert_eq!(read_plots(&fs::read_to_string(&target).unwrap()).len(), 1);
}

#[test]
fn reports_and_unsuited_options_fail_before_anything_runs() {
    let folder = Folder::new("refused");
    let target = folder.0.join("out.raw");
    let study = "--monte-carlo Out --runs 2 --tolerance 0 --seed 1";
    for (args, cards, status, message) in [
        (
            "",
            ".tran 1n 1u\n.meas tran x MAX V(Out)",
            1,
            "spicecraft: a RAW file cannot hold .MEAS results",
        ),
        (
            "",
            ".op\n.tran 1n 1u\n.four 1Meg V(Out)",
            1,
            "spicecraft: analysis 2 of 2 (.TRAN): a RAW file cannot hold .FOUR results",
        ),
        (
            "",
            ".dc V9 0 1 1\n.sens V(Out)",
            1,
            "spicecraft: analysis 2 of 2 (.SENS): a RAW file cannot hold .SENS results",
        ),
        (
            "",
            ".disto dec 1 1k 1k",
            1,
            "spicecraft: a RAW file cannot hold .DISTO results",
        ),
        (
            "--tran-min-step 1e-13",
            ".op",
            1,
            "spicecraft: --tran-min-step requires one .TRAN",
        ),
        (
            "--tran-min-step 1e-13",
            ".op\n.op",
            1,
            "spicecraft: --tran-min-step needs .TRAN",
        ),
        (
            "--tran-max-steps 9",
            ".op",
            1,
            "spicecraft: --tran-max-steps requires a .TRAN",
        ),
        (
            "--tran-max-steps 9",
            ".tran 1n 1u",
            1,
            "spicecraft: Analysis error: transient sine V1 cannot be resolved within the 9 step",
        ),
        (
            "--tran-max-steps 9",
            ".op\n.op",
            1,
            "spicecraft: --tran-max-steps requires a .TRAN",
        ),
        (
            "--ac-probe V(Out)",
            ".ac lin 1 1 1",
            2,
            "spicecraft: --raw cannot be combined with probes",
        ),
        (
            "--tran-probe V(Out)",
            ".tran 1n 1u",
            2,
            "spicecraft: --raw cannot be combined with probes",
        ),
        (
            "--tran-stats",
            ".tran 1n 1u",
            2,
            "spicecraft: --raw cannot be combined with probes",
        ),
        (
            study,
            ".op",
            2,
            "spicecraft: --raw cannot be combined with probes",
        ),
        (
            "--raw other.raw",
            ".op",
            2,
            "spicecraft: duplicate option --raw",
        ),
    ] {
        let input = folder.write("deck.cir", &format!("{CIRCUIT}{cards}\n"));
        let args: Vec<_> = args.split_whitespace().collect();
        let output = raw_cli(&args, &target, &input);
        assert_eq!(output.status.code(), Some(status), "{cards}");
        let text = error(&output);
        assert!(text.starts_with(message), "{text}");
        assert_eq!(text.lines().count(), 1, "{text}");
        assert_eq!(folder.names(), ["deck.cir"]);
    }
    let input = folder.write("deck.cir", "V1 a 0 1\nR1 a 0 1\n");
    for target in ["-", "", "--strict"] {
        let output = raw_cli(&[], Path::new(target), &input);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(error(&output), "spicecraft: --raw requires a file name\n");
    }

    // The minimum step has the same effect as on the CSV output.
    let windings = "V1 in 0 1\nR1 in p 1k\nL1 p 0 1m\nR2 s 0 1k\nL2 s 0 1m\n\
                    K1 L1 L2 .9999\n.tran 20n 2u uic\n";
    let args = ["--tran-min-step", "1e-13"];
    let scales = [("time", "time")];
    let plots = folder.raw(&args, windings);
    compare_nodes(&plots[0], &folder.csv(&args, windings), &scales);
    assert!(plots[0].points.len() > folder.raw(&[], windings)[0].points.len());
}

#[test]
fn a_target_that_is_not_an_ordinary_output_file_stays_as_it_is() {
    let folder = Folder::new("targets");
    let input = folder.write("deck.cir", "V1 a 0 1\n.include load.inc\n");
    let include = folder.write("load.inc", "R1 a 0 1\n");
    let binding = format!("load.inc={}", include.display());
    let args = ["--strict", "--include", &binding];
    let protected = folder.write("protected.raw", "keep");
    let mut permissions = fs::metadata(&protected).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&protected, permissions.clone()).unwrap();
    let before = folder.names();
    let same_deck = folder.0.join(".").join("deck.cir");
    for (target, reason) in [
        (&same_deck, "the RAW file cannot replace an input"),
        (&include, "the RAW file cannot replace an input"),
        (&protected, "the file is read-only"),
        (&folder.0, "the RAW output must be a regular file"),
        (&folder.0.join("missing").join("out.raw"), "os error"),
        (&folder.0.join("sub/"), "must be a regular file"),
        (&folder.0.join("sub/."), "must be a regular file"),
    ] {
        let output = raw_cli(&args, target, &input);
        assert_eq!(output.status.code(), Some(1), "{reason}");
        let text = error(&output);
        assert!(
            text.starts_with(&format!("spicecraft: {}: ", target.display()))
                && text.contains(reason),
            "{text}"
        );
        assert_eq!(folder.names(), before);
    }
    assert_eq!(fs::read_to_string(&protected).unwrap(), "keep");
    assert_eq!(fs::read_to_string(&include).unwrap(), "R1 a 0 1\n");
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(&protected, permissions).unwrap();
}

#[test]
fn a_file_name_can_have_the_full_length() {
    let folder = Folder::new("long");
    let input = folder.write("deck.cir", "V1 a 0 1\nR1 a 0 1\n");
    let name = format!("{}.raw", "n".repeat(251));
    let output = raw_cli(&[], &folder.0.join(&name), &input);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(folder.names(), ["deck.cir", &name]);
}

#[cfg(windows)]
#[test]
fn results_survive_when_a_viewer_holds_the_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let folder = Folder::new("held");
    let input = folder.write("deck.cir", "V1 a 0 1\nR1 a 0 1\n");
    let target = folder.write("out.raw", "earlier results");
    // Others may read, but not replace the file.
    let held = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&target)
        .unwrap();
    let output = raw_cli(&[], &target, &input);
    drop(held);
    assert_eq!(output.status.code(), Some(1));
    let text = error(&output);
    let (_, partial) = text
        .trim_end()
        .split_once("The complete results are in ")
        .unwrap();
    assert_eq!(read_plots(&fs::read_to_string(partial).unwrap()).len(), 1);
    assert_eq!(fs::read_to_string(&target).unwrap(), "earlier results");
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_leaves_the_earlier_file_and_no_other() {
    let folder = Folder::new("full");
    // A limit on the file size fails like a full disk, in the middle of the
    // second plot or before the first byte.
    for (cards, blocks) in [
        (".op\n.ac lin 2000 1 1Meg\n.tf v(missing) V1", 8),
        (".op", 0),
    ] {
        let input = folder.write("deck.cir", &format!("{CIRCUIT}{cards}\n"));
        let target = folder.write("out.raw", "earlier results");
        let output = Command::new("sh")
            .arg("-c")
            .arg(format!(
                "trap '' XFSZ; ulimit -f {blocks}; exec \"$0\" \"$@\""
            ))
            .arg(env!("CARGO_BIN_EXE_spicecraft"))
            .arg("--raw")
            .args([&target, &input])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let text = error(&output);
        // No later analysis runs, so the failing one is not named.
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(
            text.starts_with(&format!("spicecraft: {}: ", target.display())),
            "{text}"
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "earlier results");
        assert_eq!(folder.names(), ["deck.cir", "out.raw"]);
    }
}

#[cfg(unix)]
#[test]
fn a_replaced_file_keeps_its_link_and_its_permissions() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let folder = Folder::new("link");
    let input = folder.write("deck.cir", "V1 a 0 1\nR1 a 0 1\n");
    let target = folder.write("out.raw", "earlier results");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let link = folder.0.join("link.raw");
    symlink(&target, &link).unwrap();
    let output = raw_cli(&[], &link, &input);
    assert!(output.status.success(), "{output:?}");
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(read_plots(&fs::read_to_string(&target).unwrap()).len(), 1);
    let mode = fs::metadata(&target).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);

    // The standard output is a pipe here, which has no path of its own.
    for device in ["/dev/null", "/dev/stdout"] {
        let output = raw_cli(&[], Path::new(device), &input);
        assert!(error(&output).contains("must be a regular file"));
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_a_missing_file_stays_and_the_file_is_created() {
    use std::os::unix::fs::symlink;
    let folder = Folder::new("dangling");
    let input = folder.write("deck.cir", "V1 a 0 1\nR1 a 0 1\n");
    fs::create_dir(folder.0.join("results")).unwrap();
    let link = folder.0.join("link.raw");
    symlink("results/link.raw", &link).unwrap();
    // The second link is relative to its own folder.
    symlink("out.raw", folder.0.join("results/link.raw")).unwrap();
    let output = raw_cli(&[], &link, &input);
    assert!(output.status.success(), "{output:?}");
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    let results = folder.0.join("results");
    let second = fs::symlink_metadata(results.join("link.raw")).unwrap();
    assert!(second.is_symlink());
    let created = results.join("out.raw");
    assert!(fs::symlink_metadata(&created).unwrap().is_file());
    assert_eq!(read_plots(&fs::read_to_string(&created).unwrap()).len(), 1);
    assert_eq!(fs::read_dir(&results).unwrap().count(), 2);
    assert_eq!(folder.names(), ["deck.cir", "link.raw", "results"]);

    // A link into a missing folder fails and stays.
    let lost = folder.0.join("lost.raw");
    symlink("missing/out.raw", &lost).unwrap();
    let output = raw_cli(&[], &lost, &input);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(fs::symlink_metadata(&lost).unwrap().is_symlink());
    let names = ["deck.cir", "link.raw", "lost.raw", "results"];
    assert_eq!(folder.names(), names);
}
