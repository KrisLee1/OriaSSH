//! Interactive SSH channels. Output has lossless bounded flow control; input never enters snapshots.
mod agent;
mod editor;
pub mod local;
use crate::{
    model::{timestamp, FailureKind, Runtime},
    tunnel,
};
use russh::{ChannelMsg, Pty};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::ipc::Channel;
use tokio::sync::{mpsc, watch, Notify};
use tokio_util::sync::CancellationToken;
const OUTPUT_LIMIT: usize = 256 * 1024;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputFinish {
    #[default]
    Enter,
    Key,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_reader: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_draft: Option<AgentDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_input_turn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_finish: Option<InputFinish>,
    #[serde(default)]
    pub service_revision: Option<String>,
    #[serde(default)]
    pub login_id: Option<String>,
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub rule_id: Option<String>,
    pub id: String,
    pub request_id: String,
    pub client_id: String,
    pub host_id: String,
    pub route_host_ids: Vec<String>,
    pub host_name: String,
    pub endpoint: String,
    pub service_id: Option<String>,
    pub action_id: Option<String>,
    pub label: String,
    pub phase: String,
    pub revision: u64,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub submitted: bool,
    pub exit_code: Option<u32>,
    pub exit_signal: Option<String>,
    pub error: Option<String>,
    pub fingerprint: Option<String>,
    pub verification_endpoint: Option<String>,
    pub cols: u32,
    pub rows: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDraft {
    pub id: String,
    pub command: String,
}

impl Session {
    pub fn active(&self) -> bool {
        self.finished_at.is_none()
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub power_shell_editor: bool,
    pub id: String,
    pub sequence: u64,
    pub bytes: Vec<u8>,
}
pub enum Input {
    Data(Vec<u8>),
    Resize(u32, u32),
    Reviewed(agent::Reviewed),
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandResult {
    pub command: String,
    pub cwd: String,
    pub output: String,
    pub truncated: bool,
    pub session_id: String,
    pub(crate) block: String,
    pub sequence: u64,
    #[serde(skip)]
    owner: Option<String>,
}

pub(crate) struct HistoryQuery<'a> {
    pub tab: Option<u64>,
    pub after: u64,
    pub through: u64,
    pub text: &'a str,
    pub limit: usize,
    pub list_only: bool,
    pub block: Option<&'a str>,
}

type ActiveCommandPane = (String, String, String, Option<String>);

struct Entry {
    command_route: Option<String>,
    command_owner: Option<String>,
    agent_client: Option<String>,
    stopped_agents: BTreeSet<String>,
    replay: VecDeque<Frame>,
    replay_bytes: usize,
    editor_waiting: bool,
    reader_probe: Vec<u8>,
    commands: VecDeque<(std::time::Instant, CommandResult)>,
    command_bytes: usize,
    command_sequence: u64,
    power_shell_editor: bool,
    #[cfg(unix)]
    local_shell: Option<(Arc<std::os::fd::OwnedFd>, u32)>,
    session: Session,
    cancel: CancellationToken,
    input: mpsc::Sender<Input>,
    queue: VecDeque<Frame>,
    password_watch: Option<agent::PasswordWatch>,
    bytes: usize,
    sequence: u64,
    sent: Option<u64>,
    channel: Option<Channel<Frame>>,
    credit: Arc<Notify>,
    input_sequence: u64,
    authority: Arc<tokio::sync::Mutex<()>>,
    dimensions: watch::Sender<(u32, u32)>,
}
#[derive(Default)]
pub struct Manager {
    entries: Mutex<BTreeMap<String, Entry>>,
    active_panes: Mutex<(u64, Vec<String>)>,
    pane_groups: Mutex<Vec<Vec<String>>>,
    requests: Mutex<BTreeMap<String, String>>,
}
impl Manager {
    pub(crate) fn bind_command_route(&self, id: &str, route: String) {
        if let Some(entry) = self.entries.lock().unwrap().get_mut(id) {
            entry.command_route = Some(route);
        }
    }
    pub(crate) fn bind_agent_command_route(&self, id: &str, route: String, owner: &str) {
        if let Some(entry) = self.entries.lock().unwrap().get_mut(id) {
            entry.command_route = Some(route);
            entry.command_owner = Some(owner.to_owned());
        }
    }
    pub(crate) fn record_command(
        &self,
        id: &str,
        client: &str,
        command: String,
        cwd: String,
        output: String,
        truncated: bool,
    ) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let entry = entries
            .get_mut(id)
            .filter(|e| {
                e.session.client_id == client
                    && e.command_route.is_some()
                    && (e.session.agent_name.is_none() || e.command_owner.is_some())
            })
            .ok_or("unknown_session")?;
        if entry.session.input_finish.is_some() {
            return Ok(());
        }
        if command.is_empty() || command.len() > 16384 || cwd.len() > 8192 || output.len() > 131072
        {
            return Err("invalid_command_result".into());
        }
        let sequence = entry.command_sequence + 1;
        let mut record = CommandResult {
            command,
            cwd,
            output,
            truncated,
            sequence,
            session_id: id.into(),
            block: uuid::Uuid::new_v4().to_string(),
            owner: entry.command_owner.clone(),
        };
        // Control characters can expand sixfold in the JSON IPC frame.
        while serde_json::to_vec(&record)
            .map_err(|_| "invalid_command_result")?
            .len()
            > 192 * 1024
        {
            let mut cut = record.output.len().div_ceil(2);
            while !record.output.is_char_boundary(cut) {
                cut += 1;
            }
            if cut == 0 {
                return Err("invalid_command_result".into());
            }
            record.output.drain(..cut);
            record.truncated = true;
        }
        let size = record.command.len() + record.cwd.len() + record.output.len();
        entry.command_sequence = sequence;
        entry
            .commands
            .push_back((std::time::Instant::now(), record));
        entry.command_bytes += size;
        while entry.commands.len() > 500 || entry.command_bytes > 2_000_000 {
            let (_, old) = entry.commands.pop_front().unwrap();
            entry.command_bytes -= old.command.len() + old.cwd.len() + old.output.len();
        }
        Ok(())
    }
    pub(crate) fn clear_commands(&self, id: &str, client: &str) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let entry = Self::owner(&mut entries, id, client)?;
        entry.commands.clear();
        entry.command_bytes = 0;
        Ok(())
    }
    pub(crate) fn local_reader(&self, id: &str) -> Option<String> {
        self.entries
            .lock()
            .unwrap()
            .get(id)
            .and_then(|e| e.session.history_reader.clone())
    }
    pub(crate) fn share_local_commands(
        &self,
        id: &str,
        client: &str,
        reader: Option<String>,
    ) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let entry = Self::owner(&mut entries, id, client)?;
        if !entry.session.local {
            return Err("invalid_session".into());
        }
        if let Some(reader) = &reader {
            entry.stopped_agents.remove(reader);
        }
        entry.session.history_reader = reader;
        entry.session.revision += 1;
        Ok(())
    }
    pub(crate) fn revoke_local_shares(&self, owner: Option<&str>) {
        for entry in self.entries.lock().unwrap().values_mut() {
            if owner.is_none() || entry.session.history_reader.as_deref() == owner {
                entry.session.history_reader = None;
                entry.session.revision += 1;
            }
        }
    }
    pub(crate) fn select_panes(&self, ids: Vec<String>) {
        let mut active = self.active_panes.lock().unwrap();
        if active.1 != ids {
            active.0 += 1;
            active.1 = ids;
        }
    }
    pub(crate) fn select_pane_groups(&self, groups: Vec<Vec<String>>) {
        *self.pane_groups.lock().unwrap() = groups;
    }

    pub(crate) fn pane_location(&self, id: &str) -> Option<(usize, usize)> {
        self.pane_groups
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .find_map(|(tab, panes)| {
                panes
                    .iter()
                    .position(|pane| pane == id)
                    .map(|pane| (tab + 1, pane + 1))
            })
    }

    pub(crate) fn command_pane(&self, id: &str) -> Option<(Session, String)> {
        let entries = self.entries.lock().unwrap();
        let e = entries.get(id)?;
        Some((e.session.clone(), e.command_route.clone()?))
    }

    pub(crate) fn agent_read_context(
        &self,
        id: &str,
        owner: &str,
    ) -> Option<(Session, String, Option<String>)> {
        let entries = self.entries.lock().unwrap();
        let e = entries
            .get(id)
            .filter(|e| !e.stopped_agents.contains(owner))?;
        Some((
            e.session.clone(),
            e.command_route.clone()?,
            e.agent_client.clone(),
        ))
    }

    pub(crate) fn active_command_panes(&self) -> (u64, Vec<ActiveCommandPane>) {
        let active = self.active_panes.lock().unwrap();
        let entries = self.entries.lock().unwrap();
        (
            active.0,
            active
                .1
                .iter()
                .filter_map(|id| {
                    let e = entries.get(id)?;
                    Some((
                        id.clone(),
                        e.session.host_id.clone(),
                        e.command_route.clone()?,
                        e.session.login_id.clone(),
                    ))
                })
                .collect(),
        )
    }
    pub(crate) fn history_page(
        &self,
        pane: &str,
        owner: &str,
        route: &str,
        query: HistoryQuery<'_>,
    ) -> Result<serde_json::Value, String> {
        let HistoryQuery {
            tab,
            after,
            through,
            text,
            limit,
            list_only,
            block,
        } = query;
        let active = self.active_panes.lock().unwrap();
        if tab.is_some_and(|tab| active.0 != tab || !active.1.iter().any(|id| id == pane)) {
            return Err("active_tab_changed".into());
        }
        let entries = self.entries.lock().unwrap();
        let entry = entries
            .get(pane)
            .filter(|e| {
                e.command_route.as_deref() == Some(route) && !e.stopped_agents.contains(owner)
            })
            .ok_or("session_unavailable")?;
        let mut items = Vec::new();
        let mut bytes = 0;
        let mut more = false;
        let mut cursor = after;
        for (_, record) in &entry.commands {
            if record.owner.as_deref().is_some_and(|a| a != owner)
                || record.sequence <= after
                || record.sequence > through
                || !record.command.contains(text)
                || block.is_some_and(|block| record.block != block)
            {
                continue;
            }
            let mut item = serde_json::to_value(record).map_err(|_| "invalid_command_result")?;
            if list_only {
                item.as_object_mut()
                    .expect("command object")
                    .remove("output");
            }
            let record_size = serde_json::to_vec(&item)
                .map_err(|_| "invalid_command_result")?
                .len();
            if items.len() >= limit || (!items.is_empty() && bytes + record_size > 192 * 1024) {
                more = true;
                break;
            }
            bytes += record_size;
            items.push(item);
            cursor = record.sequence;
        }
        Ok(
            serde_json::json!({"sessionId":pane,"hostId":entry.session.host_id,"items":items,"next":cursor,"hasMore":more,
            "historyTruncated":entry.commands.front().is_some_and(|(_,c)| c.sequence > after.saturating_add(1))}),
        )
    }
    pub(crate) fn command_boundary(&self, pane: &str) -> u64 {
        self.entries
            .lock()
            .unwrap()
            .get(pane)
            .and_then(|e| e.commands.back())
            .map_or(0, |(_, c)| c.sequence)
    }
    pub(crate) fn last_command(
        &self,
        host: &str,
        route: &str,
        owner: &str,
    ) -> Option<CommandResult> {
        let active = self.active_panes.lock().unwrap();
        let entries = self.entries.lock().unwrap();
        active
            .1
            .iter()
            .filter_map(|id| entries.get(id))
            .filter(|e| {
                e.session.host_id == host
                    && e.command_route.as_deref() == Some(route)
                    && !e.stopped_agents.contains(owner)
            })
            .filter_map(|e| {
                e.commands
                    .iter()
                    .rev()
                    .find(|(_, r)| r.owner.as_deref().is_none_or(|a| a == owner))
            })
            .max_by_key(|(when, _)| *when)
            .map(|(_, block)| block.clone())
    }
    pub fn list(&self) -> Vec<Session> {
        self.entries
            .lock()
            .unwrap()
            .values()
            .map(|e| e.session.clone())
            .collect()
    }
    pub fn busy(&self, service: &str) -> bool {
        self.list()
            .iter()
            .any(|s| s.active() && s.service_id.as_deref() == Some(service))
    }
    pub fn existing(
        &self,
        request: &str,
        client: &str,
        host: &str,
        service: &Option<String>,
        action: &Option<String>,
    ) -> Result<Option<Session>, String> {
        let entries = self.entries.lock().unwrap();
        let requests = self.requests.lock().unwrap();
        let Some(id) = requests.get(request) else {
            return Ok(None);
        };
        let e = entries.get(id).ok_or("requestExpired")?;
        if e.session.client_id != client
            || e.session.host_id != host
            || &e.session.service_id != service
            || &e.session.action_id != action
        {
            return Err("staleSession".into());
        }
        Ok(Some(e.session.clone()))
    }
    pub fn register(
        &self,
        session: Session,
    ) -> Result<(Session, CancellationToken, Option<mpsc::Receiver<Input>>), String> {
        let mut entries = self.entries.lock().unwrap();
        let mut requests = self.requests.lock().unwrap();
        if let Some(id) = requests.get(&session.request_id) {
            let e = entries.get(id).ok_or("requestExpired")?;
            if e.session.client_id != session.client_id
                || e.session.host_id != session.host_id
                || e.session.service_id != session.service_id
                || e.session.action_id != session.action_id
            {
                return Err("staleSession".into());
            }
            return Ok((e.session.clone(), e.cancel.clone(), None));
        }
        if entries.values().filter(|e| e.session.active()).count() >= 8 || requests.len() >= 4096 {
            return Err("terminalLimit".into());
        }
        if entries.len() >= 64 {
            let old = entries
                .iter()
                .filter(|(_, e)| !e.session.active())
                .min_by_key(|(_, e)| e.session.started_at)
                .map(|(id, _)| id.clone())
                .ok_or("terminalLimit")?;
            entries.remove(&old);
        }
        let (cancel, (input, receiver)) = (CancellationToken::new(), mpsc::channel(64));
        requests.insert(session.request_id.clone(), session.id.clone());
        entries.insert(
            session.id.clone(),
            Entry {
                command_route: None,
                command_owner: None,
                stopped_agents: BTreeSet::new(),
                agent_client: session
                    .agent_name
                    .as_ref()
                    .map(|_| session.client_id.clone()),
                replay: VecDeque::new(),
                replay_bytes: 0,
                editor_waiting: false,
                reader_probe: Vec::new(),
                commands: VecDeque::new(),
                command_bytes: 0,
                command_sequence: 0,
                power_shell_editor: false,
                #[cfg(unix)]
                local_shell: None,
                session: session.clone(),
                cancel: cancel.clone(),
                input,
                queue: VecDeque::new(),
                password_watch: None,
                bytes: 0,
                sequence: 0,
                sent: None,
                channel: None,
                credit: Arc::new(Notify::new()),
                input_sequence: 0,
                authority: Default::default(),
                dimensions: watch::channel((session.cols, session.rows)).0,
            },
        );
        Ok((session, cancel, Some(receiver)))
    }
    pub fn change(&self, id: &str, update: impl FnOnce(&mut Session)) {
        if let Some(e) = self.entries.lock().unwrap().get_mut(id) {
            update(&mut e.session);
            e.session.revision += 1;
        }
    }
    fn enable_powershell_editor(&self, id: &str) {
        if let Some(entry) = self.entries.lock().unwrap().get_mut(id) {
            entry.power_shell_editor = true;
        }
    }
    pub fn local_foreground(&self, id: &str, client: &str) -> Result<bool, String> {
        let mut entries = self.entries.lock().unwrap();
        let entry = Self::owner(&mut entries, id, client)?;
        #[cfg(unix)]
        if let Some((master, shell)) = &entry.local_shell {
            use std::os::fd::AsRawFd;
            let group = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
            return Ok(group > 0 && group as u32 != *shell);
        }
        #[cfg(not(unix))]
        let _ = entry;
        Ok(false)
    }
    pub fn finish(&self, id: &str, phase: &str, error: Option<String>) {
        #[cfg(unix)]
        if let Some(entry) = self.entries.lock().unwrap().get_mut(id) {
            entry.local_shell.take();
        }
        self.change(id, |s| {
            s.agent_draft = None;
            s.phase = phase.into();
            s.error = error;
            s.finished_at = Some(timestamp());
            s.desktop_input_turn = None;
            s.input_finish = None;
            s.fingerprint = None;
            s.verification_endpoint = None;
        });
    }
    fn owner<'a>(
        entries: &'a mut BTreeMap<String, Entry>,
        id: &str,
        client: &str,
    ) -> Result<&'a mut Entry, String> {
        let e = entries.get_mut(id).ok_or("sessionMissing")?;
        if e.session.client_id != client {
            return Err("staleSession".into());
        }
        Ok(e)
    }
    fn pump(e: &mut Entry) {
        if e.sent.is_none() {
            if let (Some(channel), Some(frame)) = (&e.channel, e.queue.front()) {
                if channel.send(frame.clone()).is_ok() {
                    e.sent = Some(frame.sequence);
                } else {
                    e.channel = None;
                    e.cancel.cancel();
                }
            }
        }
    }
    pub fn attach(&self, id: &str, client: &str, channel: Channel<Frame>) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let e = entries.get_mut(id).ok_or("sessionMissing")?;
        if e.session.client_id != client
            && !(e.agent_client.as_deref() == Some(&e.session.client_id)
                && uuid::Uuid::parse_str(client).is_ok())
        {
            return Err("staleSession".into());
        }

        if e.channel.is_some() {
            return Err("alreadyAttached".into());
        }
        if e.session.client_id != client {
            e.session.client_id = client.into();
            e.session.revision += 1;
        }
        e.channel = Some(channel);
        e.sent = None;
        Self::pump(e);
        Ok(())
    }
    pub fn ack(&self, id: &str, client: &str, sequence: u64) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::owner(&mut entries, id, client)?;
        if e.sent == Some(sequence) {
            if let Some(frame) = e.queue.pop_front() {
                e.bytes -= frame.bytes.len();
            }
            e.sent = None;
            e.credit.notify_one();
            Self::pump(e);
        }
        Ok(())
    }
    pub async fn output(&self, id: &str, bytes: &[u8], cancel: &CancellationToken) -> bool {
        for part in bytes.chunks(16384) {
            loop {
                let credit = {
                    let mut entries = self.entries.lock().unwrap();
                    let Some(e) = entries.get_mut(id) else {
                        return false;
                    };
                    // Before handoff retain a bounded replay window for both the CLI and the desktop.
                    if e.channel.is_none()
                        && e.agent_client.as_deref() == Some(&e.session.client_id)
                    {
                        while e.bytes + part.len() > OUTPUT_LIMIT || e.queue.len() >= 512 {
                            if let Some(frame) = e.queue.pop_front() {
                                e.bytes -= frame.bytes.len();
                            } else {
                                break;
                            }
                        }
                    }
                    if e.bytes + part.len() <= OUTPUT_LIMIT {
                        if e.command_route.is_some()
                            && (!e.session.local || e.agent_client.is_some())
                        {
                            e.reader_probe.extend_from_slice(part);
                            let osc = format!("\x1b]6973;{};", e.session.id);
                            let ready = format!("{osc}ready");
                            let init = format!("{osc}initPowerShell;0;\x07");
                            let saw = |marker: &str| {
                                e.reader_probe
                                    .windows(marker.len())
                                    .any(|part| part == marker.as_bytes())
                            };
                            if saw(&ready) {
                                e.editor_waiting = true;
                                e.reader_probe.clear();
                                if e.agent_client.is_some() {
                                    Self::use_native_prompt(e);
                                }
                            } else if e.agent_client.is_some()
                                && e.power_shell_editor
                                && saw(&init)
                                && e.input.try_send(Input::Data(vec![b'\r'])).is_ok()
                            {
                                // PowerShell needs an empty initial line before its reader is ready.
                                e.reader_probe.clear();
                            } else {
                                let drop_count =
                                    e.reader_probe.len().saturating_sub(init.len() - 1);
                                e.reader_probe.drain(..drop_count);
                            }
                        }
                        e.sequence += 1;
                        let frame = Frame {
                            power_shell_editor: e.power_shell_editor,
                            id: id.into(),
                            sequence: e.sequence,
                            bytes: part.to_vec(),
                        };
                        if (!e.session.local || e.agent_client.is_some())
                            && e.session.input_finish.is_none()
                        {
                            while e.replay_bytes + part.len() > OUTPUT_LIMIT
                                || e.replay.len() >= 512
                            {
                                if let Some(old) = e.replay.pop_front() {
                                    e.replay_bytes -= old.bytes.len();
                                }
                            }
                            e.replay_bytes += part.len();
                            e.replay.push_back(frame.clone());
                        }
                        e.queue.push_back(frame);
                        e.bytes += part.len();
                        Self::pump(e);
                        None
                    } else {
                        Some(e.credit.clone())
                    }
                };
                if let Some(credit) = credit {
                    tokio::select! {_=cancel.cancelled()=>return false,_=credit.notified()=>{}}
                } else {
                    break;
                }
            }
        }
        true
    }
    pub fn input(
        &self,
        id: &str,
        client: &str,
        sequence: u64,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        if bytes.is_empty() || bytes.len() > 4096 {
            return Err("inputLimit".into());
        }
        let mut entries = self.entries.lock().unwrap();
        let e = Self::owner(&mut entries, id, client)?;
        if e.session.agent_name.is_some() {
            return Err("takeoverRequired".into());
        }
        if e.session.phase != "running" || !e.session.active() {
            return Err("notRunning".into());
        }
        if sequence <= e.input_sequence {
            return Ok(());
        }
        if sequence != e.input_sequence + 1 {
            return Err("inputSequence".into());
        }
        let leaves_editor = [
            b"#oria run ".as_slice(),
            b"#oria raw ",
            b"#oria logout ",
            b"#oria delegate ",
        ]
        .iter()
        .any(|prefix| bytes.starts_with(prefix));
        e.input
            .try_send(Input::Data(bytes))
            .map_err(|_| "inputBusy")?;
        if leaves_editor {
            e.editor_waiting = false;
        }
        e.input_sequence = sequence;
        Ok(())
    }
    pub fn resize(&self, id: &str, client: &str, cols: u32, rows: u32) -> Result<(), String> {
        dimensions(cols, rows)?;
        let mut entries = self.entries.lock().unwrap();
        let e = Self::owner(&mut entries, id, client)?;
        if !e.session.active() {
            return Ok(());
        }
        if e.session.cols == cols && e.session.rows == rows {
            return Ok(());
        }
        e.dimensions.send_replace((cols, rows));
        e.session.cols = cols;
        e.session.rows = rows;
        Ok(())
    }
    fn size_receiver(&self, id: &str) -> Option<watch::Receiver<(u32, u32)>> {
        self.entries
            .lock()
            .unwrap()
            .get(id)
            .map(|e| e.dimensions.subscribe())
    }
    pub fn cancel(&self, id: &str, client: &str) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::owner(&mut entries, id, client)?;
        e.cancel.cancel();
        Ok(())
    }
    pub fn detach(&self, id: &str, client: &str) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::owner(&mut entries, id, client)?;
        e.channel = None;
        e.sent = None;
        e.cancel.cancel();
        e.credit.notify_one();
        Ok(())
    }
    pub fn cancel_all(&self) {
        for e in self.entries.lock().unwrap().values() {
            e.cancel.cancel();
            e.credit.notify_one();
        }
    }
    pub fn forget(&self, id: &str, client: &str) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let Some(e) = entries.get(id) else {
            return Ok(());
        };
        if e.session.active() {
            if e.session.client_id != client {
                return Err("staleSession".into());
            }
            return Err("stillRunning".into());
        }
        entries.remove(id);
        Ok(())
    }
}
pub fn dimensions(cols: u32, rows: u32) -> Result<(), String> {
    if !(2..=500).contains(&cols) || !(1..=300).contains(&rows) {
        Err("invalidSize".into())
    } else {
        Ok(())
    }
}
pub type Changed = Arc<dyn Fn() + Send + Sync>;
pub struct Request {
    pub hops: Vec<tunnel::HopRequest>,
    pub command: Option<String>,
    pub timeout_secs: Option<u64>,
    pub success_codes: Vec<u32>,
    pub notify: tunnel::Notify,
    pub prompt: tunnel::TrustPrompt,
    pub observer: Option<tunnel::PasswordObserver>,
    pub validate: Arc<dyn Fn() -> bool + Send + Sync>,
    pub changed: Changed,
}
pub async fn execute(
    manager: Arc<Manager>,
    id: String,
    cancel: CancellationToken,
    input: mpsc::Receiver<Input>,
    request: Request,
) {
    let runtime = Arc::new(Mutex::new(Runtime::default()));
    let connection = match tunnel::connect(
        request.hops,
        None,
        &cancel,
        &request.notify,
        request.prompt,
        &runtime,
        request.observer,
    )
    .await
    {
        Ok(Some(c)) => c,
        Ok(None) => {
            manager.finish(&id, "disconnected", Some("notExecuted".into()));
            (request.changed)();
            return;
        }
        Err(e) if e.credentials_required => {
            manager.finish(&id, "credentialsRequired", None);
            (request.changed)();
            return;
        }
        Err(e) => {
            manager.finish(
                &id,
                "failed",
                Some(
                    match e.kind {
                        FailureKind::Authentication => "authentication",
                        FailureKind::HostKey => "hostKey",
                        FailureKind::Timeout => "connectionTimeout",
                        _ => "connectionFailed",
                    }
                    .into(),
                ),
            );
            (request.changed)();
            return;
        }
    };
    execute_connected(
        manager,
        id,
        cancel,
        input,
        connection,
        ChannelRequest {
            desktop_editor: true,
            command: request.command,
            timeout_secs: request.timeout_secs,
            success_codes: request.success_codes,
            validate: request.validate,
            changed: request.changed,
        },
    )
    .await;
}

