use crate::{
    access::{
        Access, ApiError, TenantAccess, WorkflowAccess, extract_bearer, json_body,
        parse_folder_selector,
    },
    config::Config,
    odata::Options,
    robot_hub::RobotHubState,
    robots_service::{MachineAuthError, authenticate_machine},
};
use axum::{
    Json, Router,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use orchestrator_core::{SqlJobStore, StopStrategy};
use orchestrator_identity::{Audiences, AuthError, Verifier};
use orchestrator_sql::{Database, resolve_folder};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{error::Error, path::PathBuf, sync::Arc};
use tower_http::set_header::SetResponseHeaderLayer;
use uuid::Uuid;

pub type App = Arc<Services>;
pub struct Services {
    pub base: String,
    pub db: Database,
    pub verifier: Verifier,
    pub http_client: reqwest::Client,
    pub jobs: SqlJobStore,
    pub robot_hub: RobotHubState,
    pub asset_encryption_enabled: bool,
    pub encryption_key: Option<[u8; 32]>,
    pub queue_max_specific_data_kib: u32,
    pub authority: String,
    pub robot_oauth_secrets: std::collections::HashMap<Uuid, String>,
    pub package_storage_dir: PathBuf,
    pub heartbeat_timeout_seconds: u32,
    pub web_root_dir: Option<PathBuf>,
    pub schedule_wakeup: Arc<tokio::sync::Notify>,
}

pub async fn serve(cfg: Config) -> Result<(), Box<dyn Error>> {
    let db = Database::from_env(&cfg.database_env)?;
    let encryption_key = cfg.resolved_encryption_key()?;
    let client = cfg.http_client()?;
    let verifier = Verifier::new(
        &cfg.identity_authority,
        Audiences::default(),
        client.clone(),
    )?;
    if let Some(catalog) = cfg.catalog {
        crate::delivery::start(db.clone(), client.clone(), &cfg.identity_authority, catalog);
    }
    let package_storage_dir = cfg
        .package_storage_dir
        .unwrap_or_else(|| std::env::temp_dir().join("uipath-packages"));
    std::fs::create_dir_all(&package_storage_dir)?;
    let sweep_db = db.clone();
    let sweep_timeout = cfg.heartbeat_timeout_seconds;
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
        interval.tick().await;
        loop {
            interval.tick().await;
            let _ = crate::sessions::sweep_unresponsive(&sweep_db, sweep_timeout).await;
        }
    });
    let state = Arc::new(Services {
        base: cfg.public_url.trim_end_matches('/').to_owned(),
        jobs: SqlJobStore::new(db.clone()),
        robot_hub: RobotHubState::new(),
        db,
        verifier,
        http_client: client,
        authority: cfg.identity_authority,
        robot_oauth_secrets: match cfg.robot_oauth_secrets_file {
            Some(path) => serde_json::from_slice(&std::fs::read(path)?)?,
            None => Default::default(),
        },
        asset_encryption_enabled: cfg.asset_encryption_enabled,
        encryption_key,
        queue_max_specific_data_kib: cfg.queue_max_specific_data_kib,
        package_storage_dir,
        heartbeat_timeout_seconds: cfg.heartbeat_timeout_seconds,
        web_root_dir: cfg.web_root_dir,
        schedule_wakeup: Arc::new(tokio::sync::Notify::new()),
    });
    crate::schedules::start_worker(state.clone());
    let app = Router::new()
        .route("/api/status", get(status))
        .route("/api/Status/Get", get(status))
        .route("/api/status/version", get(version))
        .route("/api/Stats/GetJobsStats", get(stats))
        .route("/odata", get(crate::odata::document))
        .route("/odata/", get(crate::odata::document))
        .route("/odata/$metadata", get(crate::odata::metadata))
        .route("/odata/Jobs", get(jobs))
        .route(
            "/odata/Jobs/UiPath.Server.Configuration.OData.StartJobs",
            post(start_jobs),
        )
        .route(
            "/odata/Jobs/UiPath.Server.Configuration.OData.RestartJob",
            post(restart_job),
        )
        .route(
            "/odata/Jobs/UiPath.Server.Configuration.OData.ValidateDynamicJob",
            post(validate_dynamic_job),
        )
        .route(
            "/odata/Jobs/UiPath.Server.Configuration.OData.StopJobs",
            post(stop_jobs),
        )
        .route(
            "/odata/{key}",
            get(get_key).put(update_key).patch(patch_key).delete(delete_key),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.StopJob",
            post(stop_job),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.ValidateExistingJob",
            post(validate_existing_job),
        )
        .route(
            "/odata/{key}/UiPathODataSvc.SetTransactionProgress",
            post(crate::queues::set_transaction_progress_route),
        )
        .route(
            "/odata/{key}/UiPathODataSvc.SetTransactionResult",
            post(crate::queues::set_transaction_result_route),
        )
        .route(
            "/odata/{key}/UiPathODataSvc.GetItemProcessingHistory",
            get(crate::queues::get_processing_history_route),
        )
        .merge(crate::assets::routes())
        .merge(crate::credential_stores::routes())
        .merge(crate::calendars::routes())
        .merge(crate::schedules::routes())
        .merge(crate::identity_admin::routes())
        .merge(crate::folders::routes())
        .merge(crate::packages::routes())
        .merge(crate::nuget::routes())
        .merge(crate::releases::routes())
        .merge(crate::queues::routes())
        .merge(crate::machines::routes())
        .merge(crate::sessions::routes())
        .merge(crate::logs::routes())
        .merge(crate::robots_service::routes())
        .merge(crate::robot_hub::routes())
        .merge(crate::ui::routes())
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(SetResponseHeaderLayer::if_not_present(
            axum::http::header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            axum::http::HeaderName::from_static("api-supported-versions"),
            HeaderValue::from_static("16.0"),
        ))
        .with_state(state);
    if let (Some(cert), Some(key)) = (cfg.tls_certificate, cfg.tls_private_key) {
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
        axum_server::bind_rustls(cfg.bind, tls)
            .serve(app.into_make_service())
            .await?;
    } else {
        let listener = tokio::net::TcpListener::bind(cfg.bind).await?;
        println!("Orchestrator listening on {}", listener.local_addr()?);
        axum::serve(listener, app).await?;
    }
    Ok(())
}

