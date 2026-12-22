//! Embedded QuickJS on its own thread (contexts cannot move threads), holding one player's
//! challenge functions. Loading takes ~0.5 s; answering a challenge under 1 ms.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rquickjs::{Context, Runtime};

use crate::{Error, Result};

/// Deep recursion while loading the preprocessed player.
const THREAD_STACK: usize = 64 << 20;
const JS_STACK: usize = 48 << 20;
const JS_MEMORY_LIMIT: usize = 256 << 20;
/// Interrupt limit for one load or solve.
const JOB_TIMEOUT: Duration = Duration::from_secs(20);
/// Grace time for an interrupted job to report before restarting.
const REPLY_GRACE: Duration = Duration::from_secs(1);

type Reply<T> = Sender<Result<T>>;
type Solutions = (Vec<String>, Vec<String>);

enum Job {
    Load { id: String, code: String, reply: Reply<()> },
    Solve { id: String, n: Vec<String>, sig: Vec<String>, reply: Reply<Solutions> },
}

struct Worker {
    jobs: Option<Sender<Job>>,
}

pub(super) struct Engine {
    worker: Mutex<Worker>,
    job_timeout: Duration,
}

impl Engine {
    pub(super) fn start() -> Self {
        Self::with_timeout(JOB_TIMEOUT)
    }

    fn with_timeout(job_timeout: Duration) -> Self {
        Self { worker: Mutex::new(Worker { jobs: spawn_worker(job_timeout) }), job_timeout }
    }

    pub(super) fn load(&self, id: &str, code: String) -> Result<()> {
        self.ask(|reply| Job::Load { id: id.to_owned(), code, reply })
    }

    pub(super) fn solve(&self, id: &str, n: Vec<String>, sig: Vec<String>) -> Result<Solutions> {
        self.ask(|reply| Job::Solve { id: id.to_owned(), n, sig, reply })
    }

    fn ask<T>(&self, job: impl FnOnce(Reply<T>) -> Job) -> Result<T> {
        let (reply, answer) = mpsc::channel();
        let stopped = || Error::Challenge("engine stopped".into());
        let mut pending = Some(job(reply));
        let mut delivered = false;
        let mut worker = self.worker.lock().unwrap_or_else(|err| err.into_inner());
        for _ in 0..2 {
            let Some(next) = pending.take() else { break };
            match worker.jobs.clone() {
                Some(jobs) => match jobs.send(next) {
                    Ok(()) => {
                        delivered = true;
                        break;
                    }
                    Err(mpsc::SendError(next)) => {
                        pending = Some(next);
                        worker.jobs = spawn_worker(self.job_timeout);
                    }
                },
                None => {
                    pending = Some(next);
                    worker.jobs = spawn_worker(self.job_timeout);
                }
            }
        }
        drop(worker);
        if !delivered {
            return Err(stopped());
        }
        match answer.recv_timeout(self.job_timeout + REPLY_GRACE) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                self.restart();
                Err(Error::Challenge(format!("timed out after {} s", self.job_timeout.as_secs())))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.restart();
                Err(stopped())
            }
        }
    }

    fn restart(&self) {
        let mut worker = self.worker.lock().unwrap_or_else(|err| err.into_inner());
        worker.jobs = spawn_worker(self.job_timeout);
    }
}

fn spawn_worker(job_timeout: Duration) -> Option<Sender<Job>> {
    let (jobs, rx) = mpsc::channel();
    match std::thread::Builder::new()
        .name("js-challenges".into())
        .stack_size(THREAD_STACK)
        .spawn(move || run(rx, job_timeout))
    {
        Ok(_) => Some(jobs),
        Err(err) => {
            eprintln!("ytm: challenge engine: {err}");
            None
        }
    }
}

fn run(jobs: Receiver<Job>, job_timeout: Duration) {
    let runtime = match Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => return eprintln!("ytm: quickjs: {err}"),
    };
    runtime.set_max_stack_size(JS_STACK);
    runtime.set_memory_limit(JS_MEMORY_LIMIT);
    let deadline: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let interrupt_deadline = Arc::clone(&deadline);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        interrupt_deadline
            .lock()
            .map(|deadline| deadline.is_some_and(|deadline| Instant::now() >= deadline))
            .unwrap_or(false)
    })));
    let mut loaded: Option<(String, Context)> = None;
    for job in jobs {
        let job_deadline = Instant::now() + job_timeout;
        *deadline.lock().unwrap_or_else(|err| err.into_inner()) = Some(job_deadline);
        let result = match job {
            Job::Load { id, code, reply } => {
                let result = load(&runtime, code).map(|context| loaded = Some((id, context)));
                reply.send(result).ok();
                return_or_continue(Instant::now() >= job_deadline, deadline.as_ref())
            }
            Job::Solve { id, n, sig, reply } => {
                let result = match &loaded {
                    Some((loaded_id, context)) if *loaded_id == id => solve(context, n, sig),
                    _ => Err(Error::Challenge(format!("player {id} not loaded"))),
                };
                let failed = result.is_err();
                reply.send(result).ok();
                return_or_continue(failed && Instant::now() >= job_deadline, deadline.as_ref())
            }
        };
        if result {
            return;
        }
    }
}

