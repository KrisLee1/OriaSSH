use super::*;
use crate::model::{ForwardKind, Rule};

// These tests describe the pre-layered development fixtures. The new policy has its
// own cases exercising current enrollment, managed options and account enforcement.
fn legacy_actor(state: &AppState, owner: &str) {
    let mut config = state.config.lock().unwrap();
    let Some(agent) = config.agent_access.agents.get_mut(owner) else {
        return;
    };
    if agent.managed_policy() {
        agent.software_preset = None;
        agent.ssh_preset = None;
        state.persist(&config).unwrap();
    }
}

fn run(state: &AppState, owner: &str, command: Command) -> Result<Value, String> {
    let enrolling = matches!(&command, Command::Access { .. });
    let result = super::run(state, owner, command);
    if enrolling
        && result
            .as_ref()
            .is_ok_and(|reply| reply["status"] == "paired")
    {
        legacy_actor(state, owner);
    }
    result
}

fn decide(state: &AppState, id: &str, decision: Decision) -> Result<bool, String> {
    let pairing = state
        .agent_requests
        .lock()
        .unwrap()
        .entries
        .get(id)
        .filter(|entry| matches!(entry.work, Work::Pair(_)))
        .map(|entry| entry.owner.clone());
    let result = super::decide(state, id, decision);
    if let Some(owner) = pairing.filter(|_| result.is_ok() && !matches!(decision, Decision::Deny)) {
        legacy_actor(state, &owner);
    }
    result
}

struct Fixture {
    _temp: tempfile::TempDir,
    state: AppState,
}

#[test]
fn completed_receipts_do_not_block_other_agents_or_evict_live_requests() {
    let mut requests = Requests::default();
    let pending = || {
        Work::Pair(Pair {
            name: "QA".into(),
            code: None,
        })
    };
    let live = requests.insert("waiting", pending(), true).unwrap();
    let mut last = String::new();
    for _ in 0..300 {
        last = requests.insert("reader", pending(), true).unwrap();
        requests
            .entry("reader", &last)
            .unwrap()
            .finish(json!({"status":"completed"}));
    }
    requests.insert("other", pending(), true).unwrap();
    assert!(requests.entry("waiting", &live).unwrap().waiting);
    assert_eq!(
        status(&last, requests.entry("reader", &last).unwrap())["status"],
        "completed"
    );
    assert_eq!(
        requests
            .entries
            .values()
            .filter(|e| matches!(e.work, Work::Done(_)))
            .count(),
        256
    );
    for _ in 1..16 {
        requests.insert("other", pending(), true).unwrap();
    }
    assert_eq!(
        requests.insert("other", pending(), true),
        Err("request_limit".into())
    );
}

#[test]
fn activity_snapshot_reuses_the_permission_view_until_configuration_changes() {
    let f = Fixture::new();
    f.setup();
    let initial = view(&f.state);
    let revision = initial["settingsRevision"].as_u64().unwrap();
    let incremental = view_since(&f.state, Some(revision), Some(&BTreeMap::new()));
    assert!(incremental.get("agents").is_none());
    assert!(incremental.get("sshHostIds").is_none());
    assert_eq!(incremental["pending"], initial["pending"]);
    assert_eq!(incremental["projectLogs"], json!([]));

    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Deny,
    });
    let changed = view_since(&f.state, Some(revision), Some(&BTreeMap::new()));
    assert!(changed["settingsRevision"].as_u64().unwrap() > revision);
    assert!(changed["sshHostIds"].is_array());
    assert_ne!(changed["agents"], initial["agents"]);
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::isolated(temp.path().join("connections.json"));
        Self { _temp: temp, state }
    }
    fn edit(&self, edit: Edit) {
        let revision = self.state.config.lock().unwrap().agent_access.revision;
        edit_policy(&self.state, revision, edit).unwrap()
    }
    fn preset(&self, preset: Preset) {
        let snapshot = view(&self.state);
        let actor = snapshot["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == "alpha")
            .unwrap();
        self.edit(Edit::Preset {
            agent: "alpha".into(),
            preset,
            preview: actor["permissionPreview"].as_str().map(str::to_owned),
        });
    }
    fn pair(&self, owner: &str) {
        let v = run(&self.state, owner, Command::Pair { name: owner.into() }).unwrap();
        let id = v["operationId"].as_str().unwrap();
        assert_eq!(v["code"], view(&self.state)["pending"][0]["code"]);
        decide(&self.state, id, Decision::Once).unwrap();
        // Most cases exercise pre-preset workspaces and their explicit grant records.
        self.state
            .config
            .lock()
            .unwrap()
            .agent_access
            .agents
            .get_mut(owner)
            .unwrap()
            .preset = None;
    }
    fn setup(&self) {
        self.edit(Edit::Enable { enabled: true });
        self.pair("alpha");
        self.pair("beta");
        self.edit(Edit::Create {
            agent: "alpha".into(),
            mode: Mode::Ask,
        });
        for cap in [
            Capability::Service,
            Capability::Forward,
            Capability::Host,
            Capability::Delete,
        ] {
            self.edit(Edit::Cap {
                agent: "alpha".into(),
                cap,
                enabled: true,
            });
        }
    }
    fn preview(&self, draft: Value) -> Result<String, String> {
        let draft = serde_json::from_value(draft).unwrap();
        Ok(
            run(&self.state, "alpha", Command::Preview { draft })?["planId"]
                .as_str()
                .unwrap()
                .into(),
        )
    }
    fn apply(&self, id: &str) -> Result<Value, String> {
        run(&self.state, "alpha", Command::Apply { id: id.into() })
    }
    fn grant(&self, id: &str) {
        self.edit(Edit::Hosts {
            agent: "alpha".into(),
            ids: BTreeSet::from([id.into()]),
            visible: true,
        });
        for cap in [
            Capability::Host,
            Capability::Service,
            Capability::Forward,
            Capability::Delete,
        ] {
            self.edit(Edit::Mode {
                agent: "alpha".into(),
                host: id.into(),
                cap,
                mode: Mode::Allow,
            })
        }
    }
}
fn group() -> Value {
    json!({"host":{"name":"Fixture","address":"127.0.0.1","user":"qa"},"service":{"name":"Web","port":8888},"forward":{"name":"Preview","kind":"L","bindAddress":"127.0.0.1","bindPort":0,"targetHost":"localhost","targetPort":8888}})
}

#[test]
fn adding_discovered_hosts_requires_selection_and_rechecks_the_source_route() {
    let f = Fixture::new();
    f.setup();
    let file = f._temp.path().join("ssh_config");
    std::fs::write(&file, "Host qa-web\n  HostName 127.0.0.1\n  User qa\n  ProxyJump qa-jump\nHost qa-jump\n  HostName 127.0.0.2\n  User qa\nHost other\n  HostName 127.0.0.3\n  User qa\n").unwrap();
    *f.state.discovery.lock().unwrap() = crate::ssh_config::discover_files(&[file], f._temp.path());
    let add = |alias: Option<&str>| Command::HostAdd {
        alias: alias.map(str::to_owned),
    };
    let list = || Command::List {
        kind: draft::Resource::Host,
    };
    assert_eq!(run(&f.state, "alpha", list()).unwrap()["items"], json!([]));
    assert_eq!(run(&f.state, "beta", add(None)).unwrap_err(), "denied");

    let unmatched = run(&f.state, "alpha", add(Some("unmatched"))).unwrap();
    assert_eq!(unmatched["status"], "waiting_for_approval");
    assert!(unmatched.get("candidates").is_none());
    let request = run(&f.state, "alpha", add(Some("QA-WEB"))).unwrap();
    assert_eq!(request["status"], unmatched["status"]);
    assert!(request.get("candidates").is_none());
    assert_eq!(
        run(&f.state, "alpha", add(Some("qa-web"))).unwrap()["operationId"],
        request["operationId"]
    );
    let id = request["operationId"].as_str().unwrap();
    let pending = view(&f.state)["pending"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(pending["adding"], true);
    assert_eq!(pending["candidates"].as_array().unwrap().len(), 1);
    let target = BTreeSet::from(["ssh:qa-web".into()]);
    f.state
        .discovery
        .lock()
        .unwrap()
        .hosts
        .iter_mut()
        .find(|h| h.id == "ssh:qa-jump")
        .unwrap()
        .port = 2200;
    assert_eq!(
        decide_selected(&f.state, id, Decision::Always, target.clone()).unwrap_err(),
        "scope_changed"
    );
    assert!(f.state.snapshot().added_host_ids.is_empty());

    let request = run(&f.state, "alpha", add(Some("qa-web"))).unwrap();
    let id = request["operationId"].as_str().unwrap();
    assert_eq!(
        decide_selected(&f.state, id, Decision::Once, BTreeSet::new()).unwrap_err(),
        "select_hosts"
    );
    assert!(decide_selected(&f.state, id, Decision::Always, target).unwrap());
    let receipt = run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap();
    assert_eq!(
        receipt["result"]["items"][0],
        json!({"id":"ssh:qa-web","name":"qa-web"})
    );
    assert_eq!(receipt["result"]["items"].as_array().unwrap().len(), 1);
    let discovery = f.state.discovery.lock().unwrap().clone();
    let restored = AppState::load_with_discovery(f.state.path.clone(), discovery).unwrap();
    let snapshot = restored.snapshot();
    assert_eq!(snapshot.added_host_ids, ["ssh:qa-jump", "ssh:qa-web"]);
    assert!(snapshot.rules.is_empty() && snapshot.runtimes.is_empty());
    let cfg = restored.config.lock().unwrap();
    assert!(cfg.hosts.is_empty());
    assert!(cfg.host_metadata.contains_key("ssh:qa-web"));
    assert!(!cfg.host_metadata.contains_key("ssh:other"));
    assert_eq!(
        cfg.agent_access.agents["alpha"].host_visibility(
            snapshot
                .hosts
                .iter()
                .find(|h| h.id == "ssh:qa-web")
                .unwrap()
        ),
        Mode::Ask
    );
    drop(cfg);

    let denied = run(&f.state, "alpha", add(Some("OTHER"))).unwrap();
    decide(
        &f.state,
        denied["operationId"].as_str().unwrap(),
        Decision::Deny,
    )
    .unwrap();
    assert_eq!(
        run(&f.state, "alpha", add(Some("other"))).unwrap()["status"],
        "waiting_for_approval"
    );
    assert!(run(&f.state, "alpha", list()).is_ok());
}

#[test]
fn ssh_login_switch_lists_attached_ids_and_requires_approval() {
    let f = Fixture::new();
    f.setup();
    let login = crate::model::LoginIdentity {
        id: new_id(),
        label: "Operations".into(),
        user: "ops".into(),
        auth_method: crate::model::AuthMethod::Auto,
        identity_files: vec!["/fixture/key-candidate".into()],
    };
    let host = Host {
        id: "dev".into(),
        name: "Development".into(),
        address: "127.0.0.1".into(),
        user: "qa".into(),
        credential_ids: vec![login.id.clone()],
        ..Host::default()
    };
    {
        let mut cfg = f.state.config.lock().unwrap();
        cfg.hosts.push(host.clone());
        cfg.login_credentials
            .insert(login.id.clone(), login.clone());
    }
    f.preset(Preset::Full);
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: [host.id.clone()].into(),
        mode: Some(Mode::Ask),
    });
    let show = || {
        f.edit(Edit::HostVisibility {
            agent: "alpha".into(),
            ids: BTreeSet::from([host.id.clone()]),
            mode: Some(Mode::Allow),
        })
    };
    let list = || Command::HostLogins {
        host: host.id.clone(),
    };
    let switch = |id: &str| Command::HostUseLogin {
        host: host.id.clone(),
        login: id.into(),
    };
    let first = run(&f.state, "alpha", list()).unwrap();
    let request_id = first["operationId"].as_str().unwrap();
    assert_eq!(first["status"], "waiting_for_approval");
    assert!(first["items"].is_null());
    assert_eq!(view(&f.state)["pending"][0]["forLogin"], true);
    decide_selected(
        &f.state,
        request_id,
        Decision::Once,
        BTreeSet::from(["dev".into()]),
    )
    .unwrap();
    let disclosed = run(
        &f.state,
        "alpha",
        Command::Wait {
            id: request_id.into(),
        },
    )
    .unwrap();
    assert_eq!(disclosed["status"], "completed");
    assert_eq!(disclosed["result"]["items"][1]["id"], login.id);
    f.state
        .agent_requests
        .lock()
        .unwrap()
        .entries
        .get_mut(request_id)
        .unwrap()
        .disclosed_hosts
        .as_mut()
        .unwrap()
        .since = Instant::now() - TTL;
    let expired = run(&f.state, "alpha", list()).unwrap();
    assert_eq!(expired["status"], "waiting_for_approval");
    assert!(expired["items"].is_null());
    let expired_id = expired["operationId"].as_str().unwrap().to_owned();
    run(&f.state, "alpha", Command::Cancel { id: expired_id }).unwrap();
    show();
    let choices = run(&f.state, "alpha", list()).unwrap();
    assert_eq!(choices["currentLoginId"], "primary:dev");
    assert_eq!(
        choices["items"],
        json!([
            {"id":"primary:dev","label":"","user":"qa"},
            {"id":login.id,"label":"Operations","user":"ops"},
        ])
    );
    assert_eq!(run(&f.state, "beta", list()).unwrap_err(), "denied");
    assert_eq!(
        run(&f.state, "alpha", switch("not-attached")).unwrap_err(),
        "unknown_login"
    );
    assert_eq!(
        f.preview(json!({"hostId":"dev","loginId":login.id}))
            .unwrap_err(),
        "invalid_draft"
    );

    let route = {
        let snapshot = f.state.snapshot();
        read_route(&snapshot.hosts, &snapshot.hosts[0]).unwrap()
    };
    f.edit(Edit::WorkspaceDirectory {
        agent: "alpha".into(),
        host: host.id.clone(),
        path: "/srv/project".into(),
        route: Some(route),
    });
    let request = run(&f.state, "alpha", switch(&login.id)).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    let id = request["operationId"].as_str().unwrap();
    let pending = view(&f.state)["pending"][0]["summary"]["loginSwitch"].clone();
    assert_eq!(pending["from"]["user"], "qa");
    assert_eq!(pending["to"]["user"], "ops");
    assert_eq!(
        f.state.snapshot().hosts[0].default_login().unwrap().user,
        "qa"
    );
    assert!(decide(&f.state, id, Decision::Once).unwrap());

    let loaded = AppState::isolated(f.state.path.clone());
    let snapshot = loaded.snapshot();
    assert_eq!(snapshot.hosts[0].default_login().unwrap().user, "ops");
    assert_eq!(
        snapshot.hosts[0].login(Some("primary:dev")).unwrap().user,
        "qa"
    );
    let cfg = loaded.config.lock().unwrap();
    assert!(
        cfg.hosts[0].logins.is_empty(),
        "reusable credential stays referenced by ID"
    );
    assert!(directories(
        &cfg.agent_access.agents["alpha"],
        &snapshot.hosts,
        &snapshot.hosts[0]
    )
    .is_none());
    drop(cfg);
    assert_eq!(
        run(&loaded, "alpha", Command::Wait { id: id.into() }).unwrap()["result"]["login"]["id"],
        login.id
    );
    // Viewing survives a reviewed switch and restart. Opening a terminal
    // and selecting another login still require their own decisions.
    assert_eq!(
        run(&loaded, "alpha", list()).unwrap()["currentLoginId"],
        login.id
    );
    let terminal = run(
        &loaded,
        "alpha",
        Command::TerminalOpen {
            host: host.id.clone(),
        },
    )
    .unwrap();
    let terminal_id = terminal["operationId"].as_str().unwrap();
    assert_eq!(
        view(&loaded)["pending"][0]["summary"]["runtime"]["cap"],
        "terminalsend"
    );
    assert_eq!(
        view(&loaded)["pending"][0]["summary"]["target"]["user"],
        "ops"
    );
    decide(&loaded, terminal_id, Decision::Deny).unwrap();
    let read = || Command::File {
        host: host.id.clone(),
        path: "/srv/ops/report".into(),
        kind: remote::FileOp::Read,
        offset: 0,
    };
    let file = run(&loaded, "alpha", read()).unwrap();
    assert_eq!(file["status"], "waiting_for_approval");
    decide(
        &loaded,
        file["operationId"].as_str().unwrap(),
        Decision::Always,
    )
    .unwrap();
    assert_eq!(run(&loaded, "alpha", read()).unwrap()["status"], "starting");
    let route_hosts = loaded.snapshot().hosts;
    let route = ssh_route(&route_hosts, &route_hosts[0]).unwrap();
    assert!(
        !loaded.config.lock().unwrap().agent_access.agents["alpha"].capability_route_matches(
            &host.id,
            Capability::RunService,
            &route
        )
    );
    let next = run(&loaded, "alpha", switch("primary:dev")).unwrap();
    let next_id = next["operationId"].as_str().unwrap();
    assert_eq!(next["notify"], true);
    let pending = &view(&loaded)["pending"][0];
    assert_eq!(pending["id"], next_id);
    assert_eq!(pending["summary"]["loginSwitch"]["to"]["user"], "qa");
    decide(&loaded, next_id, Decision::Deny).unwrap();
    assert_eq!(
        run(&loaded, "alpha", Command::Wait { id: next_id.into() }).unwrap()["status"],
        "denied"
    );
    assert_eq!(
        loaded.snapshot().hosts[0].default_login().unwrap().user,
        "ops"
    );

    assert_eq!(
        run(&f.state, "alpha", list()).unwrap()["currentLoginId"],
        login.id
    );
    assert_eq!(
        run(&f.state, "alpha", switch(&login.id)).unwrap()["status"],
        "ok"
    );
    let restore = run(&f.state, "alpha", switch("primary:dev")).unwrap();
    decide(
        &f.state,
        restore["operationId"].as_str().unwrap(),
        Decision::Once,
    )
    .unwrap();
    assert_eq!(
        run(&f.state, "alpha", list()).unwrap()["currentLoginId"],
        "primary:dev"
    );
    {
        let hosts = f.state.snapshot().hosts;
        let cfg = f.state.config.lock().unwrap();
        assert!(
            directories(&cfg.agent_access.agents["alpha"], &hosts, &hosts[0])
                .unwrap()
                .contains("/srv/project")
        );
    }
    let open = run(
        &f.state,
        "alpha",
        Command::TerminalOpen {
            host: host.id.clone(),
        },
    )
    .unwrap();
    assert_eq!(
        open["status"], "starting",
        "full access can open the terminal on the approved route"
    );
    f.edit(Edit::General {
        agent: "alpha".into(),
        cap: Capability::Forward,
        mode: Mode::Deny,
    });
    let pending = run(&f.state, "alpha", switch(&login.id)).unwrap();
    assert_eq!(pending["status"], "waiting_for_approval");
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from([host.id.clone()]),
        mode: Some(Mode::Ask),
    });
    assert_eq!(
        decide(
            &f.state,
            pending["operationId"].as_str().unwrap(),
            Decision::Once
        )
        .unwrap_err(),
        "stale_plan"
    );
    assert_eq!(
        f.state.snapshot().hosts[0].default_login().unwrap().user,
        "qa"
    );
    f.edit(Edit::General {
        agent: "alpha".into(),
        cap: Capability::Host,
        mode: Mode::Deny,
    });
    assert_eq!(
        run(&f.state, "alpha", switch(&login.id)).unwrap_err(),
        "denied"
    );
    let query = run(&f.state, "alpha", list()).unwrap();
    let id = query["operationId"].as_str().unwrap();
    decide_selected(
        &f.state,
        id,
        Decision::Once,
        BTreeSet::from([host.id.clone()]),
    )
    .unwrap();
    let receipt = run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap();
    assert_eq!(receipt["result"]["currentLoginId"], "primary:dev");
    assert!(view(&f.state)["pending"].as_array().unwrap().is_empty());
}

