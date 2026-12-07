use std::collections::BTreeSet;

use axum::{
    Router,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get as get_route, post},
};
use orchestrator_sql::{Connection, folder_context, tiberius};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    access::{Access, ApiError, TenantAccess, json_body},
    credential_stores,
    crypto,
    delivery::enqueue,
    odata::Options,
    service::{App, Services},
};
use orchestrator_sql::has_folder_permission;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Assets", get_route(list).post(create))
        .route(
            "/odata/Assets/UiPath.Server.Configuration.OData.GetFiltered",
            get_route(list),
        )
        .route(
            "/odata/Assets/UiPath.Server.Configuration.OData.GetAssetsAcrossFolders",
            get_route(get_assets_across_folders),
        )
        .route(
            "/odata/Assets/UiPath.Server.Configuration.OData.ShareToFolders",
            post(share),
        )
        .route(
            "/odata/Assets/UiPath.Server.Configuration.OData.GetRobotAssetByNameForRobotKey",
            post(robot_asset_by_key),
        )
        .route(
            "/odata/Assets/UiPath.Server.Configuration.OData.SetRobotAssetByRobotKey",
            post(set_robot_asset_by_key),
        )
        .route("/odata/Assets/{operation}", get_route(folders))
}

fn conflict(message: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, message)
}

fn db_error(error: tiberius::error::Error) -> ApiError {
    match error {
        tiberius::error::Error::Server(ref server) if matches!(server.code(), 2601 | 2627) => {
            conflict("An asset with this name already exists in the folder.")
        }
        _ => ApiError::internal(),
    }
}

async fn begin(conn: &mut Connection) -> Result<(), ApiError> {
    conn.simple_query("BEGIN TRANSACTION")
        .await
        .map_err(db_error)?
        .into_results()
        .await
        .map_err(db_error)?;
    Ok(())
}
async fn commit(conn: &mut Connection) -> Result<(), ApiError> {
    conn.simple_query("COMMIT TRANSACTION")
        .await
        .map_err(db_error)?
        .into_results()
        .await
        .map_err(db_error)?;
    Ok(())
}

async fn rows(
    conn: &mut Connection,
    tenant: i32,
    folder: i64,
    id: Option<i64>,
    options: &Options,
) -> Result<Vec<Value>, ApiError> {
    if options.top == 0 {
        return Ok(vec![]);
    }
    let row = conn
        .query(
            include_str!("assets/read.sql"),
            &[
                &tenant,
                &folder,
                &id,
                &i64::from(options.skip),
                &i64::from(options.top),
            ],
        )
        .await
        .map_err(db_error)?
        .into_row()
        .await
        .map_err(db_error)?
        .ok_or_else(ApiError::internal)?;
    serde_json::from_str(row.get::<&str, _>(0).unwrap_or("[]")).map_err(|_| ApiError::internal())
}

fn encode_credential_json(username: &str, encrypted_pw: &str) -> String {
    json!({"Username": username, "Password": encrypted_pw}).to_string()
}

