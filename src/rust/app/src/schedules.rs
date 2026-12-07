//! `/odata/ProcessSchedules`, Quartz cron + timezone + Calendar evaluator,
//! and persistent startup-recovered Time & Queue Trigger background scheduler.

use crate::{
    access::{ApiError, json_body},
    calendars::parse_excluded_dates,
    odata::{self, Options},
    robots_service::notify_folder_machines,
    service::{App, Services, entity_id},
};
use axum::{
    Router,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get as get_route, post},
};
use chrono::{DateTime, Datelike, Duration as ChronoDuration, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use orchestrator_core::SqlJobStore;
use orchestrator_sql::Connection;
use windows_timezones::WindowsTimezone;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::Arc,
};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/ProcessSchedules", get_route(list).post(create))
        .route(
            "/odata/ProcessSchedules/UiPath.Server.Configuration.OData.SetEnabled",
            post(set_enabled),
        )
        .route(
            "/odata/ProcessSchedules/UiPath.Server.Configuration.OData.ValidateProcessSchedule",
            post(validate_schedule),
        )
        .route("/odata/ProcessSchedules/{operation}", get_route(schedule_get_op))
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.Activate",
            post(activate),
        )
}

fn schedule_timezone(id: &str) -> Result<Tz, ApiError> {
    match id.trim() {
        "" | "Coordinated Universal Time" => Ok(chrono_tz::UTC),
        name => name
            .parse::<Tz>()
            .ok()
            .or_else(|| name.parse::<WindowsTimezone>().ok().map(Tz::from))
            .ok_or_else(|| ApiError::bad("Unknown TimeZoneId.")),
    }
}

#[derive(Clone, Debug)]
struct FieldMatcher {
    any: bool,
    last_day: bool,
    allowed: BTreeSet<u32>,
}

impl FieldMatcher {
    fn parse(raw: &str, min: u32, max: u32, names: &[(&str, u32)], sunday_wrap: bool) -> Result<Self, ApiError> {
        let token = raw.trim().to_ascii_uppercase();
        if token == "*" || token == "?" {
            return Ok(Self {
                any: true,
                last_day: false,
                allowed: BTreeSet::new(),
            });
        }
        if token == "L" && max == 31 {
            return Ok(Self {
                any: false,
                last_day: true,
                allowed: BTreeSet::new(),
            });
        }
        let mut allowed = BTreeSet::new();
        for part in token.split(',') {
            let part = part.trim();
            if part.is_empty() {
                return Err(ApiError::bad("Empty cron field component."));
            }
            let (range_part, step) = if let Some((l, r)) = part.split_once('/') {
                let s = r.parse::<u32>().ok().filter(|n| *n > 0)
                    .ok_or_else(|| ApiError::bad("Invalid cron step value."))?;
                (l, s)
            } else {
                (part, 1)
            };
            let parse_num = |v: &str| -> Result<u32, ApiError> {
                if let Some(&(_, mapped)) = names.iter().find(|&&(n, _)| n == v) {
                    return Ok(mapped);
                }
                let mut n = v.parse::<u32>().map_err(|_| ApiError::bad("Invalid cron value."))?;
                if sunday_wrap && n == 0 {
                    n = 1;
                }
                if n < min || n > max {
                    return Err(ApiError::bad("Cron value out of range."));
                }
                Ok(n)
            };
            let (start, end) = if range_part == "*" || range_part == "?" {
                (min, max)
            } else if let Some((a, b)) = range_part.split_once('-') {
                let sa = parse_num(a)?;
                let sb = parse_num(b)?;
                if sa > sb {
                    return Err(ApiError::bad("Invalid cron range."));
                }
                (sa, sb)
            } else {
                let single = parse_num(range_part)?;
                if part.contains('/') {
                    (single, max)
                } else {
                    (single, single)
                }
            };
            let mut val = start;
            while val <= end {
                allowed.insert(val);
                val += step;
            }
        }
        Ok(Self {
            any: false,
            last_day: false,
            allowed,
        })
    }

    fn matches(&self, value: u32, last_day_of_month: Option<u32>) -> bool {
        if self.any {
            return true;
        }
        if self.last_day {
            return last_day_of_month.is_some_and(|l| value == l);
        }
        self.allowed.contains(&value)
    }
}

#[derive(Clone, Debug)]
pub struct QuartzCron {
    sec: FieldMatcher,
    min: FieldMatcher,
    hour: FieldMatcher,
    dom: FieldMatcher,
    month: FieldMatcher,
    dow: FieldMatcher,
}

const MONTH_NAMES: &[(&str, u32)] = &[
    ("JAN", 1), ("FEB", 2), ("MAR", 3), ("APR", 4), ("MAY", 5), ("JUN", 6),
    ("JUL", 7), ("AUG", 8), ("SEP", 9), ("OCT", 10), ("NOV", 11), ("DEC", 12),
];

const DOW_NAMES: &[(&str, u32)] = &[
    ("SUN", 1), ("MON", 2), ("TUE", 3), ("WED", 4), ("THU", 5), ("FRI", 6), ("SAT", 7),
];

fn days_in_month(year: i32, month: u32) -> u32 {
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    next.and_then(|d| d.pred_opt()).map_or(30, |d| d.day())
}

