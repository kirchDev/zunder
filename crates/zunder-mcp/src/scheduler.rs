use crate::{Effect, Server, error, failure, process::Process, send};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{self, BufRead, Write},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

const MAX_CALLS: usize = 32;
const MAX_READS: usize = 4;

pub(crate) struct Call {
    pub id: Value,
    pub modern: bool,
    pub args: Vec<String>,
    pub effect: Effect,
}

struct Running {
    id: Value,
    cancelled: Arc<AtomicBool>,
}

struct State<W> {
    waiting: VecDeque<Call>,
    running: Vec<Running>,
    output: W,
    closed: bool,
    write_error: Option<io::Error>,
}

impl<W: Write> State<W> {
    fn cancel(&mut self, id: Option<&Value>) {
        self.waiting
            .retain(|call| id.is_some_and(|id| *id != call.id));
        for call in &self.running {
            if id.is_none_or(|id| *id == call.id) {
                call.cancelled.store(true, Ordering::Relaxed);
            }
        }
        if id.is_none() {
            self.closed = true;
        }
    }

    fn reply(&mut self, reply: Value) {
        if !self.closed
            && let Err(e) = send(&mut self.output, reply)
        {
            self.write_error = Some(e);
            self.cancel(None);
        }
    }
}

pub(crate) struct Scheduler<W> {
    state: Mutex<State<W>>,
    ready: Condvar,
}

impl<W: Write + Send> Scheduler<W> {
    pub fn run(server: &Server, input: impl BufRead, output: W) -> io::Result<()> {
        let scheduler = Self {
            state: Mutex::new(State {
                waiting: VecDeque::new(),
                running: Vec::new(),
                output,
                closed: false,
                write_error: None,
            }),
            ready: Condvar::new(),
        };
        let result = thread::scope(|scope| {
            let serve = || {
                // A single consumer for changes preserves arrival order even
                // when all four independent read slots are occupied.
                for slot in 0..=MAX_READS {
                    let worker = &scheduler;
                    thread::Builder::new()
                        .spawn_scoped(scope, move || worker.work(server, slot == MAX_READS))?;
                }
                server.read(input, &scheduler)
            };
            let result = serve();
            scheduler.state.lock().unwrap().cancel(None);
            scheduler.ready.notify_all();
            result
        });
        if let Some(err) = scheduler.state.into_inner().unwrap().write_error {
            return Err(err);
        }
        result
    }

    pub fn reply(&self, reply: Value) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        state.reply(reply);
        if state.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }

    pub fn cancel(&self, id: &Value) {
        self.state.lock().unwrap().cancel(Some(id));
    }

    pub fn submit(&self, server: &Server, call: Call) -> Option<Value> {
        let mut state = self.state.lock().unwrap();
        let id = &call.id;
        if state.waiting.iter().any(|c| c.id == *id) || state.running.iter().any(|c| c.id == *id) {
            return Some(error(Some(id), -32600, "This id is in use"));
        }
        if state.closed || state.waiting.len() + state.running.len() >= MAX_CALLS {
            return Some(server.result(id, failure("Too many active calls"), call.modern));
        }
        state.waiting.push_back(call);
        self.ready.notify_all();
        None
    }

    fn work(&self, server: &Server, changes: bool) {
        let mut state = self.state.lock().unwrap();
        while !state.closed {
            let Some(index) = state
                .waiting
                .iter()
                .position(|c| matches!(c.effect, Effect::Change { .. }) == changes)
            else {
                state = self.ready.wait(state).unwrap();
                continue;
            };
            let call = state.waiting.remove(index).unwrap();
            let cancelled = Arc::new(AtomicBool::new(false));
            // Spawn under the same lock as cancellation. A queued change
            // cannot slip through between removing the call and starting it.
            let child = Process::spawn(&call.args);
            state.running.push(Running {
                id: call.id.clone(),
                cancelled: cancelled.clone(),
            });
            drop(state);
            let result = match child.and_then(|child| child.finish(call.effect, &cancelled)) {
                Ok((status, bytes)) => server.report(status, &bytes, call.modern),
                Err(err) if err.kind() == io::ErrorKind::FileTooLarge => {
                    failure("Output too large. The command may have had effects.")
                }
                Err(err) if err.kind() == io::ErrorKind::TimedOut => {
                    failure("Time limit reached. The command may have had effects.")
                }
                Err(_) => failure("Command failed. It may have had effects."),
            };
            state = self.state.lock().unwrap();
            state.running.retain(|c| c.id != call.id);
            if !cancelled.load(Ordering::Relaxed) {
                state.reply(server.result(&call.id, result, call.modern));
            }
        }
    }
}