#[test]
fn host_visibility_belongs_to_each_agents_workspace_record_across_account_and_route_changes() {
    let f = Fixture::new();
    let dev = Host {
        id: "dev".into(),
        name: "Development".into(),
        user: "lcd".into(),
        address: "127.0.0.1".into(),
        logins: vec![crate::model::LoginIdentity {
            id: new_id(),
            label: "Administrator".into(),
            user: "root".into(),
            auth_method: crate::model::AuthMethod::Auto,
            identity_files: vec![],
        }],
        ..Host::default()
    };
    let root = dev.logins[0].id.clone();
    f.state.config.lock().unwrap().hosts.push(dev.clone());
    for agent in ["operator", "observer", "temporary", "outside"] {
        run(&f.state, agent, Command::Access { name: agent.into() }).unwrap();
    }
    for agent in ["operator", "observer"] {
        f.edit(Edit::HostVisibility {
            agent: agent.into(),
            ids: BTreeSet::from([dev.id.clone()]),
            mode: Some(Mode::Allow),
        });
    }
    let list = || Command::List {
        kind: draft::Resource::Host,
    };
    let temp = run(&f.state, "temporary", list()).unwrap();
    decide_selected(
        &f.state,
        temp["operationId"].as_str().unwrap(),
        Decision::Once,
        BTreeSet::from([dev.id.clone()]),
    )
    .unwrap();
    let revision = f.state.config.lock().unwrap().agent_access.revision;
    let change = run(
        &f.state,
        "operator",
        Command::HostUseLogin {
            host: dev.id.clone(),
            login: root.clone(),
        },
    )
    .unwrap();
    f.edit(Edit::General {
        agent: "outside".into(),
        cap: Capability::Forward,
        mode: Mode::Ask,
    });
    decide(
        &f.state,
        change["operationId"].as_str().unwrap(),
        Decision::Once,
    )
    .unwrap();
    assert_eq!(
        f.state.config.lock().unwrap().agent_access.revision,
        revision + 1
    );
    let check_view = |user: &str| {
        for agent in ["operator", "observer", "temporary"] {
            let listed = run(&f.state, agent, list()).unwrap();
            assert_eq!(listed["status"], "ok", "{agent}");
            assert_eq!(listed["items"][0]["user"], user, "{agent}");
        }
    };
    f.edit(Edit::General {
        agent: "outside".into(),
        cap: Capability::LocalCanvas,
        mode: Mode::Deny,
    });
    check_view("root");
    let hosts = f.state.snapshot().hosts;
    let route = ssh_route(&hosts, &hosts[0]).unwrap();
    assert!(
        !f.state.config.lock().unwrap().agent_access.agents["observer"].capability_route_matches(
            "dev",
            Capability::RunService,
            &route
        )
    );
    let request = run(
        &f.state,
        "observer",
        Command::TerminalOpen {
            host: dev.id.clone(),
        },
    )
    .unwrap();
    let id = request["operationId"].as_str().unwrap();
    let pending = view(&f.state);
    assert_eq!(pending["pending"][0]["kind"], "approval");
    assert_eq!(pending["pending"][0]["summary"]["target"]["user"], "root");
    decide(&f.state, id, Decision::Deny).unwrap();
    {
        let mut cfg = f.state.config.lock().unwrap();
        cfg.hosts[0].default_login_id = None;
        cfg.hosts[0].port += 1;
    }
    check_view("lcd");
    assert_eq!(
        run(
            &f.state,
            "temporary",
            Command::Wait {
                id: temp["operationId"].as_str().unwrap().into()
            }
        )
        .unwrap()["result"]["items"][0]["user"],
        "lcd"
    );
    assert_eq!(
        run(&f.state, "outside", list()).unwrap()["status"],
        "waiting_for_approval"
    );
    f.edit(Edit::HostVisibility {
        agent: "observer".into(),
        ids: BTreeSet::from([dev.id.clone()]),
        mode: Some(Mode::Deny),
    });
    assert_eq!(
        run(&f.state, "observer", list()).unwrap()["items"],
        json!([])
    );
}

#[test]
fn open_service_uses_the_live_forward_and_rejects_a_replaced_listener() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let (host, rule, service) = {
        let mut cfg = f.state.config.lock().unwrap();
        cfg.services[0].name = "Gitea".into();
        (
            cfg.hosts[0].clone(),
            cfg.rules[0].clone(),
            cfg.services[0].id.clone(),
        )
    };
    f.preset(Preset::Prompt);
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from([host.id.clone()]),
        mode: Some(Mode::Allow),
    });
    let open = || Command::OpenService {
        vnc: false,
        service: Some(service.clone()),
        forward: None,
        browser: None,
    };
    assert_eq!(
        run(&f.state, "alpha", open()).unwrap_err(),
        "forward_not_listening"
    );
    let listen = |id: &str, port| {
        f.state
            .generations
            .lock()
            .unwrap()
            .insert(rule.id.clone(), id.into());
        f.state.runtimes.lock().unwrap().insert(
            rule.id.clone(),
            crate::model::Runtime {
                rule_id: rule.id.clone(),
                run_id: id.into(),
                status: "listening".into(),
                host_snapshot: Some(host.clone()),
                bound_port: Some(port),
                ..Default::default()
            },
        );
    };
    f.state
        .runtime_rules
        .lock()
        .unwrap()
        .insert(rule.id.clone(), rule.clone());
    listen("first", 43917);
    assert_eq!(run(&f.state, "beta", open()).unwrap_err(), "denied");
    let request = run(&f.state, "alpha", open()).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    assert_eq!(
        view(&f.state)["pending"][0]["summary"]["runtime"]["resource"]["serviceUrl"],
        "http://127.0.0.1:43917/"
    );
    listen("replaced", 43918);
    assert_eq!(
        decide(
            &f.state,
            request["operationId"].as_str().unwrap(),
            Decision::Always
        )
        .unwrap_err(),
        "scope_changed"
    );
    assert!(view(&f.state)["agents"][0].get("remembered").is_none());

    f.state.config.lock().unwrap().rules[0].service_protocol =
        Some(crate::model::ServiceProtocol::Vnc);
    let request = run(
        &f.state,
        "alpha",
        Command::OpenService {
            vnc: false,
            service: None,
            forward: Some(rule.id.clone()),
            browser: None,
        },
    )
    .unwrap();
    let id = request["operationId"].as_str().unwrap();
    assert_eq!(
        view(&f.state)["pending"][0]["summary"]["runtime"]["resource"]["serviceUrl"],
        "vnc://127.0.0.1:43918/"
    );
    decide(&f.state, id, Decision::Deny).unwrap();
    assert_eq!(
        run(&f.state, "alpha", open()).unwrap()["status"],
        "waiting_for_approval"
    );
}

#[test]
fn proxy_browser_uses_a_live_dynamic_listener_and_an_explicit_service_binding() {
    use crate::proxy_browser::Browser;
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let (host, rule, service) = {
        let mut cfg = f.state.config.lock().unwrap();
        let host = cfg.hosts[0].clone();
        let rule = &mut cfg.rules[0];
        rule.kind = crate::model::ForwardKind::D;
        rule.target_host.clear();
        rule.target_port = 0;
        (host, rule.clone(), cfg.services[0].id.clone())
    };
    f.preset(Preset::Prompt);
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from([host.id.clone()]),
        mode: Some(Mode::Allow),
    });
    let open = |service: Option<String>, browser| Command::OpenService {
        vnc: false,
        service,
        forward: Some(rule.id.clone()),
        browser,
    };
    assert_eq!(
        run(&f.state, "alpha", open(None, Some(Browser::Chrome))).unwrap_err(),
        "forward_not_listening"
    );
    f.state
        .runtime_rules
        .lock()
        .unwrap()
        .insert(rule.id.clone(), rule.clone());
    f.state
        .generations
        .lock()
        .unwrap()
        .insert(rule.id.clone(), "proxy".into());
    f.state.runtimes.lock().unwrap().insert(
        rule.id.clone(),
        crate::model::Runtime {
            rule_id: rule.id.clone(),
            run_id: "proxy".into(),
            status: "listening".into(),
            host_snapshot: Some(host),
            bound_address: Some("::1".parse().unwrap()),
            bound_port: Some(43210),
            ..Default::default()
        },
    );
    assert_eq!(
        run(&f.state, "alpha", open(None, None)).unwrap_err(),
        "proxy_browser_required"
    );
    let blank = run(&f.state, "alpha", open(None, Some(Browser::Chrome))).unwrap();
    assert_eq!(blank["status"], "waiting_for_approval");
    let summary = view(&f.state)["pending"][0]["summary"].clone();
    assert_eq!(summary["runtime"]["cap"], "openproxybrowser");
    assert_eq!(
        summary["runtime"]["resource"]["proxyAddress"],
        "socks5://[::1]:43210"
    );
    assert_eq!(summary["runtime"]["resource"]["proxyBrowser"], "Chrome");
    assert!(summary["runtime"]["resource"]["serviceUrl"].is_null());
    decide(
        &f.state,
        blank["operationId"].as_str().unwrap(),
        Decision::Deny,
    )
    .unwrap();
    let retry = run(&f.state, "alpha", open(None, Some(Browser::Firefox))).unwrap();
    assert_eq!(retry["status"], "waiting_for_approval");
    decide(
        &f.state,
        retry["operationId"].as_str().unwrap(),
        Decision::Deny,
    )
    .unwrap();

    let linked = run(
        &f.state,
        "alpha",
        open(Some(service.clone()), Some(Browser::Firefox)),
    )
    .unwrap();
    assert_eq!(linked["status"], "waiting_for_approval");
    assert_eq!(
        view(&f.state)["pending"][0]["summary"]["runtime"]["resource"]["serviceUrl"],
        "http://127.0.0.1:8888/"
    );
    decide(
        &f.state,
        linked["operationId"].as_str().unwrap(),
        Decision::Deny,
    )
    .unwrap();
    f.state.config.lock().unwrap().services[0].direct_protocol =
        Some(crate::service::DirectProtocol::Https);
    let secure = run(
        &f.state,
        "alpha",
        open(Some(service.clone()), Some(Browser::Firefox)),
    )
    .unwrap();
    assert_eq!(secure["status"], "waiting_for_approval");
    assert_eq!(
        view(&f.state)["pending"][0]["summary"]["runtime"]["resource"]["serviceUrl"],
        "https://127.0.0.1:8888/"
    );
    f.state.config.lock().unwrap().services[0].rule_ids.clear();
    assert!(decide(
        &f.state,
        secure["operationId"].as_str().unwrap(),
        Decision::Once
    )
    .is_err());
    assert_eq!(
        run(
            &f.state,
            "alpha",
            open(Some(service), Some(Browser::Firefox))
        )
        .unwrap_err(),
        "denied"
    );
}

#[test]
fn pairing_approval_atomic_commit_and_receipt_survive_reload() {
    let f = Fixture::new();
    f.edit(Edit::Enable { enabled: false });
    assert!(run(
        &f.state,
        "alpha",
        Command::Pair {
            name: "alpha".into()
        }
    )
    .is_err());
    f.setup();
    let plan = f.preview(group()).unwrap();
    assert_eq!(f.apply(&plan).unwrap()["status"], "waiting_for_approval");
    assert!(run(&f.state, "beta", Command::Wait { id: plan.clone() }).is_err());
    assert!(f.state.snapshot().hosts.is_empty());
    f.state
        .agent_requests
        .lock()
        .unwrap()
        .entries
        .get_mut(&plan)
        .unwrap()
        .when -= TTL * 3;
    assert_eq!(f.apply(&plan).unwrap()["status"], "expired");
    assert!(decide(&f.state, &plan, Decision::Once).is_err());
    let plan = f.preview(group()).unwrap();
    assert_eq!(f.apply(&plan).unwrap()["status"], "waiting_for_approval");
    assert_eq!(view(&f.state)["pending"].as_array().unwrap().len(), 1);
    decide(&f.state, &plan, Decision::Once).unwrap();
    assert!(decide(&f.state, &plan, Decision::Always).is_err());
    let receipt = f.apply(&plan).unwrap();
    let snap = f.state.snapshot();
    assert_eq!(
        (
            snap.hosts.len(),
            snap.services.len(),
            snap.rules.len(),
            snap.runtimes.len()
        ),
        (1, 1, 1, 0)
    );
    assert_eq!(snap.services[0].rule_ids, [snap.rules[0].id.clone()]);
    assert!(!snap.rules[0].auto_connect);
    let loaded = AppState::isolated(f.state.path.clone());
    assert_eq!(
        run(&loaded, "alpha", Command::Apply { id: plan }).unwrap(),
        receipt
    );
    for who in ["alpha", "beta"] {
        let reply = run(
            &loaded,
            who,
            Command::List {
                kind: draft::Resource::Host,
            },
        )
        .unwrap();
        assert_eq!(reply["status"], "waiting_for_approval");
        assert!(reply["items"].is_null());
    }
    assert_eq!(
        f.apply(&f.preview(group()).unwrap()).unwrap()["status"],
        "waiting_for_approval"
    );
}
#[test]
fn stale_revoked_cancelled_and_expired_requests_cannot_commit() {
    let f = Fixture::new();
    f.setup();
    for choice in ["deny", "cancel", "expire", "revoke"] {
        let id = f.preview(group()).unwrap();
        if choice != "expire" {
            f.apply(&id).unwrap();
        }
        match choice {
            "deny" => {
                decide(&f.state, &id, Decision::Deny).unwrap();
                assert!(f.preview(group()).is_ok());
            }
            "cancel" => {
                run(&f.state, "alpha", Command::Cancel { id: id.clone() }).unwrap();
            }
            "expire" => {
                f.state
                    .agent_requests
                    .lock()
                    .unwrap()
                    .entries
                    .get_mut(&id)
                    .unwrap()
                    .when -= TTL;
            }
            _ => f.edit(Edit::Create {
                agent: "alpha".into(),
                mode: Mode::Deny,
            }),
        }
        assert!(decide(&f.state, &id, Decision::Always).is_err());
        assert!(f.state.snapshot().hosts.is_empty());
        assert!(view(&f.state)["agents"][0].get("remembered").is_none());
    }
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let created = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = created["result"]["hostId"].as_str().unwrap();
    f.grant(host);
    let plan = f
        .preview(json!({"hostId":host,"host":{"name":"Agent edit"}}))
        .unwrap();
    f.state.config.lock().unwrap().hosts[0].name = "Concurrent desktop edit".into();
    assert_eq!(f.apply(&plan).unwrap_err(), "stale_plan");
}
#[test]
fn denying_different_requests_leaves_the_on_disk_permissions_unchanged() {
    let f = Fixture::new();
    f.setup();
    let before = std::fs::read(&f.state.path).unwrap();
    for index in 0..12 {
        let mut draft = group();
        draft["service"]["name"] = json!(format!("service-{index}"));
        let id = f.preview(draft).unwrap();
        assert_eq!(f.apply(&id).unwrap()["status"], "waiting_for_approval");
        decide(&f.state, &id, Decision::Deny).unwrap();
        assert_eq!(
            run(&f.state, "alpha", Command::Wait { id }).unwrap()["status"],
            "denied"
        );
    }
    assert_eq!(std::fs::read(&f.state.path).unwrap(), before);
}

#[test]
fn always_allows_the_setting_without_storing_command_previews_and_can_be_revoked() {
    let f = Fixture::new();
    f.setup();
    let id = f.preview(group()).unwrap();
    f.apply(&id).unwrap();
    decide(&f.state, &id, Decision::Always).unwrap();
    let loaded = AppState::isolated(f.state.path.clone());
    let a = run(
        &loaded,
        "alpha",
        Command::Preview {
            draft: serde_json::from_value(group()).unwrap(),
        },
    )
    .unwrap();
    assert_eq!(
        run(
            &loaded,
            "alpha",
            Command::Apply {
                id: a["planId"].as_str().unwrap().into()
            }
        )
        .unwrap()["status"],
        "completed"
    );
    let mut other = group();
    other["host"]["address"] = json!("other.invalid");
    assert_eq!(
        f.apply(&f.preview(other).unwrap()).unwrap()["status"],
        "completed"
    );
    assert!(
        serde_json::to_value(&loaded.config.lock().unwrap().agent_access).unwrap()["agents"]
            ["alpha"]
            .get("remembered")
            .is_none()
    );
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Ask,
    });
    assert_eq!(
        f.apply(&f.preview(group()).unwrap()).unwrap()["status"],
        "waiting_for_approval"
    );
}
#[test]
fn create_edit_delete_respect_host_scope_and_cascade_permissions() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let v = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = v["result"]["hostId"].as_str().unwrap();
    let rule = &v["result"]["forwardId"];
    let rename = json!({"hostId":host,"host":{"name":"Renamed"}});
    assert_eq!(f.preview(rename.clone()).unwrap_err(), "denied");
    f.grant(host);
    f.apply(&f.preview(rename).unwrap()).unwrap();
    assert_eq!(f.state.snapshot().hosts[0].name, "Renamed");
    let rebind = f
        .preview(json!({"hostId":host,"host":{"name":"Rebind","address":"other.invalid"}}))
        .unwrap();
    assert_eq!(f.apply(&rebind).unwrap()["status"], "waiting_for_approval");
    assert_eq!(
        view(&f.state)["pending"][0]["summary"]["desktopReview"]["route"]["after"][0]["address"],
        "other.invalid"
    );
    assert!(decide(&f.state, &rebind, Decision::Always).is_err());
    assert_eq!(f.state.snapshot().hosts[0].address, "127.0.0.1");
    let mut updated = group()["forward"].clone();
    updated["id"] = rule.clone();
    updated["name"] = json!("Updated");
    f.apply(&f.preview(json!({"hostId":host,"forward":updated})).unwrap())
        .unwrap();
    assert_eq!(f.state.snapshot().rules[0].name, "Updated");
    let scope = f.state.config.lock().unwrap().agent_access.revision;
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::Service,
        enabled: false,
    });
    assert!(edit_policy(&f.state, scope, Edit::Enable { enabled: false }).is_err());
    let del = json!({"hostId":host,"delete":{"kind":"host","id":host}});
    assert_eq!(f.preview(del.clone()).unwrap_err(), "denied");
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::Service,
        enabled: true,
    });
    let id = f.preview(del).unwrap();
    assert_eq!(f.apply(&id).unwrap()["status"], "waiting_for_approval");
    assert_eq!(view(&f.state)["pending"][0]["risk"], "danger");
    decide(&f.state, &id, Decision::Once).unwrap();
    let snap = f.state.snapshot();
    assert!(snap.hosts.is_empty() && snap.rules.is_empty() && snap.services.is_empty());
    assert!(f.state.config.lock().unwrap().agent_access.agents["alpha"]
        .hosts
        .is_empty());
}
#[test]
fn failed_persist_unknown_fields_and_bad_final_item_leave_no_partial_configuration() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let mut bad = group();
    bad["forward"]["targetPort"] = json!(0);
    assert!(f.preview(bad).is_err());
    let mut bad = group();
    bad["host"]["password"] = json!("");
    assert!(serde_json::from_value::<Draft>(bad).is_err());
    let id = f.preview(group()).unwrap();
    std::fs::rename(&f.state.path, f.state.path.with_extension("save")).unwrap();
    std::fs::create_dir(&f.state.path).unwrap();
    assert!(f.apply(&id).is_err());
    assert!(f.state.snapshot().hosts.is_empty());
    assert!(f.state.config.lock().unwrap().agent_access.agents["alpha"]
        .receipts
        .is_empty());
}

#[test]
fn service_edits_require_its_own_host_and_bulk_visibility_commits_atomically() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let a = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let b = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let first = a["hostId"].as_str().unwrap();
    let second = b["hostId"].as_str().unwrap();
    let service = a["serviceId"].as_str().unwrap();
    f.grant(first);
    let draft = json!({"hostId":first,"service":{"id":service,"name":"First card","port":8888}});
    let wrong_host = json!({"hostId":second,"service":{"id":service,"name":"Wrong host"}});
    assert!(f.preview(wrong_host.clone()).is_err());
    let rev = f.state.config.lock().unwrap().agent_access.revision;
    assert!(edit_policy(
        &f.state,
        rev,
        Edit::Hosts {
            agent: "alpha".into(),
            ids: BTreeSet::from([second.into(), "unknown".into()]),
            visible: true
        }
    )
    .is_err());
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::List {
                kind: draft::Resource::Host
            }
        )
        .unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    f.grant(second);
    assert!(f.preview(wrong_host).is_err());
    let id = f.preview(draft).unwrap();
    f.apply(&id).unwrap();
    assert_eq!(
        f.state
            .snapshot()
            .services
            .iter()
            .find(|s| s.id == service)
            .unwrap()
            .name,
        "First card"
    );
}

