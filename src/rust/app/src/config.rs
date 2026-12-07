use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::{
    error::Error,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub bind: SocketAddr,
    pub public_url: String,
    pub identity_authority: String,
    pub robot_oauth_secrets_file: Option<PathBuf>,
    pub database_env: String,
    pub ca_pem: Option<PathBuf>,
    pub tls_certificate: Option<PathBuf>,
    pub tls_private_key: Option<PathBuf>,
    pub catalog: Option<Catalog>,
    #[serde(default = "protected_assets")]
    pub asset_encryption_enabled: bool,
    #[serde(default = "default_queue_limit")]
    pub queue_max_specific_data_kib: u32,
    #[serde(default)]
    pub package_storage_dir: Option<PathBuf>,
    #[serde(default = "default_heartbeat_timeout")]
    pub heartbeat_timeout_seconds: u32,
    #[serde(default)]
    pub encryption_key: Option<String>,
    #[serde(default)]
    pub encryption_key_env: Option<String>,
    #[serde(default)]
    pub web_root_dir: Option<PathBuf>,
}

fn default_heartbeat_timeout() -> u32 {
    120
}

fn default_queue_limit() -> u32 {
    1024
}
fn protected_assets() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub message_url: String,
    pub publishers: Vec<Publisher>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publisher {
    pub tenant: uuid::Uuid,
    pub client_id: String,
    pub secret_env: String,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let mut config: Self = serde_json::from_slice(&fs::read(path)?)?;
        config.queue_max_specific_data_kib = config.queue_max_specific_data_kib.max(1);
        config.heartbeat_timeout_seconds = config.heartbeat_timeout_seconds.max(1);
        if config.database_env.is_empty() {
            return Err("database_env must name a connection string variable.".into());
        }
        let base = path.parent().unwrap_or(Path::new("."));
        config.robot_oauth_secrets_file = config.robot_oauth_secrets_file.map(|p| base.join(p));
        config.ca_pem = config.ca_pem.map(|p| base.join(p));
        config.tls_certificate = config.tls_certificate.map(|p| base.join(p));
        config.tls_private_key = config.tls_private_key.map(|p| base.join(p));
        config.web_root_dir = config.web_root_dir.map(|p| if p.is_absolute() { p } else { base.join(p) });
        config.package_storage_dir = Some(config.resolved_package_dir(base));
        let url = Url::parse(&config.public_url)?;
        let local = matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
            || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
            || url.host_str() == Some("localhost");
        if url.host().is_none()
            || !(url.scheme() == "https" || local && url.scheme() == "http")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(
                "public_url must be an absolute HTTPS URL (HTTP is supported on loopback).".into(),
            );
        }
        if config.tls_private_key.is_some() != config.tls_certificate.is_some()
            || config.tls_certificate.is_none() && !config.bind.ip().is_loopback()
        {
            return Err(
                "Supply both TLS files, or bind HTTP to loopback behind TLS termination.".into(),
            );
        }
        if let Some(catalog) = &config.catalog {
            let url = Url::parse(&catalog.message_url)?;
            let local = matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
                || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
                || url.host_str() == Some("localhost");
            if url.host().is_none()
                || !(url.scheme() == "https" || local && url.scheme() == "http")
                || url.query().is_some()
                || url.fragment().is_some()
                || !url.username().is_empty()
                || url.password().is_some()
                || catalog.publishers.is_empty()
            {
                return Err("Invalid Resource Catalog publisher configuration.".into());
            }
            let mut tenants = std::collections::HashSet::new();
            for publisher in &catalog.publishers {
                if publisher.tenant.is_nil()
                    || !tenants.insert(publisher.tenant)
                    || publisher.client_id.is_empty()
                    || std::env::var(&publisher.secret_env)
                        .ok()
                        .is_none_or(|s| s.is_empty())
                {
                    return Err(
                        "Missing or duplicate catalog publisher registration or secret.".into(),
                    );
                }
            }
        }
        Ok(config)
    }

    pub fn resolved_package_dir(&self, config_base: &Path) -> PathBuf {
        if let Some(path) = &self.package_storage_dir {
            if path.is_absolute() {
                path.clone()
            } else {
                config_base.join(path)
            }
        } else if let Some(env_dir) = std::env::var_os("UIPATH_PACKAGE_STORAGE_DIR")
            && !env_dir.is_empty()
        {
            PathBuf::from(env_dir)
        } else {
            std::env::temp_dir().join("uipath-orchestrator-packages")
        }
    }

    pub fn resolved_encryption_key(&self) -> Result<Option<[u8; 32]>, Box<dyn Error>> {
        let raw = if let Some(var) = self.encryption_key_env.as_deref() {
            let val = std::env::var(var)?;
            if val.trim().is_empty() {
                None
            } else {
                Some(val)
            }
        } else if let Some(inline) = self.encryption_key.as_deref() {
            (!inline.trim().is_empty()).then(|| inline.to_owned())
        } else {
            std::env::var("UIPATH_ENCRYPTION_KEY")
                .ok()
                .filter(|v| !v.trim().is_empty())
        };
        let Some(encoded) = raw else {
            return Ok(None);
        };
        let bytes = STANDARD
            .decode(encoded.trim())
            .map_err(|_| "EncryptionKey must be valid Base64.")?;
        let key: [u8; 32] = bytes
            .try_into()
            .map_err(|_| "EncryptionKey must decode to exactly 32 bytes (AES-256).")?;
        Ok(Some(key))
    }

    pub fn http_client(&self) -> Result<reqwest::Client, Box<dyn Error>> {
        let mut client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10));
        if let Some(path) = &self.ca_pem {
            for cert in reqwest::Certificate::from_pem_bundle(&fs::read(path)?)? {
                client = client.add_root_certificate(cert);
            }
        }
        Ok(client.build()?)
    }
}
