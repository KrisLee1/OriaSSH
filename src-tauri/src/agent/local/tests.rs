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
        let request = self.request(target).unwrap();
        let id = request["operationId"].as_str().unwrap();
        if request["status"] == "waiting_for_approval" {
            super::super::decide(&self.state, id, Decision::Once).unwrap();
        }
        let (lease, nodes, target) = {
            let requests = self.state.agent_requests.lock().unwrap();
            let Work::Local(job) = &requests.entries[id].work else {
                panic!("local work expected")
            };
            (job.lease(id, OWNER), job.nodes.clone(), job.target.clone())
        };
        files::execute(&self.state, &lease, target, nodes)
            .unwrap()
            .1
    }
}

fn upload(bytes: &[u8], expected: Option<String>) -> Upload {
    Upload::from_encoded(BASE64.encode(bytes), expected).unwrap()
}

#[cfg(windows)]
#[test]
fn local_files_resolve_case_before_checking_the_exact_grant() {
    let fixture = Fixture::new();
    let alternate = fixture.path.with_file_name("WORKSPACE");
    if std::fs::create_dir(&alternate).is_ok() {
        // This volume supports two distinct spellings. Only one was granted.
        assert!(fixture
            .request(Target::File {
                path: alternate,
                kind: remote::FileOp::List,
                offset: 0
            })
            .is_err());
        return;
    }
    fixture.data(Target::Write {
        path: alternate.join("MiXeD.txt"),
        upload: upload(b"case", None),
    });
    let read = fixture.data(Target::File {
        path: alternate.join("mixed.TXT"),
        kind: remote::FileOp::Read,
        offset: 0,
    });
    assert_eq!(read["data"], BASE64.encode(b"case"));
    fixture.data(Target::Delete {
        paths: vec![alternate.join("MIXED.txt")],
    });
    assert!(!fixture.path.join("MiXeD.txt").exists());
}

#[test]
fn transfer_protection_includes_custom_keys_and_recursive_parents() {
    let fixture = Fixture::new();
    let workspace = fixture.state.path.parent().unwrap();
    let keys = fixture.path.join("external").join("profiles");
    let protected = protected_roots(workspace, Some(keys.clone())).unwrap();
    #[cfg(windows)]
    assert!(protected_path(
        &fixture.path.join("EXTERNAL").join("PROFILES"),
        &protected,
        true
    ));
    for path in [&keys, &keys.join("identity.key"), &fixture.path, workspace] {
        assert!(protected_path(
            &canonical_location(path).unwrap(),
            &protected,
            true
        ));
    }
    assert!(!protected_path(
        &fixture.path.join("external-sibling"),
        &protected,
        true
    ));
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
    let (status, result) = exec(
        &fixture.state,
        &lease,
        &argv,
        Some(&fixture.path),
        COMMAND_LIMIT,
    )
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
        exec(
            &fixture.state,
            &lease,
            &argv,
            Some(&fixture.path),
            COMMAND_LIMIT
        )
        .await
        .unwrap_err(),
        "scope_changed"
    );
}

#[cfg(windows)]
const FIXTURE_ARGV: &[&str] = &[
    "--exact",
    "app::agent::local::tests::windows_process_fixture",
    "--ignored",
    "--nocapture",
];

#[cfg(windows)]
#[test]
#[ignore = "spawned by the Windows process-tree regression"]
fn windows_process_fixture() {
    // The marker is set only in the isolated test's working directory.
    if !Path::new("windows-job-fixture").is_file() {
        return;
    }
    if std::env::var_os("ORIASSH_TEST_JOB_DESCENDANT").is_some() {
        std::thread::sleep(Duration::from_secs(30));
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(FIXTURE_ARGV)
        .env("ORIASSH_TEST_JOB_DESCENDANT", "1")
        .spawn()
        .unwrap();
    std::fs::write("descendant-pid", child.id().to_string()).unwrap();
    let _ = child.wait().unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn windows_command_cancel_and_timeout_terminate_descendants() {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };

    for cancel in [true, false] {
        let fixture = Fixture::new();
        std::fs::write(fixture.path.join("windows-job-fixture"), "").unwrap();
        let argv: Vec<_> = std::iter::once(
            std::env::current_exe()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
        )
        .chain(FIXTURE_ARGV.iter().map(|arg| (*arg).to_owned()))
        .collect();
        let pending = fixture
            .request(Target::Exec {
                argv: argv.clone(),
                cwd: Some(fixture.path.clone()),
            })
            .unwrap();
        assert_eq!(pending["status"], "waiting_for_approval");
        let id = pending["operationId"].as_str().unwrap();
        super::super::decide(&fixture.state, id, Decision::Once).unwrap();
        let lease = {
            let requests = fixture.state.agent_requests.lock().unwrap();
            let Work::Local(job) = &requests.entries[id].work else {
                panic!("local work expected")
            };
            job.lease(id, OWNER)
        };
        let ready = async {
            let pid = tokio::time::timeout(Duration::from_secs(4), async {
                loop {
                    if let Ok(text) = std::fs::read_to_string(fixture.path.join("descendant-pid")) {
                        if let Ok(pid) = text.parse::<u32>() {
                            break pid;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
            assert!(!handle.is_null(), "{}", std::io::Error::last_os_error());
            let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
            if cancel {
                lease.cancel.cancel();
            }
            handle
        };
        let (result, descendant) = tokio::join!(
            exec(
                &fixture.state,
                &lease,
                &argv,
                Some(&fixture.path),
                Duration::from_secs(5)
            ),
            ready,
        );
        let (phase, result) = result.unwrap();
        assert_eq!(phase, if cancel { "cancelled" } else { "expired" });
        assert_eq!(result["code"], phase);
        assert_eq!(
            unsafe { WaitForSingleObject(descendant.as_raw_handle(), 5_000) },
            WAIT_OBJECT_0
        );
    }
}
