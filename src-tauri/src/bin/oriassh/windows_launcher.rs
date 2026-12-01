use std::{
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::ExitStatusExt,
    },
    path::Path,
    process::ExitStatus,
    ptr,
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CreateProcessW, GetExitCodeProcess, WaitForSingleObject, PROCESS_INFORMATION, STARTUPINFOW,
    },
};

pub(super) struct DesktopProcess(OwnedHandle);

impl DesktopProcess {
    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let process = self.0.as_raw_handle();
        match unsafe { WaitForSingleObject(process, 0) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                if unsafe { GetExitCodeProcess(process, &mut code) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(Some(ExitStatus::from_raw(code)))
            }
            _ => Err(io::Error::last_os_error()),
        }
    }
}

pub(super) fn start_desktop(cli: &Path) -> io::Result<Option<DesktopProcess>> {
    let sibling = cli.with_file_name("oria-ssh.exe");
    if !sibling.is_file() {
        return Ok(None);
    }
    let application: Vec<_> = sibling.as_os_str().encode_wide().chain([0]).collect();
    // A Windows file name cannot contain a quote. Quote argv[0] for paths with spaces.
    let mut command: Vec<_> = ['"' as u16]
        .into_iter()
        .chain(application[..application.len() - 1].iter().copied())
        .chain("\" --background".encode_utf16())
        .chain([0])
        .collect();
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // The CLI may have an inheritable PowerShell output pipe even when the
    // child's standard handles are redirected. Disable handle inheritance.
    let started = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            0,
            ptr::null(),
            ptr::null(),
            &startup,
            &mut process,
        )
    };
    if started == 0 {
        return Err(io::Error::last_os_error());
    }
    let child = unsafe { OwnedHandle::from_raw_handle(process.hProcess) };
    let _initial_thread = unsafe { OwnedHandle::from_raw_handle(process.hThread) };
    Ok(Some(DesktopProcess(child)))
}
