use super::{
    JsPrototype, ObjectStorage, PropertyDescriptor, PropertyKey,
    shape::{
        ChangeTransitionAction, RootShape, Shape, UniqueShape,
        property_table::PropertyTableInner,
        shared_shape::TransitionKey,
        slot::{Slot, SlotAttributes},
    },
};
use crate::value::JsVariant;
use crate::{
    JsValue,
    property::{DescriptorKind, PropertyDescriptorBuilder},
};
use boa_gc::{Finalize, Trace};
use boa_string::{JsString, StaticJsStrings};
use rustc_hash::FxHashMap;
use std::{collections::hash_map, iter::FusedIterator};
use thin_vec::ThinVec;

/// Tells the collector about the allocation of a new element vector (topic `gc-growth`).
#[inline]
fn counted<T>(vec: ThinVec<T>) -> ThinVec<T> {
    boa_gc::external_memory::allocated(vec.capacity() * size_of::<T>());
    vec
}

/// Pushes to an element vector, and tells the collector when that moved it to a larger one.
#[inline]
fn push_counted<T>(vec: &mut ThinVec<T>, value: T) {
    let full = vec.len() == vec.capacity();
    vec.push(value);
    if full {
        boa_gc::external_memory::allocated(vec.capacity() * size_of::<T>());
    }
}

/// The bytes of the table of a hash map with room for `capacity` entries, about.
#[inline]
fn table_bytes<V>(capacity: usize) -> usize {
    capacity * (size_of::<(u32, V)>() + 1)
}

/// Boxes a new map of sparse elements, and tells the collector about it (topic `gc-growth`).
#[allow(
    clippy::unnecessary_box_returns,
    reason = "every caller keeps the map in a box, and it is counted and boxed in one place"
)]
#[inline]
fn counted_map(map: FxHashMap<u32, PropertyDescriptor>) -> Box<FxHashMap<u32, PropertyDescriptor>> {
    boa_gc::external_memory::allocated(table_bytes::<PropertyDescriptor>(map.capacity()));
    Box::new(map)
}

/// Inserts into a map of sparse elements, tells the collector when that moved it to a larger
/// table, and returns whether the key was there before.
#[inline]
fn insert_counted<V>(map: &mut FxHashMap<u32, V>, key: u32, value: V) -> bool {
    let capacity = map.capacity();
    let full = map.len() == capacity;
    let replaced = map.insert(key, value).is_some();
    if full && map.capacity() != capacity {
        boa_gc::external_memory::allocated(table_bytes::<V>(map.capacity()));
    }
    replaced
}

/// Tells the collector about the storage of an object's named properties, if its capacity is not
/// `before` any more.
#[inline]
fn report_storage(storage: &ObjectStorage, before: usize) {
    if storage.capacity() != before {
        boa_gc::external_memory::allocated(storage.capacity() * size_of::<JsValue>());
    }
}

/// The values of elements between which there are holes, by their index (topic `filled-holes`).
///
/// Many arrays have holes only while they are filled: `a[0] = a[16] = a[1] = ... = a[15] = 0` writes the element 15
/// first. This knows without a search when the last hole is gone, so that the elements can be stored densely again.
#[derive(Debug, Trace, Finalize)]
pub struct SparseElements {
    map: FxHashMap<u32, JsValue>,

    /// No index in the map is as large as this. It does not shrink when elements are removed.
    end: u32,

    /// The number of elements from which on they may be stored densely again: twice as many as there were when they
    /// were last stored densely. So a script that makes and fills holes in turns does not copy all elements each time.
    dense_from: u32,
}

impl SparseElements {
    /// Takes over elements that were stored densely.
    #[allow(
        clippy::unnecessary_box_returns,
        reason = "every caller keeps it in a box, and it is counted and boxed in one place"
    )]
    fn from_dense(values: impl ExactSizeIterator<Item = JsValue>) -> Box<Self> {
        let count = values.len() as u32;
        let map: FxHashMap<u32, JsValue> = (0..count).zip(values).collect();
        boa_gc::external_memory::allocated(table_bytes::<JsValue>(map.capacity()));
        Box::new(Self {
            map,
            end: count,
            dense_from: count.saturating_mul(2),
        })
    }

    /// Returns whether the element was there before.
    fn insert(&mut self, key: u32, value: JsValue) -> bool {
        // An index is at most 2^32 - 2.
        self.end = self.end.max(key + 1);
        insert_counted(&mut self.map, key, value)
    }

    /// Changes the value of an element. `false` if there is none; nothing was done then.
    #[inline(never)]
    fn replace(&mut self, key: u32, value: &JsValue) -> bool {
        let Some(element) = self.map.get_mut(&key) else {
            return false;
        };
        *element = value.clone();
        true
    }

    /// Whether the elements have no hole and there are enough of them to store them densely again.
    fn is_filled(&self) -> bool {
        self.map.len() == self.end as usize && self.end >= self.dense_from
    }

    /// Moves the elements to dense storage. Only for elements without a hole.
    fn take_dense(&mut self) -> IndexedProperties {
        let map = std::mem::take(&mut self.map);
        let mut elements: ThinVec<JsValue> =
            std::iter::repeat_n(JsValue::undefined(), map.len()).collect();
        for (index, value) in map {
            elements[index as usize] = value;
        }
        if let Some(integers) = elements.iter().map(JsValue::as_i32).collect() {
            return IndexedProperties::DenseI32(counted(integers));
        }
        if let Some(numbers) = elements.iter().map(JsValue::as_number).collect() {
            return IndexedProperties::DenseF64(counted(numbers));
        }
        IndexedProperties::DenseElement(counted(elements))
    }
}

/// This represents all the indexed properties.
///
/// The index properties can be stored in two storage methods:
///
/// ## Dense Storage
///
/// Dense storage holds a contiguous array of properties where the index in the array is the key of the property.
/// These are known to be data descriptors with a value field, writable field set to `true`, configurable field set to `true`, enumerable field set to `true`.
///
/// Since we know the properties of the property descriptors (and they are all the same) we can omit it and just store only
/// the value field and construct the data property descriptor on demand.
///
/// ## Sparse Storage
///
/// This storage is used as a backup if the element keys are not continuous or the property descriptors
/// are not data descriptors with a value field, writable field set to `true`, configurable field set to `true`, enumerable field set to `true`.
///
/// This method uses more space, since we also have to store the property descriptors, not just the value.
/// It is also slower because we need to do a hash lookup.
///
/// Elements that are only values are stored densely again when the last hole between them is filled, see
/// [`SparseElements`].
#[derive(Debug, Trace, Finalize)]
pub enum IndexedProperties {
    /// Dense [`i32`] storage.
    DenseI32(ThinVec<i32>),

