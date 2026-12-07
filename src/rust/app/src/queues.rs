//! Queue admission and folder-scoped transaction discovery on the 23.4 tables.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
    routing::{get as get_route, post},
};
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use orchestrator_sql::{Connection, tiberius};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use url::form_urlencoded;
use uuid::Uuid;

use crate::{
    access::{Access, ApiError},
    odata::{Options, string_literal},
    service::{App, Services},
};

#[cfg(test)]
#[path = "queues/tests.rs"]
mod tests;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Queues/UiPathODataSvc.AddQueueItem", post(add))
        .route("/odata/QueueItems", get_route(list))
        .route("/odata/QueueDefinitions", get_route(list_definitions))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Entity {
    Items,
    Definitions,
}

impl Entity {
    fn name(self) -> &'static str {
        match self {
            Self::Items => "QueueItems",
            Self::Definitions => "QueueDefinitions",
        }
    }

    fn properties(self) -> &'static [&'static str] {
        match self {
            Self::Items => &[
                "Id",
                "Key",
                "QueueDefinitionId",
                "ProcessingException",
                "Encrypted",
                "SpecificContent",
                "Output",
                "OutputData",
                "Analytics",
                "AnalyticsData",
                "Status",
                "ReviewStatus",
                "ReviewerUserId",
                "Reference",
                "ProcessingExceptionType",
                "DueDate",
                "RiskSlaDate",
                "Priority",
                "DeferDate",
                "StartProcessing",
                "EndProcessing",
                "SecondsInPreviousAttempts",
                "AncestorId",
                "RetryNumber",
                "SpecificData",
                "CreationTime",
                "Progress",
                "RowVersion",
                "OrganizationUnitId",
                "OrganizationUnitFullyQualifiedName",
            ],
            Self::Definitions => &[
                "Id",
                "Key",
                "Name",
                "Description",
                "MaxNumberOfRetries",
                "AcceptAutomaticallyRetry",
                "EnforceUniqueReference",
                "Encrypted",
                "SpecificDataJsonSchema",
                "OutputDataJsonSchema",
                "AnalyticsDataJsonSchema",
                "CreationTime",
                "ProcessScheduleId",
                "SlaInMinutes",
                "RiskSlaInMinutes",
                "ReleaseId",
                "IsProcessInCurrentFolder",
                "FoldersCount",
                "OrganizationUnitId",
                "OrganizationUnitFullyQualifiedName",
                "Tags",
            ],
        }
    }
}

#[derive(Default)]
struct Filter {
    id: Option<i64>,
    definition: Option<i64>,
    text: Option<String>,
}

fn options(entity: Entity, raw: Option<&str>, single: bool) -> Result<(Options, Filter), ApiError> {
    let mut common = form_urlencoded::Serializer::new(String::new());
    let mut filter = Filter::default();
    let mut filtered = false;
    for (k, v) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        if k != "$filter" {
            common.append_pair(&k, &v);
            continue;
        }
        if single || filtered {
            return Err(ApiError::bad("Unexpected $filter."));
        }
        filtered = true;
        let (field, rest) = v
            .trim()
            .split_once(char::is_whitespace)
            .ok_or_else(ApiError::unsupported)?;
        let (op, value) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .ok_or_else(ApiError::unsupported)?;
        if op != "eq" {
            return Err(ApiError::unsupported());
        }
        let value = value.trim();
        let id = || {
            value
                .parse::<i64>()
                .map_err(|_| ApiError::bad("Invalid queue identifier."))
        };
        match (entity, field) {
            (_, "Id") => filter.id = Some(id()?),
            (Entity::Items, "QueueDefinitionId") => filter.definition = Some(id()?),
            (Entity::Items, "Reference") | (Entity::Definitions, "Name") => {
                filter.text = Some(string_literal(value)?)
            }
            _ => return Err(ApiError::unsupported()),
        }
    }
    let opt = Options::parse(Some(&common.finish()), single)?;
    if opt
        .select
        .iter()
        .any(|f| !entity.properties().contains(&f.as_str()))
    {
        return Err(ApiError::bad("Unknown or unavailable queue property."));
    }
    Ok((opt, filter))
}

async fn read(
    conn: &mut Connection,
    tenant: i32,
    folder: i64,
    entity: Entity,
    opt: &Options,
    filter: &Filter,
) -> Result<(Vec<Value>, Option<i64>), ApiError> {
    let sql = match entity {
        Entity::Items => include_str!("queues/items.sql"),
        Entity::Definitions => include_str!("queues/definitions.sql"),
    };
    let row = conn
        .query(
            sql,
            &[
                &tenant,
                &folder,
                &filter.id,
                &filter.definition,
                &filter.text,
                &i64::from(opt.skip),
                &i64::from(opt.top),
                &opt.count,
            ],
        )
        .await
        .map_err(sql_error)?
        .into_row()
        .await
        .map_err(sql_error)?
        .ok_or_else(ApiError::internal)?;
    let content = row.get::<&str, _>("items").ok_or_else(ApiError::internal)?;
    Ok((
        serde_json::from_str(content).map_err(|_| ApiError::internal())?,
        row.get("total"),
    ))
}

