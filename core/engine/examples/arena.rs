//! TRIAL (#561): machine code from another process, in a process that may not make any. Linux, x86-64.
//!
//! The first process makes a piece of shared memory. The page's process maps it to read and execute, and is then
//! forbidden new machine code: `PR_SET_MDWE`, and a filter that refuses `mmap` with `PROT_EXEC`, as the browser's
//! lockdown has both. The compiler maps the memory to write, seals it against any other writer, compiles the module
//! with Cranelift and puts it there. The page's process loads it where it lies and hashes one block.
#![allow(missing_docs, unsafe_code)]

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn main() {}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn main() {
    linux::main();
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux {
    use std::{
        io::{Read, Write},
        os::{fd::FromRawFd, unix::net::UnixStream},
        ptr::{self, NonNull},
        sync::Arc,
        time::Instant,
    };

    use boa_engine::hot_trial::{MODULE, arena_config, constants_of_the_hash};
    use wasmtime::{CustomCodeMemory, Engine, Linker, Module, Store};

    const ARENA: usize = 16 << 20;
    const ROUNDS: u32 = 2_000;

    /// The arena can be executed already, and nothing may change that.
    struct AlreadyExecutable;

    impl CustomCodeMemory for AlreadyExecutable {
        fn required_alignment(&self) -> usize {
            4096
        }
        fn publish_executable(&self, _: *const u8, _: usize) -> wasmtime::Result<()> {
            Ok(())
        }
        fn unpublish_executable(&self, _: *const u8, _: usize) -> wasmtime::Result<()> {
            Ok(())
        }
    }

    fn said(what: &str, good: bool) {
        println!("{} {what}", if good { "PASS" } else { "FAIL" });
        assert!(good, "{what}");
    }

    fn error() -> i32 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }

    unsafe fn map(protection: i32, flags: i32, file: i32) -> *mut libc::c_void {
        unsafe { libc::mmap(ptr::null_mut(), ARENA, protection, flags, file, 0) }
    }

    /// The ban of the browser's lockdown: nothing gains the right to be executed, and no `mmap` asks for it.
    fn ban() {
        unsafe {
            said("the kernel takes the ban", libc::prctl(65, 1_u64, 0_u64, 0_u64, 0_u64) == 0);
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1_u64, 0_u64, 0_u64, 0_u64);
            let step = |code: u32, yes: u8, no: u8, k: u32| libc::sock_filter { code: code as u16, jt: yes, jf: no, k };
            let mut steps = [
                // The number of the call; `mmap` is 9. Then the lower half of its third argument.
                step(0x20, 0, 0, 0),
                step(0x15, 0, 3, 9),
                step(0x20, 0, 0, 32),
                step(0x45, 0, 1, libc::PROT_EXEC as u32),
                step(0x06, 0, 0, 0x0005_0000 | libc::EPERM as u32),
                step(0x06, 0, 0, 0x7FFF_0000),
            ];
            let program = libc::sock_fprog { len: steps.len() as u16, filter: steps.as_mut_ptr() };
            said("the filter is on", libc::prctl(libc::PR_SET_SECCOMP, 2_u64, &raw const program, 0_u64, 0_u64) == 0);
        }
    }

    fn page(file: i32, mut compiler: UnixStream) {
        let arena = unsafe {
            let path = format!("/proc/self/fd/{file}\0");
            let read_only = libc::open(path.as_ptr().cast(), libc::O_RDONLY | libc::O_CLOEXEC);
            libc::close(file);
            let arena = map(libc::PROT_READ | libc::PROT_EXEC, libc::MAP_SHARED, read_only);
            libc::close(read_only);
            arena
        };
        said("the arena is mapped to read and execute", arena != libc::MAP_FAILED);
        ban();
        unsafe {
            said(
                "the page cannot make the arena writable",
                libc::mprotect(arena, 4096, libc::PROT_READ | libc::PROT_WRITE) != 0,
            );
            println!("     error {}", error());
            let own = map(libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1);
            said(
                "the page cannot make memory of its own executable",
                libc::mprotect(own, 4096, libc::PROT_READ | libc::PROT_EXEC) != 0,
            );
            let all = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
            said(
                "the page cannot map new executable memory",
                map(all, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1) == libc::MAP_FAILED,
            );
        }
        compiler.write_all(&[1]).expect("asks");
        let mut place = [0; 16];
        let asked = Instant::now();
        compiler.read_exact(&mut place).expect("an answer");
        let waited = asked.elapsed();
        let at = u64::from_le_bytes(place[..8].try_into().expect("8")) as usize;
        let length = u64::from_le_bytes(place[8..].try_into().expect("8")) as usize;

        let began = Instant::now();
        let mut config = arena_config();
        config.with_custom_code_memory(Some(Arc::new(AlreadyExecutable)));
        let engine = Engine::new(&config).expect("an engine");
        let code = NonNull::slice_from_raw_parts(NonNull::new(arena.cast::<u8>()).expect("mapped"), ARENA);
        let code = unsafe { NonNull::slice_from_raw_parts(code.cast::<u8>().add(at), length) };
        let module = unsafe { Module::deserialize_raw(&engine, code) }.expect("the module loads where it lies");
        let text = module.text().as_ptr() as usize;
        said(
            "the code is in the arena and was not copied",
            (arena as usize..arena as usize + ARENA).contains(&text),
        );
        let mut store = Store::new(&engine, ());
        store.set_epoch_deadline(1 << 40);
        let mut linker = Linker::<()>::new(&engine);
        linker.func_wrap("e", "char", |index: i32| index).expect("char");
        linker.func_wrap("e", "one", |index: i32| index).expect("one");
        let instance = linker.instantiate(&mut store, &module).expect("an instance");
        let memory = instance.get_memory(&mut store, "memory").expect("memory");
        let block = instance.get_typed_func::<(), ()>(&mut store, "block").expect("block");
        println!("     waited {waited:?} for the compiler, loaded in {:?}", began.elapsed());

        let data = memory.data_mut(&mut store);
        let put = |data: &mut [u8], at: usize, value: u32| data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        for (i, k) in constants_of_the_hash().iter().enumerate() {
            put(data, 512 + 4 * i, *k as u32);
        }
        let start = [
            0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a, 0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19_u32,
        ];
        for (i, h) in start.into_iter().enumerate() {
            put(data, 1536 + 4 * i, h);
        }
        // "abc" and the bit behind it, and its length in bits.
        put(data, 0, 0x6162_6380);
        put(data, 60, 24);
        block.call(&mut store, ()).expect("runs");
        let data = memory.data(&store);
        let first = u32::from_le_bytes(data[1536..1540].try_into().expect("4"));
        let last = u32::from_le_bytes(data[1564..1568].try_into().expect("4"));
        said("the hash of `abc` is right", first == 0xba78_16bf && last == 0xf200_15ad);
        let began = Instant::now();
        for _ in 0..ROUNDS {
            block.call(&mut store, ()).expect("runs");
        }
        println!("     {:?} for a block, with the way in and out", began.elapsed() / ROUNDS);

        // The ordinary way makes memory executable, and is refused.
        let engine = Engine::new(&arena_config()).expect("an engine");
        said("compiling in the page's own process is refused", Module::new(&engine, MODULE).is_err());
    }

    fn compiler(file: i32, mut page: UnixStream) {
        let arena = unsafe { map(libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, file) };
        said("the compiler maps the arena to write", arena != libc::MAP_FAILED);
        unsafe {
            let seals = libc::F_SEAL_FUTURE_WRITE | libc::F_SEAL_SEAL;
            said("no other way to write it is left", libc::fcntl(file, libc::F_ADD_SEALS, seals) == 0);
            said("a second mapping to write is refused", map(libc::PROT_WRITE, libc::MAP_SHARED, file) == libc::MAP_FAILED);
            libc::close(file);
        }
        let engine = Engine::new(&arena_config()).expect("an engine");
        let mut asked = [0];
        page.read_exact(&mut asked).expect("the page asks");
        for round in 0..3 {
            let began = Instant::now();
            let made = engine.precompile_module(MODULE).expect("compiles");
            println!("     compiled in {:?}, {} bytes with everything", began.elapsed(), made.len());
            if round == 2 {
                let at = 4096_usize;
                unsafe { ptr::copy_nonoverlapping(made.as_ptr(), arena.cast::<u8>().add(at), made.len()) };
                page.write_all(&(at as u64).to_le_bytes()).expect("answers");
                page.write_all(&(made.len() as u64).to_le_bytes()).expect("answers");
            }
        }
    }

    pub(crate) fn main() {
        unsafe {
            let file = libc::memfd_create(c"arena".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING);
            assert!(file >= 0 && libc::ftruncate(file, ARENA as i64) == 0);
            assert_eq!(libc::fcntl(file, libc::F_ADD_SEALS, libc::F_SEAL_GROW | libc::F_SEAL_SHRINK), 0);
            let (ours, theirs) = UnixStream::pair().expect("a channel");
            let child = libc::fork();
            if child == 0 {
                drop(ours);
                page(file, theirs);
                std::process::exit(0);
            }
            drop(theirs);
            compiler(file, ours);
            let mut status = 0;
            libc::waitpid(child, &raw mut status, 0);
            said("the page's process ended well", status == 0);
            drop(std::fs::File::from_raw_fd(libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY)));
        }
    }
}
