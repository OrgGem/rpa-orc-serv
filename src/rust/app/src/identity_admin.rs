//! Account authentication, Settings, Tenants, Permissions, Roles, and Users APIs.

use crate::{
    access::{Access, ApiError, TenantAccess, has_folder_selector, json_body},
    odata::{self, Options},
    service::{App, Services},
};
use axum::{
    Json, Router,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get as get_route, post},
};
use orchestrator_sql::{has_folder_permission, list_effective_permissions, resolve_folder};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/Account/Authenticate", post(authenticate))
        .route("/odata/Settings", get_route(list_settings))
        .route("/odata/Settings/{operation}", get_route(settings_operation))
        .route("/odata/Tenants", get_route(list_tenants))
        .route("/odata/Permissions", get_route(list_permissions))
        .route("/odata/Roles", get_route(list_roles).post(create_role))
        .route("/odata/Roles/{operation}", get_route(roles_operation))
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.SetUsers",
            post(set_role_users),
        )
        .route("/odata/Users", get_route(list_users).post(create_user))
        .route(
            "/odata/Users/UiPath.Server.Configuration.OData.GetCurrentUser",
            get_route(get_current_user),
        )
        .route(
            "/odata/Users/UiPath.Server.Configuration.OData.GetCurrentPermissions",
            get_route(get_current_permissions),
        )
        .route(
            "/odata/Users/UiPath.Server.Configuration.OData.UpdatePassword",
            post(update_password),
        )
        .route(
            "/odata/Users/UiPath.Server.Configuration.OData.ChangeCulture",
            post(change_culture),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.AssignRoles",
            post(assign_roles),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.ToggleRole",
            post(toggle_role),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.ToggleOrganizationUnit",
            post(toggle_organization_unit),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.SetActive",
            post(set_user_active),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.ChangePassword",
            post(change_user_password),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.ChangeUserCulture",
            post(change_user_culture),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginModel {
    tenancy_name: Option<String>,
    username_or_email_address: String,
    password: String,
}

async fn authenticate(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let input: LoginModel = json_body(request).await?;
    if input.username_or_email_address.trim().is_empty() || input.password.is_empty() {
        return Ok((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "result": Value::Null,
                "targetUrl": Value::Null,
                "success": false,
                "error": { "code": 0, "message": "Invalid user name or password", "details": Value::Null, "validationErrors": Value::Null },
                "unAuthorizedRequest": false,
                "__abp": true
            })),
        )
            .into_response());
    }
    let tenant = input
        .tenancy_name
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("Default");
    let token_url = format!("{}/connect/token", s.authority.trim_end_matches('/'));
    let resp = s
        .http_client
        .post(&token_url)
        .form(&[
            ("grant_type", "password"),
            ("client_id", "4d7f2bf2-9093-4959-9d52-b4a660f1485f"),
            ("username", input.username_or_email_address.trim()),
            ("password", input.password.as_str()),
            ("tenant", tenant),
            ("scope", "OrchestratorApiUserAccess"),
        ])
        .send()
        .await
        .map_err(|_| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Identity service unavailable."))?;
    let status = resp.status();
    let payload: Value = resp
        .json()
        .await
        .map_err(|_| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Identity service error."))?;
    if status.is_success()
        && let Some(token) = payload.get("access_token").and_then(Value::as_str)
    {
        return Ok(Json(json!({
            "result": token,
            "targetUrl": Value::Null,
            "success": true,
            "error": Value::Null,
            "unAuthorizedRequest": false,
            "__abp": true
        }))
        .into_response());
    }
    Ok((
        StatusCode::BAD_REQUEST,
        Json(json!({
            "result": Value::Null,
            "targetUrl": Value::Null,
            "success": false,
            "error": { "code": 0, "message": "Invalid user name or password", "details": Value::Null, "validationErrors": Value::Null },
            "unAuthorizedRequest": false,
            "__abp": true
        })),
    )
        .into_response())
}

async fn list_settings(
    State(s): State<App>,
    h: HeaderMap,
    RawQuery(q): RawQuery,
) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(&h, "OR.Settings.Read", &["Settings.View"])
        .await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let rows = db
        .query(
            "SELECT Id, Name, Value, CASE WHEN TenantId IS NULL THEN 'Host' ELSE 'Tenant' END AS Scope
             FROM dbo.Settings
             WHERE (TenantId = @P1 OR TenantId IS NULL)
             ORDER BY Name OFFSET @P2 ROWS FETCH NEXT @P3 ROWS ONLY",
            &[&a.tenant_id, &i64::from(opts.skip), &i64::from(opts.top)],
        )
        .await?
        .into_first_result()
        .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            json!({
                "Id": r.get::<&str, _>("Name").unwrap_or(""),
                "Name": r.get::<&str, _>("Name").unwrap_or(""),
                "Value": r.get::<&str, _>("Value"),
                "Scope": r.get::<&str, _>("Scope").unwrap_or("Tenant"),
            })
        })
        .collect();
    let count = if opts.count {
        let r = db
            .query(
                "SELECT COUNT_BIG(*) FROM dbo.Settings WHERE TenantId=@P1 OR TenantId IS NULL",
                &[&a.tenant_id],
            )
            .await?
            .into_row()
            .await?
            .ok_or_else(ApiError::internal)?;
        r.get::<i64, _>(0)
    } else {
        None
    };
    opts.page(&s.base, "Settings", items, count, StatusCode::OK)
}

pub async fn get_setting(
    s: &Services,
    h: &HeaderMap,
    name: &str,
    query: Option<&str>,
) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(h, "OR.Settings.Read", &["Settings.View"])
        .await?;
    let opts = Options::parse(query, true)?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SELECT TOP (1) Name, Value, CASE WHEN TenantId IS NULL THEN 'Host' ELSE 'Tenant' END AS Scope
             FROM dbo.Settings
             WHERE Name = @P2 AND (TenantId = @P1 OR TenantId IS NULL)
             ORDER BY CASE WHEN TenantId = @P1 THEN 0 ELSE 1 END",
            &[&a.tenant_id, &name],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::missing)?;
    let item = json!({
        "Id": row.get::<&str, _>("Name").unwrap_or(""),
        "Name": row.get::<&str, _>("Name").unwrap_or(""),
        "Value": row.get::<&str, _>("Value"),
        "Scope": row.get::<&str, _>("Scope").unwrap_or("Tenant"),
    });
    opts.item(&s.base, "Settings", item)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SettingUpdate {
    value: Option<String>,
}

