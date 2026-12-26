//! The base64 and hexadecimal methods of `Uint8Array`.
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!  - [Proposal][proposal]
//!
//! [spec]: https://tc39.es/ecma262/#sec-uint8array.prototype.tobase64
//! [proposal]: https://tc39.es/proposal-arraybuffer-base64/spec/

use std::{borrow::Cow, sync::atomic::Ordering};

use super::{BuiltinTypedArray, TypedArray, TypedArrayKind, Uint8Array};
use crate::{
    Context, JsArgs, JsExpect, JsNativeError, JsResult, JsString, JsValue,
    builtins::{
        BuiltInConstructor,
        array_buffer::utils::{SliceRef, memcpy},
        builder::BuiltInConstructorWithPrototype,
        options::get_options_object,
    },
    js_string,
    object::JsObject,
    string::{JsStr, JsStrVariant, check_len},
};

/// How many methods [`init`] adds to the constructor.
pub(super) const STATIC_METHODS: usize = 2;
/// How many methods [`init`] adds to the prototype.
pub(super) const METHODS: usize = 4;

/// Adds the methods to the constructor `Uint8Array` and to its prototype.
pub(super) fn init(
    builder: BuiltInConstructorWithPrototype<'_>,
) -> BuiltInConstructorWithPrototype<'_> {
    builder
        .static_method(from_base64, js_string!("fromBase64"), 1)
        .static_method(from_hex, js_string!("fromHex"), 1)
        .method(set_from_base64, js_string!("setFromBase64"), 1)
        .method(set_from_hex, js_string!("setFromHex"), 1)
        .method(to_base64, js_string!("toBase64"), 0)
        .method(to_hex, js_string!("toHex"), 0)
}

/// The option `alphabet`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alphabet {
    Base64,
    Base64Url,
}

impl Alphabet {
    /// Reads the option from `options`. It is not converted to a string.
    fn get(options: &JsObject, context: &mut Context) -> JsResult<Self> {
        let value = options.get(js_string!("alphabet"), context)?;
        if value.is_undefined() {
            return Ok(Self::Base64);
        }
        match value.as_string() {
            Some(s) if s == js_string!("base64") => Ok(Self::Base64),
            Some(s) if s == js_string!("base64url") => Ok(Self::Base64Url),
            _ => Err(JsNativeError::typ()
                .with_message("`alphabet` must be \"base64\" or \"base64url\"")
                .into()),
        }
    }

    const fn characters(self) -> &'static [u8; 64] {
        match self {
            Self::Base64 => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/",
            Self::Base64Url => b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_",
        }
    }

    /// The six bits that a character stands for.
    fn value(self, unit: u16) -> Option<u8> {
        let byte = u8::try_from(unit).ok()?;
        match (byte, self) {
            (b'A'..=b'Z', _) => Some(byte - b'A'),
            (b'a'..=b'z', _) => Some(byte - b'a' + 26),
            (b'0'..=b'9', _) => Some(byte - b'0' + 52),
            (b'+', Self::Base64) | (b'-', Self::Base64Url) => Some(62),
            (b'/', Self::Base64) | (b'_', Self::Base64Url) => Some(63),
            _ => None,
        }
    }
}

/// The option `lastChunkHandling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LastChunkHandling {
    Loose,
    Strict,
    StopBeforePartial,
}

impl LastChunkHandling {
    /// Reads the option from `options`. It is not converted to a string.
    fn get(options: &JsObject, context: &mut Context) -> JsResult<Self> {
        let value = options.get(js_string!("lastChunkHandling"), context)?;
        if value.is_undefined() {
            return Ok(Self::Loose);
        }
        match value.as_string() {
            Some(s) if s == js_string!("loose") => Ok(Self::Loose),
            Some(s) if s == js_string!("strict") => Ok(Self::Strict),
            Some(s) if s == js_string!("stop-before-partial") => Ok(Self::StopBeforePartial),
            _ => Err(JsNativeError::typ()
                .with_message(
                    "`lastChunkHandling` must be \"loose\", \"strict\" or \"stop-before-partial\"",
                )
                .into()),
        }
    }
}

/// What came out of a text: the bytes, how many code units of the text they are made of, and
/// the error that ended it. `setFromBase64` and `setFromHex` write the bytes before the error.
#[derive(Debug)]
struct Decoded {
    read: usize,
    bytes: Vec<u8>,
    error: Option<&'static str>,
}

