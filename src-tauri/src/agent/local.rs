//! Local Agent requests use the same approval and receipt lifecycle as SSH operations.
use super::*;
use data_encoding::{BASE64, HEXLOWER};
use std::{
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::Manager;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::sync::CancellationToken;

mod files;
pub(crate) use files::{opened_file_identity, publish_skill_update, remove_unchanged_file};
#[cfg(windows)]
mod windows_process;

const MAX_BODY: usize = 256 * 1024;
const MAX_OUTPUT: usize = 24 * 1024;
const COMMAND_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, PartialEq)]
pub(super) struct Upload {
    bytes: Arc<Vec<u8>>,
    hash: String,
    expected: Option<String>,
}
impl Upload {
    pub(super) fn from_encoded(data: String, expected: Option<String>) -> Result<Self, String> {
        if data.len() > MAX_BODY.div_ceil(3) * 4 {
            return Err("input_too_large".into());
        }
        if expected.as_ref().is_some_and(|version| {
            version.len() != 64
                || !version
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return Err("invalid_version".into());
        }
        let bytes = BASE64.decode(data.as_bytes()).map_err(|_| "invalid_data")?;
        if bytes.len() > MAX_BODY {
            return Err("input_too_large".into());
        }
        let hash = HEXLOWER.encode(&Sha256::digest(&bytes));
        Ok(Self {
            bytes: Arc::new(bytes),
            expected,
            hash,
        })
    }
}

#[derive(Clone, PartialEq)]
pub(super) enum Target {
    Exec {
        argv: Vec<String>,
        cwd: Option<PathBuf>,
    },
    File {
        path: PathBuf,
        kind: remote::FileOp,
        offset: u64,
    },
    Write {
        path: PathBuf,
        upload: Upload,
    },
    Mutation {
        path: PathBuf,
        rename_to: Option<String>,
    },
    Delete {
        paths: Vec<PathBuf>,
    },
    Terminal(super::local_terminal::Target),
}

fn component(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|name| {
        !name.is_empty()
            && name.len() <= 255
            && !name.chars().any(char::is_control)
            && crate::files::fs::local_name_ok(name)
    })
}

fn path_ok(path: &Path) -> bool {
    path.is_absolute()
        && path.as_os_str().len() <= 4096
        && path.components().all(|part| match part {
            Component::RootDir => true,
            #[cfg(windows)]
            Component::Prefix(prefix) => matches!(
                prefix.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
            ),
            Component::Normal(name) => component(name),
            _ => false,
        })
}

pub(super) fn directory_root(path: &Path) -> Result<PathBuf, String> {
    if !path_ok(path) {
        return Err("invalid_directory".into());
    }
    let root = path.canonicalize().map_err(|_| "invalid_directory")?;
    if !path_ok(&root) || !root.is_dir() {
        return Err("invalid_directory".into());
    }
    Ok(root)
}

