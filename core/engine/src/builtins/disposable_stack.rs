//! This module implements the global `DisposableStack` and `AsyncDisposableStack` objects.
//!
//! More information:
//!  - [ECMAScript reference][spec]
//!
//! [spec]: https://tc39.es/proposal-explicit-resource-management/#sec-disposablestack-objects

use std::ops::ControlFlow;

use boa_gc::{Finalize, GcRefCell, Trace};

use super::{BuiltInBuilder, BuiltInConstructor, BuiltInObject, IntrinsicObject};
use crate::{
    Context, JsArgs, JsData, JsError, JsResult, JsString, JsValue,
    builtins::{error::SuppressedError, promise::ResolvingFunctions},
    context::intrinsics::{Intrinsics, StandardConstructor, StandardConstructors},
    js_error, js_string,
    native_function::{CoroutineState, NativeCoroutine},
    object::{JsFunction, JsObject, JsPromise, internal_methods::get_prototype_from_constructor},
    property::Attribute,
    realm::Realm,
    string::StaticJsStrings,
    symbol::JsSymbol,
    vm::{CompletionRecord, opcode::dispose_method},
};

/// One resource of a stack.
#[derive(Trace, Finalize)]
struct Resource {
    /// The `this` of the method.
    this: JsValue,
    /// The argument of the method, which only `adopt` has.
    argument: Option<JsValue>,
    /// `None` for `use(null)` on an `AsyncDisposableStack`, which only awaits.
    method: Option<JsObject>,
}

impl Resource {
    fn dispose(&self, method: &JsObject, context: &mut Context) -> JsResult<JsValue> {
        method.call(&self.this, self.argument.as_slice(), context)
    }
}

/// `[[DisposableState]]` or `[[AsyncDisposableState]]`, and `[[DisposeCapability]]`.
#[derive(Default, Trace, Finalize)]
struct Stack {
    disposed: bool,
    resources: Vec<Resource>,
}

/// Adds the error of a disposal to the errors that came before it.
fn add_error(
    errors: Option<JsError>,
    error: JsError,
    context: &mut Context,
) -> JsResult<JsError> {
    if !error.is_catchable() {
        return Err(error);
    }
    let Some(suppressed) = errors else {
        return Ok(error);
    };
    let error = error.into_opaque(context)?;
    let suppressed = suppressed.into_opaque(context)?;
    let joined = SuppressedError::from_disposal(error, suppressed, context);
    Ok(JsError::from_opaque(joined.into()))
}

/// The data of a stack. The two kinds are two types, so that a method of one refuses the other.
#[derive(Default, Trace, Finalize, JsData)]
struct SyncData(Stack);

#[derive(Default, Trace, Finalize, JsData)]
struct AsyncData(Stack);

/// Runs `f` on the stack that `this` is.
fn with_stack<T, const ASYNC: bool>(
    this: &JsValue,
    f: impl FnOnce(&mut Stack) -> T,
) -> JsResult<T> {
    if let Some(object) = this.as_object() {
        if ASYNC {
            if let Some(mut data) = object.downcast_mut::<AsyncData>() {
                return Ok(f(&mut data.0));
            }
        } else if let Some(mut data) = object.downcast_mut::<SyncData>() {
            return Ok(f(&mut data.0));
        }
    }
    Err(if ASYNC {
        js_error!(TypeError: "`this` is not an AsyncDisposableStack")
    } else {
        js_error!(TypeError: "`this` is not a DisposableStack")
    })
}

/// The stack must still take resources.
fn check_open<const ASYNC: bool>(this: &JsValue) -> JsResult<()> {
    if with_stack::<_, ASYNC>(this, |stack| stack.disposed)? {
        return Err(js_error!(ReferenceError: "the stack has already been disposed"));
    }
    Ok(())
}

fn push<const ASYNC: bool>(this: &JsValue, resource: Resource) -> JsResult<()> {
    with_stack::<_, ASYNC>(this, |stack| stack.resources.push(resource))
}

