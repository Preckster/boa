#!/usr/bin/env python3
"""Makes `core/engine/src/builtins/intl/number_format/currency_digits.rs`.

Usage: gen-currency-digits.py <cldr-json checkout> > currency_digits.rs

The input is the CLDR JSON release that ICU4X 2.1 has its data from (CLDR 48: tag 48.0.0 of
https://github.com/unicode-org/cldr-json). It reads `supplemental/currencyData.json`, the number of digits
of the fraction of each currency (`CurrencyDigits ( currency )` of ECMA-402 asks for it), and writes the
currencies that do not have the default of two.
"""

import json
import os
import sys


def main() -> None:
    path = os.path.join(sys.argv[1], "cldr-json", "cldr-core", "supplemental", "currencyData.json")
    with open(path, encoding="utf-8") as file:
        fractions = json.load(file)["supplemental"]["currencyData"]["fractions"]
    default = int(fractions["DEFAULT"]["_digits"])
    assert default == 2, default
    rows = sorted((code, int(data["_digits"])) for code, data in fractions.items() if code != "DEFAULT")
    rows = [(code, digits) for code, digits in rows if digits != default]

    print("// This file is made by tools/gen-currency-digits.py from CLDR 48 (cldr-json 48.0.0). Do not edit.")
    print()
    print("/// The currencies whose fraction does not have two digits, and the number of digits; sorted by the code.")
    print("pub(super) static CURRENCY_DIGITS: &[(&str, u8)] = &[")
    for code, digits in rows:
        print(f'    ("{code}", {digits}),')
    print("];")


if __name__ == "__main__":
    main()
