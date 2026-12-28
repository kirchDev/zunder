use crate::{Effect, MAX_LINE, Server, error, failure, process::Process};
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

fn frame(reply: Value) -> Vec<u8> {
    let mut bytes = reply.to_string().into_bytes();
    bytes.push(b'\n');
    bytes
}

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

struct State {
    waiting: VecDeque<Call>,
    running: Vec<Running>,
    replies: VecDeque<Vec<u8>>,
    queued_bytes: usize,
    closed: bool,
    write_error: Option<io::Error>,
}

impl State {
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
}

pub(crate) struct Scheduler<W> {
    state: Mutex<State>,
    output: Mutex<W>,
    ready: Condvar,
}

impl<W: Write + Send> Scheduler<W> {
    pub fn run(server: &Server, input: impl BufRead, output: W) -> io::Result<()> {
        let scheduler = Self {
            state: Mutex::new(State {
                waiting: VecDeque::new(),
                running: Vec::new(),
                replies: VecDeque::new(),
                queued_bytes: 0,
                closed: false,
                write_error: None,
            }),
            output: Mutex::new(output),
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
                thread::Builder::new().spawn_scoped(scope, || scheduler.write_replies())?;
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
        let bytes = frame(reply);
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        // Never wait for output on the input thread. If the peer stops
        // reading, fail the connection before buffering more than a full
        // window of maximum-sized frames.
        if bytes.len() > MAX_CALLS * MAX_LINE as usize - state.queued_bytes {
            state.cancel(None);
            return Err(io::ErrorKind::WouldBlock.into());
        }
        state.queued_bytes += bytes.len();
        state.replies.push_back(bytes);
        self.ready.notify_all();
        Ok(())
    }

    fn write_replies(&self) {
        let mut state = self.state.lock().unwrap();
        while state.write_error.is_none() {
            if let Some(bytes) = state.replies.pop_front() {
                state.queued_bytes -= bytes.len();
                drop(state);
                self.write_reply(bytes, None);
                state = self.state.lock().unwrap();
            } else if state.closed {
                return;
            } else {
                state = self.ready.wait(state).unwrap();
            }
        }
    }

    fn write_reply(&self, bytes: Vec<u8>, cancelled: Option<&AtomicBool>) {
        // EOF cancels calls but still drains immediate replies. Once a frame
        // starts, finish it even if cancellation arrives during the write.
        let mut output = self.output.lock().unwrap();
        if self.state.lock().unwrap().write_error.is_some()
            || cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return;
        }
        if let Err(err) = output.write_all(&bytes).and_then(|()| output.flush()) {
            let mut state = self.state.lock().unwrap();
            state.write_error = Some(err);
            state.cancel(None);
            self.ready.notify_all();
        }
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
            let result = child.and_then(|mut child| {
                let (status, stdout) = child.finish(call.effect, &cancelled)?;
                Ok(server.report(status, stdout, call.modern))
            });
            let result = match result {
                Ok(report) => report,
                Err(err) if err.kind() == io::ErrorKind::FileTooLarge => {
                    failure("Output too large. The command may have had effects.")
                }
                Err(err) if err.kind() == io::ErrorKind::TimedOut => {
                    failure("Time limit reached. The command may have had effects.")
                }
                Err(_) => failure("Command failed. It may have had effects."),
            };
            if !cancelled.load(Ordering::Relaxed) {
                let reply = server.result(&call.id, result, call.modern);
                self.write_reply(frame(reply), Some(&cancelled));
            }
            state = self.state.lock().unwrap();
            state.running.retain(|c| c.id != call.id);
        }
    }
}