    /// Dense [`f64`] storage.
    DenseF64(ThinVec<f64>),

    /// Dense [`JsValue`] storage.
    DenseElement(ThinVec<JsValue>),

    /// Sparse storage that only keeps element values.
    SparseElement(Box<SparseElements>),

    /// Sparse storage that keeps full property descriptors.
    SparseProperty(Box<FxHashMap<u32, PropertyDescriptor>>),
}

/// What a read needs of a property that is there. A read makes no [`PropertyDescriptor`] for it.
#[derive(Debug)]
pub(crate) enum PropertyRead {
    /// The value of a data property, or `undefined` for an accessor without a getter.
    Value(JsValue),

    /// The getter of an accessor.
    Getter(JsValue),
}

impl PropertyRead {
    fn getter(getter: &JsValue) -> Self {
        if getter.is_undefined() {
            Self::Value(JsValue::undefined())
        } else {
            Self::Getter(getter.clone())
        }
    }
}

impl From<&PropertyDescriptor> for PropertyRead {
    fn from(property: &PropertyDescriptor) -> Self {
        match property.kind() {
            DescriptorKind::Data {
                value: Some(value), ..
            } => Self::Value(value.clone()),
            DescriptorKind::Accessor { get: Some(get), .. } => Self::getter(get),
            _ => Self::Value(JsValue::undefined()),
        }
    }
}

impl Default for IndexedProperties {
    #[inline]
    fn default() -> Self {
        Self::DenseI32(ThinVec::new())
    }
}

impl IndexedProperties {
    pub(crate) fn from_dense_js_value(elements: ThinVec<JsValue>) -> Self {
        if elements.is_empty() {
            return Self::default();
        }
        Self::DenseElement(counted(elements))
    }

