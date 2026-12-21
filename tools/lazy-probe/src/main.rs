//! Measurement program for issue Preckster/project-sisu#496. A prototype for a measurement, not for
//! merging.
//!
//! Runs files like `preck-js-measure` does on Boa (the same options: `--prelude FILE`, `--after EXPR`,
//! `--loop-limit N`; the files in the order given), and in addition says, for each file, where the
//! time of Boa went (parse, scope analysis, compile, run) and how much of the parse and compile time
//! was spent on function bodies that were never called by the end of the process.
//!
//! Output, tab separated:
//!
//!   STEP <file> <ok|threw|aborted> <total ms> <parse ms> <scope ms> <compile ms> <run ms>
//!   LAZY <file> <fields, see `LAZY_FIELDS`>
//!
//! The LAZY lines come at the end, because whether a function was called is known only then (the
//! listeners and timers of the `after` step call functions of earlier files).

use std::time::{Duration, Instant};

use boa_ast::lazy_probe::{self, CompileRec, ParseRec};
use boa_engine::{Context, Script, Source};

const LAZY_FIELDS: &str = "file src_utf16 fn_count fn_called fn_maximal_uncalled fn_bytes_outer fn_bytes_uncalled \
parse_bodies_ms parse_uncalled_ms compile_fn_ms compile_uncalled_ms lex_uncalled_ms lex_uncalled_tokens lex_failed \
lex_all_ms lex_all_tokens duplicates unmatched";