fn make<const ASYNC: bool>(prototype: JsObject, stack: Stack, context: &mut Context) -> JsObject {
    if ASYNC {
        JsObject::from_proto_and_data_with_shared_shape(
            context.root_shape(),
            prototype,
            AsyncData(stack),
        )
        .upcast()
    } else {
        JsObject::from_proto_and_data_with_shared_shape(
            context.root_shape(),
            prototype,
            SyncData(stack),
        )
        .upcast()
    }
}

/// `get DisposableStack.prototype.disposed`
fn disposed<const ASYNC: bool>(
    this: &JsValue,
    _: &[JsValue],
    _: &mut Context,
) -> JsResult<JsValue> {
    with_stack::<_, ASYNC>(this, |stack| stack.disposed.into())
}

/// `DisposableStack.prototype.use ( value )`
fn use_<const ASYNC: bool>(
    this: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    check_open::<ASYNC>(this)?;
    let value = args.get_or_undefined(0);
    if !value.is_null_or_undefined() {
        let method = dispose_method(value, ASYNC, context)?.as_object();
        push::<ASYNC>(
            this,
            Resource {
                this: value.clone(),
                argument: None,
                method,
            },
        )?;
    } else if ASYNC {
        push::<ASYNC>(
            this,
            Resource {
                this: JsValue::undefined(),
                argument: None,
                method: None,
            },
        )?;
    }
    Ok(value.clone())
}

fn callable(value: &JsValue) -> JsResult<JsObject> {
    value
        .as_callable()
        .ok_or_else(|| js_error!(TypeError: "the disposal must be a function"))
}

/// `DisposableStack.prototype.adopt ( value, onDispose )`
fn adopt<const ASYNC: bool>(
    this: &JsValue,
    args: &[JsValue],
    _: &mut Context,
) -> JsResult<JsValue> {
    check_open::<ASYNC>(this)?;
    let value = args.get_or_undefined(0);
    let method = callable(args.get_or_undefined(1))?;
    push::<ASYNC>(
        this,
        Resource {
            this: JsValue::undefined(),
            argument: Some(value.clone()),
            method: Some(method),
        },
    )?;
    Ok(value.clone())
}

/// `DisposableStack.prototype.defer ( onDispose )`
fn defer<const ASYNC: bool>(
    this: &JsValue,
    args: &[JsValue],
    _: &mut Context,
) -> JsResult<JsValue> {
    check_open::<ASYNC>(this)?;
    let method = callable(args.get_or_undefined(0))?;
    push::<ASYNC>(
        this,
        Resource {
            this: JsValue::undefined(),
            argument: None,
            method: Some(method),
        },
    )?;
    Ok(JsValue::undefined())
}

/// `DisposableStack.prototype.move ( )`
fn move_<const ASYNC: bool>(
    this: &JsValue,
    _: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    check_open::<ASYNC>(this)?;
    let resources = with_stack::<_, ASYNC>(this, |stack| {
        stack.disposed = true;
        std::mem::take(&mut stack.resources)
    })?;
    let constructors = context.intrinsics().constructors();
    let prototype = if ASYNC {
        constructors.async_disposable_stack().prototype()
    } else {
        constructors.disposable_stack().prototype()
    };
    let stack = Stack {
        disposed: false,
        resources,
    };
    Ok(make::<ASYNC>(prototype, stack, context).into())
}

/// `DisposableStack.prototype.dispose ( )`
fn dispose(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    // A stack that was disposed of has no resources left.
    let resources = with_stack::<_, false>(this, |stack| {
        stack.disposed = true;
        std::mem::take(&mut stack.resources)
    })?;
    let mut errors = None;
    for resource in resources.iter().rev() {
        if let Some(method) = &resource.method
            && let Err(error) = resource.dispose(method, context)
        {
            errors = Some(add_error(errors, error, context)?);
        }
    }
    errors.map_or_else(|| Ok(JsValue::undefined()), Err)
}

/// Where `disposeAsync` is.
#[derive(Trace, Finalize)]
struct Disposal {
    /// The resources that are left, the next one last.
    resources: Vec<Resource>,
    errors: Option<JsError>,
    /// A `use(null)` was passed, and nothing has been awaited since the start.
    needs_await: bool,
    has_awaited: bool,
}