impl Decoded {
    /// The bytes, or the error as a `SyntaxError`.
    fn into_bytes(self) -> JsResult<Vec<u8>> {
        self.check()?;
        Ok(self.bytes)
    }

    fn check(&self) -> JsResult<()> {
        match self.error {
            Some(message) => Err(JsNativeError::syntax().with_message(message).into()),
            None => Ok(()),
        }
    }
}

/// An empty list with room for `len` bytes, or a `RangeError`.
fn reserve(len: usize) -> JsResult<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|e| {
        JsNativeError::range().with_message(format!("couldn't allocate the bytes: {e}"))
    })?;
    Ok(bytes)
}

/// The code unit of `text` at `index`, which has to be in the text.
fn unit_at(text: JsStr<'_>, index: usize) -> u16 {
    match text.variant() {
        JsStrVariant::Latin1(units) => units[index].into(),
        JsStrVariant::Utf16(units) => units[index],
    }
}

/// `SkipAsciiWhitespace ( string, index )`
fn skip_ascii_whitespace(text: JsStr<'_>, mut index: usize, context: &Context) -> JsResult<usize> {
    while index < text.len() && matches!(unit_at(text, index), 0x09 | 0x0A | 0x0C | 0x0D | 0x20) {
        context.check_interrupt_every(index as u64)?;
        index += 1;
    }
    Ok(index)
}

/// `DecodeFinalBase64Chunk ( chunk, throwOnExtraBits )`
///
/// `chunk` holds the bits of `len` characters, which is 2 or 3. Returns `false`, and adds
/// nothing, if bits are left over that are not zero and `throw_on_extra_bits` is set.
fn decode_final_chunk(
    chunk: u32,
    len: usize,
    throw_on_extra_bits: bool,
    bytes: &mut Vec<u8>,
) -> bool {
    // The chunk as if zeros had followed: three bytes, of which `len - 1` count.
    let [_, first, second, third] = (chunk << (6 * (4 - len))).to_be_bytes();
    let (count, extra) = if len == 2 { (1, second) } else { (2, third) };
    if throw_on_extra_bits && extra != 0 {
        return false;
    }
    bytes.extend_from_slice(&[first, second][..count]);
    true
}

