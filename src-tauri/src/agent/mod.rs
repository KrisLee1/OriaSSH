//! Paired local agents share desktop configuration, authorization and SSH runtimes.
pub(crate) mod canvas;
pub(crate) mod config_activity;
mod draft;
mod icon;
mod local;
pub(crate) use local::{opened_file_identity, publish_skill_update, remove_unchanged_file};
mod local_terminal;
mod permissions;
pub(crate) mod remote;
pub(crate) mod theme;
use super::{AppState, Config, Host};
use draft::Draft;
pub use permissions::Preset;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager, State};
fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn digest(value: &impl Serialize) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(
        serde_json::to_vec(value).expect("serializable configuration"),
    ))
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Ord, PartialOrd)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Deny,
    Ask,
    Allow,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Canvas,
    LocalCanvas,
    ServiceCommands,
    Create,
    Host,
    Service,
    Forward,
    Delete,
    RunLocal,
    RunRemote,
    RunDynamic,
    RunService,
    OpenService,
    OpenProxyBrowser,
    Develop,
    FileDelete,
    Relay,
    Upload,
    Download,
    ThemeRead,
    ThemeCreate,
    ThemeSwitch,
    ThemeEdit,
    ThemeDelete,
    FileRead,
    FileWrite,
    Pty,
    PtyInput,
    CommandRead,
    Query,
    Exec,
    TerminalRead,
    TerminalSend,
    TerminalExecute,
    TerminalOpen,
    TerminalAttach,
    TerminalClose,
    ExecRisk,
}
const SOFTWARE_CAPS: [Capability; 13] = {
    use Capability::*;
    [
        Create,
        Host,
        Service,
        Forward,
        Delete,
        ServiceCommands,
        Canvas,
        LocalCanvas,
        ThemeRead,
        ThemeCreate,
        ThemeSwitch,
        ThemeEdit,
        ThemeDelete,
    ]
};
const SSH_CAPS: [Capability; 21] = {
    use Capability::*;
    [
        RunLocal,
        RunRemote,
        RunDynamic,
        RunService,
        Develop,
        FileDelete,
        Upload,
        Download,
        FileRead,
        FileWrite,
        TerminalRead,
        TerminalSend,
        TerminalExecute,
        TerminalOpen,
        TerminalAttach,
        TerminalClose,
        Query,
        Exec,
        ExecRisk,
        OpenService,
        OpenProxyBrowser,
    ]
};
const LOCAL_TARGET: &str = "local";
const LOCAL_CAPS: [Capability; 12] = {
    use Capability::*;
    [
        Query,
        Exec,
        ExecRisk,
        TerminalOpen,
        TerminalAttach,
        TerminalRead,
        TerminalSend,
        TerminalExecute,
        TerminalClose,
        FileRead,
        FileWrite,
        FileDelete,
    ]
};
fn forced_confirmation(cap: Capability) -> bool {
    matches!(
        cap,
        Capability::Delete
            | Capability::FileDelete
            | Capability::ExecRisk
            | Capability::ThemeDelete
            | Capability::TerminalExecute
            | Capability::RunRemote
    )
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct HostGrant {
    // In-memory receipts are revoked when the desktop changes this record's visibility.
    #[serde(skip)]
    view_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    visibility: Option<Mode>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ssh_route: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    reviewed_forwards: BTreeMap<String, String>,
    // Explicit capability settings can authorize a different route than the host default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    capability_routes: BTreeMap<Capability, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    directories: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    directory_route: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    project_roots: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    project_route: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    roots: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    read_route: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    write_roots: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    write_route: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_defaults: Option<remote::project::Spec>,
    identity: String,
    modes: BTreeMap<Capability, Mode>,
}
impl HostGrant {
    fn add_directory(&mut self, route: String, path: String) -> Result<(), String> {
        if self.directory_route != route {
            self.directories.clear();
            self.directory_route = route;
        }
        self.directories.insert(path);
        if self.directories.len() > 32 {
            return Err("grant_limit".into());
        }
        Ok(())
    }
}
fn initial_policy_preset() -> Option<Preset> {
    Some(Preset::HighRisk)
}

fn initial_local_access() -> Mode {
    Mode::Ask
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Agent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preset: Option<Preset>,
    #[serde(default = "initial_policy_preset")]
    software_preset: Option<Preset>,
    #[serde(default = "initial_policy_preset")]
    ssh_preset: Option<Preset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    host_presets: BTreeMap<String, Preset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    account_policies: BTreeMap<String, permissions::AccountScope>,
    #[serde(skip)]
    temporary_accounts: BTreeMap<String, permissions::TemporaryAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    create_override: Option<Mode>,
    #[serde(default)]
    preset_host_access: bool,
    #[serde(default)]
    unified_ssh: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_default: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    inventory_modes: BTreeMap<permissions::Inventory, Mode>,
    #[serde(default)]
    discover_hosts: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    excluded_hosts: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    local_directories: BTreeSet<std::path::PathBuf>,
    #[serde(default = "initial_local_access")]
    local_access: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_preset: Option<Preset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    local_modes: BTreeMap<Capability, Mode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    local_fixed_commands: Vec<Vec<String>>,

    name: String,
    create: Mode,
    caps: BTreeSet<Capability>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    general_modes: BTreeMap<Capability, Mode>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    legacy_config: BTreeMap<String, (String, BTreeMap<Capability, Mode>)>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    selected_hosts_only: BTreeSet<Capability>,
    hosts: BTreeMap<String, HostGrant>,
    receipts: Vec<(String, Value)>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default)]
    direct_access: bool,
    enabled: bool,
    revision: u64,
    agents: BTreeMap<String, Agent>,
}
impl Capability {
    // Keep the previous keys readable so unrelated settings still load.
    fn retired(self) -> bool {
        matches!(self, Self::Pty | Self::PtyInput | Self::CommandRead)
    }

    fn available_to(self, agent: &Agent) -> bool {
        self != Self::Relay || !agent.managed_policy()
    }

    fn configuration(self) -> bool {
        matches!(
            self,
            Self::Host | Self::Service | Self::Forward | Self::ServiceCommands | Self::Delete
        )
    }
    fn ssh(self) -> bool {
        self.host_scoped() && !self.configuration()
    }
    fn host_scoped(self) -> bool {
        !matches!(
            self,
            Self::ThemeRead
                | Self::ThemeCreate
                | Self::ThemeSwitch
                | Self::ThemeEdit
                | Self::ThemeDelete
                | Self::Canvas
                | Self::LocalCanvas
                | Self::Create
        )
    }
}
impl Policy {
    pub(crate) fn migrate_service_id(&mut self, host: &str, old: &str, new: &str) {
        if old == new {
            return;
        }
        for agent in self.agents.values_mut() {
            if let Some(scope) = agent.account_policies.get_mut(host) {
                for account in scope.accounts.values_mut() {
                    account.service_actions.remove(new);
                    if let Some(actions) = account.service_actions.remove(old) {
                        // The original revision remains bound to the reviewed command and route.
                        account.service_actions.insert(new.to_owned(), actions);
                    }
                }
            }
        }
    }

    pub(crate) fn new_install() -> Self {
        Self {
            enabled: true,
            direct_access: true,
            ..Default::default()
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn empty(&self) -> bool {
        !self.enabled && self.agents.is_empty() && self.revision == 0
    }
    pub(super) fn missing_sources(&self, hosts: &[Host]) -> BTreeSet<String> {
        self.agents
            .values()
            .flat_map(|a| a.hosts.keys())
            .filter(|id| id.starts_with("ssh:") && !hosts.iter().any(|h| &h.id == *id))
            .cloned()
            .collect()
    }
    pub(super) fn forget_host(&mut self, id: &str) {
        for a in self.agents.values_mut() {
            a.hosts.remove(id);
            a.host_presets.remove(id);
            a.account_policies.remove(id);
            a.temporary_accounts.remove(id);
            a.legacy_config.remove(id);
            a.excluded_hosts.remove(id);
        }
        if !self.empty() {
            self.revision += 1
        }
    }
}
struct Pair {
    name: String,
    code: Option<String>,
}
struct Plan {
    draft: Draft,
    base: String,
    ids: [String; 3],
    summary: Value,
}
enum Work {
    HumanInput {
        submitted: bool,
        local: bool,
        session: String,
        finish: crate::terminal::InputFinish,
    },
    HostList(permissions::HostList),
    Inventory(permissions::Inventory),
    Theme(theme::Job),
    Canvas(canvas::Job),
    Pair(Pair),
    Plan(Box<Plan>),
    Remote(Box<remote::Job>),
    Local(Box<local::Job>),
    Done(Value),
}
struct Entry {
    owner: String,
    when: Instant,
    waiting: bool,
    work: Work,
    completed_scope: Option<remote::Scope>,
    completed_local: Option<local::Receipt>,
    disclosed_hosts: Option<HostDisclosure>,
    disclosed_inventory: Option<(permissions::Inventory, String)>,
    desktop_read: Option<DesktopRead>,
    temporary_hosts: Option<TemporaryHosts>,
}

enum DesktopRead {
    Canvas(canvas::Action),
    Theme,
}

impl DesktopRead {
    fn allowed(&self, config: &Config, hosts: &[Host], owner: &str) -> bool {
        match self {
            Self::Canvas(action) => action.resolve(config, hosts, owner).is_ok(),
            Self::Theme => config
                .agent_access
                .agents
                .get(owner)
                .is_some_and(|a| theme::Action::List.allowed(a)),
        }
    }
}

struct HostDisclosure {
    since: Instant,
    hosts: BTreeMap<String, String>,
    receipt: Option<HostListReceipt>,
}

impl HostDisclosure {
    fn covers(&self, agent: &Agent, host: &Host) -> bool {
        self.since.elapsed() < TTL
            && agent.host_visibility(host) != Mode::Deny
            && agent
                .hosts
                .get(&host.id)
                .is_some_and(|g| self.hosts.get(&host.id) == Some(&g.view_token))
    }
}

#[derive(Clone, PartialEq, Eq)]
enum HostListReceipt {
    Hosts,
    Logins,
    ForwardStatus { rule: String, key: String },
}

struct TemporaryHosts {
    routes: BTreeMap<String, String>,
}
#[derive(Default)]
pub(super) struct Requests {
    entries: BTreeMap<String, Entry>,
    stopping_forwards: BTreeMap<String, String>,
    tasks: BTreeMap<String, Arc<remote::project::Task>>,
    write_conflicts: BTreeSet<String>,
}
const TTL: Duration = Duration::from_secs(300);
impl Entry {
    fn cancel_remote(&mut self, id: &str) {
        if let Work::Remote(job) = &self.work {
            let result = job.cancel_result();
            let mut reply = json!({"status":"cancelled","operationId":id});
            if !result.is_null() {
                reply["result"] = result;
            }
            self.finish(reply);
        }
    }

    fn cancel_human_input(&mut self, id: &str) {
        let mut reply = json!({"status":"cancelled","operationId":id});
        if let Work::HumanInput {
            submitted: true,
            local,
            ..
        } = self.work
        {
            let outcome = if local { "outcome" } else { "remoteOutcome" };
            reply["result"] = json!({"submitted":true,(outcome):"unknown"});
        }
        self.finish(reply);
    }

    fn deny(&mut self, id: &str) {
        let mut response = json!({"status":"denied","operationId":id});
        if matches!(&self.work, Work::Remote(job) if job.write_submitted())
            || matches!(&self.work, Work::Done(v) if v["result"]["remoteOutcome"] == "unknown")
        {
            response["result"] = json!({"remoteOutcome":"unknown"});
        } else if let Work::Local(job) = &self.work {
            let result = job.cancel_result();
            if !result.is_null() {
                response["result"] = result;
            }
        } else if let Work::Done(reply) = &self.work {
            if reply["result"]["outcome"] == "unknown" {
                response["result"] = reply["result"].clone();
            }
        }
        self.finish(response);
    }
    fn finish(&mut self, result: Value) {
        self.desktop_read = match &self.work {
            Work::Canvas(j) if result["status"] == "completed" && j.action.reads_layout() => {
                Some(DesktopRead::Canvas(j.action.clone()))
            }
            Work::Theme(j)
                if result["status"] == "completed"
                    && matches!(j.action, theme::Action::List | theme::Action::Show { .. }) =>
            {
                Some(DesktopRead::Theme)
            }
            _ => None,
        };
        if let Work::Remote(j) = &self.work {
            self.completed_scope = Some(j.receipt_scope());
        }
        self.completed_local = match &self.work {
            Work::Local(job)
                if matches!(result["status"].as_str(), Some("completed" | "error")) =>
            {
                job.receipt()
            }
            _ => None,
        };
        self.when = Instant::now();
        self.waiting = false;
        self.work = Work::Done(result);
    }
}
impl Requests {
    fn can_disclose(&self, owner: &str, agent: &Agent, h: &Host) -> bool {
        match agent.host_visibility(h) {
            Mode::Allow => true,
            Mode::Deny => false,
            Mode::Ask if agent.unified_ssh => false,
            Mode::Ask => self.entries.values().any(|entry| {
                entry.owner == owner
                    && entry
                        .disclosed_hosts
                        .as_ref()
                        .is_some_and(|scope| scope.covers(agent, h))
            }),
        }
    }
    fn temporary_host(
        &self,
        owner: &str,
        host: &str,
        route: &str,
        policy_key: &str,
    ) -> Option<&str> {
        let key = digest(&(route, policy_key));
        self.entries.iter().find_map(|(id, entry)| {
            (entry.owner == owner
                && entry.when.elapsed() < TTL
                && entry
                    .temporary_hosts
                    .as_ref()
                    .is_some_and(|grant| grant.routes.get(host) == Some(&key)))
            .then_some(id.as_str())
        })
    }

    pub(super) fn cancel_oneshots(&mut self) {
        for task in self.tasks.values() {
            task.end("revoked");
        }
        for (id, e) in &mut self.entries {
            if let Work::Local(job) = &e.work {
                job.cancel.cancel();
                let result = job.cancel_result();
                e.finish(json!({"status":"cancelled","operationId":id,"result":result}));
            } else if let Work::Remote(job) = &e.work {
                if job.is_oneshot() {
                    let result = job.cancel_result();
                    e.finish(json!({"status":"cancelled","operationId":id,"result":result}));
                }
            }
        }
    }
    fn prune(&mut self) {
        remote::project::prune(self);
        for entry in self.entries.values_mut() {
            let expirable = matches!(
                entry.work,
                Work::Pair(_)
                    | Work::Theme(_)
                    | Work::Canvas(_)
                    | Work::HostList(_)
                    | Work::Inventory(_)
            ) || entry.waiting
                || matches!(entry.work, Work::Plan(_));
            if expirable && entry.when.elapsed() >= TTL {
                entry.finish(json!({"status":"expired"}));
            }
        }
        self.entries
            .retain(|_, e| !matches!(e.work, Work::Done(_)) || e.when.elapsed() < TTL);
    }
    fn insert(&mut self, owner: &str, work: Work, waiting: bool) -> Result<String, String> {
        const ACTIVE_LIMIT: usize = 256;
        const RECEIPT_LIMIT: usize = 256;
        let active = self
            .entries
            .values()
            .filter(|e| !matches!(e.work, Work::Done(_)));
        let active_count = active.clone().count();
        if active_count >= ACTIVE_LIMIT || active.filter(|e| e.owner == owner).count() >= 16 {
            return Err("request_limit".into());
        }
        // Completed results have their own bounded cache. Evict only the
        // oldest results under pressure, preserving every live operation.
        let completed = self.entries.len() - active_count;
        if completed > RECEIPT_LIMIT {
            let mut receipts: Vec<_> = self
                .entries
                .iter()
                .filter(|(_, e)| matches!(e.work, Work::Done(_)))
                .map(|(id, e)| (e.when, id))
                .collect();
            let (oldest, _, _) = receipts.select_nth_unstable(completed - RECEIPT_LIMIT);
            let expired: Vec<_> = oldest.iter().map(|(_, id)| (*id).clone()).collect();
            for id in expired {
                self.entries.remove(&id);
            }
        }
        let id = new_id();
        self.entries.insert(
            id.clone(),
            Entry {
                owner: owner.into(),
                work,
                completed_scope: None,
                completed_local: None,
                disclosed_hosts: None,
                disclosed_inventory: None,
                desktop_read: None,
                temporary_hosts: None,
                when: Instant::now(),
                waiting,
            },
        );
        Ok(id)
    }
    fn entry(&mut self, owner: &str, id: &str) -> Result<&mut Entry, String> {
        self.entries
            .get_mut(id)
            .filter(|e| e.owner == owner)
            .ok_or_else(|| "unknown_operation".into())
    }
}
fn identity(host: &Host) -> String {
    digest(&(
        &host.id,
        &host.address,
        host.port,
        &host.default_login_id,
        &host.user,
        &host.proxy_jump,
        &host.logins,
        &host.auth_method,
        &host.identity_files,
        &host.identity_agent,
    ))
}
fn managed(c: &Config, host: &Host) -> bool {
    !host.hidden
        && host.diagnostics.is_empty()
        && (c.hosts.iter().any(|h| h.id == host.id)
            || c.host_metadata.contains_key(&host.id)
            || c.rules.iter().any(|r| r.host_id == host.id))
}
fn grant<'a>(agent: &'a Agent, h: &Host) -> Option<&'a HostGrant> {
    agent
        .hosts
        .get(&h.id)
        .filter(|g| agent.preset.is_some() || g.identity == identity(h))
}
fn has_login_scope(agent: &Agent, host: &Host) -> bool {
    agent.host_visibility(host) == Mode::Allow
        || (agent.hosts.contains_key(&host.id) && agent.host_visibility(host) != Mode::Deny)
}
fn config_mode(agent: &Agent, cap: Capability, host: Option<&Host>) -> Mode {
    if agent.managed_policy() {
        return agent.general_mode(cap);
    }
    if agent.preset.is_some() {
        let general = agent.general_mode(cap);
        if agent.general_modes.get(&cap) == Some(&Mode::Deny) {
            return Mode::Deny;
        }
        return host
            .and_then(|h| {
                grant(agent, h)
                    .and_then(|g| g.modes.get(&cap).copied())
                    .or_else(|| {
                        agent
                            .legacy_config
                            .get(&h.id)
                            .filter(|(key, _)| *key == identity(h))
                            .and_then(|(_, modes)| modes.get(&cap).copied())
                    })
            })
            .unwrap_or(general);
    }
    if !agent.caps.contains(&cap) {
        return Mode::Deny;
    }
    if let Some(mode) = agent.general_modes.get(&cap) {
        return *mode;
    }
    let Some(host) = host else {
        return agent.create;
    };
    if let Some((key, modes)) = agent.legacy_config.get(&host.id) {
        return if key == &identity(host) {
            modes.get(&cap).copied().unwrap_or_default()
        } else {
            Mode::Deny
        };
    }
    grant(agent, host)
        .and_then(|g| g.modes.get(&cap).copied())
        .unwrap_or_default()
}

