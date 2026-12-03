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
                "hostId":"development",
                "forward":{"name":"Fixture","kind":"L","bindAddress":"127.0.0.1","bindPort":0,
                    "targetHost":"localhost","targetPort":8080,"autoConnect":true}
            }))
            .unwrap(),
        })
        .unwrap_err();
    assert_eq!(reply, "desktop_settings_required");
}
