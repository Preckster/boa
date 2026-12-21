#!/usr/bin/env python3
"""Makes `core/engine/src/builtins/intl/number_format/currency_sign.rs`.

Usage: gen-currency-sign-position.py <cldr-json checkout> > currency_sign.rs

ICU4X 2.1 formats a currency from its positive pattern only, so that a negative value gets the minus
sign between the symbol and the number only through the decimal formatter: `$-1,234.50` in `en-US`,
where CLDR's negative pattern is the positive one with the sign in front (`-$1,234.50`, the default).
A few locales have a negative pattern of their own for the currency, with the sign after the symbol:
`nl` (`€ -1.234,57`), `de-CH` (`EUR-1'234.57`), `es-CL`, `ar` and `he` (after the mark of direction)
and a few more. This reads `numbers.json` of every locale of `cldr-numbers-full` (the standard
currency pattern of the Latin digits, which are the only ones that the fork's data has) and writes
the locales whose placement is not the default and is not the one of the parent either.

The placements are 1: the sign goes right after what the positive pattern has before the number
(`¤ #,##0.00;¤ -#,##0.00`), and 2: the same with the spaces taken out (`¤ #,##0.00;¤-#,##0.00`).
`fy` (sign after the number) and `luy` (`¤-\xa0#`) have a negative pattern that this does not cover.
"""

import glob
import json
import os
import re
import sys

SPACES = " \u00a0"


def classify(standard):
    if ";" not in standard:
        return 0
    positive, negative = standard.split(";")
    number = re.search(r"[#0]", positive)
    assert number is not None, positive
    prefix = positive[: number.start()]
    rest = positive[len(prefix) :]
    if negative == "-" + positive:
        return 0
    if negative == prefix + "-" + rest:
        return 1
    if negative == prefix.rstrip(SPACES) + "-" + rest:
        return 2
    return None


def chain(tag):
    """The tags that the code looks for, the most specific first: language-script-region, language-region,
    language-script and language, without the variants."""
    parts = tag.split("-")
    language, script, region = parts[0], None, None
    for part in parts[1:]:
        if len(part) == 4 and part.isalpha():
            script = part
        elif len(part) == 2 and part.isalpha() or len(part) == 3 and part.isdigit():
            region = part
    out = []
    if script and region:
        out.append(f"{language}-{script}-{region}")
    if region:
        out.append(f"{language}-{region}")
    if script:
        out.append(f"{language}-{script}")
    out.append(language)
    return out


def main():
    base = os.path.join(sys.argv[1], "cldr-json", "cldr-numbers-full", "main")
    kinds = {}
    for path in sorted(glob.glob(os.path.join(base, "*", "numbers.json"))):
        tag = path.split(os.sep)[-2]
        with open(path, encoding="utf-8") as file:
            numbers = json.load(file)["main"][tag]["numbers"]
        kinds[tag] = classify(numbers["currencyFormats-numberSystem-latn"]["standard"])
    unsupported = sorted(tag for tag, kind in kinds.items() if kind is None)

    def resolve(candidates, table):
        for candidate in candidates:
            if candidate in table:
                return table[candidate]
        return 0

    # The shortest tags first, so that the parent of a tag is settled when the tag is looked at.
    table_so_far = {}
    for tag in sorted(kinds, key=lambda t: (len(chain(t)), t)):
        kind = kinds[tag]
        if kind is None:
            continue
        if kind != resolve(chain(tag)[1:] if tag in chain(tag) else chain(tag), table_so_far):
            table_so_far[tag] = kind
    for tag, kind in kinds.items():
        if kind is not None:
            assert resolve(chain(tag), table_so_far) == kind, (tag, kind, resolve(chain(tag), table_so_far))

    print("// This file is made by tools/gen-currency-sign-position.py from CLDR 48 (cldr-json 48.0.0). Do not edit.")
    print(f"// Not covered, because their negative pattern is another one: {', '.join(unsupported)}.")
    print()
    print("/// The locales whose negative currency pattern puts the sign after the symbol, and the locales that")
    print("/// go back to the default under one of them; sorted by the tag. 1: the sign goes after what is before the")
    print("/// number, 2: the same without the spaces.")
    print("pub(super) static SIGN_AFTER_SYMBOL: &[(&str, u8)] = &[")
    for tag in sorted(table_so_far):
        print(f'    ("{tag}", {table_so_far[tag]}),')
    print("];")


if __name__ == "__main__":
    main()
