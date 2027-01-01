use crate::{Effect, MAX_LINE, Session, error, failure, process::Process};
use serde_json::{Value, json};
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
    pub args: Vec<std::ffi::OsString>,
    pub command: Option<usize>,
    pub token: Option<Value>,
    pub cancelled: Arc<AtomicBool>,
    pub effect: Effect,
}

struct Running {
    id: Value,
    token: Option<Value>,
    cancelled: Arc<AtomicBool>,
    delivering: bool,
}

struct Frame {
    bytes: Vec<u8>,
    cancelled: Option<Arc<AtomicBool>>,
    finished: bool,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Call>,
    running: Vec<Running>,
    replies: VecDeque<Frame>,
    queued_bytes: usize,
    closed: bool,
    write_error: Option<io::Error>,
}

impl State {
    fn active(&self) -> impl Iterator<Item = &Running> {
        self.running.iter().filter(|call| !call.delivering)
    }

    fn cancel(&mut self, id: Option<&Value>) {
        self.waiting.retain(|call| {
            let remove = id.is_none_or(|id| *id == call.id);
            if remove {
                call.cancelled.store(true, Ordering::Relaxed);
            }
            !remove
        });
        for call in self.active() {
            if id.is_none_or(|id| *id == call.id) {
                call.cancelled.store(true, Ordering::Relaxed);
            }
        }
        if id.is_none() {
            self.closed = true;
        }
    }
    fn conflict(&self, id: &Value, token: Option<&Value>) -> Option<Value> {
        let active = self
            .waiting
            .iter()
            .map(|c| (&c.id, &c.token, &c.cancelled))
            .chain(self.active().map(|c| (&c.id, &c.token, &c.cancelled)));
        for (used, progress, cancelled) in active {
            if used == id {
                return Some(error(Some(id), -32600, "This id is in use"));
            }
            if token.is_some() && progress.as_ref() == token && !cancelled.load(Ordering::Relaxed) {
                return Some(error(Some(id), -32602, "This progressToken is in use"));
            }
        }
        None
    }

    fn enqueue(&mut self, message: Frame) -> io::Result<()> {
        if self.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if message.bytes.len() > MAX_CALLS * MAX_LINE as usize - self.queued_bytes {
            self.cancel(None);
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.queued_bytes += message.bytes.len();
        self.replies.push_back(message);
        Ok(())
    }

    fn progress(&mut self, call: &Call, server: &Session, stage: u8) {
        let Some(token) = &call.token else { return };
        let message = if stage == 0 {
            "Queued".to_string()
        } else {
            format!("Running {}", server.server.name)
        };
        let bytes = frame(json!({
            "jsonrpc":"2.0", "method":"notifications/progress",
            "params":{"progressToken":token,"progress":stage,"message":message},
        }));
        // Progress is optional. Leave the second half of a full window for replies.
        if self.queued_bytes + bytes.len() <= MAX_CALLS * MAX_LINE as usize / 2 {
            let _ = self.enqueue(Frame {
                bytes,
                cancelled: Some(call.cancelled.clone()),
                finished: false,
            });
        }
    }
}

pub(crate) struct Scheduler<W> {
    state: Mutex<State>,
    output: Mutex<W>,
    ready: Condvar,
}

impl<W: Write + Send> Scheduler<W> {
    pub fn run(server: &Session, input: impl BufRead, output: W) -> io::Result<()> {
        let scheduler = Self {
            state: Mutex::default(),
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
        // A blocked reader must never stall cancellation on the input thread.
        let result = self.state.lock().unwrap().enqueue(Frame {
            bytes: frame(reply),
            cancelled: None,
            finished: false,
        });
        self.ready.notify_all();
        result
    }

    pub fn conflict(&self, id: &Value, token: Option<&Value>) -> Option<Value> {
        self.state.lock().unwrap().conflict(id, token)
    }

    fn write_replies(&self) {
        let mut state = self.state.lock().unwrap();
        while state.write_error.is_none() {
            if let Some(message) = state.replies.pop_front() {
                state.queued_bytes -= message.bytes.len();
                drop(state);
                self.write_reply(&message);
                state = self.state.lock().unwrap();
                // The worker stays occupied until the frame has drained.
                if message.finished
                    && let Some(flag) = message.cancelled
                {
                    state.running.retain(|c| !Arc::ptr_eq(&c.cancelled, &flag));
                    self.ready.notify_all();
                }
            } else if state.closed {
                return;
            } else {
                state = self.ready.wait(state).unwrap();
            }
        }
    }

    fn write_reply(&self, message: &Frame) {
        // EOF cancels calls but still drains immediate replies. Once a frame
        // starts, finish it even if cancellation arrives during the write.
        let mut output = self.output.lock().unwrap();
        if self.state.lock().unwrap().write_error.is_some()
            || message
                .cancelled
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return;
        }
        let mut write = || {
            // Reserve IDs and tokens while the body can still block. Commit
            // the final frame just before its newline makes it visible. The
            // client may reuse either key before the following flush returns.
            let (body, lf) = message.bytes.split_at(message.bytes.len() - 1);
            output.write_all(body)?;
            if message.finished
                && let Some(flag) = &message.cancelled
            {
                let mut state = self.state.lock().unwrap();
                if let Some(call) = state
                    .running
                    .iter_mut()
                    .find(|c| Arc::ptr_eq(&c.cancelled, flag))
                {
                    call.delivering = true;
                }
            }
            output.write_all(lf)?;
            output.flush()
        };
        if let Err(err) = write() {
            let mut state = self.state.lock().unwrap();
            state.write_error = Some(err);
            state.cancel(None);
            self.ready.notify_all();
        }
    }

