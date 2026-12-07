mod access;
mod assets;
mod calendars;
mod config;
mod credential_stores;
mod crypto;
mod delivery;
mod folders;
mod identity_admin;
mod job_query;
mod logs;
mod machines;
mod nuget;
mod odata;
mod packages;
mod queues;
mod releases;
mod robot_hub;
mod robots_service;
mod schedules;
mod service;
mod sessions;
mod ui;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("UIPATH_ORCHESTRATOR_CONFIG"))
        .ok_or("Usage: uipath-orchestrator <config.json>")?;
    let config = config::Config::load(std::path::Path::new(&path))?;
    service::serve(config).await
}
