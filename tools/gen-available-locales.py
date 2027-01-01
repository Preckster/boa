#!/usr/bin/env python3
"""Makes `core/engine/src/builtins/intl/locale/available.rs`, the locales that `Intl` can give back.

Usage: gen-available-locales.py <cldr-json checkout> > available.rs

The input is the CLDR JSON release that the other data files are made from (48.2.1, tag 48.2.1 of
https://github.com/unicode-org/cldr-json): `availableLocales.json`, `defaultContent.json` and
`likelySubtags.json` of `cldr-json/cldr-core`.

ICU4X's data has an entry only for a locale whose data differs from its parent's, so it cannot say that
`de-DE` is a locale and `de-US` is none. CLDR can. The list has three kinds of names, as ICU's has:

1. the locales of CLDR (`de`, `de-AT`, `zh-Hant`), without the few with a variant;
2. the locales whose content is that of their parent (`de-DE`, `ar-001`, `zh-Hans-CN`);
3. of both, the name without the script where the region alone stands for it (`zh-TW`, `sr-RS`).
"""

import json
import os
import re
import sys

NAME = re.compile(r"([a-z]{2,3})(?:-([A-Z][a-z]{3}))?(?:-([A-Z]{2}|[0-9]{3}))?")


def main() -> None:
    base = os.path.join(sys.argv[1], "cldr-json", "cldr-core")

    def load(*path: str) -> dict:
        with open(os.path.join(base, *path), encoding="utf-8") as file:
            return json.load(file)

    names = load("availableLocales.json")["availableLocales"]["full"] + load("defaultContent.json")["defaultContent"]
    likely = load("supplemental", "likelySubtags.json")["supplemental"]["likelySubtags"]

    def likely_script(language: str, region: str) -> str:
        found = likely.get(f"{language}-{region}") or likely[language]
        return found.split("-")[1]

    locales = set()
    for name in names:
        match = NAME.fullmatch(name)
        if match is None or name == "und":
            continue
        locales.add(name)
        language, script, region = match.groups()
        if script and region and likely_script(language, region) == script:
            locales.add(f"{language}-{region}")

    print("// This file is made by tools/gen-available-locales.py from CLDR 48 (cldr-json 48.2.1). Do not edit.")
    print()
    print("/// The names of the locales of CLDR, sorted.")
    print("#[rustfmt::skip]")
    print("pub(super) static LOCALES: &[&str] = &[")
    line = "   "
    for name in sorted(locales):
        item = f' "{name}",'
        if len(line) + len(item) > 100:
            print(line)
            line = "   "
        line += item
    print(line)
    print("];")


if __name__ == "__main__":
    main()
