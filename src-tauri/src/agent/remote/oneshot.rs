//! Short-lived SSH sessions. Output stays in the requesting agent's in-memory receipt.
use super::*;
use crate::{
    app::sessions,
    commands::{quote_shell_word, Action},
    model::Runtime,
    service_control, tunnel,
};
use data_encoding::BASE64;
use russh_sftp::{
    client::{error::Error, RawSftpSession},
    protocol::{FileAttributes, OpenFlags, StatusCode},
};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FileOp {
    Read,
    List,
}

pub(super) fn visible(s: &str) -> bool {
    !s.chars().any(|c|c.is_control() || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
}
pub(super) fn valid_component(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && visible(name)
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\'])
}
pub(crate) fn valid_path(p: &str) -> bool {
    p == "/"
        || (p.len() <= 4096
            && visible(p)
            && p.strip_prefix('/').is_some_and(|rest| {
                rest.split('/')
                    .all(|s| !s.is_empty() && s != "." && s != ".." && s.len() <= 255)
            }))
}
pub(super) fn directory<'a>(
    agent: &'a Agent,
    host: &Host,
    hosts: &[Host],
    path: &str,
    write: bool,
) -> Result<&'a str, String> {
    if !valid_path(path) {
        return Err("invalid_path".into());
    }
    let contains = |root: &&String| {
        *root == "/"
            || *root == path
            || path
                .strip_prefix(root.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    };
    let workspace = project::safe(path)
        .then(|| directories(agent, hosts, host))
        .flatten();
    let scoped = current_roots(agent, hosts, host, write);
    if let Some(root) = scoped
        .into_iter()
        .chain(workspace)
        .flatten()
        .filter(contains)
        .max_by_key(|root| root.len())
    {
        return Ok(root);
    }
    let legacy = if agent.managed_policy() {
        agent.account_grant(host)
    } else {
        grant(agent, host)
    }
    .map(|g| if write { &g.write_roots } else { &g.roots });
    legacy
        .into_iter()
        .flatten()
        .find(contains)
        .map(|_| {
            if write {
                "write_scope_changed"
            } else {
                "read_scope_changed"
            }
        })
        .map_or(Err("denied".into()), |error| Err(error.into()))
}
// Match complete queries. Automatic queries use system binaries independently of the login PATH.
pub(super) fn diagnostic_program(argv: &[String]) -> Option<&'static str> {
    let (program, args) = argv.split_first()?;
    let arg = match args {
        [] => None,
        [arg] => Some(arg.as_str()),
        _ => return None,
    };
    match (program.as_str(), arg) {
        ("uname" | "/usr/bin/uname", None | Some("-s" | "-r" | "-m" | "-a")) => {
            Some("/usr/bin/uname")
        }
        ("id" | "/usr/bin/id", None | Some("-u" | "-un")) => Some("/usr/bin/id"),
        ("whoami" | "/usr/bin/whoami", None) => Some("/usr/bin/whoami"),
        ("cat" | "/bin/cat", Some("/etc/os-release")) => Some("/bin/cat"),
        _ => None,
    }
}

pub(in crate::app::agent) fn command_line(argv: &[String]) -> Result<String, String> {
    if argv.is_empty()
        || argv.len() > 64
        || argv[0].is_empty()
        || argv.iter().any(|v| !visible(v))
        || argv.iter().map(String::len).sum::<usize>() > 4096
    {
        return Err("invalid_command".into());
    }
    Ok(argv
        .iter()
        .map(|a| quote_shell_word(a))
        .collect::<Vec<_>>()
        .join(" "))
}

#[derive(Default)]
struct Capture {
    bytes: Vec<u8>,
    truncated: bool,
}
impl Capture {
    fn add(&mut self, data: &[u8]) {
        let count = data.len().min(24576 - self.bytes.len());
        self.bytes.extend_from_slice(&data[..count]);
        self.truncated |= count < data.len();
    }
    fn value(&self) -> Value {
        match std::str::from_utf8(&self.bytes) {
            Ok(s) => json!({"encoding":"utf8","data":s,"truncated":self.truncated}),
            Err(_) => {
                json!({"encoding":"base64","data":BASE64.encode(&self.bytes),"truncated":self.truncated})
            }
        }
    }
}