/// `FromBase64 ( string, alphabet, lastChunkHandling [ , maxLength ] )`
///
/// An `Err` is only the end of the script, or no memory. An error in the text is in the result.
fn decode_base64(
    text: JsStr<'_>,
    alphabet: Alphabet,
    last_chunk_handling: LastChunkHandling,
    max_length: usize,
    context: &Context,
) -> JsResult<Decoded> {
    const PARTIAL: &str = "the last chunk of the base64 text is not complete";
    const CHARACTER: &str = "invalid character in base64 text";
    const PADDING: &str = "invalid padding in base64 text";
    const EXTRA_BITS: &str = "the last chunk of the base64 text has bits that are not used";

    // 3. If maxLength = 0, then return { [[Read]]: 0, [[Bytes]]: « », [[Error]]: none }.
    // 4. Let read be 0.
    // 5. Let bytes be « ».
    let mut decoded = Decoded {
        read: 0,
        bytes: Vec::new(),
        error: None,
    };
    if max_length == 0 {
        return Ok(decoded);
    }

    // 9. Let length be the length of string.
    let length = text.len();
    decoded.bytes = reserve(max_length.min(length.div_ceil(4) * 3))?;

    // 6. Let chunk be the empty String.
    // 7. Let chunkLength be 0.
    let mut chunk = 0_u32;
    let mut chunk_length = 0;
    // 8. Let index be 0.
    let mut index = 0;

    // 10. Repeat,
    loop {
        // a. Set index to SkipAsciiWhitespace(string, index).
        index = skip_ascii_whitespace(text, index, context)?;

        // b. If index = length, then
        if index == length {
            // i. If chunkLength > 0, then
            if chunk_length > 0 {
                match last_chunk_handling {
                    // 1. If lastChunkHandling is "stop-before-partial", return what is there.
                    LastChunkHandling::StopBeforePartial => return Ok(decoded),
                    // 2. Else if lastChunkHandling is "loose", then
                    //    a. If chunkLength = 1, return an error.
                    //    b. Append DecodeFinalBase64Chunk(chunk, false) to bytes.
                    LastChunkHandling::Loose if chunk_length > 1 => {
                        decode_final_chunk(chunk, chunk_length, false, &mut decoded.bytes);
                    }
                    // 3. Else, return an error.
                    LastChunkHandling::Loose | LastChunkHandling::Strict => {
                        decoded.error = Some(PARTIAL);
                        return Ok(decoded);
                    }
                }
            }
            // ii. Return { [[Read]]: length, [[Bytes]]: bytes, [[Error]]: none }.
            decoded.read = length;
            return Ok(decoded);
        }

        // c. Let char be the substring of string from index to index + 1.
        let unit = unit_at(text, index);
        context.check_interrupt_every(index as u64)?;
        // d. Set index to index + 1.
        index += 1;

        // e. If char is "=", then
        if unit == u16::from(b'=') {
            // i. If chunkLength < 2, return an error.
            if chunk_length < 2 {
                decoded.error = Some(PADDING);
                return Ok(decoded);
            }
            // ii. Set index to SkipAsciiWhitespace(string, index).
            index = skip_ascii_whitespace(text, index, context)?;
            // iii. If chunkLength = 2, then
            if chunk_length == 2 {
                // 1. If index = length, then
                if index == length {
                    // a. If lastChunkHandling is "stop-before-partial", return what is there.
                    // b. Return an error.
                    if last_chunk_handling != LastChunkHandling::StopBeforePartial {
                        decoded.error = Some(PARTIAL);
                    }
                    return Ok(decoded);
                }
                // 2. Set char to the substring of string from index to index + 1.
                // 3. If char is "=", set index to SkipAsciiWhitespace(string, index + 1).
                if unit_at(text, index) == u16::from(b'=') {
                    index = skip_ascii_whitespace(text, index + 1, context)?;
                }
            }
            // iv. If index < length, return an error.
            if index < length {
                decoded.error = Some(PADDING);
                return Ok(decoded);
            }
            // v. If lastChunkHandling is "strict", let throwOnExtraBits be true.
            // vi. Else, let throwOnExtraBits be false.
            let strict = last_chunk_handling == LastChunkHandling::Strict;
            // vii. Let decodeResult be DecodeFinalBase64Chunk(chunk, throwOnExtraBits).
            // viii. If decodeResult is an abrupt completion, return the error.
            // ix. Append the bytes to bytes.
            if decode_final_chunk(chunk, chunk_length, strict, &mut decoded.bytes) {
                // x. Return { [[Read]]: length, [[Bytes]]: bytes, [[Error]]: none }.
                decoded.read = length;
            } else {
                decoded.error = Some(EXTRA_BITS);
            }
            return Ok(decoded);
        }

        // f. If alphabet is "base64url", "-" and "_" stand for "+" and "/", which are errors.
        // g. If the sole code unit of char is not an element of the alphabet, return an error.
        let Some(value) = alphabet.value(unit) else {
            decoded.error = Some(CHARACTER);
            return Ok(decoded);
        };

        // h. Let remaining be maxLength - the number of elements of bytes.
        let remaining = max_length - decoded.bytes.len();
        // i. If remaining = 1 and chunkLength = 2, or remaining = 2 and chunkLength = 3, return
        //    what is there: the whole chunk has no room.
        if (remaining == 1 && chunk_length == 2) || (remaining == 2 && chunk_length == 3) {
            return Ok(decoded);
        }

        // j. Set chunk to the string-concatenation of chunk and char.
        chunk = (chunk << 6) | u32::from(value);
        // k. Set chunkLength to the length of chunk.
        chunk_length += 1;

        // l. If chunkLength = 4, then
        if chunk_length == 4 {
            // i. Append DecodeFullLengthBase64Chunk(chunk) to bytes.
            decoded.bytes.extend_from_slice(&chunk.to_be_bytes()[1..]);
            // ii. Set chunk to the empty String.
            chunk = 0;
            // iii. Set chunkLength to 0.
            chunk_length = 0;
            // iv. Set read to index.
            decoded.read = index;
            // v. If the number of elements in bytes = maxLength, return what is there.
            if decoded.bytes.len() == max_length {
                return Ok(decoded);
            }
        }
    }
}

/// The four bits that a hexadecimal digit stands for.
fn hex_value(unit: u16) -> Option<u8> {
    let digit = char::from(u8::try_from(unit).ok()?).to_digit(16)?;
    u8::try_from(digit).ok()
}

