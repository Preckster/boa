# Random scripts

`core/engine/tests/random_scripts.rs` makes scripts from seeds and runs them. It looks for panics of
the engine, and its output shows where two builds differ. A seed gives the same script in every build,
as long as the generator itself is the same.

There are six kinds of run:

- **expressions**: one expression in some context, parsed and printed back (the grammar);
- **programs**: names, bindings, `eval`, `with`, closures and classes, run with limits on loops and
  recursion;
- **late**: the same programs, each run twice with and twice without `Context::set_late_functions(true)`; a program
  that does not give the same both times counts as a panic. It is also read again in other realms of one
  context, at the same place, after other code and inside a function;
- **modules**: `using` declarations in a module, run;
- **late-strings**: the programs as the text of an indirect `eval` and as the body of a `Function`, with and
  without late functions, compared like **late**;
- **late-modules**: the programs in strict code as modules, compared the same way.

Programs and modules write `using` and `await using` in every place where one can be written.

The short run is part of the ordinary tests (3,000 scripts of each kind):

```sh
cargo test -p boa_engine --features annex-b --test random_scripts
```

## The long run

```sh
RANDOM_COUNT=1000000 RANDOM_OUT=/some/directory \
  cargo test --release -p boa_engine --features annex-b --test random_scripts \
  -- --ignored --nocapture
```

It runs `RANDOM_COUNT` scripts of **each** kind on all processors and fails if any panicked.

| Variable | Meaning | Default |
| --- | --- | --- |
| `RANDOM_COUNT` | how many seeds | 100000 |
| `RANDOM_FROM` | the first seed | 0 |
| `RANDOM_OUT` | an existing directory for a file of each kind (`programs.txt`), one line per seed: the result, the error or the panic | not written |
| `RANDOM_SHOW` | a seed: print its scripts and what they give, and run nothing else | |

A panic that the engine cannot unwind from (a stack overflow, running out of memory) ends the whole
run.

## Comparing two builds

Run the long run on both, with the same `RANDOM_COUNT` and `RANDOM_FROM` and a directory for each,
and compare:

```sh
diff before/programs.txt after/programs.txt
```

The generator must be the same on both sides: copy the newer `random_scripts.rs` into the older tree.
After a change to the generator, seeds give other scripts.

A difference is a change of behaviour, not yet a fault: `RANDOM_SHOW` prints the script, and another
engine (SpiderMonkey, V8) says which side is right.