/// Disposes of resources up to the next `await`, or to the end, where the promise is settled.
fn dispose_step(
    completion: CompletionRecord,
    (resolvers, disposal): &(ResolvingFunctions, GcRefCell<Disposal>),
    context: &mut Context,
) -> CoroutineState {
    let result = (|| {
        if let CompletionRecord::Throw(error) = completion {
            let errors = disposal.borrow_mut().errors.take();
            let errors = add_error(errors, error, context)?;
            disposal.borrow_mut().errors = Some(errors);
        }

        loop {
            let Some(resource) = disposal.borrow_mut().resources.pop() else {
                break;
            };
            let Some(method) = &resource.method else {
                disposal.borrow_mut().needs_await = true;
                continue;
            };
            match resource.dispose(method, context) {
                Ok(value) => {
                    disposal.borrow_mut().has_awaited = true;
                    return Ok(ControlFlow::Continue(value));
                }
                Err(error) => {
                    let errors = disposal.borrow_mut().errors.take();
                    let errors = add_error(errors, error, context)?;
                    disposal.borrow_mut().errors = Some(errors);
                }
            }
        }

        let owed = {
            let mut disposal = disposal.borrow_mut();
            let owed = disposal.needs_await && !disposal.has_awaited;
            disposal.has_awaited = true;
            owed
        };
        if owed {
            return Ok(ControlFlow::Continue(JsValue::undefined()));
        }

        let errors = disposal.borrow_mut().errors.take();
        let (function, value) = match errors {
            Some(error) => (&resolvers.reject, error.into_opaque(context)?),
            None => (&resolvers.resolve, JsValue::undefined()),
        };
        function.call(&JsValue::undefined(), &[value], context)?;
        Ok(ControlFlow::Break(Ok(())))
    })();

    result.unwrap_or_else(|error| ControlFlow::Break(Err(error)))
}

/// Runs a coroutine up to its first `await`, which it then waits for.
pub(crate) fn start_coroutine<T: Trace + 'static>(
    step: fn(CompletionRecord, &T, &mut Context) -> CoroutineState,
    captures: T,
    context: &mut Context,
) -> JsResult<()> {
    let mut completion = CompletionRecord::Normal(JsValue::undefined());
    loop {
        match step(completion, &captures, context) {
            ControlFlow::Continue(value) => match JsPromise::resolve(value, context) {
                Ok(promise) => {
                    promise.await_native(
                        NativeCoroutine::from_copy_closure_with_captures(step, captures),
                        context,
                    );
                    return Ok(());
                }
                Err(error) => completion = CompletionRecord::Throw(error),
            },
            ControlFlow::Break(result) => return result,
        }
    }
}

/// `AsyncDisposableStack.prototype.disposeAsync ( )`
fn dispose_async(this: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let (promise, resolvers) = JsPromise::new_pending(context);
    match with_stack::<_, true>(this, |stack| {
        stack.disposed = true;
        std::mem::take(&mut stack.resources)
    }) {
        Ok(resources) => {
            let disposal = Disposal {
                resources,
                errors: None,
                needs_await: false,
                has_awaited: false,
            };
            start_coroutine(
                dispose_step,
                (resolvers, GcRefCell::new(disposal)),
                context,
            )?;
        }
        Err(error) => {
            let error = error.into_opaque(context)?;
            resolvers
                .reject
                .call(&JsValue::undefined(), &[error], context)?;
        }
    }
    Ok(promise.into())
}

/// The `DisposableStack` or, with `ASYNC`, the `AsyncDisposableStack` constructor.
fn construct<const ASYNC: bool>(
    new_target: &JsValue,
    context: &mut Context,
) -> JsResult<JsValue> {
    if new_target.is_undefined() {
        return Err(js_error!(TypeError: "a disposable stack needs `new`"));
    }
    let default = if ASYNC {
        StandardConstructors::async_disposable_stack
    } else {
        StandardConstructors::disposable_stack
    };
    let prototype = get_prototype_from_constructor(new_target, default, context)?;
    Ok(make::<ASYNC>(prototype, Stack::default(), context).into())
}

