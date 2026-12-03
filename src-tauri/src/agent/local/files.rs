use super::*;
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

const BLOCK: u64 = 32768;
const PAGE: usize = 64;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Node {
    parent: String,
    version: Option<String>,
    directory: bool,
}

impl Node {
    fn expect(&self, other: &Self) -> Result<(), String> {
        if self == other {
            Ok(())
        } else {
            Err("scope_changed".into())
        }
    }
}

pub(super) fn optional_node(path: &Path, directory: Option<bool>) -> Result<Node, String> {
    if path.parent().is_none() && directory == Some(true) {
        let anchor = Anchor::open(path, false)?;
        let metadata = anchor.file.metadata().map_err(io_error)?;
        let id = identity(&metadata, &anchor.file)?;
        return Ok(Node {
            parent: id.clone(),
            version: Some(id),
            directory: true,
        });
    }
    let (anchor, name) = open_parent(path, false)?;
    anchor.inspect(name, directory)
}

pub(super) fn node(path: &Path, directory: Option<bool>) -> Result<Node, String> {
    let node = optional_node(path, directory)?;
    if node.version.is_none() {
        return Err("file_unavailable".into());
    }
    Ok(node)
}

fn open_parent(path: &Path, mutation: bool) -> Result<(Anchor, &OsStr), String> {
    let parent = path.parent().ok_or("unsafe_target")?;
    let name = path.file_name().ok_or("unsafe_target")?;
    Ok((Anchor::open(parent, mutation)?, name))
}

pub(crate) fn opened_file_identity(file: &File) -> Result<String, String> {
    let metadata = file.metadata().map_err(io_error)?;
    Ok(digest(&(
        identity(&metadata, file)?,
        metadata.created().ok(),
    )))
}

fn verify_owned_file(
    file: &mut File,
    expected_identity: &str,
    expected_digest: [u8; 32],
    max_bytes: u64,
) -> Result<(), String> {
    if opened_file_identity(file)? != expected_identity {
        return Err("scope_changed".into());
    }

    let mut bytes = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    let actual_digest: [u8; 32] = Sha256::digest(&bytes).into();
    if bytes.len() as u64 > max_bytes || actual_digest != expected_digest {
        return Err("scope_changed".into());
    }
    Ok(())
}

pub(crate) fn publish_skill_update(
    path: &Path,
    staged: tempfile::NamedTempFile,
    expected_identity: &str,
    expected_digest: [u8; 32],
    max_bytes: u64,
) -> Result<(), String> {
    let (anchor, name) = open_parent(path, true)?;
    let existing = anchor.inspect(name, Some(false))?;
    let mut file = anchor.leaf(name)?.ok_or("file_unavailable")?;
    verify_owned_file(&mut file, expected_identity, expected_digest, max_bytes)?;
    drop(file);
    let staged_name = staged.path().file_name().ok_or("unsafe_target")?;
    let staged_leaf = anchor.leaf(staged_name)?.ok_or("file_unavailable")?;
    if opened_file_identity(&staged_leaf)? != opened_file_identity(staged.as_file())? {
        return Err("scope_changed".into());
    }
    drop(staged_leaf);
    anchor.check()?;
    existing.expect(&anchor.inspect(name, Some(false))?)?;
    #[cfg(unix)]
    anchor.rename(staged_name, name, true)?;
    // Persist by rename to retain the staged file's creation time and recorded identity.
    // The Windows anchor holds all parent directories against relocation.
    #[cfg(windows)]
    staged
        .persist(path)
        .map_err(|error| io_error(error.error))?;
    Ok(())
}

