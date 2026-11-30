//! The desktop picker and the offline CLI use the same embedded recipes.
use super::{build, systemd_status, Template};
use crate::commands::{Action, ExecutionMode, Invocation, SystemdLaunch, SystemdLaunchMode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;

#[derive(Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub category: String,
    pub manager: String,
    pub resource: String,
    pub color: String,
    pub icon: String,
    pub port: Option<u16>,
    pub source: String,
    launch: Option<Invocation>,
    direct: Option<Direct>,
}

#[derive(Deserialize)]
struct Direct {
    actions: Vec<Value>,
    control: crate::service_control::Control,
}

pub fn all() -> &'static [Preset] {
    static CATALOG: OnceLock<Vec<Preset>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../src/features/commands/service-templates.json"
        ))
        .expect("embedded service templates")
    })
}

pub fn lookup(id: &str) -> Result<&'static Preset, String> {
    all()
        .iter()
        .find(|preset| preset.id == id)
        .ok_or_else(|| "unknown_service_template".into())
}

impl Preset {
    pub fn metadata(&self) -> Value {
        json!({"id":self.id,"name":self.name,"manager":self.manager,"category":self.category,
               "resource":self.resource,"port":self.port,"icon":self.icon,"color":self.color,"source":self.source})
    }

    pub fn for_agent(
        &self,
        resource: Option<&str>,
        executable: Option<&str>,
    ) -> Result<Template, String> {
        let mut template = if let Some(direct) = &self.direct {
            if resource.is_some() {
                return Err("template_resource_unsupported".into());
            }
            let mut actions = Vec::new();
            for definition in &direct.actions {
                let mut definition = definition.clone();
                if let Some(invocation) = definition.get("invocation") {
                    let invocation: Invocation = serde_json::from_value(invocation.clone())
                        .map_err(|_| "templateInvalid")?;
                    definition["command"] = json!(invocation.render()?);
                }
                let mut action: Action =
                    serde_json::from_value(definition).map_err(|_| "templateInvalid")?;
                // Native foreground daemons stream output over a command channel for CLI callers.
                if action.kind == "start" && action.mode == ExecutionMode::Terminal {
                    action.mode = ExecutionMode::Command;
                }
                actions.push(action);
            }
            Template {
                actions,
                control: direct.control.clone(),
                resource: self.resource.clone(),
                shell: "POSIX sh".into(),
            }
        } else {
            let mut template = build(&self.manager, resource.unwrap_or(&self.resource))?;
            template.control.check_after_actions = true;
            for action in &mut template.actions {
                // References are local to each service and must be identical at preview and apply.
                action.id.clone_from(&action.kind);
                if let Some(invocation) = &self.launch {
                    match action.kind.as_str() {
                        "start" | "restart" => {
                            action.command = invocation.render()?;
                            action.service_port_variable =
                                action.command.contains("{{service.port}}");
                            action.invocation = Some(invocation.clone());
                            action.systemd_launch = Some(SystemdLaunch {
                                unit: template.resource.clone(),
                                mode: SystemdLaunchMode::Transient,
                            });
                        }
                        "status" => {
                            let tool = if self.manager == "systemdUser" {
                                "systemctl --user"
                            } else {
                                "systemctl"
                            };
                            action.command =
                                systemd_status(tool, &format!("'{}'", template.resource), true);
                        }
                        _ => {}
                    }
                }
            }
            template.control.start_action_id = Some("start".into());
            if let Some(probe) = &mut template.control.status_probe {
                probe.action_id = "status".into();
            }
            template
        };
        if let Some(path) = executable {
            if !path.starts_with('/') || path.chars().any(char::is_control) {
                return Err("absolute_executable_required".into());
            }
            let mut replaced = false;
            for action in &mut template.actions {
                if action.kind == "start"
                    || (action.kind == "restart" && action.systemd_launch.is_some())
                {
                    if let Some(invocation) = &mut action.invocation {
                        invocation.executable = path.into();
                        action.command = invocation.render()?;
                        replaced = true;
                    }
                }
            }
            if !replaced {
                return Err("template_executable_unsupported".into());
            }
        }
        // Only the built-in, repeatable status probe runs under probe policy.
        let probe = template.control.status_probe.as_ref().map(|p| &p.action_id);
        for action in &mut template.actions {
            action.confirm = probe != Some(&action.id);
        }
        template.control.validate(&template.actions)?;
        Ok(template)
    }
}
