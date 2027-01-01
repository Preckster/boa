//! TRIAL (#561, not for merging): two functions of a hash, `hash` and `update` in the form of a common open library,
//! run as WebAssembly in place of their bytecode: interpreted (Pulley) or as machine code made in this process.
//!
//! `HOT_TRIAL=pulley|native:typed|checked:block|both|out:HASH:UPDATE[:speed]` switches it on. `HASH` and `UPDATE` are
//! what `HOT_PRINT=1` prints for the texts of the two functions. `block` replaces the first function only, `both`
//! copies the text into the memory of the module too, `out` asks the engine for each character.
//! Without the variable every function runs as before. Everything that a compiler would have to prove is taken for
//! granted here: the names are data properties, the array is dense, nobody has changed `hash`.
#![allow(missing_docs, missing_debug_implementations, unreachable_pub)]

use std::{cell::RefCell, sync::OnceLock, time::Instant};

use boa_string::JsString;
use wasmtime::{Caller, Config, Engine, Linker, Memory, Module, OptLevel, Store, TypedFunc};

use crate::{
    Context, JsObject, JsResult, JsValue, js_string,
    object::IndexedProperties,
    vm::CodeBlock,
};

const K_AT: usize = 512;
const K_DOUBLES: usize = 1024;
const H: usize = 1536;
const S: usize = 1600;
const H_BOXED: usize = 1664;
const S_BOXED: usize = 1728;
const C: usize = 1920;
const TEXT: usize = 65536;
const TAG: u32 = 0x7FF9_0000;

#[derive(Clone, Copy, PartialEq)]
enum Which {
    Block,
    Both,
    Out,
}

struct Settings {
    pulley: bool,
    checked: bool,
    which: Which,
    hash: u64,
    update: u64,
    speed: bool,
}

fn settings() -> Option<&'static Settings> {
    static SETTINGS: OnceLock<Option<Settings>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let text = std::env::var("HOT_TRIAL").ok()?;
            let words: Vec<&str> = text.split(':').collect();
            let number = |word: &str| u64::from_str_radix(word, 16).expect("a hash in hexadecimal digits");
            Some(Settings {
                pulley: words[0] == "pulley",
                checked: words[1] == "checked",
                which: match words[2] {
                    "block" => Which::Block,
                    "both" => Which::Both,
                    _ => Which::Out,
                },
                hash: number(words[3]),
                update: number(words[4]),
                speed: words.get(5) == Some(&"speed"),
            })
        })
        .as_ref()
}

struct Hot {
    store: Store<Option<JsString>>,
    memory: Memory,
    block: TypedFunc<(), ()>,
    update: TypedFunc<i32, ()>,
    nothing: TypedFunc<(), ()>,
    out: TypedFunc<i32, ()>,
    /// The constants as the script has them: doubles from 2^31 on.
    k: Vec<f64>,
}

thread_local! {
    static HOT: RefCell<Option<Hot>> = const { RefCell::new(None) };
}