/// `FromHex ( string [ , maxLength ] )`
///
/// An `Err` is only the end of the script, or no memory. An error in the text is in the result.
fn decode_hex(text: JsStr<'_>, max_length: usize, context: &Context) -> JsResult<Decoded> {
    let mut decoded = Decoded {
        read: 0,
        bytes: Vec::new(),
        error: None,
    };

    // 2. Let length be the length of string.
    let length = text.len();
    // 5. If length modulo 2 is not 0, return an error.
    if !length.is_multiple_of(2) {
        decoded.error = Some("a hexadecimal text must have an even number of digits");
        return Ok(decoded);
    }
    decoded.bytes = reserve(max_length.min(length / 2))?;

    // 6. Repeat, while read < length and the number of elements in bytes < maxLength,
    while decoded.read < length && decoded.bytes.len() < max_length {
        context.check_interrupt_every(decoded.bytes.len() as u64)?;
        // a. Let hexits be the substring of string from read to read + 2.
        let high = hex_value(unit_at(text, decoded.read));
        let low = hex_value(unit_at(text, decoded.read + 1));
        // b. If hexits contains a code unit that is no hexadecimal digit, return an error.
        let (Some(high), Some(low)) = (high, low) else {
            decoded.error = Some("invalid character in hexadecimal text");
            return Ok(decoded);
        };
        // c. Set read to read + 2.
        decoded.read += 2;
        // d. Let byte be the integer value represented by hexits in base-16 notation.
        // e. Append byte to bytes.
        decoded.bytes.push((high << 4) | low);
    }

    // 7. Return { [[Read]]: read, [[Bytes]]: bytes, [[Error]]: none }.
    Ok(decoded)
}

/// `ValidateUint8Array ( ta )`
fn validate_uint8_array(this: &JsValue) -> JsResult<JsObject<TypedArray>> {
    this.as_object()
        .and_then(|o| o.downcast::<TypedArray>().ok())
        .filter(|o| o.borrow().data().kind() == TypedArrayKind::Uint8)
        .ok_or_else(|| {
            JsNativeError::typ()
                .with_message("`this` is not a Uint8Array")
                .into()
        })
}

/// The string argument of the methods that decode. It is not converted.
fn string_argument(args: &[JsValue]) -> JsResult<JsString> {
    args.get_or_undefined(0).as_string().ok_or_else(|| {
        JsNativeError::typ()
            .with_message("the first argument must be a string")
            .into()
    })
}

/// Calls `encode` with the bytes of `array`: `GetUint8ArrayBytes ( ta )`.
fn with_bytes<R>(
    array: &JsObject<TypedArray>,
    encode: impl FnOnce(&[u8]) -> JsResult<R>,
) -> JsResult<R> {
    let (array, buffer_length) =
        TypedArray::validate(&array.clone().upcast().into(), Ordering::SeqCst)?;
    let array = array.borrow();
    let array = array.data();
    let start = array.byte_offset() as usize;
    let length = array.array_length(buffer_length) as usize;

    let buffer = array.viewed_array_buffer().as_buffer();
    let buffer = buffer
        .bytes_with_len(buffer_length)
        .js_expect("already checked that the buffer is not detached")?;
    let bytes = match buffer.subslice(start..start + length) {
        SliceRef::Slice(bytes) => Cow::Borrowed(bytes),
        shared @ SliceRef::AtomicSlice(_) => Cow::Owned(shared.to_vec()),
    };
    encode(&bytes)
}

/// How many bytes `array` has room for. Throws if it is out of the bounds of its buffer.
fn room(array: &JsObject<TypedArray>) -> JsResult<usize> {
    let (array, buffer_length) =
        TypedArray::validate(&array.clone().upcast().into(), Ordering::SeqCst)?;
    let length = array.borrow().data().array_length(buffer_length);
    Ok(length as usize)
}

/// `SetUint8ArrayBytes ( into, bytes )`
///
/// `bytes` are not more than [`room`] gave, and no script has run since.
fn write_bytes(array: &JsObject<TypedArray>, bytes: &[u8]) -> JsResult<()> {
    let (array, buffer_length) =
        TypedArray::validate(&array.clone().upcast().into(), Ordering::SeqCst)?;
    let array = array.borrow();
    let array = array.data();
    let start = array.byte_offset() as usize;

    let mut buffer = array.viewed_array_buffer().as_buffer_mut();
    let mut buffer = buffer
        .bytes_with_len(buffer_length)
        .js_expect("already checked that the buffer is not detached")?;
    let mut target = buffer.subslice_mut(start..start + bytes.len());

    // SAFETY: `target` was cut to the length of `bytes`, and `bytes` is a list of our own that
    // no buffer shares.
    unsafe {
        memcpy(
            SliceRef::Slice(bytes).as_ptr(),
            target.as_ptr(),
            bytes.len(),
        );
    }
    Ok(())
}

