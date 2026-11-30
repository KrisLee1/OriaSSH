use super::{build_window, Endpoint, Session, SshContext, Viewer, VncAttempt};
use crate::{app::AppState, model::Snapshot, native_message};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tauri::{ipc::Channel, AppHandle, Manager, State, WebviewWindow};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TabInfo {
    id: String,
    title: String,
    endpoint: String,
    host_id: Option<String>,
    ssh_user: Option<String>,
}

pub(super) struct Tab {
    info: TabInfo,
    binding: Vec<u8>,
    run: Option<String>,
    attempted: bool,
    viewer: Viewer,
}

impl Tab {
    pub(super) fn new(
        endpoint: Endpoint,
        context: SshContext,
        host_id: Option<String>,
        snapshot: &Snapshot,
    ) -> Result<Self, String> {
        let binding = endpoint.credential_binding(snapshot, &context)?.key;
        let host = snapshot
            .hosts
            .iter()
            .find(|h| Some(&h.id) == host_id.as_ref());
        let rule = match &context {
            SshContext::Forward(id) => snapshot.rules.iter().find(|r| &r.id == id),
            _ => None,
        };
        let run = rule
            .and_then(|r| snapshot.runtimes.iter().find(|rt| rt.rule_id == r.id))
            .map(|rt| rt.run_id.clone());
        let address = endpoint.address();
        let title = host
            .filter(|h| !h.name.is_empty())
            .map(|h| {
                let port = rule.map_or(endpoint.port, |r| r.target_port);
                format!("{} · {port}", h.name)
            })
            .unwrap_or_else(|| address.clone());
        Ok(Self {
            info: TabInfo {
                id: uuid::Uuid::new_v4().to_string(),
                title,
                endpoint: address,
                host_id,
                ssh_user: None,
            },
            binding,
            run,
            attempted: false,
            viewer: Viewer {
                endpoint,
                context,
                session: None,
            },
        })
    }

    fn stop(&mut self) {
        if let Some(session) = self.viewer.session.take() {
            session.cancel.cancel();
        }
    }
}
impl Drop for Tab {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Serialize)]
pub struct TabList {
    active: String,
    tabs: Vec<TabInfo>,
}

#[derive(Default)]
struct Desktop {
    tabs: Vec<Tab>,
    active: String,
    updates: Option<Channel<TabList>>,
}
impl Desktop {
    fn activate(&mut self, tab: Tab) {
        let existing = self
            .tabs
            .iter_mut()
            .find(|old| old.binding == tab.binding && old.info.host_id == tab.info.host_id);
        let selected = if let Some(old) = existing {
            if old.run != tab.run
                || old.viewer.endpoint != tab.viewer.endpoint
                || (old.attempted && old.viewer.session.is_none())
            {
                *old = tab;
            } else {
                old.info.title = tab.info.title.clone();
                // A card can provide more specific service context than a protocol link.
                if !matches!(tab.viewer.context, SshContext::External) {
                    old.viewer.context = tab.viewer.context.clone();
                }
            }
            &*old
        } else {
            self.tabs.push(tab);
            self.tabs.last().unwrap()
        };
        self.active = selected.info.id.clone();
        self.publish();
    }

    fn close(&mut self, id: &str) -> Result<(), String> {
        let index = self
            .tabs
            .iter()
            .position(|t| t.info.id == id)
            .ok_or_else(|| native_message::plain("vncTabMissing"))?;
        self.tabs.remove(index);
        if self.active == id {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| self.tabs.last())
                .map(|t| t.info.id.clone())
                .unwrap_or_default();
        }
        self.publish();
        Ok(())
    }

    fn list(&self) -> TabList {
        TabList {
            active: self.active.clone(),
            tabs: self.tabs.iter().map(|t| t.info.clone()).collect(),
        }
    }
    fn publish(&self) {
        if let Some(channel) = &self.updates {
            let _ = channel.send(self.list());
        }
    }
}