    /// The elements of a small array whose values are all known. They are stored as if they had been pushed one after
    /// the other, but in one allocation with room for just them.
    #[inline]
    pub(crate) fn from_few<'a>(values: impl ExactSizeIterator<Item = &'a JsValue> + Clone) -> Self {
        fn all<'a, T>(
            values: impl ExactSizeIterator<Item = &'a JsValue>,
            get: impl Fn(&JsValue) -> Option<T>,
        ) -> Option<ThinVec<T>> {
            // Not `collect`, which asks for room for four at least.
            let mut elements = ThinVec::with_capacity(values.len());
            for value in values {
                elements.push(get(value)?);
            }
            Some(counted(elements))
        }

        // The first value that is no number says that all are stored as values, without a try that is thrown away.
        if values.clone().all(|value| value.as_i32().is_some()) {
            all(values, JsValue::as_i32).map(Self::DenseI32)
        } else if values.clone().all(|value| value.as_number().is_some()) {
            all(values, JsValue::as_number).map(Self::DenseF64)
        } else {
            all(values, |value| Some(value.clone())).map(Self::DenseElement)
        }
        .unwrap_or_default()
    }

    #[inline]
    fn property_simple_value(property: &PropertyDescriptor) -> Option<&JsValue> {
        if property.writable().unwrap_or(false)
            && property.enumerable().unwrap_or(false)
            && property.configurable().unwrap_or(false)
        {
            property.value()
        } else {
            None
        }
    }

    /// Get a property descriptor if it exists.
    fn get(&self, key: u32) -> Option<PropertyDescriptor> {
        let value = match self {
            Self::DenseI32(vec) => vec.get(key as usize).copied()?.into(),
            Self::DenseF64(vec) => vec.get(key as usize).copied()?.into(),
            Self::DenseElement(vec) => vec.get(key as usize)?.clone(),
            Self::SparseElement(sparse) => sparse.map.get(&key)?.clone(),
            Self::SparseProperty(map) => return map.get(&key).cloned(),
        };

        Some(
            PropertyDescriptorBuilder::new()
                .writable(true)
                .enumerable(true)
                .configurable(true)
                .value(value)
                .build(),
        )
    }

    /// Reads the element without making a descriptor for it.
    fn read(&self, key: u32) -> Option<PropertyRead> {
        let value = match self {
            Self::DenseI32(vec) => vec.get(key as usize).copied()?.into(),
            Self::DenseF64(vec) => vec.get(key as usize).copied()?.into(),
            Self::DenseElement(vec) => vec.get(key as usize)?.clone(),
            Self::SparseElement(sparse) => sparse.map.get(&key)?.clone(),
            Self::SparseProperty(map) => return map.get(&key).map(PropertyRead::from),
        };
        Some(PropertyRead::Value(value))
    }

    /// Helper function for converting from a dense storage type to sparse storage type.
    fn convert_dense_to_sparse<T>(vec: &mut ThinVec<T>) -> FxHashMap<u32, PropertyDescriptor>
    where
        T: Into<JsValue>,
    {
        let data = std::mem::take(vec);

        data.into_iter()
            .enumerate()
            .map(|(index, value)| {
                (
                    index as u32,
                    PropertyDescriptorBuilder::new()
                        .writable(true)
                        .enumerable(true)
                        .configurable(true)
                        .value(value.into())
                        .build(),
                )
            })
            .collect()
    }

    fn convert_to_sparse_and_insert(&mut self, key: u32, property: PropertyDescriptor) -> bool {
        let mut descriptors = match self {
            Self::DenseI32(vec) => Self::convert_dense_to_sparse(vec),
            Self::DenseF64(vec) => Self::convert_dense_to_sparse(vec),
            Self::DenseElement(vec) => Self::convert_dense_to_sparse(vec),
            Self::SparseElement(sparse) => sparse
                .map
                .iter()
                .map(|(&index, value)| {
                    (
                        index,
                        PropertyDescriptorBuilder::new()
                            .writable(true)
                            .enumerable(true)
                            .configurable(true)
                            .value(value.clone())
                            .build(),
                    )
                })
                .collect(),
            Self::SparseProperty(map) => {
                return insert_counted(map, key, property);
            }
        };

        let replaced = descriptors.insert(key, property).is_some();
        *self = Self::SparseProperty(counted_map(descriptors));
        replaced
    }

    /// Inserts a property descriptor with the specified key.
    fn insert(&mut self, key: u32, property: PropertyDescriptor) -> bool {
        let Some(value) = Self::property_simple_value(&property) else {
            return self.convert_to_sparse_and_insert(key, property);
        };

        match self {
            // Fast Path: contiguous array access without creating holes.
            Self::DenseI32(vec) if key <= vec.len() as u32 => {
                let len = vec.len() as u32;

                if let Some(val) = value.as_i32() {
                    // If the key is pointing one past the last element, we push it!
                    //
                    // Since the previous key is the current key - 1. Meaning that the elements are continuous.
                    if key == len {
                        push_counted(vec, val);
                        return false;
                    }

                    // If the key points at an already taken index, set it.
                    vec[key as usize] = val;
                    return true;
                }

                if let Some(num) = value.as_number() {
                    let mut vec =
                        counted(vec.iter().copied().map(f64::from).collect::<ThinVec<_>>());

                    // If the key is pointing one past the last element, we push it!
                    //
                    // Since the previous key is the current key - 1. Meaning that the elements are continuous.
                    if key == len {
                        push_counted(&mut vec, num);
                        *self = Self::DenseF64(vec);
                        return false;
                    }

                    // If the key points at an already taken index, set it.
                    vec[key as usize] = num;
                    *self = Self::DenseF64(vec);
                    return true;
                }

                let mut vec = counted(
                    vec.iter()
                        .copied()
                        .map(JsValue::from)
                        .collect::<ThinVec<JsValue>>(),
                );

                // If the key is pointing one past the last element, we push it!
                //
                // Since the previous key is the current key - 1. Meaning that the elements are continuous.
                if key == len {
                    push_counted(&mut vec, value.clone());
                    *self = Self::DenseElement(vec);
                    return false;
                }

                // If the key points at an already taken index, set it.
                vec[key as usize] = value.clone();
                *self = Self::DenseElement(vec);
                true
            }
            Self::DenseF64(vec) if key <= vec.len() as u32 => {
                let len = vec.len() as u32;

                if let Some(num) = value.as_number() {
                    // If the key is pointing one past the last element, we push it!
                    //
                    // Since the previous key is the current key - 1. Meaning that the elements are continuous.
                    if key == len {
                        push_counted(vec, num);
                        return false;
                    }

                    // If the key points at an already taken index, swap and return it.
                    vec[key as usize] = num;
                    return true;
                }

                let mut vec = counted(
                    vec.iter()
                        .copied()
                        .map(JsValue::from)
                        .collect::<ThinVec<JsValue>>(),
                );

                // If the key is pointing one past the last element, we push it!
                //
                // Since the previous key is the current key - 1. Meaning that the elements are continuous.
                if key == len {
                    push_counted(&mut vec, value.clone());
                    *self = Self::DenseElement(vec);
                    return false;
                }

                // If the key points at an already taken index, set it.
                vec[key as usize] = value.clone();
                *self = Self::DenseElement(vec);
                true
            }
            Self::DenseElement(vec) if key <= vec.len() as u32 => {
                let len = vec.len() as u32;

                // If the key is pointing one past the last element, we push it!
                //
                // Since the previous key is the current key - 1. Meaning that the elements are continuous.
                if key == len {
                    push_counted(vec, value.clone());
                    return false;
                }

                // If the key points at an already taken index, set it.
                vec[key as usize] = value.clone();
                true
            }
            // Creating a hole: transition dense storage into sparse element storage.
            Self::DenseI32(vec) => {
                let values = std::mem::take(vec).into_iter().map(JsValue::from);
                let mut sparse = SparseElements::from_dense(values);
                sparse.insert(key, value.clone());
                *self = Self::SparseElement(sparse);
                false
            }
            Self::DenseF64(vec) => {
                let values = std::mem::take(vec).into_iter().map(JsValue::from);
                let mut sparse = SparseElements::from_dense(values);
                sparse.insert(key, value.clone());
                *self = Self::SparseElement(sparse);
                false
            }
            Self::DenseElement(vec) => {
                let values = std::mem::take(vec).into_iter();
                let mut sparse = SparseElements::from_dense(values);
                sparse.insert(key, value.clone());
                *self = Self::SparseElement(sparse);
                false
            }
            Self::SparseElement(sparse) => {
                let replaced = sparse.insert(key, value.clone());
                if !replaced && sparse.is_filled() {
                    *self = sparse.take_dense();
                }
                replaced
            }
            Self::SparseProperty(map) => {
                let descriptor = PropertyDescriptorBuilder::new()
                    .value(value.clone())
                    .writable(true)
                    .enumerable(true)
                    .configurable(true)
                    .build();
                insert_counted(map, key, descriptor)
            }
        }
    }

    fn convert_to_sparse_and_remove(&mut self, key: u32) -> bool {
        let mut sparse = match self {
            Self::DenseI32(vec) => {
                SparseElements::from_dense(std::mem::take(vec).into_iter().map(JsValue::from))
            }
            Self::DenseF64(vec) => {
                SparseElements::from_dense(std::mem::take(vec).into_iter().map(JsValue::from))
            }
            Self::DenseElement(vec) => SparseElements::from_dense(std::mem::take(vec).into_iter()),
            Self::SparseProperty(map) => return map.remove(&key).is_some(),
            Self::SparseElement(sparse) => return sparse.map.remove(&key).is_some(),
        };

        let removed = sparse.map.remove(&key).is_some();
        *self = Self::SparseElement(sparse);
        removed
    }

    /// Removes a property descriptor with the specified key.
    fn remove(&mut self, key: u32) -> bool {
        match self {
            // Fast Paths: contiguous storage.
            //
            // If the key is pointing at the last element, then we pop it.
            Self::DenseI32(vec) if (key + 1) == vec.len() as u32 => {
                vec.pop();
                true
            }
            // If the key is out of range then don't do anything.
            Self::DenseI32(vec) if key >= vec.len() as u32 => false,
            Self::DenseF64(vec) if (key + 1) == vec.len() as u32 => {
                vec.pop();
                true
            }
            Self::DenseF64(vec) if key >= vec.len() as u32 => false,
            Self::DenseElement(vec) if (key + 1) == vec.len() as u32 => {
                vec.pop();
                true
            }
            Self::DenseElement(vec) if key >= vec.len() as u32 => false,
            // Slow Paths: non-contiguous storage.
            Self::SparseElement(sparse) => sparse.map.remove(&key).is_some(),
            Self::SparseProperty(map) => map.remove(&key).is_some(),
            _ => self.convert_to_sparse_and_remove(key),
        }
    }

    /// Check if we contain the key to a property descriptor.
    fn contains_key(&self, key: u32) -> bool {
        match self {
            Self::DenseI32(vec) => (0..vec.len() as u32).contains(&key),
            Self::DenseF64(vec) => (0..vec.len() as u32).contains(&key),
            Self::DenseElement(vec) => (0..vec.len() as u32).contains(&key),
            Self::SparseElement(sparse) => sparse.map.contains_key(&key),
            Self::SparseProperty(map) => map.contains_key(&key),
        }
    }

    /// Whether there is an element at `start` or after it. All elements must be before `end`.
    fn has_element_between(&self, start: u32, end: u32) -> bool {
        if let Some(count) = self.dense_len() {
            return count > start as usize;
        }
        // Whichever is shorter: asking for each place, or going through all the elements.
        let mut keys = self.keys();
        if (end.saturating_sub(start) as usize) < keys.len() {
            (start..end).any(|key| self.contains_key(key))
        } else {
            keys.any(|key| key >= start)
        }
    }

    /// The number of elements if they are dense.
    fn dense_len(&self) -> Option<usize> {
        match self {
            Self::DenseI32(vec) => Some(vec.len()),
            Self::DenseF64(vec) => Some(vec.len()),
            Self::DenseElement(vec) => Some(vec.len()),
            Self::SparseElement(_) | Self::SparseProperty(_) => None,
        }
    }

    /// Pushes a value to the end of the dense indexed properties.
    ///
    /// Returns `true` if the push succeeded (storage is dense), `false` if
    /// the storage is sparse and the caller should fall back to the slow path.
    ///
    /// Handles type transitions: `DenseI32` → `DenseF64` → `DenseElement`.
    pub(crate) fn push_dense(&mut self, value: &JsValue) -> bool {
        match self {
            Self::DenseI32(vec) => {
                if let Some(i) = value.as_i32() {
                    push_counted(vec, i);
                } else if let Some(n) = value.as_number() {
                    let mut new_vec: ThinVec<f64> =
                        counted(vec.iter().copied().map(f64::from).collect());
                    push_counted(&mut new_vec, n);
                    *self = Self::DenseF64(new_vec);
                } else {
                    let mut new_vec: ThinVec<JsValue> =
                        counted(vec.iter().copied().map(JsValue::from).collect());
                    push_counted(&mut new_vec, value.clone());
                    *self = Self::DenseElement(new_vec);
                }
                true
            }
            Self::DenseF64(vec) => {
                if let Some(n) = value.as_number() {
                    push_counted(vec, n);
                } else {
                    let mut new_vec: ThinVec<JsValue> =
                        counted(vec.iter().copied().map(JsValue::from).collect());
                    push_counted(&mut new_vec, value.clone());
                    *self = Self::DenseElement(new_vec);
                }
                true
            }
            Self::DenseElement(vec) => {
                push_counted(vec, value.clone());
                true
            }
            Self::SparseElement(_) | Self::SparseProperty(_) => false,
        }
    }

    /// Transform this array into a sparse array if it isn't so already.
    pub(crate) fn transform_to_sparse(&mut self) {
        let sparse = match self {
            Self::DenseI32(vec) => {
                SparseElements::from_dense(std::mem::take(vec).into_iter().map(JsValue::from))
            }
            Self::DenseF64(vec) => {
                SparseElements::from_dense(std::mem::take(vec).into_iter().map(JsValue::from))
            }
            Self::DenseElement(vec) => SparseElements::from_dense(std::mem::take(vec).into_iter()),
            Self::SparseElement(_) | Self::SparseProperty(_) => return,
        };
        *self = Self::SparseElement(sparse);
    }

    fn iter(&self) -> IndexProperties<'_> {
        match self {
            Self::DenseI32(vec) => IndexProperties::DenseI32(vec.iter().enumerate()),
            Self::DenseF64(vec) => IndexProperties::DenseF64(vec.iter().enumerate()),
            Self::DenseElement(vec) => IndexProperties::DenseElement(vec.iter().enumerate()),
            Self::SparseElement(sparse) => IndexProperties::SparseElement(sparse.map.iter()),
            Self::SparseProperty(map) => IndexProperties::SparseProperty(map.iter()),
        }
    }

    fn keys(&self) -> IndexPropertyKeys<'_> {
        match self {
            Self::DenseI32(vec) => IndexPropertyKeys::Dense(0..vec.len() as u32),
            Self::DenseF64(vec) => IndexPropertyKeys::Dense(0..vec.len() as u32),
            Self::DenseElement(vec) => IndexPropertyKeys::Dense(0..vec.len() as u32),
            Self::SparseElement(sparse) => IndexPropertyKeys::SparseElement(sparse.map.keys()),
            Self::SparseProperty(map) => IndexPropertyKeys::SparseProperty(map.keys()),
        }
    }

    fn values(&self) -> IndexPropertyValues<'_> {
        match self {
            Self::DenseI32(vec) => IndexPropertyValues::DenseI32(vec.iter()),
            Self::DenseF64(vec) => IndexPropertyValues::DenseF64(vec.iter()),
            Self::DenseElement(vec) => IndexPropertyValues::DenseElement(vec.iter()),
            Self::SparseElement(sparse) => IndexPropertyValues::SparseElement(sparse.map.values()),
            Self::SparseProperty(map) => IndexPropertyValues::SparseProperty(map.values()),
        }
    }
}