#[test]
fn runtime_approval_binds_owner_capability_rule_endpoints_and_identity() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let snapshot = f.state.snapshot();
    let host = &snapshot.hosts[0].id;
    let id = &snapshot.rules[0].id;
    let start = || Command::ForwardStart {
        id: id.clone(),
        login: None,
    };
    f.grant(host);
    assert!(run(&f.state, "alpha", start()).is_err());
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::RunLocal,
        enabled: true,
    });
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host.clone(),
        cap: Capability::RunLocal,
        mode: Mode::Ask,
    });
    let request = run(&f.state, "alpha", start()).unwrap();
    let op = request["operationId"].as_str().unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    assert_eq!(run(&f.state, "alpha", start()).unwrap()["operationId"], op);
    assert!(run(&f.state, "beta", Command::ForwardStop { id: id.clone() }).is_err());
    assert!(run(&f.state, "beta", Command::Wait { id: op.into() }).is_err());
    decide(&f.state, op, Decision::Always).unwrap();
    let stopped = run(&f.state, "alpha", Command::ForwardStop { id: id.clone() }).unwrap();
    assert_eq!(stopped["status"], "completed");
    assert_eq!(stopped["result"]["cancelledPending"], true);
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id: op.into() }).unwrap()["status"],
        "cancelled"
    );
    let exact = run(&f.state, "alpha", start()).unwrap();
    assert_eq!(exact["status"], "starting");
    run(
        &f.state,
        "alpha",
        Command::Cancel {
            id: exact["operationId"].as_str().unwrap().into(),
        },
    )
    .unwrap();
    f.state.config.lock().unwrap().rules[0].target_port += 1;
    let changed = run(&f.state, "alpha", start()).unwrap();
    assert_eq!(changed["status"], "starting");
    f.state.config.lock().unwrap().hosts[0].user = "different".into();
    assert!(decide(
        &f.state,
        changed["operationId"].as_str().unwrap(),
        Decision::Once
    )
    .is_err());
    assert!(run(&f.state, "alpha", start()).is_err());
}
#[test]
fn runtime_wire_rejects_credentials_shell_and_endpoint_overrides() {
    for body in [
        json!({"op":"forwardstart","id":"r","secret":"unused"}),
        json!({"op":"forwardstart","id":"r","targetHost":"localhost"}),
        json!({"op":"servicerun","host":"h","id":"s","action":"a","command":"unused"}),
        json!({"op":"servicerun","host":"h","id":"s","action":"a","loginId":"other"}),
        json!({"op":"agent_respond","id":"op"}),
    ] {
        assert!(serde_json::from_value::<Command>(body).is_err());
    }
}

#[test]
fn approved_service_revision_and_jump_route_are_rechecked_before_use() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let initial = f.state.snapshot();
    let host = initial.hosts[0].id.clone();
    let service = initial.services[0].id.clone();
    {
        let mut c = f.state.config.lock().unwrap();
        let mut jump = c.hosts[0].clone();
        jump.id = "jump".into();
        jump.name = "Jump fixture".into();
        jump.port = 2222;
        c.hosts[0].proxy_jump = Some(jump.id.clone());
        c.hosts.push(jump);
        let s = &mut c.services[0];
        s.execution_enabled = true;
        s.actions.push(serde_json::from_value(json!({"id":"status","kind":"status","label":"Status","command":"fixture-status","timeoutSecs":10,"successCodes":[0],"confirm":false})).unwrap());
    }
    f.grant(&host);
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::RunService,
        enabled: true,
    });
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host.clone(),
        cap: Capability::RunService,
        mode: Mode::Ask,
    });
    let start = || Command::ServiceRun {
        login: None,
        id: service.clone(),
        host: host.clone(),
        action: "status".into(),
    };
    f.state.config.lock().unwrap().services[0].execution_enabled = false;
    assert_eq!(
        run(&f.state, "alpha", start()).unwrap_err(),
        "service_disabled"
    );
    assert_eq!(run(&f.state, "beta", start()).unwrap_err(), "denied");
    f.state.config.lock().unwrap().services[0].execution_enabled = true;
    let id = run(&f.state, "alpha", start()).unwrap()["operationId"]
        .as_str()
        .unwrap()
        .to_owned();
    f.state.config.lock().unwrap().services[0].revision = new_id();
    assert!(decide(&f.state, &id, Decision::Always).is_err());
    let id = run(&f.state, "alpha", start()).unwrap()["operationId"]
        .as_str()
        .unwrap()
        .to_owned();
    decide(&f.state, &id, Decision::Always).unwrap();
    f.state.config.lock().unwrap().hosts[1].port = 2223;
    let denied = run(&f.state, "alpha", Command::Wait { id }).unwrap();
    assert_eq!(denied["status"], "denied");
    let next = run(&f.state, "alpha", start()).unwrap();
    assert_eq!(next["status"], "waiting_for_approval");
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host,
        cap: Capability::RunService,
        mode: Mode::Deny,
    });
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::Wait {
                id: next["operationId"].as_str().unwrap().into()
            }
        )
        .unwrap()["status"],
        "denied"
    );
}

#[test]
fn file_roots_and_single_command_consent_are_independent_and_revocable() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let host = f.state.snapshot().hosts[0].id.clone();
    f.grant(&host);
    for cap in [Capability::FileRead, Capability::ExecRisk] {
        f.edit(Edit::Cap {
            agent: "alpha".into(),
            cap,
            enabled: true,
        });
    }
    let select = |cap, mode| Edit::Mode {
        agent: "alpha".into(),
        host: host.clone(),
        cap,
        mode,
    };
    let roots = |paths: &[&str]| Edit::Roots {
        write: false,
        agent: "alpha".into(),
        host: host.clone(),
        roots: paths.iter().map(|s| s.to_string()).collect(),
    };
    let file = |p: &str| Command::File {
        host: host.clone(),
        path: p.into(),
        kind: remote::FileOp::Read,
        offset: 0,
    };
    let exec = || Command::Exec {
        host: host.clone(),
        argv: vec!["hostname".into()],
    };
    f.edit(select(Capability::FileRead, Mode::Allow));
    assert!(run(&f.state, "alpha", file("/reports/a")).is_err());
    f.edit(roots(&["/reports"]));
    for bad in [
        "/reports-2/doc",
        "/reports/../private",
        "/reports//a",
        "/reports/./a",
        "reports/a",
    ] {
        assert!(run(&f.state, "alpha", file(bad)).is_err());
    }
    let v = run(&f.state, "alpha", file("/reports/a")).unwrap();
    assert_eq!(v["status"], "starting");
    let id = v["operationId"].as_str().unwrap().to_owned();
    assert!(run(&f.state, "beta", Command::Wait { id: id.clone() }).is_err());
    assert!(run(&f.state, "alpha", exec()).is_err());
    f.edit(roots(&[]));
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id }).unwrap()["status"],
        "denied"
    );
    f.edit(select(Capability::ExecRisk, Mode::Ask));
    let v = run(&f.state, "alpha", exec()).unwrap();
    assert_eq!(v["status"], "waiting_for_approval");
    assert!(decide(
        &f.state,
        v["operationId"].as_str().unwrap(),
        Decision::Always
    )
    .is_err());
    let v = run(&f.state, "alpha", exec()).unwrap();
    decide(&f.state, v["operationId"].as_str().unwrap(), Decision::Once).unwrap();
    assert_eq!(
        run(&f.state, "alpha", exec()).unwrap()["status"],
        "waiting_for_approval"
    );
    assert!(run(&f.state, "alpha", file("/reports/a")).is_err());
}

#[test]
fn old_host_grants_default_to_an_empty_directory_set() {
    let grant: HostGrant =
        serde_json::from_value(json!({"identity":"before","modes":{"host":"ask"}})).unwrap();
    assert!(grant.roots.is_empty());
    for path in ["/reports", "/", "/reports/文件夹"] {
        assert!(remote::valid_path(path));
    }
    for path in ["", "~/a", "/abc/", "/bad\nname", "//reports"] {
        assert!(!remote::valid_path(path));
    }
}

#[test]
fn changing_a_jump_requires_the_desktop_to_reauthorize_automatic_file_reads() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let host = {
        let mut c = f.state.config.lock().unwrap();
        let mut hop = c.hosts[0].clone();
        hop.id = "jump".into();
        hop.name = "Jump".into();
        c.hosts[0].proxy_jump = Some(hop.id.clone());
        c.hosts.push(hop);
        c.hosts[0].id.clone()
    };
    f.grant(&host);
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::FileRead,
        enabled: true,
    });
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host.clone(),
        cap: Capability::FileRead,
        mode: Mode::Allow,
    });
    let approve_root = || Edit::Roots {
        write: false,
        agent: "alpha".into(),
        host: host.clone(),
        roots: BTreeSet::from(["/reports".into()]),
    };
    f.edit(approve_root());
    let list = || Command::File {
        host: host.clone(),
        path: "/reports".into(),
        kind: remote::FileOp::List,
        offset: 0,
    };
    let id = run(&f.state, "alpha", list()).unwrap()["operationId"]
        .as_str()
        .unwrap()
        .to_owned();
    f.state.config.lock().unwrap().hosts[1].port += 1;
    assert_eq!(
        run(&f.state, "alpha", list()).unwrap_err(),
        "read_scope_changed"
    );
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id }).unwrap()["status"],
        "denied"
    );
    f.edit(approve_root());
    assert_eq!(
        run(&f.state, "alpha", list()).unwrap()["status"],
        "starting"
    );
}

#[test]
fn writes_require_their_own_roots_and_each_overwrite_requires_a_new_decision() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let host = f.state.snapshot().hosts[0].id.clone();
    f.grant(&host);
    let write = |path: &str, expected: Option<String>| Command::Write {
        host: host.clone(),
        path: path.into(),
        expected,
        data: data_encoding::BASE64.encode(b"private test body"),
    };
    for cap in [Capability::FileRead, Capability::FileWrite] {
        f.edit(Edit::Cap {
            agent: "alpha".into(),
            cap,
            enabled: true,
        });
        f.edit(Edit::Mode {
            agent: "alpha".into(),
            host: host.clone(),
            cap,
            mode: Mode::Allow,
        });
    }
    let roots = |write, paths: &[&str]| Edit::Roots {
        agent: "alpha".into(),
        host: host.clone(),
        write,
        roots: paths.iter().map(|s| s.to_string()).collect(),
    };
    f.edit(roots(false, &["/read"]));
    assert!(run(&f.state, "alpha", write("/read/file", None)).is_err());
    f.edit(roots(true, &["/out"]));
    for p in ["/out", "/out/../x", "/outside/file", "/read/file"] {
        assert!(run(&f.state, "alpha", write(p, None)).is_err());
    }
    let read = Command::File {
        host: host.clone(),
        path: "/out/file".into(),
        kind: remote::FileOp::Read,
        offset: 0,
    };
    assert!(run(&f.state, "alpha", read).is_err());
    let call = |expected| run(&f.state, "alpha", write("/out/file", expected));
    assert!(call(Some("bad".into())).is_err());
    assert_eq!(call(None).unwrap()["status"], "starting");
    let replace = || call(Some("a".repeat(64))).unwrap();
    let first = replace();
    assert_eq!(first["status"], "waiting_for_approval");
    assert!(decide(
        &f.state,
        first["operationId"].as_str().unwrap(),
        Decision::Always
    )
    .is_err());
    let next = replace();
    decide(
        &f.state,
        next["operationId"].as_str().unwrap(),
        Decision::Once,
    )
    .unwrap();
    let later = replace();
    assert_ne!(next["operationId"], later["operationId"]);
    assert_eq!(later["status"], "waiting_for_approval");
    assert!(!view(&f.state).to_string().contains("private test body"));
    f.edit(roots(true, &[]));
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::Wait {
                id: later["operationId"].as_str().unwrap().into()
            }
        )
        .unwrap()["status"],
        "denied"
    );
}

#[test]
fn pty_is_independent_and_session_ids_cannot_authorize_another_agent() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let host = f.state.snapshot().hosts[0].id.clone();
    f.grant(&host);
    let open = || Command::TerminalOpen { host: host.clone() };
    assert!(run(&f.state, "alpha", open()).is_err());
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::TerminalSend,
        enabled: true,
    });
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host.clone(),
        cap: Capability::TerminalSend,
        mode: Mode::Ask,
    });
    let first = run(&f.state, "alpha", open()).unwrap();
    assert!(decide(
        &f.state,
        first["operationId"].as_str().unwrap(),
        Decision::Always
    )
    .is_err());
    let next = run(&f.state, "alpha", open()).unwrap();
    let id = next["operationId"].as_str().unwrap();
    let read = || Command::TerminalRead {
        session: format!("terminal:{id}"),
        after: 0,
    };
    assert_eq!(
        run(&f.state, "beta", read()).unwrap_err(),
        "session_unavailable"
    );
    assert!(run(&f.state, "alpha", read()).is_err());
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::TerminalSend,
        enabled: false,
    });
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap()["status"],
        "denied"
    );
}

#[test]
fn development_grant_checks_owner_directories_and_live_host_policy() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let created = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = created["result"]["hostId"].as_str().unwrap();
    f.grant(host);
    let request = |owner: &str, root: &str| {
        let command=serde_json::from_value(json!({"op":"taskopen","host":host,"spec":{
            "name":"Compile","roots":[root],"read":true,"write":true,"test":true,"build":true,"tool":"make","minutes":60
        }})).unwrap();
        run(&f.state, owner, command)
    };
    assert!(request("alpha", "/srv/project").is_err());
    for cap in [
        Capability::Develop,
        Capability::FileRead,
        Capability::FileWrite,
    ] {
        f.edit(Edit::Cap {
            agent: "alpha".into(),
            cap,
            enabled: true,
        });
        f.edit(Edit::Mode {
            agent: "alpha".into(),
            host: host.into(),
            cap,
            mode: Mode::Ask,
        });
    }
    assert!(request("beta", "/srv/project").is_err());
    assert!(request("alpha", "/srv/project/.ssh").is_err());
    let first = request("alpha", "/srv/project").unwrap();
    let id = first["operationId"].as_str().unwrap();
    assert_eq!(first["status"], "waiting_for_approval");
    assert!(view(&f.state)["agents"][0]["projectRoots"][host].is_null());
    decide(&f.state, id, Decision::Deny).unwrap();
    assert!(view(&f.state)["agents"][0]["projectRoots"][host].is_null());
    assert_eq!(
        request("alpha", "/srv/project/sub").unwrap()["status"],
        "waiting_for_approval"
    );

    let waiting = request("alpha", "/srv/project").unwrap();
    decide(
        &f.state,
        waiting["operationId"].as_str().unwrap(),
        Decision::Once,
    )
    .unwrap();
    let saved = AppState::isolated(f.state.path.clone());
    assert!(view(&saved)["agents"][0]["projectRoots"][host].is_null());
    let retry = request("alpha", "/srv/project").unwrap();
    assert_eq!(retry["status"], "waiting_for_approval");
    f.edit(Edit::ProjectRoots {
        agent: "alpha".into(),
        host: host.into(),
        roots: BTreeSet::from(["/srv/project".into()]),
    });
    let id = retry["operationId"].as_str().unwrap();
    decide(&f.state, id, Decision::Once).unwrap();
    f.edit(Edit::ProjectRoots {
        agent: "alpha".into(),
        host: host.into(),
        roots: Default::default(),
    });
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap()["status"],
        "denied"
    );
    f.edit(Edit::ProjectRoots {
        agent: "alpha".into(),
        host: host.into(),
        roots: BTreeSet::from(["/srv/new".into()]),
    });
    let removed = f
        .preview(json!({"hostId":host,"delete":{"kind":"host","id":host}}))
        .unwrap();
    f.apply(&removed).unwrap();
    decide(&f.state, &removed, Decision::Once).unwrap();
    let loaded = AppState::isolated(f.state.path.clone());
    assert!(!loaded.config.lock().unwrap().agent_access.agents["alpha"]
        .hosts
        .contains_key(host));
    assert_eq!(view(&loaded)["agents"][0]["projectRoots"], json!({}));
}

#[test]
fn workspace_directory_preapproves_projects_only_on_the_bound_route() {
    let f = Fixture::new();
    let host = Host {
        id: "dev".into(),
        name: "Development".into(),
        address: "127.0.0.1".into(),
        user: "qa".into(),
        ..Default::default()
    };
    f.state.config.lock().unwrap().hosts.push(host.clone());
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from(["dev".into()]),
        mode: Some(Mode::Allow),
    });
    let open = |root: &str| {
        run(
            &f.state,
            "alpha",
            Command::TaskOpenDirectory {
                options: Default::default(),
                host: host.id.clone(),
                root: root.into(),
            },
        )
    };
    let directory = |route: Option<String>| Edit::WorkspaceDirectory {
        agent: "alpha".into(),
        host: host.id.clone(),
        path: "/srv/project".into(),
        route,
    };
    let request = open("/srv/project").unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    let id = request["operationId"].as_str().unwrap();
    decide(&f.state, id, Decision::Always).unwrap();
    assert_eq!(
        view(&f.state)["agents"][0]["directories"]["dev"],
        json!(["/srv/project"])
    );
    f.edit(Edit::Permission {
        agent: "alpha".into(),
        host: Some("dev".into()),
        cap: Capability::Develop,
        mode: Some(Mode::Ask),
        preview: None,
    });
    assert_eq!(open("/srv/project/sub").unwrap()["status"], "starting");
    assert_eq!(
        open("/srv/project-sibling").unwrap()["status"],
        "waiting_for_approval"
    );
    assert!(open("/srv/project/.ssh").is_err());
    let revision = f.state.config.lock().unwrap().agent_access.revision;
    assert_eq!(
        edit_policy(
            &f.state,
            revision,
            directory(Some("different-route".into()))
        )
        .unwrap_err(),
        "scope_changed"
    );
    f.edit(directory(None));
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap()["status"],
        "denied"
    );
    assert_eq!(
        open("/srv/project").unwrap()["status"],
        "waiting_for_approval"
    );
    let route = read_route(std::slice::from_ref(&host), &host).unwrap();
    f.edit(directory(Some(route)));
    assert_eq!(open("/srv/project").unwrap()["status"], "starting");
    f.state.config.lock().unwrap().hosts[0].port += 1;
    assert_eq!(
        open("/srv/project").unwrap()["status"],
        "waiting_for_approval"
    );
}

#[test]
fn default_approval_changes_all_scopes_in_one_reviewed_edit() {
    let f = Fixture::new();
    super::run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Alpha".into(),
        },
    )
    .unwrap();
    let capabilities = || {
        run(
            &f.state,
            "alpha",
            Command::Capabilities {
                host: None,
                login: None,
            },
        )
        .unwrap()
    };
    let change = |preset, preview| Edit::PolicyPresets {
        agent: "alpha".into(),
        software: Some(preset),
        ssh: Some(preset),
        local: Some(preset),
        preview,
        trust_accounts: BTreeMap::new(),
        future_access: None,
    };
    assert_eq!(capabilities()["defaultPreset"], "highRisk");
    f.state
        .config
        .lock()
        .unwrap()
        .agent_access
        .agents
        .get_mut("alpha")
        .unwrap()
        .local_modes
        .insert(Capability::Exec, Mode::Deny);
    f.edit(change(Preset::ReadOnly, None));
    let before = view(&f.state);
    let actor = &before["agents"][0];
    for key in [
        "defaultPreset",
        "sshPreset",
        "softwarePreset",
        "localPreset",
    ] {
        assert_eq!(actor[key], "readOnly");
    }
    let revision = before["revision"].as_u64().unwrap();
    assert_eq!(
        edit_policy(
            &f.state,
            revision,
            change(Preset::Full, Some("outdated".into()))
        )
        .unwrap_err(),
        "stale_policy"
    );
    assert_eq!(before["agents"], view(&f.state)["agents"]);
    assert_eq!(capabilities()["defaultPreset"], "readOnly");
    f.edit(change(
        Preset::Full,
        Some(actor["permissionPreview"].as_str().unwrap().into()),
    ));
    assert_eq!(capabilities()["defaultPreset"], "full");
    let after = view(&f.state);
    assert_eq!(after["agents"][0]["localModes"]["exec"], "deny");
    assert_eq!(
        after["agents"][0]["accountPolicies"],
        actor["accountPolicies"]
    );
    f.edit(Edit::LocalPreset {
        agent: "alpha".into(),
        preset: Some(Preset::Prompt),
        preview: None,
    });
    assert!(view(&f.state)["agents"][0]["defaultPreset"].is_null());
    let mixed = capabilities();
    assert!(mixed["defaultPreset"].is_null());
    assert_eq!(mixed["softwarePreset"], "full");
    assert_eq!(mixed["sshPreset"], "full");
    assert_eq!(mixed["local"]["preset"], "prompt");
}

