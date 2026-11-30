//! The main canvas owns both automatically arranged and manually placed cards.
use super::*;

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Action {
    Get {
        host: String,
    },
    Move {
        host: String,
        x: f64,
        y: f64,
    },
    GetLocal,
    MoveLocal {
        x: f64,
        y: f64,
    },
    GetPort {
        host: String,
        rule: String,
        end: Endpoint,
    },
    SetPort {
        host: String,
        rule: String,
        end: Endpoint,
        placement: Option<Placement>,
    },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Endpoint {
    Local,
    Host,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Side {
    Top,
    Right,
    Bottom,
    Left,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Placement {
    side: Side,
    offset: f64,
}

fn card_ids(cfg: &Config, hosts: &[Host]) -> BTreeSet<String> {
    super::super::canvas_host_ids(
        cfg,
        &hosts.iter().rev().map(|h| (h.id.as_str(), h)).collect(),
    )
}

pub(super) fn list(agent: &Agent, cfg: &Config, hosts: &[Host]) -> Result<Value, String> {
    let enabled = |cap| read_mode(agent, cap) != Mode::Deny;
    if !enabled(Capability::Canvas) && !enabled(Capability::LocalCanvas) {
        return Err("denied".into());
    }
    let ids = card_ids(cfg, hosts);
    let mut cards = Vec::new();
    if enabled(Capability::Canvas) {
        for host in hosts.iter().filter(|h| !h.hidden && ids.contains(&h.id)) {
            let forwards: Vec<_> = cfg
                .rules
                .iter()
                .filter(|rule| rule.host_id == host.id)
                .map(|rule| json!({"id":rule.id,"name":rule.name}))
                .collect();
            cards.push(json!({"id":host.id,"name":host.name,"forwards":forwards}));
        }
    }
    Ok(json!({"status":"ok","cards":cards,"local":enabled(Capability::LocalCanvas)}))
}

fn read_mode(agent: &Agent, cap: Capability) -> Mode {
    let inventory = permissions::Inventory::CanvasInventory;
    if agent.preset.is_some() || agent.inventory_modes.contains_key(&inventory) {
        return inventory.mode(agent);
    }
    if agent.general_mode(cap) == Mode::Deny {
        Mode::Deny
    } else {
        Mode::Allow
    }
}

impl Action {
    fn host(&self) -> Option<&str> {
        match self {
            Self::GetLocal | Self::MoveLocal { .. } => None,
            Self::Get { host }
            | Self::Move { host, .. }
            | Self::GetPort { host, .. }
            | Self::SetPort { host, .. } => Some(host),
        }
    }
    pub(super) fn reads_layout(&self) -> bool {
        matches!(
            self,
            Self::Get { .. } | Self::GetLocal | Self::GetPort { .. }
        )
    }

    fn capability(&self) -> Capability {
        if self.host().is_some() {
            Capability::Canvas
        } else {
            Capability::LocalCanvas
        }
    }

    pub(super) fn resolve<'a>(
        &self,
        cfg: &Config,
        hosts: &'a [Host],
        owner: &str,
    ) -> Result<(Option<&'a Host>, Mode), String> {
        let agent = cfg
            .agent_access
            .agents
            .get(owner)
            .filter(|_| cfg.agent_access.enabled)
            .ok_or("denied")?;
        let cap = self.capability();
        let mode = if self.reads_layout() {
            read_mode(agent, cap)
        } else {
            agent.general_mode(cap)
        };
        if mode == Mode::Deny {
            return Err("denied".into());
        }
        let Some(id) = self.host() else {
            return Ok((None, mode));
        };
        let ids = card_ids(cfg, hosts);
        let host = hosts
            .iter()
            .find(|h| h.id == id && !h.hidden && ids.contains(id))
            .ok_or("denied")?;
        if let Self::GetPort { rule, .. } | Self::SetPort { rule, .. } = self {
            if !cfg.rules.iter().any(|r| &r.id == rule && r.host_id == id) {
                return Err("denied".into());
            }
        }
        Ok((Some(host), mode))
    }
}

pub(super) struct Job {
    pub(super) action: Action,
    pub summary: Value,
    pub claimed: bool,
    automatic: bool,
}
impl Job {
    pub fn allowed(&self, c: &Config, hosts: &[Host], owner: &str) -> bool {
        self.action
            .resolve(c, hosts, owner)
            .is_ok_and(|(_, mode)| !self.automatic || mode == Mode::Allow)
    }
    pub fn allow_from_policy(&mut self, cfg: &Config, hosts: &[Host], owner: &str) -> bool {
        if self
            .action
            .resolve(cfg, hosts, owner)
            .is_ok_and(|(_, mode)| mode == Mode::Allow)
        {
            self.automatic = true;
            return true;
        }
        false
    }
    pub fn approve(
        &mut self,
        state: &AppState,
        c: &mut Config,
        owner: &str,
        decision: Decision,
    ) -> Result<(), String> {
        if !self.allowed(c, &state.configured_hosts(c), owner) {
            return Err("denied".into());
        }
        if matches!(decision, Decision::Always) {
            let mut next = c.clone();
            let agent = next.agent_access.agents.get_mut(owner).ok_or("denied")?;
            if self.action.reads_layout() {
                agent
                    .inventory_modes
                    .insert(permissions::Inventory::CanvasInventory, Mode::Allow);
            } else {
                for cap in [Capability::Canvas, Capability::LocalCanvas] {
                    if agent.general_mode(cap) != Mode::Deny {
                        set_general(agent, cap, Mode::Allow);
                    }
                }
            }
            next.agent_access.revision += 1;
            state.persist(&next)?;
            *c = next;
            self.automatic = true;
        }
        Ok(())
    }
}
pub(super) fn request(
    requests: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    action: Action,
) -> Result<Value, String> {
    let (host, mode) = action.resolve(cfg, hosts, owner)?;
    let mut resource = json!({"name":host.map(|h| &h.name)});
    if let Action::Move { x, y, .. } | Action::MoveLocal { x, y } = &action {
        if !x.is_finite() || !y.is_finite() || x.abs() > 1_000_000.0 || y.abs() > 1_000_000.0 {
            return Err("invalid_position".into());
        }
        resource["position"] = json!({"x":x,"y":y});
    }
    if let Action::SetPort {
        rule,
        end,
        placement,
        ..
    } = &action
    {
        if placement
            .as_ref()
            .is_some_and(|p| !p.offset.is_finite() || !(0.0..=1.0).contains(&p.offset))
        {
            return Err("invalid_position".into());
        }
        resource["portEdit"] = json!({"rule":cfg.rules.iter().find(|r| r.id==*rule).map(|r| &r.name),"end":end,"placement":placement});
    }
    let automatic = mode == Mode::Allow;
    let waiting = !automatic;
    let mut summary = json!({"target":null,"sharedHosts":[],"changes":{},"runtime":{"cap":action.capability(),"resource":resource,"route":[]}});
    if action.reads_layout() {
        summary["inventory"] = json!(permissions::Inventory::CanvasInventory);
    }
    let notify = waiting
        && (action.reads_layout()
            || !requests.entries.values().any(|e| {
                e.waiting
                    && e.owner == owner
                    && matches!(&e.work, Work::Canvas(job) if !job.action.reads_layout())
            }));
    let id = requests.insert(
        owner,
        Work::Canvas(Job {
            action,
            summary,
            claimed: false,
            automatic,
        }),
        waiting,
    )?;
    let mut result =
        json!({"status":if waiting{"waiting_for_approval"}else{"starting"},"operationId":id});
    if notify {
        result["notify"] = json!(true);
    }
    Ok(result)
}

#[tauri::command]
pub(crate) fn agent_canvas_claim(
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    id: String,
) -> Result<Action, String> {
    super::super::command_api::local(&window)?;
    let mut req = state.agent_requests.lock().unwrap();
    req.prune();
    let entry = req.entries.get_mut(&id).ok_or("request_closed")?;
    let Work::Canvas(job) = &mut entry.work else {
        return Err("request_closed".into());
    };
    if entry.waiting || job.claimed {
        return Err("request_closed".into());
    }
    let cfg = state.config.lock().unwrap();
    if !job.allowed(&cfg, &state.configured_hosts(&cfg), &entry.owner) {
        entry.deny(&id);
        drop(cfg);
        drop(req);
        changed(&app);
        return Err("denied".into());
    }
    job.claimed = true;
    Ok(job.action.clone())
}
