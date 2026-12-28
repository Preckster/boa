# Spike for issue 2245 of project-sisu: a cheaper call (not for merging)

A branch to measure, not to merge. It answers one question: do frames that borrow what they hold, instead of
counting it, make the slow target sites (positions 14 and 26) faster by 5 % or more? **No.** The figures and
the reasons are below, with the design that was weighed.

Base: `preck-0.22` at `263aa912` (the pin of `dev` on 28 December 2026). Measured with `plain_run.rs` (the
features of the browser, no `trace`, release profile with line tables) under Callgrind. Each kernel is a strict
loop of a million turns; "per turn" is the kernel less the empty loop (`empty.js`).

## 1. Where the 1,750 instructions of a turn of `o.m(i)` go

The kernel is `s = (s + o.m(i)) & 65535` with `m(a) { return a + this.k; }`. Self instructions per turn, by
function, with `Context::run` split by the line of the loop that they belong to. The rows add up to 1,748.

| What | Instructions | Where |
| --- | ---: | --- |
| Finding and starting opcodes: 23 per turn instead of 6, 5 of them through a handler | 384 | loop head of `run_simple` 182, leaving and entering it again around each handler 202 |
| Moving values between registers and the stack, each with a count if it points | 190 | `PushTemporary` (3), `PushFromRegister`, `PopIntoRegister` (2), `Move`, `GetArgument`, `SetAccumulator` |
| Two reads by name that the cache answers (`o.m`, `this.k`) | 363 | `handle_get_property_by_name` 239, `InlineCache::get` 124: about 180 each |
| `o`, a constant of the outer function | 109 | `GetName` 55, `unchanged_binding` 54 |
| `this` in a strict method | 76 | a handler (47) and a counted copy (29) |
| `Call` up to the first opcode of `m` | 326 | `handle_call` 63, `function_call` 131, limits 17, `push_frame` 91, copy of the environments 24 |
| `Return` back to the caller | 275 | `handle_return` 166 (it drops the 8 values of the frame one by one), the frame's drop 36, the counts of `this` and the function 45, the opcode 20, the rest 8 |
| The addition | 25 | |

**The frame itself is the smaller part.** The same loop with the body written in place (`inline.js`:
`s + (i + o.k)`) costs 393 per turn, so the call costs 1,357, or about 1,100 without the read of `o.m` and the
`this`. Of these 1,100, building, copying and dropping the frame struct and counting its four pointers is about
250. The other 850 are the protocol of a call: 12 more opcodes to find and start (`this`, function and argument
are pushed, the result popped; the callee moves its argument to a second register, puts its result on the stack
and takes it off again, then needs three opcodes to return), the generic path through `__call__`, and a count
up and down for every value that is pushed and dropped.

The bytecode of `m` shows the waste: `GetArgument r1; Move r1 -> r2; This r4; GetPropertyByName r3; Add r2, r3
-> r1; PushTemporary r1; PopIntoRegister r1; SetAccumulator r1; CheckReturn; Return`. Four of its ten opcodes do
nothing that is needed, and `CheckReturn` matters only in a derived constructor.

`add(i, 1)` (824 per turn) has no frame at all (its body is one operator): `GetName` 109, the four pushes and the
pop with their dispatch, `handle_call` 63, `function_call` up to the test for such a body 79, limits 17,
`call_without_frame` 195 (it drops the four values of the call one by one and evaluates the body), and the
addition through the generic `JsValue::add` 77, not the fast one for two integers.

## 2. The spike: frames that borrow

A frame holds four counted pointers: code block, realm, script or module, and the closed environments. In the
spike they are bitwise copies of the function object's fields (`Lent`, in `vm/call_frame/lent.rs`), counted by
nothing, when it is safe:

- the function object is in the frame's own slot `fp + 1` (not so when a proxy without an `apply` trap calls its
  target: the slot holds the proxy, which a `revoke` can cut from the target during the call);
- the function is neither a generator nor async (their frames are moved into the heap), and its code is not late
  (its first call replaces `code`).

Writing a lent field makes it the frame's own first (copy on write); `duplicate()` makes owned copies; a lent
copy does not count itself as a reference from the heap. Commit 1 builds the frame as before; commit 3 builds it
in place in the list of frames.

| Kernel, millions of instructions for the whole run | Base | Spike 1 | Spike 2 |
| --- | ---: | ---: | ---: |
| `o.m(i)` | 2,042 | 2,147 (+105 a turn) | 2,061 (+19) |
| sloppy `f(i)` with a frame | 1,666 | 1,771 (+105) | 1,684 (+18) |
| `fib(27)`: 635,621 calls | 885 | 951 (+105 a call) | 897 (+19) |
| `add(i, 1)`, no frame | 1,116 | 1,107 (-9) | 1,107 (-9) |
| `new P(i)` | 5,119 | 5,148 (+29) | 5,169 (+50) |
| a call that makes a closure | 6,465 | 6,618 (+153) | 6,528 (+63) |

**What the borrow saves is about 40 instructions a call**: the copy of the environments (24), three counts up
in `function_call` (about 10) and the drop of the frame's pointers (about 7). #1961 found about 30. It is lost
again because the frame grows (a flag beside each lent field, about 30 bytes), and rustc does not build a frame
of that size in place, even with the struct written inside `Vec::push`: it is built on the stack and copied
(`memcpy`), and `resize_with`, `push_mut` and the lent environments are left as calls.
`add(i, 1)` gains 9 only because the realm is no longer cloned before the test for a body without a frame; that
is a one-line mend by itself.

