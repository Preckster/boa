#!/usr/bin/env python3
"""Makes `core/engine/src/builtins/intl/lists.rs`.

Usage: gen-intl-lists.py <cldr-json checkout> <zone.tab> > lists.rs, then `cargo fmt`.

The inputs are the CLDR JSON release that ICU4X 2.1 has its data from (CLDR 48: tag 48.0.0 of
https://github.com/unicode-org/cldr-json) and `zone.tab` of the tzdata release that `timezone_provider` is
made from (2025c: tag 2025c of https://github.com/eggert/tz).
"""

import json
import os
import re
import sys

# The names that `calendarPreferenceData` has for a calendar, where BCP 47 has another one.
CALENDAR_NAMES = {"gregorian": "gregory", "ethiopic-amete-alem": "ethioaa"}

# The calendars that `Intl.DateTimeFormat` takes. `islamic` and `islamic-rgsa` are not ones of their own.
CALENDARS = sorted(
    "buddhist chinese coptic dangi ethioaa ethiopic gregory hebrew indian islamic-civil islamic-tbla "
    "islamic-umalqura iso8601 japanese persian roc".split()
)


def main() -> None:
    root, zone_tab = sys.argv[1], sys.argv[2]

    def load(*path: str) -> dict:
        with open(os.path.join(root, "cldr-json", *path), encoding="utf-8") as file:
            return json.load(file)

    def supplemental(name: str, key: str) -> dict:
        return load("cldr-core", "supplemental", f"{name}.json")["supplemental"][key]

    preferences = []
    for region, names in sorted(supplemental("calendarPreferenceData", "calendarPreferenceData").items()):
        names = [CALENDAR_NAMES.get(name, name) for name in names]
        names = [name for name in names if name in CALENDARS]
        if names != ["gregory"]:
            preferences.append((region, names))

    hour_cycles = sorted(
        (key.replace("-", "_"), {"h": "h12", "H": "h23"}[data["_preferred"]])
        for key, data in supplemental("timeData", "timeData").items()
    )

    numbering = sorted(
        name
        for name, data in supplemental("numberingSystems", "numberingSystems").items()
        if data["_type"] == "numeric"
    )

    english = load("cldr-numbers-full", "main", "en", "currencies.json")
    currencies = sorted(
        code for code in english["main"]["en"]["numbers"]["currencies"] if re.fullmatch("[A-Z]{3}", code)
    )

    # The primary identifiers of ECMA-402: every zone of `zone.tab`, `UTC`, and the `Etc/GMT` offsets.
    with open(zone_tab, encoding="utf-8") as file:
        zones = [line.split("\t") for line in file.read().splitlines() if not line.startswith("#")]
    region_zones = sorted((fields[0], fields[2]) for fields in zones)
    offsets = [f"Etc/GMT+{hours}" for hours in range(1, 13)] + [f"Etc/GMT-{hours}" for hours in range(1, 15)]
    time_zones = sorted({zone for _, zone in region_zones} | set(offsets) | {"UTC"})

    def strings(name: str, doc: str, values: list) -> None:
        print()
        print(f"/// {doc}")
        print(f"pub(super) static {name}: &[&str] = &[")
        for value in values:
            print(f'    "{value}",')
        print("];")

    def pairs(name: str, doc: str, values: list) -> None:
        print()
        print(f"/// {doc}")
        print(f"pub(super) static {name}: &[(&str, &str)] = &[")
        for first, second in values:
            print(f'    ("{first}", "{second}"),')
        print("];")

    print("// This file is made by tools/gen-intl-lists.py from CLDR 48 (cldr-json 48.0.0) and tzdata 2025c.")
    print("// Do not edit.")
    strings("CALENDARS", "The calendars of `Intl.DateTimeFormat`; sorted.", CALENDARS)
    strings("CURRENCIES", "The currencies that have an English name; sorted.", currencies)
    strings("NUMBERING_SYSTEMS", "The numbering systems with ten digits; sorted.", numbering)
    strings("TIME_ZONES", "The primary time zone identifiers; sorted.", time_zones)
    pairs("REGION_TIME_ZONES", "The time zones of each region; sorted.", region_zones)
    pairs(
        "HOUR_CYCLES",
        "The preferred hour cycle of a region, or of a language in a region (`fr_CA`); sorted.",
        hour_cycles,
    )
    print()
    print("/// The calendars in use in the regions where that is not just the Gregorian one; sorted.")
    print("pub(super) static CALENDAR_PREFERENCES: &[(&str, &[&str])] = &[")
    for region, names in preferences:
        quoted = ", ".join(f'"{name}"' for name in names)
        print(f'    ("{region}", &[{quoted}]),')
    print("];")


if __name__ == "__main__":
    main()
