//! The 23.4 release ID addresses the OData entity. StartJobs takes its release GUID.
use axum::{
    Router,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get as get_route,
};
use serde_json::Value;
use url::form_urlencoded;
use uuid::Uuid;

use crate::{
    access::{Access, ApiError},
    odata::{Options, string_literal},
    service::{App, Services},
};

const PROPERTIES: &[&str] = &[
    "Id",
    "Key",
    "Name",
    "Description",
    "ProcessKey",
    "ProcessVersion",
    "EnvironmentId",
    "EnvironmentName",
    "EntryPointId",
    "ProcessType",
    "SupportsMultipleEntryPoints",
    "RequiresUserInteraction",
    "IsAttended",
    "AutomationHubIdeaUrl",
    "AutoUpdate",
    "JobPriority",
    "SpecificPriorityValue",
    "OrganizationUnitId",
    "OrganizationUnitFullyQualifiedName",
    "TargetFramework",
    "RobotSize",
    "RemoteControlAccess",
    "LastModificationTime",
    "LastModifierUserId",
    "CreationTime",
    "CreatorUserId",
];

pub fn routes() -> Router<App> {
    Router::new().route("/odata/Releases", get_route(list))
}

#[derive(Default)]
struct Filter {
    id: Option<i64>,
    key: Option<Uuid>,
    name: Option<String>,
    process: Option<String>,
}

fn filter(input: &str) -> Result<Filter, ApiError> {
    let (property, rest) = input
        .trim()
        .split_once(char::is_whitespace)
        .ok_or_else(ApiError::unsupported)?;
    let (op, raw) = rest
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or_else(ApiError::unsupported)?;
    if op != "eq" {
        return Err(ApiError::unsupported());
    }
    let raw = raw.trim();
    let mut out = Filter::default();
    match property {
        "Name" => out.name = Some(string_literal(raw)?),
        "ProcessKey" => out.process = Some(string_literal(raw)?),
        "Key" => {
            out.key = Some(
                Uuid::parse_str(&string_literal(raw)?)
                    .map_err(|_| ApiError::bad("Invalid release key."))?,
            )
        }
        "Id" => {
            out.id = Some(
                raw.parse()
                    .map_err(|_| ApiError::bad("Invalid release ID."))?,
            )
        }
        _ => return Err(ApiError::unsupported()),
    }
    Ok(out)
}

fn options(raw: Option<&str>, single: bool) -> Result<(Options, Filter), ApiError> {
    let mut query = form_urlencoded::Serializer::new(String::new());
    let mut selection = None;
    for (key, value) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        if key == "$filter" {
            if single || selection.is_some() {
                return Err(ApiError::bad("Unexpected $filter."));
            }
            selection = Some(filter(&value)?);
        } else {
            query.append_pair(&key, &value);
        }
    }
    let parsed = Options::parse(Some(&query.finish()), single)?;
    if parsed
        .select
        .iter()
        .any(|f| !PROPERTIES.contains(&f.as_str()))
    {
        return Err(ApiError::bad("Unknown or unavailable release property."));
    }
    Ok((parsed, selection.unwrap_or_default()))
}

async fn read(
    s: &Services,
    access: &Access,
    id: Option<i64>,
    filter: Filter,
    query: &Options,
) -> Result<(Vec<Value>, Option<i64>), ApiError> {
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("releases/read.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &id,
                &filter.id,
                &filter.key,
                &filter.name,
                &filter.process,
                &i64::from(query.skip),
                &i64::from(query.top),
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let items = serde_json::from_str(row.get::<&str, _>("items").ok_or_else(ApiError::internal)?)
        .map_err(|_| ApiError::internal())?;
    let count = if query.count {
        row.get::<i64, _>("total")
    } else {
        None
    };
    Ok((items, count))
}

async fn list(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let access = s
        .access(&headers, "OR.Execution.Read", "Processes.View")
        .await?;
    let (query, filter) = options(raw.as_deref(), false)?;
    let (items, count) = read(&s, &access, None, filter, &query).await?;
    query.page(&s.base, "Releases", items, count, StatusCode::OK)
}

pub async fn get(
    s: &Services,
    headers: &HeaderMap,
    id: i64,
    raw: Option<&str>,
) -> Result<Response, ApiError> {
    let access = s
        .access(headers, "OR.Execution.Read", "Processes.View")
        .await?;
    let (query, filter) = options(raw, true)?;
    let (mut rows, _) = read(s, &access, Some(id), filter, &query).await?;
    query.item(
        &s.base,
        "Releases",
        rows.pop().ok_or_else(ApiError::missing)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn documented_lookup_decodes_name_and_validates_requested_properties() {
        let (query,filter)=options(Some("$filter=Name%20eq%20%27R%26D%20O%27%27Brien%27&%24select=Key%2CProcessVersion&%24count=true"),false).ok().unwrap();
        assert_eq!(filter.name.as_deref(), Some("R&D O'Brien"));
        assert!(query.count);
        assert_eq!(query.select, ["Key", "ProcessVersion"]);
        for unsupported in [
            "$select=InputArguments",
            "$select=ProcessSettings",
            "$expand=ReleaseVersions",
            "$filter=Name+eq+'open",
            "$filter=Name+eq+'x'+or+Name+eq+'y'",
            "$filter=Name+eq+'x'&$filter=Name+eq+'y'",
        ] {
            assert!(options(Some(unsupported), false).is_err());
        }
    }
}
