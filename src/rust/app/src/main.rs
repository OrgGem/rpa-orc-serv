mod access;
mod assets;
mod config;
mod delivery;
mod job_query;
mod odata;
mod queues;
mod releases;
mod service;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("UIPATH_ORCHESTRATOR_CONFIG"))
        .ok_or("Usage: uipath-orchestrator <config.json>")?;
    let config = config::Config::load(std::path::Path::new(&path))?;
    service::serve(config).await
}