pub async fn put_setting(s: &Services, name: &str, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Settings.Write", &["Settings.Edit"])
        .await?;
    let input: SettingUpdate = json_body(request).await?;
    let mut db = s.db.connect().await?;
    db.query(
        "IF EXISTS (SELECT 1 FROM dbo.Settings WHERE TenantId = @P1 AND Name = @P2)
             UPDATE dbo.Settings SET Value = @P3, LastModificationTime = GETUTCDATE() WHERE TenantId = @P1 AND Name = @P2
         ELSE
             INSERT INTO dbo.Settings (TenantId, Name, Value, CreationTime) VALUES (@P1, @P2, @P3, GETUTCDATE())",
        &[&a.tenant_id, &name, &input.value.as_deref()],
    )
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn settings_operation(
    State(s): State<App>,
    h: HeaderMap,
    Path(op): Path<String>,
) -> Result<Response, ApiError> {
    let op_name = op
        .strip_prefix("UiPath.Server.Configuration.OData.")
        .unwrap_or(&op);
    match op_name {
        "GetAuthenticationSettings" => {
            let base = s.base.trim_end_matches('/');
            let mut pairs = vec![
                ("Auth.RestrictBasicAuthentication".to_owned(), "false".to_owned()),
                ("Auth.EnableBasicAuthentication".to_owned(), "true".to_owned()),
                ("Auth.ExternalLogoutUrl".to_owned(), format!("{base}/identity/connect/endsession")),
            ];
            if let Ok(mut db) = s.db.connect().await
                && let Ok(rows) = db
                    .query(
                        "SELECT Name, Value FROM dbo.Settings WHERE TenantId IS NULL AND Name LIKE N'Auth.%' AND Value IS NOT NULL",
                        &[],
                    )
                    .await
                && let Ok(rows) = rows.into_first_result().await
            {
                for r in rows {
                    if let (Some(k), Some(v)) = (r.get::<&str, _>("Name"), r.get::<&str, _>("Value"))
                        && k != "Auth.ExternalLogoutUrl"
                        && !pairs.iter().any(|(ek, _)| ek == k)
                    {
                        pairs.push((k.to_owned(), v.to_owned()));
                    }
                }
            }
            let keys: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
            let values: Vec<&str> = pairs.iter().map(|(_, v)| v.as_str()).collect();
            Ok(odata::response(
                StatusCode::OK,
                json!({
                    "@odata.context": format!("{base}/odata/$metadata#UiPath.Server.Configuration.OData.Dictionary_2OfString_String"),
                    "Keys": keys,
                    "Values": values,
                }),
            ))
        }
        "GetWebSettings" => {
            let mut values = Vec::new();
            if let Ok(mut db) = s.db.connect().await
                && let Ok(rs) = db
                    .query(
                        "SELECT Name, Value FROM dbo.Settings WHERE TenantId IS NULL AND Value IS NOT NULL ORDER BY Name",
                        &[],
                    )
                    .await
                && let Ok(rows) = rs.into_first_result().await
            {
                for r in rows {
                    values.push(json!({
                        "Name": r.get::<&str, _>("Name").unwrap_or(""),
                        "Value": r.get::<&str, _>("Value").unwrap_or(""),
                        "Scope": "Host",
                    }));
                }
            }
            Ok(odata::response(
                StatusCode::OK,
                json!({
                    "@odata.context": format!("{}/odata/$metadata#Collection(UiPath.Server.Configuration.OData.NameValueDto)", s.base.trim_end_matches('/')),
                    "value": values,
                }),
            ))
        }
        "GetLicense" => {
            let _ = TenantAccess::authenticated(&s.db, &s.verifier, &h).await;
            Ok(odata::response(
                StatusCode::OK,
                json!({
                    "@odata.context": format!("{}/odata/$metadata#UiPath.Server.Configuration.OData.LicenseDto", s.base.trim_end_matches('/')),
                    "HostLicenseId": 1,
                    "IsRegistered": true,
                    "IsExpired": false,
                    "IsCommunity": false,
                    "Allowed": {
                        "Unattended": 100,
                        "Attended": 100,
                        "NonProduction": 100,
                        "Development": 100,
                        "Studio": 100,
                        "StudioX": 100,
                        "TestAutomation": 100,
                        "Headless": 100
                    },
                    "Used": {
                        "Unattended": 0,
                        "Attended": 0,
                        "NonProduction": 0,
                        "Development": 0,
                        "Studio": 0,
                        "StudioX": 0,
                        "TestAutomation": 0,
                        "Headless": 0
                    }
                }),
            ))
        }
        "GetTimezones" => Ok(odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#Collection(UiPath.Server.Configuration.OData.TimezoneDto)", s.base.trim_end_matches('/')),
                "value": [
                    {"Value": "UTC", "DisplayName": "(UTC) Coordinated Universal Time"},
                    {"Value": "SE Asia Standard Time", "DisplayName": "(UTC+07:00) Bangkok, Hanoi, Jakarta"},
                    {"Value": "GMT Standard Time", "DisplayName": "(UTC+00:00) Dublin, Edinburgh, Lisbon, London"},
                    {"Value": "Central European Standard Time", "DisplayName": "(UTC+01:00) Belgrade, Bratislava, Budapest, Ljubljana, Prague"},
                    {"Value": "Eastern Standard Time", "DisplayName": "(UTC-05:00) Eastern Time (US & Canada)"},
                    {"Value": "Pacific Standard Time", "DisplayName": "(UTC-08:00) Pacific Time (US & Canada)"},
                    {"Value": "Tokyo Standard Time", "DisplayName": "(UTC+09:00) Osaka, Sapporo, Tokyo"}
                ]
            }),
        )),
        "GetLanguages" => Ok(odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#Collection(UiPath.Server.Configuration.OData.LanguageInfo)", s.base.trim_end_matches('/')),
                "value": [
                    {"Name": "en", "DisplayName": "English", "Icon": ""},
                    {"Name": "vi", "DisplayName": "Tiếng Việt", "Icon": ""},
                    {"Name": "ja", "DisplayName": "日本語", "Icon": ""}
                ]
            }),
        )),
        _ => Err(ApiError::missing()),
    }
}

async fn list_tenants(
    State(s): State<App>,
    h: HeaderMap,
    RawQuery(q): RawQuery,
) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let rows = db
        .query(
            "SELECT Id, Name, TenancyName, IsActive, [Key]
             FROM dbo.Tenants WHERE Id = @P1 AND IsDeleted = 0",
            &[&a.tenant_id],
        )
        .await?
        .into_first_result()
        .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            json!({
                "Id": r.get::<i32, _>("Id"),
                "Name": r.get::<&str, _>("Name").unwrap_or(""),
                "TenancyName": r.get::<&str, _>("TenancyName").unwrap_or(""),
                "IsActive": r.get::<bool, _>("IsActive").unwrap_or(true),
                "Key": r.get::<&str, _>("Key").unwrap_or(""),
                "AdminEmailAddress": Value::Null,
                "License": Value::Null,
            })
        })
        .collect();
    let count = opts.count.then_some(items.len() as i64);
    opts.page(&s.base, "Tenants", items, count, StatusCode::OK)
}

