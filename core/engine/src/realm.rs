//! Boa's implementation of ECMAScript's `Realm Records`
//!
//! Conceptually, a realm consists of a set of intrinsic objects, an ECMAScript global environment,
//! all of the ECMAScript code that is loaded within the scope of that global environment,
//! and other associated state and resources.
//!
//! A realm is represented in this implementation as a Realm struct with the fields specified from the spec.

use std::{
    any::TypeId,
    cell::{Cell, RefCell},
    num::NonZeroU64,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{
    Context, HostDefined, JsNativeError, JsObject, JsResult, JsString,
    builtins::regexp::LegacyStatics,
    class::Class,
    context::{
        HostHooks,
        intrinsics::{Intrinsics, StandardConstructor},
    },
    environments::{DeclarativeEnvironment, GlobalNames},
    module::Module,
    object::shape::RootShape,
    read_before::ReaderGroup,
};
use boa_ast::scope::Scope;
use boa_engine::JsValue;
use boa_engine::property::{Attribute, PropertyDescriptor, PropertyKey};
use boa_gc::{Finalize, Gc, GcRef, GcRefCell, GcRefMut, Trace};
use rustc_hash::FxHashMap;

/// Representation of a Realm.
///
/// In the specification these are called Realm Records.
#[derive(Clone, Trace, Finalize)]
pub struct Realm {
    inner: Gc<Inner>,
}

impl Eq for Realm {}

impl PartialEq for Realm {
    fn eq(&self, other: &Self) -> bool {
        Gc::ptr_eq(&self.inner, &other.inner)
    }
}

impl std::fmt::Debug for Realm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Realm")
            .field("intrinsics", &self.inner.intrinsics)
            .field("environment", &self.inner.environment)
            .field("global_object", &self.inner.global_object)
            .field("global_this", &self.inner.global_this)
            .finish()
    }
}

#[derive(Trace, Finalize)]
struct Inner {
    intrinsics: Intrinsics,

    /// The global declarative environment of this realm.
    environment: Gc<DeclarativeEnvironment>,

    /// The global scope of this realm.
    /// This is directly related to the global declarative environment.
    // Safety: Nothing in `Scope` needs tracing.
    #[unsafe_ignore_trace]
    scope: Scope,

    /// Which bindings of the global scope are declared by now.
    // Safety: Nothing in `GlobalNames` needs tracing.
    #[unsafe_ignore_trace]
    global_names: GlobalNames,

    global_object: JsObject,
    global_this: JsObject,
    template_map: GcRefCell<FxHashMap<u64, JsObject>>,
    loaded_modules: GcRefCell<FxHashMap<JsString, Module>>,
    host_classes: GcRefCell<FxHashMap<TypeId, StandardConstructor>>,

    host_defined: GcRefCell<HostDefined>,

    /// The last match, for `RegExp.$1` and its like.
    // Safety: Nothing in `LegacyStatics` needs tracing.
    #[unsafe_ignore_trace]
    legacy_regexp: RefCell<LegacyStatics>,

    /// Which other realms may take what is kept of the scripts that this one reads.
    #[unsafe_ignore_trace]
    reader_group: Cell<ReaderGroup>,
}

impl Realm {
    /// Create a new [`Realm`].
    #[inline]
    pub fn create(hooks: &dyn HostHooks, root_shape: &RootShape) -> JsResult<Self> {
        /// No two realms of the process have the same.
        static NEXT: AtomicU64 = AtomicU64::new(0);

        let intrinsics = Intrinsics::uninit(root_shape).ok_or_else(|| {
            JsNativeError::typ().with_message("failed to create the realm intrinsics")
        })?;

        let global_object = hooks.create_global_object(&intrinsics);
        let global_this = hooks
            .create_global_this(&intrinsics)
            .unwrap_or_else(|| global_object.clone());
        let environment = Gc::new(DeclarativeEnvironment::global());
        let scope = Scope::new_global();

        let realm = Self {
            inner: Gc::new(Inner {
                intrinsics,
                environment,
                scope,
                global_names: GlobalNames::default(),
                global_object,
                global_this,
                template_map: GcRefCell::default(),
                loaded_modules: GcRefCell::default(),
                host_classes: GcRefCell::default(),
                host_defined: GcRefCell::default(),
                legacy_regexp: RefCell::default(),
                reader_group: Cell::new(ReaderGroup::OneRealm(
                    NEXT.fetch_add(1, Ordering::Relaxed),
                )),
            }),
        };

        realm.initialize();

        Ok(realm)
    }

    pub(crate) fn legacy_regexp(&self) -> &RefCell<LegacyStatics> {
        &self.inner.legacy_regexp
    }

    /// Gets the intrinsics of this `Realm`.
    #[inline]
    #[must_use]
    pub fn intrinsics(&self) -> &Intrinsics {
        &self.inner.intrinsics
    }

