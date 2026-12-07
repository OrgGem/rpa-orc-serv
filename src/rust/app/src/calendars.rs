//! `/odata/Calendars` CRUD and `CalendarExists` against 23.4 `dbo.Calendars`.

use crate::{
    access::{ApiError, json_body},
    odata::{self, Options},
    service::{App, Services},
};
use axum::{
    Router,
    extract::{RawQuery, Request, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get as get_route, post},
};
use chrono::{NaiveDate, NaiveDateTime};
use orchestrator_sql::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Calendars", get_route(list).post(create))
        .route(
            "/odata/Calendars/UiPath.Server.Configuration.OData.CalendarExists",
            post(calendar_exists),
        )
}

pub fn parse_excluded_dates(raw: Option<&str>) -> Vec<NaiveDate> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for part in text.split(',') {
        let s = part.trim();
        if s.is_empty() {
            continue;
        }
        let date_part = s.split(['T', ' ']).next().unwrap_or(s);
        if let Ok(d) = NaiveDate::parse_from_str(date_part, "%Y-%m-%d") {
            out.push(d);
        } else if let Ok(d) = NaiveDate::parse_from_str(date_part, "%m/%d/%Y") {
            out.push(d);
        } else if let Ok(d) = NaiveDate::parse_from_str(date_part, "%Y/%m/%d") {
            out.push(d);
        } else if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f") {
            out.push(dt.date());
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn format_excluded_dates_db(dates: &[String]) -> Result<String, ApiError> {
    let mut parsed = Vec::with_capacity(dates.len());
    for raw in dates {
        let s = raw.trim();
        let date_part = s.split(['T', ' ']).next().unwrap_or(s);
        let d = NaiveDate::parse_from_str(date_part, "%Y-%m-%d")
            .or_else(|_| NaiveDate::parse_from_str(date_part, "%m/%d/%Y"))
            .or_else(|_| NaiveDate::parse_from_str(date_part, "%Y/%m/%d"))
            .map_err(|_| ApiError::bad("Invalid date in ExcludedDates; expected YYYY-MM-DD or ISO-8601."))?;
        parsed.push(d);
    }
    parsed.sort();
    parsed.dedup();
    Ok(parsed
        .into_iter()
        .map(|d| format!("{}T00:00:00Z", d.format("%Y-%m-%d")))
        .collect::<Vec<_>>()
        .join(","))
}

fn format_excluded_dates_dto(raw: Option<&str>) -> Vec<String> {
    parse_excluded_dates(raw)
        .into_iter()
        .map(|d| format!("{}T00:00:00Z", d.format("%Y-%m-%d")))
        .collect()
}

async fn query_calendars(conn: &mut Connection, tenant_id: i32, id: Option<i64>) -> Result<Vec<Value>, ApiError> {
    let rows = conn
        .query(
            "SELECT Id, Name, Dates FROM dbo.Calendars
             WHERE TenantId = @P1 AND IsDeleted = 0 AND (@P2 IS NULL OR Id = @P2)
             ORDER BY Id",
            &[&tenant_id, &id],
        )
        .await?
        .into_first_result()
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let dates = format_excluded_dates_dto(r.get::<&str, _>("Dates"));
            json!({
                "Id": r.get::<i64, _>("Id"),
                "Name": r.get::<&str, _>("Name").unwrap_or(""),
                "TimeZoneId": "UTC",
                "ExcludedDates": dates,
            })
        })
        .collect())
}

async fn list(State(s): State<App>, h: HeaderMap, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(&h, "OR.Jobs.Read", &["Settings.View", "Schedules.View"])
        .await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let mut all = query_calendars(&mut db, a.tenant_id, None).await?;
    let total = all.len() as i64;
    let start = usize::try_from(opts.skip).unwrap_or(usize::MAX).min(all.len());
    let len = usize::try_from(opts.top).unwrap_or(1000).min(all.len() - start);
    let page = all.drain(start..start + len).collect();
    opts.page(&s.base, "Calendars", page, opts.count.then_some(total), StatusCode::OK)
}