#[test]
fn restricting_either_managed_preset_requires_admitting_new_identities() {
    for (software, ssh) in [(Some(Preset::Prompt), None), (None, Some(Preset::ReadOnly))] {
        let f = Fixture::new();
        assert_eq!(
            super::run(
                &f.state,
                "alpha",
                Command::Access {
                    name: "Alpha".into()
                }
            )
            .unwrap()["status"],
            "paired"
        );
        f.edit(Edit::PolicyPresets {
            agent: "alpha".into(),
            software,
            ssh,
            local: None,
            preview: None,
            trust_accounts: BTreeMap::new(),
            future_access: None,
        });
        assert_eq!(
            super::run(
                &f.state,
                "beta",
                Command::Access {
                    name: "Beta".into()
                }
            )
            .unwrap()["status"],
            "waiting_for_access"
        );
    }
}

#[test]
fn unrelated_local_directories_and_software_rules_do_not_change_ssh_scope() {
    for mut agent in [
        Agent::new("Managed".into()),
        Agent {
            preset: Some(Preset::HighRisk),
            ..Agent::default()
        },
    ] {
        let before = agent.host_policy_key("fixture");
        agent.local_directories.insert("/fixture".into());
        agent
            .general_modes
            .insert(Capability::ThemeRead, Mode::Deny);
        assert_eq!(agent.host_policy_key("fixture"), before);
        agent.general_modes.insert(Capability::FileRead, Mode::Deny);
        assert_ne!(agent.host_policy_key("fixture"), before);
    }
}

#[test]
fn pending_ssh_command_survives_changes_to_unrelated_operations() {
    let f = Fixture::new();
    let host = Host {
        id: "dev".into(),
        name: "Development".into(),
        address: "127.0.0.1".into(),
        user: "fixture".into(),
        ..Host::default()
    };
    super::run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Alpha".into(),
        },
    )
    .unwrap();
    {
        let mut config = f.state.config.lock().unwrap();
        config.hosts.push(host.clone());
        let agent = config.agent_access.agents.get_mut("alpha").unwrap();
        agent.prepare_first_access(&host, None).unwrap();
        agent.set_visibility(std::slice::from_ref(&host), &host, Mode::Allow);
    }
    let command = Command::Exec {
        host: host.id.clone(),
        argv: vec!["/bin/true".into()],
    };
    let request = super::run(&f.state, "alpha", command).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    let id = request["operationId"].as_str().unwrap();
    f.edit(Edit::LocalDirectories {
        agent: "alpha".into(),
        paths: vec![f._temp.path().to_owned()],
        add: true,
    });
    f.edit(Edit::Permission {
        agent: "alpha".into(),
        host: None,
        cap: Capability::TerminalOpen,
        mode: Some(Mode::Deny),
        preview: None,
    });
    super::decide(&f.state, id, Decision::Once).unwrap();
    let receipt = super::run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap();
    assert_eq!(receipt["status"], "starting");
}

#[test]
fn forward_stop_uses_the_running_workers_owner_and_operation() {
    let f = Fixture::new();
    f.pair("alpha");
    f.pair("beta");
    let rule = Rule {
        id: "forward".into(),
        ..Rule::default()
    };
    let observed = tokio_util::sync::CancellationToken::new();
    let cancel = observed.clone();
    let join = tauri::async_runtime::handle()
        .inner()
        .spawn(async move { cancel.cancelled().await });
    f.state.workers.blocking_lock().insert(
        rule.id.clone(),
        super::super::Worker {
            agent_operation: Some(super::super::AgentForwardOperation {
                id: "active-operation".into(),
                owner: "alpha".into(),
            }),
            rule: rule.clone(),
            cancel: observed.clone(),
            join,
        },
    );
    let stop = || Command::ForwardStop {
        id: rule.id.clone(),
    };
    assert!(run(&f.state, "beta", stop()).is_err());
    assert!(!observed.is_cancelled());
    let reply = run(&f.state, "alpha", stop()).unwrap();
    assert_eq!(reply["status"], "completed");
    assert_eq!(reply["result"]["startOperationId"], "active-operation");
    assert!(observed.is_cancelled());
    assert!(!f.state.workers.blocking_lock().contains_key(&rule.id));
    assert!(run(&f.state, "alpha", stop()).is_err());
}

#[test]
fn cancelling_a_password_turn_preserves_the_original_submission_scope() {
    let mut requests = Requests::default();
    for (local, outcome_key) in [(true, "outcome"), (false, "remoteOutcome")] {
        let id = requests
            .insert(
                "alpha",
                Work::HumanInput {
                    submitted: true,
                    local,
                    session: "terminal".into(),
                    finish: crate::terminal::InputFinish::Enter,
                },
                false,
            )
            .unwrap();
        let entry = requests.entry("alpha", &id).unwrap();
        entry.cancel_human_input(&id);
        let receipt = status(&id, entry);
        assert_eq!(receipt["status"], "cancelled");
        assert_eq!(
            receipt["result"],
            json!({"submitted":true,(outcome_key):"unknown"})
        );
    }
}

#[test]
fn direct_access_lists_managed_hosts_and_keeps_operations_with_the_named_owner() {
    let f = Fixture::new();
    let host = Host {
        id: "dev".into(),
        name: "Development".into(),
        address: "127.0.0.1".into(),
        user: "qa".into(),
        ..Default::default()
    };
    f.state.config.lock().unwrap().hosts.push(host.clone());
    let list = || Command::List {
        kind: draft::Resource::Host,
    };
    for (key, name) in [("key-a", "Codex"), ("key-b", "Builder")] {
        assert_eq!(
            run(&f.state, key, Command::Access { name: name.into() }).unwrap()["status"],
            "paired"
        );
        let discovery = run(&f.state, key, list()).unwrap();
        assert_eq!(discovery["status"], "waiting_for_approval");
        assert!(discovery["items"].is_null());
        decide_selected(
            &f.state,
            discovery["operationId"].as_str().unwrap(),
            Decision::Always,
            BTreeSet::from(["dev".into()]),
        )
        .unwrap();
        assert_eq!(run(&f.state, key, list()).unwrap()["items"][0]["id"], "dev");
    }
    assert!(view(&f.state)["pending"].as_array().unwrap().is_empty());
    f.edit(Edit::Preset {
        agent: "key-a".into(),
        preset: Preset::Prompt,
        preview: view(&f.state)["agents"][0]["permissionPreview"]
            .as_str()
            .map(str::to_owned),
    });
    let draft = serde_json::from_value(json!({"hostId":"dev","host":{"name":"Renamed"}})).unwrap();
    let preview = run(&f.state, "key-a", Command::Preview { draft }).unwrap();
    let id = preview["planId"].as_str().unwrap().to_owned();
    assert_eq!(
        run(&f.state, "key-a", Command::Apply { id: id.clone() }).unwrap()["status"],
        "waiting_for_approval"
    );
    assert_eq!(view(&f.state)["pending"][0]["name"], "Codex");
    assert!(run(&f.state, "key-b", Command::Wait { id }).is_err());
    f.edit(Edit::Hosts {
        agent: "key-a".into(),
        ids: BTreeSet::from(["dev".into()]),
        visible: false,
    });
    assert_eq!(run(&f.state, "key-a", list()).unwrap()["items"], json!([]));
    assert_eq!(
        run(&f.state, "key-b", list()).unwrap()["items"][0]["id"],
        "dev"
    );
    f.edit(Edit::Revoke {
        agent: "key-a".into(),
    });
    assert_eq!(
        run(
            &f.state,
            "key-a",
            Command::Access {
                name: "Renamed".into()
            }
        )
        .unwrap()["status"],
        "waiting_for_access"
    );
}

#[test]
fn agent_icons_persist_per_key_and_changes_leave_other_agents_untouched() {
    let f = Fixture::new();
    f.setup();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle r="8" cx="12" cy="12" fill="#a63"/></svg>"##;
    let set = || Command::Icon {
        svg: Some(svg.into()),
    };
    assert!(run(&f.state, "unknown", set()).is_err());
    run(&f.state, "alpha", set()).unwrap();
    assert!(
        serde_json::from_value::<Command>(json!({"op":"icon","owner":"alpha","svg":null})).is_err()
    );
    run(&f.state, "beta", Command::Icon { svg: None }).unwrap();
    let loaded = AppState::isolated(f.state.path.clone());
    let snapshot = view(&loaded);
    assert_eq!(snapshot["agents"][0]["icon"], svg);
    assert!(snapshot["agents"][1]["icon"].is_null());
    run(&loaded, "alpha", Command::Icon { svg: None }).unwrap();
    assert!(view(&loaded)["agents"][0]["icon"].is_null());
}

#[test]
fn permission_groups_commit_once_and_fill_only_missing_host_modes() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let host = f.state.snapshot().hosts[0].id.clone();
    f.grant(&host);
    let caps = BTreeSet::from([Capability::FileRead, Capability::ExecRisk]);
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host.clone(),
        cap: Capability::FileRead,
        mode: Mode::Allow,
    });
    let group = |host: Option<String>, enabled: bool, caps| Edit::Group {
        agent: "alpha".into(),
        host,
        caps,
        enabled,
    };
    let before = view(&f.state)["revision"].as_u64().unwrap();
    f.edit(group(Some(host.clone()), true, caps.clone()));
    let after = view(&f.state);
    assert_eq!(after["revision"], before + 1);
    assert_eq!(after["agents"][0]["hosts"][&host]["fileread"], "allow");
    assert_eq!(after["agents"][0]["hosts"][&host]["execrisk"], "ask");
    let revision = before + 1;
    assert!(edit_policy(
        &f.state,
        revision,
        group(
            Some(host.clone()),
            false,
            BTreeSet::from([Capability::Canvas, Capability::ExecRisk])
        )
    )
    .is_err());
    assert_eq!(view(&f.state), after);
    f.edit(group(Some(host.clone()), false, caps));
    assert_eq!(
        view(&f.state)["agents"][0]["hosts"][&host]["fileread"],
        "deny"
    );
    let global = BTreeSet::from([Capability::Create, Capability::Service]);
    f.edit(group(None, false, global.clone()));
    assert_eq!(view(&f.state)["agents"][0]["create"], "deny");
    f.edit(group(None, true, global));
    assert_eq!(view(&f.state)["agents"][0]["create"], "ask");
}

#[test]
fn between_hosts_requires_both_grants_and_preserves_scoped_receipts() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let create = |name| {
        let plan = f
            .preview(json!({"host":{"name":name,"address":"127.0.0.1","user":"qa"}}))
            .unwrap();
        f.apply(&plan).unwrap()["result"]["hostId"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let source = create("Source");
    let target = create("Target");
    f.grant(&source);
    f.grant(&target);
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::Relay,
        enabled: true,
    });
    let mode = |id: &str, mode| {
        f.edit(Edit::Mode {
            agent: "alpha".into(),
            host: id.into(),
            cap: Capability::Relay,
            mode,
        })
    };
    let transfer = || {
        run(
            &f.state,
            "alpha",
            Command::Relay {
                source_host: source.clone(),
                target_host: target.clone(),
                source: "/build".into(),
                destination: "/staging".into(),
            },
        )
    };
    mode(&source, Mode::Ask);
    assert_eq!(transfer().unwrap_err(), "denied");
    mode(&target, Mode::Ask);
    let id = transfer().unwrap()["operationId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        view(&f.state)["pending"][0]["summary"]["runtime"]["resource"]["source"],
        "/build"
    );
    assert_eq!(view(&f.state)["pending"][0]["canRemember"], false);
    decide(&f.state, &id, Decision::Once).unwrap();
    mode(&source, Mode::Deny);
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id }).unwrap()["status"],
        "denied"
    );
    assert!(transfer().is_err());
    assert!(f.state.files.snapshot().tasks.is_empty());
}

#[test]
fn theme_approval_is_scoped_and_cli_cannot_edit_policy() {
    let f = Fixture::new();
    f.setup();
    let switch = || {
        run(
            &f.state,
            "alpha",
            Command::Theme {
                request: theme::Action::Use { id: "solar".into() },
            },
        )
    };
    assert_eq!(switch().unwrap_err(), "denied");
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::ThemeSwitch,
        enabled: true,
    });
    let id = switch().unwrap()["operationId"]
        .as_str()
        .unwrap()
        .to_owned();
    decide(&f.state, &id, Decision::Always).unwrap();
    let approved = switch().unwrap();
    assert_eq!(approved["status"], "starting");
    assert!(run(
        &f.state,
        "alpha",
        Command::Theme {
            request: theme::Action::Create {
                name: "Solar".into(),
                source: "{}".into()
            }
        }
    )
    .is_err());
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::ThemeSwitch,
        enabled: false,
    });
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::Wait {
                id: approved["operationId"].as_str().unwrap().into()
            }
        )
        .unwrap()["status"],
        "denied"
    );
    for op in [
        "agent_edit",
        "agent_theme_claim",
        "agent_canvas_claim",
        "agent_desktop_finish",
        "agent_decide",
        "agent_respond",
        "set_service_execution",
    ] {
        assert!(serde_json::from_value::<Command>(json!({"op":op})).is_err());
    }
}

#[test]
fn canvas_moves_bind_to_visible_host_and_recheck_automatic_grants() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let created = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = created["result"]["hostId"].as_str().unwrap();
    f.grant(host);
    let request = |owner: &str, x| {
        run(
            &f.state,
            owner,
            Command::Canvas {
                request: canvas::Action::Move {
                    host: host.into(),
                    x,
                    y: -25.0,
                },
            },
        )
    };
    assert!(request("alpha", 10.0).is_err());
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::Canvas,
        enabled: true,
    });
    let set_mode = |mode| {
        f.edit(Edit::General {
            agent: "alpha".into(),
            cap: Capability::Canvas,
            mode,
        })
    };
    set_mode(Mode::Allow);
    assert!(request("beta", 10.0).is_err());
    assert_eq!(
        request("alpha", f64::INFINITY).unwrap_err(),
        "invalid_position"
    );
    let approved = request("alpha", 10.0).unwrap();
    assert_eq!(approved["status"], "starting");
    set_mode(Mode::Ask);
    let id = approved["operationId"].as_str().unwrap().to_owned();
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id }).unwrap()["status"],
        "denied"
    );
    let once = request("alpha", 20.0).unwrap();
    decide(
        &f.state,
        once["operationId"].as_str().unwrap(),
        Decision::Once,
    )
    .unwrap();
    let pending = request("alpha", 20.0).unwrap();
    let id = pending["operationId"].as_str().unwrap();
    let queued = request("alpha", -10.0).unwrap();
    assert_eq!(pending["notify"], true);
    assert!(queued.get("notify").is_none());
    decide(&f.state, id, Decision::Always).unwrap();
    assert!(view(&f.state)["pending"].as_array().unwrap().is_empty());
    assert!(view(&f.state)["canvasQueue"]
        .as_array()
        .unwrap()
        .contains(&queued["operationId"]));
    assert_eq!(request("alpha", 20.0).unwrap()["status"], "starting");
    assert_eq!(request("alpha", 21.0).unwrap()["status"], "starting");
    f.edit(Edit::Hosts {
        agent: "alpha".into(),
        ids: [host.to_owned()].into_iter().collect(),
        visible: false,
    });
    let cards = run(&f.state, "alpha", Command::CanvasList).unwrap();
    assert_eq!(cards["cards"][0]["id"], host);
    assert_eq!(cards["local"], false);
    assert!(cards["cards"][0].get("address").is_none());
    assert!(!f.state.config.lock().unwrap().agent_access.agents["alpha"]
        .hosts
        .contains_key(host));
    assert_eq!(request("alpha", 20.0).unwrap()["status"], "starting");
    set_mode(Mode::Deny);
    assert_eq!(
        run(&f.state, "alpha", Command::CanvasList).unwrap_err(),
        "denied"
    );
    assert!(request("alpha", 20.0).is_err());
}

#[test]
fn service_commands_require_the_owning_hosts_permission_and_preserve_other_actions_and_execution_policy(
) {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let created = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host = created["hostId"].as_str().unwrap();
    let other = f.apply(&f.preview(group()).unwrap()).unwrap()["result"]["hostId"]
        .as_str()
        .unwrap()
        .to_owned();
    let sid = created["serviceId"].as_str().unwrap();
    f.grant(host);
    f.grant(&other);
    let action = |id| json!({"id":id,"label":id,"kind":"custom","command":"uname -s","confirm":true,"timeoutSecs":10,"successCodes":[0]});
    let change = |fields: Value| {
        let mut fields = fields;
        fields["id"] = json!(sid);
        json!({"hostId":host,"service":fields})
    };
    let both = change(json!({"commands":[action("os"),action("info")]}));
    assert_eq!(f.preview(both.clone()).unwrap_err(), "denied");
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::ServiceCommands,
        enabled: true,
    });
    let allow = |id: &str| {
        f.edit(Edit::Mode {
            agent: "alpha".into(),
            host: id.into(),
            cap: Capability::ServiceCommands,
            mode: Mode::Allow,
        })
    };
    allow(&other);
    assert_eq!(f.preview(both.clone()).unwrap_err(), "denied");
    allow(host);
    f.apply(&f.preview(both).unwrap()).unwrap();
    let mut modified = action("os");
    modified["command"] = json!("uname -r");
    f.apply(&f.preview(change(json!({"commands":[modified]}))).unwrap())
        .unwrap();
    let service = || {
        f.state
            .snapshot()
            .services
            .into_iter()
            .find(|s| s.id == sid)
            .unwrap()
    };
    assert_eq!(service().actions[0].command, "uname -r");
    assert_eq!(service().actions[1].id, "info");
    assert!(!service().execution_enabled);
    assert!(f
        .preview(change(json!({"removeCommands":["missing"]})))
        .is_err());
    let remove = f.preview(change(json!({"removeCommands":["os"]}))).unwrap();
    assert_eq!(f.apply(&remove).unwrap()["status"], "waiting_for_approval");
    assert_eq!(view(&f.state)["pending"][0]["risk"], "danger");
    decide(&f.state, &remove, Decision::Once).unwrap();
    assert_eq!(service().actions.len(), 1);
    assert_eq!(service().actions[0].id, "info");
}

#[test]
fn template_creation_uses_command_permissions_and_reviews_the_resolved_actions() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let host = f.apply(&f.preview(group()).unwrap()).unwrap()["result"]["hostId"]
        .as_str()
        .unwrap()
        .to_owned();
    f.grant(&host);
    let draft = json!({"hostId":host,"service":{"template":"dsh","port":13081,"executable":"/opt/test node/bin/dsh"}});
    assert_eq!(f.preview(draft.clone()).unwrap_err(), "denied");
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::ServiceCommands,
        enabled: true,
    });
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host.clone(),
        cap: Capability::ServiceCommands,
        mode: Mode::Ask,
    });
    let preview = run(
        &f.state,
        "alpha",
        Command::Preview {
            draft: serde_json::from_value(draft).unwrap(),
        },
    )
    .unwrap();
    let command = &preview["summary"]["changes"]["service"]["commands"][0]["command"];
    assert_eq!(
        command,
        "'/opt/test node/bin/dsh' '--profile' 'web' '--host' '127.0.0.1' '--port' '13081'"
    );
    let plan = preview["planId"].as_str().unwrap();
    assert_eq!(f.apply(plan).unwrap()["status"], "waiting_for_approval");
    decide(&f.state, plan, Decision::Once).unwrap();
    let snapshot = f.state.snapshot();
    let service = snapshot
        .services
        .iter()
        .find(|s| s.id == preview["result"]["serviceId"])
        .unwrap();
    assert!(!service.execution_enabled);
    assert_eq!(
        service.actions[0]
            .for_execution(service.port)
            .unwrap()
            .command,
        command.as_str().unwrap()
    );
    assert_eq!(service.name, "DeepSeek Harness");
    assert!(service.actions[0].confirm);
    let target = f
        .state
        .snapshot()
        .services
        .into_iter()
        .find(|s| !s.rule_ids.is_empty())
        .unwrap();
    f.state
        .config
        .lock()
        .unwrap()
        .services
        .iter_mut()
        .find(|s| s.id == target.id)
        .unwrap()
        .execution_enabled = true;
    let import =
        |template: &str| json!({"hostId":host,"service":{"id":target.id,"template":template}});
    let make_plan = |template: &str| {
        run(
            &f.state,
            "alpha",
            Command::Preview {
                draft: serde_json::from_value(import(template)).unwrap(),
            },
        )
        .unwrap()
    };
    let first = make_plan("vnc");
    let changes = &first["summary"]["changes"]["service"];
    assert_eq!(
        changes["name"],
        crate::service_templates::catalog::lookup("vnc")
            .unwrap()
            .name
    );
    assert_eq!(changes["previous"]["name"], target.name);
    assert_eq!(changes["previous"]["control"], json!(target.control));
    assert_eq!(changes["control"]["statusProbe"]["mode"], "vncSessions");
    let first = first["planId"].as_str().unwrap();
    assert_eq!(f.apply(first).unwrap()["status"], "waiting_for_approval");
    assert!(decide(&f.state, first, Decision::Always).is_err());
    let accepted = make_plan("vnc");
    let accepted = accepted["planId"].as_str().unwrap();
    f.apply(accepted).unwrap();
    decide(&f.state, accepted, Decision::Once).unwrap();
    let review = make_plan("dsh");
    let changes = &review["summary"]["changes"]["service"];
    assert_eq!(
        changes["previous"]["control"]["statusProbe"]["mode"],
        "vncSessions"
    );
    assert!(changes["control"]["statusProbe"].is_null());
    assert!(changes["commands"][0]["command"]
        .as_str()
        .unwrap()
        .contains("'8888'"));
    let plan = review["planId"].as_str().unwrap();
    f.apply(plan).unwrap();
    decide(&f.state, plan, Decision::Once).unwrap();
    let imported = f
        .state
        .snapshot()
        .services
        .into_iter()
        .find(|s| s.id == target.id)
        .unwrap();
    assert_eq!(imported.rule_ids, target.rule_ids);
    assert_eq!(imported.host_ids, target.host_ids);
    assert_eq!(imported.port, target.port);
    assert!(imported.execution_enabled);
    for preset in crate::service_templates::catalog::all() {
        let mut check = service.clone();
        let template = preset.for_agent(None, None).unwrap();
        check.port = preset.port;
        check.actions = template.actions;
        check.control = template.control;
        check
            .validate()
            .unwrap_or_else(|err| panic!("{}: {err}", preset.id));
    }
}