impl<'a> IntoIterator for &'a IndexedProperties {
    type IntoIter = IndexProperties<'a>;
    type Item = (u32, PropertyDescriptor);
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// A [`PropertyMap`] contains all the properties of an object.
///
/// The property values are stored in different data structures based on keys.
#[derive(Default, Debug, Trace, Finalize)]
pub struct PropertyMap {
    /// Properties stored with integers as keys.
    pub(crate) indexed_properties: IndexedProperties,

    pub(crate) shape: Shape,
    pub(crate) storage: ObjectStorage,
}

impl PropertyMap {
    /// Create a new [`PropertyMap`].
    #[must_use]
    #[inline]
    pub fn new(shape: Shape, indexed_properties: IndexedProperties) -> Self {
        Self {
            indexed_properties,
            shape,
            storage: Vec::default(),
        }
    }

    /// Construct a [`PropertyMap`] with the given prototype with a unique [`Shape`].
    #[must_use]
    #[inline]
    pub fn from_prototype_unique_shape(prototype: JsPrototype) -> Self {
        Self {
            indexed_properties: IndexedProperties::default(),
            shape: UniqueShape::new(prototype, PropertyTableInner::default()).into(),
            storage: Vec::default(),
        }
    }

    /// Construct a [`PropertyMap`] with the given prototype with a shared shape [`Shape`].
    #[must_use]
    #[inline]
    pub fn from_prototype_with_shared_shape(
        root_shape: &RootShape,
        prototype: JsPrototype,
    ) -> Self {
        let shape = root_shape.shape().change_prototype_transition(prototype);
        Self {
            indexed_properties: IndexedProperties::default(),
            shape: shape.into(),
            storage: Vec::default(),
        }
    }