pub(super) fn service_output(manager: &crate::commands::Manager, id: &str) -> (Value, Value) {
    let mut streams = [Capture::default(), Capture::default()];
    let truncated = manager.visit_output(id, |stream, bytes| match stream {
        "stdout" => streams[0].add(bytes),
        "stderr" => streams[1].add(bytes),
        _ => {}
    });
    let [mut out, mut err] = streams;
    if truncated != Some(false) {
        out.truncated = true;
        err.truncated = true;
    }
    (out.value(), err.value())
}

async fn exec(
    connection: &tunnel::Connection,
    command: &str,
    valid: &sessions::Active,
    cancel: &CancellationToken,
    on_submit: impl Fn(),
) -> Result<(&'static str, Value), String> {
    let action = Action {
        id: String::new(),
        kind: "custom".into(),
        label: String::new(),
        command: command.to_owned(),
        timeout_secs: 60,
        success_codes: vec![0],
        confirm: false,
        mode: Default::default(),
        systemd_launch: None,
        service_port_variable: false,
        invocation: None,
    };
    let captured = std::sync::Mutex::new([Capture::default(), Capture::default()]);
    let outcome = service_control::channel(
        connection,
        &action,
        cancel,
        valid,
        |stream, bytes| {
            captured.lock().unwrap()[usize::from(stream == "stderr")].add(bytes);
        },
        (on_submit, || {}),
        true,
    )
    .await;
    let [out, err] = captured.into_inner().unwrap();
    let status = match outcome.phase {
        "succeeded" => "completed",
        "timedOut" | "cancelled"
            if outcome.submitted && outcome.code.is_none() && outcome.signal.is_none() =>
        {
            "unknown"
        }
        "timedOut" => "expired",
        "cancelled" => "cancelled",
        "unknown" => "unknown",
        _ => "error",
    };
    Ok((
        status,
        json!({"submitted":outcome.submitted,"exitCode":outcome.code,"exitSignal":outcome.signal,"code":outcome.error,"stdout":out.value(),"stderr":err.value()}),
    ))
}

const SFTP_READER: &str = include_str!("scoped_sftp.py");
pub(super) fn reader_command(root: &str, path: &str, kind: FileOp, offset: u64) -> String {
    let selection =
        serde_json::to_vec(&(root, path, kind == FileOp::List, offset)).expect("file selection");
    format!(
        "/usr/bin/python3 -I -S -c {} {}",
        quote_shell_word(SFTP_READER),
        quote_shell_word(&BASE64.encode(&selection))
    )
}
fn eof(e: &Error) -> bool {
    matches!(e,Error::Status(s) if s.status_code==StatusCode::Eof)
}
async fn file(
    connection: &tunnel::Connection,
    root: &str,
    path: &str,
    kind: FileOp,
    offset: u64,
    valid: &sessions::Active,
) -> Result<(&'static str, Value), String> {
    let channel = connection
        .open_session()
        .await
        .map_err(|_| "channel_failed")?;
    if !valid() {
        return Err("denied".into());
    }
    channel
        .exec(true, reader_command(root, path, kind, offset))
        .await
        .map_err(|_| "scoped_sftp_unavailable")?;
    let s = RawSftpSession::new_with_config(
        channel.into_stream(),
        russh_sftp::client::Config {
            max_packet_len: 131072,
            ..Default::default()
        },
    );
    s.set_timeout(15);
    s.init().await.map_err(|_| "scoped_sftp_unavailable")?;
    if !valid() {
        return Err("denied".into());
    }
    let result = match kind {
        FileOp::Read => {
            let h = s
                .open("item", OpenFlags::READ, FileAttributes::empty())
                .await
                .map_err(|_| "file_unavailable")?
                .handle;
            let size = s
                .fstat(h.as_slice())
                .await
                .map_err(|_| "read_failed")?
                .attrs
                .size
                .ok_or("read_failed")?;
            let bytes = match s.read(h.as_slice(), offset, 32768).await {
                Ok(data) if data.data.len() <= 32768 => data.data,
                Err(e) if eof(&e) => vec![],
                _ => return Err("read_failed".into()),
            };
            s.close(h).await.map_err(|_| "read_failed")?;
            let next = offset.saturating_add(bytes.len() as u64);
            json!({"encoding":"base64","data":BASE64.encode(&bytes),"offset":offset,"size":size,"nextOffset":(!bytes.is_empty() && next<size).then_some(next)})
        }
        FileOp::List => {
            let h = s
                .opendir("item")
                .await
                .map_err(|_| "directory_unavailable")?
                .handle;
            let names = match s.readdir(h.as_slice()).await {
                Ok(page) if page.files.len() <= 64 => page
                    .files
                    .into_iter()
                    .map(|f| f.filename)
                    .collect::<Vec<_>>(),
                Err(e) if eof(&e) => vec![],
                _ => return Err("list_failed".into()),
            };
            s.close(h).await.map_err(|_| "list_failed")?;
            if names
                .iter()
                .any(|n| n.is_empty() || n.len() > 255 || n.contains('/') || n == "." || n == "..")
            {
                return Err("list_failed".into());
            }
            json!({"names":names,"offset":offset,"nextOffset":(names.len()==64).then_some(offset+64)})
        }
    };
    Ok(("completed", result))
}