#[test]
fn local_card_and_rule_endpoints_have_separate_scopes() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let created = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host = created["hostId"].as_str().unwrap();
    f.grant(host);
    let call = |request: Value| {
        run(
            &f.state,
            "alpha",
            serde_json::from_value(json!({"op":"canvas","request":request})).unwrap(),
        )
    };
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::LocalCanvas,
        enabled: true,
    });
    assert_eq!(
        call(json!({"action":"getlocal"})).unwrap()["status"],
        "starting"
    );
    let mut port = json!({"action":"setport","host":host,"rule":created["forwardId"],"end":"local","placement":{"side":"right","offset":0.4}});
    assert_eq!(call(port.clone()).unwrap_err(), "denied");
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::Canvas,
        enabled: true,
    });
    f.edit(Edit::General {
        agent: "alpha".into(),
        cap: Capability::Canvas,
        mode: Mode::Ask,
    });
    let id = call(port.clone()).unwrap()["operationId"]
        .as_str()
        .unwrap()
        .to_owned();
    decide(&f.state, &id, Decision::Always).unwrap();
    assert_eq!(call(port.clone()).unwrap()["status"], "starting");
    port["end"] = json!("host");
    assert_eq!(call(port.clone()).unwrap()["status"], "starting");
    assert_eq!(
        call(json!({"action":"movelocal","x":23,"y":-17})).unwrap()["status"],
        "starting"
    );
    let other = f.apply(&f.preview(group()).unwrap()).unwrap()["result"]["hostId"].clone();
    let reloaded = AppState::isolated(f.state.path.clone());
    let another_card = || {
        serde_json::from_value(
            json!({"op":"canvas","request":{"action":"move","host":other,"x":650,"y":300}}),
        )
        .unwrap()
    };
    assert_eq!(
        run(&reloaded, "alpha", another_card()).unwrap()["status"],
        "starting"
    );
    assert!(run(&reloaded, "beta", another_card()).is_err());
    port["placement"]["offset"] = json!(1.01);
    assert_eq!(call(port.clone()).unwrap_err(), "invalid_position");
    port["rule"] = json!("some-other-forward");
    assert_eq!(call(port).unwrap_err(), "denied");
}

#[test]
fn directory_copy_preview_counts_only_new_subtrees() {
    let current = BTreeSet::from(["/srv/app".into()]);
    for (path, expands) in [
        ("/srv/app", false),
        ("/srv/app/cache", false),
        ("/srv", true),
        ("/srv/application", true),
    ] {
        assert_eq!(
            expands_directories(Some(&current), Some(&BTreeSet::from([path.into()]))),
            expands
        );
    }
}

#[test]
fn copying_ssh_policy_rebinds_directory_scope_and_leaves_canvas_independent() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let create = |name| {
        let mut draft = group();
        draft["host"]["name"] = json!(name);
        f.apply(&f.preview(draft).unwrap()).unwrap()["result"]["hostId"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let source = create("Source");
    let target = create("Target");
    f.grant(&source);
    for cap in [Capability::FileRead, Capability::Canvas] {
        f.edit(Edit::Cap {
            agent: "alpha".into(),
            cap,
            enabled: true,
        });
    }
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: source.clone(),
        cap: Capability::FileRead,
        mode: Mode::Allow,
    });
    f.edit(Edit::Roots {
        agent: "alpha".into(),
        host: source.clone(),
        roots: BTreeSet::from(["/srv/project".into()]),
        write: false,
    });
    f.edit(Edit::General {
        agent: "alpha".into(),
        cap: Capability::Canvas,
        mode: Mode::Deny,
    });
    let copy = |ids| Edit::ApplyToHosts {
        preview: None,
        agent: "alpha".into(),
        host: source.clone(),
        ids,
    };
    let before = view(&f.state);
    let rev = before["revision"].as_u64().unwrap();
    assert!(edit_policy(
        &f.state,
        rev,
        copy(BTreeSet::from([target.clone(), "unknown".into()]))
    )
    .is_err());
    assert_eq!(view(&f.state), before);
    f.edit(copy(BTreeSet::from([target.clone()])));
    let snap = view(&f.state);
    assert_eq!(snap["revision"], rev + 1);
    let a = &snap["agents"][0];
    assert_eq!(
        a["hosts"][&target]["fileread"],
        a["hosts"][&source]["fileread"]
    );
    assert!(a["hosts"][&target].get("host").is_none());
    assert_eq!(a["roots"][&target], json!(["/srv/project"]));
    assert_eq!(a["generalModes"]["canvas"], "deny");
    f.edit(Edit::Hosts {
        agent: "alpha".into(),
        ids: BTreeSet::from([source.clone()]),
        visible: false,
    });
    f.edit(copy(BTreeSet::from([target.clone()])));
    assert!(view(&f.state)["agents"][0]["hosts"].get(&target).is_none());
}

#[test]
fn workspace_configuration_and_per_host_ssh_are_independent() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let create = || {
        f.apply(&f.preview(group()).unwrap()).unwrap()["result"]["hostId"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let first = create();
    let second = create();
    let rename = |id: &str| f.preview(json!({"hostId":id,"host":{"name":"Renamed"}}));
    assert!(rename(&first).is_err());
    f.grant(&first);
    f.edit(Edit::Hosts {
        agent: "alpha".into(),
        ids: BTreeSet::from([first.clone()]),
        visible: false,
    });
    assert!(rename(&first).is_ok());
    assert!(rename(&second).is_err());
    f.edit(Edit::General {
        agent: "alpha".into(),
        cap: Capability::Host,
        mode: Mode::Ask,
    });
    assert!(rename(&second).is_ok());
    let inventory = run(&f.state, "alpha", Command::ConfigList).unwrap();
    assert!(inventory["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["id"] == second && h.get("address").is_none()));
    assert!(inventory["services"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| !s["hostIds"].as_array().unwrap().contains(&json!(second))));

    assert!(view(&f.state)["agents"][0]["hosts"].get(&second).is_none());
    f.edit(Edit::Hosts {
        agent: "alpha".into(),
        ids: BTreeSet::from([first.clone(), second.clone()]),
        visible: true,
    });
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: first.clone(),
        cap: Capability::ExecRisk,
        mode: Mode::Ask,
    });
    let snap = view(&f.state);
    assert_eq!(snap["agents"][0]["hosts"][&first]["execrisk"], "ask");
    assert!(snap["agents"][0]["hosts"][&second]["execrisk"].is_null());
}

#[test]
fn config_styles_are_previewed_persisted_and_patchable_without_touching_routes() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let mut draft = group();
    draft["service"]["name"] = json!("Gitea");
    let plan = run(
        &f.state,
        "alpha",
        serde_json::from_value(json!({"op":"preview","draft":draft})).unwrap(),
    )
    .unwrap();
    let changes = &plan["summary"]["changes"];
    assert_eq!(changes["host"]["appearance"]["icon"]["value"], "server");
    assert_eq!(changes["service"]["appearance"]["icon"]["value"], "gitea");
    assert_eq!(
        changes["forward"]["appearance"],
        changes["service"]["appearance"]
    );
    let ids = f.apply(plan["planId"].as_str().unwrap()).unwrap()["result"].clone();
    let host = ids["hostId"].as_str().unwrap();
    f.grant(host);
    let change = |s: Value, r: Value| json!({"hostId":host,"service":{"id":ids["serviceId"],"appearance":s},"forward":{"id":ids["forwardId"],"appearance":r}});
    let emoji = json!({"kind":"emoji","value":"🐙"});
    let edit = change(json!({"icon":emoji}), json!({"color":"#123456"}));
    f.apply(&f.preview(edit).unwrap()).unwrap();
    let loaded = AppState::isolated(f.state.path.clone()).snapshot();
    assert_eq!(json!(loaded.services[0].icon), emoji);
    assert_eq!(loaded.services[0].color.as_deref(), Some("#67ad98"));
    assert_eq!(json!(loaded.rules[0].icon)["value"], "gitea");
    assert_eq!(loaded.rules[0].color.as_deref(), Some("#123456"));
    assert_eq!(loaded.rules[0].target_port, 8888);
    assert_eq!(
        loaded.services[0].rule_ids,
        [ids["forwardId"].as_str().unwrap()]
    );
    assert!(f
        .preview(change(json!({"color":"red"}), json!({})))
        .is_err());
    assert!(f
        .preview(change(
            json!({}),
            json!({"icon":{"kind":"builtin","value":"unknown"}})
        ))
        .is_err());
    f.apply(
        &f.preview(change(json!({"color":null}), json!({"icon":null})))
            .unwrap(),
    )
    .unwrap();
    let cleared = f.state.snapshot();
    assert!(cleared.rules[0].icon.is_none() && cleared.services[0].color.is_none());
    assert_eq!(cleared.rules[0].color.as_deref(), Some("#123456"));
    assert!(serde_json::from_value::<Draft>(
        json!({"forward":{"id":"f","appearance":{},"remoteCommand":"unsupported"}})
    )
    .is_err());
}

#[test]
fn full_access_requires_current_confirmation_and_only_reuses_reviewed_listeners() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let ids = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host = ids["hostId"].as_str().unwrap();
    let rule = ids["forwardId"].as_str().unwrap();
    let rev = view(&f.state)["revision"].as_u64().unwrap();
    assert_eq!(
        edit_policy(
            &f.state,
            rev,
            Edit::Preset {
                agent: "alpha".into(),
                preset: Preset::Full,
                preview: None
            }
        )
        .unwrap_err(),
        "stale_policy"
    );
    let stale = view(&f.state)["agents"][0]["permissionPreview"]
        .as_str()
        .unwrap()
        .to_owned();
    f.state.config.lock().unwrap().rules[0].bind_address = "0.0.0.0".into();
    let allow = |preview| Edit::Permission {
        agent: "alpha".into(),
        host: None,
        cap: Capability::Delete,
        mode: Some(Mode::Allow),
        preview,
    };
    for token in [None, Some(stale)] {
        assert_eq!(
            edit_policy(&f.state, rev, allow(token)).unwrap_err(),
            "review_required"
        );
    }
    f.preset(Preset::Full);
    let open = || Command::TerminalOpen { host: host.into() };
    let first = run(&f.state, "alpha", open()).unwrap();
    let second = run(&f.state, "alpha", open()).unwrap();
    assert_eq!(first["status"], "starting");
    assert_ne!(first["operationId"], second["operationId"]);
    let start = || Command::ForwardStart {
        id: rule.into(),
        login: None,
    };
    assert_eq!(
        run(&f.state, "alpha", start()).unwrap()["status"],
        "starting"
    );
    run(&f.state, "alpha", Command::ForwardStop { id: rule.into() }).unwrap();
    f.state.config.lock().unwrap().rules[0].target_port += 1;
    let pending = run(&f.state, "alpha", start()).unwrap();
    assert_eq!(pending["status"], "waiting_for_approval");
    let id = pending["operationId"].as_str().unwrap();
    assert_eq!(view(&f.state)["pending"][0]["canRemember"], false);
    assert_eq!(
        decide(&f.state, id, Decision::Always).unwrap_err(),
        "once_required"
    );
    let plan = f
        .preview(json!({"hostId":host,"delete":{"kind":"forward","id":rule}}))
        .unwrap();
    assert_eq!(f.apply(&plan).unwrap()["status"], "completed");
    assert!(f.state.config.lock().unwrap().rules.is_empty());
}

#[test]
fn ssh_policy_modes_replace_individual_rules_only_after_current_confirmation() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let ids = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host = ids["hostId"].as_str().unwrap();
    let rule = ids["forwardId"].as_str().unwrap();
    let list = || Command::List {
        kind: draft::Resource::Host,
    };
    let switch = |unified, preview| Edit::SshPolicyScope {
        agent: "alpha".into(),
        unified,
        preview,
    };
    let preview = || {
        view(&f.state)["agents"][0]["permissionPreview"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let access = |mode| Edit::HostDefault {
        agent: "alpha".into(),
        mode: Some(mode),
    };
    let first = run(&f.state, "alpha", list()).unwrap();
    assert_eq!(first["status"], "waiting_for_approval");
    decide_selected(
        &f.state,
        first["operationId"].as_str().unwrap(),
        Decision::Once,
        [host.into()].into(),
    )
    .unwrap();
    assert_eq!(
        view(&f.state)["agents"][0]["visibility"][host]["explicit"],
        false
    );
    for preset in [Preset::HighRisk, Preset::Full] {
        f.preset(preset);
        assert_eq!(
            run(&f.state, "alpha", list()).unwrap()["items"][0]["id"],
            host
        );
    }
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: [host.into()].into(),
        mode: Some(Mode::Deny),
    });
    let old = preview();
    f.edit(Edit::Permission {
        agent: "alpha".into(),
        host: Some(host.into()),
        cap: Capability::RunLocal,
        mode: Some(Mode::Deny),
        preview: None,
    });
    let rev = view(&f.state)["revision"].as_u64().unwrap();
    for key in [None, Some(old)] {
        assert_eq!(
            edit_policy(&f.state, rev, switch(true, key)).unwrap_err(),
            "stale_policy"
        );
        assert_eq!(run(&f.state, "alpha", list()).unwrap()["items"], json!([]));
    }
    f.edit(switch(true, Some(preview())));
    assert_eq!(
        run(&f.state, "alpha", list()).unwrap()["items"][0]["id"],
        host
    );
    let start = || Command::ForwardStart {
        id: rule.into(),
        login: None,
    };
    assert_eq!(
        run(&f.state, "alpha", start()).unwrap()["status"],
        "starting"
    );
    run(&f.state, "alpha", Command::ForwardStop { id: rule.into() }).unwrap();
    f.edit(Edit::Permission {
        agent: "alpha".into(),
        host: None,
        cap: Capability::RunLocal,
        mode: Some(Mode::Deny),
        preview: None,
    });
    assert_eq!(run(&f.state, "alpha", start()).unwrap_err(), "denied");
    f.edit(access(Mode::Deny));
    assert_eq!(run(&f.state, "alpha", list()).unwrap()["items"], json!([]));
    let cards = run(&f.state, "alpha", Command::CanvasList).unwrap();
    assert_eq!(cards["cards"][0]["id"], host);
    let restored = AppState::isolated(f.state.path.clone());
    assert_eq!(view(&restored)["agents"][0]["unifiedSsh"], true);
    f.edit(access(Mode::Ask));
    let req = run(&f.state, "alpha", list()).unwrap();
    let id = req["operationId"].as_str().unwrap();
    assert_eq!(
        decide_selected(&f.state, id, Decision::Always, [host.into()].into()).unwrap_err(),
        "scope_changed"
    );
    decide_selected(&f.state, id, Decision::Once, [host.into()].into()).unwrap();
    assert_eq!(view(&f.state)["agents"][0]["effectiveHostDefault"], "ask");
    let next_request = run(&f.state, "alpha", list()).unwrap();
    assert_eq!(next_request["status"], "waiting_for_approval");
    decide_selected(
        &f.state,
        next_request["operationId"].as_str().unwrap(),
        Decision::AlwaysAllHosts,
        [host.into()].into(),
    )
    .unwrap();
    assert_eq!(view(&f.state)["agents"][0]["effectiveHostDefault"], "allow");
    assert_eq!(view(&f.state)["agents"][0]["customPreset"], true);
    let loopback_mode = |mode| Edit::Permission {
        agent: "alpha".into(),
        host: None,
        cap: Capability::RunLocal,
        mode: Some(mode),
        preview: None,
    };
    f.edit(loopback_mode(Mode::Ask));
    let next = run(&f.state, "alpha", start()).unwrap();
    assert_eq!(next["status"], "waiting_for_approval");
    assert_eq!(view(&f.state)["pending"][0]["allHosts"], true);
    decide(
        &f.state,
        next["operationId"].as_str().unwrap(),
        Decision::AlwaysAllHosts,
    )
    .unwrap();
    assert_eq!(
        view(&f.state)["agents"][0]["sshDefaults"]["runlocal"],
        "allow"
    );
    run(&f.state, "alpha", Command::ForwardStop { id: rule.into() }).unwrap();
    f.edit(loopback_mode(Mode::Deny));
    f.edit(access(Mode::Ask));
    f.edit(switch(false, None));
    assert_eq!(
        run(&f.state, "alpha", list()).unwrap()["status"],
        "waiting_for_approval"
    );
    let agent = &view(&f.state)["agents"][0];
    assert_eq!(agent["hosts"][host]["runlocal"], "deny");
    assert_eq!(agent["visibility"][host]["mode"], "ask");
}
#[test]
fn host_consent_and_presets_keep_visibility_and_execution_independent() {
    let f = Fixture::new();
    let host = |id: &str| Host {
        id: id.into(),
        name: id.into(),
        address: "127.0.0.1".into(),
        user: "fixture".into(),
        ..Host::default()
    };
    f.state.config.lock().unwrap().hosts = vec![host("dev"), host("ops")];
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let list = || Command::List {
        kind: draft::Resource::Host,
    };
    let ask = run(&f.state, "alpha", list()).unwrap();
    let id = ask["operationId"].as_str().unwrap();
    assert_eq!(ask["status"], "waiting_for_approval");
    assert!(ask["items"].is_null());
    let call = || Command::Exec {
        host: "dev".into(),
        argv: vec!["true".into()],
    };
    let first = run(&f.state, "alpha", call()).unwrap();
    assert_eq!(first["status"], "waiting_for_approval");
    let pending = view(&f.state);
    let scope = pending["pending"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == first["operationId"])
        .unwrap();
    assert_eq!(scope["kind"], "hosts");
    assert_eq!(scope["operationCapability"], "execrisk");
    assert!(first["result"].is_null());
    run(
        &f.state,
        "alpha",
        Command::Cancel {
            id: first["operationId"].as_str().unwrap().into(),
        },
    )
    .unwrap();
    assert!(decide_selected(
        &f.state,
        id,
        Decision::Always,
        BTreeSet::from(["missing".into()])
    )
    .is_err());
    decide_selected(&f.state, id, Decision::Once, BTreeSet::from(["dev".into()])).unwrap();
    let response = run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap();
    assert_eq!(response["result"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(response["result"]["items"][0]["id"], "dev");
    let visible = run(&f.state, "alpha", list()).unwrap();
    assert_eq!(visible["status"], "ok");
    assert_eq!(visible["items"][0]["id"], "dev");
    let pending = run(&f.state, "alpha", Command::HostRequest).unwrap();
    assert_eq!(pending["status"], "waiting_for_approval");
    let id2 = pending["operationId"].as_str().unwrap();
    decide_selected(
        &f.state,
        id2,
        Decision::Always,
        BTreeSet::from(["dev".into()]),
    )
    .unwrap();
    assert_eq!(
        run(&f.state, "alpha", list()).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let request = run(&f.state, "alpha", call()).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    let exec_id = request["operationId"].as_str().unwrap();
    decide(&f.state, exec_id, Decision::Deny).unwrap();
    assert_eq!(
        run(&f.state, "alpha", call()).unwrap()["status"],
        "waiting_for_approval"
    );
    f.preset(Preset::Full);
    assert_eq!(
        run(&f.state, "alpha", call()).unwrap()["status"],
        "waiting_for_approval"
    );
    let root = || Command::TaskOpenDirectory {
        options: Default::default(),
        host: "dev".into(),
        root: "/srv/app".into(),
    };
    let open = run(&f.state, "alpha", root()).unwrap();
    assert_eq!(open["status"], "waiting_for_approval");
    decide(
        &f.state,
        open["operationId"].as_str().unwrap(),
        Decision::Always,
    )
    .unwrap();
    assert_eq!(
        run(&f.state, "alpha", root()).unwrap()["status"],
        "starting"
    );
    f.preset(Preset::ReadOnly);
    assert!(run(&f.state, "alpha", root()).is_err());
    let read = || Command::File {
        host: "dev".into(),
        path: "/srv/app/readme".into(),
        kind: remote::FileOp::Read,
        offset: 0,
    };
    assert_eq!(
        run(&f.state, "alpha", read()).unwrap()["status"],
        "starting"
    );
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from(["dev".into()]),
        mode: Some(Mode::Deny),
    });
    assert!(run(&f.state, "alpha", read()).is_err());
    assert!(
        run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap()["result"]["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let request = run(&f.state, "alpha", Command::HostRequest).unwrap();
    decide_selected(
        &f.state,
        request["operationId"].as_str().unwrap(),
        Decision::Deny,
        BTreeSet::from(["ops".into()]),
    )
    .unwrap();
    assert_eq!(run(&f.state, "alpha", list()).unwrap()["items"], json!([]));
}

#[test]
fn approval_modes_gate_forwarding_and_persist_the_host_setting() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    f.preset(Preset::Prompt);
    let plan = f.preview(group()).unwrap();
    assert_eq!(f.apply(&plan).unwrap()["status"], "waiting_for_approval");
    decide(&f.state, &plan, Decision::Once).unwrap();
    let snapshot = f.state.snapshot();
    let host = snapshot.hosts[0].id.clone();
    let rule = snapshot.rules[0].id.clone();
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from([host.clone()]),
        mode: Some(Mode::Allow),
    });
    let call = || Command::ForwardStart {
        id: rule.clone(),
        login: None,
    };
    let once = run(&f.state, "alpha", call()).unwrap();
    decide(
        &f.state,
        once["operationId"].as_str().unwrap(),
        Decision::Once,
    )
    .unwrap();
    run(&f.state, "alpha", Command::ForwardStop { id: rule.clone() }).unwrap();
    let next = run(&f.state, "alpha", call()).unwrap();
    assert_eq!(next["status"], "waiting_for_approval");
    decide(
        &f.state,
        next["operationId"].as_str().unwrap(),
        Decision::Always,
    )
    .unwrap();
    run(&f.state, "alpha", Command::ForwardStop { id: rule.clone() }).unwrap();
    assert_eq!(
        run(&f.state, "alpha", call()).unwrap()["status"],
        "starting"
    );
    run(&f.state, "alpha", Command::ForwardStop { id: rule.clone() }).unwrap();
    f.edit(Edit::Permission {
        agent: "alpha".into(),
        host: Some(host.clone()),
        cap: Capability::RunLocal,
        mode: Some(Mode::Deny),
        preview: None,
    });
    assert!(run(&f.state, "alpha", call()).is_err());
    let snap = view(&f.state);
    assert_eq!(snap["agents"][0]["customPreset"], true);
    assert_eq!(
        edit_policy(
            &f.state,
            snap["revision"].as_u64().unwrap(),
            Edit::Preset {
                agent: "alpha".into(),
                preset: Preset::HighRisk,
                preview: None
            }
        )
        .unwrap_err(),
        "stale_policy"
    );
    assert!(run(&f.state, "alpha", call()).is_err());
    f.preset(Preset::HighRisk);
    assert_eq!(view(&f.state)["agents"][0]["customPreset"], false);
    assert_eq!(
        run(&f.state, "alpha", call()).unwrap()["status"],
        "starting"
    );
}