    /// Get the property with the given key from the [`PropertyMap`].
    #[must_use]
    pub fn get(&self, key: &PropertyKey) -> Option<PropertyDescriptor> {
        if let PropertyKey::Index(index) = key {
            return self.indexed_properties.get(index.get());
        }
        if let Some(slot) = self.shape.lookup(key) {
            return Some(self.get_storage(slot));
        }

        None
    }

    /// Get the property with the given key from the [`PropertyMap`].
    #[must_use]
    pub(crate) fn get_with_slot(
        &self,
        key: &PropertyKey,
        out_slot: &mut Slot,
    ) -> Option<PropertyDescriptor> {
        if let PropertyKey::Index(index) = key {
            return self.indexed_properties.get(index.get());
        }
        if let Some(slot) = self.shape.lookup(key) {
            out_slot.index = slot.index;

            // Remove all descriptor attributes, but keep inline caching bits.
            out_slot.attributes = (out_slot.attributes & SlotAttributes::INLINE_CACHE_BITS)
                | slot.attributes
                | SlotAttributes::FOUND;
            return Some(self.get_storage(slot));
        }

        None
    }

    /// Reads the property with the given key without making a descriptor for it. `out_slot` gets what
    /// [`Self::get_with_slot`] gives it.
    #[must_use]
    pub(crate) fn read_with_slot(
        &self,
        key: &PropertyKey,
        out_slot: &mut Slot,
    ) -> Option<PropertyRead> {
        if let PropertyKey::Index(index) = key {
            return self.indexed_properties.read(index.get());
        }
        let slot = self.shape.lookup(key)?;
        out_slot.index = slot.index;

        // Remove all descriptor attributes, but keep inline caching bits.
        out_slot.attributes = (out_slot.attributes & SlotAttributes::INLINE_CACHE_BITS)
            | slot.attributes
            | SlotAttributes::FOUND;

        let index = slot.index as usize;
        Some(if !slot.attributes.is_accessor_descriptor() {
            PropertyRead::Value(self.storage[index].clone())
        } else if slot.attributes.has_get() {
            PropertyRead::getter(&self.storage[index])
        } else {
            PropertyRead::Value(JsValue::undefined())
        })
    }

    /// Get the property with the given key from the [`PropertyMap`].
    #[must_use]
    pub(crate) fn get_storage(&self, Slot { index, attributes }: Slot) -> PropertyDescriptor {
        let index = index as usize;
        let mut builder = PropertyDescriptor::builder()
            .configurable(attributes.contains(SlotAttributes::CONFIGURABLE))
            .enumerable(attributes.contains(SlotAttributes::ENUMERABLE));
        if attributes.is_accessor_descriptor() {
            if attributes.has_get() {
                builder = builder.get(self.storage[index].clone());
            }
            if attributes.has_set() {
                builder = builder.set(self.storage[index + 1].clone());
            }
        } else {
            builder = builder.writable(attributes.contains(SlotAttributes::WRITABLE));
            builder = builder.value(self.storage[index].clone());
        }
        builder.build()
    }

    /// The slot of a data property that is there and writable. `None` for every other key: one that is not
    /// there, an accessor, a property that is not writable, an index.
    pub(crate) fn writable_data_slot(&self, key: &PropertyKey) -> Option<Slot> {
        if matches!(key, PropertyKey::Index(_)) {
            return None;
        }
        let slot = self.shape.lookup(key)?;
        if slot.attributes.is_accessor_descriptor()
            || !slot.attributes.contains(SlotAttributes::WRITABLE)
        {
            return None;
        }
        Some(slot)
    }

    /// Insert the given property descriptor with the given key [`PropertyMap`].
    pub fn insert(&mut self, key: &PropertyKey, property: PropertyDescriptor) -> bool {
        let mut dummy_slot = Slot::new();
        self.insert_with_slot(key, property, &mut dummy_slot)
    }

    /// Insert the given property descriptor with the given key [`PropertyMap`].
    pub(crate) fn insert_with_slot(
        &mut self,
        key: &PropertyKey,
        property: PropertyDescriptor,
        out_slot: &mut Slot,
    ) -> bool {
        if let PropertyKey::Index(index) = key {
            return self.indexed_properties.insert(index.get(), property);
        }

        let attributes = property.to_slot_attributes();

        if let Some(slot) = self.shape.lookup(key) {
            let index = slot.index as usize;

            if slot.attributes != attributes {
                let key = TransitionKey {
                    property_key: key.clone(),
                    attributes,
                };
                let transition = self.shape.change_attributes_transition(key);
                self.shape = transition.shape;
                match transition.action {
                    ChangeTransitionAction::Nothing => {}
                    ChangeTransitionAction::Remove => {
                        self.storage.remove(slot.index as usize + 1);
                    }
                    ChangeTransitionAction::Insert => {
                        // insert after index which is (index + 1).
                        let capacity = self.storage.capacity();
                        self.storage.insert(index, JsValue::undefined());
                        report_storage(&self.storage, capacity);
                    }
                }
            }

            if attributes.is_accessor_descriptor() {
                if attributes.has_get() {
                    self.storage[index] = property
                        .get()
                        .cloned()
                        .map(JsValue::new)
                        .unwrap_or_default();
                }
                if attributes.has_set() {
                    self.storage[index + 1] = property
                        .set()
                        .cloned()
                        .map(JsValue::new)
                        .unwrap_or_default();
                }
            } else {
                self.storage[index] = property.expect_value().clone();
            }
            out_slot.index = slot.index;
            out_slot.attributes =
                (out_slot.attributes & SlotAttributes::INLINE_CACHE_BITS) | attributes;
            return true;
        }

        let transition_key = TransitionKey {
            property_key: key.clone(),
            attributes,
        };
        self.shape = self.shape.insert_property_transition(transition_key);

        // Make Sure that if we are inserting, it has the correct slot index.
        debug_assert_eq!(
            self.shape.lookup(key),
            Some(Slot {
                index: self.storage.len() as u32,
                attributes
            })
        );

        out_slot.index = self.storage.len() as u32;
        out_slot.attributes =
            (out_slot.attributes & SlotAttributes::INLINE_CACHE_BITS) | attributes;

        let capacity = self.storage.capacity();
        if attributes.is_accessor_descriptor() {
            self.storage.push(
                property
                    .get()
                    .cloned()
                    .map(JsValue::new)
                    .unwrap_or_default(),
            );
            self.storage.push(
                property
                    .set()
                    .cloned()
                    .map(JsValue::new)
                    .unwrap_or_default(),
            );
        } else {
            self.storage
                .push(property.value().cloned().unwrap_or_default());
        }
        report_storage(&self.storage, capacity);

        false
    }

