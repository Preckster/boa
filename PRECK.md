# This repository is a fork of Boa

This is **not the Boa project**, and it is **not affiliated with it**. It is a
fork of [`boa-dev/boa`](https://github.com/boa-dev/boa), kept so that the
browser in [`Preckster/project-sisu`](https://github.com/Preckster/project-sisu)
can depend on a version of the Boa JavaScript engine that has a few changes of
ours. If you want Boa, use Boa: <https://boajs.dev/>.

The reasons for having a fork, and how the browser depends on it, are in
decision record 0003 (`docs/decisions/0003-boa-and-wasmtime.md`) in
`Preckster/project-sisu`.

## Licences

Boa's licences apply here unchanged: the Unlicense or the MIT licence, at your
option. `LICENSE-UNLICENSE` and `LICENSE-MIT` are exactly as in Boa. Boa's
authors keep the credit for their work; the history of Boa up to the tag
`v0.22` is in this repository as it was.

The browser in `Preckster/project-sisu` uses and passes on this code under the
MIT licence. Our own changes in this repository are offered under both of
Boa's licences, like the rest.

## Branches

- `preck-0.22` is the default branch. It starts at the tag `v0.22`
  (`337a3668a0dc86dd401ea20906e782249a64a228`, Boa 0.22.0), with our commits on
  top.
- The branch only moves forward: no forced pushes and no deletion, so that
  every commit that the browser has pinned stays reachable.
- A new release of Boa gets a new branch, for example `preck-0.23`, cut from
  that release's tag. Each topic that is still needed is applied to it again as
  one commit. The old branch stays.

## Rules for changes

- A change reaches `preck-*` only through a pull request in this repository,
  reviewed before it is merged. The pull request says which of Boa's own tests
  were run and gives the Test262 totals.
- **One topic per change.** A topic has a short name, and every commit of it
  starts its subject with that name in square brackets, for example
  `[icu-range] Accept the ICU4X line that SpiderMonkey pins`. Every commit is
  signed off (`git commit -s`).
- `git log --oneline v0.22..preck-0.22` lists our changes, and
  `git diff v0.22..preck-0.22` is the whole difference from Boa 0.22.0.
- Edits to Boa's own files are kept small: no reformatting, no renaming, no
  moving, no marker comments. New code goes into new files where the change
  allows it.
- A topic gets a Cargo feature of its own only if it changes what existing code
  does, or what it costs at run time. With the feature off, the code then still
  behaves as Boa 0.22.0.
- A commit that starts or ends a topic changes that topic's row below in the
  same commit.
- Nothing is opened, commented on or reacted to in any repository of the Boa
  project from here, and nothing is offered to the Boa project, unless the
  owner of this repository has decided so.

## Topics

States: *ours only* (nobody has been asked), *not offered*, *offered*, *taken
from upstream*, *dropped*.

| Topic | What it does | Why we need it | Boa's project on the same subject | State |
| --- | --- | --- | --- | --- |
| `github` | Removes Boa's `.github` directory, with its workflows. | Workflows that arrive with another project's files would run here. | None. Ours by nature. | ours only; never offered |
| `preck` | Adds this file, and a notice at the top of `README.md` that points to it. | So that nobody mistakes this repository for Boa. | None. Ours by nature. | ours only; never offered |
| `collector-control` | Adds the module `boa_gc::control`, which acts on the heap of the calling thread: `threshold` and `set_threshold`, in bytes; `growth` and `set_growth`, which switch off and on the rule that raises the threshold after a collection that leaves more than 70% of it allocated; the counters `bytes_allocated`, `collections` and `live_allocations`; and `unsafe fn shutdown`, which frees the whole heap at the moment the caller chooses, as the end of the thread does, and leaves it empty and usable. One new file (`core/gc/src/control.rs`) with a test beside it (`core/gc/src/control/baseline.rs`), a test in `core/gc/tests/`, and two lines in `core/gc/src/lib.rs`: the one that declares the module, and one more condition on the growth rule in `manage_state`, which is reached only after a collection. The comparison that every allocation makes (`bytes_allocated > threshold`) is unchanged, and while none of the functions is called the collector behaves as in Boa 0.22.0. No Cargo feature. | Three things that the browser needs and Boa 0.22.0 does not offer: to collect at every allocation, so that its memory model can be tested (a threshold of 0 alone does not do it, because the growth rule raises the threshold again); to read what the collector counts, so that pauses and bytes per object can be measured; and to free a thread's heap before the thread ends, because Boa frees it from the destructor of a thread-local, where a value whose `Drop` uses another thread-local may find that one destroyed. | Declined for the present collector, which Boa's project intends to replace with one that it is building in a repository of its own (`boa-dev/oscars`). Decision record 0003, section 2, on that: "A Boa release that replaces `boa_gc` is not taken by moving the pin. It needs a decision record of its own, because it means either redoing milestone 2 on the new model or keeping the present collector in our fork." | ours only; not offered |
| `gc-external-memory` | Adds the module `boa_gc::external_memory`, which acts on the heap of the calling thread: `add` puts a number of bytes that are held outside the heap into the count that the collector compares with its threshold (`control::bytes_allocated`), `subtract` takes them out again, and `bytes` reads how many are in it. `subtract` saturates at zero: it never takes out more than `add` has put in, so the count never falls below the sizes of the heap's own allocations. `add` stops at `LIMIT`, half of the address space. No collection runs in either; the next allocation runs one if the count is above the threshold. Both may be called from a `Drop` or a `Finalize::finalize` that the collector runs, and while the thread ends, because that is where a value gives back the bytes of what it owned; such a call is counted when the collection ends, before the growth rule looks at the count. **What the growth rule does with external bytes that are still held after a collection:** it raises the threshold. A collection cannot free them (only their holder can), so they are in the count after it as they were before, and the rule treats them as it treats live values: if the count is above 70% of the threshold after a collection that the allocator started, the threshold becomes the count divided by 70 and multiplied by 100 (`manage_state` in `core/gc/src/lib.rs`). On a new thread, 10 MiB held make the first threshold of 1 MiB about 14.3 MiB. Boa never lowers the threshold, so it stays there when the bytes are taken back, until `control::set_threshold` sets another. With the rule switched off (`control::set_growth(false)`) and more external bytes held than the threshold, every allocation runs a collection. After `control::shutdown`, external bytes that nothing gave back are still counted. One new file (`core/gc/src/external_memory.rs`), a test in `core/gc/tests/`, two lines in `core/gc/src/lib.rs` (the one that declares the module, and one call at the end of `Collector::collect`, which counts what was added and taken back while the collection ran), and one line in `control.rs` of `collector-control`, in `shutdown`. While neither `add` nor `subtract` is called, the collector behaves as in Boa 0.22.0. No Cargo feature. Needs `collector-control`. | The browser's DOM objects own memory that is not in the collector's heap (buffers, images, canvases), behind objects that are small in it. With SpiderMonkey the browser reports that memory (`AddAssociatedMemory` and `RemoveAssociatedMemory`), so that a page that holds much of it is collected often enough. Boa 0.22.0 counts the sizes of its own allocations only. | Part of what decision record 0003 lists under `collector-control` ("a way to tell it how much Rust memory hangs off an object"), and declined with it for the present collector; see that row. | ours only; not offered |
| `icu-range` | Widens the seventeen ICU4X version requirements in the root `Cargo.toml` from `~2.3.0` and `~2.3.1` to `>=2.1.1, <2.4`. No source file changes. | The browser also contains SpiderMonkey, which pins ICU4X to the 2.1 line. Cargo keeps one copy of a crate per compatible line, so Boa's own requirement of 2.3 cannot be in the same lock file. This stays until SpiderMonkey leaves the browser. | None found. Boa pins one ICU4X line on purpose. | ours only; not offered |
| `gc-from-ref` | Adds `Gc::from_ref`, an `unsafe` function from `&T`, got by dereferencing a `Gc<T>`, to a new counted handle to the same allocation, counted as `Clone` does. `T` may be the parent type (first field of a `#[repr(C)]` struct) of the allocated type, reached through `Gc::cast_unchecked`. A `T` with an alignment above 16 is a compile error. 64-bit targets only: the module is empty on 32-bit targets, where the offset of the value depends on its alignment, so `boa_gc` builds there as before. One new file (`core/gc/src/from_ref.rs`), one line in `core/gc/src/lib.rs` that declares it, and a test in `core/gc/tests/`. No existing function changes; no Cargo feature. | The browser's DOM code makes a handle from a reference about 1,100 times (`Dom::from_ref`, `DomRoot::from_ref`), and nothing public in `boa_gc` gets from the value back to its allocation. | None known; nobody has been asked. | ours only; not offered |
| `raw-handles` | Adds the module `boa_engine::value::raw_handles`, which opens what Boa has as `pub(crate)` in its NaN-boxed value: a `JsObject`, `JsSymbol` or `JsBigInt` as a bare pointer (`NonNull<c_void>`) and back, and a `JsValue` as its 64 bits and back. For each of the three kinds: `*_into_raw` takes the handle and keeps its count, `unsafe *_from_raw` takes the pointer and the count back, `*_as_raw` gives the same pointer from a reference and changes no count, and `unsafe *_ref_from_raw` makes a new handle from a pointer while something else holds the thing. On `JsValue`: `raw_bits` (reads), `into_raw_bits` and `unsafe from_raw_bits`; the address in the bits is exposed, so that the value that `from_raw_bits` makes may be used under the rules of exposed provenance. Two clones of one handle give one pointer; two objects give two. The pair on `Gc` and on `JsString` are public already and are not repeated. Two new files (`core/engine/src/value/raw_handles.rs` with its tests in `raw_handles/tests.rs`, and `core/engine/src/value/inner/nan_boxed/raw_bits.rs`), one line in `core/engine/src/value/mod.rs` that declares the module and one in `nan_boxed.rs` that declares the child. No existing function changes (`JsObject::into_raw` and the others stay `pub(crate)`, and the module calls them). It exists only without the feature `jsvalue-enum`, which is Boa's default, as the functions it opens do. No Cargo feature of its own. | The browser's stand-in for SpiderMonkey's API makes `*mut JSObject` the address of a box of its own that holds a `JsObject`, found again through a table, because Boa 0.22 has no way to turn a `JsObject` into a pointer and back. The boxes are 27 to 29% of the bytes of a wrapped DOM node (`docs/design/boa-swap/milestone-2-check.md`), and the table keeps about 150 bytes for every wrapper ever made. With this topic `*mut JSObject` is the object itself. | Nothing found on 9 December 2026 (record 0003); read again on 12 December: the three functions are still `pub(crate)` on Boa's current source. | ours only; not offered |
| `gc-std-types` | `Trace` and `Finalize` for types of the standard library that Boa 0.22.0 lacks, in a new file `core/gc/src/std_types.rs`: `Rc<T>` and `Arc<T>` (`T: ?Sized`), `RefCell<T>` (`T: ?Sized`), `Duration`, `Range<u64>` and `JoinHandle<()>`; and, behind the new Cargo feature `crossbeam-channel` (off by default, like Boa's other features of this kind), crossbeam's `Sender<T>` (an empty trace). **The rule for a shared owner:** an `Rc` or an `Arc` reports what it holds while its `strong_count` is 1, and nothing while it is shared, so that a handle held once inside something that two heap objects share is never found twice (a handle that is found twice, with a third owner on the stack, is freed while that owner has it). Shared, its handles count as held from outside and stay alive (a cycle through a shared owner is not freed until the owner has one owner again; if all its owners die in one collection, its handles keep one count too many, a leak and not a use after free). A `RefCell` reports what it holds unless it is borrowed mutably, as `GcRefCell` does. The one existing impl that changes is `Cell<T>` in `trace.rs`: it no longer needs `T: Default` (it reads the contents through `Cell::as_ptr` and does not take them out and put them back), and `Rc<str>` leaves the list of empty traces, because the impl of `Rc<T>` covers it (`str` has an empty trace; the behaviour is the same). One new file with a test in `core/gc/tests/std_types.rs`; one line in `core/gc/src/lib.rs`; the feature and the optional dependency in `core/gc/Cargo.toml`. While none of the new impls is used the collector behaves as in Boa 0.22.0. | The browser's scripting code holds handles inside `Rc`, `Arc` and `RefCell` in some 140 files, and cells of `Copy` types that have no `Default` (an `Instant`, enums), and sends on crossbeam channels from fields that are traced. SpiderMonkey's `mozjs` has `Traceable` for `Rc<T>`, `RefCell<T>`, `Duration` and `Cell<T: Copy>`; the stand-in cannot write the same for Boa's `Trace`, because neither the trait nor the types are its own (Rust's orphan rule). Decision: `docs/design/boa-swap/milestone-4.md`, issue 3. | None found. `Trace` for `Rc<T>` is not in Boa's collector, which does not count shared owners; Boa's own code holds its handles in `Gc` and `GcRefCell`. | ours only; not offered |
