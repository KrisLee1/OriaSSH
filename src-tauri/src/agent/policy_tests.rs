use super::*;
use crate::model::{AuthMethod, LoginIdentity};

const OWNER: &str = "policy-test-agent";

struct Fixture {
    _storage: tempfile::TempDir,
    state: AppState,
}

impl Fixture {
    fn new(hosts: Vec<Host>) -> Self {
        let storage = tempfile::tempdir().unwrap();
        let state = AppState::isolated(storage.path().join("connections.json"));
        {
            let mut config = state.config.lock().unwrap();
            config.hosts = hosts;
            config.agent_access.enabled = true;
            let mut actor = Agent::new("Policy fixture".into());
            actor.host_default = Some(Mode::Allow);
            config.agent_access.agents.insert(OWNER.into(), actor);
        }
        Self {
            _storage: storage,
            state,
        }
    }

    fn edit(&self, apply: impl FnOnce(&mut Agent, &[Host])) {
        let mut config = self.state.config.lock().unwrap();
        let hosts = config.hosts.clone();
        apply(config.agent_access.agents.get_mut(OWNER).unwrap(), &hosts);
    }

    fn request(&self, command: Command) -> Result<Value, String> {
        run(&self.state, OWNER, command)
    }
}

fn host(id: &str, user: &str) -> Host {
    Host {
        id: id.into(),
        address: "127.0.0.1".into(),
        port: 22221,
        user: user.into(),
        name: id.into(),
        ..Host::default()
    }
}

fn authorize(
    actor: &mut Agent,
    host: &Host,
    login: Option<&str>,
    make_default: bool,
    transit: bool,
) -> Host {
    let endpoint = host.login(login).unwrap();
    let id = endpoint.login_id();
    let scope = actor.account_policies.entry(host.id.clone()).or_default();
    if make_default {
        scope.default_login = Some(id.clone());
    }
    scope.accounts.insert(
        id,
        permissions::AccountPolicy {
            user: endpoint.user.clone(),
            mode: Mode::Allow,
            transit,
            ..Default::default()
        },
    );
    endpoint
}

#[tokio::test]
async fn terminal_reuse_and_delegation_use_the_account_of_the_existing_pane() {
    let mut endpoint = host("development", "developer");
    let alternate = new_id();
    endpoint.logins.push(LoginIdentity {
        id: alternate.clone(),
        label: "Dedicated".into(),
        user: "operator".into(),
        auth_method: AuthMethod::Agent,
        identity_files: vec![],
    });
    let fixture = Fixture::new(vec![endpoint]);
    fixture.edit(|actor, hosts| {
        let primary = authorize(actor, &hosts[0], None, true, false);
        let secondary = authorize(actor, &hosts[0], Some(&alternate), false, false);
        for endpoint in [primary, secondary] {
            let route = read_agent_route(actor, hosts, &endpoint).unwrap();
            let grant = actor.account_grant_mut(&endpoint).unwrap();
            grant.ssh_route = route;
            let (attach, send) = if endpoint.login_id() == alternate {
                (Mode::Allow, Mode::Deny)
            } else {
                (Mode::Deny, Mode::Allow)
            };
            grant.modes.insert(Capability::TerminalAttach, attach);
            grant.modes.insert(Capability::TerminalSend, send);
        }
    });

    let session = "desktop-operator";
    let (route, operation) = {
        let mut requests = fixture.state.agent_requests.lock().unwrap();
        let cfg = fixture.state.config.lock().unwrap();
        let actor = &cfg.agent_access.agents[OWNER];
        let endpoint = actor
            .resolve_login(&cfg.hosts[0], Some(&alternate))
            .unwrap();
        let policies = actor.account_snapshot(&cfg, &cfg.hosts, &cfg.hosts[0]);
        let accounts = policies["accounts"].as_array().unwrap();
        assert!(accounts
            .iter()
            .any(|account| account["id"] == alternate && account["canDelegateTerminal"] == true));
        assert!(accounts
            .iter()
            .any(|account| account["id"] == "primary:development"
                && account["canDelegateTerminal"] == false));
        let route = read_agent_route(actor, &cfg.hosts, &endpoint).unwrap();
        let receipt = remote::request_with_id(
            &mut requests,
            OWNER,
            &cfg,
            &cfg.hosts,
            remote::Target::PtyAttach {
                host: endpoint.id,
                login: Some(alternate.clone()),
                session: session.into(),
                label: "Terminal fixture".into(),
            },
            None,
        )
        .unwrap();
        let operation = receipt["operationId"].as_str().unwrap().to_owned();
        let entry = requests.entries.get_mut(&operation).unwrap();
        let Work::Remote(job) = &mut entry.work else {
            panic!("expected SSH terminal operation");
        };
        entry.waiting = false;
        job.mark_delegated(session);
        (route, operation)
    };
    let pane = serde_json::from_value(json!({
        "id":session,"requestId":session,"clientId":"desktop","hostId":"development",
        "hostName":"development","endpoint":"operator@127.0.0.1:22221","routeHostIds":["development"],
        "loginId":alternate,"label":"Terminal fixture","phase":"running","revision":1,
        "startedAt":1,"submitted":true,"cols":80,"rows":24
    }))
    .unwrap();
    let (_, _, _input) = fixture.state.terminals.register(pane).unwrap();
    fixture
        .state
        .terminals
        .bind_command_route(session, route.clone());
    fixture
        .state
        .terminals
        .delegate(
            session,
            &route,
            "desktop",
            &format!("agent:{operation}"),
            "Policy fixture",
            OWNER,
            true,
        )
        .unwrap();

    let open_selected = || {
        fixture
            .request(Command::TerminalOpenAs {
                host: "development".into(),
                login: alternate.clone(),
            })
            .unwrap()
    };
    let existing = open_selected();
    assert_eq!(existing["operationId"], operation);
    assert_eq!(existing["result"]["sessionId"], session);
    let primary = fixture
        .request(Command::TerminalOpen {
            host: "development".into(),
        })
        .unwrap();
    assert_ne!(primary["operationId"], operation);
    assert_eq!(primary["status"], "starting");

    fixture
        .state
        .terminals
        .adopt(session, "desktop", || true)
        .await
        .unwrap();
    let after_takeover = open_selected();
    assert_ne!(after_takeover["operationId"], operation);
    assert_eq!(after_takeover["status"], "starting");
}

fn exec(host: &str, program: &str) -> Command {
    Command::Exec {
        host: host.into(),
        argv: vec![program.into()],
    }
}

const FORWARD_LOGIN: &str = "91132d75-f922-41bd-bb52-919eff7be26e";

fn forwarding_fixture() -> Fixture {
    let mut target = host("development", "developer");
    target.logins.push(LoginIdentity {
        id: FORWARD_LOGIN.into(),
        label: "Operator".into(),
        user: "operator".into(),
        auth_method: AuthMethod::Agent,
        identity_files: vec![],
    });
    let fixture = Fixture::new(vec![target]);
    fixture
        .state
        .config
        .lock()
        .unwrap()
        .rules
        .push(crate::model::Rule {
            id: "vnc".into(),
            host_id: "development".into(),
            target_host: "127.0.0.1".into(),
            target_port: 5900,
            ..Default::default()
        });
    fixture
}

fn forward_start(login: Option<&str>) -> Command {
    Command::ForwardStart {
        id: "vnc".into(),
        login: login.map(str::to_owned),
    }
}