#[derive(Default)]
pub struct Viewers {
    // Window creation may synchronously call Tauri's document hooks. Never
    // hold the desktop registry lock while creating or focusing a window.
    open_lock: Mutex<()>,
    desktops: Mutex<HashMap<String, Desktop>>,
}
impl Viewers {
    pub(super) fn open(&self, app: &AppHandle, tab: Tab) -> Result<(), String> {
        let _serial = self.open_lock.lock().unwrap();
        let mut all = self.desktops.lock().unwrap();
        if let Some((wnd, desktop)) = all
            .iter_mut()
            .filter(|(_, d)| !d.tabs.is_empty())
            .find_map(|(label, d)| app.get_webview_window(label).map(|w| (w, d)))
        {
            desktop.activate(tab);
            drop(all);
            return wnd
                .show()
                .and_then(|_| wnd.unminimize())
                .and_then(|_| wnd.set_focus())
                .map_err(|e| e.to_string());
        }
        let label = format!("vnc-{}", uuid::Uuid::new_v4());
        all.entry(label.clone()).or_default().activate(tab);
        drop(all);
        build_window(app, &label).inspect_err(|_| self.remove(&label))
    }

    pub fn stop(&self, label: &str) {
        if let Some(desktop) = self.desktops.lock().unwrap().get_mut(label) {
            desktop.updates = None;
            for tab in &mut desktop.tabs {
                tab.stop();
            }
        }
    }
    pub fn remove(&self, label: &str) {
        self.desktops.lock().unwrap().remove(label);
    }
    pub(super) fn active_endpoint(&self, label: &str) -> Result<String, String> {
        let all = self.desktops.lock().unwrap();
        let desktop = all
            .get(label)
            .ok_or_else(|| native_message::plain("vncWindowMissing"))?;
        desktop
            .tabs
            .iter()
            .find(|t| t.info.id == desktop.active)
            .map(|t| t.info.endpoint.clone())
            .ok_or_else(|| native_message::plain("vncTabMissing"))
    }
    pub(super) fn begin(
        &self,
        label: &str,
        id: &str,
        state: &AppState,
        snapshot: &Snapshot,
        skip_saved: bool,
    ) -> Result<VncAttempt, String> {
        let mut all = self.desktops.lock().unwrap();
        let desktop = all
            .get_mut(label)
            .ok_or_else(|| native_message::plain("vncWindowMissing"))?;
        let tab = desktop
            .tabs
            .iter_mut()
            .find(|t| t.info.id == id)
            .ok_or_else(|| native_message::plain("vncTabMissing"))?;
        let view = &mut tab.viewer;
        let mut endpoint = view.endpoint.clone();
        if let SshContext::Forward(id) = &view.context {
            let rule = snapshot.rules.iter().find(|r| &r.id == id);
            let runtime = snapshot.runtimes.iter().find(|r| &r.rule_id == id);
            let (rule, runtime) = rule
                .zip(runtime)
                .ok_or_else(|| crate::native_message::plain("startForward"))?;
            let host = runtime
                .host_snapshot
                .as_ref()
                .ok_or_else(|| crate::native_message::plain("runningHostMissing"))?;
            let url = crate::service::forwarded_url(
                rule,
                host,
                runtime,
                crate::service::DirectProtocol::Vnc,
            )?;
            endpoint = Endpoint::parse(&url)?;
            tab.run = Some(runtime.run_id.clone());
        }
        let binding = endpoint.credential_binding(snapshot, &view.context)?;
        if binding.key != tab.binding {
            return Err(crate::native_message::plain("serviceHostChanged"));
        }
        let moved = endpoint != view.endpoint;
        if moved {
            tab.info.endpoint = endpoint.address();
            view.endpoint = endpoint;
        }
        let credential = crate::credentials::SUPPORTED
            .then(|| state.vnc_credential(&binding.key, binding.legacy.as_deref()));
        let ssh_user =
            view.context
                .service_user(&view.endpoint, snapshot, state.service_observations());
        let user_changed = ssh_user != tab.info.ssh_user;
        tab.info.ssh_user.clone_from(&ssh_user);
        tab.attempted = true;
        let attempt = VncAttempt {
            id: view.begin(credential, skip_saved),
            ssh_user,
        };
        if moved || user_changed {
            desktop.publish();
        }
        Ok(attempt)
    }

