//! Desktop themes live in the main window's existing theme runtime.
use super::*;

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Action {
    List,
    Show {
        id: String,
    },
    Use {
        id: String,
    },
    Create {
        name: String,
        source: String,
    },
    Edit {
        id: String,
        name: Option<String>,
        source: String,
    },
    Delete {
        id: String,
    },
}
impl Action {
    fn capability(&self) -> Capability {
        match self {
            Self::Use { .. } => Capability::ThemeSwitch,
            Self::Create { .. } => Capability::ThemeCreate,
            Self::List | Self::Show { .. } => Capability::ThemeRead,
            Self::Edit { .. } => Capability::ThemeEdit,
            Self::Delete { .. } => Capability::ThemeDelete,
        }
    }
    fn mode(&self, agent: &Agent) -> Mode {
        if agent.preset.is_none() && matches!(self, Self::List | Self::Show { .. }) {
            return if agent.general_mode(Capability::ThemeCreate) != Mode::Deny
                || agent.general_mode(Capability::ThemeSwitch) != Mode::Deny
            {
                Mode::Allow
            } else {
                Mode::Deny
            };
        }
        agent.general_mode(self.capability())
    }
    pub(super) fn allowed(&self, agent: &Agent) -> bool {
        self.mode(agent) != Mode::Deny
    }
    fn validate(&self) -> Result<(), String> {
        let valid_id = |id: &str| draft::label(id) && id.len() <= 128;
        let valid_name = |name: &str| draft::label(name) && name.chars().count() <= 120;
        let valid_source = |source: &str| {
            source.len() <= 128 * 1024
                && serde_json::from_str::<Value>(source).is_ok_and(|value| value.is_object())
        };
        let valid = match self {
            Self::List => true,
            Self::Use { id } | Self::Show { id } | Self::Delete { id } => valid_id(id),
            Self::Create { name, source } => valid_name(name) && valid_source(source),
            Self::Edit { id, name, source } => {
                valid_id(id) && name.as_deref().is_none_or(valid_name) && valid_source(source)
            }
        };
        if valid {
            Ok(())
        } else {
            Err("invalid_theme".into())
        }
    }
    pub(super) fn summary(&self) -> Value {
        let name = match self {
            Self::Use { id } | Self::Show { id } | Self::Edit { id, .. } | Self::Delete { id } => {
                id.as_str()
            }
            Self::Create { name, .. } => name,
            Self::List => "",
        };
        json!({"target":null,"sharedHosts":[],"changes":{},"runtime":{"cap":self.capability(),"resource":{"name":name},"route":[]}})
    }
}
pub(super) struct Job {
    pub action: Action,
    pub claimed: bool,
    automatic: bool,
}
impl Job {
    pub(super) fn allowed(&self, agent: &Agent) -> bool {
        self.action.allowed(agent) && (!self.automatic || self.action.mode(agent) == Mode::Allow)
    }
}
pub(super) fn request(
    requests: &mut Requests,
    owner: &str,
    agent: &Agent,
    action: Action,
) -> Result<Value, String> {
    if !action.allowed(agent) {
        return Err("denied".into());
    }
    action.validate()?;
    let waiting = action.mode(agent) == Mode::Ask;
    let id = requests.insert(
        owner,
        Work::Theme(Job {
            action,
            claimed: false,
            automatic: !waiting,
        }),
        waiting,
    )?;
    Ok(
        json!({"status":if waiting{"waiting_for_approval"}else{"starting"},"operationId":id,"notify":true}),
    )
}
pub(super) fn approve(
    state: &AppState,
    cfg: &mut Config,
    owner: &str,
    job: &mut Job,
    decision: Decision,
) -> Result<(), String> {
    cfg.agent_access
        .agents
        .get(owner)
        .filter(|a| job.action.allowed(a))
        .ok_or("denied")?;
    if matches!(decision, Decision::Always) {
        if matches!(job.action, Action::Delete { .. }) {
            return Err("invalid_decision".into());
        }
        let cap = job.action.capability();
        let mut next = cfg.clone();
        set_general(
            next.agent_access.agents.get_mut(owner).ok_or("denied")?,
            cap,
            Mode::Allow,
        );
        next.agent_access.revision += 1;
        state.persist(&next)?;
        *cfg = next;
        job.automatic = true;
    }
    Ok(())
}
#[tauri::command]
pub(crate) fn agent_theme_claim(
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    id: String,
) -> Result<Action, String> {
    super::super::command_api::local(&window)?;
    let mut requests = state.agent_requests.lock().unwrap();
    requests.prune();
    let e = requests.entries.get_mut(&id).ok_or("request_closed")?;
    let Work::Theme(job) = &mut e.work else {
        return Err("request_closed".into());
    };
    if e.waiting || job.claimed {
        return Err("request_closed".into());
    }
    let cfg = state.config.lock().unwrap();
    let policy = &cfg.agent_access;
    if !policy.enabled || !policy.agents.get(&e.owner).is_some_and(|a| job.allowed(a)) {
        return Err("denied".into());
    }
    job.claimed = true;
    Ok(job.action.clone())
}