#[test]
fn config_inventory_and_service_open_keep_same_name_services_on_their_own_hosts() {
    let fixture = forwarding_fixture();
    let mut cfg = fixture.state.config.lock().unwrap();
    cfg.hosts.push(host("backup", "tester"));
    let base = cfg.rules[0].clone();
    for (id, host_id) in [("dev-alt", "development"), ("backup-only", "backup")] {
        cfg.rules.push(crate::model::Rule {
            id: id.into(),
            host_id: host_id.into(),
            ..base.clone()
        });
    }
    for (id, host_id, forward_ids) in [
        ("viewer-dev", "development", vec!["vnc", "dev-alt"]),
        ("viewer-backup", "backup", vec!["backup-only"]),
    ] {
        cfg.services.push(serde_json::from_value(json!({
            "id":id,"name":"VNC","hostIds":[host_id],"ruleIds":forward_ids,
            "port":5900,"revision":"1","directProtocol":"vnc","noLocalEnvironment":true,"actions":[]
        })).unwrap());
    }
    drop(cfg);
    let result = fixture.request(Command::ConfigList).unwrap();
    let cfg = fixture.state.config.lock().unwrap();
    let select = |service: &str, forward: Option<&str>| {
        remote::open_service::select_start(
            &fixture.state,
            &cfg,
            &cfg.hosts,
            &cfg.agent_access.agents[OWNER],
            service.into(),
            forward.map(str::to_owned),
            None,
            |_| true,
        )
    };
    for (host_id, expected_service, expected_forwards) in [
        ("development", "viewer-dev", json!(["dev-alt", "vnc"])),
        ("backup", "viewer-backup", json!(["backup-only"])),
    ] {
        let service = result["services"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "VNC" && s["hostId"] == host_id)
            .unwrap();
        assert_eq!(service["id"], expected_service);
        assert_eq!(service["startForwardIds"], expected_forwards);
        for rule in &cfg.rules {
            if rule.host_id == host_id {
                assert!(matches!(select(expected_service, Some(&rule.id)),
                    Ok(remote::Target::StartOpen {service, forward, ..})
                    if service == expected_service && forward == rule.id));
            } else {
                assert!(matches!(select(expected_service, Some(&rule.id)),
                    Err(error) if error == "service_forward_required"));
            }
        }
    }
    assert!(matches!(select("viewer-dev", None), Err(error) if error == "ambiguous_forward"));
    assert!(matches!(select("viewer-backup", None),
        Ok(remote::Target::StartOpen {forward, ..}) if forward == "backup-only"));
}

#[test]
fn config_inventory_exposes_only_visible_start_forwards_for_legacy_shared_services() {
    let fixture = forwarding_fixture();
    let mut cfg = fixture.state.config.lock().unwrap();
    cfg.hosts.push(host("backup", "tester"));
    cfg.services.push(serde_json::from_value(json!({
        "id":"viewer","name":"VNC","hostIds":["development","backup"],
        "ruleIds":["vnc","public"],"port":5900,"revision":"1","noLocalEnvironment":true,"actions":[]
    })).unwrap());
    cfg.services.push(
        serde_json::from_value(json!({
            "id":"other","name":"Other","hostIds":["development"],"ruleIds":[],
            "port":5900,"revision":"1","noLocalEnvironment":true,"actions":[]
        }))
        .unwrap(),
    );
    let base = cfg.rules[0].clone();
    for (id, host_id, bind, port) in [
        ("backup-legacy", "backup", "127.0.0.1", 5900),
        ("ambiguous-legacy", "development", "127.0.0.1", 5900),
        ("public", "development", "0.0.0.0", 5900),
        ("different-port", "backup", "127.0.0.1", 443),
    ] {
        cfg.rules.push(crate::model::Rule {
            id: id.into(),
            host_id: host_id.into(),
            bind_address: bind.into(),
            target_port: port,
            ..base.clone()
        });
    }
    let rules = cfg.rules.clone();
    let hosts = cfg.hosts.clone();
    crate::commands::service_owners::normalize_services(&mut cfg.services, &rules);
    crate::commands::service_owners::bind_inferred_forwards(&mut cfg.services, &rules, &hosts);
    let backup_id = cfg
        .services
        .iter()
        .find(|s| s.owner_host() == Some("backup"))
        .unwrap()
        .id
        .clone();
    drop(cfg);
    let inventory = || fixture.request(Command::ConfigList).unwrap();
    let result = inventory();
    let cards = result["services"].as_array().unwrap();
    for (owner, expected) in [("development", "vnc"), ("backup", "backup-legacy")] {
        let viewer = cards
            .iter()
            .find(|s| s["name"] == "VNC" && s["hostId"] == owner)
            .unwrap();
        assert_eq!(viewer["startForwardIds"], json!([expected]));
    }
    fixture.edit(|agent, _| {
        agent.excluded_hosts.insert("backup".into());
    });
    assert_eq!(inventory(), result);
    assert!(fixture
        .request(Command::ServiceOpenForward {
            id: backup_id,
            forward: Some("backup-legacy".into()),
            login: None,
        })
        .is_err());

    // A legacy policy can disclose the service on both hosts but only one host's forwards.
    fixture.edit(|agent, hosts| {
        *agent = Agent::default();
        agent
            .caps
            .extend([Capability::Service, Capability::Forward]);
        agent.general_modes.insert(Capability::Service, Mode::Allow);
        agent.legacy_config.insert(
            hosts[0].id.clone(),
            (
                identity(&hosts[0]),
                BTreeMap::from([(Capability::Forward, Mode::Allow)]),
            ),
        );
    });
    let partial = inventory();
    assert_eq!(partial["services"][0]["startForwardIds"], json!(["vnc"]));
    assert!(partial["forwards"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["hostId"] == "development"));
}

#[test]
fn splitting_a_service_moves_only_the_target_hosts_action_permissions() {
    let fixture = Fixture::new(vec![host("first", "alice"), host("second", "bob")]);
    fixture.edit(|agent, hosts| {
        for h in hosts {
            let endpoint = authorize(agent, h, None, true, false);
            agent
                .remember_service_action(&endpoint, "old", "run", "old-review", Mode::Deny)
                .unwrap();
        }
    });
    fixture
        .state
        .config
        .lock()
        .unwrap()
        .agent_access
        .migrate_service_id("second", "old", "copy");
    fixture.edit(|agent, hosts| {
        for h in hosts {
            let endpoint = agent.resolve_login(h, None).unwrap();
            let (expected, absent) = if h.id == "first" {
                ("old", "copy")
            } else {
                ("copy", "old")
            };
            assert_eq!(
                agent.service_action_mode(&endpoint, expected, "run", "new-review"),
                Some(Mode::Deny)
            );
            assert_eq!(
                agent.service_action_mode(&endpoint, absent, "run", "new-review"),
                None
            );
        }
    });
}

