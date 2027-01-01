//! What a translated function reads from the engine and writes back: the objects, variables, texts and arrays that it
//! names, how each one is found again at the next call, and what has to be true of it then.

use boa_gc::Gc;
use boa_string::JsString;
use rustc_hash::{FxHashMap, FxHashSet};

use super::kind::{Class, Need};
use crate::{
    JsObject, JsValue,
    builtins::{array::Array, function::OrdinaryFunction, math::Math, string::String as Text},
    environments::DeclarativeEnvironment,
    native_function::{NativeFunctionObject, NativeFunctionPointer},
    object::{
        IndexedProperties,
        internal_methods::ORDINARY_OBJECT_METHODS,
        shape::slot::{Slot, SlotAttributes},
    },
    property::PropertyKey,
    realm::Realm,
    vm::CodeBlock,
};

/// Why a function or a call stays with the interpreter.
pub(super) type Refused = String;

/// The call that is translated or run.
pub(super) struct Entry<'a> {
    pub(super) callee: &'a JsObject,
    pub(super) this: &'a JsValue,
    pub(super) arguments: &'a [JsValue],
    pub(super) realm: &'a Realm,
    pub(super) string_prototype: &'a JsObject,
}

/// How something of the engine is reached from the call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Route {
    This,
    Argument(usize),
    Callee,
    GlobalObject,
    GlobalThis,
    GlobalVariables,
    /// The value of a property or variable, by its place in the list of these.
    Value(usize),
    /// The variables that a function (by its node) sees at a depth.
    Variables(usize, usize),
}

/// Something of the engine while it is looked at.
#[derive(Clone)]
pub(super) enum Live {
    Object(JsObject),
    Text(JsString),
    Variables(Gc<DeclarativeEnvironment>),
}

impl Live {
    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Object(a), Self::Object(b)) => JsObject::equals(a, b),
            (Self::Variables(a), Self::Variables(b)) => Gc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn of(value: &JsValue) -> Option<Self> {
        value
            .as_object()
            .map(Self::Object)
            .or_else(|| value.as_string().map(Self::Text))
    }

    pub(super) fn value(&self) -> JsValue {
        match self {
            Self::Object(object) => object.clone().into(),
            Self::Text(text) => text.clone().into(),
            Self::Variables(_) => JsValue::undefined(),
        }
    }
}

/// The built-in functions that the translator knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Builtin {
    CharCodeAt,
    Push,
    Floor,
    Ceil,
    Trunc,
    Abs,
    Sqrt,
    Min,
    Max,
    Imul,
    Clz32,
}

fn builtin(function: &JsObject) -> Option<Builtin> {
    let native = function.downcast_ref::<NativeFunctionObject>()?;
    let pointer = native.f.pointer()?;
    let known: [(NativeFunctionPointer, Builtin); 11] = [
        (Text::char_code_at, Builtin::CharCodeAt),
        (Array::push, Builtin::Push),
        (Math::floor, Builtin::Floor),
        (Math::ceil, Builtin::Ceil),
        (Math::trunc, Builtin::Trunc),
        (Math::abs, Builtin::Abs),
        (Math::sqrt, Builtin::Sqrt),
        (Math::min, Builtin::Min),
        (Math::max, Builtin::Max),
        (Math::imul, Builtin::Imul),
        (Math::clz32, Builtin::Clz32),
    ];
    known
        .into_iter()
        .find(|(known, _)| std::ptr::fn_addr_eq(*known, pointer))
        .map(|(_, builtin)| builtin)
}

/// What a node has to be at each call.
#[derive(Clone)]
pub(super) enum What {
    Plain,
    Array,
    Function(Gc<CodeBlock>),
    Builtin(Builtin),
    Text,
    Variables,
    /// An object of which only the identity is known.
    Opaque,
}

impl What {
    pub(super) fn of(live: &Live) -> Self {
        let object = match live {
            Live::Text(_) => return Self::Text,
            Live::Variables(_) => return Self::Variables,
            Live::Object(object) => object,
        };
        if let Some(builtin) = builtin(object) {
            return Self::Builtin(builtin);
        }
        if let Some(function) = object.downcast_ref::<OrdinaryFunction>() {
            return Self::Function(function.code.clone());
        }
        object.complete_properties();
        if object.is_array() {
            Self::Array
        } else if has_ordinary_methods(object) {
            Self::Plain
        } else {
            Self::Opaque
        }
    }

    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Function(a), Self::Function(b)) => Gc::ptr_eq(a, b),
            (Self::Builtin(a), Self::Builtin(b)) => a == b,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }
}

