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
    pub database_env: String,
    pub ca_pem: Option<PathBuf>,
    pub tls_certificate: Option<PathBuf>,
    pub tls_private_key: Option<PathBuf>,
    pub catalog: Option<Catalog>,
    #[serde(default = "protected_assets")]
    pub asset_encryption_enabled: bool,
    #[serde(default = "default_queue_limit")]
    pub queue_max_specific_data_kib: u32,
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
        if config.database_env.is_empty() {
            return Err("database_env must name a connection string variable.".into());
        }
        let base = path.parent().unwrap_or(Path::new("."));
        config.ca_pem = config.ca_pem.map(|p| base.join(p));
        config.tls_certificate = config.tls_certificate.map(|p| base.join(p));
        config.tls_private_key = config.tls_private_key.map(|p| base.join(p));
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
