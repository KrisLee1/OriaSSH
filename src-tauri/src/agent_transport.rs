//! Authenticated, length-delimited local IPC for the configuration-only CLI.
use data_encoding::HEXLOWER;
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tauri::Manager;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

// The observer socket carries a single disposition on normal CLI exit.
// An EOF without a disposition means interruption, not successful execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[repr(u8)]
#[serde(rename_all = "camelCase")]
pub enum InvocationResult {
    Completed,
    Failed,
    Denied,
    Cancelled,
    Waiting,
    Approval,
    Input,
    Unknown,
}
impl InvocationResult {
    const ALL: [Self; 8] = [
        Self::Completed,
        Self::Failed,
        Self::Denied,
        Self::Cancelled,
        Self::Waiting,
        Self::Approval,
        Self::Input,
        Self::Unknown,
    ];
    pub fn from_receipt(v: &Value) -> Self {
        if v["code"] == "denied" {
            return Self::Denied;
        }
        match v["status"].as_str() {
            Some("denied") => Self::Denied,
            Some("error" | "expired" | "failed") => Self::Failed,
            Some("cancelled") => Self::Cancelled,
            Some("unknown") => Self::Unknown,
            Some("waiting_for_access" | "waiting_for_approval" | "waiting_for_pairing") => {
                Self::Approval
            }
            Some("waiting_for_input" | "waiting_for_auth" | "waiting_for_trust") => Self::Input,
            Some("running" | "connecting" | "starting" | "waiting" | "waiting_for_transfer") => {
                Self::Waiting
            }
            _ if v["waitTimedOut"] == true => Self::Waiting,
            Some(
                "ok" | "completed" | "ready" | "previewed" | "paired" | "taken_over" | "listening",
            ) => Self::Completed,
            _ => Self::Unknown,
        }
    }
}
pub async fn finish_observation(stream: Option<ClientStream>, result: InvocationResult) {
    if let Some(mut stream) = stream {
        let _ =
            tokio::time::timeout(Duration::from_millis(200), stream.write_u8(result as u8)).await;
    }
}

const MAX_FRAME: usize = 512 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
struct Endpoint {
    address: String,
    key: String,
}
#[derive(Serialize, Deserialize)]
struct Reply {
    body: Value,
    signature: String,
}
#[derive(Serialize, Deserialize)]
struct Challenge {
    nonce: String,
    signature: String,
}
#[derive(Serialize, Deserialize)]
struct Request {
    key: String,
    body: Value,
    signature: String,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid_message")
}
fn keypair(bytes: &[u8]) -> io::Result<Ed25519KeyPair> {
    Ed25519KeyPair::from_pkcs8(bytes).map_err(|_| invalid())
}
fn new_key() -> io::Result<ring::pkcs8::Document> {
    Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| invalid())
}
fn sign(key: &Ed25519KeyPair, message: &[u8]) -> String {
    HEXLOWER.encode(key.sign(message).as_ref())
}
fn verify(key: &str, signature: &str, message: &[u8]) -> io::Result<()> {
    let public = HEXLOWER.decode(key.as_bytes()).map_err(|_| invalid())?;
    let sig = HEXLOWER
        .decode(signature.as_bytes())
        .map_err(|_| invalid())?;
    UnparsedPublicKey::new(&ED25519, public)
        .verify(message, &sig)
        .map_err(|_| invalid())
}
async fn read<T: DeserializeOwned>(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    let length = stream.read_u32().await? as usize;
    if length > MAX_FRAME {
        return Err(invalid());
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
async fn write(stream: &mut (impl AsyncWrite + Unpin), value: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > MAX_FRAME {
        return Err(invalid());
    }
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await
}
fn private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(path)?;
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "private_directory_required",
            ));
        }
    }
    #[cfg(windows)]
    fs::create_dir_all(path)?;
    Ok(())
}
fn publish_endpoint(dir: &Path, address: String, key: &Ed25519KeyPair) -> io::Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(
        &mut tmp,
        &Endpoint {
            address,
            key: HEXLOWER.encode(key.public_key().as_ref()),
        },
    )?;
    tmp.persist(dir.join("endpoint.json"))?;
    Ok(())
}