    pub fn cancel(&self, id: &Value) {
        self.state.lock().unwrap().cancel(Some(id));
    }

    pub fn submit(&self, server: &Session, call: Call) -> Option<Value> {
        let mut state = self.state.lock().unwrap();
        let id = &call.id;
        if let Some(error) = state.conflict(id, call.token.as_ref()) {
            return Some(error);
        }
        if state.closed || state.waiting.len() + state.active().count() >= MAX_CALLS {
            let reason = if server.compatible {
                "Too many calls at once. Wait for the others to finish"
            } else {
                "Too many active calls"
            };
            return Some(server.result(id, failure(reason), call.modern));
        }
        state.progress(&call, server, 0);
        state.waiting.push_back(call);
        self.ready.notify_all();
        None
    }

    fn work(&self, server: &Session, changes: bool) {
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
            let cancelled = call.cancelled.clone();
            // Spawn under the same lock as cancellation. A queued change
            // cannot slip through between removing the call and starting it.
            let child = Process::spawn(&call.args, &server.env);
            if child.is_ok() {
                state.progress(&call, server, 1);
                self.ready.notify_all();
            }
            state.running.push(Running {
                id: call.id.clone(),
                token: call.token.clone(),
                cancelled: cancelled.clone(),
                delivering: false,
            });
            drop(state);
            let result = child.and_then(|child| {
                let output = child.finish(call.effect, &cancelled)?;
                Ok(server.present(output, call.command, call.modern))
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
            let bytes = frame(server.result(&call.id, result, call.modern));
            state = self.state.lock().unwrap();
            if cancelled.load(Ordering::Relaxed) {
                state
                    .running
                    .retain(|c| !Arc::ptr_eq(&c.cancelled, &cancelled));
            } else {
                let message = Frame {
                    bytes,
                    cancelled: Some(cancelled),
                    finished: true,
                };
                if let Err(err) = state.enqueue(message) {
                    state.write_error = Some(err);
                }
            }
            self.ready.notify_all();
            // A slot stays occupied through delivery. In particular a stalled
            // write must not start a second change before EOF or cancellation.
            while !state.closed
                && state
                    .running
                    .iter()
                    .any(|c| Arc::ptr_eq(&c.cancelled, &call.cancelled))
            {
                state = self.ready.wait(state).unwrap();
            }
        }
    }
}

#[test]
fn a_visible_reply_frees_its_id_and_token_even_while_flush_blocks() {
    use std::{sync::mpsc, time::Duration};

    struct Pipe(mpsc::Sender<()>, mpsc::Receiver<()>);
    impl Write for Pipe {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.ends_with(b"\n") {
                self.0.send(()).unwrap();
            }
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.1.recv_timeout(Duration::from_secs(10)).unwrap();
            Ok(())
        }
    }

    let (written, client) = mpsc::channel();
    let (ack, resume) = mpsc::channel();
    let scheduler = Scheduler {
        state: Mutex::default(),
        output: Mutex::new(Pipe(written, resume)),
        ready: Condvar::new(),
    };
    let flag = Arc::new(AtomicBool::new(false));
    let mut state = scheduler.state.lock().unwrap();
    state.running.push(Running {
        id: json!(1),
        token: Some(json!(0)),
        cancelled: flag.clone(),
        delivering: false,
    });
    state
        .enqueue(Frame {
            bytes: frame(json!({"jsonrpc":"2.0","id":1,"result":{}})),
            cancelled: Some(flag.clone()),
            finished: true,
        })
        .unwrap();
    assert!(state.conflict(&json!(1), None).is_some());
    assert!(state.conflict(&json!(2), Some(&json!(0))).is_some());
    drop(state);
    thread::scope(|scope| {
        scope.spawn(|| scheduler.write_replies());
        client.recv_timeout(Duration::from_secs(10)).unwrap();
        let mut state = scheduler.state.lock().unwrap();
        let conflict = state.conflict(&json!(1), Some(&json!(0)));
        state.cancel(Some(&json!(1)));
        let occupied = state.running.len();
        state.closed = true;
        drop(state);
        ack.send(()).unwrap();
        assert_eq!(conflict, None);
        assert!(!flag.load(Ordering::Relaxed));
        assert_eq!(occupied, 1, "worker must still wait for delivery");
    });
    assert!(scheduler.state.lock().unwrap().running.is_empty());
}
