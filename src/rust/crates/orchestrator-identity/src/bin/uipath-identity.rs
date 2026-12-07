use axum_server::tls_rustls::RustlsConfig;
use orchestrator_identity::{IssuerConfig, Provider};
use std::env;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config_path = PathBuf::from(
        env::var_os("UIPATH_IDENTITY_CONFIG")
            .ok_or("set UIPATH_IDENTITY_CONFIG to the issuer configuration JSON path")?,
    );
    let mut config: IssuerConfig = serde_json::from_slice(&std::fs::read(&config_path)?)?;
    if config.signing_key_pem_file.is_relative() {
        config.signing_key_pem_file = config_path
            .parent()
            .unwrap_or(Path::new("."))
            .join(config.signing_key_pem_file);
    }
    let app = Provider::from_config(config)?.router();
    let bind: SocketAddr = env::var("UIPATH_IDENTITY_BIND")
        .unwrap_or_else(|_| "127.0.0.1:18444".into())
        .parse()?;
    match (env::var_os("UIPATH_IDENTITY_TLS_CERT"),env::var_os("UIPATH_IDENTITY_TLS_KEY")) {
        (Some(cert),Some(key)) => {
            let tls = RustlsConfig::from_pem_file(cert,key).await?;
            axum_server::bind_rustls(bind,tls).serve(app.into_make_service()).await?;
        },
        (None,None) if bind.ip().is_loopback() => {
            axum::serve(tokio::net::TcpListener::bind(bind).await?,app).await?;
        },
        _ => return Err("configure both UIPATH_IDENTITY_TLS_CERT and UIPATH_IDENTITY_TLS_KEY for a TLS listener; clear both for HTTP behind a loopback TLS proxy".into()),
    }
    Ok(())
}
