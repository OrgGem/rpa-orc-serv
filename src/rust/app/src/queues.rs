//! Queue admission and folder-scoped transaction discovery on the 23.4 tables.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, Path, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get as get_route, post},
};
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use orchestrator_sql::{Connection, tiberius};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use url::form_urlencoded;
use uuid::Uuid;

use crate::{
    access::{ApiError, json_body},
    odata::{Options, string_literal},
    service::{App, Services, entity_id},
};

#[cfg(test)]
#[path = "queues/tests.rs"]
mod tests;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Queues/UiPathODataSvc.AddQueueItem", post(add))
        .route(
            "/odata/Queues/UiPathODataSvc.StartTransaction",
            post(start_transaction),
        )
        .route("/odata/QueueItems", get_route(list))
        .route(
            "/odata/QueueDefinitions",
            get_route(list_definitions).post(create_definition),
        )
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
    let perms: &[&str] = if entity == Entity::Items {
        &["Queues.View", "Transactions.View"]
    } else {
        &["Queues.View"]
    };
    let access = s.workflow_access(h, "OR.Queues.Read", perms).await?;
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

fn encode_dynamic_properties(map: Option<Map<String, Value>>) -> String {
    let content = map
        .map(|m| json!({"DynamicProperties": m}))
        .unwrap_or(Value::Null);
    // JSON.NET's default string escaping additionally escapes these three Unicode line separators.
    content
        .to_string()
        .replace('\u{0085}', "\\u0085")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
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
        let specific = encode_dynamic_properties(self.specific_content);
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

async fn insert_with_machine(
    conn: &mut Connection,
    tenant: i32,
    folder: i64,
    actor: (Option<&str>, Option<Uuid>),
    machine_id: Option<i64>,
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
                &machine_id,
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

#[allow(dead_code)]
async fn insert(
    conn: &mut Connection,
    tenant: i32,
    folder: i64,
    actor: (Option<&str>, Option<Uuid>),
    item: &Admission,
) -> Result<i64, ApiError> {
    insert_with_machine(conn, tenant, folder, actor, None, item).await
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
    let access = s
        .workflow_access(
            request.headers(),
            "OR.Queues.Write",
            &["Queues.View", "Transactions.Create"],
        )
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
    let id =
        insert_with_machine(&mut conn, tenant, folder, access.actor(), access.machine_id, &item)
            .await?;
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
    s.schedule_wakeup.notify_one();
    Ok(res)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct QueueDefInput {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    max_number_of_retries: i32,
    #[serde(default)]
    accept_automatically_retry: bool,
    #[serde(default)]
    enforce_unique_reference: bool,
    #[serde(default)]
    sla_in_minutes: i32,
    #[serde(default)]
    risk_sla_in_minutes: i32,
    #[serde(default)]
    specific_data_json_schema: Option<String>,
    #[serde(default)]
    output_data_json_schema: Option<String>,
    #[serde(default)]
    analytics_data_json_schema: Option<String>,
}

async fn create_definition(
    State(s): State<App>,
    RawQuery(raw): RawQuery,
    request: Request,
) -> Result<Response, ApiError> {
    let access = s
        .access(request.headers(), "OR.Queues.Write", "Queues.Create")
        .await?;
    let (opt, _) = options(Entity::Definitions, raw.as_deref(), true)?;
    let input: QueueDefInput = json_body(request).await?;
    let name = input.name.trim();
    if name.is_empty() || name.encode_utf16().count() > 256 {
        return Err(ApiError::bad("Name must contain 1 to 256 characters."));
    }
    if input.max_number_of_retries < 0
        || input.sla_in_minutes < 0
        || input.risk_sla_in_minutes < 0
    {
        return Err(ApiError::bad("Retry and SLA values cannot be negative."));
    }
    let mut conn = s.db.connect().await?;
    let row = conn
        .query(
            include_str!("queues/create_definition.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &name,
                &input.description.as_deref(),
                &input.max_number_of_retries,
                &input.accept_automatically_retry,
                &input.enforce_unique_reference,
                &input.specific_data_json_schema.as_deref(),
                &input.output_data_json_schema.as_deref(),
                &input.analytics_data_json_schema.as_deref(),
                &input.sla_in_minutes,
                &input.risk_sla_in_minutes,
            ],
        )
        .await
        .map_err(sql_error)?
        .into_row()
        .await
        .map_err(sql_error)?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => {
            let id: i64 = row.get("id").ok_or_else(ApiError::internal)?;
            let filter = Filter {
                id: Some(id),
                ..Default::default()
            };
            let (mut rows, _) = read(
                &mut conn,
                access.folder.tenant_id,
                access.folder.id,
                Entity::Definitions,
                &opt,
                &filter,
            )
            .await?;
            let mut resp = opt.item(
                &s.base,
                "QueueDefinitions",
                rows.pop().ok_or_else(ApiError::internal)?,
            )?;
            *resp.status_mut() = StatusCode::CREATED;
            Ok(resp)
        }
        1 => Err(
            ApiError::new(StatusCode::CONFLICT, "A queue with this name already exists.")
                .with_code(1001),
        ),
        _ => Err(ApiError::internal()),
    }
}

pub async fn delete_definition(
    s: &Services,
    h: &HeaderMap,
    id: i64,
) -> Result<StatusCode, ApiError> {
    let access = s.access(h, "OR.Queues.Write", "Queues.Delete").await?;
    let mut conn = s.db.connect().await?;
    let row = conn
        .query(
            include_str!("queues/delete_definition.sql"),
            &[&access.folder.tenant_id, &access.folder.id, &id],
        )
        .await
        .map_err(sql_error)?
        .into_row()
        .await
        .map_err(sql_error)?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => Ok(StatusCode::NO_CONTENT),
        1 => Err(ApiError::missing()),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
struct StartTransactionRequest {
    #[serde(rename = "transactionData")]
    transaction_data: TransactionDataInput,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TransactionDataInput {
    name: String,
    #[serde(default)]
    robot_identifier: Option<Uuid>,
    #[serde(default)]
    specific_content: Option<Map<String, Value>>,
    #[serde(default)]
    defer_date: Option<DateTime<Utc>>,
    #[serde(default)]
    due_date: Option<DateTime<Utc>>,
    #[serde(default)]
    reference: Option<String>,
    #[serde(default)]
    reference_filter_option: Option<String>,
}

async fn start_transaction(
    State(s): State<App>,
    RawQuery(raw): RawQuery,
    request: Request,
) -> Result<Response, ApiError> {
    let access = s
        .workflow_access(
            request.headers(),
            "OR.Queues.Write",
            &[
                "Queues.View",
                "Transactions.View",
                "Transactions.Create",
                "Transactions.Edit",
            ],
        )
        .await?;
    let (opt, _) = options(Entity::Items, raw.as_deref(), true)?;
    let input: StartTransactionRequest = json_body(request).await?;
    let data = input.transaction_data;
    let queue_name = data.name.trim();
    if queue_name.is_empty() {
        return Err(ApiError::bad("Queue Name is required."));
    }
    let starts_with = match data.reference_filter_option.as_deref() {
        None | Some("Equals") => false,
        Some("StartsWith") => true,
        _ => return Err(ApiError::bad("Invalid ReferenceFilterOption.")),
    };
    let specific_json = data
        .specific_content
        .map(|m| encode_dynamic_properties(Some(m)));
    let defer = datetime(data.defer_date)?;
    let due = datetime(data.due_date)?;
    let reference = data.reference.as_deref().map(str::trim);

    let mut conn = s.db.connect().await?;
    let row = conn
        .query(
            include_str!("queues/start_transaction.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &queue_name,
                &data.robot_identifier,
                &reference,
                &starts_with,
                &specific_json.as_deref(),
                &defer.as_deref(),
                &due.as_deref(),
            ],
        )
        .await
        .map_err(sql_error)?
        .into_row()
        .await
        .map_err(sql_error)?
        .ok_or_else(ApiError::internal)?;

    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => {
            let id: i64 = row.get("id").ok_or_else(ApiError::internal)?;
            let filter = Filter {
                id: Some(id),
                ..Default::default()
            };
            let (mut rows, _) = read(
                &mut conn,
                access.folder.tenant_id,
                access.folder.id,
                Entity::Items,
                &opt,
                &filter,
            )
            .await?;
            opt.item(
                &s.base,
                "QueueItems",
                rows.pop().ok_or_else(ApiError::internal)?,
            )
        }
        1 => Err(ApiError::missing().with_code(1002)),
        2 => Err(ApiError::new(
            StatusCode::NOT_IMPLEMENTED,
            "Encrypted queues are unsupported.",
        )),
        3 => Ok(StatusCode::NO_CONTENT.into_response()),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
struct SetProgressRequest {
    #[serde(default)]
    progress: Option<String>,
}

pub async fn set_transaction_progress_route(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let id = entity_id(&key, "QueueItems")
        .or_else(|| entity_id(&key, "Queues"))
        .ok_or_else(ApiError::missing)?;
    let access = s
        .workflow_access(
            request.headers(),
            "OR.Queues.Write",
            &["Queues.View", "Transactions.Edit"],
        )
        .await?;
    let input: SetProgressRequest = json_body(request).await?;
    let mut conn = s.db.connect().await?;
    let row = conn
        .query(
            include_str!("queues/set_progress.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &id,
                &input.progress.as_deref(),
            ],
        )
        .await
        .map_err(sql_error)?
        .into_row()
        .await
        .map_err(sql_error)?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => Ok(StatusCode::OK),
        1 => Err(ApiError::missing()),
        2 => Err(ApiError::new(
            StatusCode::CONFLICT,
            "Queue item is not InProgress.",
        )),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
struct SetResultRequest {
    #[serde(rename = "transactionResult")]
    transaction_result: TransactionResultInput,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TransactionResultInput {
    is_successful: bool,
    #[serde(default)]
    processing_exception: Option<ProcessingExceptionInput>,
    #[serde(default)]
    defer_date: Option<DateTime<Utc>>,
    #[serde(default)]
    due_date: Option<DateTime<Utc>>,
    #[serde(default)]
    output: Option<Map<String, Value>>,
    #[serde(default)]
    analytics: Option<Map<String, Value>>,
    #[serde(default)]
    progress: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ProcessingExceptionInput {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    details: Option<String>,
    #[serde(rename = "Type", default)]
    kind: Option<String>,
    #[serde(default)]
    associated_image_file_path: Option<String>,
}

pub async fn set_transaction_result_route(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let id = entity_id(&key, "Queues")
        .or_else(|| entity_id(&key, "QueueItems"))
        .ok_or_else(ApiError::missing)?;
    let access = s
        .workflow_access(
            request.headers(),
            "OR.Queues.Write",
            &["Queues.View", "Transactions.Edit"],
        )
        .await?;
    let input: SetResultRequest = json_body(request).await?;
    let res = input.transaction_result;
    if !res.is_successful && res.processing_exception.is_none() {
        return Err(ApiError::bad(
            "ProcessingException is required when IsSuccessful is false.",
        ));
    }
    let (ex_type, ex_reason, ex_details, ex_image) = match res.processing_exception {
        Some(ex) => {
            let kind = match ex.kind.as_deref() {
                None | Some("ApplicationException") => 0,
                Some("BusinessException") => 1,
                _ => return Err(ApiError::bad("Unsupported ProcessingException Type.")),
            };
            (Some(kind), ex.reason, ex.details, ex.associated_image_file_path)
        }
        None => (None, None, None, None),
    };
    let output_json = res.output.map(|m| encode_dynamic_properties(Some(m)));
    let analytics_json = res.analytics.map(|m| encode_dynamic_properties(Some(m)));
    let defer = datetime(res.defer_date)?;
    let due = datetime(res.due_date)?;

    let mut conn = s.db.connect().await?;
    let row = conn
        .query(
            include_str!("queues/set_result.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &id,
                &res.is_successful,
                &ex_type,
                &ex_reason.as_deref(),
                &ex_details.as_deref(),
                &ex_image.as_deref(),
                &output_json.as_deref(),
                &analytics_json.as_deref(),
                &res.progress.as_deref(),
                &defer.as_deref(),
                &due.as_deref(),
            ],
        )
        .await
        .map_err(sql_error)?
        .into_row()
        .await
        .map_err(sql_error)?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => Ok(StatusCode::OK),
        1 => Err(ApiError::missing()),
        2 => Err(ApiError::new(
            StatusCode::CONFLICT,
            "Queue item is not InProgress.",
        )),
        _ => Err(ApiError::internal()),
    }
}

pub async fn get_processing_history_route(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let id = entity_id(&key, "QueueItems").ok_or_else(ApiError::missing)?;
    let access = s
        .workflow_access(
            &h,
            "OR.Queues.Read",
            &["Queues.View", "Transactions.View"],
        )
        .await?;
    let (opt, _) = options(Entity::Items, raw.as_deref(), false)?;
    let mut conn = s.db.connect().await?;
    let row = conn
        .query(
            include_str!("queues/history.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &id,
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
    if row.get::<i32, _>("status").unwrap_or(-1) != 0 {
        return Err(ApiError::missing());
    }
    let items: Vec<Value> = serde_json::from_str(
        row.get::<&str, _>("items").ok_or_else(ApiError::internal)?,
    )
    .map_err(|_| ApiError::internal())?;
    let count = if opt.count { row.get("total") } else { None };
    opt.page(&s.base, "QueueItems", items, count, StatusCode::OK)
}
