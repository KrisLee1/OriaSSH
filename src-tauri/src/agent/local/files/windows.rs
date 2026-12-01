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

fn open_leaf(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    let file = options
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

fn final_path(file: &File) -> io::Result<PathBuf> {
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
    Ok(PathBuf::from(OsString::from_wide(&name[..length])))
}

fn guarded(path: &Path, keep_name: bool) -> io::Result<File> {
    let file = open_leaf(
        path,
        OpenOptions::new().read(true).share_mode(
            FILE_SHARE_READ | FILE_SHARE_WRITE | if keep_name { 0 } else { FILE_SHARE_DELETE },
        ),
    )?;
    let actual = final_path(&file)?;
    if windows_disk_path(path) != windows_disk_path(&actual) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

// Resolve the spelling Windows actually opened, walking without following any
// reparse point. Keep each parent pinned until the leaf has been resolved.
pub(in crate::app::agent::local) fn resolve_spelling(path: &Path) -> Result<PathBuf, String> {
    let mut chain: Vec<_> = path.ancestors().collect();
    chain.reverse();
    let mut parents = Vec::with_capacity(chain.len());
    for part in chain {
        let leaf = part == path;
        let file = match open_leaf(
            part,
            OpenOptions::new().read(true).share_mode(
                FILE_SHARE_READ | FILE_SHARE_WRITE | if leaf { FILE_SHARE_DELETE } else { 0 },
            ),
        ) {
            Err(e) if leaf && e.kind() == io::ErrorKind::NotFound => {
                let parent = parents.last().ok_or("unsafe_target")?;
                return Ok(final_path(parent)
                    .map_err(io_error)?
                    .join(part.file_name().ok_or("unsafe_target")?));
            }
            result => result.map_err(io_error)?,
        };
        let actual = final_path(&file).map_err(io_error)?;
        if !super::super::same_windows_spelling(part, &actual) {
            return Err("unsafe_target".into());
        }
        if leaf {
            return Ok(actual);
        }
        parents.push(file);
    }
    Err("unsafe_target".into())
}

pub(super) fn delete_locked(file: File) -> Result<(), String> {
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io_error(io::Error::last_os_error()));
    }
    Ok(())
}

impl Anchor {
    pub(super) fn lock_delete(&self, name: &OsStr, prior: &Node) -> Result<File, String> {
        use windows_sys::Win32::{Foundation::GENERIC_READ, Storage::FileSystem::DELETE};
        let path = self.path.join(name);
        let file = open_leaf(
            &path,
            OpenOptions::new()
                .access_mode(GENERIC_READ | DELETE)
                .share_mode(FILE_SHARE_READ),
        )
        .map_err(io_error)?;
        if windows_disk_path(&path) != windows_disk_path(&final_path(&file).map_err(io_error)?) {
            return Err("unsafe_target".into());
        }
        let parent = identity(&self.file.metadata().map_err(io_error)?, &self.file)?;
        prior.expect(&self.inspect_file(parent, &file, None)?)?;
        Ok(file)
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_delete_pins_the_file_until_disposition() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let path = dir.join("approved");
        std::fs::write(&path, b"reviewed").unwrap();
        let anchor = Anchor::open(&dir, true).unwrap();
        let name = path.file_name().unwrap();
        let prior = anchor.inspect(name, None).unwrap();
        let handle = anchor.lock_delete(name, &prior).unwrap();
        assert!(std::fs::rename(&path, dir.join("new-name")).is_err());
        assert!(std::fs::write(&path, b"new revision").is_err());
        delete_locked(handle).unwrap();
        assert!(!path.exists());
    }
}
