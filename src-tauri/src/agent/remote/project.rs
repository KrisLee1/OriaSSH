//! An in-memory project grant, one authenticated SSH connection and one ordered operation stream.
use super::*;
use crate::{commands::quote_shell_word, tunnel};
use data_encoding::BASE64;
use std::{collections::VecDeque, sync::Mutex};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot as signal},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Spec {
    pub(super) name: String,
    roots: Vec<String>,
    pub(super) read: bool,
    pub(super) write: bool,
    build: bool,
    test: bool,
    #[serde(default = "automatic_tool")]
    tool: String,
    minutes: Option<u32>,
}
fn automatic_tool() -> String {
    "auto".into()
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DirectoryOptions {
    name: Option<String>,
    minutes: Option<u32>,
    actions: Option<Vec<String>>,
    tool: Option<String>,
}
impl DirectoryOptions {
    pub(in crate::app::agent) fn apply(self, mut spec: Spec) -> Result<Spec, String> {
        if let Some(name) = self.name {
            spec.name = name;
        }
        if let Some(minutes) = self.minutes {
            spec.minutes = Some(minutes);
        }
        if let Some(tool) = self.tool {
            spec.tool = tool;
        }
        if let Some(actions) = self.actions {
            if actions
                .iter()
                .any(|a| !matches!(a.as_str(), "read" | "write" | "build" | "test"))
            {
                return Err("invalid_actions".into());
            }
            let has = |name| actions.iter().any(|a| a == name);
            spec.read = has("read");
            spec.write = has("write");
            spec.build = has("build");
            spec.test = has("test");
        }
        Ok(spec)
    }
}
pub(in crate::app::agent) fn inside(root: &str, path: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}
pub(in crate::app::agent) fn safe(path: &str) -> bool {
    valid_path(path)
        && path != "/"
        && !path.split('/').any(|p| {
            matches!(
                p,
                ".git" | ".ssh" | ".aws" | ".gnupg" | ".codex" | ".agents"
            )
        })
}
pub(in crate::app::agent) fn allowed(agent: &Agent, h: &Host, cap: Capability) -> bool {
    agent.ssh_mode_for(h, cap) != Mode::Deny
}
impl Spec {
    fn deadline(&self, start: Instant) -> Option<Instant> {
        self.minutes
            .map(|n| start + Duration::from_secs(u64::from(n) * 60))
    }

    pub(in crate::app::agent) fn stage_account_directories(
        &self,
        agent: &mut Agent,
        hosts: &[Host],
        host_id: &str,
        login: Option<&str>,
    ) -> Result<(), String> {
        let host = hosts
            .iter()
            .find(|host| host.id == host_id)
            .ok_or("denied")?;
        let endpoint = agent.resolve_login(host, login)?;
        let route = read_agent_route(agent, hosts, &endpoint)?;
        let grant = agent
            .account_grant_mut(&endpoint)
            .ok_or("account_not_allowed")?;
        for root in &self.roots {
            grant.add_directory(route.clone(), root.clone())?;
        }
        Ok(())
    }

    pub(in crate::app::agent) fn for_directory(
        agent: &Agent,
        host: &Host,
        login: Option<&str>,
        root: String,
    ) -> Self {
        let name = root.rsplit('/').next().filter(|name| draft::label(name));
        let actual = agent.resolve_login(host, login).ok();
        let mode = |cap| {
            if agent.managed_policy() {
                actual.as_ref().map_or_else(
                    || agent.inherited_ssh_mode(host, cap),
                    |host| agent.ssh_mode_for(host, cap),
                )
            } else {
                agent.workspace_request_mode(host, cap)
            }
        };
        let read = mode(Capability::FileRead) != Mode::Deny;
        Self {
            name: name.unwrap_or("Workspace").into(),
            roots: vec![root],
            read,
            write: mode(Capability::FileWrite) != Mode::Deny,
            build: read,
            test: read,
            tool: "auto".into(),
            minutes: None,
        }
    }

    pub(super) fn preapproved(&self, agent: &Agent, hosts: &[Host], host: &Host) -> bool {
        self.within(directories(agent, hosts, host))
    }

    fn within(&self, dirs: Option<&BTreeSet<String>>) -> bool {
        dirs.is_some_and(|dirs| {
            self.roots
                .iter()
                .all(|root| dirs.iter().any(|dir| inside(dir, root)))
        })
    }

    pub(super) fn validate(
        &self,
        c: &Config,
        hosts: &[Host],
        owner: &str,
        host: &str,
        login: Option<&str>,
    ) -> Result<(), String> {
        self.validate_request(c, hosts, owner, host, login, false)
    }

    pub(super) fn validate_request(
        &self,
        c: &Config,
        hosts: &[Host],
        owner: &str,
        host: &str,
        login: Option<&str>,
        workspace: bool,
    ) -> Result<(), String> {
        let a = c
            .agent_access
            .agents
            .get(owner)
            .filter(|_| c.agent_access.enabled)
            .ok_or("denied")?;
        let h = hosts
            .iter()
            .find(|h| h.id == host && managed(c, h))
            .ok_or("denied")?;
        let actual = a.resolve_login(h, login)?;
        let permits = |cap| {
            if a.managed_policy() {
                allowed(a, &actual, cap)
            } else if workspace {
                a.workspace_request_mode(h, cap) != Mode::Deny
            } else {
                allowed(a, h, cap)
            }
        };
        if !permits(Capability::Develop) {
            return Err("denied".into());
        }
        if !draft::label(&self.name)
            || self.roots.is_empty()
            || self.roots.len() > 8
            || self.minutes.is_some_and(|n| !(1..=480).contains(&n))
            || !matches!(self.tool.as_str(), "auto" | "make" | "cargo" | "npm")
            || !(self.read || self.write)
            || ((self.build || self.test) && !self.read)
        {
            return Err("invalid_task_scope".into());
        }
        if !self.roots.iter().all(|root| safe(root)) {
            return Err("invalid_project_directory".into());
        }
        if (self.read && !permits(Capability::FileRead))
            || (self.write && !permits(Capability::FileWrite))
        {
            return Err("denied".into());
        }
        Ok(())
    }
    pub(super) fn covered(
        &self,
        c: &Config,
        hosts: &[Host],
        owner: &str,
        host: &str,
        login: Option<&str>,
    ) -> bool {
        self.covered_with(c, hosts, owner, host, login, &[])
    }
    fn covered_with(
        &self,
        c: &Config,
        hosts: &[Host],
        owner: &str,
        host: &str,
        login: Option<&str>,
        temporary: &[String],
    ) -> bool {
        let Some(agent) = c.agent_access.agents.get(owner) else {
            return false;
        };
        let Some(h) = hosts.iter().find(|h| h.id == host) else {
            return false;
        };
        let Ok(endpoint) = agent.resolve_login(h, login) else {
            return false;
        };
        let projects = project_roots(agent, hosts, &endpoint);
        let workspaces = directories(agent, hosts, &endpoint);
        self.roots.iter().all(|root| {
            projects
                .into_iter()
                .chain(workspaces)
                .flatten()
                .chain(temporary)
                .any(|dir| inside(dir, root))
        })
    }
    pub(super) fn grant_directories(
        &self,
        state: &AppState,
        c: &mut Config,
        owner: &str,
        host: &str,
        login: Option<&str>,
    ) -> Result<(), String> {
        let hosts = state.configured_hosts(c);
        self.validate_request(c, &hosts, owner, host, login, true)?;
        let h = hosts.iter().find(|h| h.id == host).ok_or("denied")?;
        let actor = &c.agent_access.agents[owner];
        let endpoint = actor.resolve_login(h, login)?;
        if self.preapproved(actor, &hosts, &endpoint) {
            return Ok(());
        }
        let route = read_agent_route(actor, &hosts, &endpoint)?;
        let mut next = c.clone();
        let agent = next.agent_access.agents.get_mut(owner).ok_or("denied")?;
        if !agent.managed_policy() && grant(agent, h).is_none() {
            agent.ensure_host(h);
        }
        self.validate(&next, &hosts, owner, host, login)?;
        let agent = next.agent_access.agents.get_mut(owner).ok_or("denied")?;
        let g = if agent.managed_policy() {
            agent.account_grant_mut(&endpoint)
        } else {
            agent.hosts.get_mut(host)
        }
        .ok_or("denied")?;
        for root in &self.roots {
            g.add_directory(route.clone(), root.clone())?;
        }
        next.agent_access.revision += 1;
        state.persist(&next)?;
        *c = next;
        Ok(())
    }
    fn subset(&self, larger: &Self) -> bool {
        self.name == larger.name
            && self.tool == larger.tool
            && larger
                .minutes
                .is_none_or(|limit| self.minutes.is_some_and(|n| n <= limit))
            && (!self.read || larger.read)
            && (!self.write || larger.write)
            && (!self.build || larger.build)
            && (!self.test || larger.test)
            && self
                .roots
                .iter()
                .all(|p| larger.roots.iter().any(|r| inside(r, p)))
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Action {
    Exec {
        argv: Vec<String>,
    },
    Terminal,
    List,
    Status {
        op: Option<String>,
    },
    End,
    Extend {
        spec: Spec,
    },
    Read {
        path: String,
        #[serde(default)]
        offset: u64,
    },
    Files {
        path: String,
        #[serde(default)]
        offset: u64,
    },
    Write {
        path: String,
        data: String,
        version: Option<String>,
    },
    Delete {
        paths: Vec<String>,
    },
    Run {
        kind: String,
        tool: Option<String>,
        root: Option<String>,
        artifact: Option<String>,
        #[serde(default)]
        filter: String,
        #[serde(default)]
        verbose: bool,
    },
}
struct Operation {
    id: String,
    body: Value,
    detail: Value,
}
enum Approval {
    Delete {
        manifest: Value,
        reply: signal::Sender<bool>,
    },
    Overwrite {
        path: String,
        version: String,
        bytes: usize,
        reply: signal::Sender<bool>,
    },
    Extend(Spec),
}
struct Pending {
    id: String,
    since: Instant,
    approval: Approval,
}

const LOG_LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
pub(crate) struct LogCursor {
    epoch: u64,
    end: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::app::agent) struct LogUpdate<'a> {
    task_id: &'a str,
    epoch: u64,
    base: u64,
    start: u64,
    end: u64,
    bytes: String,
}

#[derive(Default)]
struct BuildLog {
    cursor: LogCursor,
    bytes: VecDeque<u8>,
}

impl BuildLog {
    fn reset(&mut self) {
        self.cursor.epoch += 1;
        self.cursor.end = 0;
        self.bytes.clear();
    }

    fn append(&mut self, bytes: &[u8]) {
        self.cursor.end += bytes.len() as u64;
        let tail = &bytes[bytes.len().saturating_sub(LOG_LIMIT)..];
        let excess = (self.bytes.len() + tail.len()).saturating_sub(LOG_LIMIT);
        self.bytes.drain(..excess);
        self.bytes.extend(tail);
    }

    fn base(&self) -> u64 {
        self.cursor.end - self.bytes.len() as u64
    }

    fn update<'a>(&self, task_id: &'a str, known: LogCursor) -> Option<LogUpdate<'a>> {
        let LogCursor { epoch, end } = self.cursor;
        if self.cursor == known {
            return None;
        }
        let base = self.base();
        let start = if epoch == known.epoch && known.end <= end {
            known.end.max(base)
        } else {
            base
        };
        let bytes: Vec<_> = self
            .bytes
            .range((start - base) as usize..)
            .copied()
            .collect();
        Some(LogUpdate {
            task_id,
            epoch,
            base,
            start,
            end,
            bytes: BASE64.encode(&bytes),
        })
    }
}