/// A new `Uint8Array` with these bytes.
fn new_array(bytes: &[u8], context: &mut Context) -> JsResult<JsValue> {
    let constructor = Uint8Array::STANDARD_CONSTRUCTOR(context.intrinsics().constructors())
        .constructor()
        .into();
    let array =
        BuiltinTypedArray::allocate::<Uint8Array>(&constructor, bytes.len() as u64, context)?;
    let array = array
        .downcast::<TypedArray>()
        .ok()
        .js_expect("`allocate` makes a typed array")?;
    write_bytes(&array, bytes)?;
    Ok(array.upcast().into())
}

/// Writes what was decoded, then throws its error, or returns `{ read, written }`.
fn write_decoded(
    array: &JsObject<TypedArray>,
    decoded: &Decoded,
    context: &mut Context,
) -> JsResult<JsValue> {
    write_bytes(array, &decoded.bytes)?;
    decoded.check()?;

    let result = JsObject::with_object_proto(context.intrinsics());
    result.create_data_property_or_throw(js_string!("read"), decoded.read, context)?;
    result.create_data_property_or_throw(js_string!("written"), decoded.bytes.len(), context)?;
    Ok(result.into())
}

/// `Uint8Array.fromBase64 ( string [ , options ] )`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-uint8array.frombase64
fn from_base64(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    // 1. If string is not a String, throw a TypeError exception.
    let string = string_argument(args)?;
    // 2. Let opts be ? GetOptionsObject(options).
    let options = get_options_object(args.get_or_undefined(1))?;
    // 3-5. Let alphabet be ? Get(opts, "alphabet").
    let alphabet = Alphabet::get(&options, context)?;
    // 6-8. Let lastChunkHandling be ? Get(opts, "lastChunkHandling").
    let last_chunk_handling = LastChunkHandling::get(&options, context)?;

    // 9. Let result be FromBase64(string, alphabet, lastChunkHandling).
    // 10. If result.[[Error]] is not none, throw it.
    let bytes = decode_base64(
        string.as_str(),
        alphabet,
        last_chunk_handling,
        usize::MAX,
        context,
    )?
    .into_bytes()?;

    // 11-14. Return a new Uint8Array of the bytes.
    new_array(&bytes, context)
}

/// `Uint8Array.fromHex ( string )`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-uint8array.fromhex
fn from_hex(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    // 1. If string is not a String, throw a TypeError exception.
    let string = string_argument(args)?;
    // 2. Let result be FromHex(string).
    // 3. If result.[[Error]] is not none, throw it.
    let bytes = decode_hex(string.as_str(), usize::MAX, context)?.into_bytes()?;
    // 4-7. Return a new Uint8Array of the bytes.
    new_array(&bytes, context)
}

/// `Uint8Array.prototype.setFromBase64 ( string [ , options ] )`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-uint8array.prototype.setfrombase64
fn set_from_base64(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    // 1. Let into be the this value.
    // 2. Perform ? ValidateUint8Array(into).
    let into = validate_uint8_array(this)?;
    // 3. If string is not a String, throw a TypeError exception.
    let string = string_argument(args)?;
    // 4. Let opts be ? GetOptionsObject(options).
    let options = get_options_object(args.get_or_undefined(1))?;
    // 5-7. Let alphabet be ? Get(opts, "alphabet").
    let alphabet = Alphabet::get(&options, context)?;
    // 8-10. Let lastChunkHandling be ? Get(opts, "lastChunkHandling").
    let last_chunk_handling = LastChunkHandling::get(&options, context)?;

    // 11. Let taRecord be MakeTypedArrayWithBufferWitnessRecord(into, seq-cst).
    // 12. If IsTypedArrayOutOfBounds(taRecord) is true, throw a TypeError exception.
    // 13. Let byteLength be TypedArrayLength(taRecord).
    let byte_length = room(&into)?;

    // 14. Let result be FromBase64(string, alphabet, lastChunkHandling, byteLength).
    let decoded = decode_base64(
        string.as_str(),
        alphabet,
        last_chunk_handling,
        byte_length,
        context,
    )?;

    // 15-24. Write the bytes, then throw the error or return the counts.
    write_decoded(&into, &decoded, context)
}

