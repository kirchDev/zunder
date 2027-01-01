use std::{
    io::{self, PipeReader},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Pipes::PeekNamedPipe,
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, GetProcessIdOfThread, OpenThread, ResumeThread,
            THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
        },
    },
};

pub(super) struct Job(OwnedHandle);

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl Job {
    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        Self::spawn_with(command, 0, true, resume)
    }

    pub(super) fn spawn_hidden(
        command: &mut Command,
        end_with_parent: bool,
    ) -> io::Result<(Child, Self)> {
        // Redirecting a child's streams does not prevent inheritance of the
        // original handles. A server may have no console or a closed stream.
        for handle in [
            io::stdin().as_raw_handle(),
            io::stdout().as_raw_handle(),
            io::stderr().as_raw_handle(),
        ] {
            // SAFETY: only changes the inheritance bit on borrowed handles.
            unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
        }
        Self::spawn_with(command, CREATE_NO_WINDOW, end_with_parent, resume)
    }

    fn spawn_with(
        command: &mut Command,
        flags: u32,
        end_with_parent: bool,
        resume: impl FnOnce(u32) -> io::Result<()>,
    ) -> io::Result<(Child, Self)> {
        // SAFETY: unnamed job with default security and a single owning handle.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateJobObjectW returned a fresh, non-null handle.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
        if end_with_parent {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: the live job borrows a matching initialized limits structure.
            check(unsafe {
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                )
            })?;
        }
        let mut child = command.creation_flags(CREATE_SUSPENDED | flags).spawn()?;
        // SAFETY: both handles remain owned and live. No user code has run yet.
        let setup = check(unsafe { AssignProcessToJobObject(handle, child.as_raw_handle()) })
            .and_then(|()| resume(child.id()));
        if let Err(error) = setup {
            child.kill()?;
            child.wait()?;
            return Err(error);
        }
        Ok((child, job))
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        // SAFETY: this handle belongs to our private job.
        check(unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) })
    }
}

fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: snapshot and thread are owned once, only after checking their
    // respective failure sentinels. The entry remains writable during enumeration.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(handle);
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        check(Thread32First(snapshot.as_raw_handle(), &mut entry))?;
        loop {
            if entry.th32OwnerProcessID == pid {
                let handle = OpenThread(
                    THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                    0,
                    entry.th32ThreadID,
                );
                if handle.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let thread = OwnedHandle::from_raw_handle(handle);
                if GetProcessIdOfThread(thread.as_raw_handle()) != pid {
                    return Err(io::ErrorKind::NotFound.into());
                }
                if ResumeThread(thread.as_raw_handle()) != 1 {
                    return Err(io::Error::other("could not resume child"));
                }
                return Ok(());
            }
            check(Thread32Next(snapshot.as_raw_handle(), &mut entry))?;
        }
    }
}

pub(super) fn available(pipe: &PipeReader) -> io::Result<Option<usize>> {
    let mut count = 0;
    // SAFETY: the reader owns the handle and only the byte count is requested.
    match check(unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut count,
            null_mut(),
        )
    }) {
        Ok(()) => Ok((count != 0).then_some(count as usize)),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(Some(0)),
        Err(e) => Err(e),
    }
}

#[test]
fn failed_job_setup_reaps_the_suspended_child_and_releases_the_pipe() {
    use std::{io::Read, process::Stdio};
    for end_with_parent in [true, false] {
        let (mut reader, writer) = io::pipe().unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.stdout(Stdio::from(writer));
        let failure = Job::spawn_with(&mut command, 0, end_with_parent, |_| {
            Err(io::Error::other("resume failed"))
        });
        drop(command);
        assert!(failure.is_err());
        assert_eq!(reader.read(&mut [0]).unwrap(), 0);
    }
}