/// Whether reads and writes of the object's properties are those of an ordinary object.
fn has_ordinary_methods(object: &JsObject) -> bool {
    let methods = object.vtable();
    let ordinary = &ORDINARY_OBJECT_METHODS;
    std::ptr::fn_addr_eq(methods.__get__, ordinary.__get__)
        && std::ptr::fn_addr_eq(methods.__set__, ordinary.__set__)
        && std::ptr::fn_addr_eq(methods.__get_own_property__, ordinary.__get_own_property__)
        && std::ptr::fn_addr_eq(
            methods.__define_own_property__,
            ordinary.__define_own_property__,
        )
        && std::ptr::fn_addr_eq(methods.__get_prototype_of__, ordinary.__get_prototype_of__)
}

pub(super) struct Node {
    pub(super) route: Route,
    /// Other ways to the same thing. They have to lead to it again.
    pub(super) also: Vec<Route>,
    pub(super) what: What,
    /// Its name for a person, and for what was learned of it.
    pub(super) label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Key {
    Name(JsString),
    Variable(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    Scalar(Class),
    Node(usize),
}

/// A property or a variable.
pub(super) struct Place {
    pub(super) node: usize,
    pub(super) key: Key,
    pub(super) held: Held,
    /// Whether it is found on a prototype.
    pub(super) inherited: bool,
    /// Whether it may not be there yet: the function can add it.
    pub(super) may_be_absent: bool,
    pub(super) written: bool,
    pub(super) need: Need,
    pub(super) label: String,
}

/// The elements of an array.
pub(super) struct Elements {
    pub(super) node: usize,
    pub(super) class: Class,
    pub(super) written: bool,
    pub(super) need: Need,
    pub(super) label: String,
}

/// What earlier calls have shown, so that the next translation takes less for granted.
#[derive(Default)]
pub(super) struct Learned {
    pub(super) classes: FxHashMap<String, Class>,
    pub(super) absent: FxHashSet<String>,
    /// How many more elements than now each array gets room for.
    pub(super) room: u32,
    /// How many elements an array had for which there was no room.
    pub(super) counts: FxHashMap<String, u32>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    Node(usize),
    /// Another way to a node.
    Also(usize, usize),
    Place(usize),
}

/// Everything that a translated function names.
#[derive(Default)]
pub(super) struct Heap {
    pub(super) nodes: Vec<Node>,
    pub(super) places: Vec<Place>,
    pub(super) elements: Vec<Elements>,
    /// In which order they are looked up.
    pub(super) steps: Vec<Step>,
}

/// What a name leads to.
pub(super) enum Found {
    Own(JsValue, Slot),
    Inherited(JsValue),
    Missing,
    /// A getter, or an object that answers by itself.
    Unknown,
}

pub(super) fn find(object: &JsObject, name: &JsString, entry: &Entry<'_>) -> Found {
    let key = PropertyKey::from(name.clone());
    if matches!(key, PropertyKey::Index(_)) {
        return Found::Unknown;
    }
    let mut current = object.clone();
    let mut own = true;
    loop {
        current.complete_properties();
        // The prototype of texts answers itself only for its `length` and for indices.
        let is_text = JsObject::equals(&current, entry.string_prototype);
        if !(current.is_array() || is_text || has_ordinary_methods(&current)) {
            return Found::Unknown;
        }
        let next = {
            let borrowed = current.borrow();
            if let Some(slot) = borrowed.properties().shape.lookup(&key) {
                if slot.attributes.is_accessor_descriptor() {
                    return Found::Unknown;
                }
                let value = borrowed.properties().storage[slot.index as usize].clone();
                return if own {
                    Found::Own(value, slot)
                } else {
                    Found::Inherited(value)
                };
            }
            borrowed.prototype()
        };
        let Some(next) = next else {
            return Found::Missing;
        };
        current = next;
        own = false;
    }
}

/// Whether an element that an array does not have is found nowhere else, so that it can be added.
fn nothing_behind(array: &JsObject) -> bool {
    let mut next = array.prototype();
    while let Some(object) = next {
        object.complete_properties();
        let borrowed = object.borrow();
        if !(object.is_array() || has_ordinary_methods(&object))
            || borrowed.properties().index_property_keys().next().is_some()
        {
            return false;
        }
        next = borrowed.prototype();
    }
    true
}

pub(super) fn class_of(value: &JsValue) -> Class {
    if let Some(number) = value.as_i32() {
        let _ = number;
        Class::I32
    } else if let Some(number) = value.as_number() {
        Class::of_number(number)
    } else if value.is_boolean() {
        Class::Bool
    } else if value.is_undefined() {
        Class::Undefined
    } else if value.is_null() {
        Class::Null
    } else {
        Class::Other
    }
}

/// The class of the elements of an array that is stored without holes, and their number.
pub(super) fn elements_of(array: &JsObject) -> Option<(Class, usize)> {
    let borrowed = array.borrow();
    let properties = borrowed.properties();
    let (class, count) = match &properties.indexed_properties {
        IndexedProperties::DenseI32(values) => (
            if values.is_empty() {
                Class::Nothing
            } else {
                Class::I32
            },
            values.len(),
        ),
        IndexedProperties::DenseF64(values) => (
            values
                .iter()
                .fold(Class::Nothing, |class, value| class.join(Class::of_number(*value))),
            values.len(),
        ),
        IndexedProperties::DenseElement(values) => (
            values
                .iter()
                .fold(Class::Nothing, |class, value| class.join(class_of(value))),
            values.len(),
        ),
        IndexedProperties::SparseElement(_) | IndexedProperties::SparseProperty(_) => return None,
    };
    // The first property of an array is its `length`.
    #[allow(clippy::float_cmp)]
    (properties.storage[0].as_number()? == count as f64).then_some((class, count))
}

/// Whether the function may add elements to the array.
pub(super) fn can_grow(array: &JsObject) -> bool {
    let borrowed = array.borrow();
    let length = PropertyKey::from(crate::js_string!("length"));
    borrowed.extensible
        && borrowed
            .properties()
            .shape
            .lookup(&length)
            .is_some_and(|slot| slot.attributes.contains(SlotAttributes::WRITABLE))
        && nothing_behind(array)
}

/// What the steps have led to at this call.
pub(super) struct Reached {
    pub(super) nodes: Vec<Live>,
    /// The values of the places that hold no node. `None`: it is not there.
    pub(super) values: Vec<Option<JsValue>>,
}

/// Why the steps did not lead to what they led to before.
pub(super) enum Changed {
    /// It was learned that this has more kinds.
    Learned,
    No(Refused),
}

impl From<Refused> for Changed {
    fn from(refused: Refused) -> Self {
        Self::No(refused)
    }
}

fn follow(
    route: &Route,
    entry: &Entry<'_>,
    nodes: &[Live],
    values: &[Option<JsValue>],
) -> Option<Live> {
    match route {
        Route::This => Live::of(entry.this),
        Route::Argument(index) => Live::of(entry.arguments.get(*index)?),
        Route::Callee => Some(Live::Object(entry.callee.clone())),
        Route::GlobalObject => Some(Live::Object(entry.realm.global_object().clone())),
        Route::GlobalThis => Some(Live::Object(entry.realm.global_this().clone())),
        Route::GlobalVariables => Some(Live::Variables(entry.realm.environment().clone())),
        Route::Value(place) => Live::of(values[*place].as_ref()?),
        Route::Variables(function, depth) => {
            let Live::Object(function) = &nodes[*function] else {
                return None;
            };
            let function = function.downcast_ref::<OrdinaryFunction>()?;
            function
                .environments
                .unchanged_at(*depth)
                .map(Live::Variables)
        }
    }
}

/// What a place holds now. `Err`: it cannot be read without the engine.
fn look(node: &Live, key: &Key, entry: &Entry<'_>) -> Result<Found, Refused> {
    match (node, key) {
        (Live::Object(object), Key::Name(name)) => Ok(find(object, name, entry)),
        (Live::Text(_), Key::Name(name)) => {
            Ok(match find(entry.string_prototype, name, entry) {
                Found::Own(value, _) => Found::Inherited(value),
                found => found,
            })
        }
        (Live::Variables(variables), Key::Variable(index)) => {
            if variables.is_deleted_binding(*index) || !variables.is_initialized(*index) {
                return Err("a variable that is not there yet".into());
            }
            let value = variables.get(*index).ok_or("a variable without a value")?;
            Ok(Found::Own(
                value,
                Slot {
                    index: *index,
                    attributes: SlotAttributes::WRITABLE,
                },
            ))
        }
        _ => Err("a name that does not fit".into()),
    }
}

impl Heap {
    /// The node at the end of a route, which leads to `live` in this call.
    pub(super) fn node(
        &mut self,
        route: Route,
        live: &Live,
        label: impl FnOnce() -> String,
        reached: &mut Reached,
    ) -> usize {
        if let Some(known) = self
            .nodes
            .iter()
            .position(|node| node.route == route || node.also.contains(&route))
        {
            return known;
        }
        if let Some(same) = reached.nodes.iter().position(|node| node.is(live)) {
            self.nodes[same].also.push(route);
            self.steps
                .push(Step::Also(same, self.nodes[same].also.len() - 1));
            return same;
        }
        self.nodes.push(Node {
            route,
            also: Vec::new(),
            what: What::of(live),
            label: label(),
        });
        reached.nodes.push(live.clone());
        self.steps.push(Step::Node(self.nodes.len() - 1));
        self.nodes.len() - 1
    }

    /// The property or variable `key` of a node.
    pub(super) fn place(
        &mut self,
        node: usize,
        key: &Key,
        label: impl FnOnce() -> String,
        entry: &Entry<'_>,
        reached: &mut Reached,
        learned: &Learned,
    ) -> Result<usize, Refused> {
        if let Some(known) = self
            .places
            .iter()
            .position(|place| place.node == node && place.key == *key)
        {
            return Ok(known);
        }
        let label = format!("{}.{}", self.nodes[node].label, label());
        let (value, inherited) = match look(&reached.nodes[node], key, entry)? {
            Found::Own(value, _) => (Some(value), false),
            Found::Inherited(value) => (Some(value), true),
            Found::Missing => (None, false),
            Found::Unknown => return Err(format!("{label} is not a plain value")),
        };
        let index = self.places.len();
        let live = value.as_ref().and_then(Live::of);
        let learned_class = learned
            .classes
            .get(&label)
            .copied()
            .unwrap_or(Class::Nothing);
        let class = value.as_ref().map_or(Class::Nothing, class_of);
        self.places.push(Place {
            node,
            key: key.clone(),
            held: Held::Scalar(class.join(learned_class)),
            inherited,
            may_be_absent: value.is_none() || learned.absent.contains(&label),
            written: false,
            need: Need::Nothing,
            label: label.clone(),
        });
        reached.values.push(value);
        self.steps.push(Step::Place(index));
        if let Some(live) = live {
            let node = self.node(Route::Value(index), &live, || label, reached);
            self.places[index].held = Held::Node(node);
        }
        Ok(index)
    }

    pub(super) fn elements(
        &mut self,
        node: usize,
        reached: &Reached,
        learned: &Learned,
    ) -> Result<usize, Refused> {
        if let Some(known) = self.elements.iter().position(|all| all.node == node) {
            return Ok(known);
        }
        let label = format!("{}[]", self.nodes[node].label);
        let Live::Object(array) = &reached.nodes[node] else {
            return Err(format!("{label}: no array"));
        };
        if !matches!(self.nodes[node].what, What::Array) {
            return Err(format!("{label}: no array"));
        }
        let (class, _) = elements_of(array).ok_or_else(|| format!("{label}: holes"))?;
        let class = class.join(
            learned
                .classes
                .get(&label)
                .copied()
                .unwrap_or(Class::Nothing),
        );
        self.elements.push(Elements {
            node,
            class,
            written: false,
            need: Need::Nothing,
            label,
        });
        Ok(self.elements.len() - 1)
    }

    /// Two places that the analysis takes for different ones and that are the same property: one is read through the
    /// prototypes and the other one is written on a prototype.
    pub(super) fn is_written_behind(&self, reached: &Reached) -> bool {
        self.places.iter().enumerate().any(|(i, read)| {
            (read.inherited || read.may_be_absent)
                && self.places.iter().enumerate().any(|(j, written)| {
                    i != j && written.written && written.key == read.key && {
                        let (Live::Object(from), Live::Object(holder)) =
                            (&reached.nodes[read.node], &reached.nodes[written.node])
                        else {
                            return false;
                        };
                        let mut next = from.prototype();
                        while let Some(object) = next {
                            if JsObject::equals(&object, holder) {
                                return true;
                            }
                            next = object.prototype();
                        }
                        false
                    }
                })
        })
    }

    /// Goes all the ways again for a call and looks whether everything is as the translation takes it.
    pub(super) fn reach(
        &self,
        entry: &Entry<'_>,
        learned: &mut Learned,
    ) -> Result<Reached, Changed> {
        let mut reached = Reached {
            nodes: Vec::with_capacity(self.nodes.len()),
            values: Vec::with_capacity(self.places.len()),
        };
        let mut wider = false;
        for step in &self.steps {
            match *step {
                Step::Node(index) => {
                    let node = &self.nodes[index];
                    let live = follow(&node.route, entry, &reached.nodes, &reached.values)
                        .ok_or_else(|| format!("{} is gone", node.label))?;
                    if !What::of(&live).is(&node.what) {
                        return Err(format!("{} is something else", node.label).into());
                    }
                    if reached.nodes.iter().any(|other| other.is(&live)) {
                        return Err(format!("{} is the same as another", node.label).into());
                    }
                    reached.nodes.push(live);
                }
                Step::Also(index, way) => {
                    let node = &self.nodes[index];
                    let live = follow(&node.also[way], entry, &reached.nodes, &reached.values);
                    if !live.is_some_and(|live| live.is(&reached.nodes[index])) {
                        return Err(format!("{} is reached no more", node.label).into());
                    }
                }
                Step::Place(index) => {
                    let place = &self.places[index];
                    let found = look(&reached.nodes[place.node], &place.key, entry)?;
                    let value = match found {
                        Found::Own(value, slot) if !place.inherited => {
                            if place.written && !slot.attributes.contains(SlotAttributes::WRITABLE)
                            {
                                return Err(format!("{} cannot be written", place.label).into());
                            }
                            Some(value)
                        }
                        Found::Inherited(value) if place.inherited => Some(value),
                        Found::Missing => {
                            let Live::Object(object) = &reached.nodes[place.node] else {
                                return Err(format!("{} is not there", place.label).into());
                            };
                            if place.written && !object.extensible() {
                                return Err(format!("{} cannot be added", place.label).into());
                            }
                            if !place.may_be_absent {
                                learned.absent.insert(place.label.clone());
                                wider = true;
                            }
                            None
                        }
                        _ => return Err(format!("{} is elsewhere", place.label).into()),
                    };
                    if let (Held::Scalar(class), Some(value)) = (place.held, &value) {
                        wider |= learn(learned, &place.label, class, class_of(value))?;
                    }
                    reached.values.push(value);
                }
            }
        }
        for elements in &self.elements {
            let Live::Object(array) = &reached.nodes[elements.node] else {
                return Err(format!("{} is no array", elements.label).into());
            };
            let (class, _) =
                elements_of(array).ok_or_else(|| format!("{} has holes", elements.label))?;
            wider |= learn(learned, &elements.label, elements.class, class)?;
            if elements.written && !can_grow(array) {
                return Err(format!("{} cannot grow", elements.label).into());
            }
        }
        if wider {
            return Err(Changed::Learned);
        }
        if self.is_written_behind(&reached) {
            return Err(Changed::No("a property is written on a prototype".into()));
        }
        Ok(reached)
    }
}

/// Whether `now` is more than `taken`, which is written down then.
pub(super) fn learn(
    learned: &mut Learned,
    label: &str,
    taken: Class,
    now: Class,
) -> Result<bool, Refused> {
    if taken.holds(now) {
        return Ok(false);
    }
    let both = taken.join(now);
    if both == Class::Other {
        return Err(format!("{label} has several kinds"));
    }
    learned.classes.insert(label.to_owned(), both);
    Ok(true)
}
