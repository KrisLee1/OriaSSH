use super::*;

const OWNER: &str = "local-file-fixture";

struct Fixture {
    _temp: tempfile::TempDir,
    state: AppState,
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("workspace");
        let data = temp.path().join("state");
        std::fs::create_dir(&path).unwrap();
        std::fs::create_dir(&data).unwrap();
        let path = path.canonicalize().unwrap();
        let state = AppState::isolated(data.join("connections.json"));
        {
            let mut config = state.config.lock().unwrap();
            config.agent_access.enabled = true;
            let mut agent = Agent::new("Local fixture".into());
            agent.local_access = Mode::Allow;
            agent.local_preset = Some(Preset::HighRisk);
            agent.local_directories.insert(path.clone());
            config.agent_access.agents.insert(OWNER.into(), agent);
        }
        Self {
            _temp: temp,
            state,
            path,
        }
    }

    fn request(&self, request_target: Target) -> Result<Value, String> {
        let mut requests = self.state.agent_requests.lock().unwrap();
        let config = self.state.config.lock().unwrap();
        request(&self.state, &mut requests, OWNER, &config, request_target)
    }

    fn data(&self, target: Target) -> Value {
        let request = self.request(target.clone()).unwrap();
        let id = request["operationId"].as_str().unwrap();
        if request["status"] == "waiting_for_approval" {
            super::super::decide(&self.state, id, Decision::Once).unwrap();
        }
        let (lease, nodes) = {
            let requests = self.state.agent_requests.lock().unwrap();
            let Work::Local(job) = &requests.entries[id].work else {
                panic!("local work expected")
            };
            (job.lease(id, OWNER), job.nodes.clone())
        };
        files::execute(&self.state, &lease, target, nodes)
            .unwrap()
            .1
    }
}

fn upload(bytes: &[u8], expected: Option<String>) -> Upload {
    Upload::from_encoded(BASE64.encode(bytes), expected).unwrap()
}

#[test]
fn changed_local_target_finishes_the_waiting_approval() {
    let fixture = Fixture::new();
    let path = fixture.path.join("entry");
    std::fs::write(&path, b"original").unwrap();
    let reply = fixture
        .request(Target::Delete {
            paths: vec![path.clone()],
        })
        .unwrap();
    assert_eq!(reply["status"], "waiting_for_approval");
    let id = reply["operationId"].as_str().unwrap();
    std::fs::write(&path, b"updated contents").unwrap();

    assert_eq!(
        super::super::decide(&fixture.state, id, Decision::Once).unwrap_err(),
        "scope_changed"
    );
    let result = super::super::run(&fixture.state, OWNER, Command::Wait { id: id.into() }).unwrap();
    assert_eq!(
        result,
        json!({"status":"error","operationId":id,"code":"scope_changed"})
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"updated contents");
}

#[test]
fn cancelling_a_local_submission_reports_the_uncertain_outcome() {
    let fixture = Fixture::new();
    let reply = fixture
        .request(Target::Exec {
            argv: vec![if cfg!(windows) {
                "whoami".into()
            } else {
                "uname".into()
            }],
            cwd: None,
        })
        .unwrap();
    let id = reply["operationId"].as_str().unwrap();
    {
        let mut requests = fixture.state.agent_requests.lock().unwrap();
        let Work::Local(job) = &mut requests.entries.get_mut(id).unwrap().work else {
            panic!("local work expected");
        };
        job.result = json!({"submitted":true});
    }
    let cancelled =
        super::super::run(&fixture.state, OWNER, Command::Cancel { id: id.into() }).unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(
        cancelled["result"],
        json!({"submitted":true,"outcome":"unknown"})
    );
}

#[test]
fn new_local_access_asks_and_saved_explicit_modes_survive_reload() {
    let fixture = Fixture::new();
    let mut agent = Agent::new("New local Agent".into());
    agent.local_directories.insert(fixture.path.clone());
    assert_eq!(agent.local_mode(Capability::FileRead), Mode::Ask);
    {
        let mut config = fixture.state.config.lock().unwrap();
        config
            .agent_access
            .agents
            .insert(OWNER.into(), agent.clone());
    }
    assert_eq!(
        fixture
            .request(Target::File {
                path: fixture.path.clone(),
                kind: remote::FileOp::List,
                offset: 0,
            })
            .unwrap()["status"],
        "waiting_for_approval"
    );

    let mut historical = serde_json::to_value(&agent).unwrap();
    historical.as_object_mut().unwrap().remove("local_access");
    let decoded: Agent = serde_json::from_value(historical).unwrap();
    assert_eq!(decoded.local_access, Mode::Ask);
    for mode in [Mode::Deny, Mode::Allow] {
        agent.local_access = mode;
        let decoded: Agent = serde_json::from_value(serde_json::to_value(&agent).unwrap()).unwrap();
        assert_eq!(decoded.local_access, mode);
    }
    assert_eq!(Mode::default(), Mode::Deny);
}

