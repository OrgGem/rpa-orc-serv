//! UiPath 23.4 Resource Catalog entity publishing and authorized folder reads.
mod model;
mod store;
mod tags;

pub use model::{Entity, Event, Folder, Grant, Partition, searchable_type};
pub use store::Store;

#[cfg(test)]
mod tests;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as RoutePath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::{Engine, engine::general_purpose::STANDARD};
use orchestrator_identity::{Audiences, AuthError, ServiceToken, Verifier};
use orchestrator_sql::{DbError, tiberius};
use serde::Deserialize;
use serde_json::Value;
use store::{FolderSelector, Search};
use uuid::Uuid;

const READ_SCOPE: &str = "RCS.FolderAuthorization";
const PUBLISH_SCOPE: &str = "MB.Subscriber.ResourceCatalog";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid configuration: {0}")]
    Config(&'static str),
    #[error("invalid request: {0}")]
    Invalid(&'static str),
    #[error("authentication required")]
    Unauthorized(String),
    #[error("permission denied")]
    Forbidden,
    #[error("unsupported media type")]
    MediaType,
    #[error("{0}")]
    Conflict(&'static str),
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("Identity Server unavailable")]
    Identity,
    #[error("database unavailable")]
    Db(#[from] DbError),
    #[error("SQL Server operation failed")]
    Sql(#[from] tiberius::error::Error),
    #[error("invalid stored JSON")]
    Json(#[from] serde_json::Error),
    #[error("invalid internal state")]
    Internal,
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        match self {
            Self::Unauthorized(realm) => {
                let mut response = StatusCode::UNAUTHORIZED.into_response();
                let challenge = format!("Bearer realm=\"{realm}\"");
                if let Ok(value) = HeaderValue::from_str(&challenge) {
                    response
                        .headers_mut()
                        .insert(header::WWW_AUTHENTICATE, value);
                }
                response
            }
            Self::Forbidden => StatusCode::FORBIDDEN.into_response(),
            Self::MediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response(),
            Self::Invalid(text) => (StatusCode::BAD_REQUEST, text).into_response(),
            Self::Conflict(text) => (StatusCode::CONFLICT, text).into_response(),
            Self::Unsupported(text) => (StatusCode::NOT_IMPLEMENTED, text).into_response(),
            Self::Db(_) | Self::Identity => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub bind: SocketAddr,
    pub database_env: String,
    pub orchestrator_database_env: Option<String>,
    pub authority: String,
    pub audience: String,
    pub s2s_audience: String,
    pub ca_pem: Option<PathBuf>,
    pub tls_certificate: Option<PathBuf>,
    pub tls_private_key: Option<PathBuf>,
    #[serde(default)]
    pub grants: Vec<Grant>,
}

#[derive(Clone)]
struct Catalog {
    store: Store,
    verifier: Arc<Verifier>,
    settings: Arc<Config>,
}

pub fn router(
    config: Config,
    store: Store,
    base: &Path,
) -> Result<Router, Box<dyn std::error::Error>> {
    if config.audience.trim().is_empty() || config.s2s_audience.trim().is_empty() {
        return Err(Error::Config("set audience and s2sAudience").into());
    }
    for grant in &config.grants {
        grant.check()?;
    }
    let mut http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10));
    if let Some(path) = &config.ca_pem {
        let roots = reqwest::Certificate::from_pem_bundle(&std::fs::read(base.join(path))?)?;
        if roots.is_empty() {
            return Err(Error::Config("caPem contains no certificates").into());
        }
        for root in roots {
            http = http.add_root_certificate(root);
        }
    }
    let verifier = Verifier::new(&config.authority, Audiences::default(), http.build()?)?;
    let state = Catalog {
        store,
        verifier: Arc::new(verifier),
        settings: Arc::new(config),
    };
    Ok(Router::new()
        .route("/health", get(health))
        .route("/api/status/version", get(version))
        .route("/api/messagebus", post(publish))
        .route("/Entities", get(entities))
        .route("/Entities/Search", get(search))
        .route("/Entities/{kind}", get(by_type))
        .route("/Entities/{key}/Dependencies", get(dependencies))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .with_state(state))
}

fn json(body: Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        body.to_string(),
    )
        .into_response()
}

async fn health(State(app): State<Catalog>) -> Result<Response, Error> {
    app.store.ready().await?;
    Ok(([(header::CONTENT_TYPE, "text/plain")], "Healthy").into_response())
}

async fn version() -> Response {
    (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        r#"{"version":"23.4.0","timestamp":"0001-01-01T00:00:00"}"#,
    )
        .into_response()
}

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, Error> {
    let mut values = headers.get_all(name).iter();
    let raw = values.next();
    if values.next().is_some() {
        return Err(Error::Invalid("duplicate request context header"));
    }
    raw.map(|v| {
        v.to_str()
            .map_err(|_| Error::Invalid("invalid request context header"))
    })
    .transpose()
}

impl Catalog {
    async fn authenticate(
        &self,
        headers: &HeaderMap,
        publishing: bool,
    ) -> Result<(Partition, ServiceToken), Error> {
        let unauthorized = || Error::Unauthorized(self.settings.authority.clone());
        let raw = single(headers, "authorization")?.ok_or_else(unauthorized)?;
        let (scheme, token) = raw.split_once(' ').ok_or_else(unauthorized)?;
        if !scheme.eq_ignore_ascii_case("Bearer") || token.trim().is_empty() {
            return Err(unauthorized());
        }
        let (audience, scope) = if publishing {
            (&self.settings.s2s_audience, PUBLISH_SCOPE)
        } else {
            (&self.settings.audience, READ_SCOPE)
        };
        let principal = self
            .verifier
            .verify_access_token(audience, token)
            .await
            .map_err(|err| match err {
                AuthError::InvalidToken => unauthorized(),
                _ => Error::Identity,
            })?;
        if !principal.scopes.iter().any(|s| s == scope)
            || (publishing && (principal.client_id.is_none() || principal.subject.is_some()))
        {
            return Err(Error::Forbidden);
        }
        let partition = Partition {
            account: principal.account_id.ok_or(Error::Forbidden)?,
            tenant: principal.partition_id.ok_or(Error::Forbidden)?,
        };
        // A standalone listener cannot assume that internal headers came from the vendor's gateway.
        for (name, expected) in [
            ("x-uipath-internal-accountid", partition.account),
            ("x-uipath-internal-tenantid", partition.tenant),
        ] {
            match single(headers, name)? {
                Some(value) if Uuid::parse_str(value).ok() != Some(expected) => {
                    return Err(Error::Forbidden);
                }
                None if !publishing => {
                    return Err(Error::Invalid("missing account or tenant context"));
                }
                _ => {}
            }
        }
        Ok((partition, principal))
    }
}

async fn publish(
    State(app): State<Catalog>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Error> {
    let (part, _) = app.authenticate(&headers, true).await?;
    let media = single(&headers, "content-type")?.and_then(|v| v.split(';').next());
    if !media.is_some_and(|v| {
        v.trim()
            .eq_ignore_ascii_case("application/cloudevents+json")
    }) {
        return Err(Error::MediaType);
    }
    let event: Event = serde_json::from_slice(&body)
        .map_err(|_| Error::Invalid("malformed structured CloudEvent"))?;
    app.store.ingest(part, &event).await?;
    Ok(StatusCode::OK)
}

#[derive(Deserialize, Default)]
struct PageParams {
    skip: Option<i32>,
    take: Option<i32>,
    name: Option<String>,
}

fn folder_selector(headers: &HeaderMap) -> Result<Option<FolderSelector>, Error> {
    let mut selectors = Vec::new();
    if let Some(key) = single(headers, "x-uipath-folderkey")? {
        selectors.push(FolderSelector {
            key: Some(Uuid::parse_str(key).map_err(|_| Error::Invalid("invalid folder key"))?),
            ..Default::default()
        });
    }
    if let Some(id) = single(headers, "x-uipath-organizationunitid")? {
        selectors.push(FolderSelector {
            id: Some(
                id.parse()
                    .map_err(|_| Error::Invalid("invalid organization unit ID"))?,
            ),
            ..Default::default()
        });
    }
    if let Some(path) = single(headers, "x-uipath-folderpath")? {
        selectors.push(FolderSelector {
            path: Some(path.to_owned()),
            ..Default::default()
        });
    }
    if let Some(encoded) = single(headers, "x-uipath-folderpath-encoded")? {
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| Error::Invalid("invalid encoded folder path"))?;
        let (pairs, remainder) = bytes.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(Error::Invalid("invalid UTF-16LE folder path"));
        }
        let units: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        let path = String::from_utf16(&units)
            .map_err(|_| Error::Invalid("invalid UTF-16LE folder path"))?;
        selectors.push(FolderSelector {
            path: Some(path),
            ..Default::default()
        });
    }
    if selectors.len() > 1 {
        return Err(Error::Invalid("use one folder selector"));
    }
    Ok(selectors.pop())
}

async fn entities(
    State(app): State<Catalog>,
    headers: HeaderMap,
    Query(page): Query<PageParams>,
) -> Result<Response, Error> {
    list(app, headers, page, None, false, None).await
}
async fn by_type(
    State(app): State<Catalog>,
    headers: HeaderMap,
    RoutePath(kind): RoutePath<String>,
    Query(page): Query<PageParams>,
) -> Result<Response, Error> {
    list(app, headers, page, Some(kind), true, None).await
}
async fn search(
    State(app): State<Catalog>,
    headers: HeaderMap,
    Query(page): Query<PageParams>,
) -> Result<Response, Error> {
    list(app, headers, page, None, true, None).await
}
async fn dependencies(
    State(app): State<Catalog>,
    headers: HeaderMap,
    RoutePath(key): RoutePath<String>,
) -> Result<Response, Error> {
    list(app, headers, PageParams::default(), None, true, Some(key)).await
}

async fn list(
    app: Catalog,
    headers: HeaderMap,
    page: PageParams,
    kind: Option<String>,
    across: bool,
    parent: Option<String>,
) -> Result<Response, Error> {
    let (part, principal) = app.authenticate(&headers, false).await?;
    let parent = parent
        .map(|key| Uuid::parse_str(&key))
        .transpose()
        .map_err(|_| Error::Invalid("invalid entity key"))?;
    let folder = match parent {
        None => match folder_selector(&headers)? {
            Some(s) => Some(app.store.resolve_folder(part, s).await?),
            None => None,
        },
        Some(_) => None,
    };
    let take = if parent.is_some() {
        i32::MAX
    } else {
        page.take.unwrap_or(100)
    };
    let skip = page.skip.unwrap_or(0);
    if skip < 0 || take < 0 {
        return Err(Error::Invalid("skip and take must be nonnegative"));
    }
    let query = Search {
        folder,
        across_folders: across,
        kind,
        name: page.name,
        skip: i64::from(skip),
        take: i64::from(take),
    };
    let access = app
        .store
        .authorized(part, &principal, &app.settings.grants, &query, parent)
        .await?;
    Ok(json(app.store.search(part, &access, query, parent).await?))
}
