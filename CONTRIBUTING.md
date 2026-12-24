# Contributing

SPICECraft owns the simulation kernel. Changes to netlist interpretation, executable circuit
assembly, solver behavior, and analysis results belong in `spice-core` so Rust callers share the
same behavior.

Open a GitHub issue describing the expected change and link it in a focused pull request with
`Closes #<issue>`. Include a test at the boundary you changed. When numerical behavior changes,
give the expected result and how you derived it. Have the pull request independently reviewed.
GitHub Actions is switched off for this repository to avoid cost. Run the checks below on your
machine before merging, and give the commit and the results in the pull request.

## Choose the branch

Several versions grow side by side. Each issue has a milestone, and its pull request goes to
the branch of that version:

- `main` holds the earliest version that is not complete.
- `version/v0.1` and the other `version/` branches hold the later ones.

Start your branch from its target. A correction for an earlier version goes there first, and
the maintainer merges it forward into each later version. A version branch is merged into
`main` when all its exit checks in the [roadmap](ROADMAP.md#versions) are met and the version
before it is complete.

GitHub closes an issue by itself only for a merge into `main`. It deletes the branch of each
merged pull request.

## Set up

Use stable Rust for the kernel and Python 3 for the examples. The
[engine checkpoint](CHECKPOINT.md) has checks for a fresh checkout and the rules
to keep when you change the engine.

```sh
scripts/check.sh
```

The script needs Bash. On Windows, use a clone made inside WSL. It stops at the
first failure and also runs the bundled examples, the Python studies and the solvers that are
off by default. When a change can alter a result, also compare with
[ngspice 44.2](NGSPICE.md):

```sh
NGSPICE=/path/to/ngspice scripts/check.sh --reference
```

This also compares the [user decks](scripts/decks) and 300 random circuits with ngspice. When
a deck of a user gives a wrong result, add a short form of it there with its limits. The limits
stand before the first comparison. If a difference has to stay, record its range and its issue.
The [transient decks](scripts/decks/transient) have
[references of their own](NGSPICE.md#transient-decks-with-their-own-references) instead.
`scripts/check.sh` runs them.

Every device that a deck can create needs a physical check in DC, AC and transient analysis,
such as a closed form, a conserved charge or a comparison with ngspice. A new device or model
parameter without these checks is not complete.

Contributions are distributed under the [MIT License](LICENSE). Record the source and licence
of any third-party code or fixtures included in a contribution.