struct Data {
    temporary_roots: Vec<String>,
    terminals: Vec<String>,
    spec: Spec,
    expires: Option<Instant>,
    started: Instant,
    current_started: Instant,
    control: &'static str,
    ended: Option<Instant>,
    current: Option<Value>,
    pending: Option<Pending>,
    records: VecDeque<Value>,
    files: BTreeSet<String>,
    log: BuildLog,
    runner: Option<String>,
}
pub(in crate::app::agent) struct Task {
    id: String,
    host: String,
    login: Option<String>,
    endpoint: Value,
    name: String,
    pub(super) lease: Lease,
    tx: mpsc::Sender<Operation>,
    data: Mutex<Data>,
}
impl Task {
    pub(super) fn project_name(&self) -> String {
        self.data.lock().unwrap().spec.name.clone()
    }
    fn valid(&self, c: &Config, hosts: &[Host], d: &Data) -> bool {
        d.control == "active"
            && d.expires.is_none_or(|at| at > Instant::now())
            && !self.lease.cancel.is_cancelled()
            && self.lease.scope.valid(c, hosts, &self.lease.owner)
            && d.spec.covered_with(
                c,
                hosts,
                &self.lease.owner,
                &self.host,
                self.login.as_deref(),
                &d.temporary_roots,
            )
            && d.spec
                .validate(
                    c,
                    hosts,
                    &self.lease.owner,
                    &self.host,
                    self.login.as_deref(),
                )
                .is_ok()
    }
    pub(in crate::app::agent) fn scoped(&self, c: &Config, hosts: &[Host]) -> bool {
        self.valid(c, hosts, &self.data.lock().unwrap())
    }
    pub(in crate::app::agent) fn handed_off(&self) -> bool {
        self.data.lock().unwrap().control == "taken_over"
    }
    fn conflict_key(&self, path: &Value) -> String {
        digest(&(
            &self.lease.owner,
            &self.host,
            path,
            &self.lease.scope.route_identity,
        ))
    }
    fn verify(&self, state: &AppState) -> bool {
        let c = state.config.lock().unwrap();
        let hosts = state.configured_hosts(&c);
        self.valid(&c, &hosts, &self.data.lock().unwrap())
    }
    fn view(&self, d: &Data, desktop: bool, include_log: bool) -> Value {
        let mut v = json!({"id":self.id,"owner":self.lease.owner,"agent":self.name,"host":self.host,"endpoint":self.endpoint,
            "spec":d.spec,"control":d.control,"remainingSeconds":d.expires.map(|at| at.saturating_duration_since(Instant::now()).as_secs()),
            "runner":d.runner,"current":d.current,"files":d.files,"pendingId":d.pending.as_ref().map(|p|&p.id)});
        if desktop && d.current.is_some() {
            v["currentAge"] = json!(d.current_started.elapsed().as_millis() as u64);
        }
        if desktop || d.control == "active" {
            if include_log {
                let bytes: Vec<_> = d.log.bytes.iter().copied().collect();
                v["log"] = json!(String::from_utf8_lossy(&bytes));
                v["truncated"] = json!(d.log.base() > 0);
            }
            v["recent"]=json!(d.records.iter().rev().take(12).map(|r|json!({"id":r["id"],"detail":r["detail"],"status":r["status"],"code":r["result"]["code"],"exitCode":r["result"]["exitCode"]})).collect::<Vec<_>>());
        }
        v
    }
    fn result(&self, op: &str, d: &Data) -> Result<Value, String> {
        if d.pending.as_ref().is_some_and(|p| p.id == op) {
            return Ok(json!({"status":"waiting_for_approval","id":op}));
        }
        if let Some(v) = d.records.iter().find(|v| v["id"] == op) {
            return Ok(v.clone());
        }
        if let Some(v) = d.current.as_ref().filter(|v| v["id"] == op) {
            return Ok(
                json!({"status":if d.pending.is_some() {"waiting_for_approval"}else{"running"},"id":op,"detail":v}),
            );
        }
        Err("unknown_operation".into())
    }
    pub(in crate::app::agent) fn end(&self, mode: &'static str) {
        let mut d = self.data.lock().unwrap();
        if d.control == "active" || (d.control == "taken_over" && mode == "revoked") {
            d.control = mode;
            d.ended = Some(Instant::now());
            d.pending.take();
        }
    }
    fn finish(&self, op: &Operation, status: &str, result: Value) {
        let mut d = self.data.lock().unwrap();
        if status == "completed" && op.body["action"] == "write" {
            if let Some(p) = op.body["path"].as_str() {
                if d.files.len() < 64 {
                    d.files.insert(p.to_owned());
                }
            }
        }
        if let Some(paths) = result["deleted"].as_array() {
            for p in paths.iter().filter_map(Value::as_str).take(256) {
                if d.files.len() < 64 {
                    d.files.insert(p.into());
                }
            }
        }
        if d.records.len() >= 24 {
            d.records.pop_front();
        }
        d.records
            .push_back(json!({"id":op.id,"detail":op.detail,"status":status,"result":result}));
        d.current = None;
        if d.ended.is_some() {
            d.ended = Some(Instant::now());
        }
    }
}
pub(in crate::app::agent) fn prune(req: &mut Requests) {
    for (id, entry) in &mut req.entries {
        if let Work::Remote(job) = &entry.work {
            if (entry.waiting || job.prompt.is_some())
                && job.scope.task.as_ref().is_some_and(|link| {
                    link.upgrade().is_none_or(|t| {
                        let d = t.data.lock().unwrap();
                        d.control != "active" || d.expires.is_some_and(|at| at <= Instant::now())
                    })
                })
            {
                entry.deny(id);
            }
        }
    }
    req.tasks.retain(|_, t| {
        let d = t.data.lock().unwrap();
        d.current.is_some() || d.ended.is_none_or(|at| at.elapsed() < TTL)
    });
}