async fn query(
    s: &Services,
    h: &HeaderMap,
    entity: Entity,
    id: Option<i64>,
    raw: Option<&str>,
) -> Result<Response, ApiError> {
    let access = s.access(h, "OR.Queues.Read", "Queues.View").await?;
    if entity == Entity::Items {
        access
            .check(&s.db, access.folder.key, "Transactions.View")
            .await?;
    }
    let (opt, mut filter) = options(entity, raw, id.is_some())?;
    if id.is_some() {
        filter.id = id;
    }
    let mut conn = s.db.connect().await?;
    let (mut rows, count) = read(
        &mut conn,
        access.folder.tenant_id,
        access.folder.id,
        entity,
        &opt,
        &filter,
    )
    .await?;
    if id.is_some() {
        opt.item(
            &s.base,
            entity.name(),
            rows.pop().ok_or_else(ApiError::missing)?,
        )
    } else {
        opt.page(&s.base, entity.name(), rows, count, StatusCode::OK)
    }
}

async fn list(
    State(s): State<App>,
    h: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    query(&s, &h, Entity::Items, None, raw.as_deref()).await
}
async fn list_definitions(
    State(s): State<App>,
    h: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    query(&s, &h, Entity::Definitions, None, raw.as_deref()).await
}
pub async fn get(
    s: &Services,
    h: &HeaderMap,
    id: i64,
    raw: Option<&str>,
) -> Result<Response, ApiError> {
    query(s, h, Entity::Items, Some(id), raw).await
}
pub async fn get_definition(
    s: &Services,
    h: &HeaderMap,
    id: i64,
    raw: Option<&str>,
) -> Result<Response, ApiError> {
    query(s, h, Entity::Definitions, Some(id), raw).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddRequest {
    #[serde(rename = "itemData")]
    item: ItemData,
}

#[derive(Default, Deserialize)]
enum Priority {
    #[default]
    High = 0,
    Normal = 1,
    Low = 2,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct ItemData {
    name: String,
    #[serde(default)]
    priority: Priority,
    reference: Option<String>,
    specific_content: Option<Map<String, Value>>,
    defer_date: Option<DateTime<Utc>>,
    due_date: Option<DateTime<Utc>>,
    risk_sla_date: Option<DateTime<Utc>>,
    // Present on the input DTO. CreateQueueItemAsync does not copy Progress on admission.
    #[serde(rename = "Progress")]
    _progress: Option<String>,
}

struct Admission {
    name: String,
    priority: i32,
    reference: Option<String>,
    specific: String,
    defer: Option<String>,
    due: Option<String>,
    risk: Option<String>,
}

fn datetime(value: Option<DateTime<Utc>>) -> Result<Option<String>, ApiError> {
    value
        .map(|dt| {
            // UiPath's SqlDateRangeAttribute caps the last calendar date at exactly 23:59:59.
            if !(1753..=9999).contains(&dt.year())
                || dt.nanosecond() >= 1_000_000_000
                || (dt.date_naive() == NaiveDate::from_ymd_opt(9999, 12, 31).unwrap()
                    && dt.time().num_seconds_from_midnight() == 86399
                    && dt.nanosecond() != 0)
            {
                return Err(ApiError::bad("Date is outside the SQL datetime range."));
            }
            // A datetime2 intermediate preserves sub-millisecond rounding when SQL converts to datetime.
            Ok(format!(
                "{}.{:07}",
                dt.format("%Y-%m-%dT%H:%M:%S"),
                dt.nanosecond() / 100
            ))
        })
        .transpose()
}

impl ItemData {
    fn validate(self, max_kib: u32) -> Result<Admission, ApiError> {
        if self
            .reference
            .as_deref()
            .is_some_and(|r| r.encode_utf16().count() > 128)
        {
            return Err(ApiError::bad(
                "The queue item reference exceeds 128 characters.",
            ));
        }
        if self
            .specific_content
            .as_ref()
            .is_some_and(|m| m.keys().any(|k| k.contains([':', '.', '@'])))
        {
            return Err(ApiError::bad(
                "A specific content property name contains an invalid character.",
            )
            .with_code(1000));
        }
        let content = self
            .specific_content
            .map(|m| json!({"DynamicProperties":m}))
            .unwrap_or(Value::Null);
        // JSON.NET's default string escaping additionally escapes these three Unicode line separators.
        let specific = content
            .to_string()
            .replace('\u{0085}', "\\u0085")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
        if specific.encode_utf16().count() as u64 * 2 >= u64::from(max_kib.max(1)) * 1024 {
            return Err(ApiError::bad("Queue item specific data is too large.").with_code(1865));
        }
        Ok(Admission {
            name: self.name,
            priority: self.priority as i32,
            reference: self.reference.map(|r| r.trim().to_owned()),
            specific,
            defer: datetime(self.defer_date)?,
            due: datetime(self.due_date)?,
            risk: datetime(self.risk_sla_date)?,
        })
    }
}

fn sql_error(error: tiberius::error::Error) -> ApiError {
    if let tiberius::error::Error::Server(ref e) = error {
        match e.code() {
            50101 => return ApiError::missing().with_code(1002),
            50102 => {
                return ApiError::new(
                    StatusCode::NOT_IMPLEMENTED,
                    "Queue admission requires schema validation, encryption, a queue trigger or a subscribed webhook.",
                );
            }
            50103 => return ApiError::forbidden(),
            50104 => {
                return ApiError::bad("A reference is required for this queue.").with_code(1850);
            }
            50105 => {
                return ApiError::new(
                    StatusCode::NOT_IMPLEMENTED,
                    "The queue has no originating folder.",
                );
            }
            2601 | 2627 => {
                return ApiError::new(
                    StatusCode::CONFLICT,
                    "A transaction with this reference already exists.",
                )
                .with_code(1016);
            }
            _ => (),
        }
    }
    ApiError::internal()
}

async fn insert(
    conn: &mut Connection,
    tenant: i32,
    folder: i64,
    actor: (Option<&str>, Option<Uuid>),
    item: &Admission,
) -> Result<i64, ApiError> {
    let row = conn
        .query(
            include_str!("queues/add.sql"),
            &[
                &tenant,
                &folder,
                &item.name,
                &item.priority,
                &item.reference,
                &item.specific,
                &item.defer,
                &item.due,
                &item.risk,
                &actor.0,
                &actor.1,
            ],
        )
        .await
        .map_err(sql_error)?
        .into_row()
        .await
        .map_err(sql_error)?
        .ok_or_else(ApiError::internal)?;
    row.get::<i64, _>("Id").ok_or_else(ApiError::internal)
}

fn request_limit(max_kib: u32) -> usize {
    // A single UTF-16 code unit can arrive as six ASCII bytes in a JSON Unicode escape.
    // Allow room for the envelope and cap at the installed 23.4 IIS request limit.
    let encoded = u64::from(max_kib.max(1)) * 1024 * 3 + 64 * 1024;
    encoded.clamp(2 * 1024 * 1024, 300 * 1024 * 1024) as usize
}

async fn request_data(mut request: Request, max_kib: u32) -> Result<Admission, ApiError> {
    DefaultBodyLimit::max(request_limit(max_kib)).apply(&mut request);
    let Json(input) = Json::<AddRequest>::from_request(request, &())
        .await
        .map_err(|e| match e.status() {
            StatusCode::PAYLOAD_TOO_LARGE => ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "The queue request body is too large.",
            ),
            StatusCode::UNSUPPORTED_MEDIA_TYPE => ApiError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Expected a JSON request body.",
            ),
            _ => ApiError::bad("Invalid AddQueueItem request."),
        })?;
    input.item.validate(max_kib)
}