struct StepTimes {
    name: String,
    total: Duration,
    parse: Duration,
    scope: Duration,
    optimize: Duration,
    compile: Duration,
    run: Duration,
    kind: &'static str,
    /// Range of the parse and compile records that belong to the step.
    parse_range: (usize, usize),
    compile_range: (usize, usize),
    /// The source as UTF-16 code units, for the linear positions.
    units: Vec<u16>,
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn ms_ns(ns: u64) -> f64 {
    ns as f64 / 1e6
}

fn step(context: &mut Context, name: &str, text: &str, want_value: bool, steps: &mut Vec<StepTimes>) -> String {
    let marks_before = lazy_probe::marks();
    let started = Instant::now();
    let parsed = Script::parse(Source::from_bytes(text.as_bytes()), None, context);
    let parse = started.elapsed();
    let marks_parsed = lazy_probe::marks();
    let mut record = StepTimes {
        name: name.to_owned(),
        total: Duration::ZERO,
        parse,
        scope: Duration::from_nanos(marks_parsed.2 - marks_before.2),
        optimize: Duration::from_nanos(marks_parsed.3 - marks_before.3),
        compile: Duration::ZERO,
        run: Duration::ZERO,
        kind: "threw",
        parse_range: (marks_before.0, marks_parsed.0),
        compile_range: (marks_before.1, marks_parsed.1),
        units: text.encode_utf16().collect(),
    };
    let mut value_text = String::new();
    match parsed {
        Err(_) => {}
        Ok(script) => {
            let compile_started = Instant::now();
            let compiled = script.codeblock(context);
            record.compile = compile_started.elapsed();
            record.compile_range.1 = lazy_probe::marks().1;
            if compiled.is_ok() {
                let run_started = Instant::now();
                let result = script.evaluate(context);
                let jobs = context.run_jobs();
                record.run = run_started.elapsed();
                match result.and_then(|value| jobs.map(|()| value)) {
                    Ok(value) => {
                        record.kind = "ok";
                        if want_value {
                            value_text = value
                                .to_string(context)
                                .map(|text| text.to_std_string_escaped())
                                .unwrap_or_default();
                        }
                    }
                    Err(error) => {
                        record.kind = if error.to_string().contains("RuntimeLimitError") {
                            "aborted"
                        } else {
                            "threw"
                        };
                    }
                }
            }
        }
    }
    record.total = started.elapsed();
    steps.push(record);
    value_text
}

#[derive(Clone, Copy)]
struct Func {
    span: [u32; 4],
    called: bool,
    parse_ns: u64,
    linear: Option<[usize; 2]>,
    compile_ns: u64,
}

fn key(span: &[u32; 4]) -> ((u32, u32), (u32, u32)) {
    ((span[0], span[1]), (span[2], span[3]))
}

fn analyse(step: &StepTimes, parse: &[ParseRec], compile: &[CompileRec], report: &lazy_probe::Report) {
    let parses = &parse[step.parse_range.0..step.parse_range.1];
    let compiles = &compile[step.compile_range.0..step.compile_range.1];

    // Parse records by span. A body that was parsed twice (backtracking) is counted once, with the
    // time of the last parse; the number of such bodies is reported.
    let mut by_span: std::collections::HashMap<[u32; 4], ParseRec> = std::collections::HashMap::new();
    let mut duplicates = 0;
    for rec in parses {
        if by_span.insert(rec.span, *rec).is_some() {
            duplicates += 1;
        }
    }
    // Every function that was compiled, with what the parser knew of its body.
    let mut funcs: Vec<Func> = Vec::new();
    let mut unmatched = 0;
    for rec in compiles {
        let parsed = by_span.get(&rec.span);
        if parsed.is_none() {
            unmatched += 1;
        }
        funcs.push(Func {
            span: rec.span,
            called: report.was_called(rec.id),
            parse_ns: parsed.map_or(0, |p| p.ns),
            linear: parsed.map(|p| p.linear),
            compile_ns: rec.ns,
        });
    }
    // Outermost first: by start ascending, end descending.
    funcs.sort_by(|a, b| {
        let (a_start, a_end) = key(&a.span);
        let (b_start, b_end) = key(&b.span);
        a_start.cmp(&b_start).then(b_end.cmp(&a_end))
    });
    let contains = |outer: &[u32; 4], inner: &[u32; 4]| {
        let (o_start, o_end) = key(outer);
        let (i_start, i_end) = key(inner);
        o_start <= i_start && i_end <= o_end
    };
    let mut stack: Vec<usize> = Vec::new();
    let mut outer = vec![false; funcs.len()];
    let mut maximal_uncalled = vec![false; funcs.len()];
    for index in 0..funcs.len() {
        while let Some(&top) = stack.last() {
            if contains(&funcs[top].span, &funcs[index].span) {
                break;
            }
            stack.pop();
        }
        match stack.last() {
            None => {
                outer[index] = true;
                maximal_uncalled[index] = !funcs[index].called;
            }
            Some(&parent) => {
                maximal_uncalled[index] = !funcs[index].called && funcs[parent].called;
            }
        }
        stack.push(index);
    }

    let linear_len = |f: &Func| f.linear.map_or(0, |l| l[1].saturating_sub(l[0]));
    let fn_count = funcs.len();
    let fn_called = funcs.iter().filter(|f| f.called).count();
    let fn_maximal = maximal_uncalled.iter().filter(|m| **m).count();
    let mut bytes_outer = 0;
    let mut bytes_uncalled = 0;
    let mut parse_bodies = 0_u64;
    let mut parse_uncalled = 0_u64;
    let mut compile_outer = 0_u64;
    let mut compile_uncalled = 0_u64;
    let mut pieces: Vec<String> = Vec::new();
    for (index, f) in funcs.iter().enumerate() {
        if outer[index] {
            bytes_outer += linear_len(f);
            parse_bodies += f.parse_ns;
            compile_outer += f.compile_ns;
        }
        if maximal_uncalled[index] {
            bytes_uncalled += linear_len(f);
            parse_uncalled += f.parse_ns;
            compile_uncalled += f.compile_ns;
            if let Some(l) = f.linear {
                if l[1] <= step.units.len() && l[0] < l[1] {
                    pieces.push(String::from_utf16_lossy(&step.units[l[0]..l[1]]));
                }
            }
        }
    }
    // The least a pre-parser has to do on those bodies: tokenise them.
    let mut interner = boa_interner::Interner::default();
    let mut lex_tokens = 0_u64;
    let mut lex_failed = 0_u64;
    let started = Instant::now();
    for piece in &pieces {
        match boa_parser::lazy_probe::lex_only(piece, &mut interner) {
            Some(count) => lex_tokens += count,
            None => lex_failed += 1,
        }
    }
    let lex_uncalled = started.elapsed();
    // And the whole file, for scale.
    let whole = String::from_utf16_lossy(&step.units);
    let started = Instant::now();
    let lex_all_tokens = boa_parser::lazy_probe::lex_only(&whole, &mut interner).unwrap_or(0);
    let lex_all = started.elapsed();

    println!(
        "LAZY\t{}\t{}\t{fn_count}\t{fn_called}\t{fn_maximal}\t{bytes_outer}\t{bytes_uncalled}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{lex_tokens}\t{lex_failed}\t{:.3}\t{lex_all_tokens}\t{duplicates}\t{unmatched}",
        step.name,
        step.units.len(),
        ms_ns(parse_bodies),
        ms_ns(parse_uncalled),
        ms_ns(compile_outer),
        ms_ns(compile_uncalled),
        ms(lex_uncalled),
        ms(lex_all),
    );
}

fn read_text(path: &str) -> String {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            eprintln!("lazy-probe: cannot read {path}: {error}");
            std::process::exit(2);
        }
    }
}

