// Synchronous configuration commands can finish before a WebView snapshot round-trip.
use super::*;

#[derive(Default, Serialize)]
pub(in crate::app) struct ConfigActivity {
    revision: u64,
    items: BTreeMap<String, Value>,
}

pub(crate) struct Publishing {
    app: tauri::AppHandle,
    id: String,
    pub(crate) outcome: Option<crate::agent_transport::InvocationResult>,
}

impl ConfigActivity {
    fn publish(&mut self, app: &tauri::AppHandle, ended: Option<Value>) {
        self.revision += 1;
        let _ = app.emit_to(
            "main",
            "agent://config-activity",
            json!({"revision":self.revision,"items":self.items,"ended":ended}),
        );
    }
}

impl Drop for Publishing {
    fn drop(&mut self) {
        let state = self.app.state::<Arc<AppState>>();
        let mut activity = state.agent_config_activity.lock().unwrap();
        let ended = activity.items.remove(&self.id).and_then(|mut row| {
            row["outcome"] = json!(self.outcome?);
            Some(row)
        });
        activity.publish(&self.app, ended);
    }
}

pub(super) enum Input<'a> {
    Apply(&'a str),
    Approve(&'a str),
    AddHost(Option<&'a str>),
    Login(&'a str),
}

fn plan_labels(plan: &Plan) -> Vec<Value> {
    let changes = &plan.summary["changes"];
    let mut items = Vec::new();
    for (field, new_key, edit_key) in [
        ("host", "create", "host"),
        ("service", "addService", "service"),
        ("forward", "addForward", "forward"),
    ] {
        let entity = &changes[field];
        if entity.is_object() {
            let id = if field == "host" {
                &changes["hostId"]
            } else {
                &entity["id"]
            };
            items.push(json!({"action":if id.is_null() {new_key} else {edit_key},
                "name":entity["name"].as_str().or_else(|| id.as_str())}));
        }
    }
    if changes["delete"].is_object() {
        items.push(json!({"action":"delete","name":changes["delete"]["id"]}));
    }
    if changes["loginId"].is_string() {
        items.push(json!({"action":"switchSshLogin","name":plan.summary["target"]["name"]}));
    }
    items
}

pub(super) fn begin<'a>(
    state: &'a AppState,
    app: &'a tauri::AppHandle,
    caller: Option<&str>,
    input: Input<'_>,
) -> Option<Publishing> {
    let requests = state.agent_requests.lock().unwrap();
    let (owner, labels) = match input {
        Input::Apply(id) | Input::Approve(id) => {
            let entry = requests.entries.get(id)?;
            if caller.is_some_and(|owner| owner != entry.owner)
                || entry.waiting != matches!(input, Input::Approve(_))
            {
                return None;
            }
            let labels = match &entry.work {
                Work::Plan(plan) => plan_labels(plan),
                Work::HostList(list) => {
                    vec![json!({"action":"addDiscoveredHosts","name":list.add_alias()?})]
                }
                _ => return None,
            };
            (entry.owner.as_str(), labels)
        }
        Input::AddHost(alias) => (
            caller?,
            vec![json!({"action":"addDiscoveredHosts","name":alias})],
        ),
        Input::Login(host) => (
            caller?,
            vec![json!({"action":"switchSshLogin","name":host})],
        ),
    };
    let config = state.config.lock().unwrap();
    let name = &config.agent_access.agents.get(owner)?.name;
    if !config.agent_access.enabled || labels.is_empty() {
        return None;
    }
    Some(publish(
        state,
        app,
        json!({"owner":owner,"name":name,"configuration":labels}),
    ))
}

pub(crate) fn invocation(
    app: &tauri::AppHandle,
    owner: &str,
    verb: &str,
    resource: Option<&str>,
) -> Option<Publishing> {
    if !crate::agent_cli_commands::allowed(verb) {
        return None;
    }
    let state = app.state::<Arc<AppState>>();
    let config = state.config.lock().unwrap();
    if !config.agent_access.enabled {
        return None;
    }
    let name = config
        .agent_access
        .agents
        .get(owner)
        .map_or("OriaSSH CLI", |a| a.name.as_str());
    let target = resource.and_then(|hash| {
        let (kind, _) = crate::agent_cli_commands::resource_slot(verb)?;
        let matches = |id: &str| crate::agent_cli_commands::resource_hash(id) == hash;
        let id = match kind {
            "service" => config.services.iter().find(|s| matches(&s.id))?.id.clone(),
            "forward" => config.rules.iter().find(|r| matches(&r.id))?.id.clone(),
            "host" => {
                state
                    .configured_hosts(&config)
                    .into_iter()
                    .find(|h| managed(&config, h) && matches(&h.id))?
                    .id
            }
            _ => return None,
        };
        Some(json!({"kind":kind,"id":id}))
    });
    Some(publish(
        &state,
        app,
        json!({"owner":owner,"name":name,"verb":verb,"activityTarget":target}),
    ))
}

// Carry the resolved operation through brief executions that may finish before
// the WebView's next snapshot. Never publish stdin, file contents or PTY input.
pub(super) fn remote_call(
    state: &AppState,
    app: &tauri::AppHandle,
    owner: &str,
    verb: &str,
    host: &str,
    detail: Value,
) -> Option<Publishing> {
    let config = state.config.lock().unwrap();
    let agent = config.agent_access.agents.get(owner)?;
    Some(publish(
        state,
        app,
        json!({"owner":owner,"name":agent.name,"verb":verb,
        "activityTarget":{"kind":"host","id":host},"detail":detail}),
    ))
}

fn publish(state: &AppState, app: &tauri::AppHandle, mut row: Value) -> Publishing {
    let id = new_id();
    let mut activity = state.agent_config_activity.lock().unwrap();
    row["id"] = json!(id);
    row["phase"] = json!("running");
    row["age"] = json!(0);
    row["order"] = json!(activity.revision + 1);
    activity.items.insert(id.clone(), row);
    activity.publish(app, None);
    Publishing {
        app: app.clone(),
        id,
        outcome: None,
    }
}