pub(super) fn executable_path(path: &Path) -> bool {
    path_ok(path)
        && (!cfg!(windows)
            || path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
}

fn diagnostic(argv: &[String]) -> Option<PathBuf> {
    let (program, args) = argv.split_first()?;
    #[cfg(unix)]
    {
        let known = match (program.as_str(), args) {
            ("uname" | "/usr/bin/uname", []) => "/usr/bin/uname",
            ("uname" | "/usr/bin/uname", [arg])
                if matches!(arg.as_str(), "-s" | "-r" | "-m" | "-a") =>
            {
                "/usr/bin/uname"
            }
            ("id" | "/usr/bin/id", []) => "/usr/bin/id",
            ("id" | "/usr/bin/id", [arg]) if matches!(arg.as_str(), "-u" | "-un") => "/usr/bin/id",
            ("whoami" | "/usr/bin/whoami", []) => "/usr/bin/whoami",
            _ => return None,
        };
        Some(PathBuf::from(known))
    }
    #[cfg(windows)]
    {
        let whoami = PathBuf::from(std::env::var_os("SystemRoot")?)
            .join("System32")
            .join("whoami.exe");
        (path_ok(&whoami)
            && args.is_empty()
            && (matches!(
                program.to_ascii_lowercase().as_str(),
                "whoami" | "whoami.exe"
            ) || windows_disk_path(Path::new(program)) == windows_disk_path(&whoami)))
        .then_some(whoami)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (program, args);
        None
    }
}

impl Target {
    fn cap(&self, agent: &Agent) -> Capability {
        match self {
            Self::Exec { argv, cwd: None } if diagnostic(argv).is_some() => Capability::Query,
            Self::Exec { argv, cwd: None } if agent.local_fixed_commands.contains(argv) => {
                Capability::Exec
            }
            Self::Exec { .. } => Capability::ExecRisk,
            Self::File { .. } => Capability::FileRead,
            Self::Write { .. } | Self::Mutation { .. } => Capability::FileWrite,
            Self::Delete { .. } => Capability::FileDelete,
            Self::Terminal(target) => target.cap(),
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Exec { .. } => "exec",
            Self::Terminal(_) => "terminal",
            _ => "file",
        }
    }

    fn detail(&self) -> Result<Value, String> {
        let mut value = match self {
            Self::Exec { argv, cwd } => {
                let command = remote::command_line(argv)?;
                if diagnostic(argv).is_none() && !executable_path(Path::new(&argv[0]))
                    || cwd.as_deref().is_some_and(|path| !path_ok(path))
                {
                    return Err("invalid_command".into());
                }
                json!({"command":command,"argv":argv,"cwd":cwd})
            }
            Self::File { path, kind, offset } => {
                if *offset > i64::MAX as u64 || *kind == remote::FileOp::List && *offset > 1_000_000
                {
                    return Err("invalid_offset".into());
                }
                json!({"path":path,"kindOfFileOp":kind,"offset":offset})
            }
            Self::Write { path, upload } => {
                json!({"path":path,"size":upload.bytes.len(),"sha256":upload.hash,"expected":upload.expected})
            }
            Self::Mutation { path, rename_to } => {
                if rename_to.as_ref().is_some_and(|name| {
                    !component(std::ffi::OsStr::new(name))
                        || path.file_name() == Some(std::ffi::OsStr::new(name))
                }) {
                    return Err("invalid_path".into());
                }
                json!({"path":path,"renameTo":rename_to,"fileMutation":if rename_to.is_some() {"rename"} else {"mkdir"}})
            }
            Self::Delete { paths } => {
                if paths.is_empty()
                    || paths.len() > 32
                    || paths.iter().collect::<BTreeSet<_>>().len() != paths.len()
                {
                    return Err("invalid_paths".into());
                }
                json!({"paths":paths,"path":paths[0]})
            }
            Self::Terminal(target) => target.detail(),
        };
        value["localTarget"] = json!(true);
        Ok(value)
    }

    fn paths(&self) -> Vec<&Path> {
        match self {
            Self::File { path, .. } | Self::Write { path, .. } | Self::Mutation { path, .. } => {
                vec![path]
            }
            Self::Delete { paths } => paths.iter().map(PathBuf::as_path).collect(),
            _ => vec![],
        }
    }

    fn files_change(&self) -> bool {
        matches!(
            self,
            Self::Write { .. } | Self::Mutation { .. } | Self::Delete { .. }
        )
    }

    fn expected_nodes(&self) -> Result<Vec<files::Node>, String> {
        match self {
            Self::File { path, kind, .. } => Ok(vec![files::node(
                path,
                Some(*kind == remote::FileOp::List),
            )?]),
            Self::Write { path, .. } => Ok(vec![files::optional_node(path, Some(false))?]),
            Self::Mutation {
                path,
                rename_to: Some(_),
            } => Ok(vec![files::node(path, None)?]),
            Self::Mutation {
                path,
                rename_to: None,
            } => Ok(vec![files::optional_node(path, None)?]),
            Self::Delete { paths } => paths.iter().map(|path| files::node(path, None)).collect(),
            _ => Ok(vec![]),
        }
    }
}

fn canonical_location(path: &Path) -> std::io::Result<PathBuf> {
    // The key directory and a download destination can be configured before
    // they exist. Resolve the nearest existing ancestor, keeping the suffix.
    let absolute = std::path::absolute(path)?;
    for parent in absolute.ancestors() {
        match parent.canonicalize() {
            Ok(existing) => {
                let suffix = absolute.strip_prefix(parent).expect("ancestor");
                return Ok(if suffix.as_os_str().is_empty() {
                    existing
                } else {
                    existing.join(suffix)
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::NotFound.into())
}

fn protected_roots(workspace: &Path, keys: Option<PathBuf>) -> Result<Vec<PathBuf>, String> {
    std::iter::once(workspace.to_owned())
        .chain(keys)
        .map(|p| canonical_location(&p).map_err(|_| "invalid_workspace".into()))
        .collect()
}

fn normalized_protected(state: &AppState) -> Result<Vec<PathBuf>, String> {
    protected_roots(
        state.path.parent().ok_or("invalid_workspace")?,
        std::env::var_os("ORIASSH_AGENT_KEY_DIR").map(PathBuf::from),
    )
}

#[cfg(windows)]
fn windows_disk_path(path: &Path) -> PathBuf {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return path.to_owned();
    };
    let drive = match prefix.kind() {
        std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => letter,
        _ => return path.to_owned(),
    };
    let mut normalized = PathBuf::from(format!("{}:\\", (drive as char).to_ascii_uppercase()));
    for part in parts {
        if let Component::Normal(name) = part {
            normalized.push(name);
        }
    }
    normalized
}

#[cfg(windows)]
fn same_windows_spelling(left: &Path, right: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
    let left = windows_disk_path(left);
    let right = windows_disk_path(right);
    if left == right {
        return true;
    }
    let left: Vec<_> = left.as_os_str().encode_wide().collect();
    let right: Vec<_> = right.as_os_str().encode_wide().collect();
    unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            left.len() as i32,
            right.as_ptr(),
            right.len() as i32,
            1,
        ) == CSTR_EQUAL
    }
}

fn path_within(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    return windows_disk_path(path).starts_with(windows_disk_path(root));
    #[cfg(not(windows))]
    return path.starts_with(root);
}

fn private_component(path: &Path) -> bool {
    path.components().any(|segment| {
        matches!(segment,
            Component::Normal(name) if name.to_str().is_some_and(|name| {
                [".ssh", ".gnupg", ".aws", ".codex", ".agents"].iter()
                    .any(|private| name.eq_ignore_ascii_case(private))
            })
        )
    })
}

fn protected_path(path: &Path, protected: &[PathBuf], includes_children: bool) -> bool {
    fn within(path: &Path, root: &Path) -> bool {
        if path_within(path, root) {
            return true;
        }
        #[cfg(windows)]
        {
            // A configured directory or a download leaf may not exist yet.
            // Compare its unresolved suffix conservatively, while respecting
            // distinct existing directories on case-sensitive volumes.
            let root = windows_disk_path(root);
            let path = windows_disk_path(path);
            let Some(extra) = path
                .components()
                .count()
                .checked_sub(root.components().count())
            else {
                return false;
            };
            let Some(prefix) = path.ancestors().nth(extra) else {
                return false;
            };
            if same_windows_spelling(prefix, &root) {
                for (a, b) in prefix.ancestors().zip(root.ancestors()) {
                    if a == b {
                        return true;
                    }
                    if let (Ok(a), Ok(b)) = (a.canonicalize(), b.canonicalize()) {
                        return a == b;
                    }
                }
                return true;
            }
        }
        false
    }
    protected
        .iter()
        .any(|deny| within(path, deny) || includes_children && within(deny, path))
}

pub(super) fn protected_transfer(state: &AppState, selected: &Path) -> Result<bool, String> {
    // Downloads may create the final component. Resolve existing entries so
    // both directions compare the same on-disk spelling as the protected roots.
    let protected = normalized_protected(state)?;
    let actual = canonical_location(selected).map_err(|_| "invalid_transfer_path")?;
    Ok(protected_path(selected, &protected, true) || protected_path(&actual, &protected, true))
}

fn scoped_path(agent: &Agent, path: &Path, protected: &[PathBuf], mutation: bool) -> bool {
    path_ok(path)
        && !private_component(path)
        && !protected_path(path, protected, mutation)
        && agent
            .local_directories
            .iter()
            .any(|root| path_within(path, root) && (!mutation || !path_within(root, path)))
}

#[derive(Clone)]
pub(super) struct Receipt {
    pub(super) cap: Capability,
    mode: Mode,
    related: Option<(Capability, Mode)>,
    owner: String,
    paths: Vec<PathBuf>,
    protected: Vec<PathBuf>,
    mutation: bool,
    fixed_argv: Option<Vec<String>>,
    terminal_source: Option<(String, String)>,
}
impl Receipt {
    pub(super) fn terminal_source_valid(&self, state: &AppState) -> bool {
        self.terminal_source
            .as_ref()
            .is_none_or(|(session, client)| {
                state
                    .terminals
                    .agent_read_context(session, &self.owner)
                    .is_some_and(|(pane, route, actual)| {
                        pane.local && route == "local" && actual.as_deref() == Some(client.as_str())
                    })
            })
    }

    pub(super) fn valid(&self, cfg: &Config, owner: &str) -> bool {
        cfg.agent_access.enabled
            && owner == self.owner
            && cfg.agent_access.agents.get(owner).is_some_and(|agent| {
                agent.local_mode(self.cap) == self.mode
                    && self
                        .related
                        .is_none_or(|(cap, mode)| agent.local_mode(cap) == mode)
                    && self
                        .fixed_argv
                        .as_ref()
                        .is_none_or(|argv| agent.local_fixed_commands.contains(argv))
                    && self
                        .paths
                        .iter()
                        .all(|path| scoped_path(agent, path, &self.protected, self.mutation))
            })
    }
}

#[derive(Clone)]
pub(super) struct Lease {
    pub(super) owner: String,
    pub(super) id: String,
    pub(super) cancel: CancellationToken,
    submitted: Arc<AtomicBool>,
    receipt: Receipt,
}
impl Lease {
    pub(super) fn valid(&self, state: &AppState) -> bool {
        !self.cancel.is_cancelled()
            && state.allow_launch().is_ok()
            && self
                .receipt
                .valid(&state.config.lock().unwrap(), &self.owner)
    }

    fn commit<T>(
        &self,
        state: &AppState,
        action: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        state.allow_launch()?;
        let config = state.config.lock().unwrap();
        if self.cancel.is_cancelled() || !self.receipt.valid(&config, &self.owner) {
            return Err("scope_changed".into());
        }
        self.submitted.store(true, Ordering::Release);
        if self.cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        action()
    }
}

pub(super) struct Job {
    pub(super) target: Target,
    pub(super) summary: Value,
    pub(super) phase: &'static str,
    pub(super) result: Value,
    pub(super) cancel: CancellationToken,
    submitted: Arc<AtomicBool>,
    receipt: Receipt,
    nodes: Vec<files::Node>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl Job {
    pub(super) fn valid(&self, cfg: &Config, owner: &str) -> bool {
        !self.cancel.is_cancelled() && self.receipt.valid(cfg, owner)
    }

    pub(super) fn lease(&self, id: &str, owner: &str) -> Lease {
        Lease {
            owner: owner.into(),
            id: id.into(),
            cancel: self.cancel.clone(),
            submitted: self.submitted.clone(),
            receipt: self.receipt.clone(),
        }
    }

    pub(super) fn receipt(&self) -> Option<Receipt> {
        Some(self.receipt.clone())
    }

    pub(super) fn cancel_result(&self) -> Value {
        if self.submitted.load(Ordering::Acquire) || self.result["submitted"] == true {
            json!({"submitted":true,"outcome":"unknown"})
        } else {
            Value::Null
        }
    }

    pub(super) fn operation_kind(&self) -> &'static str {
        self.target.kind()
    }

    pub(super) fn pending(&self, id: &str, agent: &Agent) -> Value {
        json!({"kind":"approval","id":id,"name":agent.name,"summary":self.summary,"canRemember":false})
    }

    pub(super) fn activity(&self) -> Option<Value> {
        matches!(self.phase, "starting" | "running")
            .then(|| json!({"phase":self.phase,"summary":self.summary}))
    }

    pub(super) fn status(&self, id: &str) -> Value {
        let mut reply = json!({"status":self.phase,"operationId":id});
        if self.phase == "waiting_for_approval" {
            reply["nextAction"] = json!("request_desktop_approval");
            reply["decision"] = self.summary["runtime"]["decision"].clone();
        }
        if !self.result.is_null() {
            reply["result"] = self.result.clone();
        }
        reply
    }

    fn verify_target(&self) -> Result<(), String> {
        if self.target.expected_nodes()? != self.nodes {
            return Err("scope_changed".into());
        }
        Ok(())
    }

    pub(super) fn approve(
        &mut self,
        _state: &AppState,
        cfg: &Config,
        owner: &str,
        decision: Decision,
    ) -> Result<(), String> {
        if !matches!(decision, Decision::Once) {
            return Err("once_required".into());
        }
        if !self.valid(cfg, owner) {
            return Err("scope_changed".into());
        }
        self.verify_target()?;
        self.phase = "starting";
        Ok(())
    }
}

pub(super) fn request(
    state: &AppState,
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    target: Target,
) -> Result<Value, String> {
    let agent = cfg.agent_access.agents.get(owner).ok_or("denied")?;
    let cap = target.cap(agent);
    let cap_mode = agent.local_mode(cap);
    let related = match &target {
        Target::Terminal(target) => target.related_cap().map(|cap| (cap, agent.local_mode(cap))),
        _ => None,
    };
    let mode = cap_mode.min(related.map_or(Mode::Allow, |(_, mode)| mode));
    if mode == Mode::Deny {
        return Err("denied".into());
    }
    #[cfg(windows)]
    let target = {
        let mut target = target;
        let resolve = |path: &mut PathBuf| -> Result<(), String> {
            // This inexpensive permission precheck only permits resolution.
            // The receipt checks the returned physical spelling case-sensitively.
            if !path_ok(path)
                || private_component(path)
                || !agent
                    .local_directories
                    .iter()
                    .any(|root| path.ancestors().any(|p| same_windows_spelling(p, root)))
            {
                return Err("directory_required".into());
            }
            let resolved = files::resolve_spelling(path)?;
            if windows_disk_path(path) != windows_disk_path(&resolved) {
                *path = resolved;
            }
            Ok(())
        };
        match &mut target {
            Target::File { path, .. }
            | Target::Write { path, .. }
            | Target::Mutation { path, .. } => resolve(path)?,
            Target::Delete { paths } => {
                if paths.len() > 32 {
                    return Err("invalid_paths".into());
                }
                for path in paths {
                    resolve(path)?;
                }
            }
            _ => {}
        }
        target
    };
    let resource = target.detail()?;
    let paths: Vec<_> = target.paths().into_iter().map(Path::to_owned).collect();
    let protected = if paths.is_empty() {
        Vec::new()
    } else {
        normalized_protected(state)?
    };
    let receipt = Receipt {
        cap,
        mode: cap_mode,
        related,
        owner: owner.into(),
        paths,
        protected,
        mutation: target.files_change(),
        terminal_source: match &target {
            Target::Terminal(
                super::local_terminal::Target::Read {
                    session, client, ..
                }
                | super::local_terminal::Target::History {
                    session, client, ..
                },
            ) => Some((session.clone(), client.clone())),
            _ => None,
        },
        fixed_argv: match &target {
            Target::Exec { argv, .. } if cap == Capability::Exec => Some(argv.clone()),
            _ => None,
        },
    };
    if !receipt.valid(cfg, owner) {
        return Err("directory_required".into());
    }
    if let Target::Mutation {
        path,
        rename_to: Some(name),
    } = &target
    {
        if !scoped_path(agent, &path.with_file_name(name), &receipt.protected, true) {
            return Err("directory_required".into());
        }
    }
    if let Target::Terminal(target) = &target {
        target.validate_locked(state, req, cfg, owner)?;
    }
    let nodes = target.expected_nodes()?;
    let summary = json!({
        "target":{"localTarget":true,"name":"This computer"}, "sharedHosts":[], "changes":{},
        "runtime":{"cap":cap, "resource":resource,"route":[],
            "decision":{"reason":if mode == Mode::Ask {"policy_requires_approval"} else {"allowed"},"rule":"local"}}
    });
    let waiting = mode == Mode::Ask;
    if waiting {
        if let Some((id, _)) = req.entries.iter().find(|(_, entry)| {
            entry.owner == owner
                && entry.waiting
                && matches!(&entry.work,Work::Local(job)
                if job.target == target && job.nodes == nodes && job.valid(cfg,owner))
        }) {
            return Ok(json!({"status":"waiting_for_approval","operationId":id}));
        }
    }
    let phase = if waiting {
        "waiting_for_approval"
    } else {
        "starting"
    };
    let job = Job {
        target,
        summary,
        phase,
        result: Value::Null,
        cancel: CancellationToken::new(),
        submitted: Arc::new(AtomicBool::new(false)),
        receipt,
        nodes,
    };
    let id = req.insert(owner, Work::Local(Box::new(job)), waiting)?;
    Ok(json!({"status":phase,"operationId":id,"notify":true}))
}

pub(super) fn schedule(app: &tauri::AppHandle, id: &str) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let app = app.clone();
    let id = id.to_owned();
    tauri::async_runtime::spawn(launch(state, app, id));
}

pub(super) async fn launch(state: Arc<AppState>, app: tauri::AppHandle, id: String) {
    let (target, nodes, lease) = {
        let mut requests = state.agent_requests.lock().unwrap();
        let Some(entry) = requests.entries.get_mut(&id) else {
            return;
        };
        let Work::Local(job) = &mut entry.work else {
            return;
        };
        if job.phase != "starting" {
            return;
        }
        let lease = job.lease(&id, &entry.owner);
        if !lease.valid(&state) || job.verify_target().is_err() {
            entry.finish(json!({"status":"error","code":"scope_changed","operationId":id}));
            drop(requests);
            changed(&app);
            return;
        }
        job.phase = "running";
        (job.target.clone(), job.nodes.clone(), lease)
    };
    changed(&app);
    let outcome = match &target {
        Target::Exec { argv, cwd } => {
            exec(&state, &lease, argv, cwd.as_deref(), COMMAND_LIMIT).await
        }
        Target::Terminal(target) => match target.validate(&state, &lease.owner) {
            Ok(()) => {
                target
                    .execute(state.clone(), app.clone(), lease.clone())
                    .await
            }
            Err(error) => Err(error),
        },
        _ => {
            let worker_state = state.clone();
            let lease = lease.clone();
            tokio::task::spawn_blocking(move || {
                files::execute(&worker_state, &lease, target, nodes)
            })
            .await
            .unwrap_or_else(|_| Err("local_operation_failed".into()))
        }
    };
    let (phase, result) = outcome.unwrap_or_else(|code| ("error", json!({"code":code})));
    {
        let mut requests = state.agent_requests.lock().unwrap();
        let Some(entry) = requests.entries.get_mut(&id) else {
            return;
        };
        let Work::Local(job) = &mut entry.work else {
            return;
        };
        if job.cancel.is_cancelled() {
            let result = job.cancel_result();
            entry.finish(json!({"status":"cancelled","operationId":id,"result":result}));
        } else if !lease.valid(&state) {
            let result = job.cancel_result();
            entry.finish(
                json!({"status":"error","code":"scope_changed","operationId":id,"result":result}),
            );
        } else if phase == "ready" {
            job.phase = phase;
            job.result = result;
        } else {
            let mut reply = json!({"status":phase,"operationId":id,"result":result});
            if let Some(code) = result.get("code") {
                reply["code"] = code.clone();
            }
            entry.finish(reply);
        }
    }
    changed(&app);
}

async fn capture(mut source: impl AsyncRead + Unpin) -> std::io::Result<Value> {
    let mut kept = Vec::with_capacity(MAX_OUTPUT);
    let mut buffer = [0; 8192];
    let mut truncated = false;
    loop {
        let count = source.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let end = count.min(MAX_OUTPUT - kept.len());
        kept.extend_from_slice(&buffer[..end]);
        truncated |= end < count;
    }
    Ok(match std::str::from_utf8(&kept) {
        Ok(text) => json!({"encoding":"utf8","data":text,"truncated":truncated}),
        Err(_) => json!({"encoding":"base64","data":BASE64.encode(&kept),"truncated":truncated}),
    })
}

async fn exec(
    state: &AppState,
    lease: &Lease,
    argv: &[String],
    cwd: Option<&Path>,
    limit: Duration,
) -> Result<(&'static str, Value), String> {
    let binary = diagnostic(argv).unwrap_or_else(|| PathBuf::from(&argv[0]));
    let mut command = tokio::process::Command::new(binary);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if lease.receipt.cap == Capability::Query {
        command.env_clear().env("LC_ALL", "C");
    }
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    } else if let Some(home) = dirs::home_dir() {
        command.current_dir(home);
    }
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    let (job, mut child, stdout, stderr) = {
        let suspended = tokio::task::spawn_blocking(move || windows_process::prepare(command))
            .await
            .map_err(|_| "launch_failed")?
            .map_err(|_| "launch_failed")?;
        lease.commit(state, || {
            suspended.resume().map_err(|_| "launch_failed".into())
        })?
    };
    #[cfg(not(windows))]
    let (mut child, stdout, stderr) = {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = lease.commit(state, || {
            command.spawn().map_err(|_| "launch_failed".into())
        })?;
        let stdout = child.stdout.take().ok_or("local_operation_failed")?;
        let stderr = child.stderr.take().ok_or("local_operation_failed")?;
        (child, stdout, stderr)
    };
    #[cfg(unix)]
    let process_group = child.id();
    let done = tokio::select! {
        biased;
        _ = lease.cancel.cancelled() => Err("cancelled"),
        outcome = tokio::time::timeout(limit, async {
            tokio::try_join!(child.wait(),capture(stdout),capture(stderr))
        }) => match outcome {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(_)) => Err("local_operation_failed"),
            Err(_) => Err("expired"),
        },
    };
    match done {
        Ok((status, stdout, stderr)) => {
            #[cfg(windows)]
            job.release().map_err(|_| "local_operation_failed")?;
            #[cfg(unix)]
            let signal = std::os::unix::process::ExitStatusExt::signal(&status);
            #[cfg(not(unix))]
            let signal: Option<i32> = None;
            Ok((
                if status.success() {
                    "completed"
                } else {
                    "error"
                },
                json!({"submitted":true,"exitCode":status.code(),"exitSignal":signal,"stdout":stdout,"stderr":stderr}),
            ))
        }
        Err(error) => {
            #[cfg(windows)]
            job.terminate();
            #[cfg(unix)]
            if let Some(group) = process_group.and_then(|id| i32::try_from(id).ok()) {
                // Child's process group is separate from the desktop.
                unsafe {
                    libc::kill(-group, libc::SIGKILL);
                }
            }
            let _ = child.kill().await;
            Ok((
                if error == "cancelled" {
                    "cancelled"
                } else if error == "expired" {
                    "expired"
                } else {
                    "error"
                },
                json!({"submitted":true,"code":error}),
            ))
        }
    }
}

#[cfg(test)]
mod tests;
