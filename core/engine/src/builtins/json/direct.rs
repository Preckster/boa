//! A JSON text straight to its value, in one pass and without a script in between.

use std::hash::Hash;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    Context, JsString, JsValue,
    builtins::{OrdinaryObject, array::Array},
    object::{JsObject, shape::shared_shape::template::ObjectTemplate},
    property::{Attribute, PropertyDescriptor, PropertyKey},
    string::{JsStr, JsStrVariant},
};

/// The value of a JSON text, or `None` if `text` is not one. This does not say what is wrong with it.
pub(super) fn parse(text: &JsString, context: &Context) -> Option<JsValue> {
    match text.as_str().variant() {
        JsStrVariant::Latin1(text) => Parser::new(text, context).parse(),
        JsStrVariant::Utf16(text) => Parser::new(text, context).parse(),
    }
}

/// A code unit of the text: a string of the engine has 8 or 16 bits for each.
trait Unit: Copy + Eq + Hash + Into<u16> {
    fn string(units: &[Self]) -> JsString;

    /// The unit as an ASCII character, or 0xFF, which is not one.
    fn ascii(self) -> u8 {
        u8::try_from(self.into())
            .ok()
            .filter(u8::is_ascii)
            .unwrap_or(0xFF)
    }
}

impl Unit for u8 {
    fn string(units: &[Self]) -> JsString {
        JsStr::latin1(units).into()
    }
}

impl Unit for u16 {
    fn string(units: &[Self]) -> JsString {
        // Most strings in a text with a few wide characters have none themselves.
        let narrow: Option<Vec<u8>> = units.iter().map(|unit| u8::try_from(*unit).ok()).collect();
        narrow.map_or_else(|| units.into(), |units| JsStr::latin1(&units).into())
    }
}

/// An array or object that is not closed yet, and where its parts begin on the parser's stacks.
#[derive(Clone, Copy)]
enum Open {
    Array { values: usize },
    Object { values: usize, names: usize },
}

/// The name of a property, once for the whole text.
struct Name {
    key: PropertyKey,
    /// No other `Name` of the parser can be the same name, and it is not an array index.
    plain: bool,
}

struct Parser<'text, 'context, U> {
    text: &'text [U],
    at: usize,
    context: &'context Context,

    // Nesting is on these stacks and not on the native one, so that no text can overflow that.
    open: Vec<Open>,
    values: Vec<JsValue>,
    /// Positions in `names`.
    object_names: Vec<usize>,

    names: Vec<Name>,
    /// The names that were written without an escape sequence.
    known: FxHashMap<&'text [U], usize>,
    /// What an object with these names is made from. `None`: its properties are defined one by one.
    templates: FxHashMap<Box<[usize]>, Option<ObjectTemplate>>,
    /// How many values were begun, to look for an interrupt now and then.
    begun: u64,
}

impl<'text, 'context, U: Unit> Parser<'text, 'context, U> {
    /// An object with more properties than this is not made from a template.
    const TEMPLATE_MAX: usize = 64;

    fn new(text: &'text [U], context: &'context Context) -> Self {
        Self {
            text,
            at: 0,
            context,
            open: Vec::new(),
            values: Vec::new(),
            object_names: Vec::new(),
            names: Vec::new(),
            known: FxHashMap::default(),
            templates: FxHashMap::default(),
            begun: 0,
        }
    }