pub(in crate::app::agent) fn snapshot<'a>(
    req: &'a Requests,
    pending: &mut Vec<Value>,
    log_cursors: Option<&BTreeMap<String, LogCursor>>,
) -> (Vec<Value>, Vec<LogUpdate<'a>>) {
    let mut tasks = Vec::new();
    let mut logs = Vec::new();
    for t in req.tasks.values() {
        let d = t.data.lock().unwrap();
        if let Some(p) = &d.pending {
            let mut item = json!({"id":p.id,"kind":"task","taskId":t.id,"taskName":d.spec.name,"name":t.name,"owner":t.lease.owner,
                "target":t.endpoint,"age":p.since.elapsed().as_millis() as u64});
            match &p.approval {
                Approval::Delete { manifest, .. } => {
                    item["risk"] = json!("danger");
                    item["paths"] = manifest["paths"].clone();
                    item["changed"] = manifest["changed"].clone();
                }
                Approval::Overwrite {
                    path,
                    version,
                    bytes,
                    ..
                } => {
                    item["risk"] = json!("danger");
                    item["overwrite"] = json!({"path":path,"version":version,"bytes":bytes});
                }
                Approval::Extend(spec) => {
                    item["risk"] = json!("attention");
                    item["extension"] = json!(spec);
                    item["previous"] = json!(d.spec);
                }
            }
            pending.push(item);
        }
        if let Some(cursors) = log_cursors {
            if let Some(update) = d
                .log
                .update(&t.id, cursors.get(&t.id).copied().unwrap_or_default())
            {
                logs.push(update);
            }
        }
        let mut row = t.view(&d, true, log_cursors.is_none());
        if row["pendingId"].is_null() {
            row["pendingId"] = pending
                .iter()
                .find(|p| p["summary"]["taskId"] == t.id)
                .map_or(Value::Null, |p| p["id"].clone());
        }
        tasks.push(row);
    }
    (tasks, logs)
}

