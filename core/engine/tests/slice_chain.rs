//! A text that is cut from the text before it, again and again, must not build a
//! chain that overflows the stack when it is dropped.

// `substr` is there with the feature only.
#![cfg(feature = "annex-b")]
#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Source};
use cow_utils::CowUtils;

const STEPS: &str = "1000000";

#[test]
fn a_million_cuts_of_a_cut_text() {
    // Each script gives `true` if the text is what it should be after the loop.
    let scripts = [
        // The text does not get shorter: every step cuts from the step before.
        "let s = 'abc'; for (let i = 0; i < N; i++) s = s.slice(0); s === 'abc'",
        "let s = 'abc'; for (let i = 0; i < N; i++) s = s.substring(0); s === 'abc'",
        "let s = 'abc'; for (let i = 0; i < N; i++) s = s.substr(0); s === 'abc'",
        "let s = 'abc'; for (let i = 0; i < N; i++) s = s.trimStart(); s === 'abc'",
        "let s = 'abc'; for (let i = 0; i < N; i++) s = s.trimEnd(); s === 'abc'",
        "let s = 'abc'; for (let i = 0; i < N; i++) s = s.trim(); s === 'abc'",
        "let s = 'abc'; for (let i = 0; i < N; i++) s = /(.*)/.exec(s)[1]; s === 'abc'",
        "let s = 'abc'; const re = /^/; for (let i = 0; i < N; i++) s = s.slice(re.exec(s).index); s === 'abc'",
        // The other ways to a text that is made of the one before.
        "let s = 'abc'; for (let i = 0; i < N; i++) s = s.split('|')[0]; s === 'abc'",
        "let s = 'abc'; for (let i = 0; i < N; i++) s = [s].join(); s === 'abc'",
        "let s = 'abc'; for (let i = 0; i < N; i++) s = s + ''; s === 'abc'",
        // The text is read piece by piece.
        "let s = 'x'.repeat(N + 1); for (let i = 0; i < N; i++) s = s.slice(1); s === 'x'",
        "let s = 'x'.repeat(N + 1); for (let i = 0; i < N; i++) s = s.substring(1); s === 'x'",
        "let s = 'x'.repeat(N + 1); for (let i = 0; i < N; i++) s = s.substr(1); s === 'x'",
    ];
    for script in scripts {
        let script = script.cow_replace('N', STEPS);
        let mut context = Context::default();
        let value = context
            .eval(Source::from_bytes(script.as_bytes()))
            .unwrap_or_else(|error| panic!("{script}: {error}"));
        assert_eq!(value.as_boolean(), Some(true), "{script}");
    }
}