    pub(super) fn session(&self, label: &str, id: &str) -> Result<Arc<Session>, String> {
        self.desktops
            .lock()
            .unwrap()
            .get(label)
            .and_then(|d| {
                d.tabs
                    .iter()
                    .filter_map(|t| t.viewer.session.as_ref())
                    .find(|s| s.id == id)
            })
            .cloned()
            .ok_or_else(|| native_message::plain("vncSessionClosed"))
    }
    pub(super) fn end(&self, label: &str, id: &str) {
        if let Some(tab) = self.desktops.lock().unwrap().get_mut(label).and_then(|d| {
            d.tabs
                .iter_mut()
                .find(|t| t.viewer.session.as_ref().is_some_and(|s| s.id == id))
        }) {
            tab.stop();
        }
    }
}

#[tauri::command]
pub fn vnc_watch_tabs(
    window: WebviewWindow,
    viewers: State<'_, Viewers>,
    updates: Channel<TabList>,
) -> Result<(), String> {
    let mut all = viewers.desktops.lock().unwrap();
    let desktop = all
        .get_mut(window.label())
        .ok_or_else(|| native_message::plain("vncWindowMissing"))?;
    updates.send(desktop.list()).map_err(|e| e.to_string())?;
    desktop.updates = Some(updates);
    Ok(())
}
#[tauri::command]
pub fn vnc_select_tab(
    window: WebviewWindow,
    viewers: State<'_, Viewers>,
    tab_id: String,
) -> Result<(), String> {
    let mut all = viewers.desktops.lock().unwrap();
    let desktop = all
        .get_mut(window.label())
        .ok_or_else(|| native_message::plain("vncWindowMissing"))?;
    if !desktop.tabs.iter().any(|t| t.info.id == tab_id) {
        return Err(native_message::plain("vncTabMissing"));
    }
    desktop.active = tab_id;
    desktop.publish();
    Ok(())
}
#[tauri::command]
pub async fn vnc_close_tab(
    window: WebviewWindow,
    viewers: State<'_, Viewers>,
    tab_id: String,
) -> Result<(), String> {
    let _serial = viewers.open_lock.lock().unwrap();
    {
        let mut all = viewers.desktops.lock().unwrap();
        let desktop = all
            .get_mut(window.label())
            .ok_or_else(|| native_message::plain("vncWindowMissing"))?;
        if desktop.tabs.len() != 1 || desktop.active != tab_id {
            return desktop.close(&tab_id);
        }
    }
    // Keep the last tab usable if the native close request fails. Its window
    // label is unique, so a late Destroyed event cannot remove a new viewer.
    window.close().map_err(|e| e.to_string())?;
    viewers.remove(window.label());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[test]
    fn reopening_auto_forward_reuses_its_slot_and_revalidates_the_remote_identity() {
        use crate::model::{Host, Rule, Runtime, ServiceProtocol};
        let host = Host {
            id: "host-a".into(),
            address: "192.0.2.1".into(),
            user: "alice".into(),
            ..Default::default()
        };
        let rule = Rule {
            id: "forward".into(),
            host_id: host.id.clone(),
            target_host: "localhost".into(),
            target_port: 5901,
            bind_port: 0,
            ..Default::default()
        };
        let mut snapshot = Snapshot {
            hosts: vec![host.clone()],
            rules: vec![rule.clone()],
            runtimes: vec![Runtime {
                rule_id: rule.id.clone(),
                run_id: "first".into(),
                bound_port: Some(31001),
                host_snapshot: Some(host.clone()),
                status: "listening".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let make_tab = |snapshot: &Snapshot| {
            let endpoint = Endpoint {
                host: "127.0.0.1".into(),
                port: snapshot.runtimes[0].bound_port.unwrap(),
            };
            Tab::new(
                endpoint,
                SshContext::Forward(rule.id.clone()),
                Some(host.id.clone()),
                snapshot,
            )
            .unwrap()
        };
        let mut desktop = Desktop::default();
        desktop.activate(make_tab(&snapshot));
        let first = desktop.active.clone();
        let binding = desktop.tabs[0].binding.clone();
        desktop.activate(make_tab(&snapshot));
        assert_eq!(desktop.active, first);
        let other = Tab::new(
            Endpoint::parse("vnc://192.0.2.2").unwrap(),
            SshContext::External,
            None,
            &snapshot,
        )
        .unwrap();
        desktop.activate(other);
        let other = desktop.active.clone();
        snapshot.runtimes[0].bound_port = Some(32002);
        snapshot.runtimes[0].run_id = "next".into();
        // Also covers protocols inferred from the service, with no rule-level VNC flag.
        let restarted = make_tab(&snapshot);
        assert_eq!(restarted.binding, binding);
        desktop.activate(restarted);
        assert_eq!(desktop.tabs.len(), 2);
        assert_ne!(desktop.active, first);
        assert_eq!(desktop.tabs[0].info.endpoint, "127.0.0.1:32002");
        assert_eq!(desktop.tabs[1].info.id, other);
        assert!(desktop.close(&first).is_err());
        let active = desktop.active.clone();
        desktop.close(&active).unwrap();
        assert_eq!(desktop.active, other);
        snapshot.rules[0].service_protocol = Some(ServiceProtocol::Vnc);
        assert_eq!(make_tab(&snapshot).binding, binding);
        snapshot.rules[0].target_port += 1;
        assert_ne!(make_tab(&snapshot).binding, binding);
        snapshot.rules[0].target_port -= 1;
        snapshot.runtimes[0].host_snapshot.as_mut().unwrap().user = "bob".into();
        assert_ne!(make_tab(&snapshot).binding, binding);
    }

    #[tokio::test]
    async fn cancelling_password_wait_releases_tcp_and_a_refused_target_reports_the_cause() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = Endpoint {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
        };
        let viewers = Viewers::default();
        let mut tab = Tab::new(endpoint, SshContext::External, None, &Snapshot::default()).unwrap();
        let id = tab.viewer.begin(None, false);
        viewers
            .desktops
            .lock()
            .unwrap()
            .entry("fixture".into())
            .or_default()
            .activate(tab);
        let session = viewers.session("fixture", &id).unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            let (mut peer, _) = listener.accept().await.unwrap();
            peer.write_all(b"RFB 003.003\n\0\0\0\x02").await.unwrap();
            peer.write_all(&[0; 16]).await.unwrap();
            let mut banner = [0; 12];
            peer.read_exact(&mut banner).await.unwrap();
            assert_eq!(
                session.output.lock().await.recv().await.unwrap().unwrap(),
                [0]
            );
            viewers.stop("fixture");
            assert_eq!(peer.read(&mut banner).await.unwrap(), 0);
            assert!(viewers.session("fixture", &id).is_err());
            drop(listener);
            let retry = viewers
                .desktops
                .lock()
                .unwrap()
                .get_mut("fixture")
                .unwrap()
                .tabs[0]
                .viewer
                .begin(None, false);
            let session = viewers.session("fixture", &retry).unwrap();
            let error = session
                .output
                .lock()
                .await
                .recv()
                .await
                .unwrap()
                .unwrap_err();
            assert_eq!(
                native_message::key(&error).as_deref(),
                Some("vncUnreachable")
            );
        })
        .await
        .unwrap();
    }
}