pub(in crate::app::agent) fn command(
    req: &mut Requests,
    c: &Config,
    hosts: &[Host],
    owner: &str,
    id: &str,
    r: Action,
) -> Result<Value, String> {
    if matches!(r, Action::List) {
        return Ok(
            json!({"status":"ok","tasks":req.tasks.values().filter(|t|t.lease.owner==owner).filter_map(|t|{
        let d=t.data.lock().unwrap();t.valid(c,hosts,&d).then(||json!({"id":t.id,"host":t.host,"name":d.spec.name,"control":d.control,"pendingId":d.pending.as_ref().map(|p|&p.id)}))}).collect::<Vec<_>>()}),
        );
    }
    let t = req
        .tasks
        .get(id)
        .filter(|t| t.lease.owner == owner)
        .cloned()
        .ok_or("unknown_task")?;
    let mut d = t.data.lock().unwrap();
    if !t.valid(c, hosts, &d) {
        return Err("task_closed".into());
    }
    match r {
        Action::Status { op } => {
            return match op {
                Some(op) => t.result(&op, &d),
                None => Ok(json!({"status":"ok","task":t.view(&d,false,true)})),
            }
        }
        Action::Exec { argv } => {
            let root = d.spec.roots[0].clone();
            drop(d);
            return super::request(
                req,
                owner,
                c,
                hosts,
                Target::Exec {
                    host: t.host.clone(),
                    login: t.endpoint["loginId"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| t.login.clone()),
                    argv,
                    project: Some(ProjectCommand {
                        task: id.to_owned(),
                        root,
                    }),
                },
            );
        }
        Action::Terminal => {
            drop(d);
            let v = super::request(
                req,
                owner,
                c,
                hosts,
                Target::Pty {
                    host: t.host.clone(),
                    login: t.login.clone(),
                },
            )?;
            let op = v["operationId"].as_str().unwrap();
            let entry = req.entries.get_mut(op).unwrap();
            if let Work::Remote(j) = &mut entry.work {
                j.scope.task = Some(Arc::downgrade(&t));
                j.summary["taskName"] = json!(t.data.lock().unwrap().spec.name);
                j.summary["taskId"] = json!(id);
            }
            t.data.lock().unwrap().terminals.push(op.to_owned());
            return Ok(v);
        }
        Action::End => {
            drop(d);
            t.end("ended");
            return Ok(json!({"status":"completed"}));
        }
        Action::Extend { spec } => {
            spec.validate(c, hosts, owner, &t.host, t.login.as_deref())?;
            if d.pending.is_some() || d.current.is_some() {
                return Err("task_busy".into());
            }
            if !d.spec.subset(&spec) || d.spec == spec {
                return Err("invalid_extension".into());
            }
            let id = new_id();
            d.pending = Some(Pending {
                id: id.clone(),
                since: Instant::now(),
                approval: Approval::Extend(spec),
            });
            return Ok(json!({"status":"waiting_for_approval","id":id,"notify":true}));
        }
        _ => {}
    }
    if d.current.is_some() || d.pending.is_some() {
        return Err("task_busy".into());
    }
    let body = match r {
        Action::Read { path, offset } if d.spec.read => {
            json!({"action":"read","path":path,"offset":offset})
        }
        Action::Files { path, offset } if d.spec.read => {
            json!({"action":"list","path":path,"offset":offset})
        }
        Action::Write {
            path,
            data,
            version,
        } if d.spec.write => {
            if data.len() > 349528
                || BASE64
                    .decode(data.as_bytes())
                    .map_or(true, |b| b.len() > 262144)
                || version
                    .as_ref()
                    .is_some_and(|s| s.len() != 64 || !s.bytes().all(|v| v.is_ascii_hexdigit()))
            {
                return Err("invalid_upload".into());
            }
            json!({"action":"write","path":path,"data":data,"version":version})
        }
        Action::Delete { paths } if d.spec.write => {
            let a = &c.agent_access.agents[owner];
            let h = hosts.iter().find(|h| h.id == t.host).ok_or("denied")?;
            let endpoint = a.resolve_login(h, t.login.as_deref())?;
            if !allowed(a, &endpoint, Capability::FileDelete)
                || paths.is_empty()
                || paths.len() > 256
            {
                return Err("denied".into());
            }

            json!({"action":"delete","path":paths[0],"paths":paths})
        }
        Action::Run {
            kind,
            tool,
            root,
            artifact,
            filter,
            verbose,
        } if (kind == "build" && d.spec.build) || (kind == "test" && d.spec.test) => {
            if d.runner.is_none() {
                return Err("isolated_runner_unavailable".into());
            }
            if filter.len() > 256 || !oneshot::visible(&filter) {
                return Err("invalid_filter".into());
            }
            let tool = tool.as_deref().unwrap_or(&d.spec.tool);
            if !matches!(tool, "auto" | "make" | "cargo" | "npm")
                || (d.spec.tool != "auto" && d.spec.tool != tool)
            {
                return Err("invalid_tool".into());
            }
            let root = root.unwrap_or_else(|| d.spec.roots[0].clone());
            if !d.spec.roots.contains(&root) {
                return Err("outside_project".into());
            }
            if artifact
                .as_ref()
                .is_some_and(|p| p.starts_with('/') || !safe(&format!("/{p}")))
            {
                return Err("invalid_artifact".into());
            }
            json!({"action":kind,"path":root,"filter":filter,"verbose":verbose,"tool":tool,"artifact":artifact})
        }
        _ => return Err("denied".into()),
    };
    let path = body["path"].as_str().ok_or("invalid_path")?;
    let root = d
        .spec
        .roots
        .iter()
        .filter(|r| inside(r, path))
        .max_by_key(|r| r.len())
        .ok_or("outside_project")?
        .clone();
    if !safe(path)
        || (body["action"] == "write" && root == path)
        || body["paths"].as_array().is_some_and(|ps| {
            ps.iter().any(|p| {
                p.as_str()
                    .is_none_or(|p| !safe(p) || p == root || !inside(&root, p))
            })
        })
    {
        return Err("outside_project".into());
    }
    let id = new_id();
    let detail = json!({"id":id,"action":body["action"],"path":path});
    let mut body = body;
    body["root"] = json!(root);
    let build = matches!(body["action"].as_str(), Some("build" | "test"));
    t.tx.try_send(Operation {
        id: id.clone(),
        body,
        detail: detail.clone(),
    })
    .map_err(|_| "task_busy")?;
    if build {
        d.log.reset();
    }
    d.current_started = Instant::now();
    d.current = Some(detail);
    Ok(json!({"status":"running","taskId":t.id,"id":id}))
}

