#!/usr/bin/env python3
"""Makes `core/engine/src/builtins/intl/display_names/names.bin`, the names of `Intl.DisplayNames`.

Usage: gen-display-names.py <cldr-json release zip> <names.bin>

The input is `cldr-<version>-json-full.zip` of https://github.com/unicode-org/cldr-json, the release that
the other data files are made from (48.2.1). Every locale of the release is taken.

The output is the length of the index (u32, little endian), the index and the blocks. The index has one
line per locale: the locale, its parent (empty for a top-level locale), the start and the length of its
block; or the locale and `=` with the locale that it stands for (`zh-TW` for `zh-Hant-TW`). A block is raw
deflate of lines `kind:code<TAB>name`, sorted by their bytes, with only the lines that differ from the parent.
"""

import json
import sys
import zipfile
import zlib

# The fields of `type: "dateTimeField"`, by their names in CLDR.
FIELDS = ("era", "year", "quarter", "month", "week", "weekday", "day", "dayperiod", "hour", "minute", "second", "zone")


def main() -> None:
    archive = zipfile.ZipFile(sys.argv[1])
    present = set(archive.namelist())

    def load(path: str) -> dict:
        return json.loads(archive.read(path))

    def main_of(package: str, locale: str, name: str) -> dict:
        path = f"{package}/main/{locale}/{name}.json"
        return load(path)["main"][locale] if path in present else {}

    supplemental = "cldr-core/supplemental"
    parents = load(f"{supplemental}/parentLocales.json")["supplemental"]["parentLocales"]["parentLocale"]
    likely = load(f"{supplemental}/likelySubtags.json")["supplemental"]["likelySubtags"]
    all_locales = sorted(
        {path.split("/")[2] for path in present if path.startswith("cldr-localenames-full/main/") and path.count("/") > 2}
    )
    # `und` is the root of CLDR, not a locale that a script can ask for.
    locales = [locale for locale in all_locales if locale != "und"]

    def entries(locale: str) -> dict:
        out = {}

        def put(kind: str, code: str, value: str) -> None:
            assert "\t" not in value and "\n" not in value
            out[f"{kind}:{code}"] = value

        def names(table: dict, kind: str, alternatives: dict) -> None:
            for key, value in table.items():
                code, _, alt = key.partition("-alt-")
                if not alt:
                    put(kind, code, value)
                elif alt in alternatives:
                    put(alternatives[alt], code, value)

        for name, kind, alternatives in (
            ("languages", "l", {"short": "ls"}),
            ("territories", "r", {"short": "rs"}),
            ("scripts", "s", {"short": "ss", "stand-alone": "sa"}),
            ("variants", "v", {}),
        ):
            data = main_of("cldr-localenames-full", locale, name)
            names(data.get("localeDisplayNames", {}).get(name, {}), kind, alternatives)
        display = main_of("cldr-localenames-full", locale, "localeDisplayNames").get("localeDisplayNames", {})
        names(display.get("types", {}).get("calendar", {}), "k", {})
        pattern = display.get("localeDisplayPattern", {})
        if pattern:
            put("p", "", pattern["localePattern"])
            put("q", "", pattern["localeSeparator"])
        currencies = main_of("cldr-numbers-full", locale, "currencies").get("numbers", {}).get("currencies", {})
        for code, currency in currencies.items():
            for kind, key in (("c", "displayName"), ("cs", "symbol"), ("cn", "symbol-alt-narrow")):
                if key in currency:
                    put(kind, code, currency[key])
        fields = main_of("cldr-dates-full", locale, "dateFields").get("dates", {}).get("fields", {})
        for field in FIELDS:
            for kind, suffix in (("f", ""), ("fs", "-short"), ("fn", "-narrow")):
                if "displayName" in fields.get(field + suffix, {}):
                    put(kind, field, fields[field + suffix]["displayName"])
        return out

    known = set(locales)

    def parent_of(locale: str) -> str:
        parent = parents.get(locale)
        while parent is None and "-" in locale:
            locale = locale.rsplit("-", 1)[0]
            parent = parents.get(locale, locale if locale in known else None)
        return parent if parent in known else ""

    full = {locale: entries(locale) for locale in locales}
    index = []
    blocks = bytearray()
    for locale in locales:
        parent = parent_of(locale)
        inherited = full[parent] if parent else {}
        lines = sorted(
            f"{key}\t{value}\n".encode() for key, value in full[locale].items() if inherited.get(key) != value
        )
        compress = zlib.compressobj(9, zlib.DEFLATED, -15)
        block = compress.compress(b"".join(lines)) + compress.flush()
        index.append(f"{locale}\t{parent}\t{len(blocks)}\t{len(block)}\n")
        blocks += block
    # A locale without a script, where its region has another script than its language has: `zh-TW`.
    for short, long in sorted(likely.items()):
        language, _, region = short.partition("-")
        if len(region) not in (2, 3) or language == "und" or short in known:
            continue
        _, script, _ = long.split("-")
        for target in (f"{language}-{script}-{region}", f"{language}-{script}"):
            if target in known:
                index.append(f"{short}\t={target}\n")
                break

    # A locale that CLDR keeps in the file of a shorter one: `en-US` in `en`.
    listed = {line.split("\t")[0] for line in index}
    for short in load("cldr-core/defaultContent.json")["defaultContent"]:
        target = short.rsplit("-", 1)[0]
        if target in known and short not in listed:
            index.append(f"{short}\t={target}\n")
    encoded = "".join(sorted(index)).encode()
    with open(sys.argv[2], "wb") as out:
        out.write(len(encoded).to_bytes(4, "little") + encoded + blocks)
    raw = sum(len(f"{k}\t{v}\n".encode()) for locale in locales for k, v in full[locale].items())
    print(f"{len(locales)} locales, {len(index)} index lines, {len(encoded)} + {len(blocks)} bytes ({raw} before)")


if __name__ == "__main__":
    main()