    /// Whether an array whose first property is its `length` has an element at `index` or after it.
    /// An array has none at its `length` or after it.
    pub(crate) fn has_element_from(&self, index: u32) -> bool {
        // A `length` that is no number is no bound; all elements are looked at then.
        let length = self.storage[0]
            .as_number()
            .map_or(u32::MAX, |length| length as u32);
        self.indexed_properties.has_element_between(index, length)
    }

    /// Whether `index` is the one right after the dense elements. Not if the elements are not dense.
    pub(crate) fn appends_at(&self, index: u32) -> bool {
        self.indexed_properties.dense_len() == Some(index as usize)
    }

    /// Adds the element `index` after the dense elements of an array whose first property is its `length`, and makes
    /// the `length` longer if it has to be. `false` if it could not; nothing was done then. The caller knows that
    /// [`Self::appends_at`] holds and that a new element may be added.
    pub(crate) fn append_element(&mut self, index: u32, value: &JsValue) -> bool {
        debug_assert!(self.appends_at(index));
        let Some(length) = self.storage[0].as_number() else {
            return false;
        };
        if !self.indexed_properties.push_dense(value) {
            return false;
        }
        if f64::from(index) >= length {
            self.storage[0] = JsValue::new(index + 1);
        }
        true
    }

    /// Adds a data property that is writable, enumerable and configurable. The caller knows that there is none
    /// with this key.
    pub(crate) fn add_data_property(&mut self, key: &PropertyKey, value: &JsValue) {
        debug_assert!(!self.contains_key(key));
        if let PropertyKey::Index(index) = key {
            let index = index.get();
            if self.indexed_properties.dense_len() != Some(index as usize)
                || !self.indexed_properties.push_dense(value)
            {
                let property = PropertyDescriptor::builder()
                    .value(value.clone())
                    .writable(true)
                    .enumerable(true)
                    .configurable(true)
                    .build();
                self.indexed_properties.insert(index, property);
            }
            return;
        }

        self.shape = self.shape.insert_property_transition(TransitionKey {
            property_key: key.clone(),
            attributes: SlotAttributes::OF_A_NEW_PROPERTY,
        });
        let capacity = self.storage.capacity();
        self.storage.push(value.clone());
        report_storage(&self.storage, capacity);
    }

    /// Adds a property whose shape is known: `shape` is the present one with that property.
    #[inline]
    pub(crate) fn add_with_shape(&mut self, shape: Shape, value: JsValue) {
        self.shape = shape;
        let capacity = self.storage.capacity();
        self.storage.push(value);
        report_storage(&self.storage, capacity);
    }

    /// [`Self::add_data_property`] for the properties of an array, whose `length` grows with its elements.
    /// Nothing is done and the result is `false` if the `length` would have to grow and is not writable.
    pub(crate) fn add_to_array(&mut self, key: &PropertyKey, value: &JsValue) -> bool {
        if let PropertyKey::Index(index) = key {
            let length = StaticJsStrings::LENGTH.into();
            let Some(slot) = self.shape.lookup(&length) else {
                return false;
            };
            let place = slot.index as usize;
            let new_length = index.get() + 1;
            let Some(old_length) = self.storage[place].as_number() else {
                return false;
            };
            if old_length < f64::from(new_length) {
                if !slot.attributes.contains(SlotAttributes::WRITABLE) {
                    return false;
                }
                self.storage[place] = JsValue::new(new_length);
            }
        }
        self.add_data_property(key, value);
        true
    }

    /// Puts `values` before the elements of an array (`at_front`) or after them, and makes its `length` larger. The
    /// caller knows that the array can get new elements.
    ///
    /// Nothing is done and the result is `false` if the elements are not stored densely from 0 to the `length`, or
    /// if the `length` is not writable or would be too large.
    pub(crate) fn extend_array(&mut self, values: &[JsValue], at_front: bool) -> bool {
        let Some(slot) = self.shape.lookup(&StaticJsStrings::LENGTH.into()) else {
            return false;
        };
        let place = slot.index as usize;
        let Some(count) = self.indexed_properties.dense_len() else {
            return false;
        };
        let Some(new_length) = count
            .checked_add(values.len())
            .and_then(|length| u32::try_from(length).ok())
        else {
            return false;
        };
        if !slot.attributes.contains(SlotAttributes::WRITABLE)
            || self.storage[place].as_number().map(f64::to_bits)
                != Some(f64::from(count as u32).to_bits())
        {
            return false;
        }

        for value in values {
            self.indexed_properties.push_dense(value);
        }
        if at_front {
            match &mut self.indexed_properties {
                IndexedProperties::DenseI32(vec) => vec.rotate_right(values.len()),
                IndexedProperties::DenseF64(vec) => vec.rotate_right(values.len()),
                IndexedProperties::DenseElement(vec) => vec.rotate_right(values.len()),
                IndexedProperties::SparseElement(_) | IndexedProperties::SparseProperty(_) => {}
            }
        }
        self.storage[place] = JsValue::new(new_length);
        true
    }

    /// Remove the property with the given key from the [`PropertyMap`].
    pub fn remove(&mut self, key: &PropertyKey) -> bool {
        if let PropertyKey::Index(index) = key {
            return self.indexed_properties.remove(index.get());
        }
        if let Some(slot) = self.shape.lookup(key) {
            // shift all elements when removing.
            if slot.attributes.is_accessor_descriptor() {
                self.storage.remove(slot.index as usize + 1);
            }
            self.storage.remove(slot.index as usize);

            self.shape = self.shape.remove_property_transition(key);
            return true;
        }

        false
    }

    /// Notes that an inline cache has an entry whose way goes over the object of these properties.
    /// The object gets a shape of its own for that, if it has none. See `vm/inline_cache/mod.rs`.
    pub(crate) fn set_on_cached_chain(&mut self) {
        if let Some(shape) = self.shape.to_own() {
            self.shape = shape;
        }
        if let Some(shape) = self.shape.as_unique() {
            shape.set_on_cached_chain();
        }
    }

    /// Overrides all the indexed properties, setting it to dense storage.
    pub(crate) fn override_indexed_properties(&mut self, properties: ThinVec<JsValue>) {
        self.indexed_properties = IndexedProperties::DenseElement(counted(properties));
    }