async fn add(
    State(s): State<App>,
    RawQuery(raw): RawQuery,
    request: Request,
) -> Result<Response, ApiError> {
    let access: Access = s
        .access(request.headers(), "OR.Queues.Write", "Queues.View")
        .await?;
    access
        .check(&s.db, access.folder.key, "Transactions.Create")
        .await?;
    let (opt, _) = options(Entity::Items, raw.as_deref(), true)?;
    let item = request_data(request, s.queue_max_specific_data_kib).await?;
    let mut conn = s.db.connect().await?;
    conn.simple_query("BEGIN TRANSACTION")
        .await
        .map_err(sql_error)?
        .into_results()
        .await
        .map_err(sql_error)?;
    let tenant = access.folder.tenant_id;
    let folder = access.folder.id;
    let id = insert(&mut conn, tenant, folder, access.actor(), &item).await?;
    let filter = Filter {
        id: Some(id),
        ..Default::default()
    };
    let (mut rows, _) = read(&mut conn, tenant, folder, Entity::Items, &opt, &filter).await?;
    let mut res = opt.item(
        &s.base,
        "QueueItems",
        rows.pop().ok_or_else(ApiError::internal)?,
    )?;
    *res.status_mut() = StatusCode::CREATED;
    let location = format!("{}/odata/QueueItems({id})", s.base.trim_end_matches('/'));
    res.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(&location).map_err(|_| ApiError::internal())?,
    );
    conn.simple_query("COMMIT TRANSACTION")
        .await
        .map_err(sql_error)?
        .into_results()
        .await
        .map_err(sql_error)?;
    Ok(res)
}
