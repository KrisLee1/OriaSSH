//! Only metadata enters the reviewed scope. The body travels on SSH stdin.
use super::*;
use crate::{app::sessions, commands::quote_shell_word, tunnel};
use data_encoding::{BASE64, HEXLOWER};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};

const LIMIT: usize = 256 * 1024;
#[derive(Clone, Serialize)]
pub(in crate::app::agent) struct Upload {
    pub(super) size: usize,
    pub(super) hash: String,
    pub(super) expected: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) conflict: bool,
    #[serde(skip)]
    pub(super) bytes: Option<Arc<Vec<u8>>>,
}

fn token(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(in crate::app::agent) fn write_target(
    host: String,
    path: String,
    data: String,
    expected: Option<String>,
    login: Option<String>,
) -> Result<Target, String> {
    if data.len() > LIMIT.div_ceil(3) * 4 {
        return Err("input_too_large".into());
    }
    if expected.as_deref().is_some_and(|s| !token(s)) {
        return Err("invalid_version".into());
    }
    let bytes = BASE64.decode(data.as_bytes()).map_err(|_| "invalid_data")?;
    if bytes.len() > LIMIT {
        return Err("input_too_large".into());
    }
    let upload = Upload {
        size: bytes.len(),
        hash: HEXLOWER.encode(&Sha256::digest(&bytes)),
        expected,
        conflict: false,
        bytes: Some(Arc::new(bytes)),
    };
    Ok(Target::Write {
        host,
        login,
        path,
        upload,
    })
}

async fn reply(stream: &mut BufReader<impl AsyncRead + Unpin>) -> Result<String, String> {
    let mut bytes = Vec::new();
    stream
        .take(96)
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|_| "writer_unavailable")?;
    if bytes.pop() != Some(b'\n') {
        return Err("writer_unavailable".into());
    }
    String::from_utf8(bytes).map_err(|_| "writer_unavailable".into())
}

pub(super) async fn send(
    conn: &tunnel::Connection,
    root: &str,
    path: &str,
    upload: &Upload,
    valid: &sessions::Active,
    begin_commit: impl FnOnce() -> bool,
) -> Result<(&'static str, Value), String> {
    let selection = serde_json::to_vec(&(root, path, upload.size, &upload.hash, &upload.expected))
        .expect("write selection");
    commit(conn, valid, selection, Some(upload), begin_commit).await
}

pub(super) async fn mutate(
    conn: &tunnel::Connection,
    root: &str,
    path: &str,
    rename_to: Option<&str>,
    valid: &sessions::Active,
    begin_commit: impl FnOnce() -> bool,
) -> Result<(&'static str, Value), String> {
    let selection = serde_json::to_vec(&(root, path, rename_to)).expect("mutation selection");
    let (status, mut result) = commit(conn, valid, selection, None, begin_commit).await?;
    if status == "completed" {
        result = json!({"path":path,"renamedTo":rename_to});
    }
    Ok((status, result))
}

async fn commit(
    conn: &tunnel::Connection,
    valid: &sessions::Active,
    selection: Vec<u8>,
    upload: Option<&Upload>,
    begin_commit: impl FnOnce() -> bool,
) -> Result<(&'static str, Value), String> {
    let command = format!(
        "/usr/bin/python3 -I -S -c {} {}",
        quote_shell_word(include_str!("scoped_write.py")),
        quote_shell_word(&BASE64.encode(&selection))
    );
    let body = upload
        .map(|upload| upload.bytes.as_ref().ok_or("missing_body"))
        .transpose()?;
    let mut committing = false;
    let attempt = async {
        let channel = conn.open_session().await.map_err(|_| "channel_failed")?;
        if !valid() {
            return Err("denied".into());
        }
        channel
            .exec(true, command)
            .await
            .map_err(|_| "writer_unavailable")?;
        let mut stream = BufReader::new(channel.into_stream());
        let ready = reply(&mut stream).await?;
        if let Some(version) = ready.strip_prefix("exists ") {
            if upload.is_none_or(|upload| upload.expected.is_some()) || !token(version) {
                return Err("writer_unavailable".into());
            }
            return Ok(("error", json!({"code":"file_exists","version":version})));
        }
        if ready != "ready" {
            return Err(remote_error(&ready));
        }
        if !valid() {
            return Err("denied".into());
        }
        let writer = stream.get_mut();
        if let Some(body) = body {
            writer.write_all(body).await.map_err(|_| "upload_failed")?;
        }
        if !begin_commit() {
            return Err("denied".into());
        }
        committing = true;
        writer
            .write_all(b"!")
            .await
            .map_err(|_| "commit_unconfirmed")?;
        writer.flush().await.map_err(|_| "commit_unconfirmed")?;
        let ack = reply(&mut stream).await?;
        if ack == "done" {
            return Ok((
                "completed",
                upload.map_or(Value::Null, |upload| json!({"bytesWritten":upload.size,"sha256":upload.hash,"overwritten":upload.expected.is_some()})),
            ));
        }
        if matches!(
            ack.as_str(),
            "version_conflict" | "file_exists" | "unsafe_target" | "write_denied" | "file_missing"
        ) {
            return Ok(("error", json!({"code":ack})));
        }
        Err("commit_unconfirmed".into())
    };
    let outcome = tokio::time::timeout(Duration::from_secs(45), attempt)
        .await
        .unwrap_or_else(|_| Err("write_timeout".into()));
    if outcome.is_err() && committing {
        Ok((
            "unknown",
            json!({"code":"commit_unconfirmed","remoteOutcome":"unknown"}),
        ))
    } else {
        outcome
    }
}

fn remote_error(value: &str) -> String {
    match value {
        "version_conflict" | "file_exists" | "file_missing" | "unsafe_target" | "write_denied" => {
            value.into()
        }
        _ => "writer_unavailable".into(),
    }
}
