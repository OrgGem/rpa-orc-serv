use std::path::{Path, PathBuf};

use orchestrator_catalog::{Config, Error, Store, router};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: uipath-resource-catalog <config.json>")?;
    let config: Config = serde_json::from_slice(&std::fs::read(&file)?)?;
    let base = file.parent().unwrap_or_else(|| Path::new("."));
    let bind = config.bind;
    let tls = match (&config.tls_certificate, &config.tls_private_key) {
        (Some(cert), Some(key)) => Some(
            axum_server::tls_rustls::RustlsConfig::from_pem_file(base.join(cert), base.join(key))
                .await?,
        ),
        (None, None) if bind.ip().is_loopback() => None,
        _ => {
            return Err(
                Error::Config("set tlsCertificate and tlsPrivateKey, or bind to loopback").into(),
            );
        }
    };
    let store = Store::from_config(&config)?;
    store.ready().await?;
    let service = router(config, store, base)?;
    match tls {
        Some(tls) => {
            axum_server::bind_rustls(bind, tls)
                .serve(service.into_make_service())
                .await?
        }
        None => axum::serve(tokio::net::TcpListener::bind(bind).await?, service).await?,
    }
    Ok(())
}