#[test]
fn desktop_managed_account_is_bound_to_the_reviewed_target_and_route() {
    let fixture = forwarding_fixture();
    let host_id = "development";
    let change = |login: &str, enabled: bool, reviewed: bool| {
        let cfg = fixture.state.config.lock().unwrap();
        let revision = cfg.agent_access.revision;
        let preview =
            reviewed.then(|| permission_preview_key(&cfg, &fixture.state.configured_hosts(&cfg)));
        drop(cfg);
        edit_policy(
            &fixture.state,
            revision,
            Edit::ManagedAccount {
                agent: OWNER.into(),
                host: host_id.into(),
                login: login.into(),
                enabled,
                preview,
            },
        )
    };
    let primary = crate::model::primary_login_id(host_id);
    fixture.edit(|actor, hosts| {
        authorize(actor, &hosts[0], None, true, false);
        actor
            .general_modes
            .insert(Capability::FileDelete, Mode::Deny);
    });
    assert_eq!(
        change(FORWARD_LOGIN, true, false).unwrap_err(),
        "stale_policy"
    );
    change(FORWARD_LOGIN, true, true).unwrap();
    let command = |login: &str| {
        fixture.request(Command::ExecAs {
            host: host_id.into(),
            login: login.into(),
            argv: vec!["/opt/fixture".into()],
        })
    };
    assert_eq!(command(FORWARD_LOGIN).unwrap()["status"], "starting");
    assert_eq!(command(&primary).unwrap()["status"], "waiting_for_approval");
    fixture.edit(|actor, hosts| {
        let target = actor.resolve_login(&hosts[0], Some(FORWARD_LOGIN)).unwrap();
        assert_eq!(
            actor.resolve_login(&hosts[0], None).unwrap().login_id(),
            primary
        );
        assert_eq!(actor.local_access, Mode::Ask);
        assert_eq!(
            actor.ssh_mode_for(&target, Capability::FileDelete),
            Mode::Deny
        );
    });
    fixture.state.config.lock().unwrap().hosts[0].port += 1;
    assert_eq!(command(FORWARD_LOGIN).unwrap_err(), "managed_route_changed");
    let snapshot = || {
        view(&fixture.state)["agents"][0]["accountPolicies"][host_id]["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == FORWARD_LOGIN)
            .unwrap()
            .clone()
    };
    assert_eq!(snapshot()["managedRouteChanged"], true);
    change(FORWARD_LOGIN, true, true).unwrap();
    assert_eq!(snapshot()["managedRouteChanged"], false);
    assert_eq!(command(FORWARD_LOGIN).unwrap()["status"], "starting");
    change(FORWARD_LOGIN, false, false).unwrap();
    assert_eq!(snapshot()["managed"], false);
    assert_ne!(command(FORWARD_LOGIN).unwrap()["status"], "starting");
    change(FORWARD_LOGIN, true, true).unwrap();
    fixture.edit(|actor, hosts| {
        actor
            .remember_service_account(&hosts[0], FORWARD_LOGIN, hosts)
            .unwrap();
    });
    assert_eq!(snapshot()["serviceAccess"], true);
    let cfg = fixture.state.config.lock().unwrap();
    let revision = cfg.agent_access.revision;
    let preview = permission_preview_key(&cfg, &fixture.state.configured_hosts(&cfg));
    drop(cfg);
    edit_policy(
        &fixture.state,
        revision,
        Edit::ClearSshOverrides {
            agent: OWNER.into(),
            preview: Some(preview),
        },
    )
    .unwrap();
    let restored = snapshot();
    assert_eq!(restored["managed"], false);
    assert_eq!(restored["serviceAccess"], false);
    assert_eq!(restored["mode"], "allow");
    fixture.edit(|actor, hosts| {
        authorize(actor, &hosts[0], Some(FORWARD_LOGIN), false, true);
    });
    assert_eq!(
        change(FORWARD_LOGIN, true, true).unwrap_err(),
        "account_not_allowed"
    );
}

#[test]
fn forward_selects_only_an_eligible_target_account_and_respects_the_default() {
    let fixture = forwarding_fixture();
    let primary = crate::model::primary_login_id("development");
    fixture.edit(|actor, hosts| {
        authorize(actor, &hosts[0], Some(FORWARD_LOGIN), false, false);
        authorize(actor, &hosts[0], None, false, true);
    });
    let wait = |request: Value| {
        let id = request["operationId"].as_str().unwrap();
        fixture.request(Command::Wait { id: id.into() }).unwrap()
    };
    let logins = || {
        fixture
            .request(Command::HostLogins {
                host: "development".into(),
            })
            .unwrap()
    };
    assert_eq!(logins()["currentLoginId"], FORWARD_LOGIN);
    assert!(logins()["defaultLoginId"].is_null());
    let implicit = wait(fixture.request(forward_start(None)).unwrap());
    assert_eq!(implicit["decision"]["loginId"], FORWARD_LOGIN);
    assert_eq!(
        fixture.request(forward_start(Some(&primary))).unwrap_err(),
        "account_not_allowed"
    );
    fixture.edit(|actor, hosts| {
        authorize(actor, &hosts[0], None, false, false);
        assert!(actor.account_policies["development"]
            .default_login
            .is_none());
    });
    assert_eq!(
        fixture.request(forward_start(None)).unwrap_err(),
        "account_selection_required"
    );
    assert_eq!(
        fixture.request(forward_start(Some("missing"))).unwrap_err(),
        "account_not_allowed"
    );
    let inventory = fixture
        .request(Command::List {
            kind: draft::Resource::Host,
        })
        .unwrap();
    assert_eq!(inventory["items"][0]["accountSelectionRequired"], true);
    let selected = wait(fixture.request(forward_start(Some(&primary))).unwrap());
    assert_eq!(selected["decision"]["loginId"], primary);
    fixture.edit(|actor, hosts| {
        authorize(actor, &hosts[0], None, true, false);
    });
    let default = wait(fixture.request(forward_start(None)).unwrap());
    let explicit = wait(fixture.request(forward_start(Some(FORWARD_LOGIN))).unwrap());
    assert_eq!(default["decision"]["loginId"], primary);
    assert_eq!(explicit["decision"]["loginId"], FORWARD_LOGIN);
    assert_ne!(default["operationId"], explicit["operationId"]);
    fixture.edit(|actor, hosts| {
        let scope = actor.account_policies.get_mut("development").unwrap();
        scope.accounts.get_mut(&primary).unwrap().mode = Mode::Deny;
        assert_eq!(
            actor.resolve_login(&hosts[0], None).unwrap_err(),
            "account_not_allowed"
        );
        actor
            .account_policies
            .get_mut("development")
            .unwrap()
            .default_login = None;
        assert_eq!(
            actor.resolve_login(&hosts[0], None).unwrap().login_id(),
            FORWARD_LOGIN
        );
    });
}

#[test]
fn a_stale_jump_login_does_not_hide_the_only_authorized_transit_account() {
    let fixture = forwarding_fixture();
    fixture.edit(|actor, hosts| {
        let host = &hosts[0];
        authorize(actor, host, None, false, true);
        authorize(actor, host, Some(FORWARD_LOGIN), false, true);
        assert!(actor.resolve_transit(host).is_err());
        let primary = crate::model::primary_login_id(&host.id);
        actor
            .account_policies
            .get_mut(&host.id)
            .unwrap()
            .accounts
            .get_mut(&primary)
            .unwrap()
            .user = "former-user".into();
        assert_eq!(
            actor.resolve_transit(host).unwrap().login_id(),
            FORWARD_LOGIN
        );
        assert!(actor.resolve_login(host, None).is_err());
    });
}

#[test]
fn forward_keeps_the_explicit_account_through_first_host_approval() {
    for decision in [Decision::Once, Decision::Always] {
        let fixture = forwarding_fixture();
        let request = fixture.request(forward_start(Some(FORWARD_LOGIN))).unwrap();
        let id = request["operationId"].as_str().unwrap();
        let pending = &view(&fixture.state)["pending"][0];
        assert_eq!(pending["candidates"][0]["selectedLogin"], FORWARD_LOGIN);
        assert!(pending["candidates"][0]["accountChoices"].is_null());
        decide_selected(
            &fixture.state,
            id,
            decision,
            BTreeSet::from(["development".into()]),
        )
        .unwrap();
        let resumed = fixture.request(Command::Wait { id: id.into() }).unwrap();
        assert_eq!(resumed["operationId"], id);
        assert_eq!(resumed["decision"]["loginId"], FORWARD_LOGIN, "{resumed}");
        if resumed["status"] == "waiting_for_approval" {
            decide(&fixture.state, id, Decision::Once).unwrap();
        }
        let starting = fixture.request(Command::Wait { id: id.into() }).unwrap();
        assert_eq!(starting["status"], "starting");
        assert_eq!(starting["decision"]["loginId"], FORWARD_LOGIN);
    }
}

#[test]
fn listening_forward_uses_its_actual_login_for_status_and_open() {
    let fixture = forwarding_fixture();
    let mut cfg = fixture.state.config.lock().unwrap();
    cfg.rules[0].service_protocol = Some(crate::model::ServiceProtocol::Vnc);
    let mut active = cfg.rules[0].clone();
    active.login_identity_id = Some(FORWARD_LOGIN.into());
    let endpoint = cfg.hosts[0].login(Some(FORWARD_LOGIN)).unwrap();
    drop(cfg);
    fixture.edit(|actor, hosts| {
        authorize(actor, &hosts[0], None, false, false);
        authorize(actor, &hosts[0], Some(FORWARD_LOGIN), false, false);
    });
    let id = active.id.clone();
    let generation = "agent:fixture:run";
    fixture
        .state
        .runtime_rules
        .lock()
        .unwrap()
        .insert(id.clone(), active);
    fixture
        .state
        .generations
        .lock()
        .unwrap()
        .insert(id.clone(), generation.into());
    fixture.state.runtimes.lock().unwrap().insert(
        id.clone(),
        crate::model::Runtime {
            run_id: generation.into(),
            rule_id: id.clone(),
            status: "listening".into(),
            host_snapshot: Some(endpoint),
            bound_port: Some(45900),
            ..Default::default()
        },
    );
    let status = fixture
        .request(Command::ForwardStatus { id: id.clone() })
        .unwrap();
    assert_eq!(status["openServiceButton"]["enabled"], true);
    assert_eq!(status["configurationChanged"], false);
    let open = |vnc| {
        fixture.request(Command::OpenService {
            vnc,
            service: None,
            forward: Some(id.clone()),
            browser: None,
        })
    };
    let request = open(false).unwrap();
    let receipt = fixture
        .request(Command::Wait {
            id: request["operationId"].as_str().unwrap().into(),
        })
        .unwrap();
    assert_eq!(receipt["decision"]["loginId"], FORWARD_LOGIN);
    fixture.state.config.lock().unwrap().rules[0].service_protocol = None;
    assert_eq!(open(false).unwrap_err(), "service_protocol_required");
    let request = open(true).unwrap();
    let pending = view(&fixture.state);
    let review = pending["pending"]
        .as_array()
        .unwrap()
        .iter()
        .find(|review| review["id"] == request["operationId"])
        .unwrap();
    assert_eq!(
        review["summary"]["runtime"]["resource"]["serviceUrl"],
        "vnc://127.0.0.1:45900/"
    );
    assert_eq!(
        review["summary"]["runtime"]["resource"]["client"],
        "oriassh"
    );
    fixture.state.config.lock().unwrap().rules[0].service_protocol =
        Some(crate::model::ServiceProtocol::Https);
    assert_eq!(open(true).unwrap_err(), "vnc_protocol_mismatch");
    fixture.state.config.lock().unwrap().rules[0].service_protocol = None;
    fixture.edit(|actor, _| {
        actor
            .account_policies
            .get_mut("development")
            .unwrap()
            .accounts
            .get_mut(FORWARD_LOGIN)
            .unwrap()
            .mode = Mode::Deny;
    });
    assert_eq!(open(true).unwrap_err(), "account_not_allowed");
}

#[test]
fn service_actions_and_connect_keep_pinned_and_forwarding_accounts_separate() {
    let fixture = forwarding_fixture();
    let primary = crate::model::primary_login_id("development");
    fixture.edit(|actor, hosts| {
        authorize(actor, &hosts[0], None, false, false);
        authorize(actor, &hosts[0], Some(FORWARD_LOGIN), false, false);
    });
    let service = serde_json::from_value(json!({
        "id":"viewer","name":"Viewer","hostIds":["development"],"ruleIds":["vnc"],"port":5900,
        "revision":"v1","noLocalEnvironment":true,"directProtocol":"vnc",
        "actions":[{"id":"start","kind":"custom","label":"Start","command":"fixture-viewer",
            "timeoutSecs":10,"successCodes":[0],"confirm":true}]
    }))
    .unwrap();
    fixture.state.config.lock().unwrap().services.push(service);
    let call = |op: &str, login: Option<&str>| {
        let body = match op {
            "servicerun" => {
                json!({"op":op,"id":"viewer","host":"development","action":"start","login":login})
            }
            "serviceconnect" => json!({"op":op,"id":"viewer","forward":"vnc","login":login}),
            _ => json!({"op":op,"id":"viewer","host":"development","login":login}),
        };
        fixture.request(serde_json::from_value(body).unwrap())
    };
    let review = |request: Value| {
        view(&fixture.state)["pending"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == request["operationId"])
            .unwrap()["summary"]
            .clone()
    };
    fixture.state.config.lock().unwrap().services[0]
        .control
        .start_action_id = Some("start".into());
    for op in ["servicerun", "serviceopendirect", "serviceconnect"] {
        if op == "serviceopendirect" {
            let request = call(op, None).unwrap();
            let pending = view(&fixture.state);
            let card = pending["pending"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == request["operationId"])
                .unwrap();
            assert_eq!(
                card["candidates"][0]["accountChoices"]
                    .as_array()
                    .unwrap()
                    .len(),
                2
            );
            assert!(card["candidates"][0]["selectedLogin"].is_null());
        } else {
            assert_eq!(call(op, None).unwrap_err(), "account_selection_required");
        }
        let summary = review(call(op, Some(FORWARD_LOGIN)).unwrap());
        assert_eq!(summary["target"]["loginId"], FORWARD_LOGIN);
    }
    fixture.state.config.lock().unwrap().services[0]
        .login_by_host
        .insert("development".into(), primary.clone());
    for op in ["servicerun", "serviceopendirect"] {
        assert_eq!(
            call(op, Some(FORWARD_LOGIN)).unwrap_err(),
            "service_account_mismatch"
        );
        assert_eq!(
            review(call(op, None).unwrap())["target"]["loginId"],
            primary
        );
    }
    let workflow = review(call("serviceconnect", Some(FORWARD_LOGIN)).unwrap());
    assert_eq!(workflow["target"]["loginId"], primary);
    assert_eq!(
        workflow["runtime"]["resource"]["workflow"]["route"][0]["loginId"],
        FORWARD_LOGIN
    );
}

#[test]
fn terminal_last_reads_the_selected_accounts_command_block() {
    let fixture = forwarding_fixture();
    fixture.edit(|actor, hosts| {
        for (session_id, login) in [
            ("desktop-primary", None),
            ("desktop-operator", Some(FORWARD_LOGIN)),
        ] {
            let endpoint = authorize(actor, &hosts[0], login, false, false);
            let route = read_agent_route(actor, hosts, &endpoint).unwrap();
            let pane = serde_json::from_value(json!({
                "id":session_id,"requestId":session_id,"clientId":"desktop","hostId":"development",
                "hostName":"development","endpoint":"loopback","routeHostIds":["development"],
                "loginId":login,"label":"test","phase":"running","revision":1,
                "startedAt":1,"submitted":true,"cols":80,"rows":24
            }))
            .unwrap();
            let _ = fixture.state.terminals.register(pane).unwrap();
            fixture
                .state
                .terminals
                .bind_command_route(session_id, route);
            fixture
                .state
                .terminals
                .record_command(
                    session_id,
                    "desktop",
                    "whoami".into(),
                    "/fixture".into(),
                    endpoint.user,
                    false,
                )
                .unwrap();
        }
    });
    fixture.state.terminals.select_pane_groups(vec![vec![
        "desktop-primary".into(),
        "desktop-operator".into(),
    ]]);
    fixture
        .state
        .terminals
        .select_panes(vec!["desktop-primary".into(), "desktop-operator".into()]);
    let panes = fixture.request(Command::TerminalPanes).unwrap();
    assert_eq!(panes["sessions"].as_array().unwrap().len(), 2, "{panes}");
    let last = |login: Option<&str>| {
        fixture.request(Command::TerminalLast {
            host: "development".into(),
            login: login.map(str::to_owned),
        })
    };
    assert_eq!(last(None).unwrap_err(), "account_selection_required");
    let started = last(Some(FORWARD_LOGIN)).unwrap();
    let id = started["operationId"].as_str().unwrap();
    let requests = fixture.state.agent_requests.lock().unwrap();
    let Work::Remote(job) = &requests.entries[id].work else {
        panic!("expected terminal read")
    };
    let mut reply = json!({"status":"completed"});
    job.receipt_scope()
        .load_desktop_commands(&fixture.state, OWNER, &mut reply)
        .unwrap();
    assert_eq!(reply["result"]["output"], "operator");
}

#[test]
fn full_ssh_uses_the_dedicated_default_and_keeps_terminal_and_configuration_independent() {
    let mut endpoint = host("development", "administrator");
    let login = new_id();
    endpoint.logins.push(LoginIdentity {
        id: login.clone(),
        label: "Dedicated".into(),
        user: "agent-dev".into(),
        auth_method: AuthMethod::Agent,
        identity_files: vec![],
    });
    let fixture = Fixture::new(vec![endpoint]);
    fixture.edit(|actor, hosts| {
        actor.ssh_preset = Some(Preset::Full);
        actor.software_preset = Some(Preset::ReadOnly);
        let target = authorize(actor, &hosts[0], Some(&login), true, false);
        let route = read_agent_route(actor, hosts, &target).unwrap();
        let grant = actor.account_grant_mut(&target).unwrap();
        grant.ssh_route = route;
        grant.modes.insert(Capability::TerminalOpen, Mode::Deny);
        assert_eq!(
            actor.resolve_login(&hosts[0], None).unwrap().user,
            "agent-dev"
        );
    });

    assert_eq!(
        fixture.request(exec("development", "/bin/true")).unwrap()["status"],
        "starting"
    );
    assert_eq!(
        fixture
            .request(Command::TerminalOpen {
                host: "development".into()
            })
            .unwrap_err(),
        "denied"
    );
    assert_eq!(
        fixture
            .request(Command::ExecAs {
                host: "development".into(),
                login: crate::model::primary_login_id("development"),
                argv: vec!["/usr/bin/id".into()],
            })
            .unwrap_err(),
        "account_not_allowed"
    );
    assert_eq!(
        fixture
            .request(Command::Preview {
                draft: serde_json::from_value(json!({
                    "host": {"name":"Another", "address":"127.0.0.1", "user":"fixture"}
                }))
                .unwrap()
            })
            .unwrap_err(),
        "denied"
    );
}

#[test]
fn pending_approval_expires_when_the_account_or_route_changes() {
    let fixture = Fixture::new(vec![host("production", "observer")]);
    fixture.edit(|actor, hosts| {
        let endpoint = authorize(actor, &hosts[0], None, true, false);
        let route = read_agent_route(actor, hosts, &endpoint).unwrap();
        actor.account_grant_mut(&endpoint).unwrap().ssh_route = route;
    });
    let pending = fixture.request(exec("production", "/bin/true")).unwrap();
    assert_eq!(pending["status"], "waiting_for_approval");
    let id = pending["operationId"].as_str().unwrap();
    fixture.state.config.lock().unwrap().hosts[0].port = 22222;
    assert!(decide(&fixture.state, id, Decision::Once).is_err());

    let pending = fixture.request(exec("production", "/bin/true")).unwrap();
    assert_eq!(pending["status"], "waiting_for_approval");
    let id = pending["operationId"].as_str().unwrap();
    fixture.edit(|actor, hosts| {
        actor
            .account_policies
            .get_mut("production")
            .unwrap()
            .accounts
            .get_mut(&hosts[0].login_id())
            .unwrap()
            .mode = Mode::Deny;
    });
    assert!(decide(&fixture.state, id, Decision::Once).is_err());
    assert_eq!(
        fixture
            .request(exec("production", "/usr/bin/id"))
            .unwrap_err(),
        "account_not_allowed"
    );
}

#[test]
fn relay_requires_both_accounts_and_transit_cannot_be_used_as_a_target() {
    let mut jump = host("jump", "desktop-jump");
    let jump_login = new_id();
    jump.logins.push(LoginIdentity {
        id: jump_login.clone(),
        label: "Transit only".into(),
        user: "agent-jump".into(),
        auth_method: AuthMethod::Agent,
        identity_files: vec![],
    });
    let mut source = host("source", "agent-source");
    source.proxy_jump = Some(jump.id.clone());
    let target = host("destination", "agent-destination");
    let fixture = Fixture::new(vec![jump, source, target]);
    fixture.edit(|actor, hosts| {
        authorize(actor, &hosts[0], Some(&jump_login), false, true);
        for host in &hosts[1..] {
            let endpoint = authorize(actor, host, None, true, false);
            let route = read_agent_route(actor, hosts, &endpoint).unwrap();
            let grant = actor.account_grant_mut(&endpoint).unwrap();
            grant.ssh_route = route.clone();
            grant.add_directory(route, "/fixture".into()).unwrap();
        }
        let endpoint = actor.resolve_login(&hosts[1], None).unwrap();
        let route = remote::resolved_route(actor, hosts, &endpoint).unwrap();
        assert_eq!(route[0].login_id(), jump_login);
        assert_eq!(route[0].user, "agent-jump");
    });
    assert_eq!(
        fixture.request(exec("source", "/usr/bin/id")).unwrap()["status"],
        "starting"
    );
    assert_eq!(
        fixture
            .request(Command::ExecAs {
                host: "jump".into(),
                login: jump_login.clone(),
                argv: vec!["/usr/bin/id".into()],
            })
            .unwrap_err(),
        "account_not_allowed"
    );

    let relay = || Command::Relay {
        source_host: "source".into(),
        source: "/fixture/data".into(),
        target_host: "destination".into(),
        destination: "/fixture".into(),
    };
    fixture.edit(|actor, hosts| {
        let endpoint = actor.resolve_login(&hosts[2], None).unwrap();
        actor
            .account_grant_mut(&endpoint)
            .unwrap()
            .modes
            .insert(Capability::FileWrite, Mode::Deny);
    });
    assert_eq!(fixture.request(relay()).unwrap_err(), "denied");
    fixture.edit(|actor, hosts| {
        let endpoint = actor.resolve_login(&hosts[2], None).unwrap();
        actor
            .account_grant_mut(&endpoint)
            .unwrap()
            .modes
            .remove(&Capability::FileWrite);
    });
    assert_eq!(fixture.request(relay()).unwrap()["status"], "starting");
    fixture.edit(|actor, _| {
        actor
            .account_policies
            .get_mut("jump")
            .unwrap()
            .accounts
            .get_mut(&jump_login)
            .unwrap()
            .transit = false;
    });
    assert_eq!(
        fixture.request(relay()).unwrap_err(),
        "transit_account_not_allowed"
    );
}

#[test]
fn relay_uses_download_and_upload_permissions_without_a_separate_setting() {
    let fixture = Fixture::new(vec![
        host("source", "reader"),
        host("destination", "writer"),
    ]);
    fixture.edit(|actor, hosts| {
        actor.general_modes.insert(Capability::Relay, Mode::Deny);
        for host in hosts {
            let endpoint = authorize(actor, host, None, true, false);
            let route = read_agent_route(actor, hosts, &endpoint).unwrap();
            let grant = actor.account_grant_mut(&endpoint).unwrap();
            grant.ssh_route = route.clone();
            grant.add_directory(route, "/fixture".into()).unwrap();
            grant.modes.insert(Capability::Relay, Mode::Deny);
        }
    });
    let settings = view(&fixture.state)["agents"][0].clone();
    assert!(settings["generalModes"].get("relay").is_none());
    assert!(settings["sshDefaults"].get("relay").is_none());
    assert!(
        settings["accountPolicies"]["source"]["accounts"][0]["modes"]
            .get("relay")
            .is_none()
    );
    let relay = || Command::Relay {
        source_host: "source".into(),
        source: "/fixture/data".into(),
        target_host: "destination".into(),
        destination: "/fixture".into(),
    };
    let set_mode = |index: usize, cap, mode| {
        fixture.edit(|actor, hosts| {
            let endpoint = actor.resolve_login(&hosts[index], None).unwrap();
            actor
                .account_grant_mut(&endpoint)
                .unwrap()
                .modes
                .insert(cap, mode);
        });
    };
    assert_eq!(fixture.request(relay()).unwrap()["status"], "starting");

    set_mode(0, Capability::Download, Mode::Deny);
    assert_eq!(fixture.request(relay()).unwrap_err(), "denied");
    set_mode(0, Capability::Download, Mode::Allow);
    set_mode(1, Capability::Upload, Mode::Deny);
    assert_eq!(fixture.request(relay()).unwrap_err(), "denied");
    set_mode(1, Capability::Upload, Mode::Allow);

    set_mode(0, Capability::Download, Mode::Ask);
    let pending = fixture.request(relay()).unwrap();
    assert_eq!(pending["status"], "waiting_for_approval");
    let id = pending["operationId"].as_str().unwrap();
    let settings = view(&fixture.state);
    let review = settings["pending"]
        .as_array()
        .unwrap()
        .iter()
        .find(|review| review["id"] == id)
        .unwrap();
    assert_eq!(review["summary"]["runtime"]["cap"], "upload");
    assert_eq!(review["canRemember"], false);
    set_mode(1, Capability::Upload, Mode::Deny);
    assert!(decide(&fixture.state, id, Decision::Once).is_err());
}

#[test]
fn explicitly_selected_file_and_task_accounts_have_separate_directory_grants() {
    let mut endpoint = host("workspace", "agent-default");
    let alternate = new_id();
    endpoint.logins.push(LoginIdentity {
        id: alternate.clone(),
        label: "Other project".into(),
        user: "agent-alternate".into(),
        auth_method: AuthMethod::Agent,
        identity_files: vec![],
    });
    let fixture = Fixture::new(vec![endpoint]);
    fixture.edit(|actor, hosts| {
        let default = authorize(actor, &hosts[0], None, true, false);
        let other = authorize(actor, &hosts[0], Some(&alternate), false, false);
        for (host, directory) in [(default, "/first"), (other, "/second")] {
            let route = read_agent_route(actor, hosts, &host).unwrap();
            let grant = actor.account_grant_mut(&host).unwrap();
            grant.ssh_route = route.clone();
            grant.add_directory(route, directory.into()).unwrap();
        }
    });
    let file = |path: &str| Command::FileAs {
        host: "workspace".into(),
        login: alternate.clone(),
        path: path.into(),
        kind: remote::FileOp::List,
        offset: 0,
    };
    assert_eq!(
        fixture.request(file("/second")).unwrap()["status"],
        "starting"
    );
    assert_eq!(
        fixture.request(file("/first")).unwrap()["status"],
        "waiting_for_approval"
    );

    let project = |root: &str| Command::TaskOpenDirectoryAs {
        host: "workspace".into(),
        login: alternate.clone(),
        root: root.into(),
        options: remote::project::DirectoryOptions::default(),
    };
    assert_eq!(
        fixture.request(project("/second")).unwrap()["status"],
        "starting"
    );
    assert_eq!(
        fixture.request(project("/first")).unwrap()["status"],
        "waiting_for_approval"
    );
}

#[test]
fn service_approval_survives_display_edits_and_is_bound_to_the_command_and_route() {
    let fixture = Fixture::new(vec![host("deployment", "deployer")]);
    let service: crate::commands::Service = serde_json::from_value(json!({
        "id":"release", "name":"Release service", "hostIds":["deployment"], "ruleIds":[],
        "revision":"display-1", "noLocalEnvironment":true, "actions":[{
            "id":"inspect", "kind":"custom", "label":"Inspect", "command":"/bin/true",
            "timeoutSecs":10, "successCodes":[0], "confirm":false
        }]
    }))
    .unwrap();
    let mut config = fixture.state.config.lock().unwrap();
    config.services.push(service.clone());
    drop(config);
    fixture.edit(|actor, hosts| {
        let endpoint = authorize(actor, &hosts[0], None, true, false);
        let route = read_agent_route(actor, hosts, &endpoint).unwrap();
        let revision =
            remote::service_action_revision(&remote::service_policy_revision(&service), &route);
        actor.account_grant_mut(&endpoint).unwrap().ssh_route = route;
        actor
            .remember_service_action(&endpoint, "release", "inspect", &revision, Mode::Allow)
            .unwrap();
    });

    let start = || Command::ServiceRun {
        login: None,
        id: "release".into(),
        host: "deployment".into(),
        action: "inspect".into(),
    };
    assert_eq!(fixture.request(start()).unwrap()["status"], "starting");
    {
        let mut config = fixture.state.config.lock().unwrap();
        let service = &mut config.services[0];
        service.name = "Display name".into();
        service.actions[0].label = "Display label".into();
        service.revision = "display-2".into();
    }
    assert_eq!(fixture.request(start()).unwrap()["status"], "starting");
    fixture.state.config.lock().unwrap().hosts[0].port = 22222;
    assert_eq!(
        fixture.request(start()).unwrap()["status"],
        "waiting_for_approval"
    );
    {
        let mut config = fixture.state.config.lock().unwrap();
        config.hosts[0].port = 22221;
        config.services[0].actions[0].command = "/bin/false".into();
    }
    assert_eq!(
        fixture.request(start()).unwrap()["status"],
        "waiting_for_approval"
    );
}

#[test]
fn first_project_approves_the_account_and_directory_in_one_operation() {
    for decision in [Decision::Once, Decision::Always] {
        let fixture = Fixture::new(vec![host("development", "agent-dev")]);
        let pending = fixture
            .request(Command::TaskOpenDirectory {
                host: "development".into(),
                root: "/fixture".into(),
                options: serde_json::from_value(json!({"tool":"npm","minutes":30})).unwrap(),
            })
            .unwrap();
        assert_eq!(pending["status"], "waiting_for_approval");
        let id = pending["operationId"].as_str().unwrap();
        decide_selected(
            &fixture.state,
            id,
            decision,
            BTreeSet::from(["development".into()]),
        )
        .unwrap();
        let ready = fixture.request(Command::Wait { id: id.into() }).unwrap();
        assert_eq!(ready["status"], "starting", "{ready}");
        assert_eq!(ready["operationId"], id);
        fixture.edit(|actor, hosts| {
            let endpoint = actor.resolve_login(&hosts[0], None).unwrap();
            let persistent = directories(actor, hosts, &endpoint).is_some();
            assert_eq!(persistent, matches!(decision, Decision::Always));
        });
        if matches!(decision, Decision::Always) {
            let reopen = |root: &str| Command::TaskOpenDirectory {
                host: "development".into(),
                root: root.into(),
                options: serde_json::from_value(json!({"tool":"make","minutes":90})).unwrap(),
            };
            assert_eq!(
                fixture.request(reopen("/fixture/subdir")).unwrap()["status"],
                "starting"
            );
            assert_eq!(
                fixture.request(reopen("/fixture-other")).unwrap()["status"],
                "waiting_for_approval"
            );
            fixture.edit(|actor, hosts| {
                let endpoint = actor.resolve_login(&hosts[0], None).unwrap();
                actor
                    .account_grant_mut(&endpoint)
                    .unwrap()
                    .modes
                    .insert(Capability::Develop, Mode::Ask);
            });
            let session = fixture.request(reopen("/fixture")).unwrap();
            let pending = view(&fixture.state);
            let review = pending["pending"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == session["operationId"])
                .unwrap();
            assert_eq!(
                review["summary"]["runtime"]["resource"]["directoryGranted"],
                true
            );
            assert_eq!(review["canRemember"], false);
        }
    }
}

#[test]
fn first_project_binds_the_chosen_login_and_ignores_the_desktop_default() {
    let mut h = host("development", "administrator");
    let login = new_id();
    h.logins.push(LoginIdentity {
        id: login.clone(),
        user: "dedicated".into(),
        label: "Agent only".into(),
        auth_method: AuthMethod::Agent,
        identity_files: Vec::new(),
    });
    let fixture = Fixture::new(vec![h]);
    let waiting = fixture
        .request(Command::TaskOpenDirectory {
            host: "development".into(),
            root: "/fixture".into(),
            options: remote::project::DirectoryOptions::default(),
        })
        .unwrap();
    let id = waiting["operationId"].as_str().unwrap();
    let pending = view(&fixture.state)["pending"].as_array().unwrap()[0].clone();
    assert_eq!(
        pending["candidates"][0]["accountChoices"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    decide_locked(
        &fixture.state,
        id,
        Decision::Always,
        BTreeSet::from(["development".into()]),
        BTreeMap::from([("development".into(), login)]),
        &mut fixture.state.agent_requests.lock().unwrap(),
    )
    .unwrap();
    assert_eq!(
        fixture.request(Command::Wait { id: id.into() }).unwrap()["status"],
        "starting"
    );
    fixture.edit(|actor, hosts| {
        let actual = actor.resolve_login(&hosts[0], None).unwrap();
        assert_eq!(actual.user, "dedicated");
        assert!(directories(actor, hosts, &actual)
            .unwrap()
            .contains("/fixture"));
        assert!(actor
            .resolve_login(
                &hosts[0],
                Some(&crate::model::primary_login_id("development"))
            )
            .is_err());
    });
}

#[test]
fn software_drafts_cannot_schedule_unattended_desktop_ssh() {
    let fixture = Fixture::new(vec![host("development", "agent-dev")]);
    fixture.edit(|actor, _| actor.software_preset = Some(Preset::Full));
    let reply = fixture
        .request(Command::Preview {
            draft: serde_json::from_value(json!({
                "hostId":"development","service":{"name":"web","port":8080},
                "forward":{"name":"Fixture","kind":"L","bindAddress":"127.0.0.1","bindPort":0,
                    "targetHost":"localhost","targetPort":8080,"autoConnect":true}
            }))
            .unwrap(),
        })
        .unwrap_err();
    assert_eq!(reply, "desktop_settings_required");
}

#[test]
fn starting_a_forward_to_open_a_service_checks_both_permissions_and_the_reviewed_target() {
    let fixture = forwarding_fixture();
    let service = serde_json::from_value(json!({
        "id":"viewer","name":"VNC","hostIds":["development"],"ruleIds":["vnc"],"port":5900,
        "revision":"v1","noLocalEnvironment":true,"directProtocol":"vnc","actions":[]
    }))
    .unwrap();
    fixture.state.config.lock().unwrap().services.push(service);
    fixture.edit(|agent, hosts| {
        authorize(agent, &hosts[0], Some(FORWARD_LOGIN), true, false);
    });
    let mode = |cap, mode| {
        fixture.edit(|agent, _| {
            agent.general_modes.insert(cap, mode);
        })
    };
    let open = |via: Option<&str>| {
        fixture.request(Command::ServiceOpenForward {
            id: "viewer".into(),
            forward: via.map(str::to_owned),
            login: None,
        })
    };
    for cap in [Capability::OpenService, Capability::RunLocal] {
        mode(cap, Mode::Deny);
        assert_eq!(open(None).unwrap_err(), "denied");
        mode(cap, Mode::Allow);
    }
    mode(Capability::RunLocal, Mode::Ask);
    let receipt = open(None).unwrap();
    assert_eq!(receipt["status"], "waiting_for_approval");
    let id = receipt["operationId"].as_str().unwrap();
    let pending = view(&fixture.state);
    let resource = &pending["pending"][0]["summary"]["runtime"]["resource"];
    assert_eq!(resource["startForward"], true);
    assert_eq!(resource["client"], "oriassh");
    assert_eq!(resource["targetPort"], 5900);
    fixture.state.config.lock().unwrap().rules[0].target_port = 5901;
    assert_eq!(
        decide_selected(
            &fixture.state,
            id,
            Decision::Once,
            BTreeSet::from(["development".into()])
        )
        .unwrap_err(),
        "scope_changed"
    );
    assert_eq!(open(Some("vnc")).unwrap_err(), "service_forward_required");
    fixture.state.config.lock().unwrap().rules[0].target_port = 5900;
    fixture.state.config.lock().unwrap().rules[0].target_host = "another-host.invalid".into();
    assert_eq!(open(Some("vnc")).unwrap_err(), "service_forward_required");
    fixture.state.config.lock().unwrap().rules[0].target_host = "127.0.0.1".into();
    fixture.state.config.lock().unwrap().rules[0].bind_address = "0.0.0.0".into();
    assert_eq!(open(Some("vnc")).unwrap_err(), "service_forward_required");
    {
        let mut cfg = fixture.state.config.lock().unwrap();
        cfg.rules[0].bind_address = "127.0.0.1".into();
        cfg.rules[0].no_remote_command = false;
    }
    assert_eq!(open(Some("vnc")).unwrap_err(), "service_forward_required");
    {
        let mut cfg = fixture.state.config.lock().unwrap();
        cfg.rules[0].no_remote_command = true;
        let mut other = cfg.rules[0].clone();
        other.id = "second".into();
        cfg.services[0].rule_ids.push(other.id.clone());
        cfg.rules.push(other);
    }
    assert_eq!(open(None).unwrap_err(), "ambiguous_forward");
    let approved = open(Some("vnc")).unwrap();
    let id = approved["operationId"].as_str().unwrap();
    decide(&fixture.state, id, Decision::Deny).unwrap();
    assert!(fixture.state.runtime_rules.lock().unwrap().is_empty());
}

#[test]
fn opening_an_existing_listener_uses_its_account_and_only_requires_open_permission() {
    let fixture = forwarding_fixture();
    let (active, endpoint) =
        {
            let mut cfg = fixture.state.config.lock().unwrap();
            cfg.services.push(serde_json::from_value(json!({
            "id":"viewer","name":"VNC","hostIds":["development"],"ruleIds":["vnc"],"port":5900,
            "revision":"v1","noLocalEnvironment":true,"directProtocol":"vnc","actions":[]
        })).unwrap());
            let mut rule = cfg.rules[0].clone();
            rule.login_identity_id = Some(FORWARD_LOGIN.into());
            (rule, cfg.hosts[0].login(Some(FORWARD_LOGIN)).unwrap())
        };
    let id = active.id.clone();
    let generation = "agent:fixture:opened";
    fixture
        .state
        .runtime_rules
        .lock()
        .unwrap()
        .insert(id.clone(), active);
    fixture
        .state
        .generations
        .lock()
        .unwrap()
        .insert(id.clone(), generation.into());
    fixture.state.runtimes.lock().unwrap().insert(
        id.clone(),
        crate::model::Runtime {
            run_id: generation.into(),
            rule_id: id.clone(),
            status: "listening".into(),
            bound_port: Some(46590),
            host_snapshot: Some(endpoint),
            ..Default::default()
        },
    );
    fixture.edit(|agent, hosts| {
        authorize(agent, &hosts[0], Some(FORWARD_LOGIN), false, false);
        agent.general_modes.insert(Capability::RunLocal, Mode::Deny);
        agent
            .general_modes
            .insert(Capability::OpenService, Mode::Ask);
    });
    let open = |login: Option<&str>| {
        fixture.request(Command::ServiceOpenForward {
            id: "viewer".into(),
            forward: Some(id.clone()),
            login: login.map(str::to_owned),
        })
    };
    assert_eq!(
        open(Some(&crate::model::primary_login_id("development"))).unwrap_err(),
        "forward_account_mismatch"
    );
    let request = open(None).unwrap();
    assert_eq!(request["status"], "waiting_for_approval");
    let pending = view(&fixture.state);
    let resource = &pending["pending"][0]["summary"]["runtime"]["resource"];
    assert!(resource["startForward"].is_null());
    assert_eq!(resource["serviceUrl"], "vnc://127.0.0.1:46590/");
    assert_eq!(resource["client"], "oriassh");
}

#[test]
fn service_approval_is_once_per_operation_or_remembered_for_only_the_selected_service_account() {
    for remember in [false, true] {
        let f = forwarding_fixture();
        f.edit(|actor, _| actor.host_default = Some(Mode::Ask));
        for (id, protocol, port) in [("viewer", "vnc", 5900), ("dashboard", "https", 443)] {
            f.state.config.lock().unwrap().services.push(serde_json::from_value(json!({
                "name":id, "id":id, "revision":"v1", "hostIds":["development"], "ruleIds":["vnc"],
                "directProtocol":protocol,"port":port,"actions":[],"noLocalEnvironment":true
            })).unwrap());
        }
        let open = |id: &str| {
            f.request(Command::ServiceOpenDirect {
                id: id.into(),
                host: "development".into(),
                login: None,
            })
            .unwrap()
        };
        let receipt = open("viewer");
        let id = receipt["operationId"].as_str().unwrap();
        let hosts = BTreeSet::from(["development".into()]);
        let accounts = BTreeMap::from([("development".into(), FORWARD_LOGIN.into())]);
        assert_eq!(receipt["status"], "waiting_for_approval");
        let card = &view(&f.state)["pending"][0];
        assert_eq!(card["serviceConsent"]["protocol"], "vnc");
        assert!(card["candidates"][0]["selectedLogin"].is_null());
        let decision = || {
            if remember {
                Decision::Always
            } else {
                Decision::Once
            }
        };
        assert_eq!(
            decide_selected(&f.state, id, decision(), hosts.clone()).unwrap_err(),
            "account_selection_required"
        );
        decide_locked(
            &f.state,
            id,
            decision(),
            hosts,
            accounts,
            &mut f.state.agent_requests.lock().unwrap(),
        )
        .unwrap();
        let started = f.request(Command::Wait { id: id.into() }).unwrap();
        assert_eq!(started["status"], "starting", "{started}");
        assert_eq!(started["decision"]["loginId"], FORWARD_LOGIN);
        f.edit(|actor, hosts| {
            assert!(actor.temporary_accounts.is_empty());
            if remember {
                let scope = &actor.account_policies["development"];
                assert!(scope.default_login.is_none());
                let account = &scope.accounts[FORWARD_LOGIN];
                assert!(account.service_access.is_some());
                assert_eq!(account.mode, Mode::Ask);
                assert!(account.grant.ssh_route.is_empty());
                let endpoint = hosts[0].login(Some(FORWARD_LOGIN)).unwrap();
                assert_eq!(
                    actor.ssh_mode_for(&endpoint, Capability::RunLocal),
                    Mode::Ask
                );
            } else {
                assert!(!actor.account_policies.contains_key("development"));
            }
        });
        let next = open("dashboard");
        assert_eq!(
            next["status"],
            if remember {
                "starting"
            } else {
                "waiting_for_approval"
            }
        );

        if remember {
            let revoke = || {
                let revision = f.state.config.lock().unwrap().agent_access.revision;
                edit_policy(
                    &f.state,
                    revision,
                    Edit::RevokeServiceAccess {
                        agent: OWNER.into(),
                        host: "development".into(),
                        login: FORWARD_LOGIN.into(),
                    },
                )
                .unwrap();
            };
            revoke();
            let renewed = open("viewer");
            let review_id = renewed["operationId"].as_str().unwrap();
            assert_ne!(review_id, id);
            let pending = view(&f.state);
            let card = pending["pending"]
                .as_array()
                .unwrap()
                .iter()
                .find(|card| card["id"] == review_id)
                .unwrap();
            assert_eq!(card["canRemember"], true);
            decide_selected(
                &f.state,
                review_id,
                Decision::Always,
                BTreeSet::from(["development".into()]),
            )
            .unwrap();
            assert_eq!(open("dashboard")["status"], "starting");

            let cfg = f.state.config.lock().unwrap();
            let revision = cfg.agent_access.revision;
            let preview = permission_preview_key(&cfg, &f.state.configured_hosts(&cfg));
            drop(cfg);
            edit_policy(
                &f.state,
                revision,
                Edit::AccountPolicy {
                    agent: OWNER.into(),
                    host: "development".into(),
                    login: FORWARD_LOGIN.into(),
                    mode: Mode::Ask,
                    make_default: false,
                    transit: None,
                    preview: Some(preview),
                },
            )
            .unwrap();
            let prompt = open("viewer");
            let pending = view(&f.state);
            let card = pending["pending"]
                .as_array()
                .unwrap()
                .iter()
                .find(|card| card["id"] == prompt["operationId"])
                .unwrap();
            assert_eq!(card["canRemember"], false);
        }
        f.state.config.lock().unwrap().hosts[0].port += 1;
        assert_eq!(open("viewer")["status"], "waiting_for_approval");
    }
}

#[test]
fn changing_a_service_under_review_cannot_remember_a_different_endpoint() {
    let f = forwarding_fixture();
    f.state.config.lock().unwrap().services.push(
        serde_json::from_value(json!({
            "name":"Viewer", "id":"viewer", "revision":"v1","hostIds":["development"], "ruleIds":[],
            "port":5900,"directProtocol":"vnc","actions":[],"noLocalEnvironment":true
        }))
        .unwrap(),
    );
    let open = || {
        f.request(Command::ServiceOpenDirect {
            id: "viewer".into(),
            host: "development".into(),
            login: Some(FORWARD_LOGIN.into()),
        })
        .unwrap()
    };
    let denied = open();
    decide(
        &f.state,
        denied["operationId"].as_str().unwrap(),
        Decision::Deny,
    )
    .unwrap();
    let pending = open();
    f.state.config.lock().unwrap().services[0].port = Some(5901);
    assert_eq!(
        decide_selected(
            &f.state,
            pending["operationId"].as_str().unwrap(),
            Decision::Always,
            BTreeSet::from(["development".into()])
        )
        .unwrap_err(),
        "scope_changed"
    );
    f.edit(|actor, _| assert!(actor.account_policies.is_empty()));
}