impl QuartzCron {
    pub fn parse(expr: &str) -> Result<Self, ApiError> {
        let parts: Vec<&str> = expr.split_whitespace().collect();
        if !matches!(parts.len(), 6 | 7) {
            return Err(ApiError::bad("Cron expression must have 6 or 7 Quartz fields."));
        }
        Ok(Self {
            sec: FieldMatcher::parse(parts[0], 0, 59, &[], false)?,
            min: FieldMatcher::parse(parts[1], 0, 59, &[], false)?,
            hour: FieldMatcher::parse(parts[2], 0, 23, &[], false)?,
            dom: FieldMatcher::parse(parts[3], 1, 31, &[], false)?,
            month: FieldMatcher::parse(parts[4], 1, 12, MONTH_NAMES, false)?,
            dow: FieldMatcher::parse(parts[5], 1, 7, DOW_NAMES, true)?,
        })
    }

    fn matches_date(&self, date: NaiveDate) -> bool {
        if !self.month.matches(date.month(), None) {
            return false;
        }
        let dim = days_in_month(date.year(), date.month());
        let quartz_dow = date.weekday().num_days_from_sunday() + 1;
        if self.dom.any && self.dow.any {
            true
        } else if self.dom.any {
            self.dow.matches(quartz_dow, None)
        } else if self.dow.any {
            self.dom.matches(date.day(), Some(dim))
        } else {
            self.dom.matches(date.day(), Some(dim)) && self.dow.matches(quartz_dow, None)
        }
    }

    pub fn matches_local(&self, dt: NaiveDateTime) -> bool {
        self.matches_date(dt.date())
            && self.hour.matches(dt.hour(), None)
            && self.min.matches(dt.minute(), None)
            && self.sec.matches(dt.second(), None)
    }

    fn due_at(&self, utc: DateTime<Utc>, zone: Tz, excluded: &[NaiveDate]) -> bool {
        let local = utc.with_timezone(&zone).naive_local();
        self.matches_local(local)
            && excluded.binary_search(&local.date()).is_err()
            && zone
                .from_local_datetime(&local)
                .earliest()
                .is_some_and(|first| first == utc)
    }

    pub fn next_after(
        &self,
        from_utc: DateTime<Utc>,
        zone: Tz,
        excluded: &[NaiveDate],
    ) -> Option<DateTime<Utc>> {
        let mut cursor = (from_utc + ChronoDuration::seconds(1))
            .with_timezone(&zone)
            .naive_local();
        cursor = NaiveDateTime::new(
            cursor.date(),
            chrono::NaiveTime::from_hms_opt(cursor.hour(), cursor.minute(), cursor.second())?,
        );
        let max_date = cursor.date() + ChronoDuration::days(366 * 2);
        while cursor.date() <= max_date {
            if !self.matches_date(cursor.date()) || excluded.binary_search(&cursor.date()).is_ok() {
                cursor = NaiveDateTime::new(
                    cursor.date().succ_opt()?,
                    chrono::NaiveTime::from_hms_opt(0, 0, 0)?,
                );
                continue;
            }
            if !self.hour.matches(cursor.hour(), None) {
                cursor += ChronoDuration::hours(1);
                cursor = NaiveDateTime::new(
                    cursor.date(),
                    chrono::NaiveTime::from_hms_opt(cursor.hour(), 0, 0)?,
                );
                continue;
            }
            if !self.min.matches(cursor.minute(), None) {
                cursor += ChronoDuration::minutes(1);
                cursor = NaiveDateTime::new(
                    cursor.date(),
                    chrono::NaiveTime::from_hms_opt(cursor.hour(), cursor.minute(), 0)?,
                );
                continue;
            }
            // A skipped wall time has no occurrence. A repeated wall time fires on its first pass.
            if self.sec.matches(cursor.second(), None)
                && let Some(candidate) = zone.from_local_datetime(&cursor).earliest()
                && candidate > from_utc
            {
                return Some(candidate.to_utc());
            }
            cursor += ChronoDuration::seconds(1);
        }
        None
    }
}

fn job_priority_name(p: Option<i32>) -> Option<&'static str> {
    match p {
        Some(-1) => Some("Low"),
        Some(0) => Some("Normal"),
        Some(1) => Some("High"),
        _ => None,
    }
}

fn parse_job_priority(raw: Option<&str>) -> Result<Option<i32>, ApiError> {
    match raw {
        None => Ok(None),
        Some("Low") => Ok(Some(-1)),
        Some("Normal") => Ok(Some(0)),
        Some("High") => Ok(Some(1)),
        Some(_) => Err(ApiError::bad("Invalid JobPriority.")),
    }
}

fn stop_strategy_name(s: Option<i32>) -> Option<&'static str> {
    match s {
        Some(1) => Some("SoftStop"),
        Some(2) => Some("Kill"),
        _ => None,
    }
}

fn parse_stop_strategy(raw: Option<&str>) -> Result<Option<i32>, ApiError> {
    match raw {
        None | Some("") => Ok(None),
        Some("SoftStop") => Ok(Some(1)),
        Some("Kill") => Ok(Some(2)),
        _ => Err(ApiError::bad("Invalid StopStrategy.")),
    }
}