// Inventory for editing local definitions, independent of the SSH endpoint listing.
fn config_inventory(agent: &Agent, cfg: &Config, hosts: &[Host]) -> Value {
    let mut cards = Vec::new();
    let mut service_hosts = BTreeSet::new();
    let mut forward_hosts = BTreeMap::new();
    for host in hosts.iter().filter(|h| managed(cfg, h)) {
        let allowed = |cap| {
            agent.preset.is_some()
                || agent
                    .inventory_modes
                    .contains_key(&permissions::Inventory::ConfigInventory)
                || config_mode(agent, cap, Some(host)) != Mode::Deny
        };
        let services = allowed(Capability::Service);
        let forwards = allowed(Capability::Forward);
        if services {
            service_hosts.insert(host.id.as_str());
        }
        if forwards {
            forward_hosts.insert(&host.id, host);
        }
        if services || forwards || allowed(Capability::Host) {
            cards.push(json!({"id":host.id,"name":host.name}));
        }
    }
    let mut forwards = Vec::new();
    let mut rules_by_endpoint: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for rule in &cfg.rules {
        if let Some(&host) = forward_hosts.get(&rule.host_id) {
            forwards.push(json!({"id":rule.id,"name":rule.name,"hostId":rule.host_id,"kind":rule.kind,"serviceProtocol":rule.service_protocol}));
            if rule.kind == crate::model::ForwardKind::L {
                rules_by_endpoint
                    .entry((rule.host_id.as_str(), rule.target_port))
                    .or_default()
                    .push((rule, host));
            }
        }
    }
    let services: Vec<_> = cfg
        .services
        .iter()
        .filter_map(|service| {
            let host_id = service.owner_host()?;
            if !service_hosts.contains(host_id) {
                return None;
            }
            let start_forward_ids: BTreeSet<_> = service
                .port
                .and_then(|port| rules_by_endpoint.get(&(host_id, port)))
                .into_iter()
                .flatten()
                .filter(|(rule, host)| {
                    remote::open_service::saved_service_forward(service, rule, host)
                })
                .map(|(rule, _)| &rule.id)
                .collect();
            Some(
                json!({"id":service.id,"name":service.name,"hostId":host_id,"hostIds":[host_id],
                "directProtocol":service.direct_protocol,"startForwardIds":start_forward_ids}),
            )
        })
        .collect();
    json!({"status":"ok","hosts":cards,"services":services,"forwards":forwards})
}

fn preserve_config(agent: &mut Agent, host: &Host) {
    if agent.legacy_config.contains_key(&host.id)
        || !agent
            .caps
            .iter()
            .any(|c| c.configuration() && !agent.general_modes.contains_key(c))
    {
        return;
    }
    let modes = grant(agent, host)
        .map(|g| {
            g.modes
                .iter()
                .filter(|(c, _)| c.configuration())
                .map(|(c, m)| (*c, *m))
                .collect()
        })
        .unwrap_or_default();
    agent
        .legacy_config
        .insert(host.id.clone(), (identity(host), modes));
}

fn enable_for_selected_host(agent: &mut Agent, cap: Capability) {
    if agent.caps.insert(cap) {
        for g in agent.hosts.values_mut() {
            g.modes.remove(&cap);
        }
        agent.selected_hosts_only.insert(cap);
    }
}

fn set_general(agent: &mut Agent, cap: Capability, mode: Mode) {
    if mode == Mode::Deny {
        agent.caps.remove(&cap);
    } else {
        agent.caps.insert(cap);
    }
    agent.general_modes.insert(cap, mode);
}

fn add_discovered_host(agent: &mut Agent, host: &Host) {
    agent.hosts.insert(
        host.id.clone(),
        HostGrant {
            identity: identity(host),
            modes: agent
                .caps
                .iter()
                .filter(|cap| {
                    cap.host_scoped()
                        && !agent.general_modes.contains_key(cap)
                        && !agent.selected_hosts_only.contains(cap)
                })
                .map(|cap| (*cap, Mode::Ask))
                .collect(),
            ..Default::default()
        },
    );
}
fn forward_runtime_login(agent: &Agent, runtime: &crate::model::Runtime) -> Option<String> {
    if agent.managed_policy() || runtime.run_id.starts_with("agent:") {
        runtime.host_snapshot.as_ref().map(Host::login_id)
    } else {
        None
    }
}

fn forward_status(
    state: &AppState,
    agent: &Agent,
    hosts: &[Host],
    host: &Host,
    rule: &crate::model::Rule,
) -> Result<Value, String> {
    let runtimes = state.runtimes.lock().unwrap();
    let runtime = runtimes.get(&rule.id);
    let phase = runtime.map_or("stopped", |r| r.status.as_str());
    let mut address = None;
    let mut port = None;
    if let Some(rt) = runtime.filter(|r| r.status == "listening") {
        let mut route = rt.jump_snapshots.clone();
        route.push(rt.host_snapshot.clone().ok_or("scope_changed")?);
        let login = forward_runtime_login(agent, rt);
        let endpoint = agent.resolve_login(host, login.as_deref())?;
        let expected =
            crate::service_control::identity(&remote::resolved_route(agent, hosts, &endpoint)?);
        if expected != crate::service_control::identity(&route) {
            return Err("scope_changed".into());
        }
        let remote = rt
            .active_route
            .as_ref()
            .filter(|route| route.kind == crate::model::ForwardKind::R);
        address = rt
            .bound_address
            .map(|ip| ip.to_string())
            .or_else(|| remote.map(|r| r.bind_address.clone()));
        port = rt.bound_port.or_else(|| remote.map(|r| r.bind_port));
    }
    let reconnect = runtime.is_some_and(|runtime| {
        if runtime.configuration_changed {
            return true;
        }
        let mut configured = rule.clone();
        if let Some(login) = forward_runtime_login(agent, runtime) {
            configured.login_identity_id = Some(login);
        } else {
            configured.resolve_host_login(host);
        }
        state
            .runtime_rules
            .lock()
            .unwrap()
            .get(&rule.id)
            .is_some_and(|active| !configured.same_connection(active))
    });
    let fixed = rule.kind != crate::model::ForwardKind::D;
    let visible = fixed && rule.service_protocol.is_some();
    let (reason, hint) = if !fixed {
        (
            Some("proxy_browser_required"),
            Some("Use forward open-browser for a listening D (SOCKS5) forward."),
        )
    } else if !visible {
        (Some("service_protocol_required"), Some("For a known VNC endpoint, use forward open ID --vnc after the forward is listening. To enable the desktop button, save forward.serviceProtocol using config preview and config apply."))
    } else if crate::service::remote_loopback(rule) {
        (Some("remote_loopback"), Some("The R forward listens on the SSH server's loopback and cannot be opened from this computer."))
    } else if phase != "listening" {
        (
            Some("forward_not_listening"),
            Some("Start the forward and wait for it to listen."),
        )
    } else if reconnect {
        (
            Some("forward_reconnect_required"),
            Some("Reconnect the forward using its current connection settings."),
        )
    } else {
        (None, None)
    };
    Ok(json!({
        "ruleId":rule.id,"hostId":host.id,"kind":rule.kind,"phase":phase,
        "address":address,"port":port,"serviceProtocol":rule.service_protocol,
        "configurationChanged":reconnect,
        "failure":runtime.and_then(|r| r.error_kind),
        "message":runtime.map(|r| &r.message),
        "retryCount":runtime.map(|r| r.retry_count),
        "retryAt":runtime.and_then(|r| r.retry_at),
        "desiredRunning":runtime.is_some_and(|r| r.desired_running),
        "targetHealth":runtime.map(|r| &r.target_health),
        "openServiceButton":{"visible":visible,"enabled":reason.is_none(),"reason":reason,"hint":hint}
    }))
}

fn login_items(host: &Host) -> Result<Value, String> {
    let current = host.default_login()?.login_id();
    let items: Vec<_> = draft::login_choices(host).collect();
    Ok(json!({"currentLoginId":current,"defaultLoginId":host.default_login_id,"items":items}))
}

fn agent_login_items(agent: &Agent, host: &Host) -> Result<Value, String> {
    if !agent.managed_policy() {
        return login_items(host);
    }
    let current = agent
        .resolve_login(host, None)
        .ok()
        .map(|login| login.login_id());
    let items = draft::login_choices(host)
        .filter(|login| agent.resolve_login(host, Some(&login.id)).is_ok())
        .collect::<Vec<_>>();
    let default = current.as_ref().filter(|id| {
        agent
            .account_policies
            .get(&host.id)
            .and_then(|scope| scope.default_login.as_ref())
            == Some(id)
    });
    Ok(json!({"currentLoginId":current, "defaultLoginId":default, "items":items}))
}

#[allow(clippy::too_many_arguments)]
fn login_switch(
    state: &AppState,
    cfg: &mut Config,
    hosts: &[Host],
    requests: &mut Requests,
    owner: &str,
    host: String,
    login: String,
    resume: Option<&str>,
) -> Result<Value, String> {
    let agent = &cfg.agent_access.agents[owner];
    let draft = Draft {
        host_id: Some(host),
        login_id: Some(login),
        ..Draft::default()
    };
    let (_, host) = authorized(agent, cfg, hosts, &draft)?;
    let ids = [new_id(), new_id(), new_id()];
    let result = draft.prepare(state, &mut cfg.clone(), host, hosts, &ids)?;
    let current = host.ok_or("denied")?.default_login()?.login_id();
    if result["login"]["id"] == current {
        return Ok(json!({"status":"ok","result":result}));
    }
    let plan = Plan {
        base: plan_base(cfg, hosts, host, &draft, agent),
        summary: summary(cfg, hosts, host, &draft),
        draft,
        ids,
    };
    let id = if let Some(id) = resume {
        requests.entry(owner, id)?.work = Work::Plan(Box::new(plan));
        id.to_owned()
    } else {
        requests.insert(owner, Work::Plan(Box::new(plan)), false)?
    };
    apply(state, cfg, &id, requests.entry(owner, &id)?, None)
}

fn authorized<'a>(
    agent: &Agent,
    c: &Config,
    hosts: &'a [Host],
    d: &Draft,
) -> Result<(Mode, Option<&'a Host>), String> {
    let host = if let Some(id) = &d.host_id {
        Some(
            hosts
                .iter()
                .find(|h| &h.id == id && managed(c, h))
                .ok_or("denied")?,
        )
    } else {
        None
    };
    if host.is_none() && d.host.is_none() {
        return Err("invalid_draft".into());
    }
    let mut mode = if d.login_id.is_some() {
        if !host.is_some_and(|h| has_login_scope(agent, h)) {
            return Err("denied".into());
        }
        Mode::Ask
    } else {
        Mode::Allow
    };
    for cap in d.needs(c) {
        let m = if cap == Capability::Create {
            agent.general_mode(Capability::Create)
        } else {
            config_mode(agent, cap, host)
        };
        mode = mode.min(m);
    }
    if let Some(id) = d.deleted_service() {
        let s = c.services.iter().find(|s| s.id == id).ok_or("denied")?;
        if !host.is_some_and(|h| s.owner_host() == Some(h.id.as_str())) {
            return Err("denied".into());
        }
        let scope = |id: &str, cap| {
            hosts
                .iter()
                .find(|h| h.id == id && managed(c, h))
                .map_or(Mode::Deny, |h| config_mode(agent, cap, Some(h)))
        };
        let owner = s.owner_host().ok_or("denied")?;
        mode = mode
            .min(scope(owner, Capability::Delete))
            .min(scope(owner, Capability::Service));
        let impact = super::command_api::ServiceDeletionImpact::collect(c, &BTreeSet::from([id]));
        for rule in &impact.forwards {
            mode = mode
                .min(scope(&rule.host_id, Capability::Delete))
                .min(scope(&rule.host_id, Capability::Forward));
        }
        for linked in &impact.unlinked_services {
            let service = c
                .services
                .iter()
                .find(|s| s.id == linked.id)
                .ok_or("denied")?;
            mode = mode.min(scope(
                service.owner_host().ok_or("denied")?,
                Capability::Service,
            ));
        }
    }
    if mode == Mode::Deny {
        return Err("denied".into());
    }
    Ok((mode, host))
}
fn read_route(hosts: &[Host], host: &Host) -> Result<String, String> {
    Ok(crate::service_control::identity(&ssh_route(hosts, host)?))
}

fn ssh_route(hosts: &[Host], host: &Host) -> Result<Vec<Host>, String> {
    let login = host.default_login()?;
    let mut route = crate::model::resolve_jumps(hosts, &login)?;
    route.push(login);
    if route.iter().any(|h| !h.diagnostics.is_empty()) {
        return Err("route_unavailable".into());
    }
    Ok(route)
}
fn read_agent_route(agent: &Agent, hosts: &[Host], endpoint: &Host) -> Result<String, String> {
    if !agent.managed_policy() {
        return read_route(hosts, endpoint);
    }
    Ok(crate::service_control::identity(&remote::resolved_route(
        agent, hosts, endpoint,
    )?))
}

fn scoped_grant<'a>(agent: &'a Agent, host: &Host) -> Option<&'a HostGrant> {
    if agent.managed_policy() {
        agent.account_grant(host)
    } else {
        grant(agent, host)
    }
}

pub(super) fn directory_picker_route(
    state: &AppState,
    owner: &str,
    host_id: &str,
    login: Option<&str>,
) -> Result<Vec<Host>, String> {
    let config = state.config.lock().unwrap();
    let agent = config
        .agent_access
        .agents
        .get(owner)
        .filter(|_| config.agent_access.enabled)
        .ok_or("denied")?;
    let hosts = state.configured_hosts(&config);
    let host = hosts
        .iter()
        .find(|h| h.id == host_id && managed(&config, h))
        .ok_or("unknown_host")?;
    let endpoint = agent.resolve_login(host, login)?;
    remote::resolved_route(agent, &hosts, &endpoint)
}

fn edit_account_directory(
    agent: &mut Agent,
    hosts: &[Host],
    host: &Host,
    login: Option<&str>,
    path: String,
    route: Option<String>,
) -> Result<(), String> {
    if !remote::project::safe(&path) {
        return Err("invalid_project_directory".into());
    }
    let endpoint = agent.resolve_login(host, login)?;
    let current = read_agent_route(agent, hosts, &endpoint)?;
    let grant = agent
        .account_grant_mut(&endpoint)
        .ok_or("account_not_allowed")?;
    if let Some(route) = route {
        if route != current {
            return Err("scope_changed".into());
        }
        grant.add_directory(route, path)?;
    } else {
        grant.directories.remove(&path);
        grant.project_roots.remove(&path);
        grant.roots.remove(&path);
        grant.write_roots.remove(&path);
    }
    Ok(())
}

fn current_roots<'a>(
    agent: &'a Agent,
    hosts: &[Host],
    host: &Host,
    write: bool,
) -> Option<&'a BTreeSet<String>> {
    let g = scoped_grant(agent, host)?;
    let (roots, route) = if write {
        (&g.write_roots, &g.write_route)
    } else {
        (&g.roots, &g.read_route)
    };
    (!roots.is_empty() && read_agent_route(agent, hosts, host).is_ok_and(|id| &id == route))
        .then_some(roots)
}
fn project_roots<'a>(
    agent: &'a Agent,
    hosts: &[Host],
    host: &Host,
) -> Option<&'a BTreeSet<String>> {
    let g = scoped_grant(agent, host)?;
    (!g.project_roots.is_empty()
        && read_agent_route(agent, hosts, host).is_ok_and(|route| route == g.project_route))
    .then_some(&g.project_roots)
}
fn directories<'a>(agent: &'a Agent, hosts: &[Host], host: &Host) -> Option<&'a BTreeSet<String>> {
    let grant = scoped_grant(agent, host)?;
    (!grant.directories.is_empty()
        && read_agent_route(agent, hosts, host).is_ok_and(|route| route == grant.directory_route))
    .then_some(&grant.directories)
}
fn set_directory(
    g: &mut HostGrant,
    route: &str,
    path: &str,
    write: bool,
    enabled: bool,
) -> Result<(), String> {
    let (roots, bound) = if write {
        (&mut g.write_roots, &mut g.write_route)
    } else {
        (&mut g.roots, &mut g.read_route)
    };
    if bound != route {
        roots.clear();
    }
    if enabled {
        roots.insert(path.into());
    } else {
        roots.remove(path);
    }
    if roots.len() > 32 {
        return Err("grant_limit".into());
    }
    *bound = if roots.is_empty() {
        String::new()
    } else {
        route.into()
    };
    Ok(())
}
fn visible_directories<'a>(
    agent: &'a Agent,
    hosts: &[Host],
    h: &Host,
    cap: Capability,
) -> Vec<&'a String> {
    if agent.ssh_mode_for(h, cap) == Mode::Deny {
        return Vec::new();
    }
    current_roots(agent, hosts, h, cap == Capability::FileWrite)
        .into_iter()
        .chain(directories(agent, hosts, h))
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
fn permission_preview_key(cfg: &Config, hosts: &[Host]) -> String {
    digest(&(cfg.agent_access.revision, &cfg.rules, &cfg.services, hosts))
}

fn permission_view(c: &Config, hosts: &[Host]) -> Vec<Value> {
    let p = &c.agent_access;
    let uniform_preview = permission_preview_key(c, hosts);
    let exposed_forwards: Vec<_> = c
        .rules
        .iter()
        .filter_map(|r| {
            let cap = permissions::exposed_capability(r)?;
            let host = hosts.iter().find(|h| h.id == r.host_id && managed(c, h))?;
            Some(json!({"cap":cap,"host":host.id}))
        })
        .collect();
    p
        .agents
        .iter()
        .map(|(id, agent)| {
            let public_modes = |modes: &BTreeMap<Capability, Mode>| modes.iter()
                .filter(|(cap, _)| cap.available_to(agent))
                .map(|(&cap, &mode)| (cap, mode))
                .collect::<BTreeMap<_,_>>();
            let grants: BTreeMap<_, _> = hosts
                .iter()
                .filter(|host| managed(c, host))
                .filter_map(|host| grant(agent, host).map(|g| (&host.id, public_modes(&g.modes))))
                .collect();
            let roots = |write| hosts
                .iter()
                .filter_map(|h| current_roots(agent, hosts, h, write).map(|roots| (&h.id, roots)))
                .collect::<BTreeMap<_,_>>();
            let visibility = hosts.iter().filter(|h|managed(c,h))
                .map(|h| {
                    let mode = agent.host_visibility(h);
                    let explicit = agent.excluded_hosts.contains(&h.id)
                        || agent.hosts.get(&h.id).is_some_and(|g|g.visibility.is_some() || (agent.preset.is_none() && mode==Mode::Allow));
                    (&h.id, json!({"mode":mode,"explicit":explicit}))
                }).collect::<BTreeMap<_,_>>();
            let default_ssh = SSH_CAPS.iter().map(|cap|(*cap,agent.general_mode(*cap))).collect::<BTreeMap<_,_>>();
            let ssh_modes = hosts.iter().filter(|h| managed(c,h)).map(|h| {
                let values = SSH_CAPS.iter().map(|cap|(*cap,if agent.managed_policy() {
                    agent.inherited_ssh_mode(h,*cap)
                } else if grant(agent,h).is_some() || agent.host_visibility(h)==Mode::Deny {
                    agent.ssh_mode(h,*cap)
                } else { default_ssh[cap] })).collect::<BTreeMap<_,_>>();
                (&h.id,values)
            }).collect::<BTreeMap<_,_>>();
            let general = SOFTWARE_CAPS
                .into_iter().map(|cap|(cap, if cap.configuration() {config_mode(agent,cap,None)} else {agent.general_mode(cap)}))
                .collect::<BTreeMap<_,_>>();
            json!({
                "directories":hosts.iter().filter(|h|managed(c,h)).filter_map(|h| directories(agent,hosts,h).map(|roots|(&h.id,roots))).collect::<BTreeMap<_,_>>(),
                "projectRoots":hosts.iter().filter(|h|managed(c,h)).filter_map(|h| project_roots(agent,hosts,h).map(|roots|(&h.id,roots))).collect::<BTreeMap<_,_>>(),
                "roots":roots(false),"writeRoots":roots(true),"id":id, "name":agent.name, "icon":agent.icon, "create":agent.general_mode(Capability::Create),
                "defaultPreset":agent.default_preset(), "softwarePreset":agent.software_preset.or(agent.preset), "sshPreset":agent.ssh_preset.or(agent.preset),
                "supportsManagedAccounts":agent.managed_policy(), "hostPresets":agent.host_presets, "accountPolicies":hosts.iter().filter(|h| managed(c,h))
                    .map(|h|(&h.id, agent.account_snapshot(c,hosts,h))).collect::<BTreeMap<_,_>>(),
                "preset":agent.preset, "visibility":visibility, "nextUniformAccess":agent.default_host_access(), "unifiedSsh":agent.unified_ssh,"permissionPreview":uniform_preview,"customPreset":agent.custom_permissions(),"exposedForwards":exposed_forwards,"hostDefault":agent.host_default, "effectiveHostDefault":agent.default_host_access(), "presetHostAccess":agent.preset_host_access, "sshDefaults":default_ssh,
                "localDirectories":agent.local_directories,
                "localAccess":agent.local_access,"localPreset":agent.local_preset,
                "localModes":agent.local_modes,
                "effectiveLocal":LOCAL_CAPS.map(|cap|(cap,agent.local_operation_mode(cap))).into_iter().collect::<BTreeMap<_,_>>(),
                "localFixedCommands":agent.local_fixed_commands.iter().map(|argv|json!({"argv":argv})).collect::<Vec<_>>(),
                "effectiveGeneral":general,"effectiveSsh":ssh_modes,"createOverride":agent.create_override,
                "inventoryModes":agent.inventory_modes,"inventoryDefaults":([permissions::Inventory::CanvasInventory,permissions::Inventory::ConfigInventory].map(|inventory|(inventory,inventory.inherited_mode(agent))).into_iter().collect::<BTreeMap<_,_>>()),"generalModes":public_modes(&agent.general_modes), "caps":agent.caps.iter().filter(|cap| cap.available_to(agent)).collect::<Vec<_>>(), "hosts":grants
            })
        })
        .collect()
}