    pub(crate) fn get_dense_property(&self, index: u32) -> Option<JsValue> {
        let index = index as usize;
        match &self.indexed_properties {
            IndexedProperties::DenseI32(properties) => {
                properties.get(index).copied().map(JsValue::from)
            }
            IndexedProperties::DenseF64(properties) => {
                properties.get(index).copied().map(JsValue::from)
            }
            IndexedProperties::DenseElement(properties) => properties.get(index).cloned(),
            IndexedProperties::SparseProperty(_) | IndexedProperties::SparseElement(_) => None,
        }
    }

    /// Changes the value of an element that is there and that is only a value, so writable. `false` in all other
    /// cases; nothing was done then.
    pub(crate) fn set_dense_property(&mut self, index: u32, value: &JsValue) -> bool {
        let index = index as usize;

        match &mut self.indexed_properties {
            IndexedProperties::DenseI32(properties) => {
                let Some(element) = properties.get_mut(index) else {
                    return false;
                };

                // If it can fit in a i32 and the truncated version is
                // equal to the original then it is an integer.
                let is_rational_integer = |n: f64| n.to_bits() == f64::from(n as i32).to_bits();

                let value = match value.variant() {
                    JsVariant::Integer32(n) => n,
                    JsVariant::Float64(n) if is_rational_integer(n) => n as i32,
                    JsVariant::Float64(value) => {
                        let mut properties = properties
                            .iter()
                            .copied()
                            .map(f64::from)
                            .collect::<ThinVec<_>>();
                        properties[index] = value;
                        self.indexed_properties = IndexedProperties::DenseF64(counted(properties));

                        return true;
                    }
                    _ => {
                        let mut properties = properties
                            .iter()
                            .copied()
                            .map(JsValue::from)
                            .collect::<ThinVec<_>>();
                        properties[index] = value.clone();
                        self.indexed_properties =
                            IndexedProperties::DenseElement(counted(properties));

                        return true;
                    }
                };

                *element = value;
                true
            }
            IndexedProperties::DenseF64(properties) => {
                let Some(element) = properties.get_mut(index) else {
                    return false;
                };

                let Some(value) = value.as_number() else {
                    let mut properties = properties
                        .iter()
                        .copied()
                        .map(JsValue::from)
                        .collect::<ThinVec<_>>();
                    properties[index] = value.clone();
                    self.indexed_properties = IndexedProperties::DenseElement(counted(properties));
                    return true;
                };

                *element = value;
                true
            }
            IndexedProperties::DenseElement(properties) => {
                let Some(element) = properties.get_mut(index) else {
                    return false;
                };
                *element = value.clone();
                true
            }
            IndexedProperties::SparseElement(sparse) => sparse.replace(index as u32, value),
            IndexedProperties::SparseProperty(_) => false,
        }
    }

    /// Returns the vec of dense indexed properties if they exist.
    pub(crate) fn to_dense_indexed_properties(&self) -> Option<ThinVec<JsValue>> {
        match &self.indexed_properties {
            IndexedProperties::DenseI32(properties) => {
                Some(properties.iter().copied().map(JsValue::from).collect())
            }
            IndexedProperties::DenseF64(properties) => {
                Some(properties.iter().copied().map(JsValue::from).collect())
            }
            IndexedProperties::DenseElement(properties) => Some(properties.clone()),
            IndexedProperties::SparseProperty(_) | IndexedProperties::SparseElement(_) => None,
        }
    }

    /// A copy of the elements and their number, if they are dense.
    pub(crate) fn dense_elements(&self) -> Option<(IndexedProperties, usize)> {
        Some(match &self.indexed_properties {
            IndexedProperties::DenseI32(elements) => (
                IndexedProperties::DenseI32(counted(elements.clone())),
                elements.len(),
            ),
            IndexedProperties::DenseF64(elements) => (
                IndexedProperties::DenseF64(counted(elements.clone())),
                elements.len(),
            ),
            IndexedProperties::DenseElement(elements) => (
                IndexedProperties::DenseElement(counted(elements.clone())),
                elements.len(),
            ),
            IndexedProperties::SparseProperty(_) | IndexedProperties::SparseElement(_) => {
                return None;
            }
        })
    }

    /// A copy of the elements from `start` to before `end`, if they are dense and all there.
    pub(crate) fn dense_elements_between(
        &self,
        start: usize,
        end: usize,
    ) -> Option<IndexedProperties> {
        Some(match &self.indexed_properties {
            IndexedProperties::DenseI32(elements) => {
                IndexedProperties::DenseI32(counted(elements.get(start..end)?.into()))
            }
            IndexedProperties::DenseF64(elements) => {
                IndexedProperties::DenseF64(counted(elements.get(start..end)?.into()))
            }
            IndexedProperties::DenseElement(elements) => {
                IndexedProperties::DenseElement(counted(elements.get(start..end)?.into()))
            }
            IndexedProperties::SparseProperty(_) | IndexedProperties::SparseElement(_) => {
                return None;
            }
        })
    }

    /// The keys that are strings or indices and enumerable, in the order of `[[OwnPropertyKeys]]`.
    /// `None` if the elements have descriptors of their own.
    pub(crate) fn enumerable_string_keys(&self) -> Option<Vec<JsValue>> {
        if matches!(
            self.indexed_properties,
            IndexedProperties::SparseProperty(_)
        ) {
            return None;
        }
        let mut indices: Vec<u32> = self.index_property_keys().collect();
        indices.sort_unstable();
        let mut keys: Vec<JsValue> = indices
            .into_iter()
            .map(|index| JsString::from(index.to_string()).into())
            .collect();
        self.shape.push_enumerable_string_keys(&mut keys);
        Some(keys)
    }

    /// Returns the vec of dense indexed properties if they exist.
    pub(crate) fn dense_indexed_properties_mut(&mut self) -> Option<&mut ThinVec<JsValue>> {
        if let IndexedProperties::DenseElement(properties) = &mut self.indexed_properties {
            Some(properties)
        } else {
            None
        }
    }

    /// An iterator visiting all indexed key-value pairs in arbitrary order. The iterator element type is `(&'a u32, &'a Property)`.
    ///
    /// This iterator does not recurse down the prototype chain.
    #[inline]
    #[must_use]
    pub fn index_properties(&self) -> IndexProperties<'_> {
        self.indexed_properties.iter()
    }

