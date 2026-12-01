//! Loopback SSH + delayed HTTP readiness for isolated native desktop QA.
#[path = "../tests/common/service_server.rs"]
mod server;
#[tokio::main]
async fn main() {
    let (port, fixture, job) = server::start().await;
    let root = fixture.home.path().canonicalize().unwrap().join("reports");
    std::fs::create_dir(&root).unwrap();
    #[cfg(unix)]
    {
        std::fs::write(root.join("report.bin"), vec![0xfe; 32770]).unwrap();
        let outside = fixture.home.path().join("outside");
        std::fs::write(&outside, b"outside").unwrap();
        std::os::unix::fs::symlink(outside, root.join("link")).unwrap();
    }
    println!(
        "ISOLATED_SSH_PORT={port} HEALTH_PORT={} FIXTURE_ROOT={}",
        fixture.health_port,
        root.display()
    );
    tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()))
        .await
        .unwrap()
        .unwrap();
    fixture.shutdown.cancel();
    job.abort();
}
