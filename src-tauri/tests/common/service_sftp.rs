//! Read-only SFTP for files produced under the loopback fixture's reports directory.
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode, Version,
};
use std::{collections::HashMap, path::PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

pub(super) struct Downloads {
    root: PathBuf,
    files: HashMap<Vec<u8>, tokio::fs::File>,
}

impl Downloads {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            files: HashMap::new(),
        }
    }

    async fn resolve(&self, path: &str) -> Result<PathBuf, StatusCode> {
        if matches!(path, "." | "/") {
            return Ok(self.root.clone());
        }
        let resolved = tokio::fs::canonicalize(path)
            .await
            .map_err(|_| StatusCode::NoSuchFile)?;
        if !resolved.starts_with(&self.root) {
            return Err(StatusCode::PermissionDenied);
        }
        Ok(resolved)
    }
}

impl russh_sftp::server::Handler for Downloads {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let path = self.resolve(&path).await?;
        Ok(Name {
            id,
            files: vec![File::dummy(path.to_string_lossy().into_owned())],
        })
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let metadata = tokio::fs::symlink_metadata(self.resolve(&path).await?)
            .await
            .map_err(|_| StatusCode::NoSuchFile)?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&metadata),
        })
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        self.lstat(id, path).await
    }

    async fn open(
        &mut self,
        id: u32,
        path: String,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        if flags.bits() != OpenFlags::READ.bits() {
            return Err(StatusCode::PermissionDenied);
        }
        let file = tokio::fs::File::open(self.resolve(&path).await?)
            .await
            .map_err(|_| StatusCode::NoSuchFile)?;
        let handle = uuid::Uuid::new_v4().into_bytes().to_vec();
        self.files.insert(handle.clone(), file);
        Ok(Handle { id, handle })
    }

    async fn fstat(&mut self, id: u32, handle: Vec<u8>) -> Result<Attrs, Self::Error> {
        let metadata = self
            .files
            .get(&handle)
            .ok_or(StatusCode::Failure)?
            .metadata()
            .await
            .map_err(|_| StatusCode::Failure)?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&metadata),
        })
    }

    async fn read(
        &mut self,
        id: u32,
        handle: Vec<u8>,
        offset: u64,
        length: u32,
    ) -> Result<Data, Self::Error> {
        let file = self.files.get_mut(&handle).ok_or(StatusCode::Failure)?;
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(|_| StatusCode::Failure)?;
        let mut data = vec![0; length.min(256 * 1024) as usize];
        let count = file
            .read(&mut data)
            .await
            .map_err(|_| StatusCode::Failure)?;
        if count == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(count);
        Ok(Data { id, data })
    }

    async fn close(&mut self, id: u32, handle: Vec<u8>) -> Result<Status, Self::Error> {
        self.files.remove(&handle).ok_or(StatusCode::Failure)?;
        Ok(Status {
            id,
            status_code: StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        })
    }
}