async fn line(stream: &mut BufReader<impl AsyncRead + Unpin>) -> Result<Value, String> {
    let mut b = Vec::new();
    stream
        .take(480000)
        .read_until(b'\n', &mut b)
        .await
        .map_err(|_| "task_disconnected")?;
    if b.last() != Some(&b'\n') {
        return Err("task_disconnected".into());
    }
    serde_json::from_slice(&b).map_err(|_| "invalid_worker_reply".into())
}
async fn send(stream: &mut (impl tokio::io::AsyncWrite + Unpin), v: &Value) -> Result<(), String> {
    let mut b = serde_json::to_vec(v).map_err(|_| "invalid_arguments")?;
    b.push(b'\n');
    stream
        .write_all(&b)
        .await
        .map_err(|_| "task_disconnected")?;
    stream.flush().await.map_err(|_| "task_disconnected".into())
}

pub(super) async fn start(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: Lease,
    spec: Spec,
    connection: tunnel::Connection,
) -> Result<(), String> {
    let root = &spec.roots[0];
    let selection = BASE64.encode(&serde_json::to_vec(&(root, root, &spec.tool)).unwrap());
    let command = format!(
        "/usr/bin/python3 -I -S -c {} {}",
        quote_shell_word(include_str!("project_worker.py")),
        quote_shell_word(&selection)
    );
    let (mut reader, mut writer, runner) = tokio::time::timeout(Duration::from_secs(15), async {
        let ch = connection
            .open_session()
            .await
            .map_err(|_| "channel_failed")?;
        ch.exec(true, command)
            .await
            .map_err(|_| "task_worker_unavailable")?;
        let (read, write) = tokio::io::split(ch.into_stream());
        let mut stream = BufReader::new(read);
        let ready = line(&mut stream).await?;
        if ready["event"] != "ready" {
            return Err("task_worker_unavailable".to_string());
        }
        Ok((stream, write, ready["runner"].as_str().map(str::to_owned)))
    })
    .await
    .map_err(|_| "task_worker_timeout")??;
    let _gate = state.workers.lock().await;
    state.allow_launch()?;
    let (host, requested) = match &lease.scope.target {
        Target::Project { host, login, .. } => (host.clone(), login.clone()),
        _ => return Err("invalid_task".into()),
    };
    let (tx, mut rx) = mpsc::channel(1);
    let task = {
        let mut req = state.agent_requests.lock().unwrap();
        let c = state.config.lock().unwrap();
        if !lease.valid_config(&state, &c) || req.tasks.len() >= 32 {
            return Err("task_unavailable".into());
        }
        let now = Instant::now();
        let t = Arc::new(Task {
            id: lease.id.clone(),
            host,
            login: requested,
            name: c.agent_access.agents[&lease.owner].name.clone(),
            endpoint: lease
                .scope
                .target
                .resolve(&c, &state.configured_hosts(&c), &lease.owner)?
                .summary["target"]
                .clone(),
            lease: lease.clone(),
            tx,
            data: Mutex::new(Data {
                temporary_roots: if lease.scope.temporary_project {
                    spec.roots.clone()
                } else {
                    vec![]
                },
                terminals: vec![],
                expires: spec.deadline(now),
                started: now,
                current_started: now,
                spec,
                control: "active",
                ended: None,
                current: None,
                pending: None,
                records: Default::default(),
                files: Default::default(),
                log: BuildLog::default(),
                runner,
            }),
        });
        req.tasks.insert(t.id.clone(), t.clone());
        t
    };
    let runner = task.data.lock().unwrap().runner.clone();
    update(
        &state,
        &app,
        &lease,
        "ready",
        json!({"taskId":task.id,"runner":runner}),
        None,
    );
    let s = state.clone();
    let key = format!("project:{}", task.id);
    let worker = tokio::spawn(async move {
        loop {
            if !task.verify(&s) {
                break;
            }
            let op = tokio::select! {
                op=rx.recv()=>match op {Some(op)=>op,None=>break},
                _=reader.fill_buf()=>break,
                _=tokio::time::sleep(Duration::from_millis(250))=>continue,
            };
            match operate(&s, &app, &task, &op, &mut reader, &mut writer).await {
                Ok(result) => {
                    let status = operation_status(&op, &result);
                    let mut requests = s.agent_requests.lock().unwrap();
                    if op.body["action"] == "write" {
                        let key = task.conflict_key(&op.body["path"]);
                        if result["code"] == "version_conflict" {
                            requests.write_conflicts.insert(key);
                        } else if status == "completed" {
                            requests.write_conflicts.remove(&key);
                        }
                    }
                    task.finish(&op, status, result);
                }
                Err(code) => {
                    task.finish(
                        &op,
                        "unknown",
                        json!({"code":code,"remoteOutcome":"unknown"}),
                    );
                    break;
                }
            }
            changed(&app);
        }
        let reason = if task
            .data
            .lock()
            .unwrap()
            .expires
            .is_some_and(|at| at <= Instant::now())
        {
            "expired"
        } else {
            "closed"
        };
        task.end(reason);
        while let Ok(op) = rx.try_recv() {
            task.finish(&op, "cancelled", json!({"code":"task_closed"}));
        }
        let _ = writer.shutdown().await;
        connection.close().await;
        let status = task.data.lock().unwrap().control;
        finish(&s, &app, &lease, status, json!({"taskId":task.id}));
    });
    let mut workers = state.command_workers.lock().await;
    workers.retain(|_, w| !w.is_finished());
    workers.insert(key, worker);
    Ok(())
}

fn operation_status(op: &Operation, result: &Value) -> &'static str {
    match result["code"].as_str() {
        Some("cancelled") => "cancelled",
        Some("denied") => "denied",
        Some("delete_outcome_unknown") => "unknown",
        Some("io_error") if matches!(op.body["action"].as_str(), Some("write" | "delete")) => {
            "unknown"
        }
        Some(_) => "error",
        None if result["exitCode"].as_i64().is_some_and(|n| n != 0) => "error",
        None => "completed",
    }
}

