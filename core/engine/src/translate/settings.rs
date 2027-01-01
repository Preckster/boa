//! The settings of the browser's compiler for WebAssembly, as they are in `preck/wasm-compiler/src/engine.rs`. A job
//! compares the two texts.

use wasmtime::{Collector, Config, WasmFeatures};

/// Bytes of the heap of references of a store.
const REFERENCE_HEAP: u64 = 16 << 20;

/// What a module may use. `v128` cannot cross into script. `GC_TYPES` is what `externref` needs:
/// it is not the garbage collection proposal (`GC`), which stays off.
pub const FEATURES_ON: WasmFeatures = WasmFeatures::FLOATS
    .union(WasmFeatures::MUTABLE_GLOBAL)
    .union(WasmFeatures::SIGN_EXTENSION)
    .union(WasmFeatures::SATURATING_FLOAT_TO_INT)
    .union(WasmFeatures::MULTI_VALUE)
    .union(WasmFeatures::BULK_MEMORY)
    .union(WasmFeatures::BULK_MEMORY_OPT)
    .union(WasmFeatures::REFERENCE_TYPES)
    .union(WasmFeatures::GC_TYPES)
    .union(WasmFeatures::EXCEPTIONS)
    .union(WasmFeatures::FUNCTION_REFERENCES)
    .union(WasmFeatures::CALL_INDIRECT_OVERLONG)
    .union(WasmFeatures::MULTI_MEMORY)
    .union(WasmFeatures::TAIL_CALL)
    .union(WasmFeatures::EXTENDED_CONST)
    .union(WasmFeatures::SIMD)
    .union(WasmFeatures::RELAXED_SIMD);

/// What a module may not use.
const FEATURES_OFF: WasmFeatures = WasmFeatures::GC
    .union(WasmFeatures::LEGACY_EXCEPTIONS)
    .union(WasmFeatures::THREADS)
    .union(WasmFeatures::SHARED_EVERYTHING_THREADS)
    .union(WasmFeatures::STACK_SWITCHING)
    .union(WasmFeatures::MEMORY64)
    .union(WasmFeatures::CUSTOM_PAGE_SIZES)
    .union(WasmFeatures::MEMORY_CONTROL)
    .union(WasmFeatures::WIDE_ARITHMETIC)
    .union(WasmFeatures::CUSTOM_DESCRIPTORS)
    .union(WasmFeatures::COMPACT_IMPORTS)
    .union(WasmFeatures::COMPONENT_MODEL)
    .union(WasmFeatures::CM_VALUES)
    .union(WasmFeatures::CM_NESTED_NAMES)
    .union(WasmFeatures::CM_ASYNC)
    .union(WasmFeatures::CM_ASYNC_STACKFUL)
    .union(WasmFeatures::CM_MORE_ASYNC_BUILTINS)
    .union(WasmFeatures::CM_THREADING)
    .union(WasmFeatures::CM_ERROR_CONTEXT)
    .union(WasmFeatures::CM_FIXED_LENGTH_LISTS)
    .union(WasmFeatures::CM_GC)
    .union(WasmFeatures::CM_MAP)
    .union(WasmFeatures::CM64)
    .union(WasmFeatures::CM_IMPLEMENTS)
    .union(WasmFeatures::CM_CANON_NAMES);

/// The settings of a page's own module.
pub fn config() -> Config {
    let mut config = Config::new();
    let pulley = if cfg!(target_pointer_width = "64") {
        "pulley64"
    } else {
        "pulley32"
    };
    config.target(pulley).expect("Pulley is built in");
    // Pulley checks its bounds itself. Without this Wasmtime installs signal handlers.
    config.signals_based_traps(false);
    config.epoch_interruption(true);
    // A memory never moves, so a buffer over one never points at memory that went.
    config.memory_reservation(1 << 32);
    config.memory_may_move(false);
    config.memory_guard_size(0);
    config.max_wasm_stack(512 * 1024);
    // The heap of references, one for each store. It never moves, so it cannot grow over
    // its reservation.
    config.collector(Collector::DeferredReferenceCounting);
    config.gc_heap_reservation(REFERENCE_HEAP);
    config.gc_heap_may_move(false);
    config.gc_heap_guard_size(0);
    config.gc_heap_reservation_for_growth(0);
    // With Cranelift's optimisations one body of the largest size, or a module of many
    // functions, takes over a second.
    config.cranelift_opt_level(wasmtime::OptLevel::None);
    // Every feature is named, on or off: Wasmtime turns on by default more than its
    // switches suggest, and the set changes between versions.
    config.wasm_features(FEATURES_ON, true);
    config.wasm_features(FEATURES_OFF, false);
    // Not among `WasmFeatures`. It reads hints for the compiler from a custom section.
    config.wasm_branch_hinting(false);
    config
}
