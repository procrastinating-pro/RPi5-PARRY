//! Lista kontenerów i podstawowe akcje (start/stop/restart/logi).

use anyhow::{bail, Result};
use serde::Deserialize;

use crate::remote::{RemoteScript, Ssh};
use crate::task::TaskCtx;

#[derive(Deserialize, Clone, Debug)]
pub struct Container {
    #[serde(rename = "Names")]
    pub name: String,
    #[serde(rename = "Image")]
    pub image: String,
    #[serde(rename = "State", default)]
    pub state: String,
    #[serde(rename = "Status", default)]
    pub status: String,
    #[serde(rename = "Ports", default)]
    pub ports: String,
}

pub fn list(ssh: &Ssh) -> Result<Vec<Container>> {
    let out = ssh.run(
        &RemoteScript::new().body("command -v docker >/dev/null || exit 0\ndocker ps -a --format '{{json .}}'").build(),
        true,
        None,
    )?;
    let mut v: Vec<Container> = out.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(v)
}

#[derive(Clone, Copy)]
pub enum Action {
    Start,
    Stop,
    Restart,
    Logs,
}

pub fn action(ssh: &Ssh, name: &str, a: Action, t: &TaskCtx) -> Result<()> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        bail!("nieprawidłowa nazwa kontenera");
    }
    let cmd = match a {
        Action::Start => "docker start -- \"$C\"",
        Action::Stop => "docker stop -- \"$C\"",
        Action::Restart => "docker restart -- \"$C\"",
        Action::Logs => "docker logs --tail 300 -- \"$C\" 2>&1",
    };
    ssh.run(&RemoteScript::new().env("C", name).body(cmd).build(), true, Some(t))?;
    Ok(())
}