async fn status(State(s): State<App>) -> StatusCode {
    let check = async {
        let mut db = s.db.connect().await?;
        let row = db
            .query(
                "SELECT OBJECT_ID(N'dbo.Jobs',N'U'), OBJECT_ID(N'dbo.OrganizationUnits',N'U')",
                &[],
            )
            .await?
            .into_row()
            .await?;
        Ok::<_, orchestrator_sql::DbError>(
            row.is_some_and(|r| r.get::<i32, _>(0).is_some() && r.get::<i32, _>(1).is_some()),
        )
    }
    .await;
    if matches!(check, Ok(true)) {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn version() -> Response {
    json_response(
        json!({"version":"23.4.0","timestamp":"2023-04-19T09:17:16Z","deployment":null,"configsVersion":null}),
    )
}

fn json_response(body: Value) -> Response {
    let mut response = Json(body).into_response();
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
}

impl Services {
    pub async fn access(
        &self,
        h: &HeaderMap,
        scope: &str,
        permission: &str,
    ) -> Result<Access, ApiError> {
        Access::require(&self.db, &self.verifier, h, scope, permission)
            .await
            .map_err(|err| err.with_realm(&self.authority))
    }

    pub async fn tenant_access(
        &self,
        h: &HeaderMap,
        scope: &str,
        permissions: &[&str],
    ) -> Result<TenantAccess, ApiError> {
        TenantAccess::require(&self.db, &self.verifier, h, scope, permissions)
            .await
            .map_err(|err| err.with_realm(&self.authority))
    }

    pub async fn workflow_access(
        &self,
        h: &HeaderMap,
        scope: &str,
        permissions: &[&str],
    ) -> Result<WorkflowAccess, ApiError> {
        let has_license = h
            .get("x-robot-license")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| !v.trim().is_empty());
        let bearer = if !has_license {
            extract_bearer(h).map_err(|e| e.with_realm(&self.authority))?
        } else {
            None
        };
        let machine_identity = if let Some(token) = bearer.as_deref() {
            match self.verifier.verify_machine(token).await {
                Ok(id) => Some(id),
                Err(AuthError::InvalidToken) => None,
                Err(_) => {
                    return Err(ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "Identity metadata unavailable.",
                    ));
                }
            }
        } else {
            None
        };

        if has_license || machine_identity.is_some() {
            let mut client_id = None;
            let partition_id = if let Some(id) = machine_identity {
                let common = scope.rsplit_once('.').map(|(b, _)| b).unwrap_or(scope);
                if !id.scopes.iter().any(|s| s == common || s == scope) {
                    return Err(ApiError::forbidden());
                }
                client_id = id.client_id;
                Some(id.partition_id)
            } else {
                None
            };
            let mc = authenticate_machine(self, h, None, None)
                .await
                .map_err(|e| match e {
                    MachineAuthError::MissingKey | MachineAuthError::InvalidKey => {
                        ApiError::unauthorized().with_realm(&self.authority)
                    }
                    MachineAuthError::Unavailable => {
                        ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Database unavailable.")
                    }
                })?;
            let partition_id = match partition_id {
                Some(pid) => pid,
                None => {
                    let mut db = self.db.connect().await?;
                    let row = db
                        .query(
                            "SELECT [Key] FROM dbo.Tenants WHERE Id=@P1 AND IsDeleted=0",
                            &[&mc.tenant_id],
                        )
                        .await
                        .map_err(|_| ApiError::internal())?
                        .into_row()
                        .await
                        .map_err(|_| ApiError::internal())?
                        .ok_or_else(ApiError::forbidden)?;
                    row.get::<&str, _>("Key")
                        .and_then(|s| Uuid::parse_str(s).ok())
                        .ok_or_else(ApiError::internal)?
                }
            };
            let folder = resolve_folder(&self.db, partition_id, parse_folder_selector(h)?)
                .await?
                .ok_or_else(ApiError::forbidden)?;
            let mut db = self.db.connect().await?;
            let assigned = db
                .query(
                    "SELECT 1 FROM dbo.MachineOrganizationUnits
                     WHERE TenantId=@P1 AND MachineId=@P2 AND OrganizationUnitId=@P3 AND IsDeleted=0",
                    &[&mc.tenant_id, &mc.machine_id, &folder.id],
                )
                .await
                .map_err(|_| ApiError::internal())?
                .into_row()
                .await
                .map_err(|_| ApiError::internal())?
                .is_some();
            if !assigned {
                return Err(ApiError::forbidden());
            }
            return Ok(WorkflowAccess {
                folder,
                client_id,
                subject: None,
                machine_id: Some(mc.machine_id),
                partition_id,
            });
        }

        let first = permissions.first().copied().unwrap_or_default();
        let access = self.access(h, scope, first).await?;
        for perm in permissions.iter().skip(1) {
            access.check(&self.db, access.folder.key, perm).await?;
        }
        let partition_id = access.partition();
        let (client_id, subject) = access.actor();
        Ok(WorkflowAccess {
            folder: access.folder.clone(),
            client_id: client_id.map(str::to_owned),
            subject,
            machine_id: None,
            partition_id,
        })
    }
}

