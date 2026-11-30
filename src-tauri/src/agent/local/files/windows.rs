use super::*;
use std::{
    fs::OpenOptions,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, GetFinalPathNameByHandleW, MoveFileExW, ReplaceFileW,
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub(super) fn info(file: &File) -> Result<BY_HANDLE_FILE_INFORMATION, String> {
    let mut result = std::mem::MaybeUninit::uninit();
    let success = unsafe { GetFileInformationByHandle(file.as_raw_handle(), result.as_mut_ptr()) };
    if success == 0 {
        Err(io_error(io::Error::last_os_error()))
    } else {
        Ok(unsafe { result.assume_init() })
    }
}

fn guarded(path: &Path, keep_name: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(
            FILE_SHARE_READ | FILE_SHARE_WRITE | if keep_name { 0 } else { FILE_SHARE_DELETE },
        )
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    // Use the opened handle to verify the canonical spelling. This also rejects
    // aliases that could otherwise skip a protected path comparison.
    let mut name = [0u16; 4096];
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            0,
        )
    } as usize;
    if length == 0 || length >= name.len() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let actual = PathBuf::from(OsString::from_wide(&name[..length]));
    if windows_disk_path(path) != windows_disk_path(&actual) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

impl Anchor {
    pub(super) fn open(path: &Path, _mutation: bool) -> Result<Self, String> {
        // Retain open handles without FILE_SHARE_DELETE for every ancestor so a rename or
        // replacement cannot redirect the path-based Windows APIs used by these requests.
        let mut parents = path
            .ancestors()
            .filter(|parent| parent.is_absolute())
            .collect::<Vec<_>>();
        parents.reverse();
        let mut guards = Vec::with_capacity(parents.len());
        for parent in parents {
            let file = guarded(parent, true).map_err(io_error)?;
            if !file.metadata().map_err(io_error)?.is_dir() {
                return Err("unsafe_target".into());
            }
            guards.push(file);
        }
        let file = guards.pop().ok_or("unsafe_target")?;
        Ok(Self {
            file,
            path: path.into(),
            _parents: guards,
        })
    }

    pub(super) fn check(&self) -> Result<(), String> {
        let current = guarded(&self.path, true).map_err(io_error)?;
        if identity(&self.file.metadata().map_err(io_error)?, &self.file)?
            != identity(&current.metadata().map_err(io_error)?, &current)?
        {
            return Err("unsafe_target".into());
        }
        Ok(())
    }

    pub(super) fn leaf(&self, name: &OsStr) -> Result<Option<File>, String> {
        match guarded(&self.path.join(name), false) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io_error(error)),
        }
    }

    pub(super) fn names(&self, offset: usize, count: usize) -> Result<Vec<OsString>, String> {
        std::fs::read_dir(&self.path)
            .map_err(io_error)?
            .skip(offset)
            .take(count)
            .map(|entry| entry.map(|entry| entry.file_name()).map_err(io_error))
            .collect()
    }

    pub(super) fn create(&self, name: &OsStr) -> Result<File, String> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(self.path.join(name))
            .map_err(io_error)
    }

    pub(super) fn mkdir(&self, name: &OsStr) -> Result<(), String> {
        std::fs::create_dir(self.path.join(name)).map_err(io_error)
    }

    pub(super) fn rename(&self, from: &OsStr, to: &OsStr, replace: bool) -> Result<(), String> {
        let wide = |name: &OsStr| {
            self.path
                .join(name)
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>()
        };
        let from = wide(from);
        let to = wide(to);
        let success = if replace {
            unsafe {
                ReplaceFileW(
                    to.as_ptr(),
                    from.as_ptr(),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            }
        } else {
            unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) }
        };
        if success == 0 {
            Err(io_error(io::Error::last_os_error()))
        } else {
            Ok(())
        }
    }

    pub(super) fn remove(&self, name: &OsStr, directory: bool) -> Result<(), String> {
        let path = self.path.join(name);
        if directory {
            std::fs::remove_dir(path)
        } else {
            std::fs::remove_file(path)
        }
        .map_err(io_error)
    }
}
