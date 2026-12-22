"""Check a complete ngspice_reference test log against NGSPICE.md."""

import argparse
from pathlib import Path
import re


def counts(log, documentation):
    declared = re.search(
        r"The ([\d,]+) \[reference tests\]\([^)]*\) compare ([\d,]+) scalar",
        documentation,
    )
    if not declared:
        raise ValueError("Could not find the reference counts in NGSPICE.md")
    expected = tuple(int(s.replace(",", "")) for s in declared.groups())
    results = re.findall(
        r"^test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;",
        log, re.MULTILINE,
    )
    if len(results) != 1:
        raise ValueError("Expected one successful, unfiltered reference test run")
    actual = (int(results[0]), log.count(", ngspice "))
    if actual != expected or min(actual) == 0:
        raise ValueError(
            f"Observed {actual[0]} tests and {actual[1]} comparisons. "
            f"NGSPICE.md declares {expected[0]} tests and {expected[1]} comparisons."
        )
    return actual


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path, help="cargo test output including stderr")
    args = parser.parse_args()
    documentation = Path(__file__).resolve().parents[1] / "NGSPICE.md"
    try:
        tests, comparisons = counts(args.log.read_text(), documentation.read_text())
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(f"Passed {tests:,} reference tests and {comparisons:,} scalar comparisons.")


if __name__ == "__main__":
    main()