fn main() {
    let mut preludes = Vec::new();
    let mut after = None;
    let mut files = Vec::new();
    let mut loop_limit = 10_000_000_u64;
    let mut short: Vec<String> = Vec::new();
    let mut short_divisor = 20_u64;
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--loop-limit" => loop_limit = args.next().expect("a value").parse().expect("a number"),
            "--short" => short.push(args.next().expect("a value")),
            "--short-divisor" => {
                short_divisor = args.next().expect("a value").parse().expect("a number");
            }
            "--prelude" => preludes.push(args.next().expect("a value")),
            "--after" => after = Some(args.next().expect("a value")),
            "--fields" => {
                println!("{LAZY_FIELDS}");
                return;
            }
            file => files.push(file.to_owned()),
        }
    }
    let preludes: Vec<String> = preludes.iter().map(|p| read_text(p)).collect();
    let files: Vec<(String, String)> = files
        .iter()
        .map(|path| {
            (
                path.rsplit('/').next().unwrap_or(path).to_owned(),
                read_text(path),
            )
        })
        .collect();

    let mut context = Context::default();
    context.runtime_limits_mut().set_loop_iteration_limit(loop_limit);
    for text in &preludes {
        let mut ignored = Vec::new();
        step(&mut context, "prelude", text, false, &mut ignored);
        if ignored.last().is_none_or(|s| s.kind != "ok") {
            eprintln!("lazy-probe: the prelude failed");
            std::process::exit(2);
        }
    }
    // The prelude's functions are not what is measured, but they are in the same tables: the
    // marks keep them apart.
    lazy_probe::start();
    let mut steps = Vec::new();
    for (name, text) in &files {
        let divisor = if short.iter().any(|s| s == name) { short_divisor.max(1) } else { 1 };
        context
            .runtime_limits_mut()
            .set_loop_iteration_limit(loop_limit / divisor);
        step(&mut context, name, text, false, &mut steps);
        let s = steps.last().expect("a step");
        println!(
            "STEP\t{}\t{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}",
            s.name,
            s.kind,
            ms(s.total),
            ms(s.parse),
            ms(s.scope),
            ms(s.optimize),
            ms(s.compile),
            ms(s.run)
        );
    }
    if let Some(expression) = &after {
        context.runtime_limits_mut().set_loop_iteration_limit(loop_limit);
        let value = step(&mut context, "after", expression, true, &mut steps);
        let s = steps.last().expect("a step");
        println!(
            "STEP\t{}\t{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}",
            s.name,
            s.kind,
            ms(s.total),
            ms(s.parse),
            ms(s.scope),
            ms(s.optimize),
            ms(s.compile),
            ms(s.run)
        );
        for line in value.lines() {
            println!("PRINT\t{line}");
        }
    }
    let report = lazy_probe::finish();
    for s in &steps {
        analyse(s, &report.parse, &report.compile, &report);
    }
    std::process::exit(0);
}