#[test]
fn preset_automatic_forwarding_rechecks_the_effective_jump_route() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let plan = f.preview(group()).unwrap();
    assert_eq!(f.apply(&plan).unwrap()["status"], "completed");
    let (host, rule) = {
        let mut c = f.state.config.lock().unwrap();
        let mut jump = c.hosts[0].clone();
        jump.id = "jump".into();
        c.hosts[0].proxy_jump = Some(jump.id.clone());
        c.hosts.push(jump);
        (c.hosts[0].id.clone(), c.rules[0].id.clone())
    };
    f.preset(Preset::HighRisk);
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from([host]),
        mode: Some(Mode::Allow),
    });
    let start = || Command::ForwardStart {
        id: rule.clone(),
        login: None,
    };
    let ready = run(&f.state, "alpha", start()).unwrap();
    assert_eq!(ready["status"], "starting");
    f.state.config.lock().unwrap().hosts[1].port += 1;
    assert_eq!(
        run(&f.state, "alpha", start()).unwrap()["status"],
        "waiting_for_approval"
    );
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::Wait {
                id: ready["operationId"].as_str().unwrap().into()
            }
        )
        .unwrap()["status"],
        "denied"
    );
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from(["jump".into()]),
        mode: Some(Mode::Deny),
    });
    assert_eq!(run(&f.state, "alpha", start()).unwrap_err(), "denied");
    let cards = run(&f.state, "alpha", Command::CanvasList).unwrap();
    assert!(cards["cards"]
        .as_array()
        .unwrap()
        .iter()
        .any(|card| card["id"] == "jump"));
}

#[test]
fn full_access_requires_approval_for_transfers_outside_saved_directories() {
    let f = Fixture::new();
    let host = Host {
        id: "dev".into(),
        name: "Development".into(),
        address: "127.0.0.1".into(),
        user: "fixture".into(),
        ..Host::default()
    };
    f.state.config.lock().unwrap().hosts.push(host.clone());
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    f.preset(Preset::Full);
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from(["dev".into()]),
        mode: Some(Mode::Allow),
    });
    let upload = |remote: &str| Command::Transfer {
        host: host.id.clone(),
        direction: remote::Direction::Upload,
        local: f
            ._temp
            .path()
            .canonicalize()
            .unwrap()
            .join("fixture.txt")
            .to_string_lossy()
            .into_owned(),
        remote: remote.into(),
    };
    assert_eq!(
        run(&f.state, "alpha", upload("/srv/app")).unwrap()["status"],
        "waiting_for_approval"
    );
    f.edit(Edit::WorkspaceDirectory {
        agent: "alpha".into(),
        host: host.id.clone(),
        path: "/srv/app".into(),
        route: Some(read_route(std::slice::from_ref(&host), &host).unwrap()),
    });
    assert_eq!(
        run(&f.state, "alpha", upload("/srv/app")).unwrap()["status"],
        "waiting_for_approval"
    );
    let edit_directory = |add| Edit::LocalDirectories {
        agent: "alpha".into(),
        paths: vec![f._temp.path().canonicalize().unwrap()],
        add,
    };
    f.edit(edit_directory(true));
    assert_eq!(
        run(&f.state, "alpha", upload("/srv/app")).unwrap()["status"],
        "starting"
    );
    assert_eq!(
        run(&f.state, "alpha", upload("/srv/elsewhere")).unwrap()["status"],
        "waiting_for_approval"
    );
    let download = || Command::Transfer {
        host: host.id.clone(),
        direction: remote::Direction::Download,
        local: f
            ._temp
            .path()
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
            .into(),
        remote: "/srv/app/file".into(),
    };
    let active = run(&f.state, "alpha", download()).unwrap();
    assert_eq!(active["status"], "starting");
    f.edit(edit_directory(false));
    assert_eq!(
        run(&f.state, "alpha", upload("/srv/app")).unwrap()["status"],
        "waiting_for_approval"
    );
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::Wait {
                id: active["operationId"].as_str().unwrap().into()
            }
        )
        .unwrap()["status"],
        "denied"
    );
    assert_eq!(
        run(&f.state, "alpha", download()).unwrap()["status"],
        "waiting_for_approval"
    );
}

#[test]
fn routine_host_approval_covers_one_loopback_forward_and_its_service() {
    for preset in [Preset::HighRisk, Preset::Full] {
        check_loopback_flow(preset);
    }
}

fn check_loopback_flow(preset: Preset) {
    let f = Fixture::new();
    for owner in ["alpha", "beta"] {
        run(&f.state, owner, Command::Access { name: owner.into() }).unwrap();
    }
    let plan = f.preview(group()).unwrap();
    assert_eq!(f.apply(&plan).unwrap()["status"], "completed");
    let (host, rule) = {
        let mut cfg = f.state.config.lock().unwrap();
        let rule = cfg.rules[0].clone();
        cfg.rules.push(Rule {
            id: "other".into(),
            ..rule.clone()
        });
        cfg.rules.push(Rule {
            id: "external".into(),
            bind_address: "0.0.0.0".into(),
            ..rule.clone()
        });
        cfg.rules.push(Rule {
            id: "remote".into(),
            kind: crate::model::ForwardKind::R,
            bind_port: 4888,
            ..rule.clone()
        });
        (cfg.hosts[0].clone(), rule)
    };
    f.preset(preset);
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: [host.id.clone()].into(),
        mode: Some(Mode::Ask),
    });
    let start = |id: &str| Command::ForwardStart {
        id: id.into(),
        login: None,
    };
    let open = || Command::OpenService {
        vnc: false,
        service: None,
        forward: Some(rule.id.clone()),
        browser: None,
    };
    let request = run(&f.state, "alpha", Command::HostRequest).unwrap();
    decide_selected(
        &f.state,
        request["operationId"].as_str().unwrap(),
        Decision::Once,
        BTreeSet::from([host.id.clone()]),
    )
    .unwrap();
    let forwards = || Command::List {
        kind: draft::Resource::Forward,
    };
    assert_eq!(
        run(&f.state, "alpha", forwards()).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(
        run(&f.state, "beta", forwards()).unwrap()["items"],
        json!([])
    );
    let external = run(&f.state, "alpha", start("external")).unwrap();
    assert_eq!(external["status"], "waiting_for_approval");
    let external_id = external["operationId"].as_str().unwrap();
    let pending = view(&f.state)["pending"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == external_id)
        .unwrap()
        .clone();
    assert_eq!(
        pending["summary"]["runtime"]["resource"]["externalListener"],
        true
    );
    assert_eq!(
        decide(&f.state, external_id, Decision::Always).unwrap_err(),
        "once_required"
    );
    let remote = run(&f.state, "alpha", start("remote")).unwrap();
    assert_eq!(remote["status"], "waiting_for_approval");
    assert_eq!(
        decide(
            &f.state,
            remote["operationId"].as_str().unwrap(),
            Decision::Always
        )
        .unwrap_err(),
        "once_required"
    );

    let started = run(&f.state, "alpha", start(&rule.id)).unwrap();
    assert_eq!(started["status"], "starting");
    assert_eq!(
        run(&f.state, "alpha", start("other")).unwrap()["status"],
        "waiting_for_approval"
    );
    let id = started["operationId"].as_str().unwrap();
    {
        let mut requests = f.state.agent_requests.lock().unwrap();
        let Work::Remote(job) = &mut requests.entry("alpha", id).unwrap().work else {
            panic!("expected live forward");
        };
        job.mark_listening("fixture");
    }
    f.state
        .runtime_rules
        .lock()
        .unwrap()
        .insert(rule.id.clone(), rule.clone());
    let listen = |run: &str| {
        f.state
            .generations
            .lock()
            .unwrap()
            .insert(rule.id.clone(), run.into());
        f.state.runtimes.lock().unwrap().insert(
            rule.id.clone(),
            crate::model::Runtime {
                rule_id: rule.id.clone(),
                run_id: run.into(),
                status: "listening".into(),
                host_snapshot: Some(host.clone()),
                bound_port: Some(43917),
                ..Default::default()
            },
        );
    };
    listen("agent:other:run");
    assert_eq!(
        run(&f.state, "alpha", open()).unwrap()["status"],
        "waiting_for_approval"
    );
    listen("agent:fixture:run");
    assert_eq!(
        run(&f.state, "alpha", forwards()).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let opened = run(&f.state, "alpha", open()).unwrap();
    assert_eq!(opened["status"], "starting");
    let outsider = run(&f.state, "beta", open()).unwrap();
    assert_eq!(outsider["status"], "waiting_for_approval");
    assert!(outsider["result"].is_null());
    run(
        &f.state,
        "alpha",
        Command::Cancel {
            id: opened["operationId"].as_str().unwrap().into(),
        },
    )
    .unwrap();
    assert_eq!(
        run(&f.state, "alpha", open()).unwrap()["status"],
        "waiting_for_approval"
    );
    let persist = run(&f.state, "alpha", Command::HostRequest).unwrap();
    decide_selected(
        &f.state,
        persist["operationId"].as_str().unwrap(),
        Decision::Always,
        BTreeSet::from([host.id.clone()]),
    )
    .unwrap();
    let next = run(&f.state, "alpha", start("other")).unwrap();
    assert_eq!(next["status"], "starting");
    assert_eq!(
        run(&f.state, "alpha", open()).unwrap()["status"],
        "starting"
    );
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::ForwardStatus {
                id: rule.id.clone()
            }
        )
        .unwrap()["phase"],
        "listening"
    );
    let limited = run(
        &f.state,
        "beta",
        Command::ForwardStatus {
            id: rule.id.clone(),
        },
    )
    .unwrap();
    assert_eq!(limited["status"], "waiting_for_approval");
    assert!(limited["phase"].is_null());
}

#[test]
fn first_forward_start_resumes_the_same_operation_after_scope_approval() {
    for decision in [Decision::Once, Decision::Always] {
        let f = Fixture::new();
        run(
            &f.state,
            "alpha",
            Command::Access {
                name: "Builder".into(),
            },
        )
        .unwrap();
        let plan = f.preview(group()).unwrap();
        f.apply(&plan).unwrap();
        let (rule, host) = {
            let cfg = f.state.config.lock().unwrap();
            (cfg.rules[0].id.clone(), cfg.hosts[0].id.clone())
        };
        let start = || Command::ForwardStart {
            id: rule.clone(),
            login: None,
        };
        let request = run(&f.state, "alpha", start()).unwrap();
        assert_eq!(request["status"], "waiting_for_approval");
        let id = request["operationId"].as_str().unwrap();
        assert_eq!(run(&f.state, "alpha", start()).unwrap()["operationId"], id);
        let view = view(&f.state);
        assert_eq!(view["pending"].as_array().unwrap().len(), 1);
        assert_eq!(view["pending"][0]["kind"], "hosts");
        assert_eq!(view["pending"][0]["candidates"][0]["id"], host);
        assert!(view["pending"][0]["forwardName"].is_string());
        decide_selected(&f.state, id, decision, BTreeSet::from([host])).unwrap();
        let result = run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap();
        assert_eq!(result["status"], "starting");
        assert_eq!(result["operationId"], id);
    }
}

#[test]
#[cfg(windows)]
fn local_policy_rejects_paths_the_windows_runtime_cannot_use() {
    let f = Fixture::new();
    f.setup();
    let snapshot = view(&f.state);
    let preview = snapshot["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"] == "alpha")
        .unwrap()["permissionPreview"]
        .as_str()
        .unwrap()
        .to_owned();
    let revision = snapshot["revision"].as_u64().unwrap();
    let set_command = |program: &str| Edit::LocalFixedCommand {
        agent: "alpha".into(),
        argv: vec![program.into(), "argument".into()],
        add: true,
        preview: Some(preview.clone()),
    };
    assert_eq!(
        edit_policy(&f.state, revision, set_command(r"C:\Tools\build.cmd")),
        Err("invalid_command".into())
    );
    for path in [r"\\example.invalid\share", r"C:relative"] {
        let add = Edit::LocalDirectories {
            agent: "alpha".into(),
            paths: vec![path.into()],
            add: true,
        };
        assert_eq!(
            edit_policy(&f.state, revision, add),
            Err("invalid_directory".into())
        );
    }
    f.edit(set_command(r"C:\Program Files\Example\build.EXE"));
    f.edit(Edit::LocalDirectories {
        agent: "alpha".into(),
        paths: vec![f._temp.path().to_owned()],
        add: true,
    });
}

#[test]
fn runtime_operations_request_only_their_hosts_and_require_both_relay_endpoints() {
    let f = Fixture::new();
    let local = f._temp.path().join("transfer-fixture");
    std::fs::create_dir(&local).unwrap();
    let local = local.canonicalize().unwrap().to_str().unwrap().to_owned();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    for id in ["source", "target"] {
        f.state.config.lock().unwrap().hosts.push(Host {
            id: id.into(),
            name: id.into(),
            address: "127.0.0.1".into(),
            user: "fixture".into(),
            ..Host::default()
        });
    }
    let relay = || Command::Relay {
        source_host: "source".into(),
        source: "/srv/files/a".into(),
        target_host: "target".into(),
        destination: "/srv/files".into(),
    };
    let actions = [
        (
            "terminalsend",
            Command::TerminalOpen {
                host: "source".into(),
            },
        ),
        (
            "fileread",
            Command::File {
                host: "source".into(),
                path: "/srv/files/a".into(),
                kind: remote::FileOp::Read,
                offset: 0,
            },
        ),
        (
            "filewrite",
            Command::Write {
                host: "source".into(),
                path: "/srv/files/a".into(),
                data: "YQ==".into(),
                expected: None,
            },
        ),
        (
            "upload",
            Command::Transfer {
                host: "source".into(),
                direction: remote::Direction::Upload,
                remote: "/srv/files".into(),
                local: local.clone(),
            },
        ),
        (
            "download",
            Command::Transfer {
                host: "source".into(),
                direction: remote::Direction::Download,
                remote: "/srv/files/a".into(),
                local,
            },
        ),
        ("relay", relay()),
    ];
    for (cap, cmd) in actions {
        let response = run(&f.state, "alpha", cmd).unwrap();
        let id = response["operationId"].as_str().unwrap();
        assert_eq!(response["status"], "waiting_for_approval", "{cap}");
        assert!(response["result"].is_null());
        let snap = view(&f.state);
        let review = &snap["pending"][0];
        assert_eq!(review["operationCapability"], cap);
        assert_eq!(review["fixedHosts"], true);
        let selected: Vec<_> = review["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["id"].as_str().unwrap())
            .collect();
        if cap == "relay" {
            assert_eq!(selected, ["source", "target"]);
            assert_eq!(
                decide_selected(
                    &f.state,
                    id,
                    Decision::Always,
                    BTreeSet::from(["source".into()])
                )
                .unwrap_err(),
                "select_hosts"
            );
        } else {
            assert_eq!(selected, ["source"]);
        }
        run(&f.state, "alpha", Command::Cancel { id: id.into() }).unwrap();
        assert!(f.state.config.lock().unwrap().agent_access.agents["alpha"]
            .hosts
            .is_empty());
    }
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from(["target".into()]),
        mode: Some(Mode::Deny),
    });
    f.state.config.lock().unwrap().hosts[1].user = "other".into();
    assert_eq!(run(&f.state, "alpha", relay()).unwrap_err(), "denied");
    let request = run(&f.state, "alpha", Command::HostRequest).unwrap();
    let pending = view(&f.state);
    assert_eq!(
        pending["pending"][0]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(pending["pending"][0]["candidates"][0]["id"], "source");
    assert_eq!(pending["pending"][0]["id"], request["operationId"]);
}