fn return_or_continue(timed_out: bool, deadline: &Mutex<Option<Instant>>) -> bool {
    *deadline.lock().unwrap_or_else(|err| err.into_inner()) = None;
    timed_out
}

/// Fresh context per player.
fn load(runtime: &Runtime, code: String) -> Result<Context> {
    let context = Context::full(runtime).map_err(js_error)?;
    context.with(|ctx| {
        ctx.globals().set("PREPROCESSED", code).map_err(js_error)?;
        ctx.eval::<(), _>(
            r#"var SOLVERS = { n: null, sig: null }; Function("_result", PREPROCESSED)(SOLVERS); PREPROCESSED = null;"#,
        )
        .map_err(|err| caught(&ctx, err))?;
        let complete: bool =
            ctx.eval("typeof SOLVERS.n === 'function' && typeof SOLVERS.sig === 'function'").map_err(js_error)?;
        if complete { Ok(()) } else { Err(Error::Challenge("player has no challenge functions".into())) }
    })?;
    Ok(context)
}

fn solve(context: &Context, n: Vec<String>, sig: Vec<String>) -> Result<Solutions> {
    context.with(|ctx| {
        let call = |function: &str, challenge: String| -> Result<String> {
            ctx.globals().set("CHALLENGE", challenge).map_err(js_error)?;
            ctx.eval(format!("SOLVERS.{function}(CHALLENGE)")).map_err(|err| caught(&ctx, err))
        };
        let n = n.into_iter().map(|c| call("n", c)).collect::<Result<_>>()?;
        let sig = sig.into_iter().map(|c| call("sig", c)).collect::<Result<_>>()?;
        Ok((n, sig))
    })
}

fn js_error(err: rquickjs::Error) -> Error {
    Error::Challenge(format!("quickjs: {err}"))
}

/// Prefer the thrown JS value over rquickjs's generic message.
fn caught(ctx: &rquickjs::Ctx<'_>, err: rquickjs::Error) -> Error {
    let thrown = ctx.catch();
    let detail = thrown.as_exception().map(ToString::to_string).or_else(|| thrown.as_string()?.to_string().ok());
    Error::Challenge(format!("quickjs: {}", detail.unwrap_or_else(|| err.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYER: &str = r#"
        SOLVERS.n = function(c) { return "n:" + c; };
        SOLVERS.sig = function(c) { return "sig:" + c; };
    "#;

    #[test]
    fn answers_challenges() {
        let engine = Engine::with_timeout(Duration::from_secs(5));
        engine.load("player", PLAYER.into()).unwrap();
        let (n, sig) = engine.solve("player", vec!["a".into()], vec!["b".into()]).unwrap();
        assert_eq!(n, ["n:a"]);
        assert_eq!(sig, ["sig:b"]);
    }

    #[test]
    fn interrupts_an_endless_script_and_recovers() {
        let engine = Engine::with_timeout(Duration::from_millis(150));
        let hung = r#"
            SOLVERS.n = function(c) { while (true) {} };
            SOLVERS.sig = function(c) { return c; };
        "#;
        engine.load("player", hung.into()).unwrap();
        let started = Instant::now();
        let err = engine.solve("player", vec!["a".into()], Vec::new()).unwrap_err();
        assert!(err.to_string().contains("challenge"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());

        engine.load("player", PLAYER.into()).unwrap();
        let (n, _) = engine.solve("player", vec!["c".into()], Vec::new()).unwrap();
        assert_eq!(n, ["n:c"]);
    }

    #[test]
    fn rejects_a_script_over_the_memory_limit() {
        let engine = Engine::with_timeout(Duration::from_secs(5));
        let hungry = r#"
            SOLVERS.n = function(c) { return String(new Uint8Array(1024 * 1024 * 1024).length); };
            SOLVERS.sig = function(c) { return c; };
        "#;
        engine.load("player", hungry.into()).unwrap();
        let err = engine.solve("player", vec!["a".into()], Vec::new()).unwrap_err();
        assert!(err.to_string().contains("challenge"), "{err}");
    }
}