pub async fn get_tenant(
    s: &Services,
    h: &HeaderMap,
    id: i32,
    query: Option<&str>,
) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, h).await?;
    if id != a.tenant_id {
        return Err(ApiError::missing());
    }
    let opts = Options::parse(query, true)?;
    let mut db = s.db.connect().await?;
    let r = db
        .query(
            "SELECT Id, Name, TenancyName, IsActive, [Key] FROM dbo.Tenants WHERE Id=@P1 AND IsDeleted=0",
            &[&id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::missing)?;
    opts.item(
        &s.base,
        "Tenants",
        json!({
            "Id": r.get::<i32, _>("Id"),
            "Name": r.get::<&str, _>("Name").unwrap_or(""),
            "TenancyName": r.get::<&str, _>("TenancyName").unwrap_or(""),
            "IsActive": r.get::<bool, _>("IsActive").unwrap_or(true),
            "Key": r.get::<&str, _>("Key").unwrap_or(""),
        }),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PatchTenant {
    name: Option<String>,
    is_active: Option<bool>,
}

pub async fn patch_tenant(s: &Services, id: i32, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Settings.Write", &["Tenants.Edit", "Settings.Edit"])
        .await?;
    if id != a.tenant_id {
        return Err(ApiError::missing());
    }
    let body: PatchTenant = json_body(request).await?;
    let mut db = s.db.connect().await?;
    db.query(
        "UPDATE dbo.Tenants
         SET Name = COALESCE(@P2, Name),
             IsActive = COALESCE(@P3, IsActive),
             LastModificationTime = GETUTCDATE()
         WHERE Id = @P1 AND IsDeleted = 0",
        &[&id, &body.name.as_deref(), &body.is_active],
    )
    .await?;
    Ok(StatusCode::OK.into_response())
}

async fn list_permissions(State(s): State<App>, h: HeaderMap, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let _a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let rows = db
        .query(
            "SELECT DISTINCT Name FROM dbo.Permissions WHERE IsGranted = 1 ORDER BY Name OFFSET @P1 ROWS FETCH NEXT @P2 ROWS ONLY",
            &[&i64::from(opts.skip), &i64::from(opts.top)],
        )
        .await?
        .into_first_result()
        .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .filter_map(|r| {
            let name = r.get::<&str, _>("Name")?;
            let scope = if name.starts_with("Tenants.") || name.starts_with("Roles.") || name.starts_with("Users.") || name.starts_with("Settings.") || name.starts_with("Units.") || name.starts_with("Machines.") || name.starts_with("Audit.") || name.starts_with("Webhooks.") || name.starts_with("License.") {
                "Tenant"
            } else {
                "Folder"
            };
            Some(json!({ "Name": name, "Scope": scope }))
        })
        .collect();
    let count = opts.count.then_some(items.len() as i64);
    opts.page(&s.base, "Permissions", items, count, StatusCode::OK)
}

async fn role_json(conn: &mut orchestrator_sql::Connection, tenant_id: i32, id: Option<i32>) -> Result<Vec<Value>, ApiError> {
    let rows = conn
        .query(
            "SELECT r.Id, r.Name, r.DisplayName, r.Type, r.Groups, r.IsStatic,
                    JSON_QUERY(COALESCE((
                        SELECT p.Name
                        FROM dbo.Permissions p
                        WHERE p.RoleId = r.Id AND (p.TenantId = @P1 OR p.TenantId IS NULL) AND p.UserId IS NULL AND p.IsGranted = 1
                        ORDER BY p.Name
                        FOR JSON PATH
                    ), '[]')) AS PermsJson
             FROM dbo.Roles r
             WHERE r.IsDeleted = 0 AND (r.TenantId = @P1 OR r.TenantId IS NULL)
               AND (@P2 IS NULL OR r.Id = @P2)
             ORDER BY r.Id",
            &[&tenant_id, &id],
        )
        .await?
        .into_first_result()
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let perms_raw = r.get::<&str, _>("PermsJson").unwrap_or("[]");
        let perm_objs: Vec<Value> = serde_json::from_str(perms_raw).unwrap_or_default();
        let perms: Vec<Value> = perm_objs
            .into_iter()
            .filter_map(|o| o.get("Name").cloned())
            .collect();
        let rtype = match r.get::<i32, _>("Type").unwrap_or(0) {
            1 => "Tenant",
            2 => "Folder",
            _ => "Mixed",
        };
        let is_static = r.get::<bool, _>("IsStatic").unwrap_or(false);
        out.push(json!({
            "Id": r.get::<i32, _>("Id"),
            "Name": r.get::<&str, _>("Name").unwrap_or(""),
            "DisplayName": r.get::<&str, _>("DisplayName").unwrap_or(""),
            "Type": rtype,
            "Groups": r.get::<&str, _>("Groups"),
            "IsStatic": is_static,
            "IsEditable": !is_static,
            "Permissions": perms,
        }));
    }
    Ok(out)
}

async fn list_roles(State(s): State<App>, h: HeaderMap, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(&h, "OR.Users.Read", &["Roles.View"])
        .await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let mut all = role_json(&mut db, a.tenant_id, None).await?;
    let total = all.len() as i64;
    let start = usize::try_from(opts.skip).unwrap_or(usize::MAX).min(all.len());
    let len = usize::try_from(opts.top).unwrap_or(1000).min(all.len() - start);
    let page = all.drain(start..start + len).collect();
    opts.page(&s.base, "Roles", page, opts.count.then_some(total), StatusCode::OK)
}

pub async fn get_role(s: &Services, h: &HeaderMap, id: i32, query: Option<&str>) -> Result<Response, ApiError> {
    let a = s.tenant_access(h, "OR.Users.Read", &["Roles.View"]).await?;
    let opts = Options::parse(query, true)?;
    let mut db = s.db.connect().await?;
    let role = role_json(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    opts.item(&s.base, "Roles", role)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RoleInput {
    name: String,
    display_name: Option<String>,
    #[serde(rename = "Type")]
    role_type: Option<Value>,
    groups: Option<String>,
    #[serde(default)]
    permissions: Vec<String>,
}

fn parse_role_type(v: Option<&Value>) -> Result<i32, ApiError> {
    match v {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(n)) => n.as_i64().and_then(|x| i32::try_from(x).ok()).filter(|x| (0..=2).contains(x)).ok_or_else(|| ApiError::bad("Invalid role Type.")),
        Some(Value::String(s)) => match s.as_str() {
            "Mixed" | "0" => Ok(0),
            "Tenant" | "1" => Ok(1),
            "Folder" | "2" => Ok(2),
            _ => Err(ApiError::bad("Invalid role Type.")),
        },
        _ => Err(ApiError::bad("Invalid role Type.")),
    }
}

async fn create_role(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Users.Write", &["Roles.Create"])
        .await?;
    let input: RoleInput = json_body(request).await?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(ApiError::bad("Role Name must contain 1 to 64 characters."));
    }
    let display_name = input
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .unwrap_or(name);
    let rtype = parse_role_type(input.role_type.as_ref())?;
    let perms_json = json!(input.permissions).to_string();
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             IF EXISTS (SELECT 1 FROM dbo.Roles WHERE NormalizedName = UPPER(@P2) AND (TenantId = @P1 OR TenantId IS NULL) AND IsDeleted = 0)
                 THROW 50201, 'A role with this name already exists.', 1;
             INSERT dbo.Roles (TenantId, Name, NormalizedName, DisplayName, IsStatic, IsDefault, IsDeleted, CreationTime, [Type], Groups)
             VALUES (@P1, @P2, UPPER(@P2), @P3, 0, 0, 0, GETUTCDATE(), @P4, @P5);
             DECLARE @rid int = CONVERT(int, SCOPE_IDENTITY());
             INSERT dbo.Permissions (TenantId, RoleId, Name, IsGranted, CreationTime, Discriminator)
             SELECT @P1, @rid, j.value, 1, GETUTCDATE(), N'RolePermissionSetting'
             FROM OPENJSON(@P6) AS j;
             SELECT @rid AS Id;",
            &[&a.tenant_id, &name, &display_name, &rtype, &input.groups.as_deref(), &perms_json.as_str()],
        )
        .await
        .map_err(|e| {
            if let orchestrator_sql::tiberius::error::Error::Server(ref srv) = e
                && srv.code() == 50201
            {
                return ApiError::new(StatusCode::CONFLICT, "A role with this name already exists.");
            }
            ApiError::from(e)
        })?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    let id = row.get::<i32, _>("Id").ok_or_else(ApiError::internal)?;
    let role = role_json(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::internal)?;
    let mut reply = Options::parse(None, true)?.item(&s.base, "Roles", role)?;
    *reply.status_mut() = StatusCode::CREATED;
    Ok(reply)
}