async fn query_schedules(
    conn: &mut Connection,
    tenant_id: i32,
    folder_id: i64,
    id: Option<i64>,
) -> Result<Vec<Value>, ApiError> {
    let rows = conn
        .query(
            "SELECT ps.Id, ps.[Key], ps.Name, ps.Enabled, ps.ReleaseId, r.[Key] AS ReleaseKey,
                    r.Name AS ReleaseName, r.ProcessKey AS PackageName,
                    ps.JobPriority, ps.SpecificPriorityValue, ps.RuntimeType,
                    ps.StartProcessCron, ps.StartProcessCronDetails, ps.StartStrategy,
                    ps.StopProcessExpression, ps.StopStrategy, ps.KillProcessExpression,
                    ps.TimeZoneId, ps.UseCalendar, ps.CalendarId, c.Name AS CalendarName, c.Dates AS CalendarDates,
                    ps.InputArguments, ps.QueueDefinitionId, qd.Name AS QueueDefinitionName,
                    ps.ItemsActivationThreshold, ps.ItemsPerJobActivationTarget, ps.MaxJobsForActivation,
                    ps.ResumeOnSameContext, ps.Description, ps.RunAsMe
             FROM dbo.ProcessSchedules ps
             JOIN dbo.Releases r ON r.Id = ps.ReleaseId AND r.TenantId = ps.TenantId AND r.IsDeleted = 0
             LEFT JOIN dbo.Calendars c ON c.Id = ps.CalendarId AND c.TenantId = ps.TenantId AND c.IsDeleted = 0
             LEFT JOIN dbo.QueueDefinitions qd ON qd.Id = ps.QueueDefinitionId AND qd.TenantId = ps.TenantId AND qd.IsDeleted = 0
             WHERE ps.TenantId = @P1 AND ps.OrganizationUnitId = @P2 AND ps.IsDeleted = 0
               AND (@P3 IS NULL OR ps.Id = @P3)
             ORDER BY ps.Id",
            &[&tenant_id, &folder_id, &id],
        )
        .await?
        .into_first_result()
        .await?;

    let now = Utc::now();
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let enabled = r.get::<bool, _>("Enabled").unwrap_or(false);
        let cron = r.get::<&str, _>("StartProcessCron").unwrap_or("");
        let tz = r.get::<&str, _>("TimeZoneId").unwrap_or("UTC");
        let use_cal = r.get::<bool, _>("UseCalendar").unwrap_or(false);
        let qid = r.get::<i64, _>("QueueDefinitionId");
        let next_occ = if enabled && qid.is_none() && !cron.trim().is_empty() {
            QuartzCron::parse(cron).ok().and_then(|c| {
                let excl = if use_cal {
                    parse_excluded_dates(r.get::<&str, _>("CalendarDates"))
                } else {
                    Vec::new()
                };
                c.next_after(now, schedule_timezone(tz).ok()?, &excl)
                    .map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            })
        } else {
            None
        };
        let rt_name = match r.get::<i32, _>("RuntimeType").unwrap_or(2) {
            1 => "Attended",
            0 => "NonProduction",
            3 => "Development",
            5 => "Headless",
            7 => "TestAutomation",
            _ => "Unattended",
        };
        out.push(json!({
            "Id": r.get::<i64, _>("Id"),
            "Key": r.get::<Uuid, _>("Key"),
            "Name": r.get::<&str, _>("Name").unwrap_or(""),
            "Enabled": enabled,
            "ReleaseId": r.get::<i64, _>("ReleaseId"),
            "ReleaseKey": r.get::<Uuid, _>("ReleaseKey"),
            "ReleaseName": r.get::<&str, _>("ReleaseName").unwrap_or(""),
            "PackageName": r.get::<&str, _>("PackageName").unwrap_or(""),
            "JobPriority": job_priority_name(r.get::<i32, _>("JobPriority")),
            "SpecificPriorityValue": r.get::<i32, _>("SpecificPriorityValue"),
            "RuntimeType": rt_name,
            "StartProcessCron": cron,
            "StartProcessCronDetails": r.get::<&str, _>("StartProcessCronDetails").unwrap_or("{}"),
            "StartProcessCronSummary": if qid.is_some() { "Queue trigger" } else { cron },
            "StartProcessNextOccurrence": next_occ,
            "StartStrategy": r.get::<i32, _>("StartStrategy").unwrap_or(0),
            "StopProcessExpression": r.get::<&str, _>("StopProcessExpression"),
            "StopStrategy": stop_strategy_name(r.get::<i32, _>("StopStrategy")),
            "KillProcessExpression": r.get::<&str, _>("KillProcessExpression"),
            "TimeZoneId": tz,
            "TimeZoneIana": schedule_timezone(tz).ok().map(|zone| zone.name()),
            "UseCalendar": use_cal,
            "CalendarId": r.get::<i64, _>("CalendarId"),
            "CalendarName": r.get::<&str, _>("CalendarName"),
            "InputArguments": r.get::<&str, _>("InputArguments"),
            "QueueDefinitionId": qid,
            "QueueDefinitionName": r.get::<&str, _>("QueueDefinitionName"),
            "ItemsActivationThreshold": r.get::<i64, _>("ItemsActivationThreshold").unwrap_or(1),
            "ItemsPerJobActivationTarget": r.get::<i64, _>("ItemsPerJobActivationTarget").unwrap_or(1),
            "MaxJobsForActivation": r.get::<i32, _>("MaxJobsForActivation").unwrap_or(1),
            "ResumeOnSameContext": r.get::<bool, _>("ResumeOnSameContext").unwrap_or(false),
            "Description": r.get::<&str, _>("Description"),
            "RunAsMe": r.get::<bool, _>("RunAsMe").unwrap_or(false),
            "ExecutorRobots": [],
            "MachineRobots": [],
            "Tags": [],
        }));
    }
    Ok(out)
}

