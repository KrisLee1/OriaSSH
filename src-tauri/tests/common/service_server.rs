#![allow(dead_code)]
#[path = "posix_shell.rs"]
mod posix_shell;
#[path = "service_sftp.rs"]
mod service_sftp;
use russh::{
    keys::{Algorithm, PrivateKey},
    server::{self, Auth, Server as _, Session},
    Channel, ChannelId, Sig,
};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU16, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;

// Git for Windows on hosted runners need not bundle curl. Resolve the native
// system tool before clearing the fixture environment; never inherit a user's
// PATH, curl configuration or proxy settings.
fn curl_command(port: u16) -> String {
    #[cfg(windows)]
    let program = {
        let path = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/curl.exe");
        assert!(
            path.is_file(),
            "Windows HTTP fixtures require system curl.exe"
        );
        format!(
            "'{}'",
            path.to_string_lossy()
                .replace('\\', "/")
                .replace('\'', "'\\''")
        )
    };
    #[cfg(unix)]
    let program = "/usr/bin/curl";
    format!("{program} --disable --noproxy '*' --silent --show-error --fail --max-time 1 http://127.0.0.1:{port}/health")
}
#[derive(Clone)]
pub struct Fixture {
    pub calls: Arc<AtomicUsize>,
    pub history: Arc<Mutex<Vec<String>>>,
    pub home: Arc<tempfile::TempDir>,
    pub health_port: u16,
    pub foreground_port: Arc<AtomicU16>,
    pub shutdown: CancellationToken,
    children: Arc<Mutex<BTreeMap<ChannelId, CancellationToken>>>,
    foreground: BTreeMap<ChannelId, Arc<TcpListener>>,
    shells: std::collections::BTreeSet<ChannelId>,
    inputs: BTreeMap<ChannelId, tokio::sync::mpsc::Sender<Vec<u8>>>,
    channels: Arc<Mutex<BTreeMap<ChannelId, Channel<server::Msg>>>>,
}
impl server::Server for Fixture {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        Self {
            calls: self.calls.clone(),
            history: self.history.clone(),
            home: self.home.clone(),
            health_port: self.health_port,
            foreground_port: self.foreground_port.clone(),
            shutdown: self.shutdown.clone(),
            children: Default::default(),
            foreground: Default::default(),
            inputs: Default::default(),
            channels: Default::default(),
            shells: Default::default(),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for c in self.children.lock().unwrap().values() {
            c.cancel();
        }
    }
}
impl server::Handler for Fixture {
    type Error = russh::Error;
    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == "tester" && password == "isolated-test-only" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<server::Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.lock().unwrap().insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }
    async fn subsystem_request(
        &mut self,
        ch: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let channel = self.channels.lock().unwrap().remove(&ch);
        if let Some(channel) = channel.filter(|_| name == "sftp") {
            let root = self.home.path().canonicalize()?.join("reports");
            session.channel_success(ch)?;
            russh_sftp::server::run(channel.into_stream(), service_sftp::Downloads::new(root))
                .await;
        } else {
            session.channel_failure(ch)?;
        }
        Ok(())
    }
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<server::Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if host != "127.0.0.1" {
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        if let Ok(mut tcp) = TcpStream::connect((host, port as u16)).await {
            reply.accept().await;
            tokio::spawn(async move {
                let mut stream = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
            });
        } else {
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
        }
        Ok(())
    }
    async fn signal(
        &mut self,
        ch: ChannelId,
        signal: Sig,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if matches!(signal, Sig::TERM) && self.foreground.remove(&ch).is_some() {
            session.exit_signal_request(ch, Sig::TERM, false, "", "en")?;
            session.eof(ch)?;
            session.close(ch)?;
        }
        if let Some(c) = self.children.lock().unwrap().get(&ch) {
            c.cancel();
        }
        Ok(())
    }
    async fn channel_close(&mut self, ch: ChannelId, _: &mut Session) -> Result<(), Self::Error> {
        self.channels.lock().unwrap().remove(&ch);
        self.shells.remove(&ch);
        if let Some(c) = self.children.lock().unwrap().remove(&ch) {
            c.cancel();
        }
        Ok(())
    }
    async fn pty_request(
        &mut self,
        ch: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(ch)?;
        Ok(())
    }
    async fn shell_request(
        &mut self,
        ch: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.lock().unwrap().remove(&ch);
        self.shells.insert(ch);
        session.channel_success(ch)?;
        session.data(ch, b"fixture terminal ready\r\n".to_vec())?;
        Ok(())
    }
    async fn data(
        &mut self,
        ch: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.shells.contains(&ch) {
            if data == b"user-after-adopt\r" {
                std::fs::write(self.home.path().join("reports/desktop-typed"), b"ok")?;
            }
            session.data(ch, data.to_vec())?;
        }
        if let Some(input) = self.inputs.get(&ch) {
            let _ = input.send(data.to_vec()).await;
        }
        Ok(())
    }
    async fn channel_eof(&mut self, ch: ChannelId, _: &mut Session) -> Result<(), Self::Error> {
        self.inputs.remove(&ch);
        Ok(())
    }
    async fn exec_request(
        &mut self,
        ch: ChannelId,
        command: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.lock().unwrap().remove(&ch);
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.history
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(command).into_owned());
        if command == b"fixture-reject" {
            session.channel_failure(ch)?;
            return Ok(());
        }
        session.channel_success(ch)?;
        if command == b"fixture-exit-before-close" {
            session.exit_status_request(ch, 0)?;
            session.data(ch, b"late fixture output\n".to_vec())?;
            return Ok(());
        }
        if command == b"fixture-listen" {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            self.foreground_port
                .store(listener.local_addr().unwrap().port(), Ordering::SeqCst);
            self.foreground.insert(ch, Arc::new(listener));
            return Ok(());
        }
        if command == b"fixture-unknown" {
            session.eof(ch)?;
            session.close(ch)?;
            return Ok(());
        }
        if command == b"fixture-signal" {
            session.exit_signal_request(ch, Sig::TERM, false, "", "en")?;
            session.close(ch)?;
            return Ok(());
        }
        let token = CancellationToken::new();
        self.children.lock().unwrap().insert(ch, token.clone());
        let handle = session.handle();
        let health_port = self.health_port;
        // Only run our fixed handlers with a canonical base64 selection inside the fixture root.
        let root = self.home.path().canonicalize().unwrap().join("reports");
        let scoped = [
            include_str!("../../src/agent/remote/scoped_sftp.py"),
            include_str!("../../src/agent/remote/scoped_write.py"),
            include_str!("../../src/agent/remote/project_worker.py"),
        ]
        .iter()
        .any(|helper| {
            let escaped = helper.replace(char::from(39), r#"'"'"'"#);
            let prefix = format!("/usr/bin/python3 -I -S -c '{escaped}' '");
            let Some(selection) = std::str::from_utf8(command)
                .ok()
                .and_then(|s| s.strip_prefix(&prefix))
                .and_then(|s| s.strip_suffix(char::from(39)))
                .and_then(|s| data_encoding::BASE64.decode(s.as_bytes()).ok())
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            else {
                return false;
            };
            selection[0]
                .as_str()
                .is_some_and(|s| std::path::Path::new(s) == root)
                && selection[1]
                    .as_str()
                    .is_some_and(|s| std::path::Path::new(s).starts_with(&root))
        });
        let mut input = if scoped {
            let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            self.inputs.insert(ch, tx);
            Some(rx)
        } else {
            None
        };
        let quoted_root = format!(
            "'{}'",
            root.display()
                .to_string()
                .replace(char::from(39), r#"'"'"'"#)
        );
        let project_printf = format!(
            "cd -P {quoted_root} && [ \"$(pwd -P)\" = {quoted_root} ] && '/usr/bin/printf' 'fixed'"
        );
        let script = match command {
            cmd if cmd == project_printf.as_bytes() => project_printf,
            c if scoped => String::from_utf8(c.to_vec()).unwrap(),
            b"'fixture-once' '--json' '--help'" => {
                "printf 'once-ok'; printf 'once-error' >&2; exit 7".into()
            }
            b"'fixture-activity'" => {
                "while test ! -f reports/activity-complete; do sleep 0.1; done".into()
            }
            b"fixture-start" => "touch started; printf 'started\\n'".into(),
            b"fixture-stop" => "rm -f started; printf 'stopped\\n'".into(),
            b"vncserver -list" | b"'tigervncserver' '-list'" => "cat vnc-session-list".into(),
            b"'uname' '-s'" | b"'/usr/bin/uname' '-s'" => "uname -s".into(),
            b"'/usr/bin/printf' 'fixed'" => "printf 'fixed'".into(),
            b"fixture-status" => {
                "if test -f started; then printf 'running\\n'; else printf 'stopped\\n'; exit 3; fi"
                    .into()
            }
            b"fixture-json" => "printf '{\"state\":\"running\",\"ready\":false}'".into(),
            b"fixture-bad-json" => "printf '{\"state\":\"running\",\"unexpected\":true}'".into(),
            b"fixture-unmapped" => "exit 9".into(),
            b"fixture-health" => curl_command(health_port),
            // Windows can spend the entire short probe budget retrying a
            // refused socket. Keep this known closed-target fixture's mapping
            // stable without changing production exit-code interpretation.
            b"fixture-health-closed" if cfg!(windows) => format!(
                "{}; code=$?; if test \"$code\" = 28; then exit 7; else exit \"$code\"; fi",
                curl_command(1)
            ),
            b"fixture-health-closed" => curl_command(1),
            b"fixture-fail" => "printf 'failed\\n' >&2; exit 7".into(),
            b"fixture-hang" => "sleep 30".into(),
            b"fixture-large" => "dd if=/dev/zero bs=65536 count=48 2>/dev/null".into(),
            _ => "printf 'ok\\n'".into(),
        };
        let home = self.home.clone();
        tokio::spawn(async move {
            let mut process = {
                let mut p = posix_shell::command();
                p.args(["-c", &script])
                    .env_clear()
                    .env("HOME", home.path())
                    .env(
                        "PATH",
                        if cfg!(windows) {
                            "/mingw64/bin:/clangarm64/bin:/usr/bin:/bin"
                        } else {
                            "/usr/bin:/bin"
                        },
                    )
                    .current_dir(home.path());
                #[cfg(windows)]
                for name in ["SystemRoot", "WINDIR"] {
                    if let Some(value) = std::env::var_os(name) {
                        p.env(name, value);
                    }
                }
                p
            };
            process.stdin(if input.is_some() {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            });
            let mut child = process
                .kill_on_drop(true)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            if let (Some(mut rx), Some(mut stdin)) = (input.take(), child.stdin.take()) {
                tokio::spawn(async move {
                    use tokio::io::AsyncWriteExt;
                    while let Some(buf) = rx.recv().await {
                        if stdin.write_all(&buf).await.is_err() {
                            break;
                        }
                    }
                });
            }
            let mut out = child.stdout.take().unwrap();
            let mut err = child.stderr.take().unwrap();
            let stdout = handle.clone();
            let stderr = handle.clone();
            let readers = tokio::spawn(async move {
                tokio::join!(
                    async {
                        let mut b = [0; 8192];
                        loop {
                            let n = out.read(&mut b).await.unwrap();
                            if n == 0 {
                                break;
                            }
                            if stdout.data(ch, b[..n].to_vec()).await.is_err() {
                                break;
                            }
                        }
                    },
                    async {
                        let mut b = [0; 8192];
                        loop {
                            let n = err.read(&mut b).await.unwrap();
                            if n == 0 {
                                break;
                            }
                            if stderr.extended_data(ch, 1, b[..n].to_vec()).await.is_err() {
                                break;
                            }
                        }
                    }
                );
            });
            let code = tokio::select! {_=token.cancelled()=>{let _=child.kill().await;None},status=child.wait()=>status.ok().and_then(|s|s.code())};
            if code.is_some() {
                let _ = readers.await;
            } else {
                readers.abort();
            }
            if let Some(code) = code {
                let _ = handle.exit_status_request(ch, code as u32).await;
            }
            let _ = handle.eof(ch).await;
            let _ = handle.close(ch).await;
        });
        Ok(())
    }
}
pub async fn start() -> (u16, Fixture, tokio::task::JoinHandle<()>) {
    let health = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = Fixture {
        calls: Arc::new(AtomicUsize::new(0)),
        history: Default::default(),
        home: Arc::new(tempfile::tempdir().unwrap()),
        health_port: health.local_addr().unwrap().port(),
        foreground_port: Default::default(),
        shutdown: CancellationToken::new(),
        children: Default::default(),
        foreground: Default::default(),
        inputs: Default::default(),
        shells: Default::default(),
        channels: Default::default(),
    };
    let home = fixture.home.clone();
    let cancel = fixture.shutdown.clone();
    tokio::spawn(async move {
        let mut previously_started = false;
        loop {
            let accepted = tokio::select! {_=cancel.cancelled()=>break,r=health.accept()=>r};
            let Ok((mut stream, _)) = accepted else {
                break;
            };
            // Observe one not-ready response before accepting a retry, even on slow runners.
            let started = home.path().join("started").is_file();
            let ready = started && previously_started;
            previously_started = started;
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                let mut buf = [0; 2048];
                let _ = stream.read(&mut buf).await;
                let reply = if ready {
                    "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nready"
                } else {
                    "HTTP/1.1 503 Unavailable\r\nContent-Length: 7\r\nConnection: close\r\n\r\nloading"
                };
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = Arc::new(server::Config {
        keys: vec![PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()],
        auth_rejection_time: Duration::ZERO,
        ..Default::default()
    });
    let server = fixture.clone();
    let job = tokio::spawn(async move {
        let mut server = server;
        let _ = server.run_on_socket(config, &listener).await;
    });
    (port, fixture, job)
}
