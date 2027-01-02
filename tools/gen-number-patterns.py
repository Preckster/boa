#!/usr/bin/env python3
"""Makes `core/engine/src/builtins/intl/number_format/patterns.rs`: what `Intl.NumberFormat` needs of
CLDR and ICU4X's data does not have.

Usage: gen-number-patterns.py <cldr-json checkout> > patterns.rs

The input is the CLDR JSON release 48.2 (https://github.com/unicode-org/cldr-json):
`cldr-json/cldr-numbers-full/main/*/numbers.json` and `cldr-json/cldr-core/supplemental/likelySubtags.json`.

For each locale: whether the accounting format puts a negative amount in parentheses (in Latin
digits, and in the digits of the locale), the separator of a range, and the sign of an approximate
number. Only the locales that differ from the one they fall back to are written.
"""

import json
import os
import re
import sys

DEFAULT = (False, False, "\u2013", "~")


def main() -> None:
    base = os.path.join(sys.argv[1], "cldr-json")
    main_dir = os.path.join(base, "cldr-numbers-full", "main")

    data = {}
    for name in os.listdir(main_dir):
        with open(os.path.join(main_dir, name, "numbers.json"), encoding="utf-8") as file:
            numbers = json.load(file)["main"][name]["numbers"]
        native = numbers["defaultNumberingSystem"]

        def parentheses(system: str) -> bool:
            pattern = numbers.get(f"currencyFormats-numberSystem-{system}", {}).get("accounting", "")
            return "(" in pattern.partition(";")[2]

        misc = numbers[f"miscPatterns-numberSystem-{native}"]
        separator = re.fullmatch(r"\{0\}(.*)\{1\}", misc["range"]).group(1)
        # The symbol, as ICU writes it, and not the pattern `miscPatterns.approximately`.
        approximately = numbers[f"symbols-numberSystem-{native}"]["approximatelySign"]
        data[name] = (parentheses("latn"), parentheses(native), separator, approximately)

    # `zh-TW` for `zh-Hant`: the name without the script where the region alone stands for it.
    path = os.path.join(base, "cldr-core", "supplemental", "likelySubtags.json")
    with open(path, encoding="utf-8") as file:
        likely = json.load(file)["supplemental"]["likelySubtags"]
    for name, full in likely.items():
        parts = name.split("-")
        if len(parts) != 2 or len(parts[1]) == 4 or parts[0] == "und" or name in data:
            continue
        language, script, region = full.split("-")[:3]
        for source in (f"{language}-{script}-{region}", f"{language}-{script}"):
            if source in data:
                data[name] = data[source]
                break
    for name in list(data):
        parts = name.split("-")
        if len(parts) == 3 and len(parts[1]) == 4:
            short = f"{parts[0]}-{parts[2]}"
            if likely.get(short, "").split("-")[1:2] == [parts[1]]:
                data.setdefault(short, data[name])

    def inherited(name: str) -> tuple:
        """What the lookup of `patterns.rs` finds where `name` has no entry of its own."""
        parts = name.split("-")
        while len(parts) > 1:
            parts.pop()
            shorter = "-".join(parts)
            if shorter in data:
                return data[shorter]
        return DEFAULT

    def text(value: str) -> str:
        return "".join(c if " " <= c <= "~" else f"\\u{{{ord(c):x}}}" for c in value)

    print("// This file is made by tools/gen-number-patterns.py from CLDR 48 (cldr-json 48.2). Do not edit.")
    print()
    print("/// `(locale, parentheses with Latin digits, parentheses with its own digits, separator of a")
    print("/// range, sign of an approximate number)`, sorted by the locale; the locales that differ from")
    print("/// the one they fall back to.")
    print("#[rustfmt::skip]")
    print("pub(super) static PATTERNS: &[(&str, bool, bool, &str, &str)] = &[")
    for name, value in sorted(data.items()):
        if value != inherited(name):
            latin, native, separator, approximately = value
            print(
                f'    ("{name}", {str(latin).lower()}, {str(native).lower()}, '
                f'"{text(separator)}", "{text(approximately)}"),'
            )
    print("];")


if __name__ == "__main__":
    main()
