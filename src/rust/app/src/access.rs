use axum::{
    Json,
    extract::{FromRequest, Request},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use orchestrator_identity::{AuthError, Scheme, TokenIdentity, Verifier};
use orchestrator_sql::{
    Database, DbError, Folder, FolderSelector, has_folder_permission, has_tenant_permission,
    resolve_folder,
};
use serde_json::{Value, json};
use uuid::Uuid;

pub async fn json_body<T: serde::de::DeserializeOwned>(request: Request) -> Result<T, ApiError> {
    match Json::<T>::from_request(request, &()).await {
        Ok(Json(value)) => Ok(value),
        Err(err) => match err.status() {
            StatusCode::PAYLOAD_TOO_LARGE => {
                Err(ApiError::new(err.status(), "Request body is too large."))
            }
            StatusCode::UNSUPPORTED_MEDIA_TYPE => {
                Err(ApiError::new(err.status(), "Expected application/json."))
            }
            _ => Err(ApiError::bad("Invalid JSON request body.")),
        },
    }
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
    code: u32,
    realm: Option<axum::http::HeaderValue>,
}

impl ApiError {
    pub(crate) fn status_code(&self) -> StatusCode {
        self.status
    }

    pub(crate) fn message(&self) -> &str {
        &self.message
    }
}

impl ApiError {
    pub fn with_code(mut self, code: u32) -> Self {
        self.code = code;
        self
    }
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: 0,
            realm: None,
        }
    }
    pub fn with_realm(mut self, authority: &str) -> Self {
        if self.status == StatusCode::UNAUTHORIZED {
            self.realm =
                axum::http::HeaderValue::from_str(&format!("Bearer realm=\"{}\"", authority)).ok();
        }
        self
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    pub fn forbidden() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "You are not authorized to perform this operation.",
        )
    }
    pub fn missing() -> Self {
        Self::new(StatusCode::NOT_FOUND, "Item not found.")
    }
    pub fn unsupported() -> Self {
        Self::new(
            StatusCode::NOT_IMPLEMENTED,
            "This operation is outside the native 23.4 port.",
        )
    }
    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The operation could not be completed.",
        )
    }
    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "You are not authenticated!")
    }
}

impl From<orchestrator_core::JobError> for ApiError {
    fn from(err: orchestrator_core::JobError) -> Self {
        let status =
            StatusCode::from_u16(err.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        Self {
            status,
            message: if status.is_server_error() {
                "The job operation could not be completed.".into()
            } else {
                err.to_string()
            },
            code: err.code().unwrap_or(0),
            realm: None,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let unauthorized = self.status == StatusCode::UNAUTHORIZED;
        let details = unauthorized
            .then_some("You should be authenticated (sign in) in order to perform this operation.");
        let body = json!({"message":self.message, "errorCode":self.code, "result":Value::Null,
            "targetUrl":Value::Null,"success":false,"error":{"code":self.code,"message":self.message,
            "details":details,"validationErrors":Value::Null},"unAuthorizedRequest":unauthorized,"__abp":true});
        let mut res = (self.status, Json(body)).into_response();
        res.headers_mut().insert(
            header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("application/json; charset=utf-8"),
        );
        if unauthorized {
            res.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                self.realm
                    .unwrap_or_else(|| axum::http::HeaderValue::from_static("Bearer")),
            );
        }
        res
    }
}

impl From<DbError> for ApiError {
    fn from(_: DbError) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "Database unavailable.")
    }
}

impl From<orchestrator_sql::tiberius::error::Error> for ApiError {
    fn from(_: orchestrator_sql::tiberius::error::Error) -> Self {
        Self::internal()
    }
}

pub struct Access {
    pub folder: Folder,
    identity: TokenIdentity,
    subject: Option<Uuid>,
}

