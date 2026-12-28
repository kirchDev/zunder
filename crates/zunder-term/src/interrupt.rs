use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

static OWNER: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub enum InstallError<E> {
    Busy,
    Setup(E),
}

/// A handled process interrupt. The facade maps this outcome to exit 130.
#[derive(Debug, PartialEq, Eq)]
pub struct Interrupted;

#[derive(Clone)]
pub struct Interrupt(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    interrupted: bool,
    groups: Vec<Arc<Cleanup>>,
}

impl Interrupt {
    /// Deliver an event on a normal thread, never in a raw signal handler.
    pub fn trigger(&self) {
        let groups = {
            let mut state = self.0.lock().unwrap();
            state.interrupted = true;
            std::mem::take(&mut state.groups)
        };
        for group in groups {
            group.run(GroupEnd::Interrupted);
        }
    }
}

/// Drop the event subscription before releasing process ownership.
pub struct InterruptGuard<S> {
    subscription: S,
    signal: Interrupt,
    _owner: MutexGuard<'static, ()>,
}

impl<S> InterruptGuard<S> {
    /// Install a source whose subscription unregisters and joins on drop.
    pub fn install<E>(
        setup: impl FnOnce(Interrupt) -> Result<S, E>,
    ) -> Result<Self, InstallError<E>> {
        let owner = match OWNER.try_lock() {
            Ok(owner) => owner,
            Err(TryLockError::WouldBlock) => return Err(InstallError::Busy),
            Err(TryLockError::Poisoned(err)) => err.into_inner(),
        };
        let signal = Interrupt(Arc::default());
        let subscription = setup(signal.clone()).map_err(InstallError::Setup)?;
        Ok(Self {
            subscription,
            signal,
            _owner: owner,
        })
    }

    /// Register the process layer's teardown for one owned group. A group
    /// registered after an interrupt is cleaned up immediately.
    pub fn register(&self, cleanup: impl FnOnce(GroupEnd) + Send + 'static) -> Group<'_> {
        let group = Group {
            signal: &self.signal,
            reason: GroupEnd::Exited,
            cleanup: Arc::new(Cleanup(Mutex::new(Some(Box::new(cleanup))))),
        };
        let mut state = self.signal.0.lock().unwrap();
        if state.interrupted {
            drop(state);
            group.cleanup.run(GroupEnd::Interrupted);
        } else {
            state.groups.push(group.cleanup.clone());
        }
        group
    }

    pub fn interrupted(&self) -> bool {
        self.signal.0.lock().unwrap().interrupted
    }

    pub fn finish(self) -> Result<(), Interrupted> {
        drop(self.subscription);
        if self.signal.0.lock().unwrap().interrupted {
            Err(Interrupted)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupEnd {
    Exited,
    Cancelled,
    Interrupted,
}

type Teardown = Box<dyn FnOnce(GroupEnd) + Send>;
struct Cleanup(Mutex<Option<Teardown>>);

impl Cleanup {
    fn run(&self, reason: GroupEnd) {
        // Wait for this group's racing cleanup without holding the registry lock.
        let mut slot = self.0.lock().unwrap();
        if let Some(cleanup) = slot.take() {
            cleanup(reason);
        }
    }
}

/// Keep this registration alive until the child exits.
#[must_use]
pub struct Group<'a> {
    signal: &'a Interrupt,
    cleanup: Arc<Cleanup>,
    reason: GroupEnd,
}

impl Group<'_> {
    /// Cancel only this request's group. Other groups keep running.
    pub fn cancel(mut self) {
        self.reason = GroupEnd::Cancelled;
    }
}

impl Drop for Group<'_> {
    fn drop(&mut self) {
        let mut state = self.signal.0.lock().unwrap();
        state
            .groups
            .retain(|group| !Arc::ptr_eq(group, &self.cleanup));
        let interrupted = state.interrupted;
        drop(state);
        self.cleanup.run(if interrupted {
            GroupEnd::Interrupted
        } else {
            self.reason
        });
    }
}
