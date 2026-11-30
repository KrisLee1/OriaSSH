//! Agent ownership is distinct from the desktop client that adopts the live channel.
use super::*;
use tokio::sync::oneshot;

pub struct Reviewed {
    pub(super) gate: Arc<tokio::sync::Mutex<()>>,
    pub(super) client: String,
    desktop: bool,
    pub(super) valid: Arc<dyn Fn() -> bool + Send + Sync>,
    pub(super) bytes: Vec<u8>,
    pub(super) ack: oneshot::Sender<Option<bool>>,
}
/// A cursor into the existing PTY replay. Never retain a separate copy of typed input.
pub(super) struct PasswordWatch {
    submission: String,
    after: u64,
    checked: u64,
    prompting: bool,
}

fn password_prompt(line: &str) -> bool {
    // Accept only SGR (colour/style). Cursor movement and other terminal controls
    // make a textual suffix ambiguous, so defer those prompts to request-input.
    let mut fragments = line.split('\x1b');
    let mut visible = fragments.next().unwrap_or_default().to_owned();
    for fragment in fragments {
        let Some((params, rest)) = fragment.strip_prefix('[').and_then(|s| s.split_once('m'))
        else {
            return false;
        };
        if !params.bytes().all(|b| b.is_ascii_digit() || b == b';') {
            return false;
        }
        visible.push_str(rest);
    }
    let line = visible.trim_end_matches([' ', '\t']).to_lowercase();
    let Some(body) = line.strip_suffix([':', '：']) else {
        return false;
    };
    let body = body.trim_end();
    let body = body.strip_prefix("[sudo] ").unwrap_or(body);
    matches!(
        body,
        "password" | "密码" | "密碼" | "mot de passe" | "passwort" | "contraseña"
    ) || body
        .strip_prefix("password for ")
        .is_some_and(|user| !user.is_empty() && !user.contains(char::is_whitespace))
        || body
            .strip_suffix("'s password")
            .is_some_and(|login| login.contains('@') && !login.contains(char::is_whitespace))
        || [" 的密码", " 的密碼"].iter().any(|suffix| {
            body.strip_suffix(suffix)
                .is_some_and(|user| !user.is_empty() && !user.contains(char::is_whitespace))
        })
        || body.starts_with("enter passphrase for key '") && body.ends_with('\'')
}

impl Manager {
    pub(crate) fn watch_agent_line(&self, session: &str, submission: Option<&str>) {
        if let Some(e) = self.entries.lock().unwrap().get_mut(session) {
            e.password_watch = submission.map(|id| PasswordWatch {
                submission: id.to_owned(),
                after: e.sequence,
                checked: e.sequence,
                prompting: false,
            });
        }
    }

    pub(crate) fn watching_submission(&self, session: &str, submission: &str) -> bool {
        self.entries
            .lock()
            .unwrap()
            .get(session)
            .and_then(|e| e.password_watch.as_ref())
            .is_some_and(|w| w.submission == submission)
    }

    pub(crate) fn pending_password(&self, session: &str) -> Option<String> {
        let mut entries = self.entries.lock().unwrap();
        let e = entries.get_mut(session)?;
        let watch = e.password_watch.as_mut()?;
        if e.session.desktop_input_turn.is_some() {
            return None;
        }
        if watch.checked != e.sequence {
            // Only inspect the final, unterminated line produced since this submission/turn.
            let mut tail: Vec<u8> = e
                .replay
                .iter()
                .rev()
                .take_while(|f| f.sequence > watch.after)
                .flat_map(|f| f.bytes.iter().rev().copied())
                .take_while(|b| !matches!(b, b'\n' | b'\r'))
                .take(1025)
                .collect();
            tail.reverse();
            let text = std::str::from_utf8(&tail).unwrap_or("");
            // Integrated bash/zsh emit their nativePrompt marker on returning to the shell.
            if text.contains(&format!("\x1b]6973;{session};nativePrompt;"))
                || text.contains(&format!("\x1b]6973;{session};nativePowerShell;"))
            {
                e.password_watch = None;
                return None;
            }
            watch.checked = e.sequence;
            watch.prompting = tail.len() <= 1024 && password_prompt(text);
        }
        watch.prompting.then(|| watch.submission.clone())
    }