fn folder_selector(headers: &HeaderMap) -> Result<FolderSelector, ApiError> {
    let mut selected = None;
    for name in [
        "x-uipath-organizationunitid",
        "x-uipath-folderkey",
        "x-uipath-folderpath",
        "x-uipath-folderpath-encoded",
    ] {
        for header in headers.get_all(name) {
            if selected.is_some() {
                return Err(ApiError::bad("Specify one folder selector."));
            }
            let value = header
                .to_str()
                .map_err(|_| ApiError::bad("Invalid folder header."))?;
            let selector = match name {
                "x-uipath-organizationunitid" => FolderSelector::Id(
                    value
                        .parse::<i64>()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or_else(|| ApiError::bad("Invalid folder id."))?,
                ),
                "x-uipath-folderkey" => FolderSelector::Key(
                    Uuid::parse_str(value).map_err(|_| ApiError::bad("Invalid folder key."))?,
                ),
                _ => {
                    let path = if name.ends_with("-encoded") {
                        let bytes = STANDARD
                            .decode(value)
                            .map_err(|_| ApiError::bad("Invalid Base64 folder path."))?;
                        let (pairs, remainder) = bytes.as_chunks::<2>();
                        if !remainder.is_empty() {
                            return Err(ApiError::bad("Invalid UTF-16LE folder path."));
                        }
                        let units = pairs
                            .iter()
                            .copied()
                            .map(u16::from_le_bytes)
                            .collect::<Vec<_>>();
                        String::from_utf16(&units)
                            .map_err(|_| ApiError::bad("Invalid UTF-16LE folder path."))?
                    } else {
                        value.to_owned()
                    };
                    let qualified = path.trim_start_matches('/');
                    if qualified.is_empty()
                        || qualified
                            .split('/')
                            .any(|part| matches!(part, "" | "." | ".."))
                    {
                        return Err(ApiError::bad("Use a fully qualified modern folder path."));
                    }
                    FolderSelector::Path(qualified.to_owned())
                }
            };
            selected = Some(selector);
        }
    }
    selected.ok_or_else(|| ApiError::bad("A folder selector header is required."))
}

pub(crate) fn parse_folder_selector(headers: &HeaderMap) -> Result<FolderSelector, ApiError> {
    folder_selector(headers)
}

pub(crate) fn has_folder_selector(headers: &HeaderMap) -> bool {
    [
        "x-uipath-organizationunitid",
        "x-uipath-folderkey",
        "x-uipath-folderpath",
        "x-uipath-folderpath-encoded",
    ]
    .iter()
    .any(|name| headers.contains_key(*name))
}

pub struct TenantAccess {
    pub tenant_id: i32,
    pub(crate) partition_id: Uuid,
    pub(crate) client_id: Option<String>,
    pub(crate) subject: Option<Uuid>,
}

#[allow(dead_code)]
pub struct WorkflowAccess {
    pub folder: Folder,
    pub client_id: Option<String>,
    pub subject: Option<Uuid>,
    pub machine_id: Option<i64>,
    pub partition_id: Uuid,
}

#[allow(dead_code)]
impl WorkflowAccess {
    #[allow(dead_code)]
    pub fn partition(&self) -> Uuid {
        self.partition_id
    }

    pub fn actor(&self) -> (Option<&str>, Option<Uuid>) {
        (self.client_id.as_deref(), self.subject)
    }
}

pub(crate) fn extract_bearer(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    let value = value.to_str().map_err(|_| ApiError::unauthorized())?;
    let (method, token) = value.split_once(' ').ok_or_else(ApiError::unauthorized)?;
    if values.next().is_some()
        || !method.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token.contains(char::is_whitespace)
    {
        return Err(ApiError::unauthorized());
    }
    Ok(Some(token.to_owned()))
}

async fn verify_bearer(
    verifier: &Verifier,
    headers: &HeaderMap,
    scope: &str,
) -> Result<(TokenIdentity, Option<Uuid>), ApiError> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values
        .next()
        .and_then(|h| h.to_str().ok())
        .ok_or_else(ApiError::unauthorized)?;
    let (method, token) = value.split_once(' ').ok_or_else(ApiError::unauthorized)?;
    if values.next().is_some()
        || !method.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token.contains(char::is_whitespace)
    {
        return Err(ApiError::unauthorized());
    }
    let mut identity = None;
    for scheme in [Scheme::OAuth, Scheme::User] {
        match verifier.verify(scheme, token).await {
            Ok(id) => {
                identity = Some(id);
                break;
            }
            Err(AuthError::InvalidToken) => continue,
            Err(_) => {
                return Err(ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Identity metadata unavailable.",
                ));
            }
        }
    }
    let identity = identity.ok_or_else(ApiError::unauthorized)?;
    let common = scope
        .rsplit_once('.')
        .map(|(base, _)| base)
        .unwrap_or(scope);
    if !scope.is_empty()
        && identity.scheme == Scheme::OAuth
        && !identity.scopes.iter().any(|s| s == common || s == scope)
    {
        return Err(ApiError::forbidden());
    }
    let subject = identity
        .subject
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_| ApiError::forbidden())?;
    Ok((identity, subject))
}

