//! TRIAL (issue 2678 of the browser): the conditions under which a translated function may run at all. That its results
//! are those of the interpreter is compared by the example `translate_compare`.

#![cfg(feature = "translate")]
#![allow(missing_docs)]

use boa_engine::{Context, Source, translate};

/// Reads and writes an array, properties and an outer variable, adds a property, and calls out for each remainder.
const CALCULATES: &str = r"
    var outer = 3;
    function mix(list, state, rounds) {
        for (var i = 0; i < rounds; i++) {
            list[i % list.length] = (list[i % list.length] * 31 + state.a) | 0;
            state.a = (state.a ^ (state.a << 5)) >>> 0;
            state.half = (state.a / 2) % 1000.5;
            outer = (outer + i) | 0;
        }
        return state;
    }
    var out = [];
    for (var k = 0; k < 20; k++) {
        var list = [k, 2, 3, 4, 5];
        var state = mix(list, { a: k + 1 }, 9);
        out.push(list.join(), state.a, state.half, outer);
    }
    out.join(';')
";

fn on(settings: translate::Settings) -> translate::Settings {
    translate::Settings {
        after: 1,
        ..settings
    }
}

fn run(text: &str, settings: Option<translate::Settings>) -> (String, translate::Statistics) {
    translate::switch(settings);
    let mut context = Context::default();
    context
        .runtime_limits_mut()
        .set_loop_iteration_limit(1_000_000);
    let text = match context.eval(Source::from_bytes(text)) {
        Ok(value) => value.display().to_string(),
        Err(error) => error.to_string(),
    };
    let statistics = translate::statistics();
    translate::switch(None);
    (text, statistics)
}

#[test]
fn only_valid_modules_are_compiled() {
    let empty = b"\0asm\x01\0\0\0";
    assert!(translate::takes(empty));
    // A function of type () -> () whose body leaves a number behind.
    let wrong = [
        empty.as_slice(),
        &[
            1, 4, 1, 0x60, 0, 0, 3, 2, 1, 0, 10, 6, 1, 4, 0, 0x41, 0, 0x0B,
        ],
    ]
    .concat();
    assert!(!translate::takes(&wrong));
    assert!(!translate::takes(b"\x7fELF"));
}

#[test]
fn nothing_of_a_call_is_left_for_the_next_one() {
    let (plain, _) = run(CALCULATES, None);
    let settings = on(translate::Settings {
        check: true,
        ..Default::default()
    });
    let (translated, statistics) = run(CALCULATES, Some(settings));
    assert_eq!(plain, translated);
    assert!(statistics.runs > 10, "{statistics:#?}");
    assert_eq!(statistics.not_clear, 0);

    // The look at the memory sees it if it is not cleared.
    let (_, statistics) = run(
        CALCULATES,
        Some(translate::Settings {
            fault: 10,
            ..settings
        }),
    );
    assert!(statistics.not_clear > 0, "{statistics:#?}");
}

#[test]
fn a_realm_gets_nothing_of_another_one() {
    let text = "function add(n) { for (var i = 0; i < 3; i++) n = (n + secret) | 0; return n; }
                for (var k = 0; k < 9; k++) add(k);";
    translate::switch(Some(on(translate::Settings {
        check: true,
        ..Default::default()
    })));
    let mut context = Context::default();
    let (first, second) = (context.realm().clone(), context.create_realm().unwrap());
    for (realm, secret) in [(&first, 5), (&second, 7), (&first, 5)] {
        let before = context.enter_realm(realm.clone());
        let text = format!("var secret = {secret}; {text} add(1)");
        let value = context.eval(Source::from_bytes(&text)).unwrap();
        assert_eq!(value.as_i32(), Some(1 + 3 * secret));
        context.enter_realm(before);
    }
    let statistics = translate::statistics();
    translate::switch(None);
    assert!(statistics.runs > 20, "{statistics:#?}");
    assert_eq!(statistics.not_clear, 0);
}

#[test]
fn objects_stay_alive_when_everything_else_is_freed() {
    // The list and the state of each call are held by the call alone.
    let text = CALCULATES.replace(
        "var state = mix(list, { a: k + 1 }, 9);",
        "var state = mix(list = [k, 2, 3, 4, 5], { a: k + 1 }, 9);",
    );
    let (plain, _) = run(&text, None);
    let settings = on(translate::Settings {
        check: true,
        ..Default::default()
    });
    let (translated, statistics) = run(&text, Some(settings));
    assert_eq!(plain, translated);
    // Two for each run and one for each remainder of doubles in it.
    assert!(
        statistics.collections >= 11 * statistics.runs && statistics.runs > 10,
        "{statistics:#?}"
    );
}

#[test]
fn nonsense_from_a_module_makes_ordinary_values_or_is_refused() {
    let (mut runs, mut nonsense) = (0, 0);
    for seed in 1..400 {
        let settings = on(translate::Settings {
            scribble: seed,
            ..Default::default()
        });
        let (_, statistics) = run(CALCULATES, Some(settings));
        runs += statistics.runs;
        nonsense += statistics.nonsense;
    }
    assert!(runs > 100 && nonsense > 100, "{runs} {nonsense}");
}