fn parse_credential_json(raw: Option<&str>) -> (String, String) {
    let Some(raw) = raw.filter(|s| !s.trim().is_empty()) else {
        return (String::new(), String::new());
    };
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        let user = v
            .get("Username")
            .or_else(|| v.get("username"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let pw = v
            .get("Password")
            .or_else(|| v.get("password"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        return (user, pw);
    }
    (String::new(), String::new())
}

fn apply_plain_to_asset_obj(value_type: i32, plain: Option<&str>, obj: &mut serde_json::Map<String, Value>) {
    match value_type {
        2 => {
            let text = plain.unwrap_or("");
            obj.insert("Value".into(), json!(text));
            obj.insert("StringValue".into(), json!(text));
        }
        3 => {
            if let Some(p) = plain {
                let b = p.trim().eq_ignore_ascii_case("true");
                obj.insert("Value".into(), json!(if b { "True" } else { "False" }));
                obj.insert("BoolValue".into(), json!(b));
            }
        }
        4 => {
            if let Some(p) = plain
                && let Ok(n) = p.trim().parse::<i32>()
            {
                obj.insert("Value".into(), json!(n.to_string()));
                obj.insert("IntValue".into(), json!(n));
            }
        }
        _ => {}
    }
}

async fn hydrate_asset_items(
    s: &Services,
    conn: &mut Connection,
    items: &mut [Value],
) -> Result<(), ApiError> {
    if items.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = items.iter().filter_map(|v| v["Id"].as_i64()).collect();
    let ids_json = json!(ids).to_string();
    let val_rows = conn
        .query(
            "SELECT a.Id AS AssetId, a.ValueType, a.Encrypted, a.ValueScope,
                    av.Id AS ValId, av.Value, av.CredentialStoreId, av.RobotId, av.UserId, av.MachineId,
                    r.Name AS RobotName, u.UserName AS UserName, m.Name AS MachineName
             FROM dbo.Assets a
             JOIN dbo.AssetValues av ON av.AssetId = a.Id AND av.IsDeleted = 0
             LEFT JOIN dbo.Robots r ON r.Id = av.RobotId AND r.IsDeleted = 0
             LEFT JOIN dbo.Users u ON u.Id = av.UserId AND u.IsDeleted = 0
             LEFT JOIN dbo.Machines m ON m.Id = av.MachineId AND m.IsDeleted = 0
             WHERE a.Id IN (SELECT TRY_CONVERT(bigint, j.value) FROM OPENJSON(@P1) j)
             ORDER BY a.Id, av.Id",
            &[&ids_json.as_str()],
        )
        .await
        .map_err(db_error)?
        .into_first_result()
        .await
        .map_err(db_error)?;

    let mut per_asset: std::collections::HashMap<i64, Vec<_>> = std::collections::HashMap::new();
    for row in val_rows {
        if let Some(aid) = row.get::<i64, _>("AssetId") {
            per_asset.entry(aid).or_default().push(row);
        }
    }

    for item in items.iter_mut() {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        let aid = obj.get("Id").and_then(Value::as_i64).unwrap_or(0);
        let Some(rows) = per_asset.get(&aid) else {
            continue;
        };
        let mut robot_values = Vec::new();
        let mut user_values = Vec::new();
        for row in rows {
            let vt = row.get::<i32, _>("ValueType").unwrap_or(-1);
            let enc = row.get::<bool, _>("Encrypted").unwrap_or(false);
            let raw = row.get::<&str, _>("Value");
            let store_id = row.get::<i64, _>("CredentialStoreId");
            let robot_id = row.get::<i64, _>("RobotId");
            let user_id = row.get::<i64, _>("UserId");
            let machine_id = row.get::<i64, _>("MachineId");
            let is_default = robot_id.is_none() && user_id.is_none() && machine_id.is_none();

            if is_default {
                if vt == 5 {
                    let (uname, _) = parse_credential_json(raw);
                    obj.insert("CredentialUsername".into(), json!(uname));
                    obj.insert("CredentialPassword".into(), json!(""));
                    obj.insert("CredentialStoreId".into(), json!(store_id));
                    obj.insert(
                        "Value".into(),
                        json!(if uname.is_empty() {
                            String::new()
                        } else {
                            format!("username: {uname}")
                        }),
                    );
                    obj.insert("HasDefaultValue".into(), json!(raw.is_some()));
                } else if enc
                    && let Some(key) = &s.encryption_key
                    && let Some(cipher) = raw.filter(|c| !c.is_empty())
                {
                    let plain = crypto::unprotect_text(cipher, key)?;
                    apply_plain_to_asset_obj(vt, Some(&plain), obj);
                    obj.insert("HasDefaultValue".into(), json!(true));
                } else if !enc && matches!(vt, 2..=4) {
                    apply_plain_to_asset_obj(vt, raw, obj);
                }
            } else {
                let mut child = json!({
                    "Id": row.get::<i64, _>("ValId"),
                    "ValueType": obj.get("ValueType").cloned().unwrap_or(Value::Null),
                    "StringValue": "",
                    "BoolValue": false,
                    "IntValue": 0,
                    "Value": Value::Null,
                    "CredentialUsername": "",
                    "CredentialPassword": "",
                    "ExternalName": "",
                    "CredentialStoreId": store_id,
                    "KeyValueList": [],
                });
                if let Some(child_obj) = child.as_object_mut() {
                    if vt == 5 {
                        let (uname, _) = parse_credential_json(raw);
                        child_obj.insert("CredentialUsername".into(), json!(uname));
                        child_obj.insert("CredentialPassword".into(), json!(""));
                        child_obj.insert(
                            "Value".into(),
                            json!(if uname.is_empty() {
                                String::new()
                            } else {
                                format!("username: {uname}")
                            }),
                        );
                    } else if enc
                        && let Some(key) = &s.encryption_key
                        && let Some(cipher) = raw.filter(|c| !c.is_empty())
                    {
                        let plain = crypto::unprotect_text(cipher, key)?;
                        apply_plain_to_asset_obj(vt, Some(&plain), child_obj);
                    } else if !enc {
                        apply_plain_to_asset_obj(vt, raw, child_obj);
                    }
                    if let Some(rid) = robot_id {
                        child_obj.insert("RobotId".into(), json!(rid));
                        child_obj.insert(
                            "RobotName".into(),
                            json!(row.get::<&str, _>("RobotName").unwrap_or("")),
                        );
                        child_obj.insert("KeyTrail".into(), json!(""));
                        robot_values.push(child);
                    } else {
                        child_obj.insert("UserId".into(), json!(user_id));
                        child_obj.insert("UserName".into(), json!(row.get::<&str, _>("UserName")));
                        child_obj.insert("MachineId".into(), json!(machine_id));
                        child_obj
                            .insert("MachineName".into(), json!(row.get::<&str, _>("MachineName")));
                        user_values.push(child);
                    }
                }
            }
        }
        obj.insert("RobotValues".into(), Value::Array(robot_values));
        obj.insert("UserValues".into(), Value::Array(user_values));
    }
    Ok(())
}

async fn list(
    State(s): State<App>,
    h: HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let access = s.workflow_access(&h, "OR.Assets.Read", &["Assets.View"]).await?;
    let options = Options::parse(query.as_deref(), false)?;
    let mut conn = s.db.connect().await?;
    let mut items = rows(
        &mut conn,
        access.folder.tenant_id,
        access.folder.id,
        None,
        &options,
    )
    .await?;
    hydrate_asset_items(&s, &mut conn, &mut items).await?;
    let count = if options.count {
        let row = conn
            .query(
                "SELECT COUNT_BIG(*) FROM dbo.Assets a
             JOIN dbo.AssetOrganizationUnits l ON l.AssetId=a.Id AND l.TenantId=a.TenantId
             WHERE a.TenantId=@P1 AND l.OrganizationUnitId=@P2 AND a.IsDeleted=0 AND l.IsDeleted=0",
                &[&access.folder.tenant_id, &access.folder.id],
            )
            .await
            .map_err(db_error)?
            .into_row()
            .await
            .map_err(db_error)?
            .ok_or_else(ApiError::internal)?;
        row.get::<i64, _>(0)
    } else {
        None
    };
    options.page(&s.base, "Assets", items, count, StatusCode::OK)
}

pub async fn get(
    s: &Services,
    h: &HeaderMap,
    id: i64,
    query: Option<&str>,
) -> Result<Response, ApiError> {
    let access = s.workflow_access(h, "OR.Assets.Read", &["Assets.View"]).await?;
    let options = Options::parse(query, true)?;
    let mut conn = s.db.connect().await?;
    let mut fetched = rows(
        &mut conn,
        access.folder.tenant_id,
        access.folder.id,
        Some(id),
        &options,
    )
    .await?;
    hydrate_asset_items(s, &mut conn, &mut fetched).await?;
    let asset = fetched.pop().ok_or_else(ApiError::missing)?;
    options.item(&s.base, "Assets", asset)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AssetTargetValue {
    #[serde(default)]
    robot_id: Option<i64>,
    #[serde(default)]
    user_id: Option<i64>,
    #[serde(default)]
    machine_id: Option<i64>,
    #[serde(default)]
    string_value: Option<String>,
    #[serde(default)]
    bool_value: Option<bool>,
    #[serde(default)]
    int_value: Option<i32>,
    #[serde(default)]
    credential_username: Option<String>,
    #[serde(default)]
    credential_password: Option<String>,
    #[serde(default)]
    credential_store_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NewAsset {
    name: String,
    value_scope: String,
    value_type: String,
    string_value: Option<String>,
    bool_value: Option<bool>,
    int_value: Option<i32>,
    credential_username: Option<String>,
    credential_password: Option<String>,
    credential_store_id: Option<i64>,
    has_default_value: Option<bool>,
    description: Option<String>,
    #[serde(default)]
    robot_values: Vec<AssetTargetValue>,
    #[serde(default)]
    user_values: Vec<AssetTargetValue>,
    #[serde(flatten)]
    other: serde_json::Map<String, Value>,
}

fn encode_plain_value(
    value_type: &str,
    string_value: Option<&str>,
    bool_value: Option<bool>,
    int_value: Option<i32>,
) -> Result<(i32, Option<String>), ApiError> {
    match value_type {
        "Text" => {
            let text = string_value.unwrap_or("");
            if text.encode_utf16().count() > 1_000_000 {
                return Err(ApiError::bad("StringValue exceeds 1000000 characters."));
            }
            Ok((2, Some(text.to_owned())))
        }
        "Bool" => Ok((
            3,
            bool_value.map(|v| if v { "True" } else { "False" }.to_owned()),
        )),
        "Integer" => Ok((4, int_value.map(|v| v.to_string()))),
        "Credential" => Ok((5, None)),
        _ => Err(ApiError::unsupported()),
    }
}

impl NewAsset {
    fn validate(&self) -> Result<(i32, i32), ApiError> {
        let scope_id = match self.value_scope.as_str() {
            "Global" => 0,
            "PerRobot" => 1,
            _ => return Err(ApiError::unsupported()),
        };
        if self.name.trim().is_empty() || self.name.encode_utf16().count() > 256 {
            return Err(ApiError::bad("Name must contain 1 to 256 characters."));
        }
        if self
            .description
            .as_deref()
            .is_some_and(|s| s.encode_utf16().count() > 250)
        {
            return Err(ApiError::bad("Description exceeds 250 characters."));
        }
        if scope_id == 0
            && (!self.robot_values.is_empty() || !self.user_values.is_empty())
        {
            return Err(ApiError::bad("Global assets cannot contain per-robot/user values."));
        }
        for (key, value) in &self.other {
            let allowed = match key.as_str() {
                "Tags" | "KeyValueList" => {
                    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
                }
                "CanBeDeleted" => value.is_boolean(),
                "Value" | "ExternalName" => value.is_null() || value.is_string(),
                "Id"
                | "Key"
                | "FoldersCount"
                | "LastModificationTime"
                | "LastModifierUserId"
                | "CreationTime"
                | "CreatorUserId"
                | "@odata.context" => true,
                _ => false,
            };
            if !allowed {
                return Err(ApiError::unsupported());
            }
        }
        let type_id = match self.value_type.as_str() {
            "Text" => {
                if scope_id == 0 && self.string_value.is_none() {
                    return Err(ApiError::bad("A text asset requires StringValue."));
                }
                2
            }
            "Bool" => 3,
            "Integer" => 4,
            "Credential" => 5,
            _ => return Err(ApiError::unsupported()),
        };
        Ok((scope_id, type_id))
    }

    #[cfg(test)]
    fn encoded(&self) -> Result<(i32, Option<String>), ApiError> {
        let (scope_id, _) = self.validate()?;
        if scope_id != 0 {
            return Err(ApiError::unsupported());
        }
        encode_plain_value(
            &self.value_type,
            self.string_value.as_deref(),
            self.bool_value,
            self.int_value,
        )
    }
}

struct AssetValueInput<'a> {
    value_type: &'a str,
    string_value: Option<&'a str>,
    bool_value: Option<bool>,
    int_value: Option<i32>,
    cred_user: Option<&'a str>,
    cred_pass: Option<&'a str>,
    cred_store: Option<i64>,
}

async fn resolve_asset_storage(
    s: &Services,
    conn: &mut Connection,
    tenant_id: i32,
    val: AssetValueInput<'_>,
) -> Result<(bool, Option<String>, Option<i64>), ApiError> {
    if val.value_type == "Credential" {
        let key = s.encryption_key.as_ref().ok_or_else(ApiError::unsupported)?;
        let store_id = if let Some(cid) = val.cred_store {
            let valid = conn
                .query(
                    "SELECT 1 FROM dbo.CredentialStores WHERE Id = @P1 AND TenantId = @P2 AND IsDeleted = 0 AND [Type] = N'Database'",
                    &[&cid, &tenant_id],
                )
                .await
                .map_err(db_error)?
                .into_row()
                .await
                .map_err(db_error)?
                .is_some();
            if !valid {
                return Err(ApiError::bad("Unsupported or missing CredentialStoreId."));
            }
            cid
        } else {
            credential_stores::ensure_default_store(conn, tenant_id).await?
        };
        let enc_pw = crypto::protect_text(val.cred_pass.unwrap_or(""), key)?;
        return Ok((
            true,
            Some(encode_credential_json(val.cred_user.unwrap_or(""), &enc_pw)),
            Some(store_id),
        ));
    }

    let (_, plain_opt) = encode_plain_value(
        val.value_type,
        val.string_value,
        val.bool_value,
        val.int_value,
    )?;
    if s.asset_encryption_enabled {
        let key = s.encryption_key.as_ref().ok_or_else(ApiError::unsupported)?;
        let encoded = match plain_opt {
            Some(p) => Some(crypto::protect_text(&p, key)?),
            None => None,
        };
        Ok((true, encoded, None))
    } else {
        Ok((false, plain_opt, None))
    }
}

async fn create(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let access = s
        .access(request.headers(), "OR.Assets.Write", "Assets.Create")
        .await?;
    let input: NewAsset = json_body(request).await?;
    let (scope_id, type_id) = input.validate()?;
    let account = access.folder.account_key.ok_or_else(ApiError::internal)?;
    let key = Uuid::new_v4();
    let mut conn = s.db.connect().await?;
    begin(&mut conn).await?;

    let use_default = scope_id == 0
        || input.has_default_value == Some(true)
        || input.string_value.is_some()
        || input.bool_value.is_some()
        || input.int_value.is_some()
        || input.credential_username.is_some()
        || input.credential_password.is_some();

    let (default_enc, default_val, default_store) = if use_default {
        resolve_asset_storage(
            &s,
            &mut conn,
            access.folder.tenant_id,
            AssetValueInput {
                value_type: &input.value_type,
                string_value: input.string_value.as_deref(),
                bool_value: input.bool_value,
                int_value: input.int_value,
                cred_user: input.credential_username.as_deref(),
                cred_pass: input.credential_password.as_deref(),
                cred_store: input.credential_store_id,
            },
        )
        .await?
    } else {
        (type_id == 5 || s.asset_encryption_enabled, None, None)
    };

    let row = conn
        .query(
            "SET NOCOUNT ON;
             DECLARE @now datetime = GETUTCDATE(), @id bigint;
             INSERT dbo.Assets ([Key], Name, TenantId, CanBeDeleted, ValueScope, ValueType, OrganizationUnitId, Description, IsDeleted, CreationTime, Encrypted)
             VALUES (@P3, @P4, @P1, 1, @P5, @P6, @P2, @P7, 0, @now, @P8);
             SET @id = CONVERT(bigint, SCOPE_IDENTITY());
             INSERT dbo.AssetOrganizationUnits (TenantId, Name, OrganizationUnitId, AssetId, IsDeleted, CreationTime)
             VALUES (@P1, UPPER(@P4 COLLATE Latin1_General_100_CI_AS_SC), @P2, @id, 0, @now);
             SELECT @id AS id;",
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &key,
                &input.name.trim(),
                &scope_id,
                &type_id,
                &input.description.as_deref(),
                &default_enc,
            ],
        )
        .await
        .map_err(db_error)?
        .into_row()
        .await
        .map_err(db_error)?
        .ok_or_else(ApiError::internal)?;
    let id = row.get::<i64, _>("id").ok_or_else(ApiError::internal)?;

    if use_default {
        conn.query(
            "INSERT dbo.AssetValues (AssetId, Value, CredentialStoreId, IsDeleted, CreationTime)
             VALUES (@P1, @P2, @P3, 0, GETUTCDATE());",
            &[&id, &default_val.as_deref(), &default_store],
        )
        .await
        .map_err(db_error)?;
    }

    for rv in input.robot_values.iter().chain(input.user_values.iter()) {
        let (_, encoded, store_id) = resolve_asset_storage(
            &s,
            &mut conn,
            access.folder.tenant_id,
            AssetValueInput {
                value_type: &input.value_type,
                string_value: rv.string_value.as_deref(),
                bool_value: rv.bool_value,
                int_value: rv.int_value,
                cred_user: rv.credential_username.as_deref(),
                cred_pass: rv.credential_password.as_deref(),
                cred_store: rv.credential_store_id.or(input.credential_store_id),
            },
        )
        .await?;
        conn.query(
            "INSERT dbo.AssetValues (AssetId, RobotId, UserId, MachineId, Value, CredentialStoreId, IsDeleted, CreationTime)
             VALUES (@P1, @P2, @P3, @P4, @P5, @P6, 0, GETUTCDATE());",
            &[
                &id,
                &rv.robot_id,
                &rv.user_id,
                &rv.machine_id,
                &encoded.as_deref(),
                &store_id,
            ],
        )
        .await
        .map_err(db_error)?;
    }

    enqueue(&mut conn,access.folder.tenant_id,access.partition(),"entity.created",key,
        &json!({"entityKey":key,"name":input.name,"description":input.description,"entityType":"Asset",
            "scope":"Folder","searchState":"Indexed","source":"Orchestrator","folderKey":access.folder.key,
            "accountKey":account,"tenantKey":access.partition(),"tags":[],"dependencies":[]})).await?;
    let options = Options::parse(None, true)?;
    let mut fetched = rows(
        &mut conn,
        access.folder.tenant_id,
        access.folder.id,
        Some(id),
        &options,
    )
    .await?;
    hydrate_asset_items(&s, &mut conn, &mut fetched).await?;
    let asset = fetched.pop().ok_or_else(ApiError::internal)?;
    commit(&mut conn).await?;
    let mut reply = options.item(&s.base, "Assets", asset)?;
    *reply.status_mut() = StatusCode::CREATED;
    let location = format!("{}/odata/Assets({id})", s.base.trim_end_matches('/'));
    reply.headers_mut().insert(
        axum::http::header::LOCATION,
        HeaderValue::from_str(&location).map_err(|_| ApiError::internal())?,
    );
    Ok(reply)
}

pub async fn put(s: &Services, id: i64, request: Request) -> Result<StatusCode, ApiError> {
    let access = s
        .access(request.headers(), "OR.Assets.Write", "Assets.Edit")
        .await?;
    let input: NewAsset = json_body(request).await?;
    if input
        .other
        .get("Id")
        .is_some_and(|v| v.as_i64() != Some(id))
    {
        return Err(ApiError::bad(
            "The body and route must identify the same asset.",
        ));
    }
    let (scope_id, type_id) = input.validate()?;
    let mut conn = s.db.connect().await?;
    begin(&mut conn).await?;
    let existing = conn
        .query(
            "SELECT a.[Key], a.ValueScope, a.ValueType, a.CanBeDeleted
             FROM dbo.Assets a WITH (UPDLOCK, HOLDLOCK)
             JOIN dbo.AssetOrganizationUnits l WITH (UPDLOCK, HOLDLOCK)
               ON l.AssetId = a.Id AND l.TenantId = a.TenantId AND l.IsDeleted = 0
             WHERE a.Id = @P1 AND a.TenantId = @P2 AND l.OrganizationUnitId = @P3 AND a.IsDeleted = 0",
            &[&id, &access.folder.tenant_id, &access.folder.id],
        )
        .await
        .map_err(db_error)?
        .into_row()
        .await
        .map_err(db_error)?
        .ok_or_else(ApiError::missing)?;
    if existing.get::<bool, _>("CanBeDeleted") == Some(false) {
        return Err(ApiError::bad("This asset is protected from modification."));
    }
    if existing.get::<i32, _>("ValueType") != Some(type_id)
        || existing.get::<i32, _>("ValueScope") != Some(scope_id)
    {
        return Err(ApiError::bad("Cannot change an asset's ValueType or ValueScope."));
    }
    let key = existing
        .get::<Uuid, _>("Key")
        .ok_or_else(ApiError::internal)?;

    let use_default = scope_id == 0
        || input.has_default_value == Some(true)
        || input.string_value.is_some()
        || input.bool_value.is_some()
        || input.int_value.is_some()
        || input.credential_username.is_some()
        || input.credential_password.is_some();

    let (enc, default_val, default_store) = if use_default {
        resolve_asset_storage(
            s,
            &mut conn,
            access.folder.tenant_id,
            AssetValueInput {
                value_type: &input.value_type,
                string_value: input.string_value.as_deref(),
                bool_value: input.bool_value,
                int_value: input.int_value,
                cred_user: input.credential_username.as_deref(),
                cred_pass: input.credential_password.as_deref(),
                cred_store: input.credential_store_id,
            },
        )
        .await?
    } else {
        (type_id == 5 || s.asset_encryption_enabled, None, None)
    };

    conn.query(
        "SET NOCOUNT ON;
         UPDATE dbo.Assets SET Name = @P3, Description = @P4, Encrypted = @P5, LastModificationTime = GETUTCDATE()
         WHERE Id = @P1 AND TenantId = @P2;
         UPDATE dbo.AssetOrganizationUnits SET Name = UPPER(@P3 COLLATE Latin1_General_100_CI_AS_SC)
         WHERE AssetId = @P1 AND TenantId = @P2 AND IsDeleted = 0;",
        &[&id, &access.folder.tenant_id, &input.name.trim(), &input.description.as_deref(), &enc],
    )
    .await
    .map_err(db_error)?;

    if use_default {
        conn.query(
            "IF EXISTS (SELECT 1 FROM dbo.AssetValues WHERE AssetId = @P1 AND IsDeleted = 0 AND RobotId IS NULL AND UserId IS NULL AND MachineId IS NULL)
                 UPDATE dbo.AssetValues SET Value = @P2, CredentialStoreId = @P3, LastModificationTime = GETUTCDATE()
                 WHERE AssetId = @P1 AND IsDeleted = 0 AND RobotId IS NULL AND UserId IS NULL AND MachineId IS NULL
             ELSE
                 INSERT dbo.AssetValues (AssetId, Value, CredentialStoreId, IsDeleted, CreationTime)
                 VALUES (@P1, @P2, @P3, 0, GETUTCDATE());",
            &[&id, &default_val.as_deref(), &default_store],
        )
        .await
        .map_err(db_error)?;
    }

    if scope_id == 1 && (!input.robot_values.is_empty() || !input.user_values.is_empty()) {
        conn.query(
            "UPDATE dbo.AssetValues SET IsDeleted = 1, DeletionTime = GETUTCDATE()
             WHERE AssetId = @P1 AND IsDeleted = 0 AND (RobotId IS NOT NULL OR UserId IS NOT NULL OR MachineId IS NOT NULL);",
            &[&id],
        )
        .await
        .map_err(db_error)?;
        for rv in input.robot_values.iter().chain(input.user_values.iter()) {
            let (_, encoded, store_id) = resolve_asset_storage(
                s,
                &mut conn,
                access.folder.tenant_id,
                AssetValueInput {
                    value_type: &input.value_type,
                    string_value: rv.string_value.as_deref(),
                    bool_value: rv.bool_value,
                    int_value: rv.int_value,
                    cred_user: rv.credential_username.as_deref(),
                    cred_pass: rv.credential_password.as_deref(),
                    cred_store: rv.credential_store_id.or(input.credential_store_id),
                },
            )
            .await?;
            conn.query(
                "INSERT dbo.AssetValues (AssetId, RobotId, UserId, MachineId, Value, CredentialStoreId, IsDeleted, CreationTime)
                 VALUES (@P1, @P2, @P3, @P4, @P5, @P6, 0, GETUTCDATE());",
                &[
                    &id,
                    &rv.robot_id,
                    &rv.user_id,
                    &rv.machine_id,
                    &encoded.as_deref(),
                    &store_id,
                ],
            )
            .await
            .map_err(db_error)?;
        }
    }

    let account = access.folder.account_key.ok_or_else(ApiError::internal)?;
    enqueue(&mut conn,access.folder.tenant_id,access.partition(),"entity.updated",key,
        &json!({"entityKey":key,"name":input.name,"description":input.description,"entityType":"Asset",
            "scope":"Folder","searchState":"Indexed","source":"Orchestrator","folderKey":access.folder.key,
            "accountKey":account,"tenantKey":access.partition(),"tags":[],"dependencies":[]})).await?;
    commit(&mut conn).await?;
    Ok(StatusCode::OK)
}

pub async fn delete(s: &Services, h: &HeaderMap, id: i64) -> Result<StatusCode, ApiError> {
    let access = s.access(h, "OR.Assets.Write", "Assets.Delete").await?;
    let action = Share {
        asset_ids: BTreeSet::from([id]),
        to_add_folder_ids: BTreeSet::new(),
        to_remove_folder_ids: BTreeSet::from([access.folder.id]),
    };
    change_links(s, &access, &action, true).await
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct Share {
    asset_ids: BTreeSet<i64>,
    #[serde(default)]
    to_add_folder_ids: BTreeSet<i64>,
    #[serde(default)]
    to_remove_folder_ids: BTreeSet<i64>,
}

async fn check_targets(
    s: &Services,
    access: &Access,
    ids: &BTreeSet<i64>,
    permission: &str,
) -> Result<(), ApiError> {
    for id in ids {
        let folder = folder_context(&s.db, access.partition(), *id)
            .await?
            .ok_or_else(ApiError::missing)?;
        access.check(&s.db, folder.key, permission).await?;
    }
    Ok(())
}

async fn share(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let access = s
        .access(request.headers(), "OR.Assets.Write", "Assets.View")
        .await?;
    let input: Share = json_body(request).await?;
    if input.asset_ids.is_empty() {
        return Err(ApiError::bad("AssetIds is required."));
    }
    if !input
        .to_add_folder_ids
        .is_disjoint(&input.to_remove_folder_ids)
    {
        return Err(conflict("A folder cannot be both added and removed."));
    }
    check_targets(&s, &access, &input.to_add_folder_ids, "Assets.Create").await?;
    check_targets(&s, &access, &input.to_remove_folder_ids, "Assets.Delete").await?;
    change_links(&s, &access, &input, false).await
}

async fn change_links(
    s: &Services,
    access: &Access,
    input: &Share,
    direct_delete: bool,
) -> Result<StatusCode, ApiError> {
    let account = access.folder.account_key.ok_or_else(ApiError::internal)?;
    let mut conn = s.db.connect().await?;
    begin(&mut conn).await?;
    let result = conn
        .query(
            include_str!("assets/share.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &json!(input.asset_ids).to_string().as_str(),
                &json!(input.to_add_folder_ids).to_string().as_str(),
                &json!(input.to_remove_folder_ids).to_string().as_str(),
                &direct_delete,
            ],
        )
        .await
        .map_err(db_error)?
        .into_first_result()
        .await
        .map_err(db_error)?;
    for row in result {
        let action = row
            .get::<&str, _>("action")
            .ok_or_else(ApiError::internal)?;
        match action {
            "missing" => return Err(ApiError::missing()),
            "protected" => return Err(ApiError::bad("This asset is protected from removal.")),
            "conflict" => {
                return Err(conflict(
                    "The folder association is incompatible with this asset.",
                ));
            }
            "unsupported" => return Err(ApiError::unsupported()),
            "entity.linked" | "entity.unlinked" | "entity.deleted" => (),
            _ => return Err(ApiError::internal()),
        }
        let key = row
            .get::<Uuid, _>("assetKey")
            .ok_or_else(ApiError::internal)?;
        let data = if action == "entity.deleted" {
            json!({"entityKey":key,"accountKey":account})
        } else {
            json!({"EntityKey":key,"FolderKey":row.get::<Uuid,_>("folderKey").ok_or_else(ApiError::internal)?,
                "AccountKey":account,"EntityType":"Asset"})
        };
        enqueue(
            &mut conn,
            access.folder.tenant_id,
            access.partition(),
            action,
            key,
            &data,
        )
        .await?;
    }
    commit(&mut conn).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn resolve_robot_target(
    conn: &mut Connection,
    tenant_id: i32,
    robot_key: Option<&str>,
    robot_id_param: Option<i64>,
    fallback_machine_id: Option<i64>,
) -> Result<(Option<i64>, Option<i64>, Option<i64>), ApiError> {
    let mut robot_id = robot_id_param;
    let mut user_id = None;
    let mut machine_id = fallback_machine_id;
    if let Some(rk) = robot_key.map(str::trim).filter(|s| !s.is_empty())
        && let Ok(uuid) = Uuid::parse_str(rk)
        && let Ok(Some(row)) = conn
            .query(
                "SELECT TOP (1) Id, UserId, MachineId FROM dbo.Robots
                 WHERE TenantId = @P1 AND IsDeleted = 0 AND [Key] = @P2",
                &[&tenant_id, &uuid],
            )
            .await
            .map_err(db_error)?
            .into_row()
            .await
    {
        robot_id = row.get::<i64, _>("Id");
        user_id = row.get::<i64, _>("UserId");
        machine_id = row.get::<i64, _>("MachineId").or(machine_id);
    } else if let Some(rid) = robot_id
        && let Ok(Some(row)) = conn
            .query(
                "SELECT TOP (1) UserId, MachineId FROM dbo.Robots WHERE TenantId = @P1 AND Id = @P2 AND IsDeleted = 0",
                &[&tenant_id, &rid],
            )
            .await
            .map_err(db_error)?
            .into_row()
            .await
    {
        user_id = row.get::<i64, _>("UserId");
        machine_id = row.get::<i64, _>("MachineId").or(machine_id);
    }
    Ok((robot_id, user_id, machine_id))
}

struct RobotAssetQuery<'a> {
    tenant_id: i32,
    folder_id: i64,
    asset_name: &'a str,
    robot_key: Option<&'a str>,
    robot_id_param: Option<i64>,
    fallback_machine_id: Option<i64>,
    raw_query: Option<&'a str>,
}

async fn serve_robot_asset(
    s: &Services,
    q: RobotAssetQuery<'_>,
) -> Result<Response, ApiError> {
    let options = Options::parse(q.raw_query, true)?;
    let mut conn = s.db.connect().await?;
    let (robot_id, user_id, machine_id) = resolve_robot_target(
        &mut conn,
        q.tenant_id,
        q.robot_key,
        q.robot_id_param,
        q.fallback_machine_id,
    )
    .await?;
    let row = conn
        .query(
            "SELECT TOP (1)
                a.Id, a.Name, a.ValueScope, a.ValueType, a.Encrypted,
                CHOOSE(a.ValueType + 1, 'DBConnectionString', 'HttpConnectionString', 'Text', 'Bool', 'Integer', 'Credential', 'WindowsCredential', 'KeyValueList') AS ValueTypeName,
                v.Value, v.CredentialStoreId
             FROM dbo.AssetOrganizationUnits l
             JOIN dbo.Assets a ON a.Id = l.AssetId AND a.TenantId = l.TenantId AND a.IsDeleted = 0
             OUTER APPLY (
                SELECT TOP (1) av.Value, av.CredentialStoreId
                FROM dbo.AssetValues av
                WHERE av.AssetId = a.Id AND av.IsDeleted = 0
                  AND (
                    (a.ValueScope = 0 AND av.RobotId IS NULL AND av.UserId IS NULL AND av.MachineId IS NULL)
                    OR (a.ValueScope = 1 AND (
                        (@P4 IS NOT NULL AND av.RobotId = @P4)
                        OR (@P5 IS NOT NULL AND av.UserId = @P5 AND (av.MachineId = @P6 OR av.MachineId IS NULL))
                        OR (@P6 IS NOT NULL AND av.MachineId = @P6 AND av.UserId IS NULL)
                        OR (av.RobotId IS NULL AND av.UserId IS NULL AND av.MachineId IS NULL)
                    ))
                  )
                ORDER BY
                    CASE
                        WHEN @P4 IS NOT NULL AND av.RobotId = @P4 THEN 0
                        WHEN @P5 IS NOT NULL AND av.UserId = @P5 AND av.MachineId = @P6 THEN 1
                        WHEN @P5 IS NOT NULL AND av.UserId = @P5 THEN 2
                        WHEN @P6 IS NOT NULL AND av.MachineId = @P6 THEN 3
                        ELSE 4
                    END,
                    av.Id
             ) v
             WHERE l.TenantId = @P1 AND l.OrganizationUnitId = @P2 AND l.IsDeleted = 0 AND a.Name = @P3",
            &[&q.tenant_id, &q.folder_id, &q.asset_name, &robot_id, &user_id, &machine_id],
        )
        .await
        .map_err(db_error)?
        .into_row()
        .await
        .map_err(db_error)?
        .ok_or_else(ApiError::missing)?;

    let value_scope = row.get::<i32, _>("ValueScope").unwrap_or(-1);
    let value_type = row.get::<i32, _>("ValueType").unwrap_or(-1);
    let encrypted = row.get::<bool, _>("Encrypted").unwrap_or(false);
    if !matches!(value_scope, 0 | 1) || !matches!(value_type, 2..=5) {
        return Err(ApiError::unsupported());
    }
    let stored_raw = row.get::<&str, _>("Value");
    let store_id = row.get::<i64, _>("CredentialStoreId");

    let (string_val, bool_val, int_val, cred_user, cred_pass) = if value_type == 5 {
        let (u, enc_p) = parse_credential_json(stored_raw);
        let plain_p = if enc_p.is_empty() {
            String::new()
        } else {
            let key = s.encryption_key.as_ref().ok_or_else(ApiError::unsupported)?;
            crypto::unprotect_text(&enc_p, key)?
        };
        (String::new(), Some(false), 0, u, plain_p)
    } else {
        let plain = if encrypted {
            if let Some(cipher) = stored_raw.filter(|c| !c.is_empty()) {
                let key = s.encryption_key.as_ref().ok_or_else(ApiError::unsupported)?;
                Some(crypto::unprotect_text(cipher, key)?)
            } else {
                None
            }
        } else {
            stored_raw.map(str::to_owned)
        };
        let sv = if value_type == 2 {
            plain.clone().unwrap_or_default()
        } else {
            String::new()
        };
        let bv = if value_type == 3 {
            plain.as_deref().map(|v| v.trim().eq_ignore_ascii_case("true"))
        } else {
            Some(false)
        };
        let iv = if value_type == 4 {
            plain
                .as_deref()
                .and_then(|v| v.trim().parse::<i32>().ok())
                .unwrap_or(0)
        } else {
            0
        };
        (sv, bv, iv, String::new(), String::new())
    };

    let mut dto = json!({
        "Id": row.get::<i64, _>("Id"),
        "Name": row.get::<&str, _>("Name"),
        "ValueType": row.get::<&str, _>("ValueTypeName"),
        "StringValue": string_val,
        "BoolValue": bool_val,
        "IntValue": int_val,
        "CredentialUsername": cred_user,
        "CredentialPassword": cred_pass,
        "ExternalName": "",
        "CredentialStoreId": store_id,
        "KeyValueList": [],
    });
    if !options.select.is_empty()
        && let Some(fields) = dto.as_object_mut()
    {
        if options.select.iter().any(|f| !fields.contains_key(f)) {
            return Err(ApiError::bad("Unknown or unavailable property."));
        }
        fields.retain(|name, _| options.select.contains(name));
    }
    dto["@odata.context"] = format!(
        "{}/odata/$metadata#UiPath.Server.Configuration.OData.RobotAssetDto",
        s.base.trim_end_matches('/')
    )
    .into();
    Ok(crate::odata::response(StatusCode::OK, dto))
}

#[derive(Deserialize)]
struct RobotAssetByKeyRequest {
    #[serde(rename = "assetName", alias = "AssetName")]
    asset_name: String,
    #[serde(default, rename = "robotKey", alias = "RobotKey")]
    robot_key: Option<String>,
}

async fn robot_asset_by_key(
    State(s): State<App>,
    RawQuery(raw): RawQuery,
    request: Request,
) -> Result<Response, ApiError> {
    let access = match s
        .workflow_access(request.headers(), "OR.Assets.Write", &["Assets.View"])
        .await
    {
        Ok(a) => a,
        Err(e) if e.status_code() == StatusCode::FORBIDDEN => {
            s.workflow_access(request.headers(), "OR.Assets.Read", &["Assets.View"])
                .await?
        }
        Err(e) => return Err(e),
    };
    let body: RobotAssetByKeyRequest = json_body(request).await?;
    let name = body.asset_name.trim();
    if name.is_empty() || name.encode_utf16().count() > 256 {
        return Err(ApiError::bad("Invalid assetName."));
    }
    serve_robot_asset(
        &s,
        RobotAssetQuery {
            tenant_id: access.folder.tenant_id,
            folder_id: access.folder.id,
            asset_name: name,
            robot_key: body.robot_key.as_deref(),
            robot_id_param: None,
            fallback_machine_id: access.machine_id,
            raw_query: raw.as_deref(),
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetRobotAssetReq {
    #[serde(default, alias = "RobotKey")]
    robot_key: Option<String>,
    #[serde(default, alias = "RobotAsset")]
    robot_asset: Option<RobotAssetPayload>,
    #[serde(default, alias = "AssetName")]
    asset_name: Option<String>,
    #[serde(default, alias = "StringValue")]
    string_value: Option<String>,
    #[serde(default, alias = "BoolValue")]
    bool_value: Option<bool>,
    #[serde(default, alias = "IntValue")]
    int_value: Option<i32>,
    #[serde(default, alias = "CredentialUsername")]
    credential_username: Option<String>,
    #[serde(default, alias = "CredentialPassword")]
    credential_password: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RobotAssetPayload {
    #[serde(alias = "name")]
    name: String,
    #[serde(default, alias = "stringValue")]
    string_value: Option<String>,
    #[serde(default, alias = "boolValue")]
    bool_value: Option<bool>,
    #[serde(default, alias = "intValue")]
    int_value: Option<i32>,
    #[serde(default, alias = "credentialUsername")]
    credential_username: Option<String>,
    #[serde(default, alias = "credentialPassword")]
    credential_password: Option<String>,
    #[serde(default, alias = "credentialStoreId")]
    credential_store_id: Option<i64>,
}

async fn set_robot_asset_by_key(
    State(s): State<App>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let access = s
        .workflow_access(request.headers(), "OR.Assets.Write", &["Assets.Edit"])
        .await?;
    let input: SetRobotAssetReq = json_body(request).await?;
    let (name, sv, bv, iv, cu, cp, csid) = if let Some(pa) = input.robot_asset {
        (
            pa.name,
            pa.string_value,
            pa.bool_value,
            pa.int_value,
            pa.credential_username,
            pa.credential_password,
            pa.credential_store_id,
        )
    } else {
        (
            input
                .asset_name
                .ok_or_else(|| ApiError::bad("robotAsset or assetName is required."))?,
            input.string_value,
            input.bool_value,
            input.int_value,
            input.credential_username,
            input.credential_password,
            None,
        )
    };
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::bad("Asset Name is required."));
    }
    let mut conn = s.db.connect().await?;
    let (robot_id, user_id, machine_id) = resolve_robot_target(
        &mut conn,
        access.folder.tenant_id,
        input.robot_key.as_deref(),
        None,
        access.machine_id,
    )
    .await?;
    let row = conn
        .query(
            "SELECT TOP (1) a.Id, a.ValueScope, a.ValueType, a.Encrypted
             FROM dbo.AssetOrganizationUnits l
             JOIN dbo.Assets a ON a.Id = l.AssetId AND a.TenantId = l.TenantId AND a.IsDeleted = 0
             WHERE l.TenantId = @P1 AND l.OrganizationUnitId = @P2 AND l.IsDeleted = 0 AND a.Name = @P3",
            &[&access.folder.tenant_id, &access.folder.id, &name],
        )
        .await
        .map_err(db_error)?
        .into_row()
        .await
        .map_err(db_error)?
        .ok_or_else(ApiError::missing)?;
    let asset_id = row.get::<i64, _>("Id").ok_or_else(ApiError::internal)?;
    let value_scope = row.get::<i32, _>("ValueScope").unwrap_or(0);
    let value_type = row.get::<i32, _>("ValueType").unwrap_or(-1);
    let encrypted = row.get::<bool, _>("Encrypted").unwrap_or(false);
    let type_name = match value_type {
        2 => "Text",
        3 => "Bool",
        4 => "Integer",
        5 => "Credential",
        _ => return Err(ApiError::unsupported()),
    };
    let (new_val, store_id) = if value_type == 5 || encrypted {
        let (_, enc_val, sid) = resolve_asset_storage(
            &s,
            &mut conn,
            access.folder.tenant_id,
            AssetValueInput {
                value_type: type_name,
                string_value: sv.as_deref(),
                bool_value: bv,
                int_value: iv,
                cred_user: cu.as_deref(),
                cred_pass: cp.as_deref(),
                cred_store: csid,
            },
        )
        .await?;
        (enc_val, sid)
    } else {
        let (_, plain) = encode_plain_value(type_name, sv.as_deref(), bv, iv)?;
        (plain, None)
    };

    if value_scope == 0 {
        conn.query(
            "IF EXISTS (SELECT 1 FROM dbo.AssetValues WHERE AssetId = @P1 AND IsDeleted = 0 AND RobotId IS NULL AND UserId IS NULL AND MachineId IS NULL)
                 UPDATE dbo.AssetValues SET Value = @P2, CredentialStoreId = COALESCE(@P3, CredentialStoreId), LastModificationTime = GETUTCDATE()
                 WHERE AssetId = @P1 AND IsDeleted = 0 AND RobotId IS NULL AND UserId IS NULL AND MachineId IS NULL
             ELSE
                 INSERT dbo.AssetValues (AssetId, Value, CredentialStoreId, IsDeleted, CreationTime)
                 VALUES (@P1, @P2, @P3, 0, GETUTCDATE());",
            &[&asset_id, &new_val.as_deref(), &store_id],
        )
        .await
        .map_err(db_error)?;
    } else if robot_id.is_some() || user_id.is_some() || machine_id.is_some() {
        conn.query(
            "IF EXISTS (SELECT 1 FROM dbo.AssetValues WHERE AssetId = @P1 AND IsDeleted = 0
                        AND ((@P2 IS NOT NULL AND RobotId = @P2) OR (@P2 IS NULL AND @P3 IS NOT NULL AND UserId = @P3 AND (MachineId = @P4 OR @P4 IS NULL))))
                 UPDATE dbo.AssetValues SET Value = @P5, CredentialStoreId = COALESCE(@P6, CredentialStoreId), LastModificationTime = GETUTCDATE()
                 WHERE AssetId = @P1 AND IsDeleted = 0
                   AND ((@P2 IS NOT NULL AND RobotId = @P2) OR (@P2 IS NULL AND @P3 IS NOT NULL AND UserId = @P3 AND (MachineId = @P4 OR @P4 IS NULL)))
             ELSE
                 INSERT dbo.AssetValues (AssetId, RobotId, UserId, MachineId, Value, CredentialStoreId, IsDeleted, CreationTime)
                 VALUES (@P1, @P2, @P3, @P4, @P5, @P6, 0, GETUTCDATE());",
            &[
                &asset_id,
                &robot_id,
                &user_id,
                &machine_id,
                &new_val.as_deref(),
                &store_id,
            ],
        )
        .await
        .map_err(db_error)?;
    } else {
        return Err(ApiError::bad("Cannot resolve robot or user for PerRobot asset update."));
    }
    Ok(StatusCode::OK)
}

async fn get_assets_across_folders(
    State(s): State<App>,
    h: HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let options = Options::parse(query.as_deref(), false)?;
    let mut conn = s.db.connect().await?;
    let folder_rows = conn
        .query(
            "SELECT Id, [Key] FROM dbo.OrganizationUnits
             WHERE TenantId = @P1 AND IsDeleted = 0 AND IsActive = 1 AND ProvisionType = 1 AND [Type] <> 2
             ORDER BY Id",
            &[&a.tenant_id],
        )
        .await
        .map_err(db_error)?
        .into_first_result()
        .await
        .map_err(db_error)?;

    let mut folder_ids = Vec::new();
    for fr in folder_rows {
        let fid = fr.get::<i64, _>("Id").unwrap_or(0);
        let fkey = fr.get::<Uuid, _>("Key").ok_or_else(ApiError::internal)?;
        if has_folder_permission(
            &s.db,
            a.partition(),
            fkey,
            a.client_id.as_deref(),
            a.subject,
            "Assets.View",
        )
        .await?
        {
            folder_ids.push(fid);
        }
    }
    if folder_ids.is_empty() {
        return options.page(&s.base, "Assets", vec![], options.count.then_some(0), StatusCode::OK);
    }

    let mut seen = BTreeSet::new();
    let mut collected = Vec::new();
    let all_opts = Options::parse(None, false)?;
    for fid in folder_ids {
        let mut items = rows(&mut conn, a.tenant_id, fid, None, &all_opts).await?;
        hydrate_asset_items(&s, &mut conn, &mut items).await?;
        for mut item in items {
            if let Some(id) = item["Id"].as_i64()
                && seen.insert(id)
            {
                item["OrganizationUnitId"] = json!(fid);
                collected.push(item);
            }
        }
    }
    let total = collected.len() as i64;
    let start = usize::try_from(options.skip).unwrap_or(usize::MAX).min(collected.len());
    let len = usize::try_from(options.top)
        .unwrap_or(1000)
        .min(collected.len() - start);
    let page = collected.drain(start..start + len).collect();
    options.page(
        &s.base,
        "Assets",
        page,
        options.count.then_some(total),
        StatusCode::OK,
    )
}

fn parse_robot_asset_operation(op: &str) -> Option<(Option<i64>, String)> {
    let inner = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetRobotAssetByRobotId(")
        .or_else(|| op.strip_prefix("UiPath.Server.Configuration.OData.GetRobotAsset("))?
        .strip_suffix(')')?;
    let (before, after) = inner.split_once("assetName=")?;
    let robot_id = before
        .split("robotId=")
        .nth(1)
        .and_then(|v| v.trim().trim_end_matches(',').trim().parse::<i64>().ok());
    let quoted = after.trim().strip_prefix('\'')?.strip_suffix('\'')?;
    if quoted.is_empty() {
        return None;
    }
    Some((robot_id, quoted.replace("''", "'")))
}

async fn folders(
    State(s): State<App>,
    h: HeaderMap,
    Path(operation): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    if let Some((robot_id, asset_name)) = parse_robot_asset_operation(&operation) {
        let access = s.workflow_access(&h, "OR.Assets.Read", &["Assets.View"]).await?;
        return serve_robot_asset(
            &s,
            RobotAssetQuery {
                tenant_id: access.folder.tenant_id,
                folder_id: access.folder.id,
                asset_name: &asset_name,
                robot_key: None,
                robot_id_param: robot_id,
                fallback_machine_id: access.machine_id,
                raw_query: raw.as_deref(),
            },
        )
        .await;
    }
    let id = operation
        .strip_prefix("UiPath.Server.Configuration.OData.GetFoldersForAsset(id=")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or_else(ApiError::missing)?;
    let access = s.access(&h, "OR.Assets.Read", "Assets.View").await?;
    let mut conn = s.db.connect().await?;
    let rows=conn.query(
        "SELECT f.Id,f.[Key],f.DisplayName,f.FullyQualifiedName FROM dbo.AssetOrganizationUnits l
         JOIN dbo.Assets a ON a.Id=l.AssetId AND a.TenantId=l.TenantId AND a.IsDeleted=0
         JOIN dbo.OrganizationUnits f ON f.Id=l.OrganizationUnitId AND f.TenantId=l.TenantId AND f.IsDeleted=0 AND f.IsActive=1
         WHERE l.TenantId=@P1 AND l.AssetId=@P2 AND l.IsDeleted=0 AND EXISTS (
           SELECT 1 FROM dbo.AssetOrganizationUnits source WHERE source.TenantId=l.TenantId AND source.AssetId=l.AssetId
             AND source.OrganizationUnitId=@P3 AND source.IsDeleted=0) ORDER BY f.Id",
        &[&access.folder.tenant_id,&id,&access.folder.id]).await.map_err(db_error)?.into_first_result().await.map_err(db_error)?;
    if rows.is_empty() {
        return Err(ApiError::missing());
    }
    let total = rows.len();
    let mut visible = Vec::new();
    for row in rows {
        let key = row.get::<Uuid, _>(1).ok_or_else(ApiError::internal)?;
        if let Err(error) = access.check(&s.db, key, "Assets.View").await {
            let response = error.into_response();
            if response.status() == StatusCode::FORBIDDEN {
                continue;
            }
            return Ok(response);
        }
        visible.push(
            json!({"Id":row.get::<i64,_>(0),"DisplayName":row.get::<&str,_>(2),
            "FullyQualifiedName":row.get::<&str,_>(3)}),
        );
    }
    Ok(crate::odata::response(
        StatusCode::OK,
        json!({"AccessibleFolders":visible,"TotalFoldersCount":total}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchestrator_sql::Database;

    #[test]
    fn plain_asset_values_match_the_23_4_mapper() {
        for (kind, field, val, code, stored) in [
            ("Text", "StringValue", json!("Hà Nội"), 2, Some("Hà Nội")),
            ("Text", "StringValue", json!(""), 2, Some("")),
            ("Bool", "BoolValue", json!(true), 3, Some("True")),
            ("Bool", "BoolValue", json!(false), 3, Some("False")),
            ("Bool", "BoolValue", Value::Null, 3, None),
            ("Integer", "IntValue", json!(-3), 4, Some("-3")),
            ("Integer", "IntValue", Value::Null, 4, None),
        ] {
            let mut raw = json!({"Name":"sample","ValueScope":"Global","ValueType":kind});
            raw[field] = val;
            let asset: NewAsset = serde_json::from_value(raw).unwrap();
            let (actual_code, actual) = asset
                .encoded()
                .unwrap_or_else(|_| panic!("Unexpected validation error for {kind}"));
            assert_eq!(actual_code, code);
            assert_eq!(actual.as_deref(), stored);
        }
    }

    async fn link_sql(
        conn: &mut Connection,
        tenant: i32,
        source: i64,
        id: i64,
        add: &str,
        remove: &str,
        direct: bool,
    ) -> Result<Vec<String>, tiberius::error::Error> {
        let ids = json!([id]).to_string();
        let result = conn
            .query(
                include_str!("assets/share.sql"),
                &[&tenant, &source, &ids.as_str(), &add, &remove, &direct],
            )
            .await?
            .into_first_result()
            .await?;
        Ok(result
            .into_iter()
            .map(|r| r.get::<&str, _>("action").unwrap().to_string())
            .collect())
    }

    #[tokio::test]
    #[ignore = "requires ORCHESTRATOR_TEST_SQL and synthetic folders 1 and 2 in the owned schema-only clone"]
    async fn shared_asset_lifecycle_on_vendor_schema() -> Result<(), Box<dyn std::error::Error>> {
        let db = Database::from_env("ORCHESTRATOR_TEST_SQL")?;
        let mut conn = db.connect().await?;
        let marker=conn.simple_query("SELECT COUNT(*) FROM sys.extended_properties WHERE class=0 AND name='RustPortTestOwner'
            AND DB_NAME() LIKE N'Rust234Test[_]%'").await?.into_row().await?.unwrap();
        assert_eq!(marker.get::<i32, _>(0), Some(1));
        let folder = 1_i64;
        let partition = Uuid::parse_str("00000000-0000-4000-8000-000000000011")?;
        let context = folder_context(&db, partition, folder).await?.unwrap();
        let account = context.account_key.unwrap();
        let tenant = context.tenant_id;
        let key = Uuid::new_v4();
        let name = format!("AssetTest-{key}");
        conn.simple_query("BEGIN TRANSACTION")
            .await?
            .into_results()
            .await?;
        let row = conn
            .query(
                include_str!("assets/create.sql"),
                &[
                    &tenant,
                    &folder,
                    &key,
                    &name.as_str(),
                    &3_i32,
                    &"True",
                    &Option::<&str>::None,
                ],
            )
            .await?
            .into_row()
            .await?
            .unwrap();
        let id = row.get::<i64, _>("id").unwrap();
        let options = Options::parse(None, true).unwrap_or_else(|_| panic!("empty options"));
        let item = rows(&mut conn, tenant, folder, Some(id), &options)
            .await
            .unwrap_or_else(|_| panic!("asset read"))
            .pop()
            .unwrap();
        assert_eq!(item["BoolValue"], true);
        assert_eq!(item["Value"], "True");
        assert_eq!(item["FoldersCount"], 1);
        assert_eq!(item["Tags"], json!([]));
        assert!(
            rows(&mut conn, tenant, 2, Some(id), &options)
                .await
                .unwrap_or_else(|_| panic!("folder check"))
                .is_empty()
        );
        assert_eq!(
            link_sql(&mut conn, tenant, 1, id, "[2]", "[]", false).await?,
            vec!["entity.linked"]
        );
        assert!(
            link_sql(&mut conn, tenant, 1, id, "[2]", "[]", false)
                .await?
                .is_empty()
        );
        let renamed = format!("{name}-updated");
        for expected in ["entity.updated", "unchanged"] {
            let row = conn
                .query(
                    include_str!("assets/update.sql"),
                    &[
                        &tenant,
                        &2_i64,
                        &id,
                        &renamed.as_str(),
                        &3_i32,
                        &"False",
                        &"updated",
                    ],
                )
                .await?
                .into_row()
                .await?
                .unwrap();
            assert_eq!(row.get::<&str, _>("action"), Some(expected));
        }
        for f in [1, 2] {
            let job = rows(&mut conn, tenant, f, Some(id), &options)
                .await
                .unwrap_or_else(|_| panic!("linked read"))
                .pop()
                .unwrap();
            assert_eq!(job["BoolValue"], false);
            assert_eq!(job["Name"], renamed);
            assert_eq!(job["FoldersCount"], 2);
        }
        conn.execute("UPDATE dbo.Assets SET Encrypted=1 WHERE Id=@P1", &[&id])
            .await?;
        let redacted = rows(&mut conn, tenant, 2, Some(id), &options)
            .await
            .unwrap_or_else(|_| panic!("redacted read"))
            .pop()
            .unwrap();
        assert!(redacted["Value"].is_null());
        let row = conn
            .query(
                include_str!("assets/update.sql"),
                &[
                    &tenant,
                    &1_i64,
                    &id,
                    &renamed.as_str(),
                    &3_i32,
                    &"True",
                    &"updated",
                ],
            )
            .await?
            .into_row()
            .await?
            .unwrap();
        assert_eq!(row.get::<&str, _>("action"), Some("unsupported"));
        conn.execute("UPDATE dbo.Assets SET Encrypted=0 WHERE Id=@P1", &[&id])
            .await?;
        assert_eq!(
            link_sql(&mut conn, tenant, 2, id, "[]", "[2]", true).await?,
            vec!["entity.unlinked"]
        );
        assert_eq!(
            link_sql(&mut conn, tenant, 1, id, "[]", "[1]", true).await?,
            vec!["entity.deleted"]
        );
        assert!(
            rows(&mut conn, tenant, 1, Some(id), &options)
                .await
                .unwrap_or_else(|_| panic!("deleted read"))
                .is_empty()
        );
        enqueue(
            &mut conn,
            tenant,
            partition,
            "entity.deleted",
            key,
            &json!({"entityKey":key,"accountKey":account}),
        )
        .await
        .unwrap_or_else(|_| panic!("outbox enqueue"));
        conn.simple_query("ROLLBACK TRANSACTION")
            .await?
            .into_results()
            .await?;
        let row = conn
            .query(
                "SELECT (SELECT COUNT(*) FROM dbo.Assets WHERE [Key]=@P1)
           + (SELECT COUNT(*) FROM dbo.Ledger WHERE EntityId=CONVERT(nvarchar(36),@P1))",
                &[&key],
            )
            .await?
            .into_row()
            .await?
            .unwrap();
        assert_eq!(row.get::<i32, _>(0), Some(0));
        Ok(())
    }
}