async fn list(State(s): State<App>, h: HeaderMap, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let a = s.access(&h, "OR.Jobs.Read", "Schedules.View").await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let mut all = query_schedules(&mut db, a.folder.tenant_id, a.folder.id, None).await?;
    let total = all.len() as i64;
    let start = usize::try_from(opts.skip).unwrap_or(usize::MAX).min(all.len());
    let len = usize::try_from(opts.top).unwrap_or(1000).min(all.len() - start);
    let page = all.drain(start..start + len).collect();
    opts.page(&s.base, "ProcessSchedules", page, opts.count.then_some(total), StatusCode::OK)
}

pub async fn get(s: &Services, h: &HeaderMap, id: i64, query: Option<&str>) -> Result<Response, ApiError> {
    let a = s.access(h, "OR.Jobs.Read", "Schedules.View").await?;
    let opts = Options::parse(query, true)?;
    let mut db = s.db.connect().await?;
    let item = query_schedules(&mut db, a.folder.tenant_id, a.folder.id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    opts.item(&s.base, "ProcessSchedules", item)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ScheduleInput {
    name: String,
    #[serde(default = "default_true")]
    enabled: bool,
    release_id: Option<i64>,
    release_key: Option<Uuid>,
    start_process_cron: Option<String>,
    start_process_cron_details: Option<String>,
    start_strategy: Option<i32>,
    stop_process_expression: Option<String>,
    stop_strategy: Option<String>,
    kill_process_expression: Option<String>,
    time_zone_id: Option<String>,
    #[serde(default)]
    use_calendar: bool,
    calendar_id: Option<i64>,
    input_arguments: Option<String>,
    queue_definition_id: Option<i64>,
    queue_definition_name: Option<String>,
    items_activation_threshold: Option<i64>,
    items_per_job_activation_target: Option<i64>,
    max_jobs_for_activation: Option<i32>,
    job_priority: Option<String>,
    specific_priority_value: Option<i32>,
    #[serde(default)]
    resume_on_same_context: bool,
    description: Option<String>,
    #[serde(default)]
    run_as_me: bool,
}

fn default_true() -> bool {
    true
}

fn validate_schedule_input(input: &ScheduleInput) -> Result<(), ApiError> {
    if input.name.trim().is_empty() || input.name.len() > 256 {
        return Err(ApiError::bad("Schedule Name must contain 1 to 256 characters."));
    }
    if input.queue_definition_id.is_none() && input.queue_definition_name.is_none() {
        let cron = input.start_process_cron.as_deref().unwrap_or("").trim();
        if cron.is_empty() {
            return Err(ApiError::bad("Time triggers require StartProcessCron."));
        }
        QuartzCron::parse(cron)?;
        schedule_timezone(input.time_zone_id.as_deref().unwrap_or("UTC"))?;
    }
    if let Some(args) = input.input_arguments.as_deref().filter(|s| !s.trim().is_empty()) {
        serde_json::from_str::<serde_json::Map<String, Value>>(args)
            .map_err(|_| ApiError::bad("InputArguments must be a JSON object."))?;
    }
    Ok(())
}

async fn resolve_release_and_queue(
    conn: &mut Connection,
    tenant_id: i32,
    folder_id: i64,
    input: &ScheduleInput,
) -> Result<(i64, Option<i64>), ApiError> {
    let release_row = conn
        .query(
            "SELECT TOP (1) Id FROM dbo.Releases
             WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND IsDeleted = 0
               AND ((@P3 IS NOT NULL AND Id = @P3) OR (@P4 IS NOT NULL AND [Key] = @P4))",
            &[&tenant_id, &folder_id, &input.release_id, &input.release_key],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Release not found in this folder."))?;
    let release_id = release_row.get::<i64, _>(0).ok_or_else(ApiError::internal)?;

    let qid = if input.queue_definition_id.is_some() || input.queue_definition_name.is_some() {
        let qrow = conn
            .query(
                "SELECT TOP (1) qd.Id
                 FROM dbo.QueueOrganizationUnits qo
                 JOIN dbo.QueueDefinitions qd ON qd.Id = qo.QueueDefinitionId AND qd.TenantId = qo.TenantId AND qd.IsDeleted = 0
                 WHERE qo.TenantId = @P1 AND qo.OrganizationUnitId = @P2 AND qo.IsDeleted = 0
                   AND ((@P3 IS NOT NULL AND qd.Id = @P3) OR (@P4 IS NOT NULL AND qd.Name = @P4))",
                &[
                    &tenant_id,
                    &folder_id,
                    &input.queue_definition_id,
                    &input.queue_definition_name.as_deref(),
                ],
            )
            .await?
            .into_row()
            .await?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Queue definition not found in folder."))?;
        Some(qrow.get::<i64, _>(0).ok_or_else(ApiError::internal)?)
    } else {
        None
    };

    if input.use_calendar
        && let Some(cid) = input.calendar_id
    {
        let cal_ok = conn
            .query(
                "SELECT 1 FROM dbo.Calendars WHERE Id = @P1 AND TenantId = @P2 AND IsDeleted = 0",
                &[&cid, &tenant_id],
            )
            .await?
            .into_row()
            .await?
            .is_some();
        if !cal_ok {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "Calendar not found."));
        }
    }

    Ok((release_id, qid))
}

async fn create(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Schedules.Create")
        .await?;
    let input: ScheduleInput = json_body(request).await?;
    validate_schedule_input(&input)?;
    let stop_strategy = parse_stop_strategy(input.stop_strategy.as_deref())?;
    let job_priority = parse_job_priority(input.job_priority.as_deref())?;
    let mut db = s.db.connect().await?;
    let (release_id, qid) =
        resolve_release_and_queue(&mut db, a.folder.tenant_id, a.folder.id, &input).await?;
    let key = Uuid::new_v4();
    let cron = input.start_process_cron.as_deref().unwrap_or("");
    let cron_details = input.start_process_cron_details.as_deref().unwrap_or("{}");
    let tz = input.time_zone_id.as_deref().unwrap_or("UTC");
    let start_strategy = input.start_strategy.unwrap_or(0);
    let threshold = input.items_activation_threshold.unwrap_or(1).max(1);
    let per_target = input.items_per_job_activation_target.unwrap_or(1).max(1);
    let max_jobs = input.max_jobs_for_activation.unwrap_or(1).max(1);

    let row = db
        .query(
            "SET NOCOUNT ON;
             IF EXISTS (SELECT 1 FROM dbo.ProcessSchedules WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND Name = @P4 AND IsDeleted = 0)
                 THROW 50601, 'A schedule with this name already exists in the folder.', 1;
             INSERT dbo.ProcessSchedules (
                 [Key], Name, Enabled, OrganizationUnitId, TenantId, ReleaseId,
                 StartProcessCron, StartStrategy, StartProcessCronDetails, StopProcessExpression, StopStrategy,
                 TimeZoneId, UseCalendar, CalendarId, InputArguments,
                 QueueDefinitionId, ItemsActivationThreshold, ItemsPerJobActivationTarget, MaxJobsForActivation,
                 IsDeleted, CreationTime, JobPriority, SpecificPriorityValue, RuntimeType,
                 TotalSuccessful, CurrentConsecutiveSuccessful, TotalFailures, CurrentConsecutiveFailures,
                 ResumeOnSameContext, KillProcessExpression, Description, RunAsMe
             ) VALUES (
                 @P3, @P4, @P5, @P2, @P1, @P6,
                 @P7, @P8, @P9, @P10, @P11,
                 @P12, @P13, @P14, @P15,
                 @P16, @P17, @P18, @P19,
                 0, GETUTCDATE(), @P20, @P21, 2,
                 0, 0, 0, 0,
                 @P22, @P23, @P24, @P25
             );
             SELECT CONVERT(bigint, SCOPE_IDENTITY()) AS Id;",
            &[
                &a.folder.tenant_id,
                &a.folder.id,
                &key,
                &input.name.trim(),
                &input.enabled,
                &release_id,
                &cron,
                &start_strategy,
                &cron_details,
                &input.stop_process_expression.as_deref(),
                &stop_strategy,
                &tz,
                &input.use_calendar,
                &input.calendar_id,
                &input.input_arguments.as_deref(),
                &qid,
                &threshold,
                &per_target,
                &max_jobs,
                &job_priority,
                &input.specific_priority_value,
                &input.resume_on_same_context,
                &input.kill_process_expression.as_deref(),
                &input.description.as_deref(),
                &input.run_as_me,
            ],
        )
        .await
        .map_err(|e| {
            if let orchestrator_sql::tiberius::error::Error::Server(ref srv) = e
                && srv.code() == 50601
            {
                return ApiError::new(StatusCode::CONFLICT, "A schedule with this name already exists in the folder.");
            }
            ApiError::from(e)
        })?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    let id = row.get::<i64, _>("Id").ok_or_else(ApiError::internal)?;
    s.schedule_wakeup.notify_one();
    let item = query_schedules(&mut db, a.folder.tenant_id, a.folder.id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::internal)?;
    let mut reply = Options::parse(None, true)?.item(&s.base, "ProcessSchedules", item)?;
    *reply.status_mut() = StatusCode::CREATED;
    Ok(reply)
}

pub async fn put(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Schedules.Edit")
        .await?;
    let input: ScheduleInput = json_body(request).await?;
    validate_schedule_input(&input)?;
    let stop_strategy = parse_stop_strategy(input.stop_strategy.as_deref())?;
    let job_priority = parse_job_priority(input.job_priority.as_deref())?;
    let mut db = s.db.connect().await?;
    let (release_id, qid) =
        resolve_release_and_queue(&mut db, a.folder.tenant_id, a.folder.id, &input).await?;
    let cron = input.start_process_cron.as_deref().unwrap_or("");
    let tz = input.time_zone_id.as_deref().unwrap_or("UTC");
    let threshold = input.items_activation_threshold.unwrap_or(1).max(1);
    let per_target = input.items_per_job_activation_target.unwrap_or(1).max(1);
    let max_jobs = input.max_jobs_for_activation.unwrap_or(1).max(1);
    let res = db
        .execute(
            "UPDATE dbo.ProcessSchedules
             SET Name = @P4, Enabled = @P5, ReleaseId = @P6, StartProcessCron = @P7,
                 StopProcessExpression = @P8, StopStrategy = @P9, TimeZoneId = @P10,
                 UseCalendar = @P11, CalendarId = @P12, InputArguments = @P13,
                 QueueDefinitionId = @P14, ItemsActivationThreshold = @P15,
                 ItemsPerJobActivationTarget = @P16, MaxJobsForActivation = @P17,
                 JobPriority = @P18, SpecificPriorityValue = @P19,
                 ResumeOnSameContext = @P20, Description = @P21, LastModificationTime = GETUTCDATE()
             WHERE Id = @P3 AND TenantId = @P1 AND OrganizationUnitId = @P2 AND IsDeleted = 0;",
            &[
                &a.folder.tenant_id,
                &a.folder.id,
                &id,
                &input.name.trim(),
                &input.enabled,
                &release_id,
                &cron,
                &input.stop_process_expression.as_deref(),
                &stop_strategy,
                &tz,
                &input.use_calendar,
                &input.calendar_id,
                &input.input_arguments.as_deref(),
                &qid,
                &threshold,
                &per_target,
                &max_jobs,
                &job_priority,
                &input.specific_priority_value,
                &input.resume_on_same_context,
                &input.description.as_deref(),
            ],
        )
        .await?;
    if res.rows_affected().first().copied().unwrap_or(0) == 0 {
        return Err(ApiError::missing());
    }
    s.schedule_wakeup.notify_one();
    let item = query_schedules(&mut db, a.folder.tenant_id, a.folder.id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    Options::parse(None, true)?.item(&s.base, "ProcessSchedules", item)
}

pub async fn delete(s: &Services, h: &HeaderMap, id: i64) -> Result<StatusCode, ApiError> {
    let a = s.access(h, "OR.Jobs.Write", "Schedules.Delete").await?;
    let mut db = s.db.connect().await?;
    let res = db
        .execute(
            "UPDATE dbo.ProcessSchedules SET IsDeleted = 1, Enabled = 0, DeletionTime = GETUTCDATE()
             WHERE Id = @P3 AND TenantId = @P1 AND OrganizationUnitId = @P2 AND IsDeleted = 0;",
            &[&a.folder.tenant_id, &a.folder.id, &id],
        )
        .await?;
    if res.rows_affected().first().copied().unwrap_or(0) == 0 {
        return Err(ApiError::missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetEnabledReq {
    #[serde(alias = "ScheduleIds")]
    schedule_ids: Vec<i64>,
    #[serde(alias = "Enabled")]
    enabled: bool,
}

async fn set_enabled(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Schedules.Edit")
        .await?;
    let input: SetEnabledReq = json_body(request).await?;
    let ids_json = json!(input.schedule_ids).to_string();
    let mut db = s.db.connect().await?;
    db.query(
        "UPDATE dbo.ProcessSchedules SET Enabled = @P3, LastModificationTime = GETUTCDATE()
         WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND IsDeleted = 0
           AND Id IN (SELECT TRY_CONVERT(bigint, value) FROM OPENJSON(@P4));",
        &[&a.folder.tenant_id, &a.folder.id, &input.enabled, &ids_json.as_str()],
    )
    .await?;
    s.schedule_wakeup.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

async fn activate(
    State(s): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = entity_id(&key, "ProcessSchedules").ok_or_else(ApiError::missing)?;
    let a = s.access(&h, "OR.Jobs.Write", "Jobs.Create").await?;
    fire_schedule_id(&s, a.folder.tenant_id, a.folder.id, id, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn validate_schedule(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .access(request.headers(), "OR.Jobs.Write", "Schedules.Create")
        .await?;
    let input: ScheduleInput = json_body(request).await?;
    let mut errors = Vec::new();
    if let Err(e) = validate_schedule_input(&input) {
        errors.push(e.message().to_owned());
    } else {
        let mut db = s.db.connect().await?;
        if resolve_release_and_queue(&mut db, a.folder.tenant_id, a.folder.id, &input)
            .await
            .is_err()
        {
            errors.push("Referenced Release, QueueDefinition, or Calendar was not found in the folder.".to_owned());
        }
    }
    Ok(odata::response(
        StatusCode::OK,
        json!({
            "@odata.context": format!("{}/odata/$metadata#UiPath.Server.Configuration.OData.ValidationResultDto", s.base.trim_end_matches('/')),
            "IsValid": errors.is_empty(),
            "Errors": errors,
        }),
    ))
}

async fn schedule_get_op(
    State(s): State<App>,
    h: HeaderMap,
    Path(op): Path<String>,
) -> Result<Response, ApiError> {
    let a = s.access(&h, "OR.Jobs.Read", "Schedules.View").await?;
    let raw_key = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetRobotIdsForSchedule(key=")
        .and_then(|v| v.strip_suffix(')'))
        .ok_or_else(ApiError::missing)?;
    let _id: i64 = raw_key.trim().parse().map_err(|_| ApiError::bad("Invalid schedule key."))?;
    let _ = a;
    Ok(odata::response(
        StatusCode::OK,
        json!({
            "@odata.context": format!("{}/odata/$metadata#Collection(Edm.Int64)", s.base.trim_end_matches('/')),
            "value": [],
        }),
    ))
}

async fn fire_schedule_id(
    s: &Services,
    tenant_id: i32,
    folder_id: i64,
    schedule_id: i64,
    tick: Option<DateTime<Utc>>,
) -> Result<(), ApiError> {
    let mut db = s.db.connect().await?;
    db.simple_query("BEGIN TRANSACTION")
        .await?
        .into_results()
        .await?;
    let admitted = admit_schedule(&mut db, tenant_id, folder_id, schedule_id, tick).await;
    match admitted {
        Ok(created) => {
            db.simple_query("COMMIT TRANSACTION")
                .await?
                .into_results()
                .await?;
            if created {
                notify_folder_machines(s, tenant_id, folder_id).await;
            }
            Ok(())
        }
        Err(err) => {
            db.simple_query("IF XACT_STATE() <> 0 ROLLBACK TRANSACTION")
                .await?
                .into_results()
                .await?;
            Err(err)
        }
    }
}

async fn admit_schedule(
    db: &mut Connection,
    tenant_id: i32,
    folder_id: i64,
    schedule_id: i64,
    tick: Option<DateTime<Utc>>,
) -> Result<bool, ApiError> {
    let row = db.query(
        "SELECT ps.[Key] AS ScheduleKey, t.[Key] AS TenantKey, r.[Key] AS ReleaseKey,
                ps.ReleaseId, ps.InputArguments, ps.JobPriority, ps.SpecificPriorityValue,
                ps.ResumeOnSameContext, ps.Enabled, ps.StartProcessCron, ps.TimeZoneId,
                ps.UseCalendar, c.Dates AS CalendarDates, ps.QueueDefinitionId,
                ps.ItemsActivationThreshold, ps.ItemsPerJobActivationTarget, ps.MaxJobsForActivation
         FROM dbo.ProcessSchedules ps WITH (UPDLOCK, HOLDLOCK)
         JOIN dbo.Tenants t ON t.Id = ps.TenantId AND t.IsActive = 1 AND t.IsDeleted = 0
         JOIN dbo.Releases r ON r.Id = ps.ReleaseId AND r.TenantId = ps.TenantId AND r.IsDeleted = 0
         LEFT JOIN dbo.Calendars c ON c.Id=ps.CalendarId AND c.TenantId=ps.TenantId AND c.IsDeleted=0
         WHERE ps.Id=@P1 AND ps.TenantId=@P2 AND ps.OrganizationUnitId=@P3 AND ps.IsDeleted=0",
        &[&schedule_id, &tenant_id, &folder_id],
    ).await?.into_row().await?;
    let Some(row) = row else {
        if tick.is_some() {
            return Ok(false);
        }
        return Err(ApiError::missing());
    };
    let mut batch = None;
    let mut jobs_count = 1;
    let mut source = 1;
    if let Some(now) = tick {
        if row.get::<bool, _>("Enabled") != Some(true) {
            return Ok(false);
        }
        if let Some(queue) = row.get::<i64, _>("QueueDefinitionId") {
            let release = row
                .get::<i64, _>("ReleaseId")
                .ok_or_else(ApiError::internal)?;
            let counts = db
                .query(
                    "DECLARE @locked bigint;
                 SELECT @locked=Id FROM dbo.Releases WITH (UPDLOCK, HOLDLOCK) WHERE Id=@P3;
                 SELECT (SELECT COUNT_BIG(*) FROM dbo.QueueItems
                         WHERE TenantId=@P1 AND QueueDefinitionId=@P2 AND Status=0 AND IsDeleted=0
                           AND (DeferDate IS NULL OR DeferDate<=GETUTCDATE())) AS Pending,
                        (SELECT COUNT_BIG(*) FROM dbo.Jobs
                         WHERE TenantId=@P1 AND OrganizationUnitId=@P4 AND ReleaseId=@P3
                           AND State IN (0,1) AND IsDeleted=0) AS Active",
                    &[&tenant_id, &queue, &release, &folder_id],
                )
                .await?
                .into_row()
                .await?
                .ok_or_else(ApiError::internal)?;
            let pending = counts.get::<i64, _>("Pending").unwrap_or(0);
            let active = counts.get::<i64, _>("Active").unwrap_or(0);
            let threshold = row
                .get::<i64, _>("ItemsActivationThreshold")
                .unwrap_or(1)
                .max(1);
            let per_job = row
                .get::<i64, _>("ItemsPerJobActivationTarget")
                .unwrap_or(1)
                .max(1);
            let capacity = i64::from(
                row.get::<i32, _>("MaxJobsForActivation")
                    .unwrap_or(1)
                    .max(1),
            );
            if pending < threshold {
                return Ok(false);
            }
            jobs_count = (1 + (pending - 1) / per_job).min(capacity) - active;
            if jobs_count <= 0 {
                return Ok(false);
            }
            jobs_count = jobs_count.min(10_000);
            source = 2;
        } else {
            let cron = QuartzCron::parse(row.get::<&str, _>("StartProcessCron").unwrap_or(""))?;
            let zone = schedule_timezone(row.get::<&str, _>("TimeZoneId").unwrap_or("UTC"))?;
            let excluded = if row.get::<bool, _>("UseCalendar") == Some(true) {
                parse_excluded_dates(row.get::<&str, _>("CalendarDates"))
            } else {
                Vec::new()
            };
            if !cron.due_at(now, zone, &excluded) {
                return Ok(false);
            }
            let key = row
                .get::<Uuid, _>("ScheduleKey")
                .ok_or_else(ApiError::internal)?;
            let occurrence = Uuid::new_v5(&key, &now.timestamp().to_be_bytes());
            if db
                .query(
                    "SELECT TOP (1) Id FROM dbo.Jobs
                         WHERE StartingScheduleId=@P1 AND BatchExecutionKey=@P2",
                    &[&schedule_id, &occurrence],
                )
                .await?
                .into_row()
                .await?
                .is_some()
            {
                return Ok(false);
            }
            batch = Some(occurrence);
        }
    }
    let tenant_key = row
        .get::<&str, _>("TenantKey")
        .ok_or_else(ApiError::internal)?
        .to_owned();
    let release_key = row
        .get::<Uuid, _>("ReleaseKey")
        .ok_or_else(ApiError::internal)?;
    let mut start_info = json!({
        "ReleaseKey": release_key,
        "Strategy": "ModernJobsCount",
        "JobsCount": jobs_count,
        "ResumeOnSameContext": row.get::<bool, _>("ResumeOnSameContext").unwrap_or(false),
    });
    if let Some(args) = row
        .get::<&str, _>("InputArguments")
        .filter(|s| !s.trim().is_empty())
    {
        start_info["InputArguments"] = json!(args);
    }
    if let Some(p) = job_priority_name(row.get::<i32, _>("JobPriority")) {
        start_info["JobPriority"] = json!(p);
    }
    if let Some(sp) = row.get::<i32, _>("SpecificPriorityValue") {
        start_info["SpecificPriorityValue"] = json!(sp);
    }
    if let Some(key) = batch {
        start_info["BatchExecutionKey"] = json!(key);
    }
    SqlJobStore::start_jobs_on(
        db,
        &tenant_key,
        folder_id,
        &start_info,
        Some((schedule_id, source)),
    )
    .await?;
    Ok(true)
}

async fn tick_schedules(s: &Services) -> Result<(), ApiError> {
    let mut db = s.db.connect().await?;
    let rows = db
        .query(
            "SELECT ps.Id, ps.TenantId, ps.OrganizationUnitId FROM dbo.ProcessSchedules ps
         JOIN dbo.OrganizationUnits f ON f.Id=ps.OrganizationUnitId AND f.TenantId=ps.TenantId
         WHERE ps.Enabled=1 AND ps.IsDeleted=0 AND f.IsActive=1 AND f.IsDeleted=0",
            &[],
        )
        .await?
        .into_first_result()
        .await?;
    let now = Utc::now();
    for row in rows {
        let id = row.get::<i64, _>("Id").ok_or_else(ApiError::internal)?;
        let tenant = row
            .get::<i32, _>("TenantId")
            .ok_or_else(ApiError::internal)?;
        let folder = row
            .get::<i64, _>("OrganizationUnitId")
            .ok_or_else(ApiError::internal)?;
        if let Err(err) = fire_schedule_id(s, tenant, folder, id, Some(now)).await {
            eprintln!("Schedule {id} failed: {}", err.message());
        }
    }
    Ok(())
}

pub fn start_worker(s: Arc<Services>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = interval.tick() => {}
                _ = s.schedule_wakeup.notified() => {}
            }
            if let Err(err) = tick_schedules(&s).await {
                eprintln!("Scheduler tick failed: {}", err.message());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(input: &str) -> DateTime<Utc> {
        input.parse().unwrap()
    }

    #[test]
    fn scheduled_hour_tracks_season_in_iana_and_windows_zones() {
        let cron = QuartzCron::parse("0 0 9 * * ?").unwrap();
        for name in ["Eastern Standard Time", "America/New_York"] {
            let zone = schedule_timezone(name).unwrap();
            for (start, expected) in [
                ("2026-03-07T00:00:00Z", "2026-03-07T14:00:00Z"),
                ("2026-03-08T00:00:00Z", "2026-03-08T13:00:00Z"),
                ("2026-11-01T00:00:00Z", "2026-11-01T14:00:00Z"),
            ] {
                assert_eq!(cron.next_after(utc(start), zone, &[]), Some(utc(expected)));
                assert!(cron.due_at(utc(expected), zone, &[]));
            }
        }
        let zone = schedule_timezone("SE Asia Standard Time").unwrap();
        assert!(cron.due_at(utc("2026-03-08T02:00:00Z"), zone, &[]));
        assert!(schedule_timezone("Invalid/Zone").is_err());
    }

    #[test]
    fn spring_gap_skips_to_next_valid_local_day() {
        let zone = schedule_timezone("America/New_York").unwrap();
        let cron = QuartzCron::parse("0 30 2 * * ?").unwrap();
        let expected = utc("2026-03-09T06:30:00Z");
        assert_eq!(
            cron.next_after(utc("2026-03-07T07:30:00Z"), zone, &[]),
            Some(expected)
        );
        assert!(!cron.due_at(utc("2026-03-08T07:30:00Z"), zone, &[]));
        assert!(cron.due_at(expected, zone, &[]));
    }

    #[test]
    fn autumn_overlap_fires_once_on_first_pass() {
        let zone = schedule_timezone("Eastern Standard Time").unwrap();
        let cron = QuartzCron::parse("0 30 1 * * ?").unwrap();
        let first = utc("2026-11-01T05:30:00Z");
        let second = utc("2026-11-01T06:30:00Z");
        let next_day = utc("2026-11-02T06:30:00Z");
        assert_eq!(
            cron.next_after(utc("2026-11-01T00:00:00Z"), zone, &[]),
            Some(first)
        );
        assert!(cron.due_at(first, zone, &[]));
        assert!(!cron.due_at(second, zone, &[]));
        for start in [first, utc("2026-11-01T06:00:00Z"), second] {
            assert_eq!(cron.next_after(start, zone, &[]), Some(next_day));
        }
        let holidays = [first.with_timezone(&zone).date_naive()];
        assert!(!cron.due_at(first, zone, &holidays));
        assert_eq!(
            cron.next_after(utc("2026-11-01T04:00:00Z"), zone, &holidays),
            Some(next_day)
        );
    }
}