fn publish_log(task: &Task, app: &tauri::AppHandle, sent: &mut LogCursor) {
    let update = {
        let data = task.data.lock().unwrap();
        let update = data.log.update(&task.id, *sent);
        *sent = data.log.cursor;
        update
    };
    if let Some(update) = update {
        let _ = app.emit_to("main", "agent://project-log", update);
    }
}

async fn operate(
    state: &AppState,
    app: &tauri::AppHandle,
    t: &Task,
    op: &Operation,
    reader: &mut BufReader<impl AsyncRead + Unpin>,
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
) -> Result<Value, String> {
    if !t.verify(state) {
        return Ok(json!({"code":"task_closed"}));
    }
    send(writer, &op.body).await?;
    let mut previous_manifest: Option<Value> = None;
    let mut last_output = Instant::now() - Duration::from_secs(1);
    let mut sent_log = LogCursor::default();
    let mut unsent_output = false;
    let mut committed = false;
    let mut cancellation_sent = false;
    let mut commit_denied = false;
    let build = matches!(op.body["action"].as_str(), Some("build" | "test"));
    let mut deadline = Instant::now() + Duration::from_secs(if build { 660 } else { 3600 });
    let mut checks = tokio::time::interval(Duration::from_millis(200));
    checks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        // Keep a partial SSH frame intact while sending cancellation on the write half.
        let event = {
            let next = line(reader);
            tokio::pin!(next);
            loop {
                tokio::select! { biased;
                    _=checks.tick()=>{
                        if unsent_output && last_output.elapsed() >= Duration::from_millis(150) {
                            publish_log(t, app, &mut sent_log);
                            last_output = Instant::now();
                            unsent_output = false;
                        }
                        if Instant::now()>deadline {return Err("remote_outcome_unknown".into());}
                        if t.verify(state) || (committed && build && t.handed_off()) {continue;}
                        if !committed {return Ok(json!({"code":"cancelled"}));}
                        deadline=deadline.min(Instant::now()+Duration::from_secs(5));
                        if build && !cancellation_sent {
                            send(writer,&json!({"cancel":true})).await?;
                            cancellation_sent=true;
                        }
                    }
                    event=&mut next=>break event?,
                }
            }
        };
        match event["event"].as_str() {
            Some("done")
                if op.body["action"] == "delete"
                    && event["result"]["code"] == "version_conflict"
                    && t.verify(state) =>
            {
                committed = false;
                let mut fresh = op.body.clone();
                fresh["refresh"] = json!(true);
                send(writer, &fresh).await?;
            }
            Some("done") if commit_denied && event["result"]["code"] == "cancelled" => {
                return Ok(json!({"code":"denied"}))
            }
            Some("done") => return Ok(event["result"].clone()),
            Some("output") if build => {
                let b = BASE64
                    .decode(event["data"].as_str().ok_or("invalid_output")?.as_bytes())
                    .map_err(|_| "invalid_output")?;
                if !b.is_empty() {
                    t.data.lock().unwrap().log.append(&b);
                    unsent_output = true;
                }
                if unsent_output && last_output.elapsed() >= Duration::from_millis(150) {
                    publish_log(t, app, &mut sent_log);
                    last_output = Instant::now();
                    unsent_output = false;
                }
            }
            Some("delete") if op.body["action"] == "delete" => {
                let mut manifest = event.clone();
                if let Some(old) = previous_manifest.as_ref().and_then(Value::as_object) {
                    let new = event["versions"]
                        .as_object()
                        .ok_or("invalid_worker_reply")?;
                    let changed: BTreeSet<_> = old
                        .keys()
                        .chain(new.keys())
                        .filter(|k| old.get(*k) != new.get(*k))
                        .collect();
                    manifest["changed"] = json!(changed);
                }
                if previous_manifest.is_none()
                    && t.verify(state)
                    && delete_mode(state, t) == Mode::Allow
                {
                    send(writer, &json!({"go":true})).await?;
                    previous_manifest = Some(event["versions"].clone());
                    committed = true;
                    continue;
                }
                previous_manifest = Some(event["versions"].clone());
                let (tx, rx) = signal::channel();
                {
                    let mut d = t.data.lock().unwrap();
                    if d.control != "active" {
                        return Err("task_closed".into());
                    }
                    d.pending = Some(Pending {
                        id: new_id(),
                        since: Instant::now(),
                        approval: Approval::Delete {
                            manifest,
                            reply: tx,
                        },
                    });
                }
                notify_request(app);
                tokio::pin!(rx);
                let approved = loop {
                    tokio::select! {v=&mut rx=>break v.unwrap_or(false),_=tokio::time::sleep(Duration::from_millis(250))=>{if !t.verify(state)||delete_mode(state,t)==Mode::Deny{break false;}}}
                };
                t.data.lock().unwrap().pending.take();
                commit_denied = !approved && t.verify(state);
                let go = approved && delete_mode(state, t) != Mode::Deny && t.verify(state);
                send(writer, &json!({"go":go})).await?;
                committed = go;
            }
            Some("commit") => {
                let conflict = op.body["action"] == "write"
                    && op.body["version"].is_string()
                    && state
                        .agent_requests
                        .lock()
                        .unwrap()
                        .write_conflicts
                        .contains(&t.conflict_key(&op.body["path"]));
                let mut go = t.verify(state);
                if conflict && go && !task_is_fully_managed(state, t) {
                    let (reply, response) = signal::channel();
                    let approval = Approval::Overwrite {
                        path: op.body["path"].as_str().ok_or("invalid_path")?.into(),
                        version: op.body["version"].as_str().ok_or("invalid_version")?.into(),
                        bytes: BASE64
                            .decode(op.body["data"].as_str().ok_or("invalid_upload")?.as_bytes())
                            .map_err(|_| "invalid_upload")?
                            .len(),
                        reply,
                    };
                    t.data.lock().unwrap().pending = Some(Pending {
                        id: new_id(),
                        since: Instant::now(),
                        approval,
                    });
                    notify_request(app);
                    tokio::pin!(response);
                    let expires = Instant::now() + TTL;
                    let approved = loop {
                        tokio::select! {
                            result = &mut response => break result.unwrap_or(false),
                            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                                if Instant::now() >= expires || !t.verify(state) { break false; }
                            }
                        }
                    };
                    t.data.lock().unwrap().pending.take();
                    go = approved && t.verify(state);
                    commit_denied = !go && t.verify(state);
                }
                send(writer, &json!({"go":go})).await?;
                committed = go;
            }
            _ => return Err("invalid_worker_reply".into()),
        }
    }
}
fn delete_mode(state: &AppState, task: &Task) -> Mode {
    let config = state.config.lock().unwrap();
    let Some(agent) = config.agent_access.agents.get(&task.lease.owner) else {
        return Mode::Deny;
    };
    let hosts = state.configured_hosts(&config);
    let Some(host) = hosts.iter().find(|h| h.id == task.host) else {
        return Mode::Deny;
    };
    let Ok(endpoint) = agent.resolve_login(host, task.login.as_deref()) else {
        return Mode::Deny;
    };
    let mode = agent.ssh_mode_for(&endpoint, Capability::FileDelete);
    if agent.full_ssh(&endpoint) {
        return mode;
    }
    if agent.preset.is_some()
        && task
            .data
            .lock()
            .unwrap()
            .spec
            .preapproved(agent, &hosts, &endpoint)
    {
        mode
    } else {
        mode.min(Mode::Ask)
    }
}