#[test]
fn forward_status_review_is_bound_to_the_rule_and_only_returns_its_live_state() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let result = f.apply(&f.preview(group()).unwrap()).unwrap();
    let rule = result["result"]["forwardId"].as_str().unwrap();
    let host = result["result"]["hostId"].as_str().unwrap();
    let ask = || {
        run(
            &f.state,
            "alpha",
            Command::ForwardStatus { id: rule.into() },
        )
        .unwrap()
    };
    let changed = ask();
    let id = changed["operationId"].as_str().unwrap();
    assert_eq!(changed["status"], "waiting_for_approval");
    assert!(changed["phase"].is_null());
    f.state.config.lock().unwrap().rules[0].bind_port = 12001;
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap()["code"],
        "scope_changed"
    );
    let approved = ask();
    let id = approved["operationId"].as_str().unwrap();
    decide_selected(&f.state, id, Decision::Once, BTreeSet::from([host.into()])).unwrap();
    let wait = || run(&f.state, "alpha", Command::Wait { id: id.into() });
    assert_eq!(wait().unwrap()["result"]["phase"], "stopped");
    f.state.config.lock().unwrap().rules[0].bind_port = 12002;
    assert_eq!(wait().unwrap_err(), "scope_changed");
}

#[test]
fn direct_database_launch_uses_saved_protocol_and_host_approval() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let seed = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host = seed["hostId"].as_str().unwrap();
    let service = seed["serviceId"].as_str().unwrap();
    f.grant(host);
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::OpenService,
        enabled: true,
    });
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host.into(),
        cap: Capability::OpenService,
        mode: Mode::Ask,
    });
    let plan = f
        .preview(json!({"hostId":host,"service":{"id":service,"directProtocol":"postgresql"}}))
        .unwrap();
    f.apply(&plan).unwrap();
    let command = || Command::ServiceOpenDirect {
        login: None,
        id: service.into(),
        host: host.into(),
    };
    assert_eq!(run(&f.state, "beta", command()).unwrap_err(), "denied");
    let pending = run(&f.state, "alpha", command()).unwrap();
    assert_eq!(pending["status"], "waiting_for_approval");
    assert_eq!(
        view(&f.state)["pending"][0]["summary"]["runtime"]["resource"]["serviceUrl"],
        "postgresql://127.0.0.1:8888/"
    );
}

#[test]
fn reviewed_service_ports_and_forward_recovery_commit_atomically() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let resources = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host = resources["hostId"].as_str().unwrap();
    let service = resources["serviceId"].as_str().unwrap();
    let forward = resources["forwardId"].as_str().unwrap();
    f.grant(host);
    f.edit(Edit::Cap {
        agent: "alpha".into(),
        cap: Capability::ServiceCommands,
        enabled: true,
    });
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host.into(),
        cap: Capability::ServiceCommands,
        mode: Mode::Allow,
    });
    let plan = f.preview(json!({
        "hostId":host,
        "service":{"id":service,"port":8891,"loginId":null,"control":{
            "statusProbe":null,"healthProbe":{"command":"fixture-health","readyCodes":[0],
            "notReadyCodes":[1],"repeatable":false,"timeoutSecs":2,"intervalSecs":2,"budgetSecs":5},
            "startActionId":null,"checkAfterActions":false,"ttlSecs":60
        }},
        "forward":{"id":forward,"autoConnect":true,"reconnect":{
            "enabled":true,"maxAttempts":3,"initialDelaySecs":2,"maxDelaySecs":15
        }}
    })).unwrap();
    assert_eq!(f.apply(&plan).unwrap()["status"], "waiting_for_approval");
    let review = &view(&f.state)["pending"][0];
    assert_eq!(review["canRemember"], false);
    assert_eq!(
        review["summary"]["desktopReview"]["ports"]["forwards"][0]["to"],
        8891
    );
    assert_eq!(f.state.snapshot().rules[0].target_port, 8888);
    decide(&f.state, &plan, Decision::Once).unwrap();
    let snapshot = f.state.snapshot();
    assert_eq!(snapshot.rules[0].target_port, 8891);
    assert_eq!(snapshot.services[0].port, Some(8891));
    assert_eq!(snapshot.rules[0].reconnect.max_attempts, 3);
    assert!(snapshot.rules[0].auto_connect);
    assert_eq!(
        snapshot.services[0]
            .control
            .health_probe
            .as_ref()
            .unwrap()
            .command,
        "fixture-health"
    );
}

#[test]
fn protocol_only_drafts_preserve_the_forward_and_explain_its_open_button() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let seed = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host_id = seed["hostId"].as_str().unwrap();
    let service_id = seed["serviceId"].as_str().unwrap();
    let forward_id = seed["forwardId"].as_str().unwrap();
    f.grant(host_id);
    f.edit(Edit::Mode {
        agent: "alpha".into(),
        host: host_id.into(),
        cap: Capability::Forward,
        mode: Mode::Ask,
    });
    let (host, before) = {
        let config = f.state.config.lock().unwrap();
        (config.hosts[0].clone(), config.rules[0].clone())
    };
    let status = || {
        run(
            &f.state,
            "alpha",
            Command::ForwardStatus {
                id: forward_id.into(),
            },
        )
        .unwrap()
    };
    let preview = |draft| {
        run(
            &f.state,
            "alpha",
            Command::Preview {
                draft: serde_json::from_value(draft).unwrap(),
            },
        )
        .unwrap()
    };
    let apply_preview = |preview: &Value| {
        let plan = preview["planId"].as_str().unwrap();
        assert_eq!(f.apply(plan).unwrap()["status"], "waiting_for_approval");
        decide(&f.state, plan, Decision::Once).unwrap();
    };
    assert_eq!(status()["openServiceButton"]["visible"], false);
    assert_eq!(
        status()["openServiceButton"]["reason"],
        "service_protocol_required"
    );
    let change = preview(json!({
        "hostId":host_id,
        "service":{"id":service_id,"directProtocol":"https"},
        "forward":{"id":forward_id,"serviceProtocol":"http"}
    }));
    assert_eq!(
        change["summary"]["protocolChanges"],
        json!({
            "service":{"from":null,"to":"https"}, "forward":{"from":null,"to":"http"}
        })
    );
    assert_eq!(status()["openServiceButton"]["visible"], false);
    apply_preview(&change);
    assert_eq!(status()["serviceProtocol"], "http");
    assert_eq!(status()["openServiceButton"]["visible"], true);
    assert_eq!(
        status()["openServiceButton"]["reason"],
        "forward_not_listening"
    );
    let saved = f.state.snapshot();
    assert!(before.same_connection(&saved.rules[0]));
    assert_eq!(
        saved.services[0].direct_protocol,
        Some(crate::service::DirectProtocol::Https)
    );
    assert_eq!(saved.services[0].rule_ids, [forward_id]);

    f.state
        .runtime_rules
        .lock()
        .unwrap()
        .insert(forward_id.into(), before);
    f.state.runtimes.lock().unwrap().insert(
        forward_id.into(),
        crate::model::Runtime {
            rule_id: forward_id.into(),
            status: "listening".into(),
            host_snapshot: Some(host),
            bound_port: Some(48317),
            ..Default::default()
        },
    );
    assert_eq!(status()["openServiceButton"]["enabled"], true);
    assert_eq!(status()["port"], 48317);
    f.state.config.lock().unwrap().rules[0].target_port = 8889;
    assert_eq!(
        status()["openServiceButton"]["reason"],
        "forward_reconnect_required"
    );
    let clear = preview(json!({
        "hostId":host_id,
        "service":{"id":service_id,"directProtocol":null},
        "forward":{"id":forward_id,"serviceProtocol":null}
    }));
    assert_eq!(
        clear["summary"]["protocolChanges"]["forward"],
        json!({"from":"http","to":null})
    );
    apply_preview(&clear);
    assert_eq!(status()["openServiceButton"]["visible"], false);
    assert_eq!(f.state.snapshot().services[0].direct_protocol, None);
}

#[test]
fn forward_protocol_can_be_set_at_creation_and_only_on_fixed_routes() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let mut initial = group();
    initial["forward"]["serviceProtocol"] = json!("vnc");
    let seed = f.apply(&f.preview(initial).unwrap()).unwrap()["result"].clone();
    assert_eq!(seed["serviceProtocol"], "vnc");
    let host = seed["hostId"].as_str().unwrap();
    f.grant(host);
    let route = json!({"name":"SOCKS","kind":"D","bindAddress":"127.0.0.1","bindPort":1080});
    let dynamic = f
        .apply(&f.preview(json!({"hostId":host,"forward":route})).unwrap())
        .unwrap();
    let id = dynamic["result"]["forwardId"].as_str().unwrap();
    let status = run(&f.state, "alpha", Command::ForwardStatus { id: id.into() }).unwrap();
    assert_eq!(
        status["openServiceButton"]["reason"],
        "proxy_browser_required"
    );
    assert_eq!(
        f.preview(json!({"hostId":host,"forward":{"id":id,"serviceProtocol":"https"}}))
            .unwrap_err(),
        "fixed_forward_required"
    );
    assert_eq!(
        f.preview(json!({"hostId":host,"forward":{"id":id}}))
            .unwrap_err(),
        "invalid_draft"
    );
    assert!(serde_json::from_value::<Draft>(
        json!({"hostId":host,"forward":{"id":id,"serviceProtocol":"redis"}})
    )
    .is_err());
}

#[test]
fn inventory_settings_control_reads_independently_of_edits_and_ssh_logins() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let resource = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = resource["result"]["hostId"].as_str().unwrap();
    f.preset(Preset::ReadOnly);
    let set = |inventory, mode| {
        f.edit(Edit::InventoryMode {
            agent: "alpha".into(),
            inventory,
            mode: Some(mode),
        })
    };
    let get = || Command::Canvas {
        request: canvas::Action::Get { host: host.into() },
    };
    let move_card = || Command::Canvas {
        request: canvas::Action::Move {
            host: host.into(),
            x: 10.,
            y: 20.,
        },
    };
    set(permissions::Inventory::ConfigInventory, Mode::Allow);
    assert_eq!(
        run(&f.state, "alpha", Command::ConfigList).unwrap()["hosts"][0]["id"],
        host
    );
    assert!(f
        .preview(json!({"hostId":host,"host":{"name":"Renamed"}}))
        .is_err());
    set(permissions::Inventory::CanvasInventory, Mode::Ask);
    let capabilities = run(
        &f.state,
        "alpha",
        Command::Capabilities {
            host: None,
            login: None,
        },
    )
    .unwrap();
    assert_eq!(capabilities["software"]["configInventory"], "allow");
    assert_eq!(capabilities["software"]["canvasInventory"], "ask");
    let read = run(&f.state, "alpha", get()).unwrap();
    assert_eq!(read["status"], "waiting_for_approval");
    let id = read["operationId"].as_str().unwrap();
    f.state.config.lock().unwrap().hosts[0].user = "another".into();
    decide(&f.state, id, Decision::Always).unwrap();
    assert_eq!(run(&f.state, "alpha", get()).unwrap()["status"], "starting");
    assert_eq!(
        run(&f.state, "alpha", Command::CanvasList).unwrap()["cards"][0]["id"],
        host
    );
    assert_eq!(run(&f.state, "alpha", move_card()).unwrap_err(), "denied");
    f.state
        .agent_requests
        .lock()
        .unwrap()
        .entries
        .get_mut(id)
        .unwrap()
        .finish(json!({"status":"completed","operationId":id,"result":{"x":10,"y":20}}));
    set(permissions::Inventory::CanvasInventory, Mode::Deny);
    assert_eq!(
        run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap()["status"],
        "denied"
    );
    assert_eq!(run(&f.state, "alpha", get()).unwrap_err(), "denied");
    assert_eq!(
        run(&f.state, "alpha", Command::CanvasList).unwrap_err(),
        "denied"
    );
    f.preset(Preset::Full);
    assert_eq!(
        run(&f.state, "alpha", move_card()).unwrap()["status"],
        "starting"
    );
    assert_eq!(run(&f.state, "alpha", get()).unwrap()["status"], "starting");
}

#[test]
fn prompt_preset_reviews_a_directory_and_route_together_and_keeps_host_visibility_separate() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let resource = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = resource["result"]["hostId"].as_str().unwrap();
    f.preset(Preset::Prompt);
    let open = || Command::TaskOpenDirectory {
        host: host.into(),
        root: "/srv/project".into(),
        options: Default::default(),
    };
    let request = run(&f.state, "alpha", open()).unwrap();
    let snap = view(&f.state);
    let pending = &snap["pending"][0];
    assert_eq!(pending["summary"]["runtime"]["cap"], "develop");
    assert_eq!(pending["summary"]["target"]["user"], "qa");
    decide(
        &f.state,
        request["operationId"].as_str().unwrap(),
        Decision::Always,
    )
    .unwrap();
    assert_eq!(
        run(&f.state, "alpha", open()).unwrap()["status"],
        "starting"
    );
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::List {
                kind: draft::Resource::Host
            }
        )
        .unwrap()["status"],
        "waiting_for_approval"
    );
}

#[test]
fn inventory_receipt_cannot_disclose_changed_configuration_and_can_be_cancelled() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let resource = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = resource["result"]["hostId"].as_str().unwrap();
    f.preset(Preset::Prompt);
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from([host.into()]),
        mode: Some(Mode::Allow),
    });
    let request = run(&f.state, "alpha", Command::ConfigList).unwrap();
    let id = request["operationId"].as_str().unwrap();
    decide(&f.state, id, Decision::Once).unwrap();
    let wait = || run(&f.state, "alpha", Command::Wait { id: id.into() });
    assert_eq!(wait().unwrap()["status"], "completed");
    f.state.config.lock().unwrap().services[0].name = "Changed".into();
    assert_eq!(wait().unwrap_err(), "scope_changed");
    assert_eq!(
        run(&f.state, "alpha", Command::Cancel { id: id.into() }).unwrap()["status"],
        "cancelled"
    );
    assert_eq!(wait().unwrap()["status"], "cancelled");
}

#[test]
fn first_exec_rechecks_host_and_requires_the_exact_command_approval() {
    for decision in [Decision::Once, Decision::Always, Decision::Deny] {
        let f = Fixture::new();
        run(
            &f.state,
            "alpha",
            Command::Access {
                name: "Builder".into(),
            },
        )
        .unwrap();
        let result = f.apply(&f.preview(group()).unwrap()).unwrap();
        let host = result["result"]["hostId"].as_str().unwrap();
        let exec = || Command::Exec {
            host: host.into(),
            argv: vec!["echo".into(), "fixture".into()],
        };
        let first = run(&f.state, "alpha", exec()).unwrap();
        let id = first["operationId"].as_str().unwrap();
        assert_eq!(run(&f.state, "alpha", exec()).unwrap()["operationId"], id);
        assert_eq!(view(&f.state)["pending"][0]["candidates"][0]["id"], host);
        decide_selected(&f.state, id, decision, BTreeSet::from([host.into()])).unwrap();
        let wait = || run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap();
        if matches!(decision, Decision::Deny) {
            assert_eq!(wait()["status"], "denied");
            assert!(run(&f.state, "alpha", exec()).is_err());
            continue;
        }
        assert_eq!(wait()["status"], "waiting_for_approval");
        let pending = &view(&f.state)["pending"][0];
        assert_eq!(pending["id"], id);
        assert_eq!(pending["kind"], "approval");
        assert_eq!(
            pending["summary"]["runtime"]["resource"]["argv"],
            json!(["echo", "fixture"])
        );
        assert_eq!(pending["canRemember"], false);
        decide(&f.state, id, Decision::Once).unwrap();
        assert_eq!(wait()["status"], "starting");
        assert_eq!(
            run(&f.state, "alpha", exec()).unwrap()["status"],
            "waiting_for_approval"
        );
    }
}

#[test]
fn one_shot_queries_follow_settings_on_the_authorized_route() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let result = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = result["result"]["hostId"].as_str().unwrap();
    let policy_key = || {
        view(&f.state)["agents"][0]["permissionPreview"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let request = |argv: &[&str]| {
        run(
            &f.state,
            "alpha",
            Command::Exec {
                host: host.into(),
                argv: argv.iter().map(|s| s.to_string()).collect(),
            },
        )
    };
    for unified in [false, true] {
        if unified {
            f.edit(Edit::SshPolicyScope {
                agent: "alpha".into(),
                unified,
                preview: Some(policy_key()),
            });
        }
        f.preset(Preset::HighRisk);
        let set = |mode, preview| Edit::Permission {
            agent: "alpha".into(),
            host: (!unified).then(|| host.to_owned()),
            cap: Capability::Query,
            mode: Some(mode),
            preview,
        };
        f.edit(set(Mode::Allow, None));
        assert_eq!(request(&["id", "-un"]).unwrap()["status"], "starting");
        f.edit(set(Mode::Deny, None));
        assert_eq!(request(&["id", "-un"]).unwrap_err(), "denied");
        f.preset(Preset::Full);
        let first = request(&["uname", "-s"]).unwrap();
        let second = request(&["uname", "-s"]).unwrap();
        assert_eq!(first["status"], "starting");
        assert_ne!(first["operationId"], second["operationId"]);
        for args in [&["whoami"][..], &["/bin/cat", "/etc/os-release"]] {
            assert_eq!(request(args).unwrap()["status"], "starting");
        }
        for args in [
            &["/tmp/uname", "-s"][..],
            &["cat", "/etc/hosts"],
            &["id", "-un", "other"],
        ] {
            let approval = request(args).unwrap();
            assert_eq!(approval["status"], "waiting_for_approval");
            assert_eq!(
                decide(
                    &f.state,
                    approval["operationId"].as_str().unwrap(),
                    Decision::Always
                )
                .unwrap_err(),
                "once_required"
            );
        }
    }
}

#[test]
fn terminal_and_command_read_access_do_not_grant_execution() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Fixture".into(),
        },
    )
    .unwrap();
    let created = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = created["result"]["hostId"].as_str().unwrap();
    f.preset(Preset::Full);
    let set = |cap, mode| {
        f.edit(Edit::Permission {
            agent: "alpha".into(),
            host: Some(host.into()),
            cap,
            mode: Some(mode),
            preview: view(&f.state)["agents"][0]["permissionPreview"]
                .as_str()
                .map(str::to_owned),
        })
    };
    let exec = || {
        run(
            &f.state,
            "alpha",
            Command::Exec {
                host: host.into(),
                argv: vec!["id".into()],
            },
        )
    };
    set(Capability::Query, Mode::Deny);
    assert_eq!(exec().unwrap_err(), "denied");
    set(Capability::Query, Mode::Allow);
    set(Capability::TerminalRead, Mode::Deny);
    assert_eq!(exec().unwrap()["status"], "starting");
    set(Capability::TerminalRead, Mode::Ask);
    assert_eq!(exec().unwrap()["status"], "starting");
    let open = || {
        run(
            &f.state,
            "alpha",
            Command::TerminalOpen { host: host.into() },
        )
    };
    set(Capability::TerminalExecute, Mode::Deny);
    set(Capability::TerminalSend, Mode::Allow);
    assert_eq!(open().unwrap()["status"], "starting");
    set(Capability::TerminalSend, Mode::Deny);
    assert_eq!(open().unwrap_err(), "denied");
    set(Capability::TerminalSend, Mode::Ask);
    let approval = open().unwrap();
    assert_eq!(approval["status"], "waiting_for_approval");
    assert!(view(&f.state)["pending"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == approval["operationId"]
            && p["summary"]["runtime"]["cap"] == "terminalsend"));
}

#[test]
fn high_risk_permissions_require_current_desktop_preview() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Tester".into(),
        },
    )
    .unwrap();
    let added = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = added["result"]["hostId"].as_str().unwrap();
    f.preset(Preset::HighRisk);
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from([host.into()]),
        mode: Some(Mode::Allow),
    });
    let exec = || {
        run(
            &f.state,
            "alpha",
            Command::Exec {
                host: host.into(),
                argv: vec!["printf".into(), "fixture".into()],
            },
        )
    };
    let ask = exec().unwrap();
    assert_eq!(ask["status"], "waiting_for_approval");
    assert!(view(&f.state)["pending"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == ask["operationId"]
            && p["risk"] == "danger"
            && p["canRemember"] == false));

    for cap in [Capability::ExecRisk, Capability::TerminalExecute] {
        let snap = view(&f.state);
        let edit = |preview| Edit::Permission {
            agent: "alpha".into(),
            host: Some(host.into()),
            cap,
            mode: Some(Mode::Allow),
            preview,
        };
        assert_eq!(
            edit_policy(&f.state, snap["revision"].as_u64().unwrap(), edit(None)).unwrap_err(),
            "review_required"
        );
        f.edit(edit(Some(
            snap["agents"][0]["permissionPreview"]
                .as_str()
                .unwrap()
                .into(),
        )));
    }
    assert_eq!(exec().unwrap()["status"], "starting");
}

