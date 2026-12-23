//! The jobs of `FinalizationRegistry` as a host with an event loop of its own uses them.

#![allow(unused_crate_dependencies)]

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use boa_engine::context::ContextBuilder;
use boa_engine::job::{FinalizationRegistryCleanupJob, Job, JobExecutor};
use boa_engine::vm::ActiveRunnable;
use boa_engine::{Context, JsResult, JsValue, NativeFunction, Script, Source, js_string};

/// Keeps the cleanup jobs, and runs nothing.
#[derive(Default)]
struct Host(RefCell<Vec<FinalizationRegistryCleanupJob>>);

impl JobExecutor for Host {
    // No wildcard arm: a kind of job that is added must not compile here.
    fn enqueue_job(self: Rc<Self>, job: Job, _: &mut Context) {
        match job {
            Job::FinalizationRegistryCleanupJob(job) => self.0.borrow_mut().push(job),
            Job::PromiseJob(_)
            | Job::AsyncJob(_)
            | Job::TimeoutJob(_)
            | Job::IntervalJob(_)
            | Job::GenericJob(_) => panic!("the test makes no such job"),
        }
    }

    fn run_jobs(self: Rc<Self>, _: &mut Context) -> JsResult<()> {
        Ok(())
    }
}

impl Host {
    fn take(&self) -> FinalizationRegistryCleanupJob {
        let mut jobs = self.0.borrow_mut();
        assert_eq!(jobs.len(), 1, "a registry has one job at any time");
        jobs.remove(0)
    }
}

fn context() -> (Rc<Host>, Context) {
    let host = Rc::new(Host::default());
    let context = ContextBuilder::new()
        .job_executor(host.clone())
        .build()
        .expect("a context");
    (host, context)
}

fn eval(context: &mut Context, code: &str) -> String {
    context
        .eval(Source::from_bytes(code))
        .expect("the script runs")
        .display()
        .to_string()
}

/// What only the last script held is let go, and collected.
fn collect(context: &mut Context) {
    context.clear_kept_objects();
    eval(context, "undefined");
    boa_gc::force_collect();
}

#[test]
fn a_job_is_ready_after_a_collection_and_comes_back_after_it_ran() {
    let (host, context) = &mut context();
    eval(
        context,
        "var log = []; var kept = {}; var registry = new FinalizationRegistry(held => log.push(held));
         registry.register(kept, 'kept'); (() => registry.register({}, 'gone'))();",
    );
    let job = host.take();
    assert!(!job.is_ready() && !job.is_dead());
    let global = context.global_object();
    assert!(job.realm().is_some() && job.callback().is_some());

    collect(context);
    assert!(job.is_ready() && !job.is_dead());
    assert_eq!(eval(context, "log.join()"), "\"\"", "nothing ran by itself");
    job.run(context).expect("the callback does not throw");
    assert_eq!(eval(context, "log.join()"), "\"gone\"");
    assert_eq!(context.global_object(), global);

    // The job is back, and has nothing to do until the next object is collected.
    let job = host.take();
    collect(context);
    assert!(!job.is_ready());
    eval(context, "kept = null");
    collect(context);
    assert!(job.is_ready());
    job.run(context).expect("the callback does not throw");
    assert_eq!(eval(context, "log.join()"), "\"gone,kept\"");
}

#[test]
fn what_the_callback_makes_belongs_to_the_script_that_made_the_registry() {
    let (host, context) = &mut context();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&seen);
    // SAFETY: the closure captures only an `Rc` of strings, which the collector need not trace.
    let probe = unsafe {
        NativeFunction::from_closure(move |_, _, context| {
            let path = context
                .stack_trace()
                .next()
                .and_then(|frame| frame.script_or_module())
                .and_then(ActiveRunnable::path)
                .map(Path::to_path_buf);
            log.borrow_mut().push(path);
            Ok(JsValue::undefined())
        })
    };
    context
        .register_global_callable(js_string!("probe"), 0, probe)
        .expect("`probe` is free");
    Script::parse(
        Source::from_bytes(
            "var registry = new FinalizationRegistry(eval);
             (() => registry.register({}, 'probe()'))();",
        )
        .with_path(Path::new("maker.js")),
        None,
        context,
    )
    .expect("the script parses")
    .evaluate(context)
    .expect("the script runs");

    collect(context);
    host.take()
        .run(context)
        .expect("the callback does not throw");
    assert_eq!(*seen.borrow(), [Some("maker.js".into())]);
}

#[test]
fn the_objects_after_a_throw_are_left_for_the_next_run() {
    let (host, context) = &mut context();
    eval(
        context,
        "var calls = 0; var registry = new FinalizationRegistry(() => { calls++; throw new Error('no'); });
         (() => { for (let i = 0; i < 3; i++) registry.register({}, i); })();",
    );
    collect(context);
    for calls in 1..=3 {
        let job = host.take();
        assert!(job.is_ready(), "ready for call {calls}");
        assert!(job.run(context).is_err());
        assert_eq!(eval(context, "calls"), calls.to_string());
    }
    // One run more finds nothing, and does not throw.
    let job = host.take();
    assert!(job.run(context).is_ok());
    assert!(!host.take().is_ready());
    assert_eq!(eval(context, "calls"), "3");
}

#[test]
fn the_job_of_a_collected_registry_is_dead_and_does_nothing() {
    let (host, context) = &mut context();
    eval(
        context,
        "var log = []; (() => {
             const registry = new FinalizationRegistry(held => log.push(held));
             registry.register({}, 'gone');
         })();",
    );
    collect(context);
    let job = host.take();
    assert!(job.is_dead());
    assert!(job.realm().is_none() && job.callback().is_none());
    job.run(context).expect("nothing runs");
    assert_eq!(eval(context, "log.join()"), "\"\"");
    assert!(host.0.borrow().is_empty(), "it does not come back");
}
