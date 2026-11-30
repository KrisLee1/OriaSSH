//! Loopback SSH + delayed HTTP readiness for isolated native E3 QA only.
#[cfg(unix)]
#[path = "../tests/common/service_server.rs"]
mod server;
#[cfg(unix)]
#[tokio::main]
async fn main() {
    let (port, fixture, job) = server::start().await;
    let root = fixture.home.path().canonicalize().unwrap().join("reports");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("report.bin"), vec![0xfe; 32770]).unwrap();
    let outside = fixture.home.path().join("outside");
    std::fs::write(&outside, b"outside").unwrap();
    std::os::unix::fs::symlink(outside, root.join("link")).unwrap();
    println!(
        "ISOLATED_SSH_PORT={port} HEALTH_PORT={} READ_ROOT={}",
        fixture.health_port,
        root.display()
    );
    let _ = job.await;
}
#[cfg(not(unix))]
fn main() {
    eprintln!("The E3 manual fixture currently requires Unix.");
}
