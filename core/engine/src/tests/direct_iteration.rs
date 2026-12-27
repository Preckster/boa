//! A loop asks an array iterator and the iterator of a `for`-`in` loop directly, and `instanceof` asks an ordinary
//! function directly. Nothing that a script can see changes by it. V8 gives the same answers.

use crate::{Context, JsValue, Source, js_string};

/// Runs the scripts, each in a context of its own, and names every one that is wrong.
fn all_true(sources: &[&str]) {
    let mut wrong = Vec::new();
    for source in sources {
        match Context::default().eval(Source::from_bytes(source)) {
            Ok(value) if value.as_boolean() == Some(true) => {}
            other => wrong.push(format!("{source}\n    {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_method_of_the_script_is_called() {
    all_true(&[
        // The inherited method is replaced: before the loop, and too late for a loop that has begun.
        r"const proto = Object.getPrototypeOf([][Symbol.iterator]());
          const old = proto.next;
          let calls = 0;
          proto.next = function () { calls++; return old.call(this); };
          const seen = [];
          for (const x of [1, 2]) seen.push(x);
          const all = [...[3, 4]], from = Array.from([5, 6]), [a, b] = [7, 8];
          calls === 3 + 3 + 3 + 2 && [...seen, all, from, a, b].join() === '1,2,3,4,5,6,7,8'",
        r"const proto = Object.getPrototypeOf([][Symbol.iterator]());
          let calls = 0;
          const seen = [];
          for (const x of [1, 2]) { seen.push(x); proto.next = () => { calls++; return { done: true }; }; }
          calls === 0 && seen.join() === '1,2'",
        // One of the iterator's own, and one that is no function.
        r"const it = [1, 2][Symbol.iterator]();
          it.next = () => ({ done: true });
          [...it].length === 0",
        r"const it = [1, 2][Symbol.iterator]();
          it.next = undefined;
          let name; try { for (const x of it); } catch (e) { name = e.constructor.name; }
          name === 'TypeError'",
        // The built-in method on an object that is no array iterator.
        r"const next = [][Symbol.iterator]().next;
          let name;
          try { for (const x of { [Symbol.iterator]() { return { next }; } }); } catch (e) { name = e.constructor.name; }
          name === 'TypeError'",
    ]);
}

#[test]
fn an_array_iterator_gives_the_same_steps() {
    all_true(&[
        // The loop and the script take turns on one iterator, and a done one stays done.
        r"const a = [1, 2, 3, 4, 5], it = a[Symbol.iterator](), seen = [];
          for (const x of it) { seen.push(x); if (x === 2) seen.push(it.next().value); }
          a.push(6);
          const last = it.next();
          seen.join() === '1,2,3,4,5' && last.done === true && last.value === undefined && [...it].length === 0",
        // Length and elements are read at each step, with holes and getters.
        r"const a = [1, , 3];
          Object.defineProperty(a, 1, { get() { a.push(9); return 'g'; }, configurable: true });
          let seen = ''; for (const x of a) { seen += x; if (seen.length > 8) break; }
          seen === '1g39'",
        r"const log = [];
          const like = { get length() { log.push('l'); return 2; }, get 0() { log.push('0'); return 'a'; }, get 1() { log.push('1'); return 'b'; } };
          const all = [...Array.prototype.values.call(like)];
          log.join('') === 'l0l1l' && all.join() === 'a,b'",
        // Keys and entries; every entry is an array of its own.
        r"const e = [...['a', 'b'].entries()], k = Array.from(['a', 'b'].keys());
          e.join('|') === '0,a|1,b' && e[0] !== e[1] && Array.isArray(e[0]) && k.join() === '0,1'",
        // An error in a step ends the loop without `return`; an error in the body calls it.
        r"let returned = 0;
          Object.getPrototypeOf([][Symbol.iterator]()).return = function () { returned++; return {}; };
          const a = [1]; Object.defineProperty(a, 0, { get() { throw 'step'; } });
          let first, second;
          try { for (const x of a); } catch (e) { first = e + returned; }
          try { for (const x of [1]) throw 'body'; } catch (e) { second = e + returned; }
          first === 'step0' && second === 'body1'",
        r"const buffer = new ArrayBuffer(8, { maxByteLength: 8 }), view = new Uint8Array(buffer, 4, 4);
          let name, steps = 0;
          try { for (const x of view) { steps++; buffer.resize(2); } } catch (e) { name = e.constructor.name; }
          steps === 1 && name === 'TypeError'",
        // `undefined` as an element is not the end.
        r"let n = 0; for (const x of [undefined, undefined]) n++;
          const [a = 'd', b = 'd', c = 'd'] = [undefined, 1];
          n === 2 && a + b + c === 'd1d'",
    ]);
}

#[test]
fn a_result_object_is_made_where_a_script_sees_it() {
    let context = &mut Context::default();
    context
        .eval(Source::from_bytes(
            r"var log = [];
              (async () => {
                  // The iterator of the loop is an array iterator itself, so `await` gets its result object.
                  const own = { [Symbol.asyncIterator]: () => [1, 2][Symbol.iterator]() };
                  for await (const x of own) log.push(x);
                  for await (const x of [Promise.resolve(3), 4]) log.push(x);
                  log.push('end');
              })().catch((e) => log.push(String(e)));
              function* g() { yield* [5, 6]; }
              var delegated = g(), one = delegated.next(), two = delegated.next(), three = delegated.next();",
        ))
        .expect("it runs");
    context.run_jobs().expect("the jobs run");
    let text = context
        .eval(Source::from_bytes(
            "log.join() + ';' + JSON.stringify([one, two, three])",
        ))
        .expect("it runs");
    assert_eq!(
        text,
        JsValue::from(js_string!(
            r#"1,2,3,4,end;[{"value":5,"done":false},{"value":6,"done":false},{"done":true}]"#
        ))
    );
}

#[test]
fn a_for_in_loop_gives_the_same_names() {
    all_true(&[
        r"const o = { b: 1, a: 2, 1: 3, __proto__: { c: 4, a: 5 } }, seen = [];
          for (const k in o) { seen.push(k); if (k === '1') delete o.b; }
          seen.join() === '1,a,c'",
        // In a generator the loop is left and entered again, and can be ended from outside.
        r"function* g() { for (const k in { x: 1, y: 2 }) yield k; }
          const it = g(), first = it.next().value, end = it.return(7);
          [...g()].join() === 'x,y' && first === 'x' && end.value === 7 && end.done",
        r"let seen = ''; for (const a in { x: 1, y: 2 }) for (const b in { p: 1, q: 2 }) { if (b === 'q') continue; seen += a + b; }
          seen === 'xpyp'",
        r"let caught;
          const p = new Proxy({}, { ownKeys() { throw 'keys'; } });
          try { for (const k in p); } catch (e) { caught = e; }
          caught === 'keys'",
    ]);
}

#[test]
fn array_from_makes_the_same_array() {
    all_true(&[
        r"const a = Array.from([1, , 3]);
          a.length === 3 && 1 in a && a[1] === undefined && Object.getPrototypeOf(a) === Array.prototype
              && Object.getOwnPropertyDescriptor(a, 'length').writable",
        r"class Mine extends Array {}
          const a = Mine.from([1, 2]);
          a instanceof Mine && a.length === 2",
        // The length is set on every other object, also when it is right already.
        r"const log = [];
          function C() { return new Proxy([], { set(t, k, v) { log.push(k + v); t[k] = v; return true; } }); }
          Array.from.call(C, [1, 2]);
          log.join() === 'length2'",
        r"function C() { return Object.defineProperty([], 'length', { writable: false }); }
          let name; try { Array.from.call(C, []); } catch (e) { name = e.constructor.name; }
          name === 'TypeError'",
        r"function C() { const a = [1, 2, 3, 4]; return a; }
          const a = Array.from.call(C, [7, 8]);
          a.length === 2 && a.join() === '7,8'",
        r"let caught;
          try { Array.from([1, 2], (x) => { throw x; }); } catch (e) { caught = e; }
          caught === 1",
    ]);
}

#[test]
fn instanceof_gives_the_same_answer() {
    all_true(&[
        r"class A {} class B extends A {}
          const b = new B();
          b instanceof A && b instanceof B && !(new A() instanceof B) && !(1 instanceof A) && !(null instanceof A)
              && b instanceof A.bind() && b instanceof A.bind().bind() && Function instanceof Object",
        r"class Even { static [Symbol.hasInstance](n) { return n % 2 === 0; } }
          2 instanceof Even && !(1 instanceof Even)",
        r"const log = [];
          function F() {}
          const p = new Proxy(F, { get(t, k) { log.push(String(k)); return t[k]; } });
          new F() instanceof p && log.join() === 'Symbol(Symbol.hasInstance),prototype'",
        r"function F() {} F.prototype = 1;
          let name; try { ({}) instanceof F; } catch (e) { name = e.constructor.name; }
          name === 'TypeError' && !(1 instanceof F)",
        // An object that inherits the method and cannot be called.
        r"!({} instanceof Object.create(Function.prototype))",
        // A bound function whose target has a method of its own.
        r"function F() {}
          Object.defineProperty(F, Symbol.hasInstance, { value: () => true });
          1 instanceof F.bind()",
    ]);
}

/// Each bound function goes on with its target. The limit on calls ends it, and not the end of the native stack.
#[test]
fn a_long_chain_of_bound_functions_throws() {
    all_true(&[r"function F() {}
          let f = F;
          // Without a new name each would be longer than the last by `bound `.
          for (let i = 0; i < 20000; i++) f = Object.defineProperty(f.bind(), 'name', { value: 'f' });
          let name; try { ({}) instanceof f; } catch (e) { name = e.constructor.name; }
          name === 'RangeError'"]);
}

/// The method of another realm is called, and its errors are that realm's.
#[test]
fn the_method_of_another_realm_is_called() {
    let context = &mut Context::default();
    let other = context.create_realm().expect("there is memory");
    let old = context.enter_realm(other);
    let values = context
        .eval(Source::from_bytes(
            "globalThis.TypeError.mine = 'other'; const next = [][Symbol.iterator]().next; ({ next, array: [1, 2] })",
        ))
        .expect("it runs");
    context.enter_realm(old);
    context
        .register_global_property(
            js_string!("other"),
            values,
            crate::property::Attribute::all(),
        )
        .expect("it is new");
    let result = context
        .eval(Source::from_bytes(
            r"let mine;
              try { for (const x of { [Symbol.iterator]: () => ({ next: other.next }) }); } catch (e) { mine = e.constructor.mine; }
              [...other.array].join() === '1,2' && mine === 'other'",
        ))
        .expect("it runs");
    assert_eq!(result.as_boolean(), Some(true));
}
