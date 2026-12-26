//! The base64 and hexadecimal methods of `Uint8Array`. Test262 has the full set
//! (`uint8array-base64`); these are the cases that a change here breaks first.

#![allow(unused_crate_dependencies)]

use boa_engine::{Context, Source};

/// Checks that each expression is `true`. `error(f)` is the name of what `f` throws, and
/// `set(length, method, ...arguments)` calls a method that writes on an array of that length and
/// gives what it returned or threw, with the bytes.
fn check(expressions: &[&str]) {
    let mut context = Context::default();
    context
        .eval(Source::from_bytes(
            "function error(f) { try { f(); return 'none' } catch (e) { return e.name } }
             function set(length, method, ...rest) {
                 const a = new Uint8Array(length);
                 let r;
                 try { r = a[method](...rest); r = `${r.read},${r.written}` } catch (e) { r = e.name }
                 return `${r}:${a}`;
             }",
        ))
        .expect("the setup runs");
    for expression in expressions {
        let value = context
            .eval(Source::from_bytes(expression))
            .unwrap_or_else(|error| panic!("{expression}: {error}"));
        assert_eq!(value.as_boolean(), Some(true), "{expression}");
    }
}

#[test]
fn only_uint8_array_has_them() {
    check(&[
        "Uint8Array.fromBase64.length === 1 && Uint8Array.fromHex.name === 'fromHex'",
        "Uint8Array.prototype.toBase64.length === 0 && Uint8Array.prototype.setFromHex.length === 1",
        "!('fromHex' in Int8Array) && !('toHex' in Uint8ClampedArray.prototype)",
        "error(() => Uint8Array.prototype.toHex.call(new Uint8ClampedArray(2))) === 'TypeError'",
        "error(() => Uint8Array.prototype.setFromHex.call(new Int8Array(2), '00')) === 'TypeError'",
        "error(() => Uint8Array.prototype.toBase64.call([1])) === 'TypeError'",
        // The result is a `Uint8Array`, whatever `this` is.
        "Uint8Array.fromHex.call(null, '00').constructor === Uint8Array",
    ]);
}

#[test]
fn encodes() {
    check(&[
        "new Uint8Array([]).toBase64() === '' && new Uint8Array([]).toHex() === ''",
        "new Uint8Array([102]).toBase64() === 'Zg=='",
        "new Uint8Array([102, 111]).toBase64() === 'Zm8='",
        "new Uint8Array([102, 111, 111]).toBase64() === 'Zm9v'",
        "new Uint8Array([102]).toBase64({ omitPadding: true }) === 'Zg'",
        "new Uint8Array([102, 111]).toBase64({ omitPadding: 1 }) === 'Zm8'",
        "new Uint8Array([251, 255, 191]).toBase64() === '+/+/'",
        "new Uint8Array([251, 255, 191]).toBase64({ alphabet: 'base64url' }) === '-_-_'",
        "new Uint8Array([0, 15, 160, 255]).toHex() === '000fa0ff'",
        // Only the part of the buffer that the array shows.
        "new Uint8Array(new Uint8Array([1, 2, 3, 4]).buffer, 1, 2).toHex() === '0203'",
        "const shared = new Uint8Array(new SharedArrayBuffer(4), 1, 2); shared.setFromHex('0a0b');
         shared.toHex() === '0a0b' && new Uint8Array(shared.buffer).toHex() === '000a0b00'",
    ]);
}

#[test]
fn decodes() {
    check(&[
        "`${Uint8Array.fromBase64('Zm9v')}` === '102,111,111'",
        "`${Uint8Array.fromBase64(' Z\\tm\\n8\\f=\\r')}` === '102,111'",
        "`${Uint8Array.fromBase64('Zg = = ')}` === '102'",
        "`${Uint8Array.fromBase64('-_-_', { alphabet: 'base64url' })}` === '251,255,191'",
        "error(() => Uint8Array.fromBase64('-_-_')) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('+/+/', { alphabet: 'base64url' })) === 'SyntaxError'",
        // A vertical tab is no white space here, and U+0141 is no `A`.
        "error(() => Uint8Array.fromBase64('Zm9v\\v')) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('Zm9\\u0141')) === 'SyntaxError'",
        "`${Uint8Array.fromHex('00fFA0')}` === '0,255,160'",
        "error(() => Uint8Array.fromHex('0')) === 'SyntaxError'",
        "error(() => Uint8Array.fromHex('0g')) === 'SyntaxError'",
        "error(() => Uint8Array.fromHex('0\\u0130')) === 'SyntaxError'",
    ]);
}

