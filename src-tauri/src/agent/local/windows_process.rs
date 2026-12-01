use std::{
    fs::File,
    io::{self, Error},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use tokio::process::{Child, Command};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_ITEMS, HANDLE},
    System::{
        Diagnostics::ProcessSnapshotting::{
            PssCaptureSnapshot, PssFreeSnapshot, PssWalkMarkerCreate, PssWalkMarkerFree,
            PssWalkSnapshot, PSS_CAPTURE_THREADS, PSS_THREAD_ENTRY, PSS_WALK_THREADS,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{
            GetCurrentProcess, GetProcessIdOfThread, OpenThread, ResumeThread, CREATE_SUSPENDED,
            THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
        },
    },
};

pub(super) struct Job(OwnedHandle);

impl Job {
    fn new() -> io::Result<Self> {
        let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if handle.is_null() {
            return Err(Error::last_os_error());
        }
        let job = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
        job.set_limits(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
        Ok(job)
    }

    fn set_limits(&self, flags: u32) -> io::Result<()> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = flags;
        if unsafe {
            SetInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(Error::last_os_error());
        }
        Ok(())
    }

    fn assign(&self, child: &Child) -> io::Result<OwnedHandle> {
        let process = child
            .raw_handle()
            .ok_or_else(|| Error::other("missing child handle"))?;
        let pid = child
            .id()
            .ok_or_else(|| Error::other("missing child process id"))?;
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process) } == 0 {
            return Err(Error::last_os_error());
        }
        initial_thread(process, pid)
    }

    pub(super) fn terminate(self) {
        // Closing the handle also terminates the job if this call fails.
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }

    pub(super) fn release(self) -> io::Result<()> {
        // Completed commands may intentionally leave a detached child running.
        self.set_limits(0)
    }
}

fn initial_thread(process: HANDLE, pid: u32) -> io::Result<OwnedHandle> {
    // Tokio owns argv and pipe inheritance. Inspect only this suspended child.
    let mut snapshot = ptr::null_mut();
    let mut marker = ptr::null_mut();
    let status = unsafe { PssCaptureSnapshot(process, PSS_CAPTURE_THREADS, 0, &mut snapshot) };
    if status != 0 {
        return Err(Error::from_raw_os_error(status as i32));
    }
    let mut id = 0;
    let mut status = unsafe { PssWalkMarkerCreate(ptr::null(), &mut marker) };
    if status == 0 {
        let mut entry = PSS_THREAD_ENTRY::default();
        let next = |entry: &mut PSS_THREAD_ENTRY| unsafe {
            PssWalkSnapshot(
                snapshot,
                PSS_WALK_THREADS,
                marker,
                (entry as *mut PSS_THREAD_ENTRY).cast(),
                size_of::<PSS_THREAD_ENTRY>() as u32,
            )
        };
        status = next(&mut entry);
        if status == 0 {
            id = entry.ThreadId;
            if next(&mut entry) != ERROR_NO_MORE_ITEMS {
                id = 0;
            }
        }
        unsafe { PssWalkMarkerFree(marker) };
    }
    unsafe { PssFreeSnapshot(GetCurrentProcess(), snapshot) };
    if status != 0 {
        return Err(Error::from_raw_os_error(status as i32));
    }
    if id == 0 {
        return Err(Error::other("expected a single suspended child thread"));
    }
    let thread = unsafe {
        OpenThread(
            THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
            0,
            id,
        )
    };
    if thread.is_null() {
        return Err(Error::last_os_error());
    }
    let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
    if unsafe { GetProcessIdOfThread(thread.as_raw_handle()) } != pid {
        return Err(Error::other("child thread owner changed"));
    }
    Ok(thread)
}

pub(super) struct Suspended {
    job: Job,
    child: Child,
    thread: OwnedHandle,
    stdout: tokio::fs::File,
    stderr: tokio::fs::File,
}

impl Suspended {
    pub(super) fn resume(self) -> io::Result<(Job, Child, tokio::fs::File, tokio::fs::File)> {
        match unsafe { ResumeThread(self.thread.as_raw_handle()) } {
            1 => Ok((self.job, self.child, self.stdout, self.stderr)),
            u32::MAX => Err(Error::last_os_error()),
            _ => Err(Error::other("unexpected child thread suspend count")),
        }
    }
}

pub(super) fn prepare(mut command: Command) -> io::Result<Suspended> {
    let job = Job::new()?;
    // Supply pipes before spawning so Tokio has no fallible pipe setup after
    // CreateProcess succeeds. Retain a child handle to kill it on setup failure.
    let (stdout, stdout_writer) = io::pipe()?;
    let (stderr, stderr_writer) = io::pipe()?;
    let mut child = command
        .creation_flags(CREATE_SUSPENDED)
        .stdout(stdout_writer)
        .stderr(stderr_writer)
        .spawn()?;
    drop(command);
    let thread = job.assign(&child).inspect_err(|_| {
        let _ = child.start_kill();
    })?;
    Ok(Suspended {
        job,
        child,
        thread,
        stdout: tokio::fs::File::from_std(File::from(OwnedHandle::from(stdout))),
        stderr: tokio::fs::File::from_std(File::from(OwnedHandle::from(stderr))),
    })
}