#[test]
fn versioned_write_read_rename_and_delete_inside_selected_directory() {
    let fixture = Fixture::new();
    let path = fixture.path.join("binary.dat");
    let original = [0, 65, 66, 255];
    let reply = fixture.data(Target::Write {
        path: path.clone(),
        upload: upload(&original, None),
    });
    let version = reply["version"].as_str().unwrap().to_owned();
    let reply = fixture.data(Target::File {
        path: path.clone(),
        kind: remote::FileOp::Read,
        offset: 1,
    });
    assert_eq!(reply["version"], version);
    assert_eq!(
        BASE64
            .decode(reply["data"].as_str().unwrap().as_bytes())
            .unwrap(),
        original[1..]
    );
    let stale = fixture.data(Target::Write {
        path: path.clone(),
        upload: upload(b"ignored", Some("1".repeat(64))),
    });
    assert_eq!(stale["code"], "version_conflict");
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let replacement = fixture.data(Target::Write {
        path: path.clone(),
        upload: upload(b"replacement", Some(version.clone())),
    });
    assert_ne!(replacement["version"], version);
    assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
    fixture.data(Target::Mutation {
        path,
        rename_to: Some("renamed.dat".into()),
    });
    let list = fixture.data(Target::File {
        path: fixture.path.clone(),
        kind: remote::FileOp::List,
        offset: 0,
    });
    assert_eq!(list["names"], json!(["renamed.dat"]));
    let removed = fixture.path.join("renamed.dat");
    fixture.data(Target::Delete {
        paths: vec![removed.clone()],
    });
    assert!(!removed.exists());
}

#[test]
fn rejects_unapproved_paths_and_revalidates_approved_content() {
    let fixture = Fixture::new();
    let outside = fixture.path.parent().unwrap().join("outside.txt");
    std::fs::write(&outside, b"outside").unwrap();
    assert_eq!(
        fixture
            .request(Target::File {
                path: outside,
                kind: remote::FileOp::Read,
                offset: 0
            })
            .unwrap_err(),
        "directory_required"
    );

    let file = fixture.path.join("target.txt");
    std::fs::write(&file, b"first").unwrap();
    let pending = fixture
        .request(Target::Delete {
            paths: vec![file.clone()],
        })
        .unwrap();
    let id = pending["operationId"].as_str().unwrap();
    std::fs::write(&file, b"replacement").unwrap();
    assert_eq!(
        super::super::decide(&fixture.state, id, Decision::Once).unwrap_err(),
        "scope_changed"
    );
    assert_eq!(std::fs::read(file).unwrap(), b"replacement");
}

#[cfg(unix)]
#[test]
fn does_not_follow_symlinks_or_hard_links() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let other = fixture.path.parent().unwrap().join("other");
    std::fs::create_dir(&other).unwrap();
    let secret = other.join("outside.txt");
    std::fs::write(&secret, b"isolated fixture").unwrap();
    symlink(&other, fixture.path.join("redirect")).unwrap();
    let hard = fixture.path.join("hard.txt");
    std::fs::hard_link(&secret, &hard).unwrap();
    let endpoint = fixture.path.join("endpoint.txt");
    symlink(secret, &endpoint).unwrap();
    for path in [fixture.path.join("redirect/outside.txt"), hard, endpoint] {
        assert!(fixture
            .request(Target::File {
                path,
                kind: remote::FileOp::Read,
                offset: 0
            })
            .is_err());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn direct_command_argv_output_and_revocation() {
    let fixture = Fixture::new();
    let argv = vec![
        "/usr/bin/printf".to_owned(),
        "%s".to_owned(),
        "literal; not a shell".to_owned(),
    ];
    let r = fixture
        .request(Target::Exec {
            argv: argv.clone(),
            cwd: Some(fixture.path.clone()),
        })
        .unwrap();
    assert_eq!(r["status"], "waiting_for_approval");
    let id = r["operationId"].as_str().unwrap();
    let again = fixture
        .request(Target::Exec {
            argv: argv.clone(),
            cwd: Some(fixture.path.clone()),
        })
        .unwrap();
    assert_eq!(again["operationId"], id);
    super::super::decide(&fixture.state, id, Decision::Once).unwrap();
    let lease = {
        let requests = fixture.state.agent_requests.lock().unwrap();
        let Work::Local(job) = &requests.entries[id].work else {
            panic!("local work expected")
        };
        job.lease(id, OWNER)
    };
    let (status, result) = exec(&fixture.state, &lease, &argv, Some(&fixture.path))
        .await
        .unwrap();
    assert_eq!(status, "completed");
    assert_eq!(result["stdout"]["data"], "literal; not a shell");
    assert_eq!(result["stderr"]["data"], "");
    {
        let mut config = fixture.state.config.lock().unwrap();
        config
            .agent_access
            .agents
            .get_mut(OWNER)
            .unwrap()
            .local_access = Mode::Deny;
    }
    assert!(!lease.valid(&fixture.state));
    assert_eq!(
        exec(&fixture.state, &lease, &argv, Some(&fixture.path))
            .await
            .unwrap_err(),
        "scope_changed"
    );
}
