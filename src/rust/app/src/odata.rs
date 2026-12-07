use crate::access::ApiError;
use axum::{
    Json,
    extract::State,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::collections::HashSet;

pub async fn document(State(state): State<crate::service::App>) -> Response {
    let entities = [
        "Releases",
        "QueueDefinitions",
        "Sessions",
        "Machines",
        "Assets",
        "Libraries",
        "Processes",
        "RobotLogs",
        "QueueItems",
        "Queues",
        "Jobs",
        "Folders",
        "Users",
        "Roles",
        "Permissions",
        "Tenants",
        "Settings",
        "CredentialStores",
        "Calendars",
        "ProcessSchedules",
    ]
    .map(|name| json!({"name": name, "kind": "EntitySet", "url": name}));
    response(
        StatusCode::OK,
        json!({"@odata.context": format!("{}/odata/$metadata", state.base), "value": entities}),
    )
}

pub async fn metadata() -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; odata.metadata=minimal"),
            ),
            (
                header::HeaderName::from_static("odata-version"),
                HeaderValue::from_static("4.0"),
            ),
        ],
        include_str!("odata-23.4.json"),
    )
        .into_response()
}

pub fn string_literal(raw: &str) -> Result<String, ApiError> {
    let inner = raw
        .strip_prefix('\'')
        .and_then(|v| v.strip_suffix('\''))
        .ok_or_else(|| ApiError::bad("Expected an OData string literal."))?;
    let mut chars = inner.chars();
    let mut result = String::new();
    while let Some(c) = chars.next() {
        if c == '\'' && chars.next() != Some('\'') {
            return Err(ApiError::bad(
                "An apostrophe in an OData string must be doubled.",
            ));
        }
        result.push(c);
    }
    Ok(result)
}
pub struct Options {
    pub top: u32,
    pub skip: u32,
    pub count: bool,
    pub select: Vec<String>,
}

impl Options {
    pub fn parse(raw: Option<&str>, single: bool) -> Result<Self, ApiError> {
        let mut options = Self {
            top: 1000,
            skip: 0,
            count: false,
            select: vec![],
        };
        let mut seen = HashSet::new();
        for (key, value) in url::form_urlencoded::parse(raw.unwrap_or("").as_bytes()) {
            if !seen.insert(key.clone()) {
                return Err(ApiError::bad("Duplicate OData option."));
            }
            match key.as_ref() {
                "$select" => {
                    options.select = value.split(',').map(str::trim).map(str::to_owned).collect();
                    if options.select.iter().any(|f| {
                        f.is_empty() || !f.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    }) {
                        return Err(ApiError::bad("Invalid property in $select."));
                    }
                }
                "$top" if !single => {
                    options.top = value.parse().map_err(|_| ApiError::bad("Invalid $top."))?;
                    if options.top > 1000 {
                        return Err(ApiError::bad("$top exceeds 1000."));
                    }
                }
                "$skip" if !single => {
                    options.skip = value.parse().map_err(|_| ApiError::bad("Invalid $skip."))?
                }
                "$count" if !single => {
                    options.count = value
                        .parse()
                        .map_err(|_| ApiError::bad("Invalid $count."))?
                }
                "$orderby" if !single && matches!(value.as_ref(), "Id" | "Id asc") => (),
                _ => return Err(ApiError::unsupported()),
            }
        }
        Ok(options)
    }

    fn project(&self, item: &mut Value) -> Result<(), ApiError> {
        if self.select.is_empty() {
            return Ok(());
        }
        let fields = item.as_object_mut().ok_or_else(ApiError::internal)?;
        if self.select.iter().any(|f| !fields.contains_key(f)) {
            return Err(ApiError::bad("Unknown or unavailable property."));
        }
        fields.retain(|name, _| self.select.contains(name));
        Ok(())
    }

    fn context(&self, base: &str, entity: &str, single: bool) -> String {
        let properties = if self.select.is_empty() {
            String::new()
        } else {
            format!("({})", self.select.join(","))
        };
        format!(
            "{}/odata/$metadata#{}{}{}",
            base.trim_end_matches('/'),
            entity,
            properties,
            if single { "/$entity" } else { "" }
        )
    }

    pub fn item(&self, base: &str, entity: &str, mut item: Value) -> Result<Response, ApiError> {
        self.project(&mut item)?;
        item["@odata.context"] = self.context(base, entity, true).into();
        Ok(response(StatusCode::OK, item))
    }

    pub fn page(
        &self,
        base: &str,
        entity: &str,
        mut rows: Vec<Value>,
        count: Option<i64>,
        status: StatusCode,
    ) -> Result<Response, ApiError> {
        for row in &mut rows {
            self.project(row)?;
        }
        let mut body = json!({"@odata.context":self.context(base,entity,false),"value":rows});
        if let Some(count) = count {
            body["@odata.count"] = count.into();
        }
        Ok(response(status, body))
    }
}

pub fn response(code: StatusCode, data: Value) -> Response {
    let mut reply = (code, Json(data)).into_response();
    reply.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; odata.metadata=minimal; odata.streaming=true"),
    );
    reply
        .headers_mut()
        .insert("odata-version", HeaderValue::from_static("4.0"));
    reply
}
