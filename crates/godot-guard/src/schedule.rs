//! Gate steps: what each one is, how they run in order, and how a phase runs them on a worker pool.

use std::env;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

use crate::error::{Failure, Result};
use crate::tools::{self, Echo, Env, Scratch};

/// Phases run in this order; steps within one phase may run concurrently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// format, lint, check, and the gate.steps commands
    Prepare,
    /// Godot's import, alone
    Import,
    /// the analyzer, every test process, the gate.test-commands commands, and smoke
    Test,
}

pub const PHASES: [Phase; 3] = [Phase::Prepare, Phase::Import, Phase::Test];

/// A step's work: given an echo (None writes to the terminal) and None or a TEST step's environment
/// (Godot or test command), its status.
pub type Action<'a> = Box<dyn Fn(Option<Echo>, &Env) -> Result<i32> + Sync + 'a>;

/// Where the gate's own lines go: stdout, or a test's buffer. A failed write stops the gate.
pub type Out<'a> = dyn Fn(&str) -> Result<()> + Sync + 'a;

pub struct Step<'a> {
    pub name: String,
    pub phase: Phase,
    pub action: Action<'a>,
}

impl<'a> Step<'a> {
    pub fn new(name: impl Into<String>, phase: Phase, action: Action<'a>) -> Step<'a> {
        Step {
            name: name.into(),
            phase,
            action,
        }
    }
}

struct Outcome {
    name: String,
    status: i32,
    output: String,
    elapsed: f64,
}

/// With one job, run the steps in order, streamed. With more, run each phase on a pool of `jobs` workers.
pub fn run_steps(steps: &[Step], jobs: usize, out: &Out) -> Result<i32> {
    let started = Instant::now();
    let failed = if jobs == 1 {
        run_serial(steps, out)?
    } else {
        run_phases(steps, jobs, out)?
    };
    if !failed.is_empty() {
        return Ok(1);
    }
    out(&format!(
        "gate passed in {:.1}s\n",
        started.elapsed().as_secs_f64()
    ))?;
    Ok(0)
}

fn run_serial(steps: &[Step], out: &Out) -> Result<Vec<String>> {
    for step in steps {
        out(&format!("== {}\n", step.name))?;
        let began = Instant::now();
        let status = run_step(step, None, &None, out)?;
        let elapsed = began.elapsed().as_secs_f64();
        if status != 0 {
            out(&format!("== {} failed after {elapsed:.1}s\n", step.name))?;
            return Ok(vec![step.name.clone()]);
        }
        out(&format!("== {} passed in {elapsed:.1}s\n", step.name))?;
    }
    Ok(Vec::new())
}

fn run_phases(steps: &[Step], jobs: usize, out: &Out) -> Result<Vec<String>> {
    for phase in PHASES {
        let group: Vec<&Step> = steps.iter().filter(|step| step.phase == phase).collect();
        let failed = if group.is_empty() {
            Vec::new()
        } else {
            run_concurrent(&group, jobs, out)?
        };
        if !failed.is_empty() {
            out(&format!("== failed: {}\n", failed.join(", ")))?;
            return Ok(failed);
        }
    }
    Ok(Vec::new())
}

/// At most `jobs` steps at once, started in order and printed as they finish. The first `jobs` steps always
/// run. After the first failure no other step starts; running ones finish and print. Returns the failed
/// steps' names.
pub fn run_concurrent(steps: &[&Step], jobs: usize, out: &Out) -> Result<Vec<String>> {
    let queue = Queue {
        steps,
        jobs,
        next: AtomicUsize::new(0),
        stop: AtomicBool::new(false),
    };
    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..jobs.min(steps.len()) {
            let sender = sender.clone();
            let queue = &queue;
            scope.spawn(move || work(queue, &sender, out));
        }
        drop(sender);
        collect(receiver, &queue, out)
    })
}

/// A phase's steps, claimed in order by its workers.
struct Queue<'q, 'a> {
    steps: &'q [&'q Step<'a>],
    jobs: usize,
    next: AtomicUsize,
    stop: AtomicBool,
}