async fn connect_route(
    state: &Arc<AppState>,
    app: &tauri::AppHandle,
    lease: &Lease,
    resolved: &Resolved,
    route: &[Host],
    (secrets, remember): (&BTreeMap<String, String>, &[String]),
    valid: &sessions::Active,
) -> Result<Option<tunnel::Connection>, String> {
    let (hops, observer) = sessions::credentials(
        state.clone(),
        app.clone(),
        route,
        secrets,
        remember,
        valid.clone(),
    )
    .map_err(|_| "credentials_unavailable".to_string())?;
    let resource = format!("agent:{}", lease.attempt_id);
    let prompt = sessions::prompt(state.clone(), resource.clone(), valid.clone(), {
        let state = state.clone();
        let app = app.clone();
        let lease = lease.clone();
        let resource = resource.clone();
        Arc::new(move |endpoint, fingerprint| {
            update(
                &state,
                &app,
                &lease,
                "waiting_for_trust",
                Value::Null,
                Some(
                    json!({"nonce":new_id(),"resource":resource,"run":resource,"fingerprint":fingerprint,"endpoint":endpoint}),
                ),
            )
        })
    });
    let notify: tunnel::Notify = Arc::new(|_| {});
    let runtime = Arc::new(std::sync::Mutex::new(Runtime::default()));
    let connection = tunnel::connect(
        hops,
        None,
        &lease.cancel,
        &notify,
        prompt,
        &runtime,
        Some(observer),
    )
    .await;
    match connection {
        Err(f) if f.kind == FailureKind::Authentication => {
            let mut seen = BTreeSet::new();
            let hosts = resolved
                .route
                .iter()
                .chain(&resolved.source_route)
                .filter(|h| seen.insert(h.id.clone()))
                .filter(|h| {
                    h.auth_method != AuthMethod::Agent
                        && (f.auth_host_id.as_ref().is_none_or(|id| id == &h.id)
                            || secrets.contains_key(&h.id))
                })
                .cloned()
                .collect::<Vec<_>>();
            if hosts.is_empty() {
                return Err("authentication".into());
            }
            auth_prompt(state, app, lease, hosts);
            Ok(None)
        }
        Ok(Some(conn)) => Ok(Some(conn)),
        Ok(None) => Err("cancelled".into()),
        Err(f) => Err(match f.kind {
            FailureKind::HostKey => "host_key",
            FailureKind::Timeout => "connection_timeout",
            _ => "connection_failed",
        }
        .into()),
    }
}

