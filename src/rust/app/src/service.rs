use crate::{
    access::{Access, ApiError, json_body},
    config::Config,
    odata::Options,
};
use axum::{
    Json, Router,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use orchestrator_core::{SqlJobStore, StopStrategy};
use orchestrator_identity::{Audiences, Verifier};
use orchestrator_sql::Database;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{error::Error, sync::Arc};
use tower_http::set_header::SetResponseHeaderLayer;

pub type App = Arc<Services>;
pub struct Services {
    pub base: String,
    pub db: Database,
    pub verifier: Verifier,
    pub jobs: SqlJobStore,
    pub asset_encryption_enabled: bool,
    pub queue_max_specific_data_kib: u32,
    pub authority: String,
}

pub async fn serve(cfg: Config) -> Result<(), Box<dyn Error>> {
    let db = Database::from_env(&cfg.database_env)?;
    let client = cfg.http_client()?;
    let verifier = Verifier::new(
        &cfg.identity_authority,
        Audiences::default(),
        client.clone(),
    )?;
    if let Some(catalog) = cfg.catalog {
        crate::delivery::start(db.clone(), client, &cfg.identity_authority, catalog);
    }
    let state = Arc::new(Services {
        base: cfg.public_url.trim_end_matches('/').to_owned(),
        jobs: SqlJobStore::new(db.clone()),
        db,
        verifier,
        authority: cfg.identity_authority,
        asset_encryption_enabled: cfg.asset_encryption_enabled,
        queue_max_specific_data_kib: cfg.queue_max_specific_data_kib,
    });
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
            "/odata/Jobs/UiPath.Server.Configuration.OData.StopJobs",
            post(stop_jobs),
        )
        .route(
            "/odata/{key}",
            get(get_key).put(update_asset).delete(delete_asset),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.StopJob",
            post(stop_job),
        )
        .merge(crate::assets::routes())
        .merge(crate::releases::routes())
        .merge(crate::queues::routes())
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
}

fn entity_id(segment: &str, prefix: &str) -> Option<i64> {
    segment
        .strip_prefix(prefix)?
        .strip_prefix('(')?
        .strip_suffix(')')?
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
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

async fn update_asset(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let id = entity_id(&key, "Assets").ok_or_else(ApiError::missing)?;
    crate::assets::put(&s, id, request).await
}
async fn delete_asset(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = entity_id(&key, "Assets").ok_or_else(ApiError::missing)?;
    crate::assets::delete(&s, &h, id).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    start_info: Value,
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
    Options::parse(None, false)?.page(&s.base, "Jobs", data, None, StatusCode::CREATED)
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