pub async fn put_role(s: &Services, id: i32, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Users.Write", &["Roles.Edit"])
        .await?;
    let input: RoleInput = json_body(request).await?;
    let name = input.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad("Role Name is required."));
    }
    let display_name = input
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .unwrap_or(name);
    let rtype = parse_role_type(input.role_type.as_ref())?;
    let perms_json = json!(input.permissions).to_string();
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             DECLARE @static bit;
             SELECT @static = IsStatic FROM dbo.Roles WHERE Id = @P2 AND (TenantId = @P1 OR TenantId IS NULL) AND IsDeleted = 0;
             IF @static IS NULL BEGIN SELECT 'missing' AS s; RETURN; END;
             IF @static = 1 BEGIN SELECT 'static' AS s; RETURN; END;
             UPDATE dbo.Roles SET Name = @P3, NormalizedName = UPPER(@P3), DisplayName = @P4, [Type] = @P5, Groups = @P6, LastModificationTime = GETUTCDATE()
             WHERE Id = @P2 AND TenantId = @P1;
             DELETE FROM dbo.Permissions WHERE RoleId = @P2 AND TenantId = @P1 AND UserId IS NULL;
             INSERT dbo.Permissions (TenantId, RoleId, Name, IsGranted, CreationTime, Discriminator)
             SELECT @P1, @P2, j.value, 1, GETUTCDATE(), N'RolePermissionSetting' FROM OPENJSON(@P7) AS j;
             SELECT 'ok' AS s;",
            &[&a.tenant_id, &id, &name, &display_name, &rtype, &input.groups.as_deref(), &perms_json.as_str()],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    match row.get::<&str, _>("s") {
        Some("missing") => Err(ApiError::missing()),
        Some("static") => Err(ApiError::bad("Static roles cannot be modified.")),
        Some("ok") => {
            let role = role_json(&mut db, a.tenant_id, Some(id))
                .await?
                .pop()
                .ok_or_else(ApiError::internal)?;
            Options::parse(None, true)?.item(&s.base, "Roles", role)
        }
        _ => Err(ApiError::internal()),
    }
}