pub(super) async fn run(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: Lease,
    resolved: Resolved,
    secrets: BTreeMap<String, String>,
    remember: Vec<String>,
) {
    let valid: sessions::Active = {
        let state = state.clone();
        let lease = lease.clone();
        Arc::new(move || state.allow_launch().is_ok() && lease.valid(&state))
    };
    let attempt = async {
        let connect = |route| {
            connect_route(
                &state,
                &app,
                &lease,
                &resolved,
                route,
                (&secrets, &remember),
                &valid,
            )
        };
        let Some(conn) = connect(&resolved.route).await? else {
            return Ok(None);
        };
        if !valid() {
            return Err("denied".into());
        }
        if matches!(
            &lease.scope.target,
            Target::Transfer { .. } | Target::Relay { .. }
        ) {
            let source_conn = if resolved.source_route.is_empty() {
                None
            } else {
                let Some(source) = connect(&resolved.source_route).await? else {
                    return Ok(None);
                };
                Some(source)
            };
            super::transfer::start(&state, &app, &lease, &resolved, conn, source_conn).await?;
            return Ok(None);
        }
        if let Target::Project { spec, .. } = &lease.scope.target {
            super::project::start(
                state.clone(),
                app.clone(),
                lease.clone(),
                spec.clone(),
                conn,
            )
            .await?;
            return Ok(None);
        }
        if matches!(lease.scope.target, Target::Pty { .. })
            || resolved.summary["runtime"]["resource"]["terminal"] == true
        {
            super::pty::start(state.clone(), app.clone(), lease.clone(), &resolved, conn).await?;
            return Ok(None);
        }
        let detail = match &lease.scope.target {
            Target::Exec { host, .. } => Some((
                "exec",
                host,
                json!({"argv":resolved.summary["runtime"]["resource"]["argv"]}),
            )),
            Target::Write { host, path, .. } => Some(("file write", host, json!({"path":path}))),
            Target::File {
                host, path, kind, ..
            } => Some((
                if matches!(kind, FileOp::List) {
                    "file list"
                } else {
                    "file read"
                },
                host,
                json!({"path":path}),
            )),
            _ => None,
        };
        let _activity = detail.and_then(|(verb, host, detail)| {
            super::super::config_activity::remote_call(
                &state,
                &app,
                &lease.owner,
                verb,
                host,
                detail,
            )
        });
        let result = match &lease.scope.target {
            Target::HostTest { .. } => {
                let route: Vec<_> = resolved.route.iter().map(|hop|
                    json!({"hostId":hop.id,"address":hop.address,"port":hop.port,"user":hop.user,"loginId":hop.login_id()})
                ).collect();
                Ok(("completed", json!({"phase":"connected","route":route})))
            }
            Target::FileMutation {
                path, rename_to, ..
            } => {
                super::write::mutate(
                    &conn,
                    &resolved.revision,
                    path,
                    rename_to.as_deref(),
                    &valid,
                    || begin_write_commit(&state, &app, &lease),
                )
                .await
            }
            Target::Exec { .. } => {
                let command = resolved.summary["runtime"]["resource"]["command"]
                    .as_str()
                    .ok_or("invalid_command")?;
                exec(&conn, command, &valid, &lease.cancel, || {
                    update(
                        &state,
                        &app,
                        &lease,
                        "running",
                        json!({"submitted":true}),
                        None,
                    )
                })
                .await
            }
            Target::Write { path, upload, .. } => {
                super::write::send(&conn, &resolved.revision, path, upload, &valid, || {
                    begin_write_commit(&state, &app, &lease)
                })
                .await
            }
            Target::File {
                path, kind, offset, ..
            } => tokio::time::timeout(
                Duration::from_secs(30),
                file(&conn, &resolved.revision, path, *kind, *offset, &valid),
            )
            .await
            .map_err(|_| "read_timeout")?,
            _ => return Err("invalid_operation".into()),
        };
        conn.close().await;
        result.map(Some)
    };
    tokio::pin!(attempt);
    let deadline = tokio::time::sleep(TTL + Duration::from_secs(65));
    tokio::pin!(deadline);
    let result = loop {
        tokio::select! {biased;
            _=lease.cancel.cancelled()=>{
                if matches!(lease.scope.target,Target::Exec{..}){let _=tokio::time::timeout(Duration::from_secs(3),&mut attempt).await;}
                break Err("cancelled".into());
            },
            out=&mut attempt=>break out,
            _=&mut deadline=>break Err("expired".into()),
            _=tokio::time::sleep(Duration::from_millis(200))=>{
                if !valid(){break Err("denied".into());}
                let req=state.agent_requests.lock().unwrap();
                if req.entries.get(&lease.id).is_some_and(|e|matches!(&e.work,Work::Remote(j) if j.prompt.is_some() && e.when.elapsed()>=TTL)){break Err("expired".into());}
            }
        }
    };
    state
        .trust
        .lock()
        .unwrap()
        .remove(&format!("agent:{}", lease.attempt_id));
    if !valid() {
        finish(&state, &app, &lease, "denied", Value::Null);
        return;
    }
    match result {
        Ok(Some((status, data))) => finish(&state, &app, &lease, status, data),
        Ok(None) => {}
        Err(code) => finish(
            &state,
            &app,
            &lease,
            match code.as_str() {
                "expired" => "expired",
                "cancelled" => "cancelled",
                _ => "error",
            },
            json!({"code":code}),
        ),
    }
}