    /// Returns an immutable reference to the [`ECMAScript specification`][spec] defined
    /// [`\[\[\HostDefined]\]`][`HostDefined`] field of the [`Realm`].
    ///
    /// [spec]: https://tc39.es/ecma262/#table-realm-record-fields
    ///
    /// # Panics
    ///
    /// Panics if [`HostDefined`] field is mutably borrowed.
    #[inline]
    #[must_use]
    pub fn host_defined(&self) -> GcRef<'_, HostDefined> {
        self.inner.host_defined.borrow()
    }

    /// Returns a mutable reference to [`ECMAScript specification`][spec] defined
    /// [`\[\[\HostDefined]\]`][`HostDefined`] field of the [`Realm`].
    ///
    /// [spec]: https://tc39.es/ecma262/#table-realm-record-fields
    ///
    /// # Panics
    ///
    /// Panics if [`HostDefined`] field is borrowed.
    #[inline]
    #[must_use]
    pub fn host_defined_mut(&self) -> GcRefMut<'_, HostDefined> {
        self.inner.host_defined.borrow_mut()
    }

    /// Checks if this `Realm` has the class `C` registered into its class map.
    #[must_use]
    pub fn has_class<C: Class>(&self) -> bool {
        self.inner
            .host_classes
            .borrow()
            .contains_key(&TypeId::of::<C>())
    }

    /// Gets the constructor and prototype of the class `C` if it is registered in the class map.
    #[must_use]
    pub fn get_class<C: Class>(&self) -> Option<StandardConstructor> {
        self.inner
            .host_classes
            .borrow()
            .get(&TypeId::of::<C>())
            .cloned()
    }

    /// Lets this realm share what is kept of scripts, modules and functions that were read with all realms of
    /// the same context that have the same number. A realm without a number shares it with no other.
    ///
    /// A script can find out by time whether a text was read before. So a host gives two realms the same number
    /// only if each may know what the other one loads. It does so before the realm reads its first script.
    pub fn set_reader_group(&self, group: NonZeroU64) {
        self.inner.reader_group.set(ReaderGroup::Numbered(group));
    }

    /// The number that [`Self::set_reader_group`] gave this realm.
    #[must_use]
    pub fn reader_group_number(&self) -> Option<NonZeroU64> {
        match self.reader_group() {
            ReaderGroup::Numbered(group) => Some(group),
            ReaderGroup::OneRealm(_) => None,
        }
    }

    /// Whose kept scripts this realm uses.
    pub(crate) fn reader_group(&self) -> ReaderGroup {
        self.inner.reader_group.get()
    }

    pub(crate) fn environment(&self) -> &Gc<DeclarativeEnvironment> {
        &self.inner.environment
    }

    /// Returns the scope of this realm.
    #[must_use]
    pub fn scope(&self) -> &Scope {
        &self.inner.scope
    }

    pub(crate) fn global_object(&self) -> &JsObject {
        &self.inner.global_object
    }

    pub(crate) fn global_this(&self) -> &JsObject {
        &self.inner.global_this
    }

    pub(crate) fn loaded_modules(&self) -> &GcRefCell<FxHashMap<JsString, Module>> {
        &self.inner.loaded_modules
    }

    /// Returns which bindings of the global scope are declared by now.
    pub(crate) fn global_names(&self) -> &GlobalNames {
        &self.inner.global_names
    }

    /// Declares a `let`, `const` or `class` of a script that starts to run, without a value.
    pub(crate) fn declare_global_name(&self, name: &JsString, mutable: bool) {
        let binding = self
            .scope()
            .get_binding(name)
            .expect("parsing the script put its names into the global scope");
        let index = binding.binding_index();

        self.environment().grow(index as usize + 1);

        self.scope().declare_global(name);
        self.global_names().declare(index, mutable);
    }

    /// Finds the index of a declared `let`, `const` or `class` of the global scope.
    #[cold]
    pub(crate) fn find_declared_name(&self, name: &JsString) -> Option<u32> {
        let index = self.scope().get_binding(name)?.binding_index();
        self.global_names().is_declared(index).then_some(index)
    }

    pub(crate) fn push_template(&self, site: u64, template: JsObject) {
        self.inner.template_map.borrow_mut().insert(site, template);
    }

    pub(crate) fn lookup_template(&self, site: u64) -> Option<JsObject> {
        self.inner.template_map.borrow().get(&site).cloned()
    }

    /// Register a property on the global object of this realm.
    ///
    /// It will return an error if the property is already defined.
    pub fn register_property<K, V>(
        &self,
        key: K,
        value: V,
        attribute: Attribute,
        context: &mut Context,
    ) -> JsResult<()>
    where
        K: Into<PropertyKey>,
        V: Into<JsValue>,
    {
        self.global_object().define_property_or_throw(
            key,
            PropertyDescriptor::builder()
                .value(value)
                .writable(attribute.writable())
                .enumerable(attribute.enumerable())
                .configurable(attribute.configurable()),
            context,
        )?;
        Ok(())
    }

    /// Register a class `C` in this realm.
    pub fn register_class<C: Class>(&self, spec: StandardConstructor) {
        self.inner
            .host_classes
            .borrow_mut()
            .insert(TypeId::of::<C>(), spec);
    }

    /// Unregister a class `C` in this realm.
    #[must_use]
    pub fn unregister_class<C: Class>(&self) -> Option<StandardConstructor> {
        self.inner
            .host_classes
            .borrow_mut()
            .remove(&TypeId::of::<C>())
    }

    pub(crate) fn addr(&self) -> *const () {
        let ptr: *const _ = &raw const *self.inner;
        ptr.cast()
    }
}