/// The `DisposableStack` built-in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DisposableStack;

/// The `AsyncDisposableStack` built-in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AsyncDisposableStack;

/// Builds the constructor and the prototype. `dispose` is also the method of the symbol.
fn init_stack<T: BuiltInConstructor, const ASYNC: bool>(
    realm: &Realm,
    dispose: JsFunction,
    name: JsString,
    symbol: JsSymbol,
) {
    let get_disposed = BuiltInBuilder::callable(realm, disposed::<ASYNC>)
        .name(js_string!("get disposed"))
        .build();
    let method = Attribute::WRITABLE | Attribute::NON_ENUMERABLE | Attribute::CONFIGURABLE;

    BuiltInBuilder::from_standard_constructor::<T>(realm)
        .property(name, dispose.clone(), method)
        .property(symbol, dispose, method)
        .property(JsSymbol::to_string_tag(), T::NAME, Attribute::CONFIGURABLE)
        .method(use_::<ASYNC>, js_string!("use"), 1)
        .method(adopt::<ASYNC>, js_string!("adopt"), 2)
        .method(defer::<ASYNC>, js_string!("defer"), 1)
        .method(move_::<ASYNC>, js_string!("move"), 0)
        .accessor(
            js_string!("disposed"),
            Some(get_disposed),
            None,
            Attribute::CONFIGURABLE,
        )
        .build();
}

impl IntrinsicObject for DisposableStack {
    fn init(realm: &Realm) {
        let function = BuiltInBuilder::callable(realm, dispose)
            .name(js_string!("dispose"))
            .build();
        init_stack::<Self, false>(realm, function, js_string!("dispose"), JsSymbol::dispose());
    }

    fn get(intrinsics: &Intrinsics) -> JsObject {
        Self::STANDARD_CONSTRUCTOR(intrinsics.constructors()).constructor()
    }
}

impl IntrinsicObject for AsyncDisposableStack {
    fn init(realm: &Realm) {
        let function = BuiltInBuilder::callable(realm, dispose_async)
            .name(js_string!("disposeAsync"))
            .build();
        init_stack::<Self, true>(
            realm,
            function,
            js_string!("disposeAsync"),
            JsSymbol::async_dispose(),
        );
    }

    fn get(intrinsics: &Intrinsics) -> JsObject {
        Self::STANDARD_CONSTRUCTOR(intrinsics.constructors()).constructor()
    }
}

impl BuiltInObject for DisposableStack {
    const NAME: JsString = StaticJsStrings::DISPOSABLE_STACK;
}

impl BuiltInObject for AsyncDisposableStack {
    const NAME: JsString = StaticJsStrings::ASYNC_DISPOSABLE_STACK;
}

impl BuiltInConstructor for DisposableStack {
    const CONSTRUCTOR_ARGUMENTS: usize = 0;
    const PROTOTYPE_STORAGE_SLOTS: usize = 9;
    const CONSTRUCTOR_STORAGE_SLOTS: usize = 0;

    const STANDARD_CONSTRUCTOR: fn(&StandardConstructors) -> &StandardConstructor =
        StandardConstructors::disposable_stack;

    fn constructor(
        new_target: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        construct::<false>(new_target, context)
    }
}

impl BuiltInConstructor for AsyncDisposableStack {
    const CONSTRUCTOR_ARGUMENTS: usize = 0;
    const PROTOTYPE_STORAGE_SLOTS: usize = 9;
    const CONSTRUCTOR_STORAGE_SLOTS: usize = 0;

    const STANDARD_CONSTRUCTOR: fn(&StandardConstructors) -> &StandardConstructor =
        StandardConstructors::async_disposable_stack;

    fn constructor(
        new_target: &JsValue,
        _: &[JsValue],
        context: &mut Context,
    ) -> JsResult<JsValue> {
        construct::<true>(new_target, context)
    }
}