pub(crate) fn remove_unchanged_file(
    path: &Path,
    expected_identity: &str,
    expected_digest: [u8; 32],
    max_bytes: u64,
    remove_parent: bool,
) -> Result<(), String> {
    let (anchor, name) = open_parent(path, true)?;
    if anchor.names(0, 2)?.as_slice() != [name] {
        return Err("scope_changed".into());
    }
    let prior = anchor.inspect(name, Some(false))?;
    #[cfg(windows)]
    let mut file = anchor.lock_delete(name, &prior)?;
    #[cfg(not(windows))]
    let mut file = anchor.leaf(name)?.ok_or("file_unavailable")?;
    verify_owned_file(&mut file, expected_identity, expected_digest, max_bytes)?;
    anchor.check()?;
    #[cfg(windows)]
    windows::delete_locked(file)?;
    #[cfg(not(windows))]
    {
        prior.expect(&anchor.inspect(name, Some(false))?)?;
        anchor.remove(name, false)?;
    }

    if remove_parent {
        let parent = anchor.path.clone();
        let previous = identity(&anchor.file.metadata().map_err(io_error)?, &anchor.file)?;
        drop(anchor);
        // The directory may now have entries of its own. Removing it is only a cleanup step.
        let _ = (|| {
            let (root, name) = open_parent(&parent, true)?;
            let directory = root.leaf(name)?.ok_or("file_unavailable")?;
            let current = identity(&directory.metadata().map_err(io_error)?, &directory)?;
            drop(directory);
            if previous == current {
                root.check()?;
                root.remove(name, true)?;
            }
            Ok::<(), String>(())
        })();
    }
    Ok(())
}

fn io_error(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "file_unavailable",
        io::ErrorKind::AlreadyExists => "file_exists",
        io::ErrorKind::PermissionDenied => "unsafe_target",
        _ => "local_file_failed",
    }
    .into()
}

fn identity(metadata: &std::fs::Metadata, file: &File) -> Result<String, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = file;
        Ok(digest(&(metadata.dev(), metadata.ino())))
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        let info = windows::info(file)?;
        Ok(digest(&(
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        )))
    }
}

fn identity_and_version(metadata: &std::fs::Metadata, file: &File) -> Result<String, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.is_file() && (metadata.nlink() != 1 || metadata.mode() & 0o6000 != 0) {
            return Err("unsafe_target".into());
        }
        Ok(digest(&(
            identity(metadata, file)?,
            metadata.size(),
            metadata.mtime(),
            metadata.mtime_nsec(),
            metadata.ctime(),
            metadata.ctime_nsec(),
            metadata.mode(),
        )))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.is_file() && windows::info(file)?.nNumberOfLinks != 1 {
            return Err("unsafe_target".into());
        }
        Ok(digest(&(
            identity(metadata, file)?,
            metadata.file_size(),
            metadata.last_write_time(),
            metadata.file_attributes(),
        )))
    }
}

fn copy_metadata(source: &File, target: &File) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let copied = unsafe {
            libc::fcopyfile(
                source.as_raw_fd(),
                target.as_raw_fd(),
                std::ptr::null_mut(),
                libc::COPYFILE_METADATA,
            )
        };
        if copied != 0 {
            return Err(io_error(io::Error::last_os_error()));
        }
        target
            .set_modified(std::time::SystemTime::now())
            .map_err(io_error)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
        let metadata = source.metadata().map_err(io_error)?;
        if unsafe { libc::fchown(target.as_raw_fd(), metadata.uid(), metadata.gid()) } != 0 {
            return Err(io_error(io::Error::last_os_error()));
        }
        target
            .set_permissions(metadata.permissions())
            .map_err(io_error)
    }
    #[cfg(windows)]
    {
        // ReplaceFileW carries the destination ACL and attributes through publication.
        let _ = (source, target);
        Ok(())
    }
}

struct Anchor {
    file: File,
    path: PathBuf,
    #[cfg(windows)]
    _parents: Vec<File>,
}
impl Anchor {
    fn inspect(&self, name: &OsStr, directory: Option<bool>) -> Result<Node, String> {
        let parent = identity(&self.file.metadata().map_err(io_error)?, &self.file)?;
        let Some(file) = self.leaf(name)? else {
            return Ok(Node {
                parent,
                version: None,
                directory: directory.unwrap_or(false),
            });
        };
        self.inspect_file(parent, &file, directory)
    }

    fn inspect_file(
        &self,
        parent: String,
        file: &File,
        directory: Option<bool>,
    ) -> Result<Node, String> {
        let meta = file.metadata().map_err(io_error)?;
        if !(meta.is_file() || meta.is_dir())
            || directory.is_some_and(|expected| expected != meta.is_dir())
        {
            return Err("unsafe_target".into());
        }
        let version = identity_and_version(&meta, file)?;
        Ok(Node {
            parent,
            version: Some(version),
            directory: meta.is_dir(),
        })
    }
}