pub async fn get(s: &Services, h: &HeaderMap, id: i64, query: Option<&str>) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(h, "OR.Jobs.Read", &["Settings.View", "Schedules.View"])
        .await?;
    let opts = Options::parse(query, true)?;
    let mut db = s.db.connect().await?;
    let item = query_calendars(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    opts.item(&s.base, "Calendars", item)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CalendarInput {
    name: String,
    #[serde(default)]
    excluded_dates: Vec<String>,
}

async fn create(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Jobs.Write", &["Settings.Edit", "Schedules.Create"])
        .await?;
    let input: CalendarInput = json_body(request).await?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 256 {
        return Err(ApiError::bad("Calendar Name must contain 1 to 256 characters."));
    }
    let dates_text = format_excluded_dates_db(&input.excluded_dates)?;
    let quartz_name = format!("tenant_{}_{}", a.tenant_id, Uuid::new_v4().simple());
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             IF EXISTS (SELECT 1 FROM dbo.Calendars WHERE TenantId = @P1 AND Name = @P2 AND IsDeleted = 0)
                 THROW 50501, 'A calendar with this name already exists.', 1;
             INSERT dbo.Calendars (Name, TenantId, QuartzCalendarName, IsDeleted, CreationTime, Dates)
             VALUES (@P2, @P1, @P3, 0, GETUTCDATE(), NULLIF(@P4, N''));
             SELECT CONVERT(bigint, SCOPE_IDENTITY()) AS Id;",
            &[&a.tenant_id, &name, &quartz_name.as_str(), &dates_text.as_str()],
        )
        .await
        .map_err(|e| {
            if let orchestrator_sql::tiberius::error::Error::Server(ref srv) = e
                && srv.code() == 50501
            {
                return ApiError::new(StatusCode::CONFLICT, "A calendar with this name already exists.");
            }
            ApiError::from(e)
        })?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    let id = row.get::<i64, _>("Id").ok_or_else(ApiError::internal)?;
    let item = query_calendars(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::internal)?;
    let mut reply = Options::parse(None, true)?.item(&s.base, "Calendars", item)?;
    *reply.status_mut() = StatusCode::CREATED;
    Ok(reply)
}

pub async fn put(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Jobs.Write", &["Settings.Edit", "Schedules.Edit"])
        .await?;
    let input: CalendarInput = json_body(request).await?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad("Calendar Name is required."));
    }
    let dates_text = format_excluded_dates_db(&input.excluded_dates)?;
    let mut db = s.db.connect().await?;
    let res = db
        .execute(
            "UPDATE dbo.Calendars
             SET Name = @P3, Dates = NULLIF(@P4, N''), LastModificationTime = GETUTCDATE()
             WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0;",
            &[&a.tenant_id, &id, &name, &dates_text.as_str()],
        )
        .await?;
    if res.rows_affected().first().copied().unwrap_or(0) == 0 {
        return Err(ApiError::missing());
    }
    let item = query_calendars(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    Options::parse(None, true)?.item(&s.base, "Calendars", item)
}

pub async fn delete(s: &Services, h: &HeaderMap, id: i64) -> Result<StatusCode, ApiError> {
    let a = s
        .tenant_access(h, "OR.Jobs.Write", &["Settings.Edit", "Schedules.Delete"])
        .await?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             IF NOT EXISTS (SELECT 1 FROM dbo.Calendars WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0)
             BEGIN SELECT 'missing' AS s; RETURN; END;
             IF EXISTS (SELECT 1 FROM dbo.ProcessSchedules WHERE TenantId = @P1 AND CalendarId = @P2 AND IsDeleted = 0)
             BEGIN SELECT 'in_use' AS s; RETURN; END;
             UPDATE dbo.Calendars SET IsDeleted = 1, DeletionTime = GETUTCDATE() WHERE Id = @P2 AND TenantId = @P1;
             SELECT 'ok' AS s;",
            &[&a.tenant_id, &id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    match row.get::<&str, _>("s") {
        Some("missing") => Err(ApiError::missing()),
        Some("in_use") => Err(ApiError::new(StatusCode::CONFLICT, "Calendar is referenced by a schedule.")),
        Some("ok") => Ok(StatusCode::NO_CONTENT),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CalendarExistsReq {
    #[serde(alias = "CalendarName")]
    calendar_name: String,
}

async fn calendar_exists(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Jobs.Read", &["Settings.View", "Schedules.View"])
        .await?;
    let input: CalendarExistsReq = json_body(request).await?;
    let mut db = s.db.connect().await?;
    let exists = db
        .query(
            "SELECT 1 FROM dbo.Calendars WHERE TenantId = @P1 AND Name = @P2 AND IsDeleted = 0",
            &[&a.tenant_id, &input.calendar_name.trim()],
        )
        .await?
        .into_row()
        .await?
        .is_some();
    Ok(odata::response(
        StatusCode::OK,
        json!({
            "@odata.context": format!("{}/odata/$metadata#Edm.Boolean", s.base.trim_end_matches('/')),
            "value": exists,
        }),
    ))
}
