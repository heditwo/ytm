//! An embedded QuickJS on its own thread, holding one player's challenge functions.
//!
//! QuickJS contexts cannot leave the thread that made them, so callers talk to this thread
//! through a channel and block on the reply. Loading a player takes about half a second;
//! answering a challenge takes under a millisecond.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};

use rquickjs::{Context, Runtime};

use crate::{Error, Result};

/// The preprocessed player recurses deeply while it loads.
const THREAD_STACK: usize = 64 << 20;
const JS_STACK: usize = 48 << 20;

type Reply<T> = Sender<Result<T>>;
type Solutions = (Vec<String>, Vec<String>);

enum Job {
    Load { id: String, code: String, reply: Reply<()> },
    Solve { id: String, n: Vec<String>, sig: Vec<String>, reply: Reply<Solutions> },
}

pub(super) struct Engine {
    jobs: Mutex<Sender<Job>>,
}

impl Engine {
    pub(super) fn start() -> Self {
        let (jobs, rx) = mpsc::channel();
        let spawned =
            std::thread::Builder::new().name("js-challenges".into()).stack_size(THREAD_STACK).spawn(move || run(rx));
        if let Err(err) = spawned {
            eprintln!("ytm: could not start the challenge engine: {err}");
        }
        Self { jobs: Mutex::new(jobs) }
    }

    pub(super) fn load(&self, id: &str, code: String) -> Result<()> {
        self.ask(|reply| Job::Load { id: id.to_owned(), code, reply })
    }

    pub(super) fn solve(&self, id: &str, n: Vec<String>, sig: Vec<String>) -> Result<Solutions> {
        self.ask(|reply| Job::Solve { id: id.to_owned(), n, sig, reply })
    }

    fn ask<T>(&self, job: impl FnOnce(Reply<T>) -> Job) -> Result<T> {
        let (reply, answer) = mpsc::channel();
        let stopped = || Error::Challenge("the challenge engine stopped".into());
        self.jobs.lock().unwrap().send(job(reply)).map_err(|_| stopped())?;
        answer.recv().map_err(|_| stopped())?
    }
}

fn run(jobs: Receiver<Job>) {
    let runtime = match Runtime::new() {
        Ok(runtime) => runtime,
        Err(err) => return eprintln!("ytm: could not start QuickJS: {err}"),
    };
    runtime.set_max_stack_size(JS_STACK);
    let mut loaded: Option<(String, Context)> = None;
    for job in jobs {
        match job {
            Job::Load { id, code, reply } => {
                let result = load(&runtime, code).map(|context| loaded = Some((id, context)));
                reply.send(result).ok();
            }
            Job::Solve { id, n, sig, reply } => {
                let result = match &loaded {
                    Some((loaded_id, context)) if *loaded_id == id => solve(context, n, sig),
                    _ => Err(Error::Challenge(format!("player {id} is not loaded"))),
                };
                reply.send(result).ok();
            }
        }
    }
}

/// A fresh context per player, so nothing from an older player lingers.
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
        if complete { Ok(()) } else { Err(Error::Challenge("the player has no challenge functions".into())) }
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
    Error::Challenge(format!("QuickJS: {err}"))
}

/// A thrown JavaScript value is more useful than rquickjs's "exception generated".
fn caught(ctx: &rquickjs::Ctx<'_>, err: rquickjs::Error) -> Error {
    let thrown = ctx.catch();
    let detail = thrown.as_exception().map(ToString::to_string).or_else(|| thrown.as_string()?.to_string().ok());
    Error::Challenge(format!("QuickJS: {}", detail.unwrap_or_else(|| err.to_string())))
}
