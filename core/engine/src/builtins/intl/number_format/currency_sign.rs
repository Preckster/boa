// This file is made by tools/gen-currency-sign-position.py from CLDR 48 (cldr-json 48.0.0). Do not edit.
// Not covered, because their negative pattern is another one: fy, luy.

/// The locales whose negative currency pattern puts the sign after the symbol, and the locales that
/// go back to the default under one of them; sorted by the tag. 1: the sign goes after what is before the
/// number, 2: the same without the spaces.
pub(super) static SIGN_AFTER_SYMBOL: &[(&str, u8)] = &[
    ("ar", 1),
    ("blo", 1),
    ("de-CH", 2),
    ("en-CH", 2),
    ("en-NL", 1),
    ("es-CL", 1),
    ("es-EC", 1),
    ("es-PY", 1),
    ("es-VE", 1),
    ("he", 1),
    ("ie", 1),
    ("it-CH", 2),
    ("kl", 1),
    ("lo", 1),
    ("nl", 1),
    ("sg", 1),
];