fn task_is_fully_managed(state: &AppState, task: &Task) -> bool {
    let config = state.config.lock().unwrap();
    let Some(agent) = config.agent_access.agents.get(&task.lease.owner) else {
        return false;
    };
    state
        .configured_hosts(&config)
        .iter()
        .find(|h| h.id == task.host)
        .and_then(|host| agent.resolve_login(host, task.login.as_deref()).ok())
        .is_some_and(|host| agent.full_ssh(&host))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Control {
    ClearHistory {
        owner: String,
        host: String,
        ids: BTreeSet<String>,
    },
    Resolve {
        id: String,
        request: String,
        allow: bool,
    },
    Revoke {
        id: String,
    },
    Takeover {
        id: String,
        client: String,
    },
}
#[tauri::command]
pub async fn agent_task_control(
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    control: Control,
) -> Result<(), String> {
    crate::app::command_api::local(&window)?;
    match control {
        Control::ClearHistory { owner, host, ids } => {
            state.agent_requests.lock().unwrap().tasks.retain(|id, t| {
                if !ids.contains(id) || t.lease.owner != owner || t.host != host {
                    return true;
                }
                let d = t.data.lock().unwrap();
                d.ended.is_none() || d.current.is_some() || d.pending.is_some()
            });
        }
        Control::Resolve { id, request, allow } => {
            let req = state.agent_requests.lock().unwrap();
            let c = state.config.lock().unwrap();
            let hosts = state.configured_hosts(&c);
            let t = req.tasks.get(&id).ok_or("unknown_task")?;
            let mut d = t.data.lock().unwrap();
            if !t.valid(&c, &hosts, &d) || d.pending.as_ref().is_none_or(|p| p.id != request) {
                return Err("request_closed".into());
            }
            let p = d.pending.take().unwrap();
            match p.approval {
                Approval::Delete { reply, .. } | Approval::Overwrite { reply, .. } => {
                    let _ = reply.send(allow);
                }
                Approval::Extend(spec) => {
                    if allow {
                        spec.validate(&c, &hosts, &t.lease.owner, &t.host, t.login.as_deref())?;
                        for root in &spec.roots {
                            let mut scope = spec.clone();
                            scope.roots = vec![root.clone()];
                            if !scope.covered_with(
                                &c,
                                &hosts,
                                &t.lease.owner,
                                &t.host,
                                t.login.as_deref(),
                                &d.temporary_roots,
                            ) {
                                d.temporary_roots.push(root.clone());
                            }
                        }
                        d.expires = spec.deadline(d.started);
                        d.spec = spec;
                    }
                    if d.records.len() >= 24 {
                        d.records.pop_front();
                    }
                    d.records.push_back(json!({"id":request,"detail":{"action":"extend"},"status":if allow{"completed"}else{"denied"}}));
                }
            }
        }
        Control::Revoke { id } => {
            let req = state.agent_requests.lock().unwrap();
            req.tasks.get(&id).ok_or("unknown_task")?.end("revoked");
        }
        Control::Takeover { id, client } => {
            uuid::Uuid::parse_str(&client).map_err(|_| "invalid_client")?;
            let ids = {
                let req = state.agent_requests.lock().unwrap();
                let t = req.tasks.get(&id).ok_or("unknown_task")?;
                if !t.verify(&state) {
                    return Err("task_closed".into());
                }
                t.end("taken_over");
                let ids = t.data.lock().unwrap().terminals.clone();
                ids
            };
            for op in ids {
                let session = format!("terminal:{op}");
                let adopted = state
                    .terminals
                    .adopt(&session, &client, || true)
                    .await
                    .is_ok();
                if !adopted {
                    let _ = state.terminals.cancel(&session, &format!("agent:{op}"));
                }
                if let Some(e) = state.agent_requests.lock().unwrap().entries.get_mut(&op) {
                    if matches!(e.work, Work::Remote(_)) {
                        e.finish(json!({"status":if adopted{"taken_over"}else{"cancelled"},"operationId":op}));
                    }
                }
                pty::close_inputs(&state, &session);
            }
            crate::workspace::publish_terminals(&app, state.terminals.list());
        }
    }
    changed(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuthMethod, LoginIdentity};

    #[test]
    fn build_log_replays_only_missing_bytes_and_recovers_from_evicted_prefix() {
        let mut log = BuildLog::default();
        log.reset();
        log.append(b"first ");
        let earlier = log.cursor;
        log.append(b"second");
        let delta = log.update("task", earlier).unwrap();
        assert_eq!((delta.base, delta.start, delta.end), (0, 6, 12));
        assert_eq!(BASE64.decode(delta.bytes.as_bytes()).unwrap(), b"second");
        assert!(log.update("task", log.cursor).is_none());

        log.append(&vec![b'x'; LOG_LIMIT + 5]);
        let replay = log.update("task", earlier).unwrap();
        assert_eq!((replay.base, replay.start), (17, 17));
        assert_eq!(
            BASE64.decode(replay.bytes.as_bytes()).unwrap(),
            vec![b'x'; LOG_LIMIT]
        );

        let previous_build = log.cursor;
        log.reset();
        let cleared = log.update("task", previous_build).unwrap();
        assert!(cleared.epoch > previous_build.epoch);
        assert_eq!((cleared.base, cleared.start, cleared.end), (0, 0, 0));
        assert!(cleared.bytes.is_empty());
    }

    #[test]
    fn sessions_only_expire_when_a_duration_was_requested() {
        let spec: Spec = serde_json::from_value(json!({
            "name":"workspace", "roots":["/srv/project"], "read":true, "write":true, "build":true, "test":true
        })).unwrap();
        let start = Instant::now();
        assert_eq!(spec.deadline(start), None);
        assert_eq!(spec.tool, "auto");
        let limited = DirectoryOptions {
            minutes: Some(30),
            ..Default::default()
        }
        .apply(spec.clone())
        .unwrap();
        assert_eq!(
            limited.deadline(start),
            Some(start + Duration::from_secs(1800))
        );
        assert!(limited.subset(&spec));
        assert!(!spec.subset(&limited));
    }

    #[test]
    fn project_operations_use_the_bound_account_and_stop_on_revocation() {
        let alternate_login = new_id();
        let mut c = Config::default();
        c.hosts.push(Host {
            id: "fixture".into(),
            name: "Project host".into(),
            address: "127.0.0.1".into(),
            port: 22221,
            user: "primary".into(),
            logins: vec![LoginIdentity {
                id: alternate_login.clone(),
                label: "Alternate".into(),
                user: "alternate".into(),
                auth_method: AuthMethod::Agent,
                identity_files: vec![],
            }],
            ..Host::default()
        });
        let host = &c.hosts[0];
        let primary_login = crate::model::primary_login_id(&host.id);
        let spec = Spec {
            name: "Project fixture".into(),
            roots: vec!["/srv/project".into()],
            read: true,
            write: true,
            build: false,
            test: false,
            tool: "auto".into(),
            minutes: None,
        };
        let owner = "agent";
        let mut agent = Agent::new("Project fixture".into());
        agent.host_default = Some(Mode::Allow);
        agent
            .prepare_first_access(host, Some(&primary_login))
            .unwrap();
        let endpoint = host.login(Some(&alternate_login)).unwrap();
        agent
            .account_policies
            .get_mut(&host.id)
            .unwrap()
            .accounts
            .insert(
                alternate_login.clone(),
                permissions::AccountPolicy {
                    user: endpoint.user,
                    mode: Mode::Allow,
                    ..Default::default()
                },
            );
        for (login, mode) in [
            (&primary_login, Mode::Deny),
            (&alternate_login, Mode::Allow),
        ] {
            spec.stage_account_directories(&mut agent, &c.hosts, &host.id, Some(login))
                .unwrap();
            let endpoint = agent.resolve_login(host, Some(login)).unwrap();
            let route = read_agent_route(&agent, &c.hosts, &endpoint).unwrap();
            let grant = agent.account_grant_mut(&endpoint).unwrap();
            grant.ssh_route = route;
            grant.modes.insert(Capability::FileDelete, mode);
            grant.modes.insert(Capability::ExecRisk, mode);
        }
        c.agent_access.enabled = true;
        c.agent_access.agents.insert(owner.into(), agent);

        let mut requests = Requests::default();
        for (login, expected) in [(&primary_login, false), (&alternate_login, true)] {
            let opened = super::super::request_with_id(
                &mut requests,
                owner,
                &c,
                &c.hosts,
                Target::Project {
                    host: host.id.clone(),
                    login: Some(login.clone()),
                    spec: spec.clone(),
                    workspace: true,
                },
                None,
            )
            .unwrap();
            assert_eq!(opened["status"], "starting");
            let id = opened["operationId"].as_str().unwrap().to_owned();
            let Work::Remote(job) = &requests.entries[&id].work else {
                panic!("expected project operation");
            };
            let (tx, mut rx) = mpsc::channel(1);
            let now = Instant::now();
            requests.tasks.insert(
                id.clone(),
                Arc::new(Task {
                    id: id.clone(),
                    host: host.id.clone(),
                    login: Some(login.clone()),
                    endpoint: Value::Null,
                    name: "Project fixture".into(),
                    lease: Lease {
                        id: id.clone(),
                        attempt_id: new_id(),
                        owner: owner.into(),
                        scope: job.scope.clone(),
                        cancel: job.cancel.clone(),
                    },
                    tx,
                    data: Mutex::new(Data {
                        temporary_roots: vec![],
                        terminals: vec![],
                        spec: spec.clone(),
                        expires: spec.deadline(now),
                        started: now,
                        current_started: now,
                        control: "active",
                        ended: None,
                        current: None,
                        pending: None,
                        records: Default::default(),
                        files: Default::default(),
                        log: BuildLog::default(),
                        runner: None,
                    }),
                }),
            );
            let cmd = || Action::Exec {
                argv: vec!["custom-tool".into(), "--version".into()],
            };
            let exec = command(&mut requests, &c, &c.hosts, owner, &id, cmd());
            if expected {
                let receipt = exec.unwrap();
                let Work::Remote(job) =
                    &requests.entries[receipt["operationId"].as_str().unwrap()].work
                else {
                    panic!("expected SSH command");
                };
                assert_eq!(job.capability, Capability::ExecRisk);
                assert_eq!(job.summary["runtime"]["resource"]["cwd"], "/srv/project");
                assert!(job.scope.task.is_some());
            } else {
                assert_eq!(exec.unwrap_err(), "denied");
            }
            let path = "/srv/project/result.txt";
            let receipt = command(
                &mut requests,
                &c,
                &c.hosts,
                owner,
                &id,
                Action::Delete {
                    paths: vec![path.into()],
                },
            );
            if expected {
                assert_eq!(receipt.unwrap()["status"], "running");
                let operation = rx.try_recv().unwrap();
                assert_eq!(operation.body["paths"], json!([path]));
            } else {
                assert_eq!(receipt.unwrap_err(), "denied");
                assert!(rx.try_recv().is_err());
            }
            let endpoint = c.agent_access.agents[owner]
                .resolve_login(&c.hosts[0], Some(login))
                .unwrap();
            c.agent_access
                .agents
                .get_mut(owner)
                .unwrap()
                .account_grant_mut(&endpoint)
                .unwrap()
                .directories
                .clear();
            assert_eq!(
                command(&mut requests, &c, &c.hosts, owner, &id, cmd()).unwrap_err(),
                "task_closed"
            );
        }
    }
}