#[cfg(windows)]
fn current_user_sid() -> io::Result<String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, ERROR_INSUFFICIENT_BUFFER},
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
            TOKEN_USER,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    // TOKEN_USER requires pointer alignment. Its SID points into the same owned buffer.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut size = 0;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || size == 0 {
            CloseHandle(token);
            return Err(err);
        }
        let mut storage = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            storage.as_mut_ptr().cast(),
            size,
            &mut size,
        );
        let err = io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(err);
        }
        let sid = (*storage.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut string = std::ptr::null_mut();
        if ConvertSidToStringSidW(sid, &mut string) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0;
        while *string.add(len) != 0 {
            len += 1
        }
        let result =
            String::from_utf16(std::slice::from_raw_parts(string, len)).map_err(|_| invalid());
        LocalFree(string.cast());
        result
    }
}

#[cfg(windows)]
fn pipe(
    address: &str,
    first: bool,
) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SECURITY_ATTRIBUTES,
        },
    };
    let user = current_user_sid()?;
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;{user})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = std::ptr::null_mut();
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = tokio::net::windows::named_pipe::ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                address,
                (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
            );
        LocalFree(descriptor);
        result
    }
}

pub(crate) struct Listener {
    directory: std::path::PathBuf,
    task: std::sync::Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}