/// `Uint8Array.prototype.setFromHex ( string )`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-uint8array.prototype.setfromhex
fn set_from_hex(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    // 1. Let into be the this value.
    // 2. Perform ? ValidateUint8Array(into).
    let into = validate_uint8_array(this)?;
    // 3. If string is not a String, throw a TypeError exception.
    let string = string_argument(args)?;
    // 4. Let taRecord be MakeTypedArrayWithBufferWitnessRecord(into, seq-cst).
    // 5. If IsTypedArrayOutOfBounds(taRecord) is true, throw a TypeError exception.
    // 6. Let byteLength be TypedArrayLength(taRecord).
    let byte_length = room(&into)?;
    // 7. Let result be FromHex(string, byteLength).
    let decoded = decode_hex(string.as_str(), byte_length, context)?;
    // 8-17. Write the bytes, then throw the error or return the counts.
    write_decoded(&into, &decoded, context)
}

/// `Uint8Array.prototype.toBase64 ( [ options ] )`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-uint8array.prototype.tobase64
fn to_base64(this: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    // 1. Let O be the this value.
    // 2. Perform ? ValidateUint8Array(O).
    let array = validate_uint8_array(this)?;
    // 3. Let opts be ? GetOptionsObject(options).
    let options = get_options_object(args.get_or_undefined(0))?;
    // 4-6. Let alphabet be ? Get(opts, "alphabet").
    let characters = Alphabet::get(&options, context)?.characters();
    // 7. Let omitPadding be ToBoolean(? Get(opts, "omitPadding")).
    let omit_padding = options
        .get(js_string!("omitPadding"), context)?
        .to_boolean();

    // 8. Let toEncode be ? GetUint8ArrayBytes(O).
    // 9-10. Encode it with the alphabet, with or without padding.
    with_bytes(&array, |bytes| {
        let length = if omit_padding {
            // Only whole chunks have four characters; one or two bytes more have two or three.
            let rest = bytes.len() % 3;
            (bytes.len() / 3)
                .saturating_mul(4)
                .saturating_add(if rest == 0 { 0 } else { rest + 1 })
        } else {
            bytes.len().div_ceil(3).saturating_mul(4)
        };
        check_len(length)?;
        let mut text = reserve(length)?;

        for (step, chunk) in bytes.chunks(3).enumerate() {
            context.check_interrupt_every(step as u64)?;
            let mut three = [0; 3];
            three[..chunk.len()].copy_from_slice(chunk);
            let [a, b, c] = three;
            let bits = u32::from_be_bytes([0, a, b, c]);
            let four = [18, 12, 6, 0].map(|shift| characters[((bits >> shift) & 0x3F) as usize]);
            // `n` bytes fill `n + 1` characters.
            let used = chunk.len() + 1;
            text.extend_from_slice(&four[..used]);
            if !omit_padding {
                text.extend_from_slice(&b"=="[..4 - used]);
            }
        }

        // 11. Return CodePointsToString(outAscii).
        Ok(JsString::from(JsStr::latin1(&text)).into())
    })
}

/// `Uint8Array.prototype.toHex ( )`
///
/// More information:
///  - [ECMAScript reference][spec]
///
/// [spec]: https://tc39.es/ecma262/#sec-uint8array.prototype.tohex
fn to_hex(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";

    // 1. Let O be the this value.
    // 2. Perform ? ValidateUint8Array(O).
    let array = validate_uint8_array(this)?;
    // 3. Let toEncode be ? GetUint8ArrayBytes(O).
    with_bytes(&array, |bytes| {
        // 4. Let out be the empty String.
        let length = bytes.len().saturating_mul(2);
        check_len(length)?;
        let mut text = reserve(length)?;
        // 5. For each byte byte of toEncode, append its two digits.
        for (step, byte) in bytes.iter().enumerate() {
            context.check_interrupt_every(step as u64)?;
            text.push(DIGITS[usize::from(byte >> 4)]);
            text.push(DIGITS[usize::from(byte & 0xF)]);
        }
        // 6. Return out.
        Ok(JsString::from(JsStr::latin1(&text)).into())
    })
}
