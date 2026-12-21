#!/usr/bin/env python3
"""Makes `core/engine/src/builtins/intl/date_time_format/numeric_patterns.rs`.

Usage: gen-numeric-date-patterns.py <cldr-json checkout> > numeric_patterns.rs

The input is the CLDR JSON release that ICU4X 2.1 has its data from (CLDR 48: tag 48.0.0 of
https://github.com/unicode-org/cldr-json, directory cldr-json/cldr-dates-full/main). For every
locale it reads the three patterns of the Gregorian calendar that `Intl.DateTimeFormat` uses when the
script asks for numeric year, month and day and nothing else (`availableFormats` of `yMd`, `yM`, `Md`),
and writes the ones that differ from what the locale gets from its parent (`de-AT` from `de`, `de` from `und`).
"""

import json
import os
import sys

SKELETONS = ("yMd", "yM", "Md")


def main() -> None:
    base = os.path.join(sys.argv[1], "cldr-json", "cldr-dates-full", "main")
    locales = sorted(os.listdir(base), key=lambda name: (name.count("-"), name))
    values = {}
    for name in locales:
        path = os.path.join(base, name, "ca-gregorian.json")
        with open(path, encoding="utf-8") as file:
            data = json.load(file)["main"][name]["dates"]["calendars"]["gregorian"]["dateTimeFormats"]
        formats = data["availableFormats"]
        values[name] = tuple(formats[skeleton] for skeleton in SKELETONS)

    emitted = {}
    for name in locales:
        # `root` is the file of `und`
        key = "und" if name == "root" else name
        parent = key
        inherited = None
        while "-" in parent:
            parent = parent.rsplit("-", 1)[0]
            if parent in emitted:
                inherited = emitted[parent]
                break
        else:
            inherited = emitted.get("und")
        if key == "und" or inherited != values[name]:
            emitted[key] = values[name]

    print("// This file is made by tools/gen-numeric-date-patterns.py from CLDR 48 (cldr-json 48.0.0). Do not edit.")
    print()
    print("/// The `availableFormats` of the Gregorian calendar that a date of numeric year, month and day uses:")
    print("/// the locale, then the patterns for the skeletons `yMd`, `yM` and `Md`.")
    print("/// Only the locales that differ from their parent are in it; it is sorted by the locale.")
    print("pub(super) static PATTERNS: &[(&str, [&str; 3])] = &[")
    for key in sorted(emitted):
        patterns = ", ".join(json.dumps(p, ensure_ascii=False) for p in emitted[key])
        print(f"    ({json.dumps(key)}, [{patterns}]),")
    print("];")


if __name__ == "__main__":
    main()