    fn agent_entry<'a>(
        entries: &'a mut BTreeMap<String, Entry>,
        id: &str,
        client: &str,
    ) -> Result<&'a mut Entry, String> {
        entries
            .get_mut(id)
            .filter(|entry| entry.agent_client.as_deref() == Some(client))
            .ok_or_else(|| "session_unavailable".into())
    }

    pub(crate) fn agent_client(&self, id: &str) -> Option<String> {
        self.entries.lock().unwrap().get(id)?.agent_client.clone()
    }

    pub(super) fn use_native_prompt(e: &mut Entry) -> bool {
        if !e.editor_waiting {
            return true;
        }
        if e.input
            .try_send(Input::Data(b"#oria delegate 0 \n".to_vec()))
            .is_err()
        {
            return false;
        }
        e.editor_waiting = false;
        true
    }

    pub(crate) fn stage_agent_command(
        &self,
        id: &str,
        client: &str,
        command: String,
    ) -> Result<String, String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::agent_entry(&mut entries, id, client)?;
        if !e.session.active() || e.cancel.is_cancelled() || e.session.desktop_input_turn.is_some()
        {
            return Err("session_unavailable".into());
        }
        let draft = uuid::Uuid::new_v4().to_string();
        e.session.agent_draft = Some(AgentDraft {
            id: draft.clone(),
            command,
        });
        e.session.revision += 1;
        Ok(draft)
    }

    pub(crate) fn consume_agent_draft(&self, id: &str, draft: &str) -> bool {
        let mut entries = self.entries.lock().unwrap();
        let Some(entry) = entries.get_mut(id) else {
            return false;
        };
        if entry
            .session
            .agent_draft
            .as_ref()
            .is_none_or(|item| item.id != draft)
        {
            return false;
        }
        entry.session.agent_draft = None;
        entry.session.revision += 1;
        true
    }

    pub(crate) fn desktop_agent_draft(
        &self,
        id: &str,
        client: &str,
        draft: &str,
        command: Option<&str>,
        bracketed_paste: bool,
    ) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::owner(&mut entries, id, client)?;
        e.session
            .agent_draft
            .as_ref()
            .filter(|item| item.id == draft)
            .ok_or("staleSession")?;
        if let Some(command) = command {
            if e.session.desktop_input_turn.is_some()
                || e.session.phase != "running"
                || e.cancel.is_cancelled()
            {
                return Err("staleSession".into());
            }
            if command.trim().is_empty()
                || command.len() > 180 * 1024
                || command
                    .chars()
                    .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
            {
                return Err("inputLimit".into());
            }
            // Match xterm paste's line endings and bracketed mode for edited command text.
            let text = command.replace("\r\n", "\r").replace('\n', "\r");
            let mut bytes = Vec::with_capacity(text.len() + 13);
            if bracketed_paste {
                bytes.extend_from_slice(b"\x1b[200~");
            }
            bytes.extend_from_slice(text.as_bytes());
            if bracketed_paste {
                bytes.extend_from_slice(b"\x1b[201~");
            }
            bytes.push(b'\r');
            if !Self::use_native_prompt(e) {
                return Err("inputBusy".into());
            }
            e.input
                .try_send(Input::Data(bytes))
                .map_err(|_| "inputBusy")?;
        }
        e.session.agent_draft = None;
        e.session.revision += 1;
        Ok(())
    }

    pub(crate) fn agent_controls(&self, id: &str, client: &str) -> bool {
        self.entries.lock().unwrap().get(id).is_some_and(|e| {
            e.session.agent_name.is_some()
                && e.agent_client.as_deref() == Some(client)
                && e.session.active()
                && !e.cancel.is_cancelled()
        })
    }

    pub(crate) fn cancel_agent(&self, id: &str, client: &str) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let entry = Self::agent_entry(&mut entries, id, client)?;
        if entry.session.desktop_input_turn.is_some() {
            return Err("desktop_input_active".into());
        }
        entry.cancel.cancel();
        Ok(())
    }

    pub(crate) fn input_gate(&self, id: &str) -> Result<Arc<tokio::sync::Mutex<()>>, String> {
        self.entries
            .lock()
            .unwrap()
            .get(id)
            .map(|e| e.authority.clone())
            .ok_or_else(|| "unknown_session".into())
    }

    pub(crate) fn start_requested_input(
        &self,
        id: &str,
        client: &str,
        turn: &str,
        finish: InputFinish,
    ) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        // The main window has one keyboard. Another request must not redirect active input.
        if entries
            .values()
            .any(|e| e.session.desktop_input_turn.is_some())
        {
            return Err("desktop_input_active".into());
        }
        let e = Self::agent_entry(&mut entries, id, client)?;
        if e.session.agent_name.is_none() || e.cancel.is_cancelled() || e.session.phase != "running"
        {
            return Err("session_unavailable".into());
        }
        if let Some(watch) = &mut e.password_watch {
            watch.after = e.sequence;
            watch.checked = e.sequence;
            watch.prompting = false;
        }
        e.session.desktop_input_turn = Some(turn.into());
        e.session.input_finish = Some(finish);
        e.session.revision += 1;
        Ok(())
    }

    pub(crate) fn clear_requested_input(&self, id: &str, turn: &str) -> bool {
        let mut entries = self.entries.lock().unwrap();
        let Some(e) = entries.get_mut(id) else {
            return false;
        };
        if e.session.input_finish.is_none() || e.session.desktop_input_turn.as_deref() != Some(turn)
        {
            return false;
        }
        e.session.desktop_input_turn = None;
        e.session.input_finish = None;
        e.session.revision += 1;
        true
    }

    pub(crate) fn submit_requested_input(
        &self,
        id: &str,
        turn: &str,
        bytes: Vec<u8>,
    ) -> Result<oneshot::Receiver<Option<bool>>, String> {
        let mut entries = self.entries.lock().unwrap();
        let e = entries.get_mut(id).ok_or("sessionMissing")?;
        if e.session.desktop_input_turn.as_deref() != Some(turn)
            || e.session.input_finish.is_none()
            || e.session.phase != "running"
            || e.cancel.is_cancelled()
        {
            return Err("staleSession".into());
        }
        let enter = bytes.as_slice() == b"\r" || bytes.as_slice() == b"\n";
        let single_key = std::str::from_utf8(&bytes)
            .ok()
            .is_some_and(|text| text.chars().count() == 1 && !text.chars().any(char::is_control));
        if !(enter || (e.session.input_finish == Some(InputFinish::Key) && single_key)) {
            return Err("invalid_key".into());
        }
        let (ack, result) = oneshot::channel();
        e.input
            .try_send(Input::Reviewed(Reviewed {
                gate: e.authority.clone(),
                client: turn.into(),
                desktop: true,
                valid: Arc::new(|| true),
                bytes,
                ack,
            }))
            .map_err(|_| "inputBusy")?;
        Ok(result)
    }

    pub(super) fn reviewed_writer(&self, id: &str, item: &Reviewed) -> bool {
        if !item.desktop {
            return self.agent_writer(id, &item.client).is_ok();
        }
        self.entries.lock().unwrap().get(id).is_some_and(|e| {
            e.session.desktop_input_turn.as_deref() == Some(&item.client)
                && e.session.phase == "running"
                && !e.cancel.is_cancelled()
        })
    }

    pub(crate) fn agent_writer(&self, id: &str, client: &str) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::agent_entry(&mut entries, id, client)?;
        if e.session.desktop_input_turn.is_some() {
            return Err("desktop_input_active".into());
        }
        if e.session.agent_name.is_none() || e.cancel.is_cancelled() || e.session.phase != "running"
        {
            return Err("session_unavailable".into());
        }
        Ok(())
    }

    pub(crate) async fn cancel_desktop_input(
        &self,
        id: &str,
        turn: &str,
        authorize: impl FnOnce() -> bool,
    ) -> Result<(), String> {
        let gate = self.input_gate(id)?;
        let _authority = gate.lock().await;
        if !authorize() {
            return Err("denied".into());
        }
        let mut entries = self.entries.lock().unwrap();
        let e = entries.get_mut(id).ok_or("sessionMissing")?;
        if e.agent_client.is_none()
            || e.cancel.is_cancelled()
            || e.session.phase != "running"
            || e.session.input_finish.is_none()
            || e.session.desktop_input_turn.as_deref() != Some(turn)
        {
            return Err("staleSession".into());
        }
        e.password_watch = None;
        e.session.input_finish = None;
        e.session.desktop_input_turn = None;
        e.session.revision += 1;
        Ok(())
    }

    pub(crate) fn desktop_turn_input(
        &self,
        id: &str,
        turn: &str,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        if bytes.is_empty() || bytes.len() > 4096 {
            return Err("inputLimit".into());
        }
        let mut entries = self.entries.lock().unwrap();
        let e = entries.get_mut(id).ok_or("sessionMissing")?;
        if e.session.desktop_input_turn.as_deref() != Some(turn)
            || e.cancel.is_cancelled()
            || e.session.phase != "running"
        {
            return Err("staleSession".into());
        }
        let (ack, _) = oneshot::channel();
        e.input
            .try_send(Input::Reviewed(Reviewed {
                gate: e.authority.clone(),
                client: turn.into(),
                desktop: true,
                valid: Arc::new(|| true),
                bytes,
                ack,
            }))
            .map_err(|_| "inputBusy".into())
    }

    pub(crate) fn review_input(
        &self,
        id: &str,
        client: &str,
        bytes: Vec<u8>,
        valid: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<oneshot::Receiver<Option<bool>>, String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::agent_entry(&mut entries, id, client)?;
        if e.session.agent_name.is_none() || e.cancel.is_cancelled() || e.session.phase != "running"
        {
            return Err("not_running".into());
        }
        if e.session.desktop_input_turn.is_some() {
            return Err("desktop_input_active".into());
        }
        if !Self::use_native_prompt(e) {
            return Err("inputBusy".into());
        }
        let (ack, result) = oneshot::channel();
        e.input
            .try_send(Input::Reviewed(Reviewed {
                gate: e.authority.clone(),
                client: client.into(),
                desktop: false,
                valid,
                bytes,
                ack,
            }))
            .map_err(|_| "input_busy")?;
        Ok(result)
    }

    pub(crate) fn terminal_input_status(
        &self,
        id: &str,
        client: &str,
    ) -> Result<serde_json::Value, String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::agent_entry(&mut entries, id, client)?;
        Ok(Self::input_status(e))
    }

    fn input_status(e: &Entry) -> serde_json::Value {
        serde_json::json!({"sessionId":e.session.id,"phase":e.session.phase,
            "inputOwner":if e.agent_client.is_none() || e.session.desktop_input_turn.is_some() {"desktop"} else {"agent"},
            "inputOperationId":e.session.desktop_input_turn.as_ref().filter(|_| e.session.input_finish.is_some()),
            "exitCode":e.session.exit_code})
    }

    pub(crate) fn replay_page(
        &self,
        id: &str,
        owner: &str,
        client: Option<&str>,
        after: u64,
    ) -> Result<serde_json::Value, String> {
        let entries = self.entries.lock().unwrap();
        let e = entries
            .get(id)
            .filter(|e| {
                (!e.session.local || client.is_some() && e.command_owner.as_deref() == Some(owner))
                    && !e.cancel.is_cancelled()
                    && e.agent_client.as_deref() == client
                    && !e.stopped_agents.contains(owner)
            })
            .ok_or("session_unavailable")?;
        if after > e.sequence {
            return Err("invalid_cursor".into());
        }
        let mut bytes = Vec::new();
        let mut next = after;
        let mut gap = false;
        for frame in e.replay.iter().filter(|f| f.sequence > after) {
            if bytes.len() + frame.bytes.len() > 32768 {
                break;
            }
            gap |= frame.sequence > next.saturating_add(1);
            bytes.extend_from_slice(&frame.bytes);
            next = frame.sequence;
        }
        if bytes.is_empty() && next < e.sequence {
            gap = true;
            next = e.sequence;
        }
        let mut page = Self::input_status(e);
        page["status"] = serde_json::json!("ok");
        page["encoding"] = serde_json::json!("base64");
        page["data"] = serde_json::json!(data_encoding::BASE64.encode(&bytes));
        page["next"] = serde_json::json!(next);
        page["gap"] = serde_json::json!(gap);
        page["eof"] = serde_json::json!(!e.session.active() && next == e.sequence);
        Ok(page)
    }

    #[cfg(test)]
    pub(crate) fn agent_page(
        &self,
        id: &str,
        client: &str,
        after: u64,
    ) -> Result<serde_json::Value, String> {
        self.replay_page(id, "", Some(client), after)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Terminal delegation identifies the current client, route, and incoming Agent separately."
    )]
    pub(crate) fn delegate(
        &self,
        id: &str,
        route: &str,
        previous: &str,
        client: &str,
        name: &str,
        owner: &str,
        at_prompt: bool,
    ) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let e = Self::owner(&mut entries, id, previous)?;
        if e.command_route.as_deref() != Some(route)
            || e.session.agent_name.is_some()
            || e.session.phase != "running"
            || e.cancel.is_cancelled()
        {
            return Err("staleSession".into());
        }
        if at_prompt {
            e.editor_waiting = true;
        }
        if !Self::use_native_prompt(e) {
            return Err("inputBusy".into());
        }
        e.agent_client = Some(client.into());
        e.session.agent_name = Some(name.into());
        e.stopped_agents.remove(owner);
        e.command_owner = Some(owner.to_owned());
        e.session.revision += 1;
        e.credit.notify_one();
        Ok(())
    }
    pub(crate) async fn adopt(
        &self,
        id: &str,
        client: &str,
        valid: impl Fn() -> bool,
    ) -> Result<(), String> {
        let gate = self
            .entries
            .lock()
            .unwrap()
            .get(id)
            .ok_or("sessionMissing")?
            .authority
            .clone();
        let _authority = gate.lock().await;
        if !valid() {
            return Err("denied".into());
        }
        let mut entries = self.entries.lock().unwrap();
        let e = entries.get_mut(id).ok_or("sessionMissing")?;
        if e.session.agent_name.is_none() {
            return Err("staleSession".into());
        }
        if e.session.client_id != client && e.agent_client.as_deref() != Some(&e.session.client_id)
        {
            return Err("staleSession".into());
        }
        if let Some(owner) = e.command_owner.take() {
            if e.session.history_reader.as_ref() == Some(&owner) {
                e.session.history_reader = None;
            }
            e.stopped_agents.insert(owner);
        }
        e.agent_client = None;
        e.replay.clear();
        e.replay_bytes = 0;
        e.password_watch = None;
        e.session.agent_name = None;
        e.session.agent_draft = None;
        e.session.input_finish = None;
        e.session.desktop_input_turn = None;
        if e.session.client_id != client {
            e.session.client_id = client.into();
            e.input_sequence = 0;
        }
        e.session.revision += 1;
        Ok(())
    }
}