impl TenantAccess {
    pub async fn require(
        db: &Database,
        verifier: &Verifier,
        headers: &HeaderMap,
        scope: &str,
        permissions: &[&str],
    ) -> Result<Self, ApiError> {
        let (identity, subject) = verify_bearer(verifier, headers, scope).await?;
        let client = if identity.scheme == Scheme::OAuth {
            identity.client_id.as_deref()
        } else {
            None
        };
        for permission in permissions {
            if let Some(tenant_id) =
                has_tenant_permission(db, identity.partition_id, client, subject, permission)
                    .await?
            {
                return Ok(Self {
                    tenant_id,
                    partition_id: identity.partition_id,
                    client_id: client.map(str::to_owned),
                    subject,
                });
            }
        }
        Err(ApiError::forbidden())
    }

    pub async fn authenticated(
        db: &Database,
        verifier: &Verifier,
        headers: &HeaderMap,
    ) -> Result<Self, ApiError> {
        let (identity, subject) = verify_bearer(verifier, headers, "").await?;
        let client = if identity.scheme == Scheme::OAuth {
            identity.client_id.as_deref()
        } else {
            None
        };
        let mut conn = db.connect().await?;
        let row = conn
            .query(
                "SELECT t.Id
                 FROM dbo.Tenants AS t
                 JOIN dbo.Users AS u ON u.TenantId=t.Id AND u.IsActive=1 AND u.IsDeleted=0
                 WHERE t.[Key]=CONVERT(nvarchar(36),@P1) AND t.IsActive=1 AND t.IsDeleted=0
                   AND ((@P3 IS NOT NULL AND u.Type IN (0,2) AND u.[Key]=@P3)
                     OR (@P3 IS NULL AND @P2 IS NOT NULL AND u.Type=5 AND u.ExternalClientId COLLATE Latin1_General_100_BIN2=@P2))",
                &[&identity.partition_id, &client, &subject],
            )
            .await
            .map_err(|_| ApiError::internal())?
            .into_row()
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::forbidden)?;
        let tenant_id = row.get::<i32, _>(0).ok_or_else(ApiError::internal)?;
        Ok(Self {
            tenant_id,
            partition_id: identity.partition_id,
            client_id: client.map(str::to_owned),
            subject,
        })
    }

    pub fn partition(&self) -> Uuid {
        self.partition_id
    }
}

impl Access {
    pub fn partition(&self) -> Uuid {
        self.identity.partition_id
    }
    pub async fn require(
        db: &Database,
        verifier: &Verifier,
        headers: &HeaderMap,
        scope: &str,
        permission: &str,
    ) -> Result<Self, ApiError> {
        let (identity, subject) = verify_bearer(verifier, headers, scope).await?;
        let folder = resolve_folder(db, identity.partition_id, folder_selector(headers)?)
            .await?
            .ok_or_else(ApiError::forbidden)?;
        let access = Self {
            folder,
            identity,
            subject,
        };
        access.check(db, access.folder.key, permission).await?;
        Ok(access)
    }

    pub async fn check(
        &self,
        db: &Database,
        folder: Uuid,
        permission: &str,
    ) -> Result<(), ApiError> {
        let (client, user) = self.actor();
        if !has_folder_permission(db, self.partition(), folder, client, user, permission).await? {
            return Err(ApiError::forbidden());
        }
        Ok(())
    }

    pub fn actor(&self) -> (Option<&str>, Option<Uuid>) {
        let client = if self.identity.scheme == Scheme::OAuth {
            self.identity.client_id.as_deref()
        } else {
            None
        };
        (client, self.subject)
    }
}