#[test]
fn the_last_chunk() {
    check(&[
        "`${Uint8Array.fromBase64('Zg')}` === '102'",
        "`${Uint8Array.fromBase64('Zh==')}` === '102'",
        "error(() => Uint8Array.fromBase64('Z')) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('Zg=')) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('Z===')) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('Zm9v=')) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('Zg==Zg==')) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('Zm8==')) === 'SyntaxError'",
        "var strict = { lastChunkHandling: 'strict' };
         `${Uint8Array.fromBase64('Zg==', strict)}` === '102'",
        "error(() => Uint8Array.fromBase64('Zg', strict)) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('Zh==', strict)) === 'SyntaxError'",
        "error(() => Uint8Array.fromBase64('Zm9=', strict)) === 'SyntaxError'",
        "var partial = { lastChunkHandling: 'stop-before-partial' };
         ['Z', 'Zg', 'Zg=', 'Zm8'].every(s => Uint8Array.fromBase64(s, partial).length === 0)",
        "`${Uint8Array.fromBase64('Zm9vZg==', partial)}` === '102,111,111,102'",
    ]);
}

#[test]
fn writes_what_fits() {
    check(&[
        "set(4, 'setFromBase64', 'Zm9v') === '4,3:102,111,111,0'",
        "set(3, 'setFromBase64', 'Zm9v Zm9v') === '4,3:102,111,111'",
        // The second chunk has no room, so nothing of it is read.
        "set(5, 'setFromBase64', 'Zm9vZm9v') === '4,3:102,111,111,0,0'",
        "set(4, 'setFromBase64', 'Zm9vZm8=') === '4,3:102,111,111,0'",
        "set(4, 'setFromBase64', 'Zm9vZg==') === '8,4:102,111,111,102'",
        "set(1, 'setFromBase64', 'Zg') === '2,1:102'",
        "set(4, 'setFromBase64', 'Zm9vZm', { lastChunkHandling: 'stop-before-partial' })
             === '4,3:102,111,111,0'",
        "set(0, 'setFromBase64', '#') === '0,0:'",
        "set(2, 'setFromHex', '0a0b0c') === '4,2:10,11'",
        "set(2, 'setFromHex', '0a0bxx') === '4,2:10,11'",
    ]);
}

#[test]
fn writes_what_stands_before_an_error() {
    check(&[
        "set(6, 'setFromBase64', 'Zm9v#') === 'SyntaxError:102,111,111,0,0,0'",
        "set(6, 'setFromBase64', 'Zm9vZh==', { lastChunkHandling: 'strict' })
             === 'SyntaxError:102,111,111,0,0,0'",
        "set(3, 'setFromHex', '0a0bxx') === 'SyntaxError:10,11,0'",
        "set(3, 'setFromHex', '0a0') === 'SyntaxError:0,0,0'",
    ]);
}

#[test]
fn nothing_is_converted() {
    check(&[
        "error(() => Uint8Array.fromHex(new String('00'))) === 'TypeError'",
        "error(() => Uint8Array.fromBase64({ toString() { return '' } })) === 'TypeError'",
        "error(() => Uint8Array.fromBase64('', null)) === 'TypeError'",
        "error(() => new Uint8Array().toBase64('base64')) === 'TypeError'",
        "error(() => new Uint8Array().toBase64({ alphabet: new String('base64') })) === 'TypeError'",
        "error(() => Uint8Array.fromBase64('', { alphabet: 'other' })) === 'TypeError'",
        "error(() => Uint8Array.fromBase64('', { lastChunkHandling: 'other' })) === 'TypeError'",
    ]);
}

#[test]
fn a_getter_that_takes_the_buffer_away() {
    check(&[
        "var a = new Uint8Array(4);
         error(() => a.toBase64({ get alphabet() { a.buffer.transfer() } })) === 'TypeError'",
        "var a = new Uint8Array(4);
         error(() => a.setFromBase64('Zm9v', { get alphabet() { a.buffer.transfer() } }))
             === 'TypeError'",
        // The length is that after the getter ran.
        "var a = new Uint8Array(new ArrayBuffer(8, { maxByteLength: 8 }));
         var r = a.setFromBase64('Zm9vZm9v', { get alphabet() { a.buffer.resize(3) } });
         r.read === 4 && r.written === 3 && `${a}` === '102,111,111'",
        "var a = new Uint8Array(new ArrayBuffer(8, { maxByteLength: 8 }));
         a.toBase64({ get omitPadding() { a.buffer.resize(3) } }) === 'AAAA'",
        "error(() => Uint8Array.prototype.setFromHex.call(
             (() => { const a = new Uint8Array(2); a.buffer.transfer(); return a })(), '00'))
             === 'TypeError'",
    ]);
}

#[test]
fn every_byte_there_and_back() {
    check(&[
        "var all = Uint8Array.from({ length: 5000 }, (_, i) => i * 7 + (i >> 8));
         var same = (b) => b.length === all.length && b.every((x, i) => x === all[i]);
         same(Uint8Array.fromHex(all.toHex()))",
        "same(Uint8Array.fromBase64(all.toBase64(), strict = { lastChunkHandling: 'strict' }))",
        "same(Uint8Array.fromBase64(all.toBase64({ alphabet: 'base64url', omitPadding: true }),
             { alphabet: 'base64url' }))",
        // A text that is not Latin-1 inside is read as well: the slice keeps its UTF-16 units.
        "same(Uint8Array.fromHex(('\\u0141' + all.toHex()).slice(1)))",
    ]);
}