impl Listener {
    pub(crate) fn install(app: &tauri::AppHandle, directory: &Path, enabled: bool) {
        let task = if enabled {
            serve(app, directory).ok()
        } else {
            None
        };
        app.manage(Self {
            directory: directory.to_owned(),
            task: std::sync::Mutex::new(task),
        });
    }
    pub(crate) fn available(&self) -> bool {
        self.task.lock().unwrap().is_some()
    }
    pub(crate) fn configure(
        &self,
        app: &tauri::AppHandle,
        enabled: bool,
        save: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut task = self.task.lock().unwrap();
        let pending = if enabled && task.is_none() {
            Some(serve(app, &self.directory).map_err(|_| "cli_unavailable")?)
        } else {
            None
        };
        if let Err(e) = save() {
            if let Some(pending) = pending {
                pending.abort();
            }
            return Err(e);
        }
        if !enabled {
            if let Some(task) = task.take() {
                task.abort();
            }
        } else if pending.is_some() {
            *task = pending
        }
        Ok(())
    }
}
fn serve(
    app: &tauri::AppHandle,
    directory: &Path,
) -> io::Result<tauri::async_runtime::JoinHandle<()>> {
    let dir = directory.join("agent-cli");
    private_dir(&dir)?;
    let key = Arc::new(keypair(new_key()?.as_ref())?);
    let app = app.clone();
    let slots = Arc::new(tokio::sync::Semaphore::new(12));
    let observers = Arc::new(tokio::sync::Semaphore::new(128));
    let stopped = tokio_util::sync::CancellationToken::new();
    #[cfg(unix)]
    let (socket_dir, listener) = {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::Builder::new()
            .prefix("oriassh-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        let path = temp.path().join("cli.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        publish_endpoint(&dir, path.to_string_lossy().into_owned(), &key)?;
        (temp, listener)
    };
    #[cfg(windows)]
    let address = format!(r"\\.\pipe\OriaSSH-{}", Uuid::new_v4());
    #[cfg(windows)]
    let mut listener = {
        let runtime = tauri::async_runtime::handle();
        let _entered = runtime.inner().enter();
        pipe(&address, true)?
    };
    #[cfg(windows)]
    publish_endpoint(&dir, address.clone(), &key)?;
    Ok(tauri::async_runtime::spawn(async move {
        let _stop_observers = stopped.clone().drop_guard();
        #[cfg(unix)]
        let _socket_dir = socket_dir;
        #[cfg(unix)]
        let Ok(listener) = tokio::net::UnixListener::from_std(listener) else {
            return;
        };
        loop {
            let Ok(permit) = slots.clone().acquire_owned().await else {
                break;
            };
            #[cfg(unix)]
            let Ok((stream, _)) = listener.accept().await
            else {
                break;
            };
            #[cfg(windows)]
            let stream = {
                if listener.connect().await.is_err() {
                    break;
                }
                let Ok(next) = pipe(&address, false) else {
                    break;
                };
                std::mem::replace(&mut listener, next)
            };
            let app = app.clone();
            let key = key.clone();
            let observers = observers.clone();
            let stopped = stopped.clone();
            tokio::spawn(async move {
                let mut stream = stream;
                let result =
                    tokio::time::timeout(TIMEOUT, exchange(&mut stream, app, key, observers)).await;
                drop(permit);
                if let Ok(Ok(Some((mut activity, _slot)))) = result {
                    tokio::select! {
                        _ = stopped.cancelled() => (),
                        byte = stream.read_u8() => {
                            activity.outcome = byte.ok().and_then(|b| InvocationResult::ALL.get(b as usize).copied());
                        }
                    }
                }
            });
        }
    }))
}
async fn exchange(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    app: tauri::AppHandle,
    key: Arc<Ed25519KeyPair>,
    observers: Arc<tokio::sync::Semaphore>,
) -> io::Result<
    Option<(
        crate::app::agent::config_activity::Publishing,
        tokio::sync::OwnedSemaphorePermit,
    )>,
> {
    let client_nonce: String = read(&mut stream).await?;
    if Uuid::parse_str(&client_nonce).is_err() {
        return Err(invalid());
    }
    let nonce = Uuid::new_v4().to_string();
    write(
        &mut stream,
        &Challenge {
            signature: sign(
                &key,
                &serde_json::to_vec(&("server", &client_nonce, &nonce))?,
            ),
            nonce: nonce.clone(),
        },
    )
    .await?;
    let request: Request = read(&mut stream).await?;
    verify(
        &request.key,
        &request.signature,
        &serde_json::to_vec(&("client", &nonce, &request.body))?,
    )?;
    let mut observing = None;
    let body = if request.body["op"] == "observeInvocation" {
        let verb = request.body["verb"]
            .as_str()
            .ok_or_else(invalid)?
            .to_owned();
        if let Ok(slot) = observers.try_acquire_owned() {
            let resource = request.body["resource"]
                .as_str()
                .filter(|s| s.len() == 64)
                .map(str::to_owned);
            let owner = request.key.clone();
            observing = tokio::task::spawn_blocking(move || {
                crate::app::agent::config_activity::invocation(
                    &app,
                    &owner,
                    &verb,
                    resource.as_deref(),
                )
            })
            .await
            .map_err(io::Error::other)?
            .map(|guard| (guard, slot));
        }
        json!({"status":if observing.is_some() { "observing" } else { "unavailable" }})
    } else {
        let state = app.state::<Arc<crate::app::AppState>>().inner().clone();
        tokio::task::spawn_blocking(move || {
            crate::app::agent::dispatch(&state, &app, &request.key, request.body)
        })
        .await
        .map_err(io::Error::other)?
        .unwrap_or_else(|code| json!({"status":"error","code":code}))
    };
    let signature = sign(
        &key,
        &serde_json::to_vec(&("reply", &nonce, &request.signature, &body))?,
    );
    write(&mut stream, &Reply { body, signature }).await?;
    Ok(observing)
}

// Bind the pairing key to the Windows user even if a custom key directory inherits a wider ACL.
#[cfg(windows)]
fn windows_profile_blob(input: &[u8], protect: bool) -> io::Result<zeroize::Zeroizing<Vec<u8>>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    use zeroize::Zeroize;
    if input.is_empty() || input.len() > 65536 {
        return Err(invalid());
    }
    let source = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the output blob. Wipe it before returning the allocation to Windows.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &source,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &source,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = zeroize::Zeroizing::new(data.to_vec());
        data.zeroize();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

fn profile_key(dir: &Path, profile: &str, existing_only: bool) -> io::Result<Ed25519KeyPair> {
    if profile.is_empty()
        || profile.len() > 64
        || !profile
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(invalid());
    }
    let path = dir.join(format!("profile-{profile}.key"));
    if !path.exists() {
        if existing_only {
            return keypair(new_key()?.as_ref());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        let identity = new_key()?;
        #[cfg(windows)]
        {
            let protected = windows_profile_blob(identity.as_ref(), true)?;
            tmp.write_all(protected.as_slice())?;
        }
        #[cfg(unix)]
        tmp.write_all(identity.as_ref())?;
        tmp.as_file().sync_all()?;
        if let Err(e) = tmp.persist_noclobber(&path) {
            if e.error.kind() != io::ErrorKind::AlreadyExists {
                return Err(e.error);
            }
        }
    }
    let bytes = zeroize::Zeroizing::new(fs::read(path)?);
    #[cfg(windows)]
    let bytes = windows_profile_blob(&bytes, false)?;
    keypair(&bytes)
}
fn endpoint_error(error: io::Error) -> io::Error {
    io::Error::other(if error.kind() == io::ErrorKind::PermissionDenied {
        "desktop_access_denied"
    } else {
        "desktop_unavailable"
    })
}

/// The CLI owns only its pairing identity. SSH credentials stay inside the desktop application.
#[cfg(unix)]
type ClientStream = tokio::net::UnixStream;
#[cfg(windows)]
type ClientStream = tokio::net::windows::named_pipe::NamedPipeClient;

pub async fn client(profile: &str, body: Value) -> io::Result<Value> {
    connected_request(profile, body, false)
        .await
        .map(|(reply, _)| reply)
}

pub async fn observe(
    profile: &str,
    verb: &str,
    resource: Option<String>,
    offline: bool,
) -> Option<ClientStream> {
    let (reply, stream) = tokio::time::timeout(
        Duration::from_millis(350),
        connected_request(
            profile,
            json!({"op":"observeInvocation","verb":verb,"resource":resource}),
            offline,
        ),
    )
    .await
    .ok()?
    .ok()?;
    (reply["status"] == "observing").then_some(stream)
}

#[cfg(windows)]
async fn connect_pipe(address: &str) -> io::Result<ClientStream> {
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;
    let options = tokio::net::windows::named_pipe::ClientOptions::new();
    tokio::time::timeout(TIMEOUT, async {
        loop {
            match options.open(address) {
                Ok(stream) => return Ok(stream),
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(e) => return Err(endpoint_error(e)),
            }
        }
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "desktop_busy"))?
}

async fn connected_request(
    profile: &str,
    body: Value,
    existing_only: bool,
) -> io::Result<(Value, ClientStream)> {
    let directory = dirs::data_dir()
        .ok_or_else(invalid)?
        .join("com.oria-tunnel");
    #[cfg(debug_assertions)]
    let directory = std::env::var_os("ORIASSH_TEST_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or(directory);
    let dir = directory.join("agent-cli");
    let endpoint: Endpoint =
        serde_json::from_slice(&fs::read(dir.join("endpoint.json")).map_err(endpoint_error)?)?;
    private_dir(&dir)?;
    let key_dir = std::env::var_os("ORIASSH_AGENT_KEY_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| dir.join("profiles"));
    if !existing_only || key_dir.exists() {
        private_dir(&key_dir)?;
    }
    let key = profile_key(&key_dir, profile, existing_only)?;
    #[cfg(unix)]
    let mut stream = tokio::net::UnixStream::connect(endpoint.address)
        .await
        .map_err(endpoint_error)?;
    #[cfg(windows)]
    let mut stream = connect_pipe(&endpoint.address).await?;
    tokio::time::timeout(TIMEOUT, async {
        let nonce = Uuid::new_v4().to_string();
        write(&mut stream, &nonce).await?;
        let challenge: Challenge = read(&mut stream).await?;
        verify(
            &endpoint.key,
            &challenge.signature,
            &serde_json::to_vec(&("server", &nonce, &challenge.nonce))?,
        )?;
        let signature = sign(
            &key,
            &serde_json::to_vec(&("client", &challenge.nonce, &body))?,
        );
        write(
            &mut stream,
            &Request {
                key: HEXLOWER.encode(key.public_key().as_ref()),
                body,
                signature: signature.clone(),
            },
        )
        .await?;
        let reply: Reply = read(&mut stream).await?;
        verify(
            &endpoint.key,
            &reply.signature,
            &serde_json::to_vec(&("reply", &challenge.nonce, &signature, &reply.body))?,
        )?;
        Ok((reply.body, stream))
    })
    .await
    .map_err(|_| io::Error::other("timeout"))?
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[tokio::test]
    async fn busy_pipe_waits_for_the_next_listener() {
        let name = format!(r"\\.\pipe\OriaSSH-test-{}", Uuid::new_v4());
        let first = pipe(&name, true).unwrap();
        let _first_client = connect_pipe(&name).await.unwrap();
        first.connect().await.unwrap();
        let connect = connect_pipe(&name);
        tokio::pin!(connect);
        assert!(
            tokio::time::timeout(Duration::from_millis(25), &mut connect)
                .await
                .is_err()
        );
        let next = pipe(&name, false).unwrap();
        let _second_client = connect.await.unwrap();
        next.connect().await.unwrap();
    }
    #[tokio::test]
    async fn private_pipe_and_protected_profile_round_trip() {
        let name = format!(r"\\.\pipe\OriaSSH-test-{}", Uuid::new_v4());
        let mut server = pipe(&name, true).unwrap();
        let mut client = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(&name)
            .unwrap();
        server.connect().await.unwrap();
        write(&mut client, &"hello").await.unwrap();
        assert_eq!(read::<String>(&mut server).await.unwrap(), "hello");
        let key = new_key().unwrap();
        let protected = windows_profile_blob(key.as_ref(), true).unwrap();
        assert_ne!(protected.as_slice(), key.as_ref());
        assert_eq!(
            windows_profile_blob(&protected, false).unwrap().as_slice(),
            key.as_ref()
        );
    }
}

#[cfg(test)]
mod activity_tests {
    use super::{json, InvocationResult as Outcome};

    #[test]
    fn activity_reflects_the_receipt_even_when_the_cli_stops_waiting() {
        for (receipt, expected) in [
            (json!({"status":"ok"}), Outcome::Completed),
            (json!({"status":"completed"}), Outcome::Completed),
            (json!({"status":"error","code":"denied"}), Outcome::Denied),
            (
                json!({"status":"error","code":"invalid_arguments"}),
                Outcome::Failed,
            ),
            (json!({"status":"cancelled"}), Outcome::Cancelled),
            (
                json!({"status":"waiting_for_input","waitTimedOut":true}),
                Outcome::Input,
            ),
            (
                json!({"status":"waiting_for_approval","waitTimedOut":true}),
                Outcome::Approval,
            ),
            (
                json!({"status":"running","waitTimedOut":true}),
                Outcome::Waiting,
            ),
            (json!({"status":"unknown"}), Outcome::Unknown),
        ] {
            let outcome = Outcome::from_receipt(&receipt);
            assert_eq!(outcome, expected);
            assert_eq!(Outcome::ALL[outcome as usize], outcome);
        }
    }
}