#[test]
fn active_history_enforces_each_host_and_each_local_share() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Tester".into(),
        },
    )
    .unwrap();
    let added = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = added["result"]["hostId"].as_str().unwrap();
    f.preset(Preset::Full);
    let route = {
        let c = f.state.config.lock().unwrap();
        let hosts = f.state.configured_hosts(&c);
        read_route(&hosts, hosts.iter().find(|h| h.id == host).unwrap()).unwrap()
    };
    for (id, local) in [("ssh", false), ("local", true)] {
        let session=serde_json::from_value(json!({"id":id,"requestId":id,"clientId":"desktop","hostId":if local {""} else {host},"local":local,
            "hostName":"fixture","endpoint":"fixture","routeHostIds":[],"label":"fixture","phase":"running","revision":1,
            "startedAt":1,"submitted":true,"cols":80,"rows":24})).unwrap();
        let _ = f.state.terminals.register(session).unwrap();
        f.state
            .terminals
            .bind_command_route(id, if local { "local".into() } else { route.clone() });
        f.state
            .terminals
            .record_command(
                id,
                "desktop",
                "pwd".into(),
                "/fixture".into(),
                "/fixture".into(),
                false,
            )
            .unwrap();
    }
    f.state
        .terminals
        .select_pane_groups(vec![vec!["local".into()], vec!["ssh".into()]]);
    let listing = run(&f.state, "alpha", Command::TerminalSessions).unwrap();
    let ssh = listing["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["sessionId"] == "ssh")
        .unwrap();
    assert_eq!(ssh["tab"], 2);
    assert_eq!(ssh["pane"], 1);
    f.state.terminals.select_panes(vec!["local".into()]);
    let history = run(
        &f.state,
        "alpha",
        Command::TerminalHistory {
            session: "ssh".into(),
            tab: None,
            after: 0,
            query: "pwd".into(),
            limit: 1,
            list_only: true,
            record: None,
        },
    )
    .unwrap();
    assert_eq!(
        history["status"], "starting",
        "an explicit pane ID works outside the active tab"
    );
    f.state
        .terminals
        .select_panes(vec!["ssh".into(), "local".into()]);
    let panes = || run(&f.state, "alpha", Command::TerminalPanes).unwrap();
    let tab = panes()["tab"].as_u64().unwrap();
    let read = |session: &str| {
        run(
            &f.state,
            "alpha",
            Command::TerminalHistory {
                session: session.into(),
                tab: Some(tab),
                after: 0,
                query: String::new(),
                limit: 1,
                list_only: false,
                record: None,
            },
        )
    };
    assert_eq!(panes()["sessions"], json!(["ssh"]));
    assert_eq!(read("ssh").unwrap()["status"], "starting");
    assert_eq!(read("local").unwrap_err(), "denied");
    f.state
        .terminals
        .share_local_commands("local", "desktop", Some("alpha".into()))
        .unwrap();
    assert_eq!(panes()["sessions"], json!(["ssh", "local"]));
    assert_eq!(
        read("local").unwrap()["result"]["items"][0]["output"],
        "/fixture"
    );
    let list = |list_only, record| {
        run(
            &f.state,
            "alpha",
            Command::TerminalHistory {
                session: "local".into(),
                tab: None,
                after: 0,
                query: String::new(),
                limit: 1,
                list_only,
                record,
            },
        )
        .unwrap()
    };
    let index = list(true, None);
    let item = &index["result"]["items"][0];
    assert!(item.get("output").is_none());
    let block = item["block"].as_str().unwrap().to_owned();
    assert_eq!(
        list(false, Some(block))["result"]["items"][0]["output"],
        "/fixture"
    );
    f.edit(Edit::Permission {
        agent: "alpha".into(),
        host: Some(host.into()),
        cap: Capability::TerminalRead,
        mode: Some(Mode::Deny),
        preview: None,
    });
    assert_eq!(panes()["sessions"], json!(["local"]));
    assert_eq!(read("ssh").unwrap_err(), "denied");
    f.preset(Preset::Prompt);
    f.state
        .config
        .lock()
        .unwrap()
        .agent_access
        .agents
        .get_mut("alpha")
        .unwrap()
        .hosts
        .remove(host);
    assert!(panes()["sessions"]
        .as_array()
        .unwrap()
        .contains(&json!("ssh")));
    assert_eq!(read("ssh").unwrap()["status"], "waiting_for_approval");
    f.state.terminals.select_panes(vec!["ssh".into()]);
    assert_eq!(read("local").unwrap_err(), "active_tab_changed");
    f.edit(Edit::Revoke {
        agent: "alpha".into(),
    });
    assert!(f.state.terminals.local_reader("local").is_none());
}

#[test]
fn changed_exec_route_and_disabled_exec_do_not_authorize_a_command() {
    let f = Fixture::new();
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let seed = f.apply(&f.preview(group()).unwrap()).unwrap();
    let host = seed["result"]["hostId"].as_str().unwrap();
    let exec = || Command::Exec {
        host: host.into(),
        argv: vec!["echo".into(), "fixture".into()],
    };
    let first = run(&f.state, "alpha", exec()).unwrap();
    let id = first["operationId"].as_str().unwrap();
    f.state.config.lock().unwrap().hosts[0].port += 1;
    assert!(decide_selected(&f.state, id, Decision::Once, BTreeSet::from([host.into()])).is_err());
    let receipt = run(&f.state, "alpha", Command::Wait { id: id.into() }).unwrap();
    assert_eq!(receipt["code"], "scope_changed");
    f.preset(Preset::ReadOnly);
    assert_eq!(run(&f.state, "alpha", exec()).unwrap_err(), "denied");
    assert!(view(&f.state)["pending"].as_array().unwrap().is_empty());
}

#[test]
fn preview_and_confirm_deletion_of_each_configuration_kind() {
    for kind in ["forward", "service", "host"] {
        let f = Fixture::new();
        run(
            &f.state,
            "alpha",
            Command::Access {
                name: "Builder".into(),
            },
        )
        .unwrap();
        let seed = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
        let host = &seed["hostId"];
        let target = &seed[format!("{kind}Id")];
        let plan = f
            .preview(json!({"hostId":host, "delete":{"kind":kind,"id":target}}))
            .unwrap();
        assert_eq!(f.apply(&plan).unwrap()["status"], "waiting_for_approval");
        assert_eq!(f.state.snapshot().rules.len(), 1);
        decide(&f.state, &plan, Decision::Once).unwrap();
        let receipt = run(&f.state, "alpha", Command::Wait { id: plan }).unwrap();
        assert_eq!(&receipt["result"]["deletedId"], target);
        let snap = f.state.snapshot();
        assert_eq!(snap.hosts.is_empty(), kind == "host");
        assert!(snap.rules.is_empty());
        assert_eq!(snap.services.is_empty(), kind != "forward");
    }
}

#[test]
fn dynamic_forward_service_links_are_independent_of_ports_and_scoped() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let seed = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host = seed["hostId"].as_str().unwrap();
    let first = seed["serviceId"].as_str().unwrap();
    f.grant(host);
    let run = |draft| f.apply(&f.preview(draft).unwrap()).unwrap()["result"].clone();
    let second = run(json!({"hostId":host,"service":{"name":"Metrics","port":9090}}));
    let second = second["serviceId"].as_str().unwrap();
    let mut route = json!({"kind":"D","name":"SOCKS","bindAddress":"127.0.0.1","bindPort":1080,"serviceId":first});
    let created = run(json!({"hostId":host,"forward":route}));
    let id = created["forwardId"].as_str().unwrap();
    route["id"] = json!(id);
    route["serviceId"] = json!(second);
    run(json!({"hostId":host,"forward":route}));
    let linked = || {
        f.state
            .snapshot()
            .services
            .into_iter()
            .filter(|s| s.rule_ids.iter().any(|r| r == id))
            .count()
    };
    assert_eq!(linked(), 2);
    let select = |ids: Value| json!({"hostId":host,"forward":{"id":id,"serviceIds":ids}});
    let other = run(group());
    assert_eq!(
        f.preview(select(json!([other["serviceId"]]))).unwrap_err(),
        "denied"
    );
    assert_eq!(
        f.preview(select(json!([first, first]))).unwrap_err(),
        "invalid_draft"
    );
    assert_eq!(
        f.preview(json!({"hostId":host,"forward":{"id":seed["forwardId"],"serviceIds":[]}}))
            .unwrap_err(),
        "dynamic_forward_required"
    );
    run(select(json!([first])));
    assert_eq!(linked(), 1);
    run(select(json!([])));
    assert_eq!(linked(), 0);
    run(select(json!([first, second])));
    let deletion = f
        .preview(json!({"hostId":host,"delete":{"id":first,"kind":"service"}}))
        .unwrap();
    f.apply(&deletion).unwrap();
    decide(&f.state, &deletion, Decision::Once).unwrap();
    assert_eq!(linked(), 1);
    assert_eq!(
        f.state
            .snapshot()
            .rules
            .iter()
            .find(|r| r.id == id)
            .unwrap()
            .bind_port,
        1080
    );
}

#[test]
fn service_deletion_cascades_only_owned_local_rules_and_checks_the_host() {
    let f = Fixture::new();
    f.setup();
    f.edit(Edit::Create {
        agent: "alpha".into(),
        mode: Mode::Allow,
    });
    let seed = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let host = seed["hostId"].as_str().unwrap();
    let service = seed["serviceId"].as_str().unwrap();
    f.grant(host);
    let mut additional = json!({"hostId":host,"forward":group()["forward"]});
    assert_eq!(
        f.preview(additional.clone()).unwrap_err(),
        "forward_service_required"
    );
    additional["forward"]["serviceId"] = json!(service);
    let additional_id =
        f.apply(&f.preview(additional).unwrap()).unwrap()["result"]["forwardId"].clone();
    let other = f.apply(&f.preview(group()).unwrap()).unwrap()["result"].clone();
    let other_id = other["serviceId"].as_str().unwrap();
    {
        let mut cfg = f.state.config.lock().unwrap();
        let local = cfg.rules[0].clone();
        for (id, kind, port) in [
            ("auto", ForwardKind::L, 8888),
            ("unrelated", ForwardKind::L, 8889),
            ("dynamic", ForwardKind::D, 0),
            ("remote", ForwardKind::R, 8888),
        ] {
            cfg.rules.push(Rule {
                id: id.into(),
                kind,
                target_port: port,
                ..local.clone()
            });
        }
        cfg.services[0]
            .rule_ids
            .extend(["remote".into(), "auto".into()]);
        f.state
            .runtime_rules
            .lock()
            .unwrap()
            .insert(local.id.clone(), local);
    }
    let draft = json!({"hostId":host,"delete":{"kind":"service","id":service}});
    assert!(f
        .preview(json!({"hostId":host,"delete":{"kind":"service","id":other_id}}))
        .is_err());
    let plan = f.preview(draft.clone()).unwrap();
    f.apply(&plan).unwrap();
    let summary = &view(&f.state)["pending"][0]["summary"]["affected"];
    assert_eq!(summary["forwards"].as_array().unwrap().len(), 3);
    assert_eq!(summary["unlinkedServices"], json!([]));
    {
        let mut cfg = f.state.config.lock().unwrap();
        cfg.rules
            .iter_mut()
            .find(|r| r.id == "auto")
            .unwrap()
            .target_port = 8889;
    }
    assert_eq!(
        decide(&f.state, &plan, Decision::Once).unwrap_err(),
        "stale_plan"
    );
    assert_eq!(f.state.snapshot().services.len(), 2);
    let plan = f.preview(draft).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let snap = f.state.snapshot();
    assert_eq!(snap.services.len(), 1);
    assert_eq!(
        snap.services[0].rule_ids,
        vec![other["forwardId"].as_str().unwrap().to_string()]
    );
    assert!(snap.rules.iter().all(|r| r.id != seed["forwardId"]));
    assert!(snap.rules.iter().all(|r| r.id != additional_id));
    assert!(snap.rules.iter().all(|r| r.id != "auto"));
    for id in ["unrelated", "remote", "dynamic"] {
        assert!(snap.rules.iter().any(|r| r.id == id));
    }
}

#[test]
fn routine_directory_approval_opens_new_scope_and_checks_conflicting_writes() {
    let f = Fixture::new();
    let host = Host {
        id: "dev".into(),
        name: "Development".into(),
        address: "127.0.0.1".into(),
        user: "fixture".into(),
        ..Host::default()
    };
    f.state.config.lock().unwrap().hosts.push(host.clone());
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let open = || Command::TaskOpenDirectory {
        options: Default::default(),
        host: host.id.clone(),
        root: "/srv/app".into(),
    };
    let request = run(&f.state, "alpha", open()).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    decide(
        &f.state,
        request["operationId"].as_str().unwrap(),
        Decision::Once,
    )
    .unwrap();
    assert_eq!(view(&f.state)["agents"][0]["directories"], json!({}));
    let request = run(&f.state, "alpha", open()).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    decide(
        &f.state,
        request["operationId"].as_str().unwrap(),
        Decision::Always,
    )
    .unwrap();
    assert_eq!(
        run(&f.state, "alpha", open()).unwrap()["status"],
        "starting"
    );
    let path = "/srv/app/main.txt";
    let write = || Command::Write {
        host: host.id.clone(),
        path: path.into(),
        data: "YQ==".into(),
        expected: Some("a".repeat(64)),
    };
    assert_eq!(
        run(&f.state, "alpha", write()).unwrap()["status"],
        "starting"
    );
    let route = read_route(std::slice::from_ref(&host), &host).unwrap();
    f.state
        .agent_requests
        .lock()
        .unwrap()
        .write_conflicts
        .insert(digest(&("alpha", &host.id, path, &route)));
    let request = run(&f.state, "alpha", write()).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    let id = request["operationId"].as_str().unwrap();
    assert_eq!(
        view(&f.state)["pending"][0]["summary"]["runtime"]["resource"]["conflict"],
        true
    );
    assert_eq!(
        decide(&f.state, id, Decision::Always).unwrap_err(),
        "once_required"
    );
}

#[test]
fn routine_host_add_saves_the_record_without_granting_ssh_access() {
    let f = Fixture::new();
    let file = f._temp.path().join("ssh_config");
    std::fs::write(&file, "Host dev\n  HostName 127.0.0.1\n  User qa\n").unwrap();
    *f.state.discovery.lock().unwrap() = crate::ssh_config::discover_files(&[file], f._temp.path());
    run(
        &f.state,
        "alpha",
        Command::Access {
            name: "Builder".into(),
        },
    )
    .unwrap();
    let add_dev = || Command::HostAdd {
        alias: Some("dev".into()),
    };
    let add = run(&f.state, "alpha", add_dev()).unwrap();
    assert_eq!(add["status"], "completed");
    assert_eq!(add["result"]["hostId"], "ssh:dev");
    assert!(f
        .state
        .snapshot()
        .added_host_ids
        .iter()
        .any(|id| id == "ssh:dev"));
    assert!(view(&f.state)["pending"].as_array().unwrap().is_empty());
    assert_eq!(
        run(
            &f.state,
            "alpha",
            Command::List {
                kind: draft::Resource::Host
            }
        )
        .unwrap()["status"],
        "waiting_for_approval"
    );
    let first = run(&f.state, "alpha", Command::HostRequest).unwrap();
    decide_selected(
        &f.state,
        first["operationId"].as_str().unwrap(),
        Decision::Deny,
        BTreeSet::new(),
    )
    .unwrap();
    let retry = run(&f.state, "alpha", Command::HostRequest).unwrap();
    assert_eq!(retry["status"], "waiting_for_approval");
    f.edit(Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from(["ssh:dev".into()]),
        mode: Some(Mode::Deny),
    });
    let wait = || Command::Wait {
        id: retry["operationId"].as_str().unwrap().into(),
    };
    assert_eq!(
        run(&f.state, "alpha", wait()).unwrap()["result"]["items"],
        json!([])
    );
    assert!(view(&f.state)["pending"].as_array().unwrap().is_empty());
    assert_eq!(
        run(&f.state, "alpha", add_dev()).unwrap()["status"],
        "completed"
    );
    assert_eq!(
        run(&f.state, "alpha", Command::HostRequest).unwrap()["items"],
        json!([])
    );
}

#[test]
fn action_confirmation_and_disclosure_follow_the_current_host_grant() {
    let f = Fixture::new();
    f.setup();
    let plan = f.preview(group()).unwrap();
    f.apply(&plan).unwrap();
    decide(&f.state, &plan, Decision::Once).unwrap();
    let snap = f.state.snapshot();
    let host = &snap.hosts[0];
    let service = &snap.services[0].id;
    f.preset(Preset::Full);
    let visibility = |mode| Edit::HostVisibility {
        agent: "alpha".into(),
        ids: BTreeSet::from([host.id.clone()]),
        mode: Some(mode),
    };
    f.edit(visibility(Mode::Ask));
    let logins = || Command::HostLogins {
        host: host.id.clone(),
    };
    let request_scope = || {
        let response = run(&f.state, "alpha", logins()).unwrap();
        assert_eq!(response["status"], "waiting_for_approval");
        response["operationId"].as_str().unwrap().to_owned()
    };
    let targeted = request_scope();
    let id = targeted.as_str();
    decide_selected(
        &f.state,
        id,
        Decision::Once,
        BTreeSet::from([host.id.clone()]),
    )
    .unwrap();
    assert_eq!(run(&f.state, "alpha", logins()).unwrap()["status"], "ok");
    f.edit(visibility(Mode::Ask));
    let targeted = request_scope();
    f.edit(visibility(Mode::Deny));
    assert_eq!(run(&f.state, "alpha", logins()).unwrap_err(), "denied");
    assert_ne!(
        run(&f.state, "alpha", Command::Wait { id: targeted }).unwrap()["status"],
        "waiting_for_approval"
    );
    f.edit(visibility(Mode::Allow));
    {
        let mut c = f.state.config.lock().unwrap();
        let s = &mut c.services[0];
        s.execution_enabled = true;
        s.actions.push(serde_json::from_value(json!({"id":"check","kind":"custom","label":"Check","command":"true","timeoutSecs":5,"successCodes":[0],"confirm":true})).unwrap());
    }
    let mut quiet = json!({"id":"quiet","kind":"custom","label":"Original","command":"true","timeoutSecs":5,"successCodes":[0],"confirm":false});
    f.state.config.lock().unwrap().services[0]
        .actions
        .push(serde_json::from_value(quiet.clone()).unwrap());
    quiet["label"] = json!("Renamed");
    let edit_action =
        |action: Value| json!({"hostId":host.id,"service":{"id":service,"commands":[action]}});
    assert!(f.preview(edit_action(quiet.clone())).is_ok());
    quiet["command"] = json!("pwd");
    assert_eq!(
        f.preview(edit_action(quiet.clone())).unwrap_err(),
        "confirmation_required"
    );
    quiet["confirm"] = json!(true);
    assert!(f.preview(edit_action(quiet)).is_ok());
    let start = || Command::ServiceRun {
        login: None,
        id: service.clone(),
        host: host.id.clone(),
        action: "check".into(),
    };
    let request = run(&f.state, "alpha", start()).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    let pending = view(&f.state);
    assert_eq!(pending["pending"][0]["canRemember"], false);
    assert_eq!(
        pending["pending"][0]["summary"]["runtime"]["resource"]["command"],
        "true"
    );
    let id = request["operationId"].as_str().unwrap();
    decide(&f.state, id, Decision::Once).unwrap();
    assert_eq!(
        run(&f.state, "alpha", start()).unwrap()["status"],
        "waiting_for_approval"
    );
    let other = run(&f.state, "beta", Command::OperationList).unwrap();
    assert!(!other["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| op["operationId"] == id));
}

#[test]
fn task_directory_options_overlay_the_host_defaults() {
    let f = Fixture::new();
    let host = Host {
        id: "dev".into(),
        name: "Dev".into(),
        address: "127.0.0.1".into(),
        user: "fixture".into(),
        ..Default::default()
    };
    f.state.config.lock().unwrap().hosts.push(host);
    run(&f.state, "alpha", Command::Access { name: "QA".into() }).unwrap();
    let command=serde_json::from_value(json!({"op":"taskopendirectory","host":"dev","root":"/srv/fixture","options":{"name":"Demo","minutes":15}})).unwrap();
    assert_eq!(
        run(&f.state, "alpha", command).unwrap()["status"],
        "waiting_for_approval"
    );
    let project = &view(&f.state)["pending"][0]["summary"]["runtime"]["resource"]["project"];
    assert_eq!(project["tool"], "auto");
    assert_eq!(project["minutes"], 15);
    assert_eq!(project["name"], "Demo");
}