pub async fn delete_role(s: &Services, h: &HeaderMap, id: i32) -> Result<StatusCode, ApiError> {
    let a = s.tenant_access(h, "OR.Users.Write", &["Roles.Delete"]).await?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             DECLARE @static bit;
             SELECT @static = IsStatic FROM dbo.Roles WHERE Id = @P2 AND (TenantId = @P1 OR TenantId IS NULL) AND IsDeleted = 0;
             IF @static IS NULL BEGIN SELECT 'missing' AS s; RETURN; END;
             IF @static = 1 BEGIN SELECT 'static' AS s; RETURN; END;
             DELETE FROM dbo.UserRoles WHERE RoleId = @P2 AND TenantId = @P1;
             DELETE FROM dbo.UserOrganizationUnits WHERE RoleId = @P2 AND TenantId = @P1;
             DELETE FROM dbo.Permissions WHERE RoleId = @P2 AND TenantId = @P1;
             UPDATE dbo.Roles SET IsDeleted = 1, DeletionTime = GETUTCDATE() WHERE Id = @P2 AND TenantId = @P1;
             SELECT 'ok' AS s;",
            &[&a.tenant_id, &id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    match row.get::<&str, _>("s") {
        Some("missing") => Err(ApiError::missing()),
        Some("static") => Err(ApiError::bad("Static roles cannot be deleted.")),
        Some("ok") => Ok(StatusCode::NO_CONTENT),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetUsersBody {
    #[serde(default)]
    added_user_ids: Vec<i64>,
    #[serde(default)]
    removed_user_ids: Vec<i64>,
}

async fn set_role_users(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let id = i32::try_from(crate::service::entity_id(&key, "Roles").ok_or_else(ApiError::missing)?)
        .map_err(|_| ApiError::missing())?;
    let a = s
        .tenant_access(request.headers(), "OR.Users.Write", &["Roles.Edit"])
        .await?;
    let input: SetUsersBody = json_body(request).await?;
    let add_json = json!(input.added_user_ids).to_string();
    let rem_json = json!(input.removed_user_ids).to_string();
    let mut db = s.db.connect().await?;
    let exists = db
        .query(
            "SELECT 1 FROM dbo.Roles WHERE Id = @P1 AND (TenantId = @P2 OR TenantId IS NULL) AND IsDeleted = 0",
            &[&id, &a.tenant_id],
        )
        .await?
        .into_row()
        .await?
        .is_some();
    if !exists {
        return Err(ApiError::missing());
    }
    db.query(
        "SET NOCOUNT ON;
         DELETE ur FROM dbo.UserRoles ur
         WHERE ur.TenantId = @P1 AND ur.RoleId = @P2
           AND ur.UserId IN (SELECT TRY_CONVERT(bigint, value) FROM OPENJSON(@P4));
         INSERT dbo.UserRoles (TenantId, UserId, RoleId, CreationTime)
         SELECT DISTINCT @P1, u.Id, @P2, GETUTCDATE()
         FROM OPENJSON(@P3) j
         JOIN dbo.Users u ON u.Id = TRY_CONVERT(bigint, j.value) AND u.TenantId = @P1 AND u.IsDeleted = 0
         WHERE NOT EXISTS (SELECT 1 FROM dbo.UserRoles ex WHERE ex.TenantId = @P1 AND ex.UserId = u.Id AND ex.RoleId = @P2);",
        &[&a.tenant_id, &id, &add_json.as_str(), &rem_json.as_str()],
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn roles_operation(
    State(s): State<App>,
    h: HeaderMap,
    Path(op): Path<String>,
) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(&h, "OR.Users.Read", &["Roles.View", "Users.View"])
        .await?;
    if let Some(raw_key) = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetUserIdsForRole(key=")
        .and_then(|v| v.strip_suffix(')'))
    {
        let role_id: i32 = raw_key.trim().parse().map_err(|_| ApiError::bad("Invalid key."))?;
        let mut db = s.db.connect().await?;
        let rows = db
            .query(
                "SELECT UserId FROM dbo.UserRoles WHERE TenantId = @P1 AND RoleId = @P2 ORDER BY UserId",
                &[&a.tenant_id, &role_id],
            )
            .await?
            .into_first_result()
            .await?;
        let ids: Vec<i64> = rows.into_iter().filter_map(|r| r.get::<i64, _>(0)).collect();
        return Ok(odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#Collection(Edm.Int64)", s.base.trim_end_matches('/')),
                "value": ids
            }),
        ));
    }
    if let Some(raw_key) = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetUsersForRole(key=")
        .and_then(|v| v.strip_suffix(')'))
    {
        let role_id: i32 = raw_key.trim().parse().map_err(|_| ApiError::bad("Invalid key."))?;
        let mut db = s.db.connect().await?;
        let rows = db
            .query(
                "SELECT u.Id, u.UserName, u.Name, u.Surname, u.EmailAddress, u.IsActive, u.[Key]
                 FROM dbo.UserRoles ur
                 JOIN dbo.Users u ON u.Id = ur.UserId AND u.TenantId = ur.TenantId AND u.IsDeleted = 0
                 WHERE ur.TenantId = @P1 AND ur.RoleId = @P2 ORDER BY u.Id",
                &[&a.tenant_id, &role_id],
            )
            .await?
            .into_first_result()
            .await?;
        let items: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                json!({
                    "Id": r.get::<i64, _>("Id"),
                    "UserName": r.get::<&str, _>("UserName").unwrap_or(""),
                    "Name": r.get::<&str, _>("Name").unwrap_or(""),
                    "Surname": r.get::<&str, _>("Surname").unwrap_or(""),
                    "EmailAddress": r.get::<&str, _>("EmailAddress").unwrap_or(""),
                    "IsActive": r.get::<bool, _>("IsActive").unwrap_or(true),
                    "Key": r.get::<Uuid, _>("Key"),
                })
            })
            .collect();
        return Options::parse(None, false)?.page(&s.base, "Users", items, None, StatusCode::OK);
    }
    Err(ApiError::missing())
}

fn user_type_name(t: i32) -> &'static str {
    match t {
        1 => "DirectoryUser",
        3 => "DirectoryGroup",
        5 => "RobotAccount",
        _ => "User",
    }
}

async fn query_users(conn: &mut orchestrator_sql::Connection, tenant_id: i32, id: Option<i64>) -> Result<Vec<Value>, ApiError> {
    let rows = conn
        .query(
            "SELECT u.Id, u.UserName, u.Name, u.Surname, u.EmailAddress, u.IsActive, u.[Type], u.[Key],
                    u.MayHavePersonalWorkspace, u.RestrictToPersonalWorkspace, u.AllowedSessions,
                    CONVERT(varchar(23), u.CreationTime, 126) + 'Z' AS CreationTime,
                    t.TenancyName,
                    JSON_QUERY(COALESCE((
                        SELECT r.Name FROM dbo.UserRoles ur
                        JOIN dbo.Roles r ON r.Id = ur.RoleId AND (r.TenantId = @P1 OR r.TenantId IS NULL) AND r.IsDeleted = 0
                        WHERE ur.TenantId = @P1 AND ur.UserId = u.Id
                        ORDER BY r.Id FOR JSON PATH
                    ), '[]')) AS RolesJson
             FROM dbo.Users u
             JOIN dbo.Tenants t ON t.Id = u.TenantId
             WHERE u.TenantId = @P1 AND u.IsDeleted = 0 AND (@P2 IS NULL OR u.Id = @P2)
             ORDER BY u.Id",
            &[&tenant_id, &id],
        )
        .await?
        .into_first_result()
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let roles_objs: Vec<Value> = serde_json::from_str(r.get::<&str, _>("RolesJson").unwrap_or("[]")).unwrap_or_default();
        let roles: Vec<Value> = roles_objs.into_iter().filter_map(|o| o.get("Name").cloned()).collect();
        let name = r.get::<&str, _>("Name").unwrap_or("");
        let surname = r.get::<&str, _>("Surname").unwrap_or("");
        let full_name = format!("{name} {surname}").trim().to_owned();
        out.push(json!({
            "Id": r.get::<i64, _>("Id"),
            "Name": name,
            "Surname": surname,
            "UserName": r.get::<&str, _>("UserName").unwrap_or(""),
            "FullName": full_name,
            "EmailAddress": r.get::<&str, _>("EmailAddress").unwrap_or(""),
            "IsActive": r.get::<bool, _>("IsActive").unwrap_or(true),
            "Type": user_type_name(r.get::<i32, _>("Type").unwrap_or(0)),
            "Key": r.get::<Uuid, _>("Key"),
            "TenancyName": r.get::<&str, _>("TenancyName").unwrap_or("Default"),
            "RolesList": roles,
            "MayHavePersonalWorkspace": r.get::<bool, _>("MayHavePersonalWorkspace").unwrap_or(false),
            "RestrictToPersonalWorkspace": r.get::<bool, _>("RestrictToPersonalWorkspace").unwrap_or(false),
            "CreationTime": r.get::<&str, _>("CreationTime"),
        }));
    }
    Ok(out)
}

async fn list_users(State(s): State<App>, h: HeaderMap, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let a = s.tenant_access(&h, "OR.Users.Read", &["Users.View"]).await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let mut all = query_users(&mut db, a.tenant_id, None).await?;
    let total = all.len() as i64;
    let start = usize::try_from(opts.skip).unwrap_or(usize::MAX).min(all.len());
    let len = usize::try_from(opts.top).unwrap_or(1000).min(all.len() - start);
    let page = all.drain(start..start + len).collect();
    opts.page(&s.base, "Users", page, opts.count.then_some(total), StatusCode::OK)
}