    fn parse(mut self) -> Option<JsValue> {
        loop {
            self.begun += 1;
            // Stopped is `None` here; the caller asks the context which it was.
            self.context.check_interrupt_every(self.begun).ok()?;

            // A value starts here.
            let mut value = match self.next_after_space()? {
                b'{' if self.eat(b'}') => self.object(self.values.len(), self.object_names.len()),
                b'{' => {
                    self.open.push(Open::Object {
                        values: self.values.len(),
                        names: self.object_names.len(),
                    });
                    self.name()?;
                    continue;
                }
                b'[' if self.eat(b']') => self.array(self.values.len()),
                b'[' => {
                    self.open.push(Open::Array {
                        values: self.values.len(),
                    });
                    continue;
                }
                b'"' => match self.string()? {
                    Text::Plain(units) => U::string(units).into(),
                    Text::Escaped(units) => u16::string(&units).into(),
                },
                b't' => self.word(b"rue", true.into())?,
                b'f' => self.word(b"alse", false.into())?,
                b'n' => self.word(b"ull", JsValue::null())?,
                b'-' | b'0'..=b'9' => self.number()?,
                _ => return None,
            };

            // The value ends here, and with it perhaps what it is the last part of.
            loop {
                let Some(open) = self.open.last().copied() else {
                    self.skip_space();
                    return (self.at == self.text.len()).then_some(value);
                };
                self.values.push(value);
                value = match (open, self.next_after_space()?) {
                    (Open::Array { .. }, b',') => break,
                    (Open::Object { .. }, b',') => {
                        self.name()?;
                        break;
                    }
                    (Open::Array { values }, b']') => self.array(values),
                    (Open::Object { values, names }, b'}') => self.object(values, names),
                    _ => return None,
                };
                self.open.pop();
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).map(|unit| unit.ascii())
    }

    fn next(&mut self) -> Option<u8> {
        let unit = self.peek()?;
        self.at += 1;
        Some(unit)
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn next_after_space(&mut self) -> Option<u8> {
        self.skip_space();
        self.next()
    }

    /// Goes past `expected` and the space before it, if it comes next.
    fn eat(&mut self, expected: u8) -> bool {
        self.skip_space();
        let found = self.peek() == Some(expected);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, rest: &[u8], value: JsValue) -> Option<JsValue> {
        for expected in rest {
            if self.next()? != *expected {
                return None;
            }
        }
        Some(value)
    }

    fn digits(&mut self) -> Option<()> {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        (self.at > start).then_some(())
    }

    /// The rest of a number, after its first character.
    fn number(&mut self) -> Option<JsValue> {
        let start = self.at - 1;
        self.at = start;
        let negative = self.peek() == Some(b'-');
        self.at += usize::from(negative);
        let first_digit = self.at;
        self.digits()?;
        if self.at - first_digit > 1 && self.text[first_digit].ascii() == b'0' {
            return None;
        }
        let mut integer = true;
        if self.peek() == Some(b'.') {
            integer = false;
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            integer = false;
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits()?;
        }

        // Nine digits always fit into an `i32`. -0 does not.
        let digits = &self.text[first_digit..self.at];
        if integer && digits.len() <= 9 {
            let number = digits
                .iter()
                .fold(0, |n, digit| n * 10 + i32::from(digit.ascii() - b'0'));
            if !negative {
                return Some(number.into());
            }
            if number != 0 {
                return Some((-number).into());
            }
        }
        let number: Vec<u8> = self.text[start..self.at]
            .iter()
            .map(|unit| unit.ascii())
            .collect();
        fast_float2::parse::<f64, _>(&number).ok().map(Into::into)
    }

    /// The rest of a string, after its opening quotation mark.
    fn string(&mut self) -> Option<Text<'text, U>> {
        let start = self.at;
        let text = self.text;
        loop {
            match text.get(self.at)?.ascii() {
                b'"' => {
                    self.at += 1;
                    return Some(Text::Plain(&text[start..self.at - 1]));
                }
                b'\\' => break,
                0..=0x1F => return None,
                _ => self.at += 1,
            }
        }

        let mut units: Vec<u16> = text[start..self.at].iter().map(|u| (*u).into()).collect();
        loop {
            let unit = *text.get(self.at)?;
            self.at += 1;
            units.push(match unit.ascii() {
                b'"' => return Some(Text::Escaped(units)),
                b'\\' => match self.next()? {
                    quoted @ (b'"' | b'\\' | b'/') => quoted.into(),
                    b'b' => 0x08,
                    b'f' => 0x0C,
                    b'n' => 0x0A,
                    b'r' => 0x0D,
                    b't' => 0x09,
                    b'u' => {
                        let mut unit = 0;
                        for _ in 0..4 {
                            let digit = char::from(self.next()?).to_digit(16)?;
                            unit = unit * 16 + u16::try_from(digit).ok()?;
                        }
                        unit
                    }
                    _ => return None,
                },
                0..=0x1F => return None,
                _ => unit.into(),
            });
        }
    }

    /// The name of a property and the colon after it.
    fn name(&mut self) -> Option<()> {
        if self.next_after_space()? != b'"' {
            return None;
        }
        let new = self.names.len();
        let name = match self.string()? {
            Text::Plain(units) => {
                let name = *self.known.entry(units).or_insert(new);
                if name == new {
                    let key = PropertyKey::from(U::string(units));
                    let plain = !matches!(key, PropertyKey::Index(_));
                    self.names.push(Name { key, plain });
                }
                name
            }
            Text::Escaped(units) => {
                self.names.push(Name {
                    key: u16::string(&units).into(),
                    plain: false,
                });
                new
            }
        };
        self.object_names.push(name);
        (self.next_after_space()? == b':').then_some(())
    }

    /// Makes an array of the values from position `values` on.
    fn array(&mut self, values: usize) -> JsValue {
        Array::create_array_from_list(self.values.drain(values..), self.context).into()
    }

    /// Makes an object of the values from position `values` on and the names from position `names` on.
    fn object(&mut self, values: usize, names: usize) -> JsValue {
        let object_names = &self.object_names[names..];
        if object_names.len() <= Self::TEMPLATE_MAX && !self.templates.contains_key(object_names) {
            let template = self.template(object_names);
            self.templates.insert(object_names.into(), template);
        }
        let template = self.templates.get(object_names).and_then(Option::as_ref);

        let values = self.values.drain(values..);
        let object = if let Some(template) = template {
            template.create(OrdinaryObject, values.collect())
        } else {
            let object = JsObject::with_object_proto(self.context.intrinsics());
            for (name, value) in object_names.iter().zip(values) {
                // A name that is there twice has the place of the first and the value of the last.
                object.borrow_mut().properties_mut().insert(
                    &self.names[*name].key,
                    PropertyDescriptor::builder()
                        .value(value)
                        .writable(true)
                        .enumerable(true)
                        .configurable(true)
                        .build(),
                );
            }
            object
        };
        self.object_names.truncate(names);
        object.into()
    }

    fn template(&self, object_names: &[usize]) -> Option<ObjectTemplate> {
        let mut seen = FxHashSet::default();
        let mut template = self
            .context
            .intrinsics()
            .templates()
            .ordinary_object()
            .clone();
        for name in object_names {
            let Name { key, plain } = &self.names[*name];
            if !plain || !seen.insert(*name) {
                return None;
            }
            template.property(key.clone(), Attribute::all());
        }
        Some(template)
    }
}

/// What is between the quotation marks of a string.
enum Text<'text, U> {
    /// As it is in the source.
    Plain(&'text [U]),
    /// With its escape sequences replaced.
    Escaped(Vec<u16>),
}