impl<'q, 'a> Queue<'q, 'a> {
    /// The next step to run, or None when none is left or the queue has stopped. A worker was free for each
    /// of the first `jobs` steps from the start, so a stop does not hold those back: whether they run must
    /// not depend on how soon their worker's thread gets going.
    fn claim(&self) -> Option<&'q Step<'a>> {
        let index = self.next.fetch_add(1, Ordering::SeqCst);
        if index >= self.jobs && self.stop.load(Ordering::SeqCst) {
            return None;
        }
        self.steps.get(index).copied()
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

type Received = Result<Outcome>;

/// A worker: run the steps it claims, sending each outcome. A step that fails or crashes stops the queue
/// before this worker claims another.
fn work(queue: &Queue, sender: &mpsc::Sender<Received>, out: &Out) {
    while let Some(step) = queue.claim() {
        let received = run_captured(step, out);
        if !matches!(&received, Ok(outcome) if outcome.status == 0) {
            queue.stop();
        }
        // The receiver outlives every worker, so a send never fails.
        let _ = sender.send(received);
    }
}

/// Print each outcome as it arrives; the failed steps' names. After an error the rest are dropped unprinted
/// and the error is returned.
fn collect(receiver: mpsc::Receiver<Received>, queue: &Queue, out: &Out) -> Result<Vec<String>> {
    let mut failed = Vec::new();
    let mut error = None;
    for received in receiver {
        if error.is_some() {
            continue;
        }
        match record(received, out) {
            Ok(Some(name)) => failed.push(name),
            Ok(None) => {}
            Err(raised) => {
                // 0.4.0 re-raises it here; the steps still running finish unprinted.
                queue.stop();
                error = Some(raised);
            }
        }
    }
    error.map_or(Ok(failed), Err)
}

/// Print a finished step's block. Its name if it failed.
fn record(received: Received, out: &Out) -> Result<Option<String>> {
    let outcome = received?;
    print_block(&outcome, out)?;
    Ok((outcome.status != 0).then_some(outcome.name))
}

/// The step with its output captured.
fn run_captured(step: &Step, out: &Out) -> Result<Outcome> {
    let mut output = String::new();
    let began = Instant::now();
    let status = {
        let isolated = Isolation::new(step)?;
        let mut echo = |text: &str| output.push_str(text);
        let status = run_step(step, Some(&mut echo), isolated.env(), out);
        drop(isolated);
        status?
    };
    let elapsed = began.elapsed().as_secs_f64();
    Ok(Outcome {
        name: step.name.clone(),
        status,
        output,
        elapsed,
    })
}

/// One step's output, framed by its name and how it ended.
fn print_block(outcome: &Outcome, out: &Out) -> Result<()> {
    let mut output = outcome.output.clone();
    if !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
    let ending = if outcome.status != 0 {
        "failed after"
    } else {
        "passed in"
    };
    out(&format!(
        "== {}\n{output}== {} {ending} {:.1}s\n",
        outcome.name, outcome.name, outcome.elapsed
    ))
}

/// The step's status. A missing tool fails it, with the reason written to its output.
fn run_step(step: &Step, mut echo: Option<Echo>, env: &Env, out: &Out) -> Result<i32> {
    let echoed: Option<Echo> = echo.as_deref_mut().map(|echo| echo as Echo);
    match (step.action)(echoed, env) {
        Err(Failure::Tool(message)) => {
            let line = format!("godot-guard: {message}\n");
            match echo {
                Some(echo) => echo(&line),
                None => out(&line)?,
            }
            Ok(127)
        }
        status => status,
    }
}

/// For a TEST step, Godot or a test command, an environment with a fresh user-data dir, removed on drop.
/// Other steps get none.
///
/// TEST steps run beside each other on the imported project; IMPORT runs alone and keeps the inherited
/// environment, and PREPARE runs no Godot.
pub struct Isolation {
    _temp: Option<Scratch>,
    env: Env,
}

impl Isolation {
    pub fn new(step: &Step) -> Result<Isolation> {
        if step.phase != Phase::Test {
            return Ok(Isolation {
                _temp: None,
                env: None,
            });
        }
        let temp = Scratch::new("godot-guard-")?;
        let mut env: Vec<_> = env::vars_os()
            .filter(|(key, _)| key != "XDG_DATA_HOME")
            .collect();
        env.push(("XDG_DATA_HOME".into(), temp.path().into()));
        if cfg!(target_os = "macos") {
            // Godot on macOS ignores XDG_DATA_HOME; HOME moves its user:// directory.
            env.retain(|(key, _)| key != "HOME");
            env.push(("HOME".into(), temp.path().into()));
        }
        Ok(Isolation {
            _temp: Some(temp),
            env: Some(env),
        })
    }

    pub fn env(&self) -> &Env {
        &self.env
    }
}

/// Whether SIGHUP is ignored, as `nohup` starts a program that should outlive its terminal.
fn hangup_ignored() -> Result<bool> {
    // SAFETY: a zeroed sigaction is a valid one to write to, and a null new action only reads the current one.
    let (queried, current) = unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        let queried = libc::sigaction(SIGHUP, std::ptr::null(), &mut current);
        (queried, current)
    };
    if queried != 0 {
        let cause = std::io::Error::last_os_error();
        return Err(Failure::crash("SIGHUP disposition", cause));
    }
    Ok(current.sa_sigaction == libc::SIG_IGN)
}

/// On SIGINT, SIGTERM or SIGHUP (unless it is ignored), kill every Godot and step child `run_process`
/// started, remove the temporary directories (user data, the staged snapshot, the analyzer), and exit with
/// 128 plus the signal number, printing nothing more.
///
/// 0.4.0 does this during a gate's steps only; this covers every command, so `run` leaves no Godot behind.
pub fn stop_on_signals() -> Result<()> {
    let mut stops = vec![SIGINT, SIGTERM];
    if !hangup_ignored()? {
        stops.push(SIGHUP);
    }
    let mut signals = Signals::new(stops).map_err(|e| Failure::crash("signal handlers", e))?;
    thread::spawn(move || {
        if let Some(signum) = signals.forever().next() {
            tools::stop_children();
            tools::remove_scratch();
            // No stdout lock: an in-process gdformat or gdlint may hold it for its whole run, and the
            // exit skips a locked stdout rather than wait for it.
            std::process::exit(128 + signum);
        }
    });
    Ok(())
}