#[cfg(test)]
fn view(state: &AppState) -> Value {
    view_since(state, None, None)
}

fn view_since(
    state: &AppState,
    known_settings_revision: Option<u64>,
    project_log_cursors: Option<&BTreeMap<String, remote::project::LogCursor>>,
) -> Value {
    let mut requests = state.agent_requests.lock().unwrap();
    requests.prune();
    let c = state.config.lock().unwrap();
    let p = &c.agent_access;
    let settings_revision = state
        .agent_settings_revision
        .load(std::sync::atomic::Ordering::Relaxed);
    // Activity without a host-scoped review can use the existing permission
    // projection without rebuilding the configured hosts and their routes.
    let hosts = std::cell::LazyCell::new(|| state.configured_hosts(&c));
    let mut pending: Vec<_> = requests.entries.iter().filter(|(_, entry)|entry.waiting || matches!(&entry.work,Work::Remote(j) if j.prompt.is_some()))
        .filter_map(|(id,entry)| match &entry.work {
            Work::HostList(list)=>Some(list.pending(id,p.agents.get(&entry.owner)?,&c,&hosts)),
            Work::Inventory(kind)=>Some(kind.pending(id,p.agents.get(&entry.owner)?)),
            Work::Canvas(job)=>Some(json!({"id":id,"kind":"approval","name":p.agents.get(&entry.owner)?.name,"summary":job.summary})),
            Work::Theme(job)=>Some(json!({"id":id,"kind":"approval","name":p.agents.get(&entry.owner)?.name,"summary":job.action.summary(),"canRemember":!matches!(job.action,theme::Action::Delete {..})})),
            Work::Pair(pair)=>Some(json!({"id":id,"kind":"pair","name":pair.name,"code":pair.code})),
            Work::Plan(plan)=>Some(json!({"id":id,"kind":"approval","name":p.agents.get(&entry.owner)?.name,"summary":plan.summary})),
            Work::Remote(job)=>Some(job.pending(id,p.agents.get(&entry.owner)?)),
            Work::Local(job)=>Some(job.pending(id,p.agents.get(&entry.owner)?)),
            Work::HumanInput { .. } | Work::Done(_)=>None
        }).collect();
    for item in &mut pending {
        let id = item["id"].as_str().unwrap();
        let e = &requests.entries[id];
        item["owner"] = json!(e.owner);
        if let Work::Plan(plan) = &e.work {
            item["canRemember"] = json!(
                !plan.draft.destructive()
                    && !plan.draft.requires_desktop_review(&c)
                    && plan.draft.login_id.is_none()
            );
            item["settingScopes"] = json!(plan.draft.needs(&c));
        }
        item["risk"] = json!(if !item["summary"]["changes"]["delete"].is_null()
            || item["summary"]["changes"]["service"]["removeCommands"].is_array()
            || (item["kind"] == "approval"
                && matches!(
                    item["summary"]["runtime"]["cap"].as_str(),
                    Some("execrisk" | "terminalexecute" | "filedelete")
                )) {
            "danger"
        } else if matches!(&e.work, Work::Canvas(_))
            || item["kind"] == "auth" && item["prompt"]["fingerprint"].is_null()
        {
            "normal"
        } else {
            "attention"
        });
        item["age"] = json!(e.when.elapsed().as_millis() as u64);
    }
    let mut running = BTreeMap::new();
    for (id, entry) in &requests.entries {
        if entry.waiting {
            continue;
        }
        let mut activity = match &entry.work {
            Work::HumanInput { session, .. } => {
                let host = remote::pty::owned(&requests, &c, &hosts, &entry.owner, session, true)
                    .ok()
                    .map(|(host, _)| host);
                json!({"verb":"terminal request-input","phase":"waiting_for_input","activityTarget":{"kind":"host","id":host}})
            }
            Work::Remote(job) => match job.activity() {
                Some(row) => row,
                None => continue,
            },
            Work::Local(job) => match job.activity() {
                Some(row) => row,
                None => continue,
            },
            Work::Canvas(job) => json!({"phase":"running","summary":job.summary}),
            Work::Theme(job) => json!({"phase":"running","summary":job.action.summary()}),
            _ => continue,
        };
        let Some(agent) = p.agents.get(&entry.owner) else {
            continue;
        };
        activity["id"] = json!(id);
        activity["owner"] = json!(entry.owner);
        activity["name"] = json!(agent.name);
        activity["age"] = json!(entry.when.elapsed().as_millis() as u64);
        let newest = running
            .entry(&entry.owner)
            .or_insert((entry.when, Value::Null));
        if entry.when >= newest.0 {
            *newest = (entry.when, activity);
        }
    }
    let mut running: Vec<_> = running.into_values().map(|(_, row)| row).collect();
    let (mut tasks, project_logs) =
        remote::project::snapshot(&requests, &mut pending, project_log_cursors);
    for (rows, field) in [
        (&mut pending, "name"),
        (&mut tasks, "agent"),
        (&mut running, "name"),
    ] {
        for row in rows {
            if let (Some(name), Some(owner)) = (row[field].as_str(), row["owner"].as_str()) {
                if p.agents.iter().any(|(id, a)| id != owner && a.name == name) {
                    row[field] = json!(format!(
                        "{name} · {}",
                        owner.chars().take(8).collect::<String>()
                    ));
                }
            }
        }
    }
    pending.sort_by_key(|r| {
        (
            match r["risk"].as_str() {
                Some("danger") => 0,
                Some("attention") => 1,
                _ => 2,
            },
            std::cmp::Reverse(r["age"].as_u64().unwrap_or(0)),
        )
    });
    let theme_queue: Vec<_> = requests
        .entries
        .iter()
        .filter_map(|(id, e)| {
            matches!(&e.work,Work::Theme(job) if !e.waiting && !job.claimed).then_some(id)
        })
        .collect();
    let canvas_queue: Vec<_> = requests
        .entries
        .iter()
        .filter_map(|(id, e)| {
            matches!(&e.work,Work::Canvas(job) if !e.waiting && !job.claimed).then_some(id)
        })
        .collect();
    let terminal_owners: BTreeMap<_, _> = requests
        .entries
        .values()
        .filter_map(|entry| {
            if let Work::Remote(job) = &entry.work {
                return Some((job.ready_terminal()?, &entry.owner));
            }
            None
        })
        .collect();
    let mut result = json!({
        "terminalOwners":terminal_owners,"canvasQueue":canvas_queue,"themeQueue":theme_queue,
        "enabled":p.enabled,"revision":p.revision,"settingsRevision":settings_revision,
        "configActivity":&*state.agent_config_activity.lock().unwrap(),
        "pending":pending,"running":running,"tasks":tasks
    });
    if known_settings_revision != Some(settings_revision) {
        result["agents"] = json!(permission_view(&c, &hosts));
        result["sshHostIds"] = json!(hosts
            .iter()
            .filter(|h| managed(&c, h))
            .map(|h| &h.id)
            .collect::<Vec<_>>());
    }
    if project_log_cursors.is_some() {
        result["projectLogs"] = json!(project_logs);
    }
    result
}
fn changed(app: &tauri::AppHandle) {
    let _ = app.emit_to("main", "agent://changed", ());
}
fn notify_request(app: &tauri::AppHandle) {
    changed(app);
    if let Some(window) = app
        .get_webview_window("main")
        .filter(|w| !w.is_focused().unwrap_or(true))
    {
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(TTL).await;
        changed(&app);
    });
}
#[tauri::command]
pub fn agent_snapshot(
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    known_settings_revision: Option<u64>,
    project_log_cursors: Option<BTreeMap<String, remote::project::LogCursor>>,
) -> Result<Value, String> {
    super::command_api::local(&window)?;
    let mut result = view_since(
        &state,
        known_settings_revision,
        project_log_cursors.as_ref(),
    );
    result["available"] = json!(window
        .state::<crate::agent_transport::Listener>()
        .available());
    #[cfg(target_os = "macos")]
    {
        result["cliLink"] = json!(crate::agent_cli_link::installed_status());
    }
    result["startCommand"] = json!("oriassh help");
    result["pairCommand"] = json!("oriassh --profile dev pair --name Dev");
    Ok(result)
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Edit {
    Enable {
        enabled: bool,
    },
    Revoke {
        agent: String,
    },
    Preset {
        agent: String,
        preset: Preset,
        preview: Option<String>,
    },
    SoftwarePreset {
        agent: String,
        preset: Preset,
        preview: Option<String>,
    },
    SshPreset {
        agent: String,
        preset: Preset,
        preview: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    PolicyPresets {
        agent: String,
        software: Option<Preset>,
        ssh: Option<Preset>,
        local: Option<Preset>,
        preview: Option<String>,
        #[serde(default)]
        trust_accounts: BTreeMap<String, String>,
        future_access: Option<Mode>,
    },
    RevokeServiceAccess {
        agent: String,
        host: String,
        login: String,
    },
    ManagedAccount {
        agent: String,
        host: String,
        login: String,
        enabled: bool,
        preview: Option<String>,
    },
    HostPreset {
        agent: String,
        host: String,
        preset: Option<Preset>,
        preview: Option<String>,
    },
    ClearSshOverrides {
        agent: String,
        preview: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    AccountPolicy {
        agent: String,
        host: String,
        login: String,
        mode: Mode,
        #[serde(default)]
        make_default: bool,
        transit: Option<bool>,
        preview: Option<String>,
    },
    AccountPermission {
        agent: String,
        host: String,
        login: String,
        cap: Capability,
        mode: Option<Mode>,
        preview: Option<String>,
    },
    FixedCommand {
        agent: String,
        host: String,
        login: String,
        argv: Vec<String>,
        add: bool,
        preview: Option<String>,
    },
    ServiceAction {
        agent: String,
        host: String,
        login: String,
        service: String,
        action: String,
        mode: Option<Mode>,
        preview: Option<String>,
    },
    Permission {
        agent: String,
        host: Option<String>,
        cap: Capability,
        mode: Option<Mode>,
        preview: Option<String>,
    },
    SshPolicyScope {
        agent: String,
        unified: bool,
        preview: Option<String>,
    },
    HostDefault {
        agent: String,
        mode: Option<Mode>,
    },
    HostVisibility {
        agent: String,
        ids: BTreeSet<String>,
        mode: Option<Mode>,
    },
    InventoryMode {
        agent: String,
        inventory: permissions::Inventory,
        mode: Option<Mode>,
    },
    Create {
        agent: String,
        mode: Mode,
    },
    Cap {
        agent: String,
        cap: Capability,
        enabled: bool,
    },
    Group {
        agent: String,
        host: Option<String>,
        caps: BTreeSet<Capability>,
        enabled: bool,
    },
    General {
        agent: String,
        cap: Capability,
        mode: Mode,
    },
    ApplyToHosts {
        #[serde(default)]
        preview: Option<String>,
        agent: String,
        host: String,
        ids: BTreeSet<String>,
    },
    Hosts {
        agent: String,
        ids: BTreeSet<String>,
        visible: bool,
    },
    Mode {
        agent: String,
        host: String,
        cap: Capability,
        mode: Mode,
    },
    Roots {
        agent: String,
        host: String,
        roots: BTreeSet<String>,
        #[serde(default)]
        write: bool,
    },
    ProjectRoots {
        agent: String,
        host: String,
        roots: BTreeSet<String>,
    },
    Directory {
        agent: String,
        host: String,
        path: String,
        read: bool,
        write: bool,
    },
    WorkspaceDirectoryAs {
        agent: String,
        host: String,
        login: String,
        path: String,
        route: Option<String>,
    },
    WorkspaceDirectory {
        agent: String,
        host: String,
        path: String,
        route: Option<String>,
    },
    LocalAccess {
        agent: String,
        mode: Mode,
        preview: Option<String>,
    },
    LocalPreset {
        agent: String,
        preset: Option<Preset>,
        preview: Option<String>,
    },
    LocalPermission {
        agent: String,
        cap: Capability,
        mode: Option<Mode>,
        preview: Option<String>,
    },
    LocalFixedCommand {
        agent: String,
        argv: Vec<String>,
        add: bool,
        preview: Option<String>,
    },
    LocalDirectories {
        agent: String,
        paths: Vec<std::path::PathBuf>,
        add: bool,
    },
}
fn expands_directories(
    previous: Option<&BTreeSet<String>>,
    next: Option<&BTreeSet<String>>,
) -> bool {
    next.into_iter().flatten().any(|path| {
        !previous
            .into_iter()
            .flatten()
            .any(|root| remote::project::inside(root, path))
    })
}

#[tauri::command]
pub fn agent_copy_preview(
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    agent: String,
    host: String,
    ids: BTreeSet<String>,
    revision: u64,
) -> Result<Value, String> {
    super::command_api::local(&window)?;
    let c = state.config.lock().unwrap();
    if c.agent_access.revision != revision {
        return Err("stale_policy".into());
    }
    let before = c.agent_access.agents.get(&agent).ok_or("unknown_agent")?;
    let hosts = state.configured_hosts(&c);
    let source = hosts
        .iter()
        .find(|h| h.id == host && managed(&c, h))
        .ok_or("unknown_host")?;
    let key = permissions::copy_key(&c, &hosts, &agent, &ids, source)?;
    let mut after = before.clone();
    permissions::copy_host_policy(&mut after, &c, &hosts, source, &ids)?;
    let mut broader = Vec::new();
    for h in hosts.iter().filter(|h| ids.contains(&h.id) && h.id != host) {
        let route = ssh_route(&hosts, h)?;
        let more = after.host_visibility(h) > before.host_visibility(h)
            || after.route_matches(&h.id, &route) && !before.route_matches(&h.id, &route)
            || SSH_CAPS.iter().any(|cap| {
                after.ssh_mode(h, *cap) > before.ssh_mode(h, *cap)
                    || (after.ssh_mode(h, *cap) == Mode::Allow
                        && after.capability_route_matches(&h.id, *cap, &route)
                        && !before.capability_route_matches(&h.id, *cap, &route))
            })
            || [false, true].into_iter().any(|write| {
                expands_directories(
                    current_roots(before, &hosts, h, write),
                    current_roots(&after, &hosts, h, write),
                )
            })
            || expands_directories(
                directories(before, &hosts, h),
                directories(&after, &hosts, h),
            )
            || expands_directories(
                project_roots(before, &hosts, h),
                project_roots(&after, &hosts, h),
            );
        if more {
            broader.push(format!(
                "{} ({}@{}:{})",
                h.name,
                route.last().ok_or("unknown_host")?.user,
                h.address,
                h.port
            ));
        }
    }
    Ok(json!({"key":key,"broader":broader}))
}

#[tauri::command]
pub fn agent_edit(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    revision: u64,
    edit: Edit,
) -> Result<(), String> {
    super::command_api::local(&window)?;
    let refresh_terminals = matches!(
        edit,
        Edit::Revoke { .. }
            | Edit::Enable { enabled: false }
            | Edit::LocalAccess {
                mode: Mode::Deny,
                ..
            }
            | Edit::LocalPermission {
                cap: Capability::TerminalRead,
                mode: Some(Mode::Deny),
                ..
            }
    );
    if let Edit::Enable { enabled } = edit {
        app.state::<crate::agent_transport::Listener>()
            .configure(&app, enabled, || {
                edit_policy(&state, revision, Edit::Enable { enabled })
            })?;
        #[cfg(target_os = "macos")]
        if enabled {
            crate::agent_cli_link::configure();
        }
    } else {
        edit_policy(&state, revision, edit)?;
    }
    if refresh_terminals {
        crate::workspace::publish_terminals(&app, state.terminals.list());
    }
    changed(&app);
    Ok(())
}
fn edit_policy(state: &AppState, revision: u64, edit: Edit) -> Result<(), String> {
    let mut req = state.agent_requests.lock().unwrap();
    let mut current = state.config.lock().unwrap();
    if current.agent_access.revision != revision {
        return Err("stale_policy".into());
    }
    let mut next = current.clone();
    let hosts = state.configured_hosts(&next);
    let p = &mut next.agent_access;
    if !p.enabled && !matches!(edit, Edit::Enable { .. }) {
        return Err("disabled".into());
    }
    let policy_host = |id: &str| {
        hosts
            .iter()
            .find(|h| h.id == id && managed(&current, h))
            .ok_or("unknown_host")
    };
    let check_preview = |preview: &Option<String>| {
        if preview.as_deref() == Some(permission_preview_key(&current, &hosts).as_str()) {
            Ok(())
        } else {
            Err("stale_policy")
        }
    };
    let edit = match edit {
        Edit::SoftwarePreset {
            agent,
            preset,
            preview,
        } => Edit::PolicyPresets {
            agent,
            software: Some(preset),
            ssh: None,
            local: None,
            preview,
            trust_accounts: BTreeMap::new(),
            future_access: None,
        },
        Edit::SshPreset {
            agent,
            preset,
            preview,
        } => Edit::PolicyPresets {
            agent,
            software: None,
            ssh: Some(preset),
            local: None,
            preview,
            trust_accounts: BTreeMap::new(),
            future_access: None,
        },
        other => other,
    };
    let mut cancel_owner = None;
    let mut revoke_local_history = None;
    match edit {
        Edit::Enable { enabled } => {
            p.enabled = enabled;
        }
        Edit::Revoke { agent } => {
            p.direct_access = false;
            p.agents.remove(&agent).ok_or("unknown_agent")?;
            cancel_owner = Some(agent);
        }
        Edit::Preset {
            agent,
            preset,
            preview,
        } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if (a.custom_permissions() || preset == Preset::Full)
                && preview.as_deref() != Some(permission_preview_key(&current, &hosts).as_str())
            {
                return Err("stale_policy".into());
            }
            if matches!(preset, Preset::Prompt | Preset::ReadOnly) {
                p.direct_access = false;
            }
            a.apply_preset(preset);
            if preset == Preset::Full {
                for cap in [Capability::RunRemote, Capability::RunLocal] {
                    a.bind_exposed_forwards(&current, &hosts, None, cap);
                }
            }
            a.bind_initial_routes(&current, &hosts);
        }
        Edit::SoftwarePreset { .. } | Edit::SshPreset { .. } => unreachable!(),
        Edit::PolicyPresets {
            agent,
            software,
            ssh,
            local,
            preview,
            trust_accounts,
            future_access,
        } => {
            if (!trust_accounts.is_empty() || future_access.is_some()) && ssh != Some(Preset::Full)
            {
                return Err("review_required".into());
            }
            if [software, ssh, local].contains(&Some(Preset::Full)) {
                check_preview(&preview)?;
            }
            if [software, ssh, local]
                .into_iter()
                .any(|preset| matches!(preset, Some(Preset::Prompt | Preset::ReadOnly)))
            {
                p.direct_access = false;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if software.is_some() || ssh.is_some() {
                a.activate_policy();
            }
            if let Some(preset) = software {
                a.software_preset = Some(preset);
            }
            if let Some(preset) = ssh {
                a.ssh_preset = Some(preset);
            }
            if let Some(preset) = local {
                a.local_preset = Some(preset);
            }
            if let Some(access) = future_access {
                a.set_new_host_access(&hosts, Some(access));
            }
            for (host, login) in trust_accounts {
                let target = policy_host(&host)?;
                if a.account_policies.contains_key(&host)
                    || a.excluded_hosts.contains(&host)
                    || a.hosts
                        .get(&host)
                        .is_some_and(|grant| grant.visibility == Some(Mode::Deny))
                {
                    return Err("scope_changed".into());
                }
                a.prepare_first_access(target, Some(&login))?;
                a.set_visibility(&hosts, target, Mode::Allow);
                let endpoint = a.resolve_login(target, Some(&login))?;
                if let Ok(route) = read_agent_route(a, &hosts, &endpoint) {
                    if let Some(grant) = a.account_grant_mut(&endpoint) {
                        grant.ssh_route = route;
                    }
                }
            }
        }
        Edit::RevokeServiceAccess { agent, host, login } => {
            let account = p
                .agents
                .get_mut(&agent)
                .ok_or("unknown_agent")?
                .account_policies
                .get_mut(&host)
                .and_then(|s| s.accounts.get_mut(&login))
                .ok_or("unknown_account")?;
            account.service_access = None;
        }
        Edit::ManagedAccount {
            agent,
            host,
            login,
            enabled,
            preview,
        } => {
            if enabled {
                check_preview(&preview)?;
            }
            p.agents
                .get_mut(&agent)
                .ok_or("unknown_agent")?
                .set_managed_account(&hosts, policy_host(&host)?, &login, enabled)?;
        }
        Edit::HostPreset {
            agent,
            host,
            preset,
            preview,
        } => {
            policy_host(&host)?;
            if preset == Some(Preset::Full) {
                check_preview(&preview)?;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            a.activate_policy();
            if let Some(preset) = preset {
                a.host_presets.insert(host, preset);
            } else {
                a.host_presets.remove(&host);
            }
        }
        Edit::ClearSshOverrides { agent, preview } => {
            check_preview(&preview)?;
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            a.host_presets.clear();
            for grant in a.hosts.values_mut() {
                grant.modes.retain(|cap, _| !cap.ssh());
                grant.capability_routes.clear();
                grant.reviewed_forwards.clear();
            }
            for account in a
                .account_policies
                .values_mut()
                .flat_map(|s| s.accounts.values_mut())
            {
                account.grant.modes.clear();
                account.grant.capability_routes.clear();
                account.grant.reviewed_forwards.clear();
                account.managed_route = None;
                account.service_access = None;
                account.fixed_commands.clear();
                account.service_actions.clear();
            }
        }
        Edit::AccountPolicy {
            agent,
            host,
            login,
            mode,
            make_default,
            transit,
            preview,
        } => {
            let candidate = policy_host(&host)?
                .login(Some(&login))
                .map_err(|_| "unknown_account")?;
            if candidate.login_id() != login || make_default && mode == Mode::Deny {
                return Err("unknown_account".into());
            }
            if mode != Mode::Deny {
                check_preview(&preview)?;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            a.activate_policy();
            let scope = a.account_policies.entry(host).or_default();
            let account = scope.accounts.entry(login.clone()).or_default();
            if account.user != candidate.user {
                *account = permissions::AccountPolicy {
                    user: candidate.user.clone(),
                    ..Default::default()
                };
            }
            // Selecting a default login leaves the account's existing authorizations intact.
            // An explicit access decision supersedes the policy created by service consent.
            let explicit_restriction = !make_default && transit.is_none() && mode != Mode::Allow;
            if mode != account.mode || explicit_restriction || transit == Some(true) {
                account.service_created = false;
                account.managed_route = None;
                account.service_access = None;
            }
            account.mode = mode;
            if let Some(transit) = transit {
                account.transit = transit;
            }
            if make_default && account.transit {
                return Err("transit_account_not_allowed".into());
            }
            if make_default {
                scope.default_login = Some(login.clone());
            } else if (mode == Mode::Deny || account.transit)
                && scope.default_login.as_deref() == Some(login.as_str())
            {
                scope.default_login = None;
            }
            if mode != Mode::Deny {
                let route = read_agent_route(a, &hosts, &candidate).unwrap_or_default();
                if let Some(g) = a.account_grant_mut(&candidate) {
                    g.ssh_route = route;
                }
            }
        }
        Edit::AccountPermission {
            agent,
            host,
            login,
            cap,
            mode,
            preview,
        } => {
            if !SSH_CAPS.contains(&cap) {
                return Err("invalid_capability".into());
            }
            if mode == Some(Mode::Allow) {
                check_preview(&preview)?;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            let target = a.resolve_login(policy_host(&host)?, Some(&login))?;
            let route = read_agent_route(a, &hosts, &target)?;
            let grant = a.account_grant_mut(&target).ok_or("account_not_allowed")?;
            if let Some(mode) = mode {
                grant.modes.insert(cap, mode);
                if mode == Mode::Allow {
                    grant.capability_routes.insert(cap, route);
                }
            } else {
                grant.modes.remove(&cap);
                grant.capability_routes.remove(&cap);
            }
        }
        Edit::FixedCommand {
            agent,
            host,
            login,
            argv,
            add,
            preview,
        } => {
            if !argv.first().is_some_and(|program| program.starts_with('/')) {
                return Err("invalid_command".into());
            }
            remote::command_line(&argv)?;
            if add {
                check_preview(&preview)?;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            let target = a.resolve_login(policy_host(&host)?, Some(&login))?;
            let route = add
                .then(|| read_agent_route(a, &hosts, &target))
                .transpose()?;
            let account = a
                .account_policies
                .get_mut(&host)
                .and_then(|s| s.accounts.get_mut(&target.login_id()))
                .ok_or("account_not_allowed")?;
            account.fixed_commands.retain(|command| command != &argv);
            if add {
                if account.fixed_commands.len() >= 64 {
                    return Err("grant_limit".into());
                }
                account.fixed_commands.push(argv);
                account
                    .grant
                    .capability_routes
                    .insert(Capability::Exec, route.unwrap());
            }
        }
        Edit::ServiceAction {
            agent,
            host,
            login,
            service,
            action,
            mode,
            preview,
        } => {
            if mode == Some(Mode::Allow) {
                check_preview(&preview)?;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            let target = a.resolve_login(policy_host(&host)?, Some(&login))?;
            let s = current
                .services
                .iter()
                .find(|s| s.id == service && s.owner_host() == Some(host.as_str()))
                .ok_or("unknown_service")?;
            let valid = s.actions.iter().any(|a| a.id == action)
                || action == "$status" && s.control.status_probe.is_some()
                || action == "$health" && s.control.health_probe.is_some();
            if !valid {
                return Err("unknown_service_action".into());
            }
            if let Some(mode) = mode {
                let route = read_agent_route(a, &hosts, &target)?;
                let revision =
                    remote::service_action_revision(&remote::service_policy_revision(s), &route);
                a.remember_service_action(&target, &service, &action, &revision, mode)?;
            } else if let Some(actions) = a
                .account_policies
                .get_mut(&host)
                .and_then(|s| s.accounts.get_mut(&target.login_id()))
                .and_then(|a| a.service_actions.get_mut(&service))
            {
                actions.remove(&action);
            }
        }
        Edit::Permission {
            agent,
            host,
            cap,
            mode,
            preview,
        } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if a.preset.is_none() {
                return Err("select_preset".into());
            }
            if !a.managed_policy() && cap.ssh() && a.unified_ssh == host.is_some() {
                return Err("wrong_ssh_scope".into());
            }
            if cap.retired() || !cap.available_to(a) {
                return Err("invalid_capability".into());
            }
            let exposed = matches!(cap, Capability::RunLocal | Capability::RunRemote)
                && current.rules.iter().any(|r| {
                    host.as_ref().is_none_or(|id| &r.host_id == id)
                        && permissions::exposed_capability(r) == Some(cap)
                });
            if mode == Some(Mode::Allow)
                && (forced_confirmation(cap) || exposed)
                && preview.as_deref() != Some(permission_preview_key(&current, &hosts).as_str())
            {
                return Err("review_required".into());
            }
            if exposed && mode == Some(Mode::Allow) {
                a.bind_exposed_forwards(&current, &hosts, host.as_deref(), cap);
            }
            if mode == Some(Mode::Deny) {
                p.direct_access = false;
            }
            if let Some(id) = host {
                if !cap.ssh() {
                    return Err("invalid_capability".into());
                }
                let h = hosts
                    .iter()
                    .find(|h| h.id == id && managed(&current, h))
                    .ok_or("unknown_host")?;
                let g = a.ensure_host(h);
                if mode == Some(Mode::Allow) {
                    g.capability_routes.insert(cap, read_route(&hosts, h)?);
                } else {
                    g.capability_routes.remove(&cap);
                }
                if let Some(mode) = mode {
                    g.modes.insert(cap, mode);
                } else {
                    g.modes.remove(&cap);
                }
            } else {
                if cap == Capability::Create {
                    a.create_override = mode;
                } else if let Some(mode) = mode {
                    a.general_modes.insert(cap, mode);
                } else {
                    a.general_modes.remove(&cap);
                }
            }
        }
        Edit::SshPolicyScope {
            agent,
            unified,
            preview,
        } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if a.unified_ssh != unified && a.managed_policy() {
                if unified {
                    check_preview(&preview)?;
                }
                a.unified_ssh = unified;
            } else if a.unified_ssh != unified {
                if unified {
                    if preview.as_deref() != Some(permission_preview_key(&current, &hosts).as_str())
                    {
                        return Err("stale_policy".into());
                    }
                    a.excluded_hosts.clear();
                    for g in a.hosts.values_mut() {
                        g.visibility = None;
                        g.modes.retain(|cap, _| !cap.ssh());
                        g.capability_routes.clear();
                        g.reviewed_forwards.clear();
                    }
                } else {
                    // Start the individual host controls at the policy the user just left.
                    let modes: Vec<_> = a
                        .general_modes
                        .iter()
                        .filter(|(cap, _)| cap.ssh())
                        .map(|(cap, mode)| (*cap, *mode))
                        .collect();
                    let access = a.host_default;
                    for h in hosts.iter().filter(|h| managed(&current, h)) {
                        let grant = a.ensure_host(h);
                        grant.visibility = access;
                        grant.modes.extend(modes.iter().copied());
                    }
                }
                for grant in a.hosts.values_mut() {
                    grant.view_token = new_id();
                }
                a.unified_ssh = unified;
                a.preset_host_access = true;
                a.bind_initial_routes(&current, &hosts);
            }
        }
        Edit::HostDefault { agent, mode } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if !a.unified_ssh && !a.managed_policy() {
                return Err("wrong_ssh_scope".into());
            }
            for grant in a.hosts.values_mut() {
                grant.view_token = new_id();
            }
            a.set_new_host_access(&hosts, mode);
            a.preset_host_access = true;
            a.bind_initial_routes(&current, &hosts);
            if mode == Some(Mode::Deny) {
                p.direct_access = false;
            }
        }
        Edit::HostVisibility { agent, ids, mode } => {
            if ids.is_empty() {
                return Err("unknown_host".into());
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if a.unified_ssh && !a.managed_policy() {
                return Err("wrong_ssh_scope".into());
            }
            if mode == Some(Mode::Deny) {
                p.direct_access = false;
            }
            for id in ids {
                let h = hosts
                    .iter()
                    .find(|h| h.id == id && managed(&current, h))
                    .ok_or("unknown_host")?;
                a.set_visibility(&hosts, h, mode.unwrap_or(Mode::Ask));
                if mode.is_none() && a.preset.is_some() {
                    a.ensure_host(h).visibility = None;
                }
            }
        }
        Edit::InventoryMode {
            agent,
            inventory,
            mode,
        } => {
            if mode == Some(Mode::Deny) {
                p.direct_access = false;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if let Some(mode) = mode {
                a.inventory_modes.insert(inventory, mode);
            } else {
                a.inventory_modes.remove(&inventory);
            }
        }
        Edit::Create { agent, mode } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if mode == Mode::Deny {
                p.direct_access = false;
            }
            a.create = mode;
            if a.preset.is_some() {
                a.create_override = Some(mode);
            }
        }
        Edit::General { agent, cap, mode } => {
            if !cap.configuration() && !matches!(cap, Capability::Canvas | Capability::LocalCanvas)
            {
                return Err("invalid_capability".into());
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if a.preset.is_some() && mode == Mode::Allow && forced_confirmation(cap) {
                return Err("review_required".into());
            }
            set_general(a, cap, mode);
            if mode == Mode::Deny {
                p.direct_access = false;
            }
        }
        Edit::Cap {
            agent,
            cap,
            enabled,
        } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if cap == Capability::Create || !cap.available_to(a) {
                return Err("invalid_capability".into());
            }
            if enabled {
                a.caps.insert(cap);
                if a.preset.is_some() {
                    a.general_modes.insert(cap, Mode::Ask);
                }
            } else {
                p.direct_access = false;
                a.caps.remove(&cap);
                a.general_modes.remove(&cap);
                if a.preset.is_some() {
                    a.general_modes.insert(cap, Mode::Deny);
                }
            }
        }
        Edit::Group {
            agent,
            host,
            caps,
            enabled,
        } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if caps.is_empty() || !caps.iter().all(|cap| cap.available_to(a)) {
                return Err("invalid_capability".into());
            }
            if a.preset.is_some() {
                permissions::set_group(a, &current, &hosts, host.as_deref(), &caps, enabled)?;
            } else if let Some(id) = &host {
                let h = hosts
                    .iter()
                    .find(|h| &h.id == id && managed(&current, h))
                    .ok_or("unknown_host")?;
                if !caps.iter().all(|cap| cap.ssh()) {
                    return Err("capability_disabled".into());
                }
                if enabled {
                    for cap in &caps {
                        enable_for_selected_host(a, *cap);
                    }
                }
                let g = a
                    .hosts
                    .get_mut(id)
                    .filter(|g| g.identity == identity(h))
                    .ok_or("scope_changed")?;
                for cap in &caps {
                    let mode = g.modes.entry(*cap).or_default();
                    if !enabled {
                        *mode = Mode::Deny;
                    } else if *mode == Mode::Deny {
                        *mode = Mode::Ask;
                    }
                }
            } else {
                if caps.iter().any(|c| c.ssh()) {
                    return Err("invalid_capability".into());
                }
                for cap in &caps {
                    if *cap == Capability::Create {
                        if !enabled {
                            a.create = Mode::Deny;
                        } else if a.create == Mode::Deny {
                            a.create = Mode::Ask;
                        }
                    } else if cap.configuration()
                        || matches!(cap, Capability::Canvas | Capability::LocalCanvas)
                    {
                        if !enabled || !a.caps.contains(cap) {
                            set_general(a, *cap, if enabled { Mode::Ask } else { Mode::Deny });
                        }
                    } else if enabled {
                        a.caps.insert(*cap);
                    } else {
                        a.caps.remove(cap);
                    }
                }
            }
            if !enabled {
                p.direct_access = false;
            }
        }
        Edit::ApplyToHosts {
            agent,
            host,
            ids,
            preview,
        } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if a.unified_ssh {
                return Err("wrong_ssh_scope".into());
            }
            let source = hosts
                .iter()
                .find(|h| h.id == host && managed(&current, h))
                .ok_or("unknown_host")?;
            if a.preset.is_some() {
                if preview.as_deref()
                    != Some(permissions::copy_key(&current, &hosts, &agent, &ids, source)?.as_str())
                {
                    return Err("stale_policy".into());
                }
                permissions::copy_host_policy(a, &current, &hosts, source, &ids)?;
            } else {
                let source_modes = grant(a, source).map(|g| {
                    g.modes
                        .iter()
                        .filter(|(cap, _)| cap.ssh() && a.caps.contains(cap))
                        .map(|(cap, mode)| (*cap, *mode))
                        .collect::<BTreeMap<_, _>>()
                });
                let roots = current_roots(a, &hosts, source, false)
                    .cloned()
                    .unwrap_or_default();
                let write_roots = current_roots(a, &hosts, source, true)
                    .cloned()
                    .unwrap_or_default();
                for id in ids.iter().filter(|id| *id != &host) {
                    let target = hosts
                        .iter()
                        .find(|h| &h.id == id && managed(&current, h))
                        .ok_or("unknown_host")?;
                    preserve_config(a, target);
                    if let Some(modes) = &source_modes {
                        let route = if roots.is_empty() && write_roots.is_empty() {
                            String::new()
                        } else {
                            read_route(&hosts, target)?
                        };
                        let previous = grant(a, target).cloned().unwrap_or_default();
                        a.hosts.insert(
                            id.clone(),
                            HostGrant {
                                view_token: new_id(),
                                visibility: previous.visibility,
                                ssh_route: previous.ssh_route,
                                reviewed_forwards: previous.reviewed_forwards,
                                capability_routes: previous.capability_routes,
                                identity: identity(target),
                                modes: modes.clone(),
                                roots: roots.clone(),
                                write_roots: write_roots.clone(),
                                read_route: route.clone(),
                                write_route: route,
                                task_defaults: previous.task_defaults,
                                project_roots: previous.project_roots,
                                project_route: previous.project_route,
                                directories: previous.directories,
                                directory_route: previous.directory_route,
                            },
                        );
                        a.excluded_hosts.remove(id);
                    } else {
                        p.direct_access = false;
                        a.hosts.remove(id);
                        a.excluded_hosts.insert(id.clone());
                    }
                }
            }
        }
        Edit::Hosts {
            agent,
            ids,
            visible,
        } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            for id in ids {
                if let Some(h) = hosts.iter().find(|h| h.id == id) {
                    preserve_config(a, h);
                }
                if visible {
                    a.excluded_hosts.remove(&id);
                    let host = hosts
                        .iter()
                        .find(|h| h.id == id && managed(&current, h))
                        .ok_or("unknown_host")?;
                    if a.preset.is_some() {
                        a.set_visibility(&hosts, host, Mode::Allow);
                        continue;
                    }
                    let identity = identity(host);
                    if a.hosts.get(&id).is_some_and(|g| g.identity == identity) {
                        continue;
                    }
                    a.hosts.insert(
                        id.clone(),
                        HostGrant {
                            identity,
                            ..Default::default()
                        },
                    );
                } else {
                    p.direct_access = false;
                    a.excluded_hosts.insert(id.clone());
                    if a.preset.is_none() {
                        a.hosts.remove(&id);
                    }
                }
            }
        }
        Edit::Mode {
            agent,
            host,
            cap,
            mode,
        } => {
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if !cap.available_to(a) {
                return Err("invalid_capability".into());
            }
            if cap.ssh() && mode != Mode::Deny {
                enable_for_selected_host(a, cap);
            }
            if !cap.host_scoped()
                || (!a.caps.contains(&cap) && mode != Mode::Deny)
                || a.general_modes.contains_key(&cap)
            {
                return Err("capability_disabled".into());
            }
            let h = hosts.iter().find(|h| h.id == host).ok_or("unknown_host")?;
            let preset = a.preset.is_some();
            let g = a
                .hosts
                .get_mut(&host)
                .filter(|g| preset || g.identity == identity(h))
                .ok_or("scope_changed")?;
            if (remote::is_runtime(cap) || (preset && forced_confirmation(cap)))
                && mode == Mode::Allow
            {
                return Err("review_required".into());
            }
            if mode == Mode::Deny {
                p.direct_access = false;
            }
            g.modes.insert(cap, mode);
            if cap.configuration() {
                if let Some((key, modes)) = a.legacy_config.get_mut(&host) {
                    *key = identity(h);
                    modes.insert(cap, mode);
                }
            }
        }
        Edit::Roots {
            agent,
            host,
            roots,
            write,
        } => {
            if roots.len() > 32 || !roots.iter().all(|r| remote::valid_path(r)) {
                return Err("invalid_directory".into());
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            let h = hosts.iter().find(|h| h.id == host).ok_or("unknown_host")?;
            let preset = a.preset.is_some();
            let g = a
                .hosts
                .get_mut(&host)
                .filter(|g| preset || g.identity == identity(h))
                .ok_or("scope_changed")?;
            let (dirs, route) = if write {
                (&mut g.write_roots, &mut g.write_route)
            } else {
                (&mut g.roots, &mut g.read_route)
            };
            *route = if roots.is_empty() {
                String::new()
            } else {
                read_route(&hosts, h)?
            };
            *dirs = roots;
        }
        Edit::ProjectRoots { agent, host, roots } => {
            if roots.len() > 32 || !roots.iter().all(|r| remote::project::safe(r)) {
                return Err("invalid_project_directory".into());
            }
            let h = hosts
                .iter()
                .find(|h| h.id == host && managed(&current, h))
                .ok_or("unknown_host")?;
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            let preset = a.preset.is_some();
            let g = a
                .hosts
                .get_mut(&host)
                .filter(|g| preset || g.identity == identity(h))
                .ok_or("scope_changed")?;
            g.project_route = if roots.is_empty() {
                String::new()
            } else {
                read_route(&hosts, h)?
            };
            g.project_roots = roots;
        }
        Edit::Directory {
            agent,
            host,
            path,
            read,
            write,
        } => {
            if !remote::valid_path(&path) {
                return Err("invalid_directory".into());
            }
            let h = hosts
                .iter()
                .find(|h| h.id == host && managed(&current, h))
                .ok_or("unknown_host")?;
            let route = read_route(&hosts, h)?;
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            let preset = a.preset.is_some();
            let g = a
                .hosts
                .get_mut(&host)
                .filter(|g| preset || g.identity == identity(h))
                .ok_or("scope_changed")?;
            set_directory(g, &route, &path, false, read)?;
            set_directory(g, &route, &path, true, write)?;
        }
        Edit::WorkspaceDirectoryAs {
            agent,
            host,
            login,
            path,
            route,
        } => {
            let h = policy_host(&host)?;
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            edit_account_directory(a, &hosts, h, Some(&login), path, route)?;
        }
        Edit::WorkspaceDirectory {
            agent,
            host,
            path,
            route,
        } => {
            let h = hosts
                .iter()
                .find(|h| h.id == host && managed(&current, h))
                .ok_or("unknown_host")?;
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if a.managed_policy() {
                edit_account_directory(a, &hosts, h, None, path, route)?;
            } else {
                let g = if a.preset.is_some() {
                    a.ensure_host(h)
                } else {
                    a.hosts
                        .get_mut(&host)
                        .filter(|g| g.identity == identity(h))
                        .ok_or("scope_changed")?
                };
                if let Some(route) = route {
                    if !remote::project::safe(&path) {
                        return Err("invalid_project_directory".into());
                    }
                    if read_route(&hosts, h)? != route {
                        return Err("scope_changed".into());
                    }
                    g.add_directory(route, path)?;
                } else {
                    g.directories.remove(&path);
                    g.project_roots.remove(&path);
                    g.roots.remove(&path);
                    g.write_roots.remove(&path);
                }
            }
        }
        Edit::LocalAccess {
            agent,
            mode,
            preview,
        } => {
            if mode == Mode::Allow {
                check_preview(&preview)?;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            a.local_access = mode;
            if mode == Mode::Deny {
                p.direct_access = false;
                revoke_local_history = Some(agent);
            }
        }
        Edit::LocalPreset {
            agent,
            preset,
            preview,
        } => {
            if preset == Some(Preset::Full) {
                check_preview(&preview)?;
            }
            if matches!(preset, Some(Preset::Prompt | Preset::ReadOnly)) {
                p.direct_access = false;
            }
            p.agents
                .get_mut(&agent)
                .ok_or("unknown_agent")?
                .local_preset = preset;
        }
        Edit::LocalPermission {
            agent,
            cap,
            mode,
            preview,
        } => {
            if !LOCAL_CAPS.contains(&cap) {
                return Err("invalid_capability".into());
            }
            if mode == Some(Mode::Allow) && forced_confirmation(cap) {
                check_preview(&preview)?;
            }
            if mode == Some(Mode::Deny) {
                p.direct_access = false;
            }
            let a = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            if cap == Capability::TerminalRead && mode == Some(Mode::Deny) {
                revoke_local_history = Some(agent);
            }
            if let Some(mode) = mode {
                a.local_modes.insert(cap, mode);
            } else {
                a.local_modes.remove(&cap);
            }
        }
        Edit::LocalFixedCommand {
            agent,
            argv,
            add,
            preview,
        } => {
            if add {
                check_preview(&preview)?;
                if !argv
                    .first()
                    .is_some_and(|program| local::executable_path(std::path::Path::new(program)))
                {
                    return Err("invalid_command".into());
                }
                remote::command_line(&argv)?;
            }
            let actor = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            actor
                .local_fixed_commands
                .retain(|command| command != &argv);
            if add {
                if actor.local_fixed_commands.len() >= 64 {
                    return Err("grant_limit".into());
                }
                actor.local_fixed_commands.push(argv);
            }
        }
        Edit::LocalDirectories { agent, paths, add } => {
            let agent = p.agents.get_mut(&agent).ok_or("unknown_agent")?;
            for path in paths {
                if add {
                    agent
                        .local_directories
                        .insert(local::directory_root(&path)?);
                } else {
                    agent.local_directories.remove(&path);
                }
            }
            if agent.local_directories.len() > 32 {
                return Err("grant_limit".into());
            }
        }
    }
    p.revision += 1;
    state.persist(&next)?;
    *current = next;
    if !current.agent_access.enabled {
        state.terminals.revoke_local_shares(None);
    } else if let Some(owner) = cancel_owner.as_ref().or(revoke_local_history.as_ref()) {
        state.terminals.revoke_local_shares(Some(owner));
    }
    if !current.agent_access.enabled {
        req.entries.clear()
    } else if let Some(owner) = cancel_owner {
        req.entries.retain(|_, e| e.owner != owner)
    }
    enforce_policy(&mut req, &current, &hosts);
    Ok(())
}

fn enforce_policy(req: &mut Requests, current: &Config, hosts: &[Host]) {
    for task in req.tasks.values() {
        if !task.handed_off() && !task.scoped(current, hosts) {
            task.end("revoked");
        }
    }
    for (id, entry) in &mut req.entries {
        let actor = current.agent_access.agents.get(&entry.owner);
        if entry
            .desktop_read
            .as_ref()
            .is_some_and(|read| !read.allowed(current, hosts, &entry.owner))
        {
            entry.deny(id);
        }
        if matches!(&entry.work,Work::HostList(list) if !current.agent_access.enabled || actor.is_none_or(|a| !list.allowed(a)))
            || matches!(&entry.work,Work::Inventory(kind) if actor.is_none_or(|a|!kind.allowed(a)))
        {
            entry.deny(id);
        }
        if let (Work::HostList(list), Some(agent)) = (&entry.work, actor) {
            if list.view_resolved(current, hosts, agent) {
                entry.disclosed_hosts = Some(HostDisclosure {
                    since: Instant::now(),
                    hosts: BTreeMap::new(),
                    receipt: Some(HostListReceipt::Hosts),
                });
                entry.finish(json!({"status":"completed","operationId":id}));
            }
        }
        let scope = match &entry.work {
            Work::Remote(j) => Some(&j.scope),
            _ => entry.completed_scope.as_ref(),
        };
        if scope.is_some_and(|s| !s.valid(current, hosts, &entry.owner)) {
            entry.deny(id);
        }
        if matches!(&entry.work, Work::Local(job) if !job.valid(current, &entry.owner))
            || entry
                .completed_local
                .as_ref()
                .is_some_and(|receipt| !receipt.valid(current, &entry.owner))
        {
            entry.deny(id);
        }
        if matches!(&entry.work,Work::Canvas(job) if !job.allowed(current,hosts,&entry.owner)) {
            entry.deny(id);
        }
        if let Work::Theme(job) = &entry.work {
            if !current.agent_access.enabled
                || !current
                    .agent_access
                    .agents
                    .get(&entry.owner)
                    .is_some_and(|a| job.allowed(a))
            {
                entry.deny(id);
            }
        }
        if let Work::Plan(plan) = &entry.work {
            let allowed = current
                .agent_access
                .agents
                .get(&entry.owner)
                .is_some_and(|a| authorized(a, current, hosts, &plan.draft).is_ok());
            if !allowed {
                entry.deny(id);
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Command {
    Icon {
        svg: Option<String>,
    },
    Access {
        name: String,
    },
    Pair {
        name: String,
    },
    Capabilities {
        host: Option<String>,
        login: Option<String>,
    },
    List {
        kind: draft::Resource,
    },
    HostLogins {
        host: String,
    },
    HostUseLogin {
        host: String,
        login: String,
    },
    HostTest {
        host: String,
        login: Option<String>,
    },
    Preview {
        draft: Box<Draft>,
    },
    Apply {
        id: String,
    },
    Exec {
        host: String,
        argv: Vec<String>,
    },
    LocalExec {
        argv: Vec<String>,
        cwd: Option<std::path::PathBuf>,
    },
    LocalDelete {
        paths: Vec<std::path::PathBuf>,
    },
    ExecAs {
        host: String,
        login: String,
        argv: Vec<String>,
    },
    TaskOpen {
        host: String,
        spec: remote::project::Spec,
    },
    TaskOpenAs {
        host: String,
        login: String,
        spec: remote::project::Spec,
    },
    TaskOpenDirectory {
        host: String,
        root: String,
        #[serde(default)]
        options: remote::project::DirectoryOptions,
    },
    TaskOpenDirectoryAs {
        host: String,
        login: String,
        root: String,
        #[serde(default)]
        options: remote::project::DirectoryOptions,
    },
    Task {
        #[serde(default)]
        id: String,
        request: remote::project::Action,
    },
    TerminalOpen {
        host: String,
    },
    TerminalOpenAs {
        host: String,
        login: String,
    },
    TerminalRequestInput {
        session: String,
        #[serde(default)]
        finish: crate::terminal::InputFinish,
    },
    TerminalSessions,
    TerminalPanes,
    TerminalAttach {
        session: String,
    },
    TerminalStatus {
        session: String,
    },
    TerminalHistory {
        session: String,
        #[serde(default)]
        tab: Option<u64>,
        #[serde(default)]
        after: u64,
        query: String,
        limit: usize,
        #[serde(default)]
        list_only: bool,
        #[serde(default)]
        record: Option<String>,
    },
    TerminalLast {
        login: Option<String>,
        host: String,
    },
    TerminalRead {
        session: String,
        #[serde(default)]
        after: u64,
    },
    TerminalSend {
        session: String,
        input: remote::pty::Submission,
    },
    TerminalExecuteDraft {
        session: String,
    },
    TerminalClose {
        session: String,
    },
    Write {
        host: String,
        path: String,
        data: String,
        expected: Option<String>,
    },
    WriteAs {
        host: String,
        login: String,
        path: String,
        data: String,
        expected: Option<String>,
    },
    File {
        host: String,
        path: String,
        kind: remote::FileOp,
        #[serde(default)]
        offset: u64,
    },
    FileAs {
        host: String,
        login: String,
        path: String,
        kind: remote::FileOp,
        #[serde(default)]
        offset: u64,
    },
    FileMutation {
        host: String,
        path: String,
        rename_to: Option<String>,
    },
    FileMutationAs {
        host: String,
        login: String,
        path: String,
        rename_to: Option<String>,
    },
    Relay {
        source_host: String,
        source: String,
        target_host: String,
        destination: String,
    },
    RelayAs {
        source_host: String,
        source_login: Option<String>,
        source: String,
        target_host: String,
        target_login: Option<String>,
        destination: String,
    },
    Transfer {
        host: String,
        direction: remote::Direction,
        local: String,
        remote: String,
    },
    TransferAs {
        host: String,
        login: String,
        direction: remote::Direction,
        local: String,
        remote: String,
    },
    TransferControl {
        id: String,
        action: remote::TransferControl,
    },
    HostRequest,
    HostAdd {
        alias: Option<String>,
    },
    ConfigList,
    CanvasList,
    Canvas {
        request: canvas::Action,
    },
    Theme {
        request: theme::Action,
    },
    OperationList,
    ForwardStatus {
        id: String,
    },
    ForwardStart {
        id: String,
        login: Option<String>,
    },
    ForwardStop {
        id: String,
    },
    ServiceRun {
        login: Option<String>,
        id: String,
        host: String,
        action: String,
    },
    ServiceConnect {
        login: Option<String>,
        id: String,
        forward: String,
    },
    ServiceOpenForward {
        id: String,
        forward: Option<String>,
        login: Option<String>,
    },
    ServiceOpenDirect {
        login: Option<String>,
        id: String,
        host: String,
    },
    OpenService {
        #[serde(default)]
        vnc: bool,
        service: Option<String>,
        forward: Option<String>,
        browser: Option<crate::proxy_browser::Browser>,
    },
    Wait {
        id: String,
    },
    Cancel {
        id: String,
    },
}
const AVATAR_SUGGESTION: &str = "Optional: design a small static SVG avatar for your Agent identity. After access is granted, use the same identity with icon set --file avatar.svg. See oriassh help icon for an example. You can keep the default icon and continue.";

fn status(id: &str, e: &Entry) -> Value {
    match &e.work {
        Work::HumanInput { session, .. } => {
            json!({"status":"waiting_for_input","operationId":id,"sessionId":session})
        }
        Work::HostList(_) | Work::Inventory(_) | Work::Theme(_) | Work::Canvas(_) => {
            json!({"status":if e.waiting{"waiting_for_approval"}else{"running"},"operationId":id})
        }
        Work::Pair(p) => match &p.code {
            Some(code) => json!({"status":"waiting_for_pairing","operationId":id,"code":code}),
            None => {
                json!({"status":"waiting_for_access","operationId":id,"hint":"Approve CLI access in OriaSSH. A waiting command resumes automatically; with --no-wait, retry the original command after approval."})
            }
        },
        Work::Plan(_) => {
            json!({"status":if e.waiting{"waiting_for_approval"}else{"previewed"},"operationId":id})
        }
        Work::Remote(job) => job.status(id),
        Work::Local(job) => job.status(id),
        Work::Done(v) => v.clone(),
    }
}
pub(crate) fn dispatch(
    state: &AppState,
    app: &tauri::AppHandle,
    owner: &str,
    body: Value,
) -> Result<Value, String> {
    let cmd: Command = serde_json::from_value(body).map_err(|_| "invalid_arguments")?;
    if let Command::TransferControl { id, action } = &cmd {
        return tauri::async_runtime::block_on(remote::control_transfer(
            state, app, owner, id, *action,
        ));
    }
    if let Command::ForwardStop { .. } = &cmd {
        let receipt = run(state, owner, cmd);
        if receipt.is_ok() || receipt.as_ref().is_err_and(|error| error == "stop_failed") {
            state.publish(app);
        }
        changed(app);
        return receipt;
    }
    let start_remote = matches!(
        cmd,
        Command::ForwardStart { .. }
            | Command::Transfer { .. }
            | Command::TransferAs { .. }
            | Command::Relay { .. }
            | Command::RelayAs { .. }
            | Command::ServiceRun { .. }
            | Command::ServiceConnect { .. }
            | Command::ServiceOpenForward { .. }
            | Command::ServiceOpenDirect { .. }
            | Command::OpenService { .. }
            | Command::Exec { .. }
            | Command::ExecAs { .. }
            | Command::LocalExec { .. }
            | Command::LocalDelete { .. }
            | Command::HostTest { .. }
            | Command::TaskOpen { .. }
            | Command::TaskOpenAs { .. }
            | Command::TaskOpenDirectory { .. }
            | Command::TaskOpenDirectoryAs { .. }
            | Command::Task {
                request: remote::project::Action::Terminal | remote::project::Action::Exec { .. },
                ..
            }
            | Command::TerminalOpen { .. }
            | Command::TerminalOpenAs { .. }
            | Command::TerminalAttach { .. }
            | Command::TerminalRead { .. }
            | Command::TerminalHistory { .. }
            | Command::TerminalLast { .. }
            | Command::TerminalSend { .. }
            | Command::TerminalExecuteDraft { .. }
            | Command::TerminalClose { .. }
            | Command::File { .. }
            | Command::FileAs { .. }
            | Command::FileMutation { .. }
            | Command::FileMutationAs { .. }
            | Command::Write { .. }
            | Command::WriteAs { .. }
    );
    let task_command = matches!(&cmd, Command::Task { request, .. } if !matches!(request, remote::project::Action::Status { .. } | remote::project::Action::List));
    let desktop_action = matches!(cmd, Command::Theme { .. } | Command::Canvas { .. });
    let is_apply = matches!(
        cmd,
        Command::Apply { .. } | Command::HostUseLogin { .. } | Command::HostAdd { .. }
    );
    use config_activity::Input;
    let _activity = match &cmd {
        Command::Apply { id } => Some(Input::Apply(id)),
        Command::HostAdd { alias } => Some(Input::AddHost(alias.as_deref())),
        Command::HostUseLogin { host, .. } => Some(Input::Login(host)),
        _ => None,
    }
    .and_then(|input| config_activity::begin(state, app, Some(owner), input));
    let mut workers = if is_apply {
        Some(state.workers.blocking_lock())
    } else {
        None
    };
    let terminal_input = matches!(
        cmd,
        Command::TerminalRequestInput { .. } | Command::Cancel { .. }
    );
    let mut value = run(state, owner, cmd)?;
    if (terminal_input && value["notify"] == true) || value["inputReleased"] == true {
        crate::workspace::publish_terminals(app, state.terminals.list());
        if value["notify"] == true {
            notify_request(app);
        }
    }
    if let Some(workers) = workers.as_mut() {
        let removed = deleted_forward_ids(&value);
        if let Some(id) = value["operationId"].as_str() {
            if !removed.is_empty()
                && state
                    .agent_requests
                    .lock()
                    .unwrap()
                    .stopping_forwards
                    .contains_key(id)
            {
                tauri::async_runtime::block_on(super::clear_deleted_sessions(
                    state, workers, &removed,
                ));
                state
                    .agent_requests
                    .lock()
                    .unwrap()
                    .stopping_forwards
                    .remove(id);
            }
        }
    }
    drop(workers);
    if start_remote && value["status"] == "starting" {
        let id = value["operationId"].as_str().unwrap();
        local::schedule(app, id);
        remote::schedule(app, id);
    }
    if task_command {
        changed(app);
    }
    match value["status"].as_str() {
        Some("waiting_for_access" | "waiting_for_pairing" | "waiting_for_approval")
            if value.get("notify").is_some() =>
        {
            notify_request(app)
        }
        Some("completed") if is_apply => {
            state.publish(app);
            changed(app);
        }
        Some("starting" | "waiting_for_approval") if desktop_action => changed(app),
        Some("cancelled") => changed(app),
        _ => {}
    }
    if value["policyChanged"] == true {
        changed(app);
    }
    if let Some(object) = value.as_object_mut() {
        object.remove("notify");
        object.remove("inputReleased");
        object.remove("policyChanged");
    }
    Ok(value)
}
fn request_local_terminal(
    state: &AppState,
    requests: &mut Requests,
    owner: &str,
    config: &Config,
    target: local_terminal::Target,
) -> Result<Value, String> {
    local::request(
        state,
        requests,
        owner,
        config,
        local::Target::Terminal(target),
    )
}

fn session_login(agent: &Agent, host: &Host, login: Option<&str>) -> Result<Host, String> {
    if agent.managed_policy() && login.is_none() {
        return agent.resolve_login(host, Some(&crate::model::primary_login_id(&host.id)));
    }
    agent.resolve_login(host, login)
}

fn stop_agent_forward(state: &AppState, owner: &str, rule: &str) -> Result<Value, String> {
    let mut workers = state.workers.blocking_lock();
    let (worker, operation) = {
        let mut requests = state.agent_requests.lock().unwrap();
        requests.prune();
        let config = state.config.lock().unwrap();
        if !config.agent_access.enabled {
            return Err("disabled".into());
        }
        if !config.agent_access.agents.contains_key(owner) {
            return Err("not_paired".into());
        }
        let Some(worker) = workers
            .get(rule)
            .filter(|worker| !worker.join.is_finished())
        else {
            return remote::cancel_pending_forward(&mut requests, owner, rule);
        };
        let operation = worker
            .agent_operation
            .as_ref()
            .filter(|operation| operation.owner == owner)
            .ok_or("unknown_operation")?
            .id
            .clone();
        if let Ok(entry) = requests.entry(owner, &operation) {
            entry.cancel_remote(&operation);
        }
        (
            workers.remove(rule).expect("worker checked under lock"),
            operation,
        )
    };
    worker.cancel.cancel();
    let stopped = tauri::async_runtime::block_on(worker.join);
    state.trust.lock().unwrap().remove(rule);
    state.settle_stopped(&[rule.to_owned()]);
    stopped.map_err(|_| "stop_failed")?;
    Ok(json!({"status":"completed","result":{"ruleId":rule,"startOperationId":operation}}))
}

fn run(state: &AppState, owner: &str, cmd: Command) -> Result<Value, String> {
    state.allow_launch()?;
    if let Command::ForwardStop { id } = &cmd {
        return stop_agent_forward(state, owner, id);
    }
    // Same lock order as the SSH writer and permanent takeover.
    let _turn_guard = if let Command::TerminalRequestInput { session, .. } = &cmd {
        Some(state.terminals.input_gate(session)?.blocking_lock_owned())
    } else {
        None
    };
    let mut requests = state.agent_requests.lock().unwrap();
    requests.prune();
    let mut cfg = state.config.lock().unwrap();
    if !cfg.agent_access.enabled {
        return Err("disabled".into());
    }
    let agent = cfg.agent_access.agents.get(owner);
    if let Command::Wait { id } | Command::Apply { id } | Command::Cancel { id } = &cmd {
        if requests
            .stopping_forwards
            .get(id)
            .is_some_and(|agent| agent == owner)
        {
            return Ok(json!({"status":"running","operationId":id}));
        }
    }
    let explicit_pair = matches!(cmd, Command::Pair { .. });
    if let Command::Pair { name } | Command::Access { name } = cmd {
        if let Some(a) = agent {
            return Ok(json!({"status":"paired","name":a.name}));
        }
        if !draft::label(&name) {
            return Err("invalid_name".into());
        }
        if !explicit_pair && cfg.agent_access.direct_access {
            if cfg.agent_access.agents.len() >= 64 {
                return Err("agent_limit".into());
            }
            let mut next = cfg.clone();
            next.agent_access
                .agents
                .insert(owner.to_owned(), Agent::new(name));
            next.agent_access.revision += 1;
            state.persist(&next)?;
            *cfg = next;
            return Ok(
                json!({"status":"paired","policyChanged":true,"avatarSuggestion":AVATAR_SUGGESTION}),
            );
        }
        if let Some((id, e)) = requests
            .entries
            .iter()
            .find(|(_, e)| e.owner == owner && matches!(e.work, Work::Pair(_)))
        {
            return Ok(status(id, e));
        }
        let code = explicit_pair.then(|| new_id()[..8].to_uppercase());
        let id = requests.insert(owner, Work::Pair(Pair { name, code }), true)?;
        let mut reply = status(&id, &requests.entries[&id]);
        reply["avatarSuggestion"] = json!(AVATAR_SUGGESTION);
        reply["notify"] = json!(true);
        return Ok(reply);
    }
    if let Command::Wait { id } | Command::Cancel { id } = &cmd {
        if matches!(cmd, Command::Cancel { .. })
            && requests.tasks.get(id).is_some_and(|t| t.handed_off())
        {
            return Err("task_closed".into());
        }
        if let Some(done) = receipt(agent, id) {
            return Ok(done);
        }
        if let Work::HumanInput { session, .. } = &requests.entry(owner, id)?.work {
            let session = session.clone();
            let live = remote::pty::owned(
                &requests,
                &cfg,
                &state.configured_hosts(&cfg),
                owner,
                &session,
                true,
            )
            .is_ok()
                || local_terminal::owned(&requests, &cfg, owner, &session, true).is_ok();
            if !live || matches!(cmd, Command::Cancel { .. }) {
                let released = state.terminals.clear_requested_input(&session, id);
                let e = requests.entry(owner, id)?;
                e.cancel_human_input(id);
                let mut reply = status(id, e);
                reply["inputReleased"] = json!(released);
                return Ok(reply);
            }
        }
        let e = requests.entry(owner, id)?;
        if matches!(cmd, Command::Cancel { .. })
            && e.disclosed_hosts
                .as_ref()
                .is_some_and(|scope| scope.receipt.is_some())
        {
            e.temporary_hosts = None;
            e.disclosed_hosts = None;
            e.finish(json!({"status":"cancelled","operationId":id}));
            return Ok(status(id, e));
        }
        if matches!(&cmd, Command::Wait { .. }) {
            if let Work::HostList(list) = &e.work {
                if agent
                    .is_some_and(|a| list.target_changed(&cfg, &state.configured_hosts(&cfg), a))
                {
                    e.finish(json!({"status":"error","operationId":id,"code":"scope_changed"}));
                }
            }
        }
        if let Some(read) = &e.desktop_read {
            if matches!(cmd, Command::Cancel { .. }) {
                e.finish(json!({"status":"cancelled","operationId":id}));
            } else if !read.allowed(&cfg, &state.configured_hosts(&cfg), owner) {
                e.deny(id);
            }
            return Ok(status(id, e));
        }
        if let Some((kind, key)) = &e.disclosed_inventory {
            if matches!(cmd, Command::Cancel { .. }) {
                e.disclosed_inventory = None;
                e.finish(json!({"status":"cancelled","operationId":id}));
                return Ok(status(id, e));
            }
            let data = kind.receipt(&cfg, agent.ok_or("denied")?, &state.configured_hosts(&cfg))?;
            if digest(&data) != *key {
                return Err("scope_changed".into());
            }
            return Ok(json!({"status":"completed","operationId":id,"result":data}));
        }
        if let Some(disclosed) = e
            .disclosed_hosts
            .as_ref()
            .filter(|scope| scope.receipt.is_some())
        {
            let agent = agent.ok_or("denied")?;
            let hosts = state.configured_hosts(&cfg);
            let mut visible = hosts
                .iter()
                .filter(|h| managed(&cfg, h) && disclosed.covers(agent, h));
            if let Some(HostListReceipt::ForwardStatus { rule, key }) = &disclosed.receipt {
                let rule = cfg
                    .rules
                    .iter()
                    .find(|r| &r.id == rule && digest(r) == *key)
                    .ok_or("scope_changed")?;
                let host = visible.find(|h| h.id == rule.host_id).ok_or("denied")?;
                return Ok(
                    json!({"status":"completed","operationId":id,"result":forward_status(state, &cfg.agent_access.agents[owner], &hosts, host, rule)?}),
                );
            }
            if disclosed.receipt == Some(HostListReceipt::Logins) {
                let host = visible.next().ok_or("denied")?;
                return Ok(
                    json!({"status":"completed","operationId":id,"result":agent_login_items(&cfg.agent_access.agents[owner], host)?}),
                );
            }
            let selected = visible.map(|h| h.id.clone()).collect();
            return Ok(
                json!({"status":"completed","operationId":id,"result":{"items":permissions::host_items(agent,&cfg,&hosts,&selected)}}),
            );
        }
        let scope = match &e.work {
            Work::Remote(j) => Some(&j.scope),
            _ => e.completed_scope.as_ref(),
        };
        if scope.is_some_and(|s| s.link_transferred()) {
            return Err("task_closed".into());
        }
        if matches!(&e.work, Work::Local(job) if !job.valid(&cfg,owner))
            || e.completed_local.as_ref().is_some_and(|receipt| {
                !receipt.valid(&cfg, owner) || !receipt.terminal_source_valid(state)
            })
            || scope.is_some_and(|s| {
                !s.valid(&cfg, &state.configured_hosts(&cfg), owner)
                    || !s.valid_terminal_read(state, owner)
            })
        {
            e.deny(id);
        } else if matches!(cmd, Command::Cancel { .. }) && !matches!(e.work, Work::Done(_)) {
            e.disclosed_hosts = None;
            e.temporary_hosts = None;
            let result = match &e.work {
                Work::Remote(j) => j.cancel_result(),
                Work::Local(job) => {
                    job.cancel.cancel();
                    job.cancel_result()
                }
                _ => Value::Null,
            };
            let mut response = json!({"status":"cancelled","operationId":id});
            if !result.is_null() {
                response["result"] = result;
            }
            e.finish(response);
        }
        let mut reply = status(id, e);
        if let Some(scope) = &e.completed_scope {
            scope.load_desktop_commands(state, owner, &mut reply)?;
        }
        return Ok(reply);
    }
    let agent = agent.ok_or("not_paired")?;
    let hosts = state.configured_hosts(&cfg);
    let mut expanded = false;
    if matches!(cmd, Command::List { .. }) && agent.discover_hosts && agent.preset.is_none() {
        let additions: Vec<_> = hosts
            .iter()
            .filter(|h| {
                managed(&cfg, h)
                    && !agent.hosts.contains_key(&h.id)
                    && !agent.excluded_hosts.contains(&h.id)
            })
            .collect();
        if !additions.is_empty() {
            let mut next = cfg.clone();
            let local = next.agent_access.agents.get_mut(owner).unwrap();
            for h in additions {
                add_discovered_host(local, h);
            }
            next.agent_access.revision += 1;
            state.persist(&next)?;
            *cfg = next;
            expanded = true;
        }
    }
    let agent = &cfg.agent_access.agents[owner];
    let can_disclose = |h: &Host| requests.can_disclose(owner, agent, h);
    match cmd {
        Command::Icon { svg } => {
            if let Some(source) = &svg {
                icon::validate(source)?;
            }
            if agent.icon == svg {
                return Ok(json!({"status":"ok"}));
            }
            let mut next = cfg.clone();
            next.agent_access.agents.get_mut(owner).unwrap().icon = svg;
            // An avatar change cannot invalidate an open permission edit or plan.
            state.persist(&next)?;
            *cfg = next;
            Ok(json!({"status":"ok","policyChanged":true}))
        }
        Command::Relay {
            source_host,
            source,
            target_host,
            destination,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Relay {
                source_host,
                source_login: None,
                source,
                target_host,
                target_login: None,
                destination,
            },
        ),
        Command::RelayAs {
            source_host,
            source_login,
            source,
            target_host,
            target_login,
            destination,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Relay {
                source_host,
                source_login,
                source,
                target_host,
                target_login,
                destination,
            },
        ),
        Command::Transfer {
            host,
            direction,
            local,
            remote,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Transfer {
                host,
                login: None,
                direction,
                local,
                remote,
            },
        ),
        Command::TransferAs {
            host,
            login,
            direction,
            local,
            remote,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Transfer {
                host,
                login: Some(login),
                direction,
                local,
                remote,
            },
        ),
        Command::HostRequest => permissions::host_list(&mut requests, owner, &cfg, &hosts, true),
        Command::HostAdd { alias } => {
            permissions::host_add(state, &mut requests, owner, &mut cfg, &hosts, alias)
        }
        Command::ConfigList => {
            permissions::Inventory::ConfigInventory.request(&mut requests, owner, &cfg, &hosts)
        }
        Command::CanvasList => {
            permissions::Inventory::CanvasInventory.request(&mut requests, owner, &cfg, &hosts)
        }
        Command::Canvas { request } => canvas::request(&mut requests, owner, &cfg, &hosts, request),
        Command::Theme { request } => theme::request(&mut requests, owner, agent, request),
        Command::TaskOpen { host, spec } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Project {
                host,
                login: None,
                spec,
                workspace: false,
            },
        ),
        Command::TaskOpenAs { host, login, spec } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Project {
                host,
                login: Some(login),
                spec,
                workspace: false,
            },
        ),
        Command::TaskOpenDirectory {
            host,
            root,
            options,
        } => {
            let h = hosts.iter().find(|h| h.id == host).ok_or("denied")?;
            let spec = options.apply(remote::project::Spec::for_directory(agent, h, None, root))?;
            remote::request(
                &mut requests,
                owner,
                &cfg,
                &hosts,
                remote::Target::Project {
                    host,
                    login: None,
                    spec,
                    workspace: true,
                },
            )
        }
        Command::TaskOpenDirectoryAs {
            host,
            login,
            root,
            options,
        } => {
            let h = hosts.iter().find(|h| h.id == host).ok_or("denied")?;
            let spec = options.apply(remote::project::Spec::for_directory(
                agent,
                h,
                Some(&login),
                root,
            ))?;
            remote::request(
                &mut requests,
                owner,
                &cfg,
                &hosts,
                remote::Target::Project {
                    host,
                    login: Some(login),
                    spec,
                    workspace: true,
                },
            )
        }
        Command::Task { id, request } => {
            remote::project::command(&mut requests, &cfg, &hosts, owner, &id, request)
        }
        Command::TerminalSessions => {
            let items = state.terminals.list().into_iter().filter_map(|s| {
                let (tab, pane) = state.terminals.pane_location(&s.id).unzip();
                let owned = if s.local {
                    local_terminal::owned(&requests, &cfg, owner, &s.id, true).ok().map(|client| (String::new(),client))
                } else {
                    remote::pty::owned(&requests, &cfg, &hosts, owner, &s.id, true).ok()
                };
                if tab.is_none() && owned.is_none() {
                    return None;
                }
                let login_id = if s.local {
                    let shared = state.terminals.local_reader(&s.id).as_deref() == Some(owner);
                    if !shared && owned.is_none() && (s.agent_name.is_some() ||
                         agent.local_mode(Capability::TerminalAttach) == Mode::Deny || !s.active()) {
                        return None;
                    }
                    None
                } else {
                    let h = hosts.iter().find(|h| h.id == s.host_id && managed(&cfg, h))?;
                    if !requests.can_disclose(owner, agent, h) && owned.is_none() {
                        return None;
                    }
                    let endpoint = session_login(agent, h, s.login_id.as_deref()).ok()?;
                    if agent.ssh_mode_for(&endpoint, Capability::TerminalRead) == Mode::Deny
                        && agent.ssh_mode_for(&endpoint, Capability::TerminalSend) == Mode::Deny
                        && agent.ssh_mode_for(&endpoint, Capability::TerminalAttach) == Mode::Deny {
                        return None;
                    }
                    Some(endpoint.login_id())
                };
                let operation = owned.as_ref().and_then(|(_, client)| client.strip_prefix("agent:"));
                Some(json!({"sessionId":s.id,"hostId":s.host_id,"hostName":s.host_name,"label":s.label,
                    "tab":tab,"pane":pane,"phase":s.phase,"local":s.local,"loginId":login_id,"operationId":operation,
                    "agentAttached":owned.is_some()}))
            }).collect::<Vec<_>>();
            Ok(json!({"status":"ok","items":items}))
        }
        Command::TerminalAttach { session } => {
            if let Ok((_, client)) =
                remote::pty::owned(&requests, &cfg, &hosts, owner, &session, true)
            {
                if state.terminals.agent_controls(&session, &client) {
                    return Ok(json!({"status":"ready","result":{"sessionId":session}}));
                }
            }
            let (pane, route) = state
                .terminals
                .command_pane(&session)
                .ok_or("session_unavailable")?;
            if pane.local {
                if let Ok(client) = local_terminal::owned(&requests, &cfg, owner, &session, true) {
                    if state.terminals.agent_controls(&session, &client) {
                        return Ok(json!({"status":"ready","result":{"sessionId":session}}));
                    }
                }
                if !pane.active()
                    || pane.agent_name.is_some()
                    || state.terminals.pane_location(&session).is_none()
                {
                    return Err("session_unavailable".into());
                }
                return request_local_terminal(
                    state,
                    &mut requests,
                    owner,
                    &cfg,
                    local_terminal::Target::Attach {
                        session,
                        expected_client: pane.client_id,
                        label: pane.label,
                    },
                );
            }
            if !pane.active()
                || pane.agent_name.is_some()
                || state.terminals.pane_location(&session).is_none()
            {
                return Err("session_unavailable".into());
            }
            let target = remote::Target::PtyAttach {
                host: pane.host_id,
                login: pane.login_id,
                session,
                label: pane.label,
            };
            if !target.route_matches(&cfg, &hosts, owner, &route) {
                return Err("denied".into());
            }
            remote::request(&mut requests, owner, &cfg, &hosts, target)
        }
        Command::TerminalStatus { session } => {
            let client =
                if let Ok(client) = local_terminal::owned(&requests, &cfg, owner, &session, true) {
                    client
                } else {
                    remote::pty::owned(&requests, &cfg, &hosts, owner, &session, true)?.1
                };
            let mut result = state.terminals.terminal_input_status(&session, &client)?;
            result["status"] = json!("ok");
            Ok(result)
        }
        Command::TerminalPanes => {
            let (tab, panes) = state.terminals.active_command_panes();
            let sessions: Vec<_> = panes
                .into_iter()
                .filter_map(|(id, host, route, login)| {
                    if host.is_empty() {
                        return (state.terminals.local_reader(&id).as_deref() == Some(owner)
                            || (agent.local_mode(Capability::TerminalRead) != Mode::Deny
                                && local_terminal::owned(&requests, &cfg, owner, &id, false)
                                    .is_ok()))
                        .then_some(id);
                    }
                    let h = hosts.iter().find(|h| h.id == host && managed(&cfg, h))?;
                    let login = login.or_else(|| {
                        agent
                            .managed_policy()
                            .then(|| crate::model::primary_login_id(&host))
                    });
                    let target = remote::Target::DesktopCommand {
                        host,
                        block: None,
                        history: None,
                        login,
                    };
                    (agent.host_visibility(h) != Mode::Deny
                        && target.route_matches(&cfg, &hosts, owner, &route))
                    .then_some(id)
                })
                .collect();
            Ok(json!({"status":"ok","tab":tab,"sessions":sessions}))
        }
        Command::TerminalHistory {
            session,
            tab,
            after,
            query,
            limit,
            list_only,
            record,
        } => {
            if query.len() > 1024
                || !(1..=500).contains(&limit)
                || record
                    .as_ref()
                    .is_some_and(|r| uuid::Uuid::parse_str(r).is_err())
            {
                return Err("invalid_arguments".into());
            }
            if let Some(tab) = tab {
                let (active, panes) = state.terminals.active_command_panes();
                if active != tab || !panes.iter().any(|(id, ..)| id == &session) {
                    return Err("active_tab_changed".into());
                }
            } else if state.terminals.pane_location(&session).is_none() {
                return Err("session_unavailable".into());
            }
            let (pane, route, client) = state
                .terminals
                .agent_read_context(&session, owner)
                .ok_or("session_unavailable")?;
            let host = pane.host_id;
            let login = pane.login_id;
            let through = state.terminals.command_boundary(&session);
            if pane.local {
                if agent.local_mode(Capability::TerminalRead) == Mode::Deny {
                    return Err("denied".into());
                }
                if state.terminals.local_reader(&session).as_deref() != Some(owner) {
                    let client = local_terminal::owned(&requests, &cfg, owner, &session, false)
                        .map_err(|_| "denied")?;
                    return request_local_terminal(
                        state,
                        &mut requests,
                        owner,
                        &cfg,
                        local_terminal::Target::History {
                            session,
                            client,
                            label: pane.label,
                            tab,
                            after,
                            through,
                            query,
                            limit,
                            list_only,
                            block: record,
                        },
                    );
                }
                let page = state.terminals.history_page(
                    &session,
                    owner,
                    "local",
                    crate::terminal::HistoryQuery {
                        tab,
                        after,
                        through,
                        text: &query,
                        limit,
                        list_only,
                        block: record.as_deref(),
                    },
                )?;
                return Ok(json!({"status":"completed","result":page}));
            }
            let history = Some(remote::HistoryPage {
                client,
                session,
                tab,
                after,
                through,
                query,
                limit,
                list_only,
                record,
            });
            let target = remote::Target::DesktopCommand {
                host,
                block: None,
                history,
                login,
            };
            if !target.route_matches(&cfg, &hosts, owner, &route) {
                return Err("denied".into());
            }
            remote::request(&mut requests, owner, &cfg, &hosts, target)
        }
        Command::TerminalLast { host, login } => {
            let h = hosts
                .iter()
                .find(|h| {
                    h.id == host && managed(&cfg, h) && agent.host_visibility(h) != Mode::Deny
                })
                .ok_or("denied")?;
            let route = agent.preview_login_route(&hosts, h, login.as_deref())?;
            let block = state
                .terminals
                .last_command(&host, &crate::service_control::identity(&route), owner)
                .map(|r| r.block);
            remote::request(
                &mut requests,
                owner,
                &cfg,
                &hosts,
                remote::Target::DesktopCommand {
                    host,
                    block,
                    history: None,
                    login,
                },
            )
        }
        command @ (Command::TerminalOpen { .. } | Command::TerminalOpenAs { .. }) => {
            let (host, login) = match command {
                Command::TerminalOpen { host } => (host, None),
                Command::TerminalOpenAs { host, login } => (host, Some(login)),
                _ => unreachable!(),
            };
            if host == LOCAL_TARGET {
                if login.is_some() {
                    return Err("invalid_arguments".into());
                }
                return request_local_terminal(
                    state,
                    &mut requests,
                    owner,
                    &cfg,
                    local_terminal::Target::Open,
                );
            }
            let route = hosts
                .iter()
                .find(|h| h.id == host && managed(&cfg, h))
                .and_then(|h| agent.resolve_login(h, login.as_deref()).ok())
                .and_then(|h| remote::resolved_route(agent, &hosts, &h).ok())
                .map(|hops| crate::service_control::identity(&hops));
            if let Some(route) = route {
                let delegated = requests.entries.iter().find(|(id, entry)| {
                    entry.owner == owner
                        && matches!(&entry.work, Work::Remote(job) if job
                            .delegated_session(&cfg, &hosts, owner, &route)
                            .is_some_and(|session| state.terminals.agent_controls(session, &format!("agent:{id}"))))
                });
                if let Some((id, entry)) = delegated {
                    return Ok(status(id, entry));
                }
            }
            remote::request(
                &mut requests,
                owner,
                &cfg,
                &hosts,
                remote::Target::Pty { host, login },
            )
        }
        Command::TerminalRequestInput { session, finish } => {
            let (client, local) =
                if let Ok(client) = local_terminal::owned(&requests, &cfg, owner, &session, true) {
                    if agent.local_mode(Capability::TerminalExecute) == Mode::Deny {
                        return Err("denied".into());
                    }
                    (client, true)
                } else {
                    let (host, client) =
                        remote::pty::owned(&requests, &cfg, &hosts, owner, &session, true)?;
                    let allowed = hosts
                        .iter()
                        .find(|h| h.id == host)
                        .and_then(|h| {
                            state
                                .terminals
                                .command_pane(&session)
                                .and_then(|(pane, _)| {
                                    session_login(agent, h, pane.login_id.as_deref()).ok()
                                })
                        })
                        .is_some_and(|endpoint| {
                            agent.ssh_mode_for(&endpoint, Capability::TerminalExecute) != Mode::Deny
                        });
                    if !allowed {
                        return Err("denied".into());
                    }
                    (client, false)
                };
            if let Some((id, entry)) = requests.entries.iter().find(|(_,e)| e.owner == owner && matches!(&e.work, Work::HumanInput{session:s,finish:f,..} if s == &session && *f == finish)) {
                return Ok(status(id, entry));
            }
            let id = requests.insert(
                owner,
                Work::HumanInput {
                    submitted: false,
                    local,
                    session: session.clone(),
                    finish,
                },
                false,
            )?;
            if let Err(error) = state
                .terminals
                .start_requested_input(&session, &client, &id, finish)
            {
                requests.entries.remove(&id);
                return Err(error);
            }
            remote::pty::cancel_pending_keys(&mut requests, &session);
            local_terminal::cancel_pending(&mut requests, &session);
            let mut reply = status(&id, &requests.entries[&id]);
            reply["notify"] = json!(true);
            Ok(reply)
        }
        Command::TerminalRead { session, after } => {
            let (pane, route, client) = state
                .terminals
                .agent_read_context(&session, owner)
                .ok_or("session_unavailable")?;
            if pane.local {
                let client = local_terminal::owned(&requests, &cfg, owner, &session, false)?;
                return request_local_terminal(
                    state,
                    &mut requests,
                    owner,
                    &cfg,
                    local_terminal::Target::Read {
                        session,
                        client,
                        label: pane.label,
                        after,
                    },
                );
            }
            if state.terminals.pane_location(&session).is_none() && client.is_none() {
                return Err("session_unavailable".into());
            }
            if let Some(client) = &client {
                let (_, owned) =
                    remote::pty::owned(&requests, &cfg, &hosts, owner, &session, false)?;
                if client != &owned {
                    return Err("denied".into());
                }
            }
            let target = remote::Target::PtyRead {
                host: pane.host_id,
                login: pane.login_id,
                session,
                label: pane.label,
                client,
                after,
            };
            if !target.route_matches(&cfg, &hosts, owner, &route) {
                return Err("denied".into());
            }
            remote::request(&mut requests, owner, &cfg, &hosts, target)
        }
        command @ (Command::TerminalSend { .. }
        | Command::TerminalExecuteDraft { .. }
        | Command::TerminalClose { .. }) => {
            let (session, input) = match command {
                Command::TerminalSend { session, input } => (session, Some(input)),
                Command::TerminalExecuteDraft { session } => (session, None),
                Command::TerminalClose { session } => {
                    (session, Some(remote::pty::Submission::Close))
                }
                _ => unreachable!(),
            };
            let (pane, route) = state
                .terminals
                .command_pane(&session)
                .ok_or("session_unavailable")?;
            let (host, client) = if pane.local {
                (
                    String::new(),
                    local_terminal::owned(&requests, &cfg, owner, &session, true)?,
                )
            } else {
                remote::pty::owned(&requests, &cfg, &hosts, owner, &session, true)?
            };
            state.terminals.agent_writer(&session, &client)?;
            let input = match input {
                Some(input) => input,
                None => {
                    let draft = pane.agent_draft.ok_or("terminal_draft_missing")?;
                    remote::pty::Submission::Draft {
                        id: draft.id,
                        command: draft.command,
                    }
                }
            };
            if pane.local {
                return request_local_terminal(
                    state,
                    &mut requests,
                    owner,
                    &cfg,
                    local_terminal::Target::Input {
                        session,
                        client,
                        label: pane.label,
                        input,
                    },
                );
            }
            let target = remote::Target::PtyInput {
                host,
                login: pane.login_id,
                session,
                label: pane.label,
                client,
                input,
            };
            if !target.route_matches(&cfg, &hosts, owner, &route) {
                return Err("denied".into());
            }
            remote::request(&mut requests, owner, &cfg, &hosts, target)
        }
        Command::Exec { host, argv } if host == LOCAL_TARGET => local::request(
            state,
            &mut requests,
            owner,
            &cfg,
            local::Target::Exec { argv, cwd: None },
        ),
        Command::LocalExec { argv, cwd } => local::request(
            state,
            &mut requests,
            owner,
            &cfg,
            local::Target::Exec { argv, cwd },
        ),
        Command::LocalDelete { paths } => local::request(
            state,
            &mut requests,
            owner,
            &cfg,
            local::Target::Delete { paths },
        ),
        Command::File {
            host,
            path,
            kind,
            offset,
        } if host == LOCAL_TARGET => local::request(
            state,
            &mut requests,
            owner,
            &cfg,
            local::Target::File {
                path: path.into(),
                kind,
                offset,
            },
        ),
        Command::FileMutation {
            host,
            path,
            rename_to,
        } if host == LOCAL_TARGET => local::request(
            state,
            &mut requests,
            owner,
            &cfg,
            local::Target::Mutation {
                path: path.into(),
                rename_to,
            },
        ),
        Command::Write {
            host,
            path,
            data,
            expected,
        } if host == LOCAL_TARGET => local::request(
            state,
            &mut requests,
            owner,
            &cfg,
            local::Target::Write {
                path: path.into(),
                upload: local::Upload::from_encoded(data, expected)?,
            },
        ),
        Command::Exec { host, argv } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Exec {
                host,
                argv,
                project: None,
                login: None,
            },
        ),
        Command::ExecAs { host, login, argv } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Exec {
                host,
                argv,
                project: None,
                login: Some(login),
            },
        ),
        Command::HostTest { host, login } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::HostTest { host, login },
        ),
        Command::Write {
            host,
            path,
            data,
            expected,
        } => {
            let target = remote::write_target(host, path, data, expected, None)?;
            remote::request(&mut requests, owner, &cfg, &hosts, target)
        }
        Command::WriteAs {
            host,
            login,
            path,
            data,
            expected,
        } => {
            let target = remote::write_target(host, path, data, expected, Some(login))?;
            remote::request(&mut requests, owner, &cfg, &hosts, target)
        }
        Command::File {
            host,
            path,
            kind,
            offset,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::File {
                host,
                login: None,
                path,
                kind,
                offset,
            },
        ),
        Command::FileAs {
            host,
            login,
            path,
            kind,
            offset,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::File {
                host,
                login: Some(login),
                path,
                kind,
                offset,
            },
        ),
        Command::FileMutation {
            host,
            path,
            rename_to,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::FileMutation {
                host,
                login: None,
                path,
                rename_to,
            },
        ),
        Command::FileMutationAs {
            host,
            login,
            path,
            rename_to,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::FileMutation {
                host,
                login: Some(login),
                path,
                rename_to,
            },
        ),
        Command::ForwardStart { id, login } => {
            remote::start_forward(&mut requests, owner, &cfg, &hosts, id, login)
        }
        Command::ServiceRun {
            id,
            host,
            action,
            login,
        } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::Service {
                id,
                host,
                action,
                login,
                via: None,
            },
        ),
        Command::ServiceConnect { id, forward, login } => {
            let host = cfg
                .rules
                .iter()
                .find(|r| r.id == forward)
                .ok_or("denied")?
                .host_id
                .clone();
            remote::request(
                &mut requests,
                owner,
                &cfg,
                &hosts,
                remote::Target::Service {
                    id,
                    host,
                    action: "$connect".into(),
                    via: Some(forward),
                    login,
                },
            )
        }
        Command::ServiceOpenForward { id, forward, login } => {
            let target = remote::open_service::select_start(
                state,
                &cfg,
                &hosts,
                agent,
                id,
                forward,
                login,
                |host| requests.can_disclose(owner, agent, host),
            )?;
            remote::request(&mut requests, owner, &cfg, &hosts, target)
        }
        Command::ServiceOpenDirect { id, host, login } => remote::request(
            &mut requests,
            owner,
            &cfg,
            &hosts,
            remote::Target::DirectService { id, host, login },
        ),
        Command::OpenService {
            service,
            forward,
            browser,
            vnc,
        } => {
            let target = remote::open_service::select(
                state,
                &cfg,
                &hosts,
                agent,
                service.as_deref(),
                forward.as_deref(),
                browser,
                vnc,
                |host| requests.can_disclose(owner, agent, host),
            )?;
            remote::request(&mut requests, owner, &cfg, &hosts, target)
        }
        Command::OperationList => {
            let mut items = BTreeMap::new();
            for (id, receipt) in &agent.receipts {
                let phase = if requests.stopping_forwards.contains_key(id) {
                    "running"
                } else {
                    receipt["status"].as_str().unwrap_or("completed")
                };
                items.insert(id, json!({"operationId":id,"kind":"config","status":phase}));
            }
            for (id, entry) in requests.entries.iter().filter(|(_, e)| e.owner == owner) {
                let kind = match &entry.work {
                    Work::HumanInput { .. } => "terminal",
                    Work::Remote(job) => job.operation_kind(),
                    Work::Local(job) => job.operation_kind(),
                    Work::HostList(_) => "host",
                    Work::Inventory(_) => "inventory",
                    Work::Pair(_) => "pair",
                    Work::Plan(_) => "config",
                    Work::Theme(_) => "theme",
                    Work::Canvas(_) => "canvas",
                    Work::Done(_) => entry
                        .completed_scope
                        .as_ref()
                        .map_or("receipt", |scope| scope.operation_kind()),
                };
                let phase = match &entry.work {
                    Work::Done(value) => value["status"].clone(),
                    _ => status(id, entry)["status"].clone(),
                };
                items
                    .entry(id)
                    .or_insert_with(|| json!({"operationId":id,"kind":kind,"status":phase}));
            }
            Ok(json!({"status":"ok","items":items.into_values().collect::<Vec<_>>()}))
        }
        Command::ForwardStatus { id } => {
            let rule = cfg.rules.iter().find(|r| r.id == id).ok_or("denied")?;
            let host = hosts
                .iter()
                .find(|h| h.id == rule.host_id && managed(&cfg, h))
                .ok_or("denied")?;
            if !can_disclose(host) {
                return permissions::request_forward_status(
                    &mut requests,
                    owner,
                    &cfg,
                    &hosts,
                    host,
                    rule,
                );
            }
            let mut result = forward_status(state, agent, &hosts, host, rule)?;
            result["status"] = json!("ok");
            Ok(result)
        }
        Command::ForwardStop { .. } => unreachable!("handled under the forward worker lock"),
        Command::Capabilities { host, login } => {
            let target = if let Some(id) = host {
                if id == LOCAL_TARGET {
                    if login.is_some() {
                        return Err("invalid_arguments".into());
                    }
                    Some(agent.local_capabilities())
                } else {
                    let h = hosts
                        .iter()
                        .find(|h| h.id == id && managed(&cfg, h) && can_disclose(h))
                        .ok_or("denied")?;
                    let account = agent.resolve_login(h, login.as_deref())?;
                    if agent.full_ssh(&account) {
                        read_agent_route(agent, &hosts, &account)?;
                    }
                    Some(json!({
                        "host": h.id, "login": {"id": account.login_id(), "user": account.user},
                        "preset": agent.ssh_preset_for(&account), "fullyManaged":agent.full_ssh(&account),
                        "modes": SSH_CAPS.map(|cap| (cap, agent.ssh_mode_for(&account, cap))).into_iter().collect::<BTreeMap<_, _>>(),
                        "sources": SSH_CAPS.map(|cap| (cap, agent.operation_source(&account,cap))).into_iter().collect::<BTreeMap<_, _>>(),
                        "fixedCommands": agent.effective_fixed_commands(&account),
                        "serviceActions": agent.effective_service_actions(&cfg, &hosts, &account),
                    }))
                }
            } else if login.is_some() {
                return Err("host_required".into());
            } else {
                None
            };
            let defaults = |caps: &[Capability]| {
                caps.iter()
                    .map(|cap| (*cap, agent.general_mode(*cap)))
                    .collect::<BTreeMap<_, _>>()
            };
            let mut software = json!(defaults(&SOFTWARE_CAPS));
            software["configInventory"] =
                json!(permissions::Inventory::ConfigInventory.mode(agent));
            software["canvasInventory"] =
                json!(permissions::Inventory::CanvasInventory.mode(agent));
            Ok(json!({
                "status":"ok","protocol":4,"name":agent.name,
                "defaultPreset":agent.default_preset(), "softwarePreset":agent.software_preset.or(agent.preset),
                "sshPreset":agent.ssh_preset.or(agent.preset),
                "software":software, "sshDefaults":defaults(&SSH_CAPS),
                "sshPolicyScope":if agent.unified_ssh {"allHosts"}else{"perHost"},
                "sshHostDefault":agent.default_host_access(),
                "local":agent.local_capabilities(),
                "target":target, "effective":target,
            }))
        }
        Command::List { kind } => {
            let visible: BTreeSet<_> = hosts
                .iter()
                .filter(|h| managed(&cfg, h) && can_disclose(h))
                .map(|h| h.id.as_str())
                .collect();
            let items: Vec<_> = match kind {
                draft::Resource::Host => return permissions::host_list(&mut requests,owner,&cfg,&hosts,false).map(|mut value| { if expanded {value["policyChanged"]=json!(true);} value }),
                draft::Resource::Service => cfg.services.iter().filter_map(|s| {
                    let host = s.owner_host()?;
                    if !visible.contains(host) { return None; }
                    let protocol = crate::service::direct_protocol(s, &cfg.rules, host);
                    Some(json!({"openProtocol":protocol,"openProtocolByHost":{(host):protocol},"id":s.id,"name":s.name,"hostId":host,"hostIds":[host],"port":s.port,"icon":s.icon,"color":s.color,"directProtocol":s.direct_protocol,"forwardIds":s.rule_ids,"loginId":s.login_by_host.get(host),"loginByHost":s.login_by_host,"executionEnabled":s.execution_enabled,"commandIds":s.actions.iter().map(|a|&a.id).collect::<Vec<_>>(),"checks":{"status":s.control.status_probe.is_some(),"health":s.control.health_probe.is_some(),"startActionId":s.control.start_action_id},"actions":s.actions.iter().map(|a|json!({"id":a.id,"label":a.label,"mode":a.mode})).collect::<Vec<_>>()}))
                }).collect(),
                draft::Resource::Forward => cfg.rules.iter().filter(|r|visible.contains(r.host_id.as_str()))
                    .map(|r|json!({
                        "id":r.id,"name":r.name,"hostId":r.host_id,"kind":r.kind,
                        "bindAddress":r.bind_address,"bindPort":r.bind_port,
                        "targetHost":r.target_host,"targetPort":r.target_port,"icon":r.icon,"color":r.color,"serviceProtocol":r.service_protocol,
                        "autoConnect":r.auto_connect,"reconnect":r.reconnect
                    })).collect()
            };
            Ok(json!({"status":"ok","items":items,"policyChanged":expanded}))
        }
        Command::HostLogins { host } => {
            let host = hosts
                .iter()
                .find(|h| h.id == host && managed(&cfg, h))
                .ok_or("denied")?;
            if !can_disclose(host) {
                return permissions::request_login_host(
                    &mut requests,
                    owner,
                    &cfg,
                    &hosts,
                    host,
                    None,
                );
            }
            let mut result = agent_login_items(agent, host)?;
            result["status"] = json!("ok");
            Ok(result)
        }
        Command::HostUseLogin { host, login } => {
            if agent.managed_policy() {
                return Err("desktop_settings_required".into());
            }
            let target = hosts
                .iter()
                .find(|h| h.id == host && managed(&cfg, h))
                .ok_or("denied")?;
            if !can_disclose(target) {
                return permissions::request_login_host(
                    &mut requests,
                    owner,
                    &cfg,
                    &hosts,
                    target,
                    Some(login),
                );
            }
            login_switch(
                state,
                &mut cfg,
                &hosts,
                &mut requests,
                owner,
                host,
                login,
                None,
            )
        }
        Command::Preview { mut draft } => {
            if draft.login_id.is_some() {
                return Err("invalid_draft".into());
            }
            let (_, host) = authorized(agent, &cfg, &hosts, &draft)?;
            draft.fill_new_styles(&cfg);
            let ids = [new_id(), new_id(), new_id()];
            let mut staged = cfg.clone();
            let result = draft.prepare(state, &mut staged, host, &hosts, &ids)?;
            let mut summary = summary(&cfg, &hosts, host, &draft);
            guarded_config_changes(
                state,
                agent,
                &cfg,
                &staged,
                &hosts,
                &mut summary["affected"],
            )?;
            let plan = Plan {
                base: plan_base(&cfg, &hosts, host, &draft, agent),
                draft: *draft,
                ids,
                summary: summary.clone(),
            };
            let mut preview = summary;
            if host.is_some_and(|h| !can_disclose(h)) {
                preview["target"] = Value::Null;
            }
            let review_has_hidden_route = ["before", "after"].into_iter().any(|side| {
                preview["desktopReview"]["route"][side]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|hop| hop["id"].as_str())
                    .any(|id| {
                        hosts
                            .iter()
                            .find(|h| h.id == id)
                            .is_some_and(|h| !can_disclose(h))
                    })
            });
            if preview.get("desktopReview").is_some()
                && (review_has_hidden_route || host.is_some_and(|h| !can_disclose(h)))
            {
                preview.as_object_mut().unwrap().remove("desktopReview");
                preview["reviewOnDesktop"] = json!(true);
            }
            if preview["changes"]["service"]["previous"].is_object()
                && host.is_some_and(|h| !can_disclose(h))
            {
                preview["changes"]["service"]
                    .as_object_mut()
                    .unwrap()
                    .remove("previous");
                preview["changes"]["service"]["previousOnDesktop"] = json!(true);
            }
            let id = requests.insert(owner, Work::Plan(Box::new(plan)), false)?;
            Ok(json!({"status":"previewed","planId":id,"summary":preview,"result":result}))
        }
        Command::Apply { id } => {
            if let Some(done) = receipt(Some(agent), &id) {
                return Ok(done);
            }
            let e = requests.entry(owner, &id)?;
            if matches!(e.work, Work::Done(_)) || e.waiting {
                return Ok(status(&id, e));
            }
            let reply = apply(state, &mut cfg, &id, e, None)?;
            if !deleted_forward_ids(&reply).is_empty() {
                requests.stopping_forwards.insert(id, owner.to_owned());
            }
            Ok(reply)
        }
        _ => Err("invalid_operation".into()),
    }
}
fn guarded_config_changes(
    state: &AppState,
    agent: &Agent,
    current: &Config,
    next: &Config,
    hosts: &[Host],
    affected: &mut Value,
) -> Result<Mode, String> {
    if !agent.managed_policy() {
        return Ok(Mode::Allow);
    }
    // Desktop startup is a separate execution context. Do not stage an unattended
    // connection later under the desktop user's account on behalf of the Agent.
    let draft_hosts = state.configured_hosts(next);
    for rule in next.rules.iter().filter(|rule| rule.auto_connect) {
        let before = current
            .rules
            .iter()
            .find(|r| r.id == rule.id && r.auto_connect);
        let default_route = |host_list: &[Host]| {
            host_list
                .iter()
                .find(|h| h.id == rule.host_id)
                .and_then(|h| read_route(host_list, h).ok())
        };
        if before.is_none_or(|saved| !saved.same_connection(rule))
            || default_route(hosts) != default_route(&draft_hosts)
        {
            return Err("desktop_settings_required".into());
        }
    }
    let Some(forwards) = affected.get_mut("forwards").and_then(Value::as_array_mut) else {
        return Ok(Mode::Allow);
    };
    let runtimes = state.runtimes.lock().unwrap();
    let mut mode = Mode::Allow;
    for forward in forwards {
        let Some(id) = forward["id"].as_str() else {
            continue;
        };
        let Some(runtime) = runtimes.get(id).filter(|runtime| {
            runtime.desired_running
                || !matches!(
                    runtime.status.as_str(),
                    "stopped" | "failed" | "tested" | "needs-attention"
                )
        }) else {
            continue;
        };
        let mut route = runtime.jump_snapshots.clone();
        let endpoint = runtime.host_snapshot.as_ref().ok_or("scope_changed")?;
        route.push(endpoint.clone());
        agent.validate_route_accounts(&route)?;
        let rule = current
            .rules
            .iter()
            .find(|rule| rule.id == id)
            .ok_or("scope_changed")?;
        let cap = match rule.kind {
            crate::model::ForwardKind::L => Capability::RunLocal,
            crate::model::ForwardKind::R => Capability::RunRemote,
            crate::model::ForwardKind::D => Capability::RunDynamic,
        };
        mode = mode.min(agent.ssh_mode_for(endpoint, cap));
        forward["running"] = json!({"user":endpoint.user,"runId":runtime.run_id});
    }
    if mode == Mode::Deny {
        Err("denied".into())
    } else {
        Ok(mode)
    }
}

fn summary(c: &Config, hosts: &[Host], host: Option<&Host>, draft: &Draft) -> Value {
    let target=host.map(|h|json!({"id":h.id,"name":h.name,"address":h.address,"port":h.port,"user":h.default_login().ok().map(|l|l.user)}));
    let mut summary =
        json!({"target":target,"changes":draft,"affected":draft.affected(c),"sharedHosts":[]});
    let protocols = draft.protocol_changes(c);
    if protocols
        .as_object()
        .is_some_and(|changes| !changes.is_empty())
    {
        summary["protocolChanges"] = protocols;
    }
    if draft.requires_desktop_review(c) {
        summary["desktopReview"] = draft.desktop_review(c, hosts, host);
    }
    if let Some(preview) = draft.template_preview(c) {
        let service = &mut summary["changes"]["service"];
        for key in ["name", "commands", "control", "port", "previous"] {
            if !preview[key].is_null() {
                service[key] = preview[key].clone();
            }
        }
    }
    if let Some((host, id)) = host.zip(draft.login_id.as_ref()) {
        let current = host.default_login().ok().map(|login| login.login_id());
        let from = draft::login_choices(host).find(|login| Some(&login.id) == current.as_ref());
        let to = draft::login_choices(host).find(|login| &login.id == id);
        summary["loginSwitch"] = json!({"from":from,"to":to});
    }
    summary
}
fn plan_base(c: &Config, hosts: &[Host], h: Option<&Host>, draft: &Draft, agent: &Agent) -> String {
    if draft.login_id.is_some() {
        let route = h.and_then(|host| read_route(hosts, host).ok());
        return digest(&(h, route, h.map(|host| agent.host_policy_key(&host.id))));
    }
    // Independent host changes and other agents' receipts do not invalidate a plan.
    // The transaction separately rechecks current grants, dependencies and active resources.
    let rules: Vec<_> = c
        .rules
        .iter()
        .filter(|r| h.is_some_and(|h| r.host_id == h.id))
        .collect();
    let services: Vec<_> = c
        .services
        .iter()
        .filter(|s| h.is_some_and(|h| s.owner_host() == Some(h.id.as_str())))
        .collect();
    digest(&(h, rules, services))
}
fn receipt(a: Option<&Agent>, id: &str) -> Option<Value> {
    a?.receipts
        .iter()
        .find(|(k, _)| k == id)
        .map(|(_, v)| v.clone())
}
fn apply(
    state: &AppState,
    c: &mut Config,
    id: &str,
    e: &mut Entry,
    decision: Option<Decision>,
) -> Result<Value, String> {
    state.allow_launch()?;
    let Work::Plan(p) = &e.work else {
        return Err("invalid_operation".into());
    };
    let agent = c
        .agent_access
        .agents
        .get(&e.owner)
        .filter(|_| c.agent_access.enabled)
        .ok_or("denied")?;
    let hosts = state.configured_hosts(c);

    let (mode, host) = authorized(agent, c, &hosts, &p.draft)?;
    if plan_base(c, &hosts, host, &p.draft, agent) != p.base {
        return Err("stale_plan".into());
    }
    let mut next = c.clone();
    let result = p.draft.prepare(state, &mut next, host, &hosts, &p.ids)?;
    let mut latest = summary(c, &hosts, host, &p.draft);
    let related = guarded_config_changes(state, agent, c, &next, &hosts, &mut latest["affected"])?;
    if latest != p.summary {
        return Err("stale_plan".into());
    }
    if matches!(decision, Some(Decision::Always))
        && (p.draft.destructive()
            || p.draft.requires_desktop_review(c)
            || p.draft.login_id.is_some())
    {
        return Err("once_required".into());
    }
    let needs_review = if agent.managed_policy() {
        p.draft.requires_desktop_review(c) && agent.software_preset != Some(Preset::Full)
    } else {
        p.draft.requires_desktop_review(c)
            || p.draft.destructive() && (p.draft.delete.is_none() || agent.preset.is_none())
    };
    if (needs_review || mode.min(related) == Mode::Ask) && decision.is_none() {
        e.waiting = true;
        e.when = Instant::now();
        return Ok(json!({"status":"waiting_for_approval","operationId":id,"notify":true}));
    }
    let a = next.agent_access.agents.get_mut(&e.owner).ok_or("denied")?;
    if matches!(decision, Some(Decision::Always)) {
        for cap in p.draft.needs(c) {
            if cap == Capability::Create {
                a.create = Mode::Allow;
                if a.preset.is_some() {
                    a.create_override = Some(Mode::Allow);
                }
            } else {
                set_general(a, cap, Mode::Allow);
            }
        }
        next.agent_access.revision += 1;
    }
    let value = json!({"status":"completed","operationId":id,"result":result});
    a.receipts.push((id.into(), value.clone()));
    if a.receipts.len() > 64 {
        a.receipts.remove(0);
    }
    state.persist(&next)?;
    *c = next;
    e.finish(value.clone());
    Ok(value)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Once,
    Always,
    #[serde(rename = "alwaysAllHosts")]
    AlwaysAllHosts,
    Deny,
}
#[cfg(test)]
fn decide(state: &AppState, id: &str, decision: Decision) -> Result<bool, String> {
    decide_selected(state, id, decision, BTreeSet::new())
}
#[cfg(test)]
fn decide_selected(
    state: &AppState,
    id: &str,
    decision: Decision,
    selected: BTreeSet<String>,
) -> Result<bool, String> {
    let (publish, removed) = decide_locked(
        state,
        id,
        decision,
        selected,
        BTreeMap::new(),
        &mut state.agent_requests.lock().unwrap(),
    )?;
    if !removed.is_empty() {
        tauri::async_runtime::block_on(async {
            let mut workers = state.workers.lock().await;
            super::clear_deleted_sessions(state, &mut workers, &removed).await;
        });
        state
            .agent_requests
            .lock()
            .unwrap()
            .stopping_forwards
            .remove(id);
    }
    Ok(publish)
}

fn decide_locked(
    state: &AppState,
    id: &str,
    decision: Decision,
    selected: BTreeSet<String>,
    selected_accounts: BTreeMap<String, String>,
    requests: &mut Requests,
) -> Result<(bool, Vec<String>), String> {
    requests.prune();
    let e = requests
        .entries
        .get_mut(id)
        .filter(|e| e.waiting)
        .ok_or("request_closed")?;
    let mut cfg = state.config.lock().unwrap();
    if !cfg.agent_access.enabled {
        return Err("disabled".into());
    }
    // A stale single-host button must never authorize all hosts after a mode change.
    let decision = if matches!(decision, Decision::Always | Decision::AlwaysAllHosts) {
        let agent = cfg.agent_access.agents.get(&e.owner).ok_or("denied")?;
        let all_hosts = match &e.work {
            Work::HostList(list) => {
                !agent.managed_policy() && agent.unified_ssh && list.add_alias().is_none()
            }
            Work::Remote(job) => job.remembers_all_hosts(agent),
            _ => false,
        };
        if matches!(decision, Decision::AlwaysAllHosts) != all_hosts {
            return Err("scope_changed".into());
        }
        Decision::Always
    } else {
        decision
    };
    if let Work::HostList(list) = &e.work {
        let list = list.clone();
        let owner = e.owner.clone();
        if let Some((review, target)) = list.service_review() {
            let result = review.decide(
                state,
                &mut cfg,
                requests,
                &owner,
                id,
                target,
                decision,
                selected,
                selected_accounts,
            );
            if result.as_ref().is_err_and(|error| error == "scope_changed") {
                requests
                    .entry(&owner, id)?
                    .finish(json!({"status":"error","operationId":id,"code":"scope_changed"}));
            }
            enforce_policy(requests, &cfg, &state.configured_hosts(&cfg));
            return result.map(|publish| (publish, Vec::new()));
        }
        let added = permissions::decide_hosts(
            state,
            &mut cfg,
            id,
            e,
            &list,
            decision,
            selected,
            selected_accounts,
        )?;
        let hosts = state.configured_hosts(&cfg);
        enforce_policy(requests, &cfg, &hosts);
        if let Some((host, login)) = list
            .login_switch()
            .filter(|_| !matches!(decision, Decision::Deny))
        {
            let reply = login_switch(
                state,
                &mut cfg,
                &hosts,
                requests,
                &owner,
                host.into(),
                login.into(),
                Some(id),
            );
            match reply {
                Err(code) => requests
                    .entry(&owner, id)?
                    .finish(json!({"status":"error","operationId":id,"code":code})),
                Ok(value) if value["status"] == "ok" => requests.entry(&owner, id)?.finish(value),
                _ => {}
            }
        }
        if let Some(target) = list
            .continuation()
            .filter(|_| !matches!(decision, Decision::Deny))
        {
            let project_once = matches!(decision, Decision::Once)
                && cfg.agent_access.agents[&owner].managed_policy()
                && target.project_scope().is_some();
            let mut result =
                remote::request_with_id(requests, &owner, &cfg, &hosts, target, Some(id));
            if project_once
                && result.as_ref().is_ok_and(|value| {
                    value["operationId"] == id && value["status"] == "waiting_for_approval"
                })
            {
                let entry = requests.entry(&owner, id)?;
                if let Work::Remote(job) = &mut entry.work {
                    match job.approve(state, &mut cfg, &owner, Decision::Once) {
                        Ok(()) => entry.waiting = false,
                        Err(error) => result = Err(error),
                    }
                }
            }
            let failure = match result {
                Ok(v) if v["operationId"] != id => {
                    Some(json!({"code":"operation_in_progress","operationId":v["operationId"]}))
                }
                Err(code) => Some(json!({"code":code})),
                _ => None,
            };
            if let Some(result) = failure {
                requests.entry(&owner, id)?.finish(json!({"status":"error","operationId":id,"code":result["code"],"result":result}));
            }
        }
        return Ok((added, Vec::new()));
    }
    if !selected.is_empty() || !selected_accounts.is_empty() {
        return Err("invalid_arguments".into());
    }
    if matches!(decision, Decision::Deny) {
        e.deny(id);
        enforce_policy(requests, &cfg, &state.configured_hosts(&cfg));
        return Ok((false, Vec::new()));
    }
    if let Work::Inventory(kind) = e.work {
        kind.decide(state, &mut cfg, id, e, decision)?;
        return Ok((false, Vec::new()));
    }
    if let Work::Canvas(job) = &mut e.work {
        if let Err(error) = job.approve(state, &mut cfg, &e.owner, decision) {
            e.finish(json!({"status":"error","code":error,"operationId":id}));
            return Err(error);
        }
        e.waiting = false;
        e.when = Instant::now();
        if matches!(decision, Decision::Always) {
            let owner = e.owner.clone();
            let hosts = state.configured_hosts(&cfg);
            for entry in requests
                .entries
                .values_mut()
                .filter(|e| e.waiting && e.owner == owner)
            {
                if let Work::Canvas(other) = &mut entry.work {
                    if other.allow_from_policy(&cfg, &hosts, &owner) {
                        entry.waiting = false;
                        entry.when = Instant::now();
                    }
                }
            }
        }
        return Ok((false, Vec::new()));
    }
    if let Work::Theme(job) = &mut e.work {
        theme::approve(state, &mut cfg, &e.owner, job, decision)?;
        e.waiting = false;
        e.when = Instant::now();
        return Ok((false, Vec::new()));
    }
    if let Work::Pair(p) = &e.work {
        let mut next = cfg.clone();
        if next.agent_access.agents.len() >= 64 {
            return Err("agent_limit".into());
        }
        next.agent_access
            .agents
            .insert(e.owner.clone(), Agent::new(p.name.clone()));
        next.agent_access.revision += 1;
        state.persist(&next)?;
        *cfg = next;
        e.finish(json!({"status":"paired","operationId":id}));
        return Ok((false, Vec::new()));
    }
    if let Work::Local(job) = &mut e.work {
        if let Err(error) = job.approve(state, &cfg, &e.owner, decision) {
            if error != "once_required" {
                e.finish(json!({"status":"error","operationId":id,"code":error}));
            }
            return Err(error);
        }
        e.waiting = false;
        return Ok((false, Vec::new()));
    }
    if let Work::Remote(j) = &mut e.work {
        let result = j.approve(state, &mut cfg, &e.owner, decision);
        if let Err(error) = result {
            e.finish(json!({"status":"error","operationId":id,"code":error}));
            return Err(error);
        }
        e.waiting = false;
        return Ok((false, Vec::new()));
    }
    let receipt = apply(state, &mut cfg, id, e, Some(decision)).inspect_err(|error| {
        e.finish(json!({"status":"error","code":error,"operationId":id}));
    })?;
    let removed = deleted_forward_ids(&receipt);
    if !removed.is_empty() {
        requests
            .stopping_forwards
            .insert(id.to_owned(), e.owner.clone());
    }
    Ok((true, removed))
}
fn deleted_forward_ids(receipt: &Value) -> Vec<String> {
    receipt["result"]["deletedForwardIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}

#[tauri::command]
pub async fn agent_decide(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    id: String,
    decision: Decision,
    selected: Option<BTreeSet<String>>,
    selected_accounts: Option<BTreeMap<String, String>>,
) -> Result<(), String> {
    super::command_api::local(&window)?;
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let mut workers = state.workers.blocking_lock();
        let _activity = if matches!(decision, Decision::Deny) {
            None
        } else {
            config_activity::begin(&state, &app, None, config_activity::Input::Approve(&id))
        };
        let result = decide_locked(
            &state,
            &id,
            decision,
            selected.unwrap_or_default(),
            selected_accounts.unwrap_or_default(),
            &mut state.agent_requests.lock().unwrap(),
        );
        if let Ok((_, deleted)) = &result {
            if !deleted.is_empty() {
                tauri::async_runtime::block_on(super::clear_deleted_sessions(
                    &state,
                    &mut workers,
                    deleted,
                ));
                state
                    .agent_requests
                    .lock()
                    .unwrap()
                    .stopping_forwards
                    .remove(&id);
            }
        }
        drop(workers);
        if matches!(result, Ok((true, _))) {
            state.publish(&app)
        }
        if result.is_ok() {
            local::schedule(&app, &id);
            remote::schedule(&app, &id);
        }
        changed(&app);
        result.map(|_| ())
    })
    .await
    .map_err(|_| "request_failed")?
}

#[tauri::command]
pub(crate) fn agent_desktop_finish(
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    id: String,
    result: Value,
    error: Option<String>,
) -> Result<(), String> {
    super::command_api::local(&window)?;
    let mut requests = state.agent_requests.lock().unwrap();
    let e = requests.entries.get_mut(&id).ok_or("request_closed")?;
    if !matches!(&e.work,Work::Theme(job) if job.claimed)
        && !matches!(&e.work,Work::Canvas(job) if job.claimed)
    {
        return Err("request_closed".into());
    }
    let receipt = match error {
        Some(code) => json!({"status":"error","code":code,"operationId":id}),
        None => json!({"status":"completed","operationId":id,"result":result}),
    };
    e.finish(receipt);
    drop(requests);
    changed(&app);
    Ok(())
}

#[cfg(test)]
mod policy_tests;
#[cfg(test)]
mod tests;
