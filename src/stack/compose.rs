//! Typowany model docker-compose.yml – serializacja przez serde_yaml zapewnia poprawne
//! cytowanie, a `env()` / `command` dublują `$`, więc hasła trafiają do kontenera dosłownie.

use indexmap::IndexMap;
use serde::Serialize;

use crate::util::compose_escape;

#[derive(Serialize, Default)]
pub struct Compose {
    pub services: IndexMap<String, Service>,
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub networks: IndexMap<String, Network>,
}

#[derive(Serialize, Default)]
pub struct Service {
    pub container_name: String,
    pub image: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub userns_mode: Option<String>,
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub depends_on: IndexMap<String, DependsOn>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<String>,
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub environment: IndexMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cap_add: Vec<String>,
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub networks: IndexMap<String, NetAttach>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub healthcheck: Option<Healthcheck>,
    pub restart: String,
}

#[derive(Serialize)]
pub struct DependsOn {
    pub condition: String,
}

#[derive(Serialize, Default)]
pub struct NetAttach {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipv4_address: Option<String>,
}

#[derive(Serialize)]
pub struct Healthcheck {
    pub test: Vec<String>,
    pub interval: String,
    pub timeout: String,
    pub retries: u32,
}

#[derive(Serialize)]
pub struct Network {
    pub name: String,
    pub driver: String,
    pub ipam: Ipam,
}

#[derive(Serialize)]
pub struct Ipam {
    pub config: Vec<IpamConfig>,
}

#[derive(Serialize)]
pub struct IpamConfig {
    pub subnet: String,
}

impl Service {
    pub fn new(name: &str, image: &str) -> Self {
        Self { container_name: name.into(), image: image.into(), restart: "unless-stopped".into(), ..Default::default() }
    }
    pub fn env(mut self, k: &str, v: impl AsRef<str>) -> Self {
        self.environment.insert(k.into(), compose_escape(v.as_ref()));
        self
    }
    pub fn port(mut self, p: impl Into<String>) -> Self {
        self.ports.push(p.into());
        self
    }
    pub fn volume(mut self, v: impl AsRef<str>) -> Self {
        self.volumes.push(compose_escape(v.as_ref()));
        self
    }
    pub fn net(mut self, net: &str, ip: Option<&str>) -> Self {
        self.networks.insert(net.into(), NetAttach { ipv4_address: ip.map(str::to_string) });
        self
    }
    pub fn host_userns(mut self) -> Self {
        self.userns_mode = Some("host".into());
        self
    }
    pub fn cap(mut self, c: &str) -> Self {
        self.cap_add.push(c.into());
        self
    }
    pub fn cmd(mut self, args: &[&str]) -> Self {
        self.command = args.iter().map(|a| compose_escape(a)).collect();
        self
    }
}

impl Compose {
    pub fn add(&mut self, key: &str, s: Service) {
        self.services.insert(key.into(), s);
    }
    pub fn to_yaml(&self) -> anyhow::Result<String> {
        Ok(format!("# Wygenerowano przez RPi5-PARRY – zmiany wprowadzaj w aplikacji.\n{}", serde_yaml::to_string(self)?))
    }
}