Both forms pass the engine's tests (all passed, 1,609 of them in the library's own) and give the same
output as the base for `stress.js` (calls, closures, exceptions, generators, `await`, a revoked proxy, a
function replaced during its own call, bound functions, callbacks, getters, private names, sloppy `this`,
`arguments`, direct `eval`, `with`, deep recursion and its limit, `new Function`) without collections, and with
the collector set to collect at every allocation, young (1,579 collections in the run) and full (1,639). That
is no proof of the `unsafe` part: a sanitizer run and Test262 were not done.

## 3. Replays of positions 14 and 26

Servoshell of `dev` (pin `263aa912`) with the base and with the second form, one recording of each site, six
replays of each side in turns (A B, B A, ...). The machine allowed no counters of instructions to the user that
ran them, so only the processor time of the script thread was taken, on a machine that other jobs kept at a
load of 18 to 56 on 32 cores:

| Script thread, seconds | Base, median of 6 | Spike 2, median of 6 | Spread of the base |
| --- | ---: | ---: | ---: |
| Position 14 | 26.3 | 26.7 (+1.4 %) | 15.5 to 27.1 |
| Position 26 | 21.2 | 21.9 (+3.6 %) | 11.9 to 23.6 |

At the lowest load (the first pair at 14, load 18) the two were 15.48 and 15.38 s. This does not resolve 1 or
2 %, but a gain of 5 % would have to show against the kernels above, which say +1 % per call, and it does not.
With the call counts of section 4 the kernels give about +0.8 % of instructions at 26 for the second form.

## 4. What it would take for 5 %

At position 26 a visit runs about 124 G instructions and 48.8 M `Return` opcodes, one for each call of a script
function (opcode counts of the replay tools, pin `b66d35d5`). 5 % is 6.2 G: **at least 127 instructions less for
every call.** Calls are a smaller share at position 14 (17 % of its time against 22 % at 26), so it needs at
least as much there. The borrow is worth about 40 at best, 1.6 % at 26, before its costs.

## 5. Frames on the value stack: the design that was weighed

What a full redesign would be, and what each part of the engine asks of it:

- **Layout.** `| this | function | arguments | header | registers |` on the one value stack. The header holds what
  the frame owns that is not a value: return address, the caller's `fp` and `rp`, the argument count, flags,
  `pc`. It is written in place by the call and needs no drop. Iterators to close, the binding stack, the loop
  count and a replaced realm are rare: a side table entered only when they are used, not fields of every frame.
- **Borrowed instead of counted.** Code block, realm, script or module and closed environments are read from the
  function object in the slot `fp + 1`, which is counted and is not written while the frame lives. The
  interpreter keeps raw pointers to them in locals. Only `finished_code` replaces a function's code, and it runs
  before the frame exists; that has to become a rule with an assertion.
- **The collector.** Counting finds the roots, so a borrowed pointer must never be the only way to a value: the
  function object reaches all four, and is itself a counted value on the stack. Young collections and slices
  change nothing then, because no reference is created or removed; a borrowed pointer must never be traced as a
  reference from the heap.
- **Generators and `await`.** Their frames move into the heap and must own what they hold: they take counted
  copies when they are made (`duplicate`), as they do now.
- **Exceptions.** Unwinding drops the values above each handler's height; the header needs nothing.
- **`arguments` and closures.** Both close the open environments; a borrowed closed chain is copied with a count
  at that moment (copy on write), which costs only where an allocation happens anyway.
- **Calls from Rust** (`JsObject::call`, getters, setters, callbacks of built-ins). They push `this`, function
  and arguments the same way, so the slot holds the callee. Proxies without `apply` and other paths that call a
  target other than the slot's object need an owned frame (one pointer comparison).

What such a redesign could win is the frame's own part, about 250 of the 1,100: building, copying and dropping
the frame struct and its four counts. Only a frame without a struct, its header written where it stays, would
win most of it; the spike shows that borrowing within today's struct wins nothing, because the struct is then
copied. That redesign touches about 400 lines that reach a frame (`frame()`, `frame_mut()`, `vm.frames`, `CallFrame`), the generators and the
collector's rules, and it is one change, not a series: the struct cannot be half on the stack. The 850 of the
protocol stay with it unless values on the stack stop being counted too, which is a change of the collector
(the stack scanned as a root instead of counted), of every handler that pops a value and of every `unsafe` read
of a register.

The protocol has a cheaper part that needs no `unsafe`: the bytecode. `return expr` always compiles to
`PushTemporary; PopIntoRegister; SetAccumulator; CheckReturn; Return`, the result of a call is pushed and popped
again, and an argument is often moved to a second register. One opcode that returns a register, and a call that
writes its result into a register, take 4 to 6 opcodes off every call; at about 18 instructions each that is 70
to 110 a call, 3 to 4 % at 26 by the counts above (an estimate, not measured).

## 6. Verdict

**Not worth building.** For `after-switch.md`:

> A call of a script function costs Boa about 1,100 instructions more than the same code written in place.
> Frames that borrow their code, realm, script and environments instead of counting them save about 40 of
> these; a spike of it (fork branch `spike/lean-call-2245`) made calls 1 to 6 % slower, because the larger frame
> is then copied instead of built in place, and replays of 14 and 26 showed no gain. At position 26, 5 % needs
> 127 instructions less for every call. The frame struct as a whole is about 250 of the 1,100; only a frame
> without a struct, written in place on the value stack, could win most of that, and it is one large change of
> every user of `CallFrame` and of the collector's rules, not a series of small steps. Three quarters of a call
> are the protocol around the frame: 12 more opcodes to dispatch, values pushed and popped with a count each, the
> generic call path. The next step for calls is there, without `unsafe`: fewer opcodes for passing the result and
> for returning (an estimated 3 to 4 % at 26), then `this` and the reads that the cache answers within the loop.