pub(crate) fn entity_id(segment: &str, prefix: &str) -> Option<i64> {
    segment
        .strip_prefix(prefix)?
        .strip_prefix('(')?
        .strip_suffix(')')?
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
}

pub(crate) fn entity_i32_id(segment: &str, prefix: &str) -> Option<i32> {
    entity_id(segment, prefix).and_then(|id| i32::try_from(id).ok())
}

pub(crate) fn entity_str_id(segment: &str, prefix: &str) -> Option<String> {
    let inner = segment
        .strip_prefix(prefix)?
        .strip_prefix('(')?
        .strip_suffix(')')?;
    crate::odata::string_literal(inner).ok()
}

async fn jobs(
    State(s): State<App>,
    h: HeaderMap,
    RawQuery(q): RawQuery,
) -> Result<Response, ApiError> {
    let a = s.access(&h, "OR.Jobs.Read", "Jobs.View").await?;
    let (o, query) = crate::job_query::parse(q.as_deref())?;
    let tenant = a.partition().to_string();
    let (data, count) = s
        .jobs
        .page(&tenant, a.folder.id, &query, o.skip, o.top, o.count)
        .await?;
    o.page(&s.base, "Jobs", data, count, StatusCode::OK)
}

async fn get_key(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    RawQuery(q): RawQuery,
) -> Result<Response, ApiError> {
    if let Some(id) = entity_id(&key, "QueueItems") {
        return crate::queues::get(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "QueueDefinitions") {
        return crate::queues::get_definition(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "Releases") {
        return crate::releases::get(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "Assets") {
        return crate::assets::get(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "Machines") {
        return crate::machines::get(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "CredentialStores") {
        return crate::credential_stores::get(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "Calendars") {
        return crate::calendars::get(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "ProcessSchedules") {
        return crate::schedules::get(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "Folders") {
        return crate::folders::get(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_id(&key, "Users") {
        return crate::identity_admin::get_user(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_i32_id(&key, "Roles") {
        return crate::identity_admin::get_role(&s, &h, id, q.as_deref()).await;
    }
    if let Some(id) = entity_i32_id(&key, "Tenants") {
        return crate::identity_admin::get_tenant(&s, &h, id, q.as_deref()).await;
    }
    if let Some(name) = entity_str_id(&key, "Settings") {
        return crate::identity_admin::get_setting(&s, &h, &name, q.as_deref()).await;
    }
    let id = entity_id(&key, "Jobs").ok_or_else(ApiError::missing)?;
    let a = s.access(&h, "OR.Jobs.Read", "Jobs.View").await?;
    let options = Options::parse(q.as_deref(), true)?;
    let job = s
        .jobs
        .get(&a.partition().to_string(), a.folder.id, id)
        .await?
        .ok_or_else(ApiError::missing)?;
    options.item(&s.base, "Jobs", job)
}

async fn update_key(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    if let Some(id) = entity_id(&key, "Assets") {
        return Ok(crate::assets::put(&s, id, request).await?.into_response());
    }
    if let Some(id) = entity_id(&key, "Machines") {
        return crate::machines::put(&s, id, request).await;
    }
    if let Some(id) = entity_id(&key, "Releases") {
        return crate::releases::put(&s, id, request).await;
    }
    if let Some(id) = entity_id(&key, "CredentialStores") {
        return crate::credential_stores::put(&s, id, request).await;
    }
    if let Some(id) = entity_id(&key, "Calendars") {
        return crate::calendars::put(&s, id, request).await;
    }
    if let Some(id) = entity_id(&key, "ProcessSchedules") {
        return crate::schedules::put(&s, id, request).await;
    }
    if let Some(id) = entity_id(&key, "Folders") {
        return crate::folders::put(&s, id, request).await;
    }
    if let Some(id) = entity_id(&key, "Users") {
        return crate::identity_admin::update_user(&s, id, request).await;
    }
    if let Some(id) = entity_i32_id(&key, "Roles") {
        return crate::identity_admin::put_role(&s, id, request).await;
    }
    if let Some(name) = entity_str_id(&key, "Settings") {
        return crate::identity_admin::put_setting(&s, &name, request).await;
    }
    Err(ApiError::missing())
}

async fn patch_key(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    if let Some(id) = entity_id(&key, "Releases") {
        return crate::releases::patch(&s, id, request).await;
    }
    if let Some(id) = entity_id(&key, "Machines") {
        return crate::machines::patch(&s, id, request).await;
    }
    if let Some(id) = entity_id(&key, "Users") {
        return crate::identity_admin::update_user(&s, id, request).await;
    }
    if let Some(id) = entity_i32_id(&key, "Tenants") {
        return crate::identity_admin::patch_tenant(&s, id, request).await;
    }
    Err(ApiError::missing())
}

async fn delete_key(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    RawQuery(q): RawQuery,
) -> Result<StatusCode, ApiError> {
    if let Some(status) = crate::packages::try_delete_key(&s, &h, &key, q.as_deref()).await? {
        return Ok(status);
    }
    if let Some(id) = entity_id(&key, "Assets") {
        return crate::assets::delete(&s, &h, id).await;
    }
    if let Some(id) = entity_id(&key, "Machines") {
        return crate::machines::delete(&s, &h, id).await;
    }
    if let Some(id) = entity_id(&key, "Releases") {
        return crate::releases::delete(&s, &h, id).await;
    }
    if let Some(id) = entity_id(&key, "QueueDefinitions") {
        return crate::queues::delete_definition(&s, &h, id).await;
    }
    if let Some(id) = entity_id(&key, "CredentialStores") {
        return crate::credential_stores::delete(&s, &h, id).await;
    }
    if let Some(id) = entity_id(&key, "Calendars") {
        return crate::calendars::delete(&s, &h, id).await;
    }
    if let Some(id) = entity_id(&key, "ProcessSchedules") {
        return crate::schedules::delete(&s, &h, id).await;
    }
    if let Some(id) = entity_id(&key, "Folders") {
        return crate::folders::delete(&s, &h, id).await;
    }
    if let Some(id) = entity_id(&key, "Users") {
        return crate::identity_admin::delete_user(&s, &h, id).await;
    }
    if let Some(id) = entity_i32_id(&key, "Roles") {
        return crate::identity_admin::delete_role(&s, &h, id).await;
    }
    Err(ApiError::missing())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    start_info: Value,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Restart {
    #[serde(alias = "JobId")]
    job_id: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {
    strategy: StopStrategy,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StopMany {
    job_ids: Vec<i64>,
    strategy: StopStrategy,
}

async fn start_jobs(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Jobs.Create")
        .await?;
    let input: Start = json_body(request).await?;
    let data = s
        .jobs
        .start_jobs(&a.partition().to_string(), a.folder.id, &input.start_info)
        .await?;
    crate::robots_service::notify_folder_machines(&s, a.folder.tenant_id, a.folder.id)
        .await;
    Options::parse(None, false)?.page(&s.base, "Jobs", data, None, StatusCode::CREATED)
}

async fn restart_job(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Jobs.Create")
        .await?;
    let input: Restart = json_body(request).await?;
    let job = s
        .jobs
        .restart_job(&a.partition().to_string(), a.folder.id, input.job_id)
        .await?;
    crate::robots_service::notify_folder_machines(&s, a.folder.tenant_id, a.folder.id)
        .await;
    let mut reply = Options::parse(None, true)?.item(&s.base, "Jobs", job)?;
    *reply.status_mut() = StatusCode::CREATED;
    Ok(reply)
}

async fn validate_existing_job(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> Result<Response, ApiError> {
    let id = entity_id(&key, "Jobs").ok_or_else(ApiError::missing)?;
    let a = s.access(&h, "OR.Jobs.Read", "Jobs.View").await?;
    let mut errors = Vec::new();
    match s.jobs.get(&a.partition().to_string(), a.folder.id, id).await? {
        None => return Err(ApiError::missing()),
        Some(job) => {
            if !matches!(job["State"].as_str(), Some("Faulted" | "Successful" | "Stopped")) {
                errors.push("Job is not in a completed state.".to_owned());
            }
        }
    }
    Ok(crate::odata::response(
        StatusCode::OK,
        json!({
            "@odata.context": format!("{}/odata/$metadata#UiPath.Server.Configuration.OData.ValidationResultDto", s.base.trim_end_matches('/')),
            "IsValid": errors.is_empty(),
            "Errors": errors,
        }),
    ))
}

async fn validate_dynamic_job(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Jobs.Create")
        .await?;
    let input: Start = json_body(request).await?;
    let release_key = input
        .start_info
        .get("ReleaseKey")
        .and_then(Value::as_str)
        .and_then(|v| Uuid::parse_str(v).ok());
    let mut errors = Vec::new();
    if let Some(rk) = release_key {
        let mut db = s.db.connect().await?;
        let ok = db
            .query(
                "SELECT 1 FROM dbo.Releases WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND [Key] = @P3 AND IsDeleted = 0",
                &[&a.folder.tenant_id, &a.folder.id, &rk],
            )
            .await?
            .into_row()
            .await?
            .is_some();
        if !ok {
            errors.push("ReleaseKey was not found in the folder.".to_owned());
        }
    } else {
        errors.push("ReleaseKey is required.".to_owned());
    }
    Ok(crate::odata::response(
        StatusCode::OK,
        json!({
            "@odata.context": format!("{}/odata/$metadata#UiPath.Server.Configuration.OData.ValidationResultDto", s.base.trim_end_matches('/')),
            "IsValid": errors.is_empty(),
            "Errors": errors,
        }),
    ))
}

async fn stop_job(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let id = entity_id(&key, "Jobs").ok_or_else(ApiError::missing)?;
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Jobs.Edit")
        .await?;
    let input: Stop = json_body(request).await?;
    s.jobs
        .stop_job(&a.partition().to_string(), a.folder.id, id, input.strategy)
        .await?;
    crate::robots_service::notify_folder_machines(&s, a.folder.tenant_id, a.folder.id)
        .await;
    Ok(StatusCode::OK)
}
async fn stop_jobs(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Jobs.Edit")
        .await?;
    let input: StopMany = json_body(request).await?;
    s.jobs
        .stop_jobs(
            &a.partition().to_string(),
            a.folder.id,
            &input.job_ids,
            input.strategy,
        )
        .await?;
    crate::robots_service::notify_folder_machines(&s, a.folder.tenant_id, a.folder.id)
        .await;
    Ok(StatusCode::OK)
}
async fn stats(State(s): State<App>, h: HeaderMap) -> Result<Response, ApiError> {
    let a = s.access(&h, "OR.Monitoring.Read", "Jobs.View").await?;
    Ok(Json(
        s.jobs
            .stats(&a.partition().to_string(), a.folder.id)
            .await?,
    )
    .into_response())
}