pub(super) fn execute(
    state: &AppState,
    lease: &Lease,
    target: Target,
    nodes: Vec<Node>,
) -> Result<(&'static str, Value), String> {
    if !lease.valid(state) {
        return Err("scope_changed".into());
    }
    match target {
        Target::File {
            path,
            kind: remote::FileOp::List,
            offset,
        } => {
            let anchor = Anchor::open(&path, false)?;
            nodes[0].expect(&node(&path, Some(true))?)?;
            anchor.check()?;
            let names = anchor.names(offset as usize, PAGE + 1)?;
            anchor.check()?;
            let next = (names.len() > PAGE).then_some(offset + PAGE as u64);
            let names: Vec<_> = names
                .into_iter()
                .take(PAGE)
                .filter_map(|name| name.into_string().ok())
                .collect();
            Ok((
                "completed",
                json!({"names":names,"offset":offset,"nextOffset":next}),
            ))
        }
        Target::File {
            path,
            kind: remote::FileOp::Read,
            offset,
        } => {
            let (anchor, name) = open_parent(&path, false)?;
            let mut file = anchor.leaf(name)?.ok_or("file_unavailable")?;
            let meta = file.metadata().map_err(io_error)?;
            let original = identity_and_version(&meta, &file)?;
            if !meta.is_file() || Some(&original) != nodes[0].version.as_ref() {
                return Err("scope_changed".into());
            }
            anchor.check()?;
            file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
            let mut bytes = Vec::new();
            (&mut file)
                .take(BLOCK)
                .read_to_end(&mut bytes)
                .map_err(io_error)?;
            anchor.check()?;
            if identity_and_version(&file.metadata().map_err(io_error)?, &file)? != original {
                return Err("scope_changed".into());
            }
            let next = offset + bytes.len() as u64;
            Ok((
                "completed",
                json!({"encoding":"base64","data":BASE64.encode(&bytes),
                "offset":offset,"size":meta.len(),"nextOffset":(!bytes.is_empty() && next<meta.len()).then_some(next),
                "version":original}),
            ))
        }
        Target::Write { path, upload } => {
            let (anchor, name) = open_parent(&path, true)?;
            let existing = anchor.inspect(name, Some(false))?;
            if existing != nodes[0] || existing.version != upload.expected {
                let code = if upload.expected.is_none() && existing.version.is_some() {
                    "file_exists"
                } else {
                    "version_conflict"
                };
                return Ok(("error", json!({"code":code,"version":existing.version})));
            }
            let temp = OsString::from(format!(".oriassh-write-{}", new_id()));
            let mut file = anchor.create(&temp)?;
            let prepared = (|| {
                file.write_all(&upload.bytes).map_err(io_error)?;
                if existing.version.is_some() {
                    let prior = anchor.leaf(name)?.ok_or("scope_changed")?;
                    let metadata = prior.metadata().map_err(io_error)?;
                    if Some(identity_and_version(&metadata, &prior)?) != existing.version {
                        return Err("scope_changed".into());
                    }
                    copy_metadata(&prior, &file)?;
                }
                file.sync_all().map_err(io_error)
            })();
            drop(file);
            let result = prepared.and_then(|_| {
                lease.commit(state, || {
                    anchor.check()?;
                    existing.expect(&anchor.inspect(name, Some(false))?)?;
                    anchor.rename(&temp, name, upload.expected.is_some())?;
                    match anchor.inspect(name, Some(false)) {
                        Ok(node) => Ok((
                            "completed",
                            json!({"path":path,"version":node.version,
                        "size":upload.bytes.len(),"sha256":upload.hash}),
                        )),
                        Err(_) => Ok(("unknown", json!({"path":path,"code":"commit_unconfirmed"}))),
                    }
                })
            });
            if result.is_err() {
                let _ = anchor.remove(&temp, false);
            }
            result
        }
        Target::Mutation { path, rename_to } => {
            let (anchor, name) = open_parent(&path, true)?;
            lease.commit(state, || {
                anchor.check()?;
                nodes[0].expect(&anchor.inspect(name, None)?)?;
                if let Some(new) = &rename_to {
                    anchor.rename(name, OsStr::new(new), false)?;
                } else {
                    anchor.mkdir(name)?;
                }
                Ok(("completed", json!({"path":path,"renamedTo":rename_to})))
            })
        }
        Target::Delete { paths } => {
            let anchors = paths
                .iter()
                .map(|path| open_parent(path, true))
                .collect::<Result<Vec<_>, _>>()?;
            lease.commit(state, || {
                #[cfg(windows)]
                let mut handles = Vec::with_capacity(paths.len());
                for ((anchor, name), prior) in anchors.iter().zip(&nodes) {
                    anchor.check()?;
                    #[cfg(windows)]
                    handles.push(anchor.lock_delete(name, prior)?);
                    #[cfg(not(windows))]
                    prior.expect(&anchor.inspect(name, None)?)?;
                    if prior.directory {
                        let path = anchor.path.join(name);
                        #[cfg(windows)]
                        let empty = std::fs::read_dir(path).map_err(io_error)?.next().is_none();
                        #[cfg(not(windows))]
                        let empty = Anchor::open(&path, true)?.names(0, 1)?.is_empty();
                        if !empty {
                            return Err("directory_not_empty".into());
                        }
                    }
                }
                let mut removed = Vec::new();
                #[cfg(windows)]
                let deletions = handles.into_iter().map(windows::delete_locked);
                #[cfg(not(windows))]
                let deletions = anchors.iter().zip(&nodes).map(|((anchor, name), prior)| {
                    anchor
                        .check()
                        .and_then(|_| anchor.remove(name, prior.directory))
                });
                for (path, result) in paths.iter().zip(deletions) {
                    if let Err(code) = result {
                        return Ok(("error", json!({"code":code,"removed":removed})));
                    }
                    removed.push(path);
                }
                Ok(("completed", json!({"removed":removed})))
            })
        }
        _ => Err("invalid_operation".into()),
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{
        ffi::{CStr, CString},
        os::{
            fd::{AsRawFd, FromRawFd, RawFd},
            unix::{
                ffi::{OsStrExt, OsStringExt},
                fs::MetadataExt,
            },
        },
    };

    const DIR: libc::c_int =
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    const READ: libc::c_int =
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;

    fn cstr(name: &OsStr) -> Result<CString, String> {
        CString::new(name.as_bytes()).map_err(|_| "invalid_path".into())
    }

    fn call(code: libc::c_int) -> Result<(), String> {
        if code < 0 {
            Err(io_error(io::Error::last_os_error()))
        } else {
            Ok(())
        }
    }

    fn open_at(
        parent: RawFd,
        name: &CStr,
        flags: libc::c_int,
        mode: libc::mode_t,
    ) -> io::Result<File> {
        // The name is NUL terminated, and the returned descriptor is transferred to File.
        let fd = unsafe { libc::openat(parent, name.as_ptr(), flags, libc::c_uint::from(mode)) };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { File::from_raw_fd(fd) })
        }
    }

    fn trusted(file: &File, sticky: bool) -> Result<(), String> {
        let meta = file.metadata().map_err(io_error)?;
        if (meta.uid() == 0 || meta.uid() == unsafe { libc::geteuid() })
            && (meta.mode() & 0o022 == 0 || sticky && meta.mode() & 0o1000 != 0)
        {
            Ok(())
        } else {
            Err("unsafe_target".into())
        }
    }

    fn check_path(file: &File, expected: &Path) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        let actual = {
            let mut buffer = [0; libc::PATH_MAX as usize];
            call(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) })?;
            let name = unsafe { CStr::from_ptr(buffer.as_ptr()) };
            PathBuf::from(OsString::from_vec(name.to_bytes().to_vec()))
        };
        #[cfg(target_os = "linux")]
        let actual =
            std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(io_error)?;
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        return Err("unsafe_target".into());
        if expected != actual {
            return Err("unsafe_target".into());
        }
        Ok(())
    }

    impl Anchor {
        pub(super) fn open(path: &Path, mutation: bool) -> Result<Self, String> {
            let mut file = open_at(libc::AT_FDCWD, c"/", DIR, 0).map_err(io_error)?;
            for part in path.components() {
                if let Component::Normal(name) = part {
                    if mutation {
                        trusted(&file, true)?;
                    }
                    file = open_at(file.as_raw_fd(), &cstr(name)?, DIR, 0).map_err(io_error)?;
                }
            }
            let anchor = Self {
                file,
                path: path.into(),
            };
            if mutation {
                trusted(&anchor.file, false)?;
            }
            anchor.check()?;
            Ok(anchor)
        }

        pub(super) fn check(&self) -> Result<(), String> {
            check_path(&self.file, &self.path)
        }

        pub(super) fn leaf(&self, name: &OsStr) -> Result<Option<File>, String> {
            let raw = cstr(name)?;
            let descriptor = self.file.as_raw_fd();
            let mut info = std::mem::MaybeUninit::<libc::stat>::uninit();
            let code = unsafe {
                libc::fstatat(
                    descriptor,
                    raw.as_ptr(),
                    info.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if code < 0 {
                let error = io::Error::last_os_error();
                return if error.kind() == io::ErrorKind::NotFound {
                    Ok(None)
                } else {
                    Err(io_error(error))
                };
            }
            let info = unsafe { info.assume_init() };
            let kind = info.st_mode & libc::S_IFMT;
            if kind != libc::S_IFREG && kind != libc::S_IFDIR {
                return Err("unsafe_target".into());
            }
            let file = open_at(
                descriptor,
                &raw,
                if kind == libc::S_IFDIR { DIR } else { READ },
                0,
            )
            .map_err(io_error)?;
            let current = file.metadata().map_err(io_error)?;
            // libc stat field widths vary across Unix targets.
            #[allow(clippy::unnecessary_cast)]
            let (device, inode) = (info.st_dev as u64, info.st_ino as u64);
            if current.dev() != device || current.ino() != inode {
                return Err("scope_changed".into());
            }
            check_path(&file, &self.path.join(name))?;
            Ok(Some(file))
        }

        pub(super) fn names(&self, offset: usize, count: usize) -> Result<Vec<OsString>, String> {
            struct Directory(*mut libc::DIR);
            impl Drop for Directory {
                fn drop(&mut self) {
                    unsafe { libc::closedir(self.0) };
                }
            }
            let fd = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
            call(fd)?;
            let handle = unsafe { libc::fdopendir(fd) };
            if handle.is_null() {
                let error = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(io_error(error));
            }
            let directory = Directory(handle);
            let mut names = Vec::new();
            let mut skipped = 0;
            while names.len() < count {
                let entry = unsafe { libc::readdir(directory.0) };
                if entry.is_null() {
                    break;
                }
                let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
                if matches!(name.to_bytes(), b"." | b"..") {
                    continue;
                }
                if skipped < offset {
                    skipped += 1;
                    continue;
                }
                names.push(OsString::from_vec(name.to_bytes().to_vec()));
            }
            Ok(names)
        }

        pub(super) fn create(&self, name: &OsStr) -> Result<File, String> {
            open_at(
                self.file.as_raw_fd(),
                &cstr(name)?,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
            .map_err(io_error)
        }

        pub(super) fn mkdir(&self, name: &OsStr) -> Result<(), String> {
            let name = cstr(name)?;
            call(unsafe { libc::mkdirat(self.file.as_raw_fd(), name.as_ptr(), 0o700) })
        }

        pub(super) fn rename(&self, from: &OsStr, to: &OsStr, replace: bool) -> Result<(), String> {
            let from = cstr(from)?;
            let to = cstr(to)?;
            let fd = self.file.as_raw_fd();
            let (from, to) = (from.as_ptr(), to.as_ptr());
            let rc = if replace {
                unsafe { libc::renameat(fd, from, fd, to) }
            } else {
                #[cfg(target_os = "macos")]
                {
                    unsafe { libc::renameatx_np(fd, from, fd, to, libc::RENAME_EXCL) }
                }
                #[cfg(target_os = "linux")]
                {
                    unsafe { libc::renameat2(fd, from, fd, to, libc::RENAME_NOREPLACE) }
                }
                #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                return Err("unsafe_target".into());
            };
            call(rc)
        }

        pub(super) fn remove(&self, name: &OsStr, directory: bool) -> Result<(), String> {
            let name = cstr(name)?;
            let flags = if directory { libc::AT_REMOVEDIR } else { 0 };
            call(unsafe { libc::unlinkat(self.file.as_raw_fd(), name.as_ptr(), flags) })
        }
    }
}

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub(super) use windows::resolve_spelling;