fn constants() -> Vec<f64> {
    let mut all = Vec::new();
    let mut n = 2_u32;
    while all.len() < 64 {
        if (2..n).take_while(|f| f * f <= n).all(|f| n % f != 0) {
            // The first 32 bits of what follows the point of the cube root.
            let (mut low, mut high) = (0_u128, 1_u128 << 40);
            while high - low > 1 {
                let middle = (low + high) / 2;
                if middle * middle * middle <= u128::from(n) << 96 {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            all.push(f64::from(low as u32));
        }
        n += 1;
    }
    all
}

/// The settings of the browser's `preck-wasm-compiler`, but for the target and the level.
fn config(settings: &Settings) -> Config {
    let mut config = Config::new();
    if settings.pulley {
        config.target("pulley64").expect("Pulley is built in");
    }
    config.signals_based_traps(false);
    config.epoch_interruption(true);
    config.memory_reservation(1 << 32);
    config.memory_may_move(false);
    config.memory_guard_size(0);
    config.max_wasm_stack(512 * 1024);
    config.cranelift_opt_level(if settings.speed { OptLevel::Speed } else { OptLevel::None });
    config
}

fn make(settings: &Settings) -> Hot {
    let began = Instant::now();
    let engine = Engine::new(&config(settings)).expect("an engine");
    let wasm: &[u8] = if settings.checked {
        include_bytes!("checked.wasm")
    } else {
        include_bytes!("typed.wasm")
    };
    let ready = Instant::now();
    let module = Module::new(&engine, wasm).expect("a module");
    let compiled = Instant::now();
    let mut store = Store::new(&engine, None);
    store.set_epoch_deadline(1 << 40);
    let mut linker = Linker::<Option<JsString>>::new(&engine);
    linker
        .func_wrap("e", "char", |caller: Caller<'_, Option<JsString>>, index: i32| -> i32 {
            caller.data().as_ref().and_then(|text| text.code_unit_at(index as usize)).map_or(0, i32::from)
        })
        .expect("char");
    linker.func_wrap("e", "one", |index: i32| -> i32 { index }).expect("one");
    let instance = linker.instantiate(&mut store, &module).expect("an instance");
    let memory = instance.get_memory(&mut store, "memory").expect("its memory");
    let hot = Hot {
        block: instance.get_typed_func(&mut store, "block").expect("block"),
        update: instance
            .get_typed_func(&mut store, if settings.which == Which::Out { "update_out" } else { "update" })
            .expect("update"),
        nothing: instance.get_typed_func(&mut store, "nothing").expect("nothing"),
        out: instance.get_typed_func(&mut store, "out").expect("out"),
        memory,
        k: constants(),
        store,
    };
    if std::env::var_os("HOT_PRINT").is_some() {
        eprintln!(
            "HOT engine {:?}, compile {:?}, instance {:?}, {} bytes of machine code or bytecode",
            ready - began,
            compiled - ready,
            compiled.elapsed(),
            module.text().len()
        );
    }
    hot
}

fn put(memory: &mut [u8], at: usize, value: i32) {
    memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn get(memory: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(memory[at..at + 4].try_into().expect("four bytes"))
}

/// As the engine's own values are: the tag of a whole number in the upper half, or a double.
fn put_boxed(memory: &mut [u8], at: usize, value: f64) {
    let bits = if f64::from(value as i32) == value {
        u64::from(TAG) << 32 | u64::from(value as i32 as u32)
    } else {
        value.to_bits()
    };
    memory[at..at + 8].copy_from_slice(&bits.to_le_bytes());
}

fn get_boxed(memory: &[u8], at: usize) -> f64 {
    let bits = u64::from_le_bytes(memory[at..at + 8].try_into().expect("eight bytes"));
    if (bits >> 32) as u32 == TAG { f64::from(bits as i32) } else { f64::from_bits(bits) }
}

fn low_bits(value: f64) -> i32 {
    value as i64 as i32
}

fn kind_of(code: &CodeBlock) -> u8 {
    let print = std::env::var_os("HOT_PRINT").is_some();
    let settings = settings();
    if settings.is_none() && !print {
        return 1;
    }
    let Some(text) = code.source_info.text_spanned().to_code_points() else {
        return 1;
    };
    let mut hash = 0xCBF2_9CE4_8422_2325_u64;
    for unit in text.iter() {
        hash = (hash ^ u64::from(unit)).wrapping_mul(0x0100_0000_01B3);
    }
    if print && text.len() > 900 {
        eprintln!("HOT text {hash:016x} length {} name {}", text.len(), code.name().to_std_string_escaped());
    }
    match settings {
        Some(settings) if hash == settings.hash => 2,
        Some(settings) if hash == settings.update && settings.which != Which::Block => 3,
        _ => 1,
    }
}

/// Runs the call on top of the stack in place of the script's function, if it is one of the two. `false`: not done.
#[inline]
pub(crate) fn instead(code: &CodeBlock, argument_count: usize, context: &mut Context) -> JsResult<bool> {
    match code.hot.get() {
        1 => Ok(false),
        0 => {
            code.hot.set(kind_of(code));
            if code.hot.get() == 1 { Ok(false) } else { run(code.hot.get(), argument_count, context) }
        }
        kind => run(kind, argument_count, context),
    }
}

#[cold]
#[inline(never)]
fn run(kind: u8, argument_count: usize, context: &mut Context) -> JsResult<bool> {
    let settings = settings().expect("only then is a function of these kinds");
    let (this, arguments) = context.vm.stack.this_and_arguments(argument_count);
    let Some(this) = this.as_object() else {
        return Ok(false);
    };
    let text = arguments.first().and_then(JsValue::as_string);
    if kind == 3 && (text.is_none() || this.get(js_string!("finalized"), context)?.to_boolean()) {
        return Ok(false);
    }
    let Some(blocks) = this.get(js_string!("blocks"), context)?.as_object() else {
        return Ok(false);
    };
    let names = [
        js_string!("h0"),
        js_string!("h1"),
        js_string!("h2"),
        js_string!("h3"),
        js_string!("h4"),
        js_string!("h5"),
        js_string!("h6"),
        js_string!("h7"),
    ];
    let mut hash = [0.0; 8];
    for (name, value) in names.iter().zip(&mut hash) {
        *value = this.get(name.clone(), context)?.to_number(context)?;
    }
    let state_names =
        [js_string!("block"), js_string!("start"), js_string!("bytes"), js_string!("hashed"), js_string!("lastByteIndex")];
    let mut state = [0.0; 5];
    if kind == 3 {
        for (name, value) in state_names[..4].iter().zip(&mut state) {
            *value = this.get(name.clone(), context)?.to_number(context)?;
        }
    }
    let mut hot = HOT.take().unwrap_or_else(|| make(settings));
    let length = text.as_ref().map_or(0, |text| text.len());
    let need = (TEXT + 2 * length).div_ceil(65536) as u64;
    let have = hot.memory.size(&hot.store);
    if need > have {
        hot.memory.grow(&mut hot.store, need - have).expect("room for the text");
    }
    let memory = hot.memory.data_mut(&mut hot.store);
    let held = {
        let object = blocks.borrow();
        match &object.properties().indexed_properties {
            IndexedProperties::DenseI32(values) => {
                for (i, value) in values.iter().take(64).enumerate() {
                    put(memory, 4 * i, *value);
                }
                Some(values.len())
            }
            IndexedProperties::DenseElement(values) if values.iter().all(|value| value.as_i32().is_some()) => {
                for (i, value) in values.iter().take(64).enumerate() {
                    put(memory, 4 * i, value.as_i32().unwrap_or(0));
                }
                Some(values.len())
            }
            _ => None,
        }
    };
    let Some(held) = held else {
        HOT.set(Some(hot));
        return Ok(false);
    };
    for (i, k) in hot.k.iter().enumerate() {
        if settings.checked {
            memory[K_DOUBLES + 8 * i..K_DOUBLES + 8 * i + 8].copy_from_slice(&k.to_le_bytes());
        } else {
            put(memory, K_AT + 4 * i, low_bits(*k));
        }
    }
    for (i, shift) in [24, 16, 8, 0].into_iter().enumerate() {
        put(memory, C + 4 * i, shift);
    }
    for (i, value) in hash.iter().enumerate() {
        if settings.checked {
            put_boxed(memory, H_BOXED + 8 * i, *value);
        } else {
            put(memory, H + 4 * i, low_bits(*value));
        }
    }
    for (i, value) in state.iter().enumerate() {
        if settings.checked {
            put_boxed(memory, S_BOXED + 8 * i, *value);
        } else {
            put(memory, S + 4 * i, low_bits(*value));
        }
    }
    let mut ran = true;
    if kind == 2 {
        hot.block.call(&mut hot.store, ()).expect("the block runs");
    } else {
        let text = text.expect("looked at above");
        if settings.which == Which::Out {
            *hot.store.data_mut() = Some(text);
        } else {
            for (to, unit) in memory[TEXT..].chunks_exact_mut(2).zip(text.iter()) {
                to.copy_from_slice(&unit.to_le_bytes());
            }
        }
        hot.update.call(&mut hot.store, length as i32).expect("the text is hashed");
        *hot.store.data_mut() = None;
    }
    let memory = hot.memory.data(&hot.store);
    for (i, value) in state.iter_mut().enumerate() {
        *value = if settings.checked { get_boxed(memory, S_BOXED + 8 * i) } else { f64::from(get(memory, S + 4 * i)) };
    }
    if kind == 3 {
        ran = state[2] >= 64.0;
    }
    for (i, value) in hash.iter_mut().enumerate() {
        *value = if settings.checked { get_boxed(memory, H_BOXED + 8 * i) } else { f64::from(get(memory, H + 4 * i)) };
    }
    let count = if ran { 64 } else { 17 };
    {
        let mut object = blocks.borrow_mut();
        match &mut object.properties_mut().indexed_properties {
            IndexedProperties::DenseI32(values) => {
                for (i, value) in values.iter_mut().take(count).enumerate() {
                    *value = get(memory, 4 * i);
                }
            }
            IndexedProperties::DenseElement(values) => {
                for (i, value) in values.iter_mut().take(count).enumerate() {
                    *value = JsValue::new(get(memory, 4 * i));
                }
            }
            _ => unreachable!("looked at above"),
        }
    }
    // Only the first block makes the array longer.
    for i in held..count {
        let value = get(hot.memory.data(&hot.store), 4 * i);
        blocks.set(i as u32, value, true, context)?;
    }
    HOT.set(Some(hot));
    if kind == 2 || ran {
        for (name, value) in names.into_iter().zip(hash) {
            this.set(name, JsValue::new(value as i32), true, context)?;
        }
        this.set(js_string!("first"), false, true, context)?;
    }
    if kind == 3 {
        let hashed = state[3] != 0.0;
        for (name, value) in state_names.into_iter().zip(state) {
            if name == js_string!("hashed") {
                this.set(name, hashed, true, context)?;
            } else {
                this.set(name, JsValue::new(value as i32), true, context)?;
            }
        }
    }
    context.vm.stack.drop_call(argument_count);
    context.vm.stack.push(if kind == 3 { JsValue::from(this) } else { JsValue::undefined() });
    Ok(true)
}

/// Goes into the module and comes back at once.
pub fn enter() {
    let mut hot = HOT.take().unwrap_or_else(|| make(settings().expect("HOT_TRIAL")));
    hot.nothing.call(&mut hot.store, ()).expect("nothing");
    HOT.set(Some(hot));
}

/// Goes into the module, which asks the engine `count` times for a character.
pub fn out(count: i32) {
    let mut hot = HOT.take().unwrap_or_else(|| make(settings().expect("HOT_TRIAL")));
    *hot.store.data_mut() = Some(js_string!("abcdefgh").repeat(count as usize / 8 + 1).expect("not too long"));
    hot.out.call(&mut hot.store, count).expect("out");
    HOT.set(Some(hot));
}

pub use for_arena::{MODULE, arena_config, constants_of_the_hash};

mod for_arena {
    //! What the example `arena` needs.
    pub const MODULE: &[u8] = include_bytes!("typed.wasm");

    pub fn arena_config() -> wasmtime::Config {
        super::config(&super::Settings {
            pulley: false,
            checked: false,
            which: super::Which::Block,
            hash: 0,
            update: 0,
            speed: false,
        })
    }

    pub fn constants_of_the_hash() -> Vec<f64> {
        super::constants()
    }
}