    /// An iterator visiting all index keys in arbitrary order. The iterator element type is `&'a u32`.
    ///
    /// This iterator does not recurse down the prototype chain.
    #[inline]
    #[must_use]
    pub fn index_property_keys(&self) -> IndexPropertyKeys<'_> {
        self.indexed_properties.keys()
    }

    /// An iterator visiting all index values in arbitrary order. The iterator element type is `&'a Property`.
    ///
    /// This iterator does not recurse down the prototype chain.
    #[inline]
    #[must_use]
    pub fn index_property_values(&self) -> IndexPropertyValues<'_> {
        self.indexed_properties.values()
    }

    /// Returns `true` if the given key is contained in the [`PropertyMap`].
    #[inline]
    #[must_use]
    pub fn contains_key(&self, key: &PropertyKey) -> bool {
        if let PropertyKey::Index(index) = key {
            return self.indexed_properties.contains_key(index.get());
        }
        self.shape.lookup(key).is_some()
    }
}

/// An iterator over the indexed property entries of an `Object`.
#[derive(Debug, Clone)]
pub enum IndexProperties<'a> {
    /// An iterator over dense i32, Vec backed indexed property entries of an `Object`.
    DenseI32(std::iter::Enumerate<std::slice::Iter<'a, i32>>),

    /// An iterator over dense f64, Vec backed indexed property entries of an `Object`.
    DenseF64(std::iter::Enumerate<std::slice::Iter<'a, f64>>),

    /// An iterator over dense, Vec backed indexed property entries of an `Object`.
    DenseElement(std::iter::Enumerate<std::slice::Iter<'a, JsValue>>),

    /// An iterator over sparse, `HashMap` backed indexed property entries storing raw values.
    SparseElement(hash_map::Iter<'a, u32, JsValue>),

    /// An iterator over sparse, `HashMap` backed indexed property entries storing descriptors.
    SparseProperty(hash_map::Iter<'a, u32, PropertyDescriptor>),
}

impl Iterator for IndexProperties<'_> {
    type Item = (u32, PropertyDescriptor);

    fn next(&mut self) -> Option<Self::Item> {
        let (index, value) = match self {
            Self::DenseI32(vec) => vec
                .next()
                .map(|(index, value)| (index, JsValue::from(*value)))?,
            Self::DenseF64(vec) => vec
                .next()
                .map(|(index, value)| (index, JsValue::from(*value)))?,
            Self::DenseElement(vec) => vec.next().map(|(index, value)| (index, value.clone()))?,
            Self::SparseProperty(map) => {
                return map.next().map(|(index, value)| (*index, value.clone()));
            }
            Self::SparseElement(map) => map
                .next()
                .map(|(index, value)| (*index as usize, value.clone()))?,
        };

        Some((
            index as u32,
            PropertyDescriptorBuilder::new()
                .writable(true)
                .configurable(true)
                .enumerable(true)
                .value(value.clone())
                .build(),
        ))
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::DenseI32(vec) => vec.size_hint(),
            Self::DenseF64(vec) => vec.size_hint(),
            Self::DenseElement(vec) => vec.size_hint(),
            Self::SparseProperty(map) => map.size_hint(),
            Self::SparseElement(map) => map.size_hint(),
        }
    }
}

impl ExactSizeIterator for IndexProperties<'_> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::DenseI32(vec) => vec.len(),
            Self::DenseF64(vec) => vec.len(),
            Self::DenseElement(vec) => vec.len(),
            Self::SparseProperty(map) => map.len(),
            Self::SparseElement(map) => map.len(),
        }
    }
}

impl FusedIterator for IndexProperties<'_> {}

/// An iterator over the index keys (`u32`) of an `Object`.
#[derive(Debug, Clone)]
pub enum IndexPropertyKeys<'a> {
    /// An iterator over dense, Vec backed indexed property entries of an `Object`.
    Dense(std::ops::Range<u32>),

    /// An iterator over sparse, `HashMap` backed indexed property entries of an `Object`.
    SparseProperty(hash_map::Keys<'a, u32, PropertyDescriptor>),

    /// An iterator over sparse, `HashMap` backed indexed property entries storing values.
    SparseElement(hash_map::Keys<'a, u32, JsValue>),
}

impl Iterator for IndexPropertyKeys<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Dense(vec) => vec.next(),
            Self::SparseProperty(map) => map.next().copied(),
            Self::SparseElement(map) => map.next().copied(),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Dense(vec) => vec.size_hint(),
            Self::SparseProperty(map) => map.size_hint(),
            Self::SparseElement(map) => map.size_hint(),
        }
    }
}

impl ExactSizeIterator for IndexPropertyKeys<'_> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Dense(vec) => vec.len(),
            Self::SparseProperty(map) => map.len(),
            Self::SparseElement(map) => map.len(),
        }
    }
}

impl FusedIterator for IndexPropertyKeys<'_> {}

/// An iterator over the index values (`Property`) of an `Object`.
#[derive(Debug, Clone)]
#[allow(variant_size_differences)]
pub enum IndexPropertyValues<'a> {
    /// An iterator over dense, Vec backed indexed property entries of an `Object`.
    DenseI32(std::slice::Iter<'a, i32>),

    /// An iterator over dense, Vec backed indexed property entries of an `Object`.
    DenseF64(std::slice::Iter<'a, f64>),

    /// An iterator over dense, Vec backed indexed property entries of an `Object`.
    DenseElement(std::slice::Iter<'a, JsValue>),

    /// An iterator over sparse, `HashMap` backed indexed property entries of an `Object`.
    SparseProperty(hash_map::Values<'a, u32, PropertyDescriptor>),

    /// An iterator over sparse, `HashMap` backed indexed property entries storing values.
    SparseElement(hash_map::Values<'a, u32, JsValue>),
}

impl Iterator for IndexPropertyValues<'_> {
    type Item = PropertyDescriptor;

    fn next(&mut self) -> Option<Self::Item> {
        let value = match self {
            Self::DenseI32(vec) => vec.next().copied()?.into(),
            Self::DenseF64(vec) => vec.next().copied()?.into(),
            Self::DenseElement(vec) => vec.next().cloned()?,
            Self::SparseProperty(map) => return map.next().cloned(),
            Self::SparseElement(map) => map.next().cloned()?,
        };

        Some(
            PropertyDescriptorBuilder::new()
                .writable(true)
                .configurable(true)
                .enumerable(true)
                .value(value)
                .build(),
        )
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::DenseI32(vec) => vec.size_hint(),
            Self::DenseF64(vec) => vec.size_hint(),
            Self::DenseElement(vec) => vec.size_hint(),
            Self::SparseProperty(map) => map.size_hint(),
            Self::SparseElement(map) => map.size_hint(),
        }
    }
}

impl ExactSizeIterator for IndexPropertyValues<'_> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::DenseI32(vec) => vec.len(),
            Self::DenseF64(vec) => vec.len(),
            Self::DenseElement(vec) => vec.len(),
            Self::SparseProperty(map) => map.len(),
            Self::SparseElement(map) => map.len(),
        }
    }
}