pub(crate) struct ChannelRequest {
    pub desktop_editor: bool,
    pub command: Option<String>,
    pub timeout_secs: Option<u64>,
    pub success_codes: Vec<u32>,
    pub validate: Arc<dyn Fn() -> bool + Send + Sync>,
    pub changed: Changed,
}

pub(crate) async fn execute_connected(
    manager: Arc<Manager>,
    id: String,
    cancel: CancellationToken,
    mut input: mpsc::Receiver<Input>,
    connection: tunnel::Connection,
    request: ChannelRequest,
) {
    let result = async {
        if !(request.validate)() {
            return ("failed", Some("staleSession".into()));
        }
        let editor = if request.command.is_none() {
            editor::startup(&connection, &id, request.desktop_editor).await
        } else {
            None
        };
        let opened = tokio::time::timeout(Duration::from_secs(15), connection.open_session()).await;
        let Ok(Ok(mut channel)) = opened else {
            return ("failed", Some("channelRejected".into()));
        };
        let size = manager
            .list()
            .into_iter()
            .find(|s| s.id == id)
            .map(|s| (s.cols, s.rows))
            .unwrap_or((80, 24));
        manager.change(&id, |s| s.phase = "opening-pty".into());
        (request.changed)();
        let negotiate = async {
            channel
                .request_pty(
                    true,
                    "xterm-256color",
                    size.0,
                    size.1,
                    0,
                    0,
                    &[
                        (Pty::ECHO, 1),
                        (Pty::ICANON, 1),
                        (Pty::ISIG, 1),
                        (Pty::IUTF8, 1),
                    ],
                )
                .await
                .map_err(|_| "ptyRejected")?;
            loop {
                match channel.wait().await {
                    Some(ChannelMsg::Success) => break,
                    Some(ChannelMsg::Failure) | None => return Err("ptyRejected"),
                    _ => {}
                }
            }
            if !(request.validate)() {
                return Err("staleSession");
            }
            manager.change(&id, |s| s.submitted = true);
            if let Some(command) = &request.command {
                channel
                    .exec(true, command.as_bytes().to_vec())
                    .await
                    .map_err(|_| "remoteUnknown")?;
            } else if let Some(ref startup) = editor {
                channel
                    .exec(true, startup.command.as_bytes().to_vec())
                    .await
                    .map_err(|_| "shellRejected")?;
            } else {
                channel
                    .request_shell(true)
                    .await
                    .map_err(|_| "shellRejected")?;
            }
            let mut try_plain_shell = editor.is_some();
            let mut early = Vec::new();
            loop {
                match channel.wait().await {
                    Some(ChannelMsg::Success) => {
                        if try_plain_shell && editor.as_ref().is_some_and(|e| e.powershell) {
                            manager.enable_powershell_editor(&id);
                        }
                        return Ok(early);
                    }
                    Some(ChannelMsg::Failure) if try_plain_shell => {
                        try_plain_shell = false;
                        channel
                            .request_shell(true)
                            .await
                            .map_err(|_| "shellRejected")?;
                    }
                    Some(ChannelMsg::Failure) | None => {
                        return Err(if request.command.is_some() {
                            "execRejected"
                        } else {
                            "shellRejected"
                        })
                    }
                    Some(ChannelMsg::Data { data }) => {
                        if early.len() + data.len() > OUTPUT_LIMIT {
                            return Err("negotiationOverflow");
                        }
                        early.extend_from_slice(&data);
                    }
                    _ => {}
                }
            }
        };
        let early = match tokio::time::timeout(Duration::from_secs(15), negotiate).await {
            Ok(Ok(early)) => early,
            Ok(Err(e)) => return ("failed", Some(e.into())),
            Err(_) => return ("failed", Some("sessionTimeout".into())),
        };
        manager.change(&id, |s| s.phase = "running".into());
        (request.changed)();
        let (mut reader, writer) = channel.split();
        let mut exit = None;
        let read = async {
            if !manager.output(&id, &early, &cancel).await {
                return ("disconnected", Some("remoteUnknown".into()));
            }
            loop {
                match reader.wait().await {
                    Some(ChannelMsg::Data { data })
                    | Some(ChannelMsg::ExtendedData { data, .. }) => {
                        if !manager.output(&id, &data, &cancel).await {
                            return ("disconnected", Some("remoteUnknown".into()));
                        }
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        manager.change(&id, |s| s.exit_code = Some(exit_status));
                        exit = Some(
                            if request.command.is_none()
                                || request.success_codes.contains(&exit_status)
                            {
                                ("exited", None)
                            } else {
                                ("failed", Some("exitCode".into()))
                            },
                        );
                        break;
                    }
                    Some(ChannelMsg::ExitSignal { signal_name, .. }) => {
                        manager.change(&id, |s| s.exit_signal = Some(format!("{signal_name:?}")));
                        exit = Some(("failed", Some("exitSignal".into())));
                        break;
                    }
                    Some(ChannelMsg::Close) | None => {
                        return ("interrupted", Some("remoteUnknown".into()));
                    }
                    _ => {}
                }
            }
            let _ = tokio::time::timeout(crate::commands::EXIT_DRAIN_TIME, async {
                while let Some(message) = reader.wait().await {
                    match message {
                        ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                            if !manager.output(&id, &data, &cancel).await {
                                break;
                            }
                        }
                        ChannelMsg::Eof | ChannelMsg::Close => break,
                        _ => {}
                    }
                }
            })
            .await;
            exit.clone().expect("remote exit received")
        };
        let mut sizes = manager.size_receiver(&id).unwrap();
        let write = async {
            let size = *sizes.borrow_and_update();
            if writer.window_change(size.0, size.1, 0, 0).await.is_err() {
                return ("interrupted", Some("remoteUnknown".into()));
            }
            loop {
                let event = tokio::select! {
                    event=input.recv()=>match event {Some(event)=>event,None=>return ("disconnected",None)},
                    changed=sizes.changed()=>{if changed.is_err() {return ("disconnected",None);}let size=*sizes.borrow_and_update();Input::Resize(size.0,size.1)}
                };
                let result = match event {
                    Input::Reviewed(item) => {
                        let _authority = item.gate.lock().await;
                        if !manager.reviewed_writer(&id, &item) || !(item.valid)() {
                            let _ = item.ack.send(None);
                            continue;
                        }
                        let Ok(result) = tokio::time::timeout(
                            Duration::from_secs(5),
                            writer.data_bytes(item.bytes),
                        )
                        .await
                        else {
                            let _ = item.ack.send(Some(false));
                            return ("interrupted", Some("remoteUnknown".into()));
                        };
                        let _ = item.ack.send(Some(result.is_ok()));
                        result
                    }
                    Input::Data(bytes) => writer.data_bytes(bytes).await,
                    Input::Resize(cols, rows) => writer.window_change(cols, rows, 0, 0).await,
                };
                if result.is_err() {
                    return ("interrupted", Some("remoteUnknown".into()));
                }
            }
        };
        let outcome = tokio::select! {
            biased;
            result = read => result,
            result = write => result,
            _ = crate::commands::execution_deadline(request.timeout_secs.unwrap_or_default()) => {
                ("timedOut", Some("remoteUnknown".into()))
            }
        };
        exit.unwrap_or(outcome)
    };
    let (phase, error) = tokio::select! {biased;_=cancel.cancelled()=>("disconnected",Some("remoteUnknown".into())),result=result=>result};
    connection.close().await;
    manager.finish(&id, phase, error);
    (request.changed)();
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session(id: &str) -> Session {
        Session {
            input_finish: None,
            desktop_input_turn: None,
            history_reader: None,
            agent_draft: None,
            agent_name: None,
            local: false,
            rule_id: None,
            id: id.into(),
            request_id: format!("request-{id}"),
            client_id: "owner".into(),
            host_id: "host".into(),
            route_host_ids: vec!["host".into()],
            login_id: None,
            service_revision: None,
            host_name: "test".into(),
            endpoint: "test".into(),
            service_id: None,
            action_id: None,
            label: "test".into(),
            phase: "running".into(),
            revision: 1,
            started_at: 1,
            finished_at: None,
            submitted: true,
            exit_code: None,
            exit_signal: None,
            error: None,
            fingerprint: None,
            verification_endpoint: None,
            cols: 80,
            rows: 24,
        }
    }
    #[tokio::test]
    async fn history_follows_active_split_tab_with_stable_cursors_and_owners() {
        let manager = Manager::default();
        for id in ["left", "right", "hidden"] {
            manager.register(session(id)).unwrap();
            manager.bind_command_route(id, id.into());
            for line in ["first", "other", "first again"] {
                manager
                    .record_command(
                        id,
                        "owner",
                        line.into(),
                        "/work".into(),
                        format!("output {id}"),
                        false,
                    )
                    .unwrap();
            }
        }
        manager.select_panes(vec!["right".into(), "left".into()]);
        let (tab, panes) = manager.active_command_panes();
        assert_eq!(
            panes.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
            ["right", "left"]
        );
        let page = |pane, after, cap| {
            manager.history_page(
                pane,
                "alpha",
                pane,
                HistoryQuery {
                    tab: Some(tab),
                    after,
                    through: 3,
                    text: "first",
                    limit: cap,
                    list_only: false,
                    block: None,
                },
            )
        };
        let first = page("left", 0, 1).unwrap();
        assert_eq!(first["items"][0]["command"], "first");
        assert_eq!(first["items"][0]["output"], "output left");
        assert_eq!(first["hasMore"], true);
        let next = page("left", first["next"].as_u64().unwrap(), 1).unwrap();
        assert_eq!(next["items"][0]["command"], "first again");
        assert_eq!(next["hasMore"], false);
        assert_eq!(
            page("right", 0, 2).unwrap()["items"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(page("hidden", 0, 5).is_err());
        manager.bind_agent_command_route("left", "left".into(), "beta");
        manager
            .record_command(
                "left",
                "owner",
                "private".into(),
                "/work".into(),
                "other agent".into(),
                false,
            )
            .unwrap();
        assert!(manager
            .history_page(
                "left",
                "alpha",
                "left",
                HistoryQuery {
                    tab: Some(tab),
                    after: 0,
                    through: 4,
                    text: "private",
                    limit: 5,
                    list_only: false,
                    block: None
                }
            )
            .unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty());
        manager.select_panes(vec!["hidden".into()]);
        assert_eq!(page("left", 0, 5).unwrap_err(), "active_tab_changed");
        manager.select_panes(vec!["right".into(), "left".into()]);
        assert!(page("left", 0, 5).is_err());
        manager.clear_commands("right", "owner").unwrap();
        manager
            .record_command(
                "right",
                "owner",
                "fresh".into(),
                "/".into(),
                "ok".into(),
                false,
            )
            .unwrap();
        let tab = manager.active_command_panes().0;
        let fresh = manager
            .history_page(
                "right",
                "alpha",
                "right",
                HistoryQuery {
                    tab: Some(tab),
                    after: 0,
                    through: 4,
                    text: "",
                    limit: 5,
                    list_only: false,
                    block: None,
                },
            )
            .unwrap();
        assert_eq!(fresh["items"][0]["sequence"], 4);
        assert_eq!(fresh["items"].as_array().unwrap().len(), 1);
    }
    #[tokio::test]
    async fn password_watch_uses_fresh_unterminated_output_and_allows_a_retry() {
        let manager = Manager::default();
        let mut s = session("shared");
        s.agent_name = Some("agent".into());
        let (_, cancel, _input) = manager.register(s).unwrap();
        manager.output("shared", b"Password:", &cancel).await;
        manager.watch_agent_line("shared", Some("send"));
        assert_eq!(manager.pending_password("shared"), None);
        manager.output("shared", b"Password:\r\n", &cancel).await;
        assert_eq!(manager.pending_password("shared"), None);
        manager
            .output("shared", b"\x1b[1m[sudo] pass", &cancel)
            .await;
        assert_eq!(manager.pending_password("shared"), None);
        manager
            .output("shared", b"word for tester:\x1b[0m ", &cancel)
            .await;
        assert_eq!(manager.pending_password("shared").as_deref(), Some("send"));
        manager
            .start_requested_input("shared", "owner", "turn", InputFinish::Enter)
            .unwrap();
        assert_eq!(
            manager.agent_page("shared", "owner", 0).unwrap()["inputOperationId"],
            "turn"
        );
        assert!(manager.clear_requested_input("shared", "turn"));
        assert_eq!(manager.pending_password("shared"), None);
        manager
            .output("shared", "\r\n[sudo] tester 的密码：".as_bytes(), &cancel)
            .await;
        assert_eq!(manager.pending_password("shared").as_deref(), Some("send"));
        manager
            .output(
                "shared",
                b"\r\n\x1b]6973;shared;nativePrompt;0;payload\x07$ ",
                &cancel,
            )
            .await;
        assert_eq!(manager.pending_password("shared"), None);
        assert!(!manager.watching_submission("shared", "send"));
        manager.output("shared", b"\r\nPassword:", &cancel).await;
        assert_eq!(manager.pending_password("shared"), None);
    }

    #[tokio::test]
    async fn desktop_input_turn_preserves_the_pty_and_invalidates_old_writers() {
        let manager = Manager::default();
        let mut s = session("shared");
        s.agent_name = Some("agent".into());
        let (_, cancel, mut input) = manager.register(s).unwrap();
        manager.output("shared", b"first", &cancel).await;
        let turn = "turn-1";
        manager
            .start_requested_input("shared", "owner", turn, InputFinish::Enter)
            .unwrap();
        assert!(manager.agent_controls("shared", "owner"));
        assert_eq!(
            manager.agent_writer("shared", "owner").unwrap_err(),
            "desktop_input_active"
        );
        assert!(manager
            .review_input("shared", "owner", vec![13], Arc::new(|| true))
            .is_err());
        let page = manager.agent_page("shared", "owner", 1).unwrap();
        assert_eq!(page["inputOwner"], "desktop");
        assert_eq!(page["data"], "");
        assert!(manager
            .desktop_turn_input("shared", "invalid", vec![13])
            .is_err());
        manager
            .desktop_turn_input("shared", turn, vec![13])
            .unwrap();
        assert!(
            matches!(input.as_mut().unwrap().recv().await, Some(Input::Reviewed(item)) if item.bytes == [13] && manager.reviewed_writer("shared", &item))
        );
        assert!(manager
            .cancel_desktop_input("shared", turn, || false)
            .await
            .is_err());
        manager
            .cancel_desktop_input("shared", turn, || true)
            .await
            .unwrap();
        manager.output("shared", b"second", &cancel).await;
        let page = manager.agent_page("shared", "owner", 1).unwrap();
        assert_eq!(page["inputOwner"], "agent");
        assert_eq!(page["next"], 2);
        assert_eq!(page["data"], data_encoding::BASE64.encode(b"second"));
        assert!(manager.agent_writer("shared", "owner").is_ok());
        manager
            .start_requested_input("shared", "owner", "turn-2", InputFinish::Enter)
            .unwrap();
        assert!(manager
            .desktop_turn_input("shared", turn, vec![13])
            .is_err());
        assert!(manager
            .cancel_desktop_input("shared", turn, || true)
            .await
            .is_err());
        manager.adopt("shared", "desktop", || true).await.unwrap();
        assert!(manager.list()[0].desktop_input_turn.is_none());
        assert!(manager.agent_page("shared", "owner", 0).is_err());
    }

    #[tokio::test]
    async fn agent_owned_powershell_can_initialize_before_the_desktop_takes_input() {
        let manager = Manager::default();
        let mut s = session("shared");
        s.agent_name = Some("fixture".into());
        let (_, cancel, input) = manager.register(s).unwrap();
        let mut input = input.unwrap();
        manager.bind_command_route("shared", "fixture".into());
        manager.enable_powershell_editor("shared");
        manager
            .output("shared", b"\x1b]6973;shared;initPower", &cancel)
            .await;
        manager.output("shared", b"Shell;0;\x07", &cancel).await;
        assert!(matches!(input.try_recv(), Ok(Input::Data(bytes)) if bytes == b"\r"));
        manager
            .output("shared", b"\x1b]6973;shared;readyPowerShell;1;", &cancel)
            .await;
        assert!(
            matches!(input.try_recv(), Ok(Input::Data(bytes)) if bytes == b"#oria delegate 0 \n")
        );
    }

    #[tokio::test]
    async fn local_pty_replay_begins_at_delegation_and_ends_at_takeover() {
        let manager = Manager::default();
        let mut pane = session("local");
        pane.local = true;
        pane.host_id.clear();
        let (_, cancel, _) = manager.register(pane).unwrap();
        manager.bind_command_route("local", "local".into());
        assert!(manager.output("local", b"desktop only", &cancel).await);
        assert!(manager.replay_page("local", "alpha", None, 0).is_err());
        manager
            .share_local_commands("local", "owner", Some("alpha".into()))
            .unwrap();
        manager
            .delegate("local", "local", "owner", "lease", "Agent", "alpha", false)
            .unwrap();
        assert!(manager.output("local", b"shared", &cancel).await);
        let page = manager
            .replay_page("local", "alpha", Some("lease"), 0)
            .unwrap();
        assert_eq!(page["data"], data_encoding::BASE64.encode(b"shared"));
        assert_eq!(page["gap"], true);
        assert!(manager
            .replay_page("local", "beta", Some("lease"), 0)
            .is_err());
        manager.adopt("local", "owner", || true).await.unwrap();
        assert!(manager
            .replay_page("local", "alpha", Some("lease"), 0)
            .is_err());
        assert!(manager.local_reader("local").is_none());
        manager
            .share_local_commands("local", "owner", Some("alpha".into()))
            .unwrap();
        assert!(manager.agent_read_context("local", "alpha").is_some());
        assert!(manager.replay_page("local", "alpha", None, 0).is_err());
        assert!(!cancel.is_cancelled());
    }

    #[tokio::test]
    async fn requested_human_input_is_excluded_from_agent_replay() {
        let manager = Manager::default();
        let mut s = session("shared");
        s.agent_name = Some("fixture".into());
        let (_, cancel, _) = manager.register(s).unwrap();
        manager.output("shared", b"prompt", &cancel).await;
        manager
            .start_requested_input("shared", "owner", "turn", InputFinish::Enter)
            .unwrap();
        manager.output("shared", b"human-only", &cancel).await;
        assert!(manager.clear_requested_input("shared", "turn"));
        manager.output("shared", b"next prompt", &cancel).await;
        let page = manager.agent_page("shared", "owner", 1).unwrap();
        assert_eq!(page["gap"], true);
        assert_eq!(page["data"], data_encoding::BASE64.encode(b"next prompt"));
    }

    #[tokio::test]
    async fn desktop_and_agent_keep_the_same_pane_and_staging_never_writes_to_ssh() {
        let manager = Manager::default();
        let (_, cancel, input) = manager.register(session("shared")).unwrap();
        let mut input = input.unwrap();
        manager.bind_command_route("shared", "fixture".into());
        let desktop_frames = Arc::new(Mutex::new(Vec::new()));
        let frames = desktop_frames.clone();
        let channel = Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(data) = body else {
                unreachable!()
            };
            frames
                .lock()
                .unwrap()
                .push(serde_json::from_str::<serde_json::Value>(&data).unwrap());
            Ok(())
        });
        manager.attach("shared", "owner", channel).unwrap();
        manager.output("shared", b"before sharing", &cancel).await;
        manager.ack("shared", "owner", 1).unwrap();
        manager
            .delegate(
                "shared", "fixture", "owner", "lease-1", "Agent", "alpha", false,
            )
            .unwrap();
        assert_eq!(manager.list()[0].client_id, "owner");

        let draft = manager
            .stage_agent_command("shared", "lease-1", "printf fixture".into())
            .unwrap();
        assert!(matches!(
            input.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        manager
            .desktop_agent_draft("shared", "owner", &draft, Some("printf edited"), false)
            .unwrap();
        assert!(matches!(input.try_recv(), Ok(Input::Data(bytes)) if bytes == b"printf edited\r"));
        manager.output("shared", b"after sharing", &cancel).await;
        manager.ack("shared", "owner", 2).unwrap();
        assert_eq!(
            manager
                .replay_page("shared", "alpha", Some("lease-1"), 1)
                .unwrap()["next"],
            2
        );
        let draft = manager
            .stage_agent_command("shared", "lease-1", "printf unused".into())
            .unwrap();

        manager.adopt("shared", "owner", || true).await.unwrap();
        assert!(manager.agent_read_context("shared", "alpha").is_none());
        assert!(manager.replay_page("shared", "alpha", None, 0).is_err());
        assert!(manager.agent_read_context("shared", "beta").is_some());
        assert!(manager
            .desktop_agent_draft("shared", "owner", &draft, Some("printf stale"), false)
            .is_err());
        assert!(!cancel.is_cancelled());
        manager
            .delegate(
                "shared", "fixture", "owner", "lease-2", "Agent", "alpha", false,
            )
            .unwrap();
        assert!(manager.agent_read_context("shared", "alpha").is_some());
        assert!(manager
            .stage_agent_command("shared", "lease-1", "printf stale".into())
            .is_err());
        manager
            .output("shared", b"after reattaching", &cancel)
            .await;
        let frames = desktop_frames.lock().unwrap();
        assert_eq!(
            frames
                .iter()
                .map(|value| value["sequence"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }

    #[tokio::test]
    async fn takeover_serializes_writes_and_keeps_desktop_frame_numbers() {
        let manager = Arc::new(Manager::default());
        let mut s = session("shared");
        s.agent_name = Some("alpha".into());
        let (_, cancel, mut receiver) = manager.register(s).unwrap();
        for _ in 0..540 {
            assert!(manager.output("shared", b"x", &cancel).await);
        }
        let page = manager.agent_page("shared", "owner", 0).unwrap();
        assert_eq!(page["gap"], true);
        assert!(manager.agent_page("shared", "other", 0).is_err());
        let _ack = manager
            .review_input("shared", "owner", b"reviewed".to_vec(), Arc::new(|| true))
            .unwrap();
        let Some(Input::Reviewed(pending)) = receiver.as_mut().unwrap().recv().await else {
            panic!("expected review")
        };
        let in_flight = pending.gate.lock().await;
        let takeover = manager.adopt("shared", "desktop", || true);
        tokio::pin!(takeover);
        tokio::select! {biased; _=&mut takeover=>panic!("handoff overtook writer"), _=tokio::task::yield_now()=>{}}
        drop(in_flight);
        takeover.await.unwrap();
        assert!(!manager.agent_controls("shared", &pending.client));
        assert!(manager
            .review_input("shared", "owner", b"x".to_vec(), Arc::new(|| true))
            .is_err());
        assert!(manager.agent_page("shared", "owner", 0).is_err());
        assert!(manager.cancel("shared", "owner").is_err());
        assert!(!cancel.is_cancelled());
        assert_eq!(
            manager.entries.lock().unwrap()["shared"]
                .queue
                .front()
                .unwrap()
                .sequence,
            29
        );
        manager
            .input("shared", "desktop", 1, b"user".to_vec())
            .unwrap();
    }
    #[tokio::test]
    async fn lossless_backpressure_bounds_output_and_does_not_block_input_or_cancel() {
        let manager = Arc::new(Manager::default());
        let (_, cancel, mut input) = manager.register(session("bounded")).unwrap();
        let payload: Vec<_> = (0..OUTPUT_LIMIT + 65536).map(|i| (i % 251) as u8).collect();
        let expected = payload.clone();
        let writer = {
            let m = manager.clone();
            let c = cancel.clone();
            tokio::spawn(async move { m.output("bounded", &payload, &c).await })
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            while manager.entries.lock().unwrap()["bounded"].bytes < OUTPUT_LIMIT {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(!writer.is_finished());
        manager
            .input("bounded", "owner", 1, b"\x03".to_vec())
            .unwrap();
        assert!(
            matches!(input.as_mut().unwrap().recv().await,Some(Input::Data(bytes))if bytes==[3])
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        manager
            .attach(
                "bounded",
                "owner",
                Channel::new(move |body| {
                    if let tauri::ipc::InvokeResponseBody::Json(s) = body {
                        let _ = tx.send(serde_json::from_str::<serde_json::Value>(&s).unwrap());
                    }
                    Ok(())
                }),
            )
            .unwrap();
        let mut received = Vec::new();
        while received.len() < expected.len() {
            let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .unwrap()
                .unwrap();
            received.extend(
                event["bytes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|b| b.as_u64().unwrap() as u8),
            );
            manager
                .ack("bounded", "owner", event["sequence"].as_u64().unwrap())
                .unwrap();
        }
        assert_eq!(received, expected);
        assert!(writer.await.unwrap());
        let writer = {
            let m = manager.clone();
            let c = cancel.clone();
            tokio::spawn(async move { m.output("bounded", &vec![0; OUTPUT_LIMIT * 2], &c).await })
        };
        tokio::task::yield_now().await;
        manager.cancel_all();
        assert!(!tokio::time::timeout(Duration::from_secs(2), writer)
            .await
            .unwrap()
            .unwrap());
    }
    #[tokio::test]
    async fn input_ownership_sequences_dedup_and_limits_never_replay_a_session() {
        let manager = Manager::default();
        let original = session("one");
        let (_, _, mut receiver) = manager.register(original.clone()).unwrap();
        assert!(manager.register(original.clone()).unwrap().2.is_none());
        assert_eq!(
            manager
                .input("one", "different", 1, b"CANARY_SECRET".to_vec())
                .unwrap_err(),
            "staleSession"
        );
        assert_eq!(
            manager
                .input("one", "owner", 2, b"invalid".to_vec())
                .unwrap_err(),
            "inputSequence"
        );
        manager
            .input("one", "owner", 1, b"CANARY_SECRET".to_vec())
            .unwrap();
        manager
            .input("one", "owner", 1, b"duplicate".to_vec())
            .unwrap();
        assert!(
            matches!(receiver.as_mut().unwrap().recv().await,Some(Input::Data(bytes)) if bytes==b"CANARY_SECRET")
        );
        assert!(receiver.as_mut().unwrap().try_recv().is_err());
        assert!(!serde_json::to_string(&manager.list())
            .unwrap()
            .contains("CANARY_SECRET"));
        for i in 2..=8 {
            manager.register(session(&i.to_string())).unwrap();
        }
        assert_eq!(
            manager.register(session("nine")).err().unwrap(),
            "terminalLimit"
        );
        manager.finish("one", "exited", None);
        manager.forget("one", "owner").unwrap();
        assert_eq!(
            manager
                .existing(&original.request_id, "owner", "host", &None, &None)
                .unwrap_err(),
            "requestExpired"
        );
        assert!(manager.input("2", "owner", 1, vec![0; 4097]).is_err());
    }
}