pub async fn get_user(s: &Services, h: &HeaderMap, id: i64, query: Option<&str>) -> Result<Response, ApiError> {
    let a = s.tenant_access(h, "OR.Users.Read", &["Users.View"]).await?;
    let opts = Options::parse(query, true)?;
    let mut db = s.db.connect().await?;
    let user = query_users(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    opts.item(&s.base, "Users", user)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NewUser {
    user_name: String,
    name: Option<String>,
    surname: Option<String>,
    email_address: Option<String>,
    password: Option<String>,
    #[serde(rename = "Type")]
    user_type: Option<String>,
    is_active: Option<bool>,
    #[serde(default)]
    roles_list: Vec<String>,
    may_have_personal_workspace: Option<bool>,
    restrict_to_personal_workspace: Option<bool>,
}

async fn create_user(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Users.Write", &["Users.Create"])
        .await?;
    let input: NewUser = json_body(request).await?;
    let uname = input.user_name.trim();
    if uname.is_empty() || uname.len() > 256 {
        return Err(ApiError::bad("UserName is required."));
    }
    let name = input.name.as_deref().unwrap_or(uname);
    let surname = input.surname.as_deref().unwrap_or("");
    let email = input.email_address.as_deref().unwrap_or("");
    let is_active = input.is_active.unwrap_or(true);
    let user_type = match input.user_type.as_deref() {
        Some("DirectoryUser") => 1,
        Some("DirectoryGroup") => 3,
        _ => 0,
    };
    let user_key = Uuid::new_v4();
    let pw_hash = if user_type != 3 {
        let plain = input.password.as_deref().filter(|p| !p.is_empty()).unwrap_or("ChangeMe!123");
        Some(orchestrator_identity::hash_password(plain))
    } else {
        None
    };
    let roles_json = json!(input.roles_list).to_string();
    let may_ws = input.may_have_personal_workspace.unwrap_or(false);
    let restrict_ws = input.restrict_to_personal_workspace.unwrap_or(false);

    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             BEGIN TRY
             BEGIN TRANSACTION;
             IF EXISTS (SELECT 1 FROM dbo.Users WHERE TenantId = @P1 AND NormalizedUserName = UPPER(@P2) AND IsDeleted = 0)
                 THROW 50202, 'A user with this username already exists.', 1;
             DECLARE @now datetime = GETUTCDATE(), @partId int, @fullName nvarchar(256);
             SET @fullName = LTRIM(RTRIM(CONCAT(@P4, N' ', @P5)));
             INSERT dbo.Users (
                 TenantId, UserName, NormalizedUserName, EmailAddress, NormalizedEmailAddress,
                 Name, Surname, Password, AccessFailedCount, IsLockoutEnabled, IsPhoneNumberConfirmed,
                 IsTwoFactorEnabled, IsEmailConfirmed, IsActive, IsDeleted, CreationTime,
                 [Type], ProvisionType, IsExternalLicensed, [Key], IsFirstLogin, AllowedSessions,
                 BypassBasicAuthRestriction, MayHavePersonalWorkspace, RestrictToPersonalWorkspace
             ) VALUES (
                 @P1, @P2, UPPER(@P2), @P6, UPPER(@P6),
                 @P4, @P5, N'', 0, 0, 0,
                 0, 1, @P7, 0, @now,
                 @P8, 0, 0, @P3, 0, 1,
                 0, @P11, @P12
             );
             DECLARE @uid bigint = CONVERT(bigint, SCOPE_IDENTITY());
             INSERT dbo.UserRoles (TenantId, UserId, RoleId, CreationTime)
             SELECT DISTINCT @P1, @uid, r.Id, @now
             FROM OPENJSON(@P10) j
             JOIN dbo.Roles r ON (r.TenantId = @P1 OR r.TenantId IS NULL) AND r.IsDeleted = 0 AND r.NormalizedName = UPPER(j.value);

             IF @P8 <> 3 AND @P9 IS NOT NULL
             BEGIN
                 SELECT @partId = p.Id FROM [identity].Partitions p
                 JOIN dbo.Tenants t ON p.GlobalId = TRY_CONVERT(uniqueidentifier, t.[Key])
                 WHERE t.Id = @P1;
                 IF @partId IS NOT NULL
                 BEGIN
                     INSERT [identity].AspNetUsers (
                         Id, UserName, NormalizedUserName, Email, NormalizedEmail, EmailConfirmed, PasswordHash,
                         SecurityStamp, ConcurrencyStamp, PhoneNumberConfirmed, TwoFactorEnabled, LockoutEnabled,
                         AccessFailedCount, MasterPartitionId, [Type], IsDeleted, IsFirstLogin, IsActive,
                         Name, Surname, CreationTime, DisplayName
                     ) VALUES (
                         @P3, @P2, UPPER(@P2), @P6, UPPER(@P6), 1, @P9,
                         CONVERT(nvarchar(36), NEWID()), CONVERT(nvarchar(36), NEWID()), 0, 0, 0,
                         0, @partId, 0, 0, 0, @P7,
                         @P4, @P5, SYSUTCDATETIME(), NULLIF(@fullName, N'')
                     );
                     INSERT [identity].UserPartitions (UserId, PartitionId, CreationTime) VALUES (@P3, @partId, SYSUTCDATETIME());
                 END;
             END;
             COMMIT TRANSACTION;
             SELECT @uid AS Id;
             END TRY
             BEGIN CATCH
                 IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
                 THROW;
             END CATCH;",
            &[
                &a.tenant_id,
                &uname,
                &user_key,
                &name,
                &surname,
                &email,
                &is_active,
                &user_type,
                &pw_hash.as_deref(),
                &roles_json.as_str(),
                &may_ws,
                &restrict_ws,
            ],
        )
        .await
        .map_err(|e| {
            if let orchestrator_sql::tiberius::error::Error::Server(ref srv) = e
                && srv.code() == 50202
            {
                return ApiError::new(StatusCode::CONFLICT, "A user with this username already exists.");
            }
            ApiError::from(e)
        })?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    let id = row.get::<i64, _>("Id").ok_or_else(ApiError::internal)?;
    let user = query_users(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::internal)?;
    let mut reply = Options::parse(None, true)?.item(&s.base, "Users", user)?;
    *reply.status_mut() = StatusCode::CREATED;
    Ok(reply)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UpdateUser {
    name: Option<String>,
    surname: Option<String>,
    email_address: Option<String>,
    is_active: Option<bool>,
    roles_list: Option<Vec<String>>,
}

pub async fn update_user(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Users.Write", &["Users.Edit"])
        .await?;
    let input: UpdateUser = json_body(request).await?;
    let roles_json = input.roles_list.as_ref().map(|r| json!(r).to_string());
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             IF NOT EXISTS (SELECT 1 FROM dbo.Users WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0)
             BEGIN SELECT 'missing' AS s; RETURN; END;
             UPDATE dbo.Users
             SET Name = COALESCE(@P3, Name),
                 Surname = COALESCE(@P4, Surname),
                 EmailAddress = COALESCE(@P5, EmailAddress),
                 NormalizedEmailAddress = UPPER(COALESCE(@P5, EmailAddress)),
                 IsActive = COALESCE(@P6, IsActive),
                 LastModificationTime = GETUTCDATE()
             WHERE Id = @P2 AND TenantId = @P1;
             IF @P7 IS NOT NULL
             BEGIN
                 DELETE FROM dbo.UserRoles WHERE TenantId = @P1 AND UserId = @P2;
                 INSERT dbo.UserRoles (TenantId, UserId, RoleId, CreationTime)
                 SELECT DISTINCT @P1, @P2, r.Id, GETUTCDATE()
                 FROM OPENJSON(@P7) j
                 JOIN dbo.Roles r ON (r.TenantId = @P1 OR r.TenantId IS NULL) AND r.IsDeleted = 0 AND r.NormalizedName = UPPER(j.value);
             END;
             SELECT 'ok' AS s;",
            &[
                &a.tenant_id,
                &id,
                &input.name.as_deref(),
                &input.surname.as_deref(),
                &input.email_address.as_deref(),
                &input.is_active,
                &roles_json.as_deref(),
            ],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    if row.get::<&str, _>("s") != Some("ok") {
        return Err(ApiError::missing());
    }
    let user = query_users(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::internal)?;
    Options::parse(None, true)?.item(&s.base, "Users", user)
}

pub async fn delete_user(s: &Services, h: &HeaderMap, id: i64) -> Result<StatusCode, ApiError> {
    let a = s.tenant_access(h, "OR.Users.Write", &["Users.Delete"]).await?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             DECLARE @ukey uniqueidentifier;
             SELECT @ukey = [Key] FROM dbo.Users WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0;
             IF @ukey IS NULL BEGIN SELECT 'missing' AS s; RETURN; END;
             DELETE FROM dbo.UserRoles WHERE TenantId = @P1 AND UserId = @P2;
             UPDATE dbo.UserOrganizationUnits SET IsDeleted = 1, DeletionTime = GETUTCDATE() WHERE TenantId = @P1 AND UserId = @P2 AND IsDeleted = 0;
             UPDATE dbo.Users SET IsDeleted = 1, IsActive = 0, DeletionTime = GETUTCDATE() WHERE Id = @P2 AND TenantId = @P1;
             UPDATE [identity].AspNetUsers SET IsDeleted = 1, IsActive = 0, DeletionTime = SYSUTCDATETIME() WHERE Id = @ukey;
             SELECT 'ok' AS s;",
            &[&a.tenant_id, &id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    if row.get::<&str, _>("s") != Some("ok") {
        return Err(ApiError::missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn resolve_actor_user_id(db: &orchestrator_sql::Database, a: &TenantAccess) -> Result<i64, ApiError> {
    let mut conn = db.connect().await?;
    let row = conn
        .query(
            "SELECT TOP (1) Id FROM dbo.Users
             WHERE TenantId = @P1 AND IsDeleted = 0 AND IsActive = 1
               AND ((@P3 IS NOT NULL AND Type IN (0,2) AND [Key] = @P3)
                 OR (@P3 IS NULL AND @P2 IS NOT NULL AND Type = 5 AND ExternalClientId COLLATE Latin1_General_100_BIN2 = @P2))",
            &[&a.tenant_id, &a.client_id.as_deref(), &a.subject],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::missing)?;
    row.get::<i64, _>(0).ok_or_else(ApiError::internal)
}

async fn get_current_user(State(s): State<App>, h: HeaderMap, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let opts = Options::parse(q.as_deref(), true)?;
    let uid = resolve_actor_user_id(&s.db, &a).await?;
    let mut db = s.db.connect().await?;
    let user = query_users(&mut db, a.tenant_id, Some(uid))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    opts.item(&s.base, "Users", user)
}

async fn get_current_permissions(State(s): State<App>, h: HeaderMap) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let uid = resolve_actor_user_id(&s.db, &a).await?;
    let folder_id = if has_folder_selector(&h) {
        let sel = crate::access::parse_folder_selector(&h)?;
        let f = resolve_folder(&s.db, a.partition(), sel)
            .await?
            .ok_or_else(ApiError::forbidden)?;
        let perms_check = has_folder_permission(
            &s.db,
            a.partition(),
            f.key,
            a.client_id.as_deref(),
            a.subject,
            "Folders.View",
        )
        .await?;
        let _ = perms_check;
        Some(f.id)
    } else {
        None
    };
    let perms = list_effective_permissions(
        &s.db,
        a.partition(),
        folder_id,
        a.client_id.as_deref(),
        a.subject,
    )
    .await?;
    Ok(odata::response(
        StatusCode::OK,
        json!({
            "@odata.context": format!("{}/odata/$metadata#UiPath.Server.Configuration.OData.UserPermissionsCollection", s.base.trim_end_matches('/')),
            "UserId": uid,
            "Permissions": perms,
        }),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignRolesReq {
    #[serde(alias = "RoleIds")]
    role_ids: Vec<i32>,
}

async fn assign_roles(State(s): State<App>, Path(key): Path<String>, request: Request) -> Result<StatusCode, ApiError> {
    let uid = crate::service::entity_id(&key, "Users").ok_or_else(ApiError::missing)?;
    let a = s.tenant_access(request.headers(), "OR.Users.Write", &["Users.Edit"]).await?;
    let input: AssignRolesReq = json_body(request).await?;
    let roles_json = json!(input.role_ids).to_string();
    let mut db = s.db.connect().await?;
    db.query(
        "SET NOCOUNT ON;
         IF NOT EXISTS (SELECT 1 FROM dbo.Users WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0)
             THROW 50203, 'User not found.', 1;
         INSERT dbo.UserRoles (TenantId, UserId, RoleId, CreationTime)
         SELECT DISTINCT @P1, @P2, r.Id, GETUTCDATE()
         FROM OPENJSON(@P3) j
         JOIN dbo.Roles r ON r.Id = TRY_CONVERT(int, j.value) AND (r.TenantId = @P1 OR r.TenantId IS NULL) AND r.IsDeleted = 0
         WHERE NOT EXISTS (SELECT 1 FROM dbo.UserRoles ur WHERE ur.TenantId = @P1 AND ur.UserId = @P2 AND ur.RoleId = r.Id);",
        &[&a.tenant_id, &uid, &roles_json.as_str()],
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToggleRoleReq {
    role: String,
    toggle: bool,
}

async fn toggle_role(State(s): State<App>, Path(key): Path<String>, request: Request) -> Result<StatusCode, ApiError> {
    let uid = crate::service::entity_id(&key, "Users").ok_or_else(ApiError::missing)?;
    let a = s.tenant_access(request.headers(), "OR.Users.Write", &["Users.Edit"]).await?;
    let input: ToggleRoleReq = json_body(request).await?;
    let mut db = s.db.connect().await?;
    if input.toggle {
        db.query(
            "INSERT dbo.UserRoles (TenantId, UserId, RoleId, CreationTime)
             SELECT @P1, @P2, r.Id, GETUTCDATE()
             FROM dbo.Roles r
             WHERE r.NormalizedName = UPPER(@P3) AND (r.TenantId = @P1 OR r.TenantId IS NULL) AND r.IsDeleted = 0
               AND NOT EXISTS (SELECT 1 FROM dbo.UserRoles ur WHERE ur.TenantId = @P1 AND ur.UserId = @P2 AND ur.RoleId = r.Id);",
            &[&a.tenant_id, &uid, &input.role.trim()],
        )
        .await?;
    } else {
        db.query(
            "DELETE ur FROM dbo.UserRoles ur
             JOIN dbo.Roles r ON r.Id = ur.RoleId
             WHERE ur.TenantId = @P1 AND ur.UserId = @P2 AND r.NormalizedName = UPPER(@P3);",
            &[&a.tenant_id, &uid, &input.role.trim()],
        )
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToggleOrgUnitReq {
    organization_unit_id: i64,
    toggle: bool,
}

async fn toggle_organization_unit(State(s): State<App>, Path(key): Path<String>, request: Request) -> Result<StatusCode, ApiError> {
    let uid = crate::service::entity_id(&key, "Users").ok_or_else(ApiError::missing)?;
    let _a = Access::require(&s.db, &s.verifier, request.headers(), "OR.Users.Write", "Users.Edit").await?;
    let input: ToggleOrgUnitReq = json_body(request).await?;
    let mut db = s.db.connect().await?;
    if input.toggle {
        db.query(
            "INSERT dbo.UserOrganizationUnits (TenantId, UserId, OrganizationUnitId, RoleId, IsDeleted, CreationTime, Discriminator)
             SELECT f.TenantId, @P1, f.Id, r.Id, 0, GETUTCDATE(), N'UiUserOrganizationUnitRole'
             FROM dbo.OrganizationUnits f
             JOIN dbo.Roles r ON r.Name = N'Automation User' AND r.TenantId IS NULL AND r.IsDeleted = 0
             WHERE f.Id = @P2 AND f.IsDeleted = 0
               AND NOT EXISTS (SELECT 1 FROM dbo.UserOrganizationUnits uo WHERE uo.UserId = @P1 AND uo.OrganizationUnitId = f.Id AND uo.IsDeleted = 0);",
            &[&uid, &input.organization_unit_id],
        )
        .await?;
    } else {
        db.query(
            "UPDATE dbo.UserOrganizationUnits SET IsDeleted = 1, DeletionTime = GETUTCDATE() WHERE UserId = @P1 AND OrganizationUnitId = @P2 AND IsDeleted = 0;",
            &[&uid, &input.organization_unit_id],
        )
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct SetActiveReq {
    active: bool,
}

async fn set_user_active(State(s): State<App>, Path(key): Path<String>, request: Request) -> Result<StatusCode, ApiError> {
    let uid = crate::service::entity_id(&key, "Users").ok_or_else(ApiError::missing)?;
    let a = s.tenant_access(request.headers(), "OR.Users.Write", &["Users.Edit"]).await?;
    let input: SetActiveReq = json_body(request).await?;
    let mut db = s.db.connect().await?;
    db.query(
        "DECLARE @ukey uniqueidentifier;
         SELECT @ukey = [Key] FROM dbo.Users WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0;
         UPDATE dbo.Users SET IsActive = @P3, LastModificationTime = GETUTCDATE() WHERE Id = @P2 AND TenantId = @P1;
         IF @ukey IS NOT NULL UPDATE [identity].AspNetUsers SET IsActive = @P3 WHERE Id = @ukey;",
        &[&a.tenant_id, &uid, &input.active],
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ChangePasswordReq {
    #[serde(alias = "currentPassword")]
    current_password: Option<String>,
    #[serde(alias = "newPassword")]
    new_password: String,
}

async fn apply_password_change(
    db: &orchestrator_sql::Database,
    tenant_id: i32,
    user_id: i64,
    current_pw: Option<&str>,
    new_pw: &str,
) -> Result<(), ApiError> {
    if new_pw.is_empty() {
        return Err(ApiError::bad("NewPassword is required."));
    }
    let mut conn = db.connect().await?;
    let row = conn
        .query(
            "SELECT u.[Key], au.PasswordHash FROM dbo.Users u
             LEFT JOIN [identity].AspNetUsers au ON au.Id = u.[Key]
             WHERE u.Id = @P2 AND u.TenantId = @P1 AND u.IsDeleted = 0",
            &[&tenant_id, &user_id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::missing)?;
    let user_key = row.get::<Uuid, _>("Key").ok_or_else(ApiError::internal)?;
    if let Some(cur) = current_pw
        && let Some(existing_hash) = row.get::<&str, _>("PasswordHash")
        && !orchestrator_identity::verify_password(cur, existing_hash)
    {
        return Err(ApiError::bad("Current password does not match."));
    }
    let new_hash = orchestrator_identity::hash_password(new_pw);
    conn.query(
        "UPDATE [identity].AspNetUsers SET PasswordHash = @P2, LastPasswordChangeTime = SYSUTCDATETIME() WHERE Id = @P1;",
        &[&user_key, &new_hash.as_str()],
    )
    .await?;
    Ok(())
}

async fn change_user_password(State(s): State<App>, Path(key): Path<String>, request: Request) -> Result<StatusCode, ApiError> {
    let uid = crate::service::entity_id(&key, "Users").ok_or_else(ApiError::missing)?;
    let a = s.tenant_access(request.headers(), "OR.Users.Write", &["Users.Edit"]).await?;
    let input: ChangePasswordReq = json_body(request).await?;
    apply_password_change(&s.db, a.tenant_id, uid, input.current_password.as_deref(), &input.new_password).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update_password(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, request.headers()).await?;
    let uid = resolve_actor_user_id(&s.db, &a).await?;
    let input: ChangePasswordReq = json_body(request).await?;
    apply_password_change(&s.db, a.tenant_id, uid, input.current_password.as_deref(), &input.new_password).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_culture(State(s): State<App>, h: HeaderMap) -> Result<StatusCode, ApiError> {
    let _a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_user_culture(State(s): State<App>, h: HeaderMap, Path(key): Path<String>) -> Result<StatusCode, ApiError> {
    let _uid = crate::service::entity_id(&key, "Users").ok_or_else(ApiError::missing)?;
    let _a = s.tenant_access(&h, "OR.Users.Write", &["Users.Edit"]).await?;
    Ok(StatusCode::NO_CONTENT)
}
