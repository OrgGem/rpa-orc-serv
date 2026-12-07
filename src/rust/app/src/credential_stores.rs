//! `/odata/CredentialStores` management and `DatabaseSecureStore` resolution against 23.4 schema.

use crate::{
    access::{ApiError, json_body},
    odata::{self, Options},
    service::{App, Services, entity_id},
};
use axum::{
    Router,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get as get_route, post},
};
use orchestrator_sql::Connection;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/CredentialStores", get_route(list).post(create))
        .route("/odata/CredentialStores/{operation}", get_route(store_op))
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.SetDefaultStoreForResourceType",
            post(set_default_store),
        )
}

pub fn resource_type_name(rt: i32) -> &'static str {
    match rt {
        0 => "AssetCredential",
        1 => "RobotCredential",
        2 => "BucketCredential",
        3 => "Secrets",
        _ => "AssetCredential",
    }
}

pub fn parse_resource_type(raw: &str) -> Result<i32, ApiError> {
    match raw.trim().trim_matches('\'') {
        "AssetCredential" | "0" => Ok(0),
        "RobotCredential" | "1" => Ok(1),
        "BucketCredential" | "2" => Ok(2),
        "Secrets" | "3" => Ok(3),
        _ => Err(ApiError::bad("Unsupported ResourceType.")),
    }
}

/// Ensure the built-in `"Orchestrator Database"` CredentialStore and its defaults exist for `tenant_id`.
pub async fn ensure_default_store(conn: &mut Connection, tenant_id: i32) -> Result<i64, ApiError> {
    let row = conn
        .query(
            "SET NOCOUNT ON;
             DECLARE @storeId bigint, @now datetime = GETUTCDATE();
             SELECT TOP (1) @storeId = Id FROM dbo.CredentialStores
             WHERE TenantId = @P1 AND IsDeleted = 0 AND [Type] = N'Database'
             ORDER BY Id;
             IF @storeId IS NULL
             BEGIN
                 INSERT dbo.CredentialStores (TenantId, Name, [Type], AdditionalConfiguration, AdditionalConfigurationFormat, IsDeleted, CreationTime)
                 VALUES (@P1, N'Orchestrator Database', N'Database', NULL, 0, 0, @now);
                 SET @storeId = CONVERT(bigint, SCOPE_IDENTITY());
             END;
             DECLARE @rt int = 0;
             WHILE @rt <= 3
             BEGIN
                 IF NOT EXISTS (SELECT 1 FROM dbo.DefaultCredentialStores WHERE TenantId = @P1 AND ResourceType = @rt AND IsDeleted = 0)
                     INSERT dbo.DefaultCredentialStores (TenantId, ResourceType, CredentialStoreId, IsDeleted, CreationTime)
                     VALUES (@P1, @rt, @storeId, 0, @now);
                 SET @rt = @rt + 1;
             END;
             SELECT COALESCE(
                 (SELECT TOP (1) CredentialStoreId FROM dbo.DefaultCredentialStores WHERE TenantId = @P1 AND ResourceType = 0 AND IsDeleted = 0),
                 @storeId
             ) AS StoreId;",
            &[&tenant_id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    row.get::<i64, _>("StoreId").ok_or_else(ApiError::internal)
}

async fn query_stores(conn: &mut Connection, tenant_id: i32, id: Option<i64>) -> Result<Vec<Value>, ApiError> {
    let _ = ensure_default_store(conn, tenant_id).await?;
    let rows = conn
        .query(
            "SELECT cs.Id, cs.Name, cs.[Type], cs.AdditionalConfiguration, cs.ProxyId,
                    JSON_QUERY(COALESCE((
                        SELECT d.ResourceType, cs.Id
                        FROM dbo.DefaultCredentialStores d
                        WHERE d.TenantId = cs.TenantId AND d.CredentialStoreId = cs.Id AND d.IsDeleted = 0
                        ORDER BY d.ResourceType FOR JSON PATH
                    ), '[]')) AS DefaultsJson
             FROM dbo.CredentialStores cs
             WHERE cs.TenantId = @P1 AND cs.IsDeleted = 0 AND (@P2 IS NULL OR cs.Id = @P2)
             ORDER BY cs.Id",
            &[&tenant_id, &id],
        )
        .await?
        .into_first_result()
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let defaults: Vec<Value> = serde_json::from_str(r.get::<&str, _>("DefaultsJson").unwrap_or("[]")).unwrap_or_default();
        let mapped_defaults: Vec<Value> = defaults
            .into_iter()
            .filter_map(|d| {
                let rt = i32::try_from(d["ResourceType"].as_i64()?).ok()?;
                Some(json!({ "ResourceType": resource_type_name(rt), "Id": d["Id"] }))
            })
            .collect();
        out.push(json!({
            "Id": r.get::<i64, _>("Id"),
            "Name": r.get::<&str, _>("Name").unwrap_or(""),
            "Type": r.get::<&str, _>("Type").unwrap_or("Database"),
            "AdditionalConfiguration": r.get::<&str, _>("AdditionalConfiguration"),
            "Details": r.get::<&str, _>("AdditionalConfiguration"),
            "HostName": Value::Null,
            "ProxyId": r.get::<i64, _>("ProxyId"),
            "DefaultCredentialStores": mapped_defaults,
        }));
    }
    Ok(out)
}

async fn list(State(s): State<App>, h: HeaderMap, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(&h, "OR.Assets.Read", &["CredentialStores.View", "Assets.View"])
        .await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let mut all = query_stores(&mut db, a.tenant_id, None).await?;
    let total = all.len() as i64;
    let start = usize::try_from(opts.skip).unwrap_or(usize::MAX).min(all.len());
    let len = usize::try_from(opts.top).unwrap_or(1000).min(all.len() - start);
    let page = all.drain(start..start + len).collect();
    opts.page(&s.base, "CredentialStores", page, opts.count.then_some(total), StatusCode::OK)
}

pub async fn get(s: &Services, h: &HeaderMap, id: i64, query: Option<&str>) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(h, "OR.Assets.Read", &["CredentialStores.View", "Assets.View"])
        .await?;
    let opts = Options::parse(query, true)?;
    let mut db = s.db.connect().await?;
    let item = query_stores(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    opts.item(&s.base, "CredentialStores", item)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CredentialStoreInput {
    name: String,
    #[serde(rename = "Type")]
    store_type: Option<String>,
    additional_configuration: Option<String>,
    proxy_id: Option<i64>,
}

async fn create(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Assets.Write", &["CredentialStores.Create"])
        .await?;
    let input: CredentialStoreInput = json_body(request).await?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 256 {
        return Err(ApiError::bad("Name is required."));
    }
    let stype = input.store_type.as_deref().unwrap_or("Database");
    if stype != "Database" {
        return Err(ApiError::bad("Only Database credential stores are supported in native mode."));
    }
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             IF EXISTS (SELECT 1 FROM dbo.CredentialStores WHERE TenantId = @P1 AND Name = @P2 AND IsDeleted = 0)
                 THROW 50401, 'Credential store name already exists.', 1;
             INSERT dbo.CredentialStores (TenantId, Name, [Type], AdditionalConfiguration, AdditionalConfigurationFormat, ProxyId, IsDeleted, CreationTime)
             VALUES (@P1, @P2, @P3, @P4, 0, @P5, 0, GETUTCDATE());
             SELECT CONVERT(bigint, SCOPE_IDENTITY()) AS Id;",
            &[&a.tenant_id, &name, &stype, &input.additional_configuration.as_deref(), &input.proxy_id],
        )
        .await
        .map_err(|e| {
            if let orchestrator_sql::tiberius::error::Error::Server(ref srv) = e
                && srv.code() == 50401
            {
                return ApiError::new(StatusCode::CONFLICT, "Credential store name already exists.");
            }
            ApiError::from(e)
        })?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    let id = row.get::<i64, _>("Id").ok_or_else(ApiError::internal)?;
    let item = query_stores(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::internal)?;
    let mut reply = Options::parse(None, true)?.item(&s.base, "CredentialStores", item)?;
    *reply.status_mut() = StatusCode::CREATED;
    Ok(reply)
}

pub async fn put(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(request.headers(), "OR.Assets.Write", &["CredentialStores.Edit"])
        .await?;
    let input: CredentialStoreInput = json_body(request).await?;
    let mut db = s.db.connect().await?;
    let res = db
        .execute(
            "UPDATE dbo.CredentialStores
             SET Name = @P3, AdditionalConfiguration = @P4, ProxyId = @P5, LastModificationTime = GETUTCDATE()
             WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0;",
            &[&a.tenant_id, &id, &input.name.trim(), &input.additional_configuration.as_deref(), &input.proxy_id],
        )
        .await?;
    if res.rows_affected().first().copied().unwrap_or(0) == 0 {
        return Err(ApiError::missing());
    }
    let item = query_stores(&mut db, a.tenant_id, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    Options::parse(None, true)?.item(&s.base, "CredentialStores", item)
}

pub async fn delete(s: &Services, h: &HeaderMap, id: i64) -> Result<StatusCode, ApiError> {
    let a = s
        .tenant_access(h, "OR.Assets.Write", &["CredentialStores.Delete"])
        .await?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SET NOCOUNT ON;
             IF NOT EXISTS (SELECT 1 FROM dbo.CredentialStores WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0)
             BEGIN SELECT 'missing' AS s; RETURN; END;
             IF EXISTS (SELECT 1 FROM dbo.DefaultCredentialStores WHERE CredentialStoreId = @P2 AND TenantId = @P1 AND IsDeleted = 0)
                 OR EXISTS (SELECT 1 FROM dbo.AssetValues WHERE CredentialStoreId = @P2 AND IsDeleted = 0)
             BEGIN SELECT 'in_use' AS s; RETURN; END;
             UPDATE dbo.CredentialStores SET IsDeleted = 1, DeletionTime = GETUTCDATE() WHERE Id = @P2 AND TenantId = @P1;
             SELECT 'ok' AS s;",
            &[&a.tenant_id, &id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    match row.get::<&str, _>("s") {
        Some("missing") => Err(ApiError::missing()),
        Some("in_use") => Err(ApiError::new(StatusCode::CONFLICT, "Credential store is currently in use.")),
        Some("ok") => Ok(StatusCode::NO_CONTENT),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetDefaultReq {
    #[serde(alias = "ResourceType")]
    resource_type: String,
}

async fn set_default_store(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let id = entity_id(&key, "CredentialStores").ok_or_else(ApiError::missing)?;
    let a = s
        .tenant_access(request.headers(), "OR.Assets.Write", &["CredentialStores.Edit"])
        .await?;
    let input: SetDefaultReq = json_body(request).await?;
    let rt = parse_resource_type(&input.resource_type)?;
    let mut db = s.db.connect().await?;
    let exists = db
        .query(
            "SELECT 1 FROM dbo.CredentialStores WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0",
            &[&a.tenant_id, &id],
        )
        .await?
        .into_row()
        .await?
        .is_some();
    if !exists {
        return Err(ApiError::missing());
    }
    db.query(
        "IF EXISTS (SELECT 1 FROM dbo.DefaultCredentialStores WHERE TenantId = @P1 AND ResourceType = @P2 AND IsDeleted = 0)
             UPDATE dbo.DefaultCredentialStores SET CredentialStoreId = @P3, LastModificationTime = GETUTCDATE() WHERE TenantId = @P1 AND ResourceType = @P2 AND IsDeleted = 0
         ELSE
             INSERT dbo.DefaultCredentialStores (TenantId, ResourceType, CredentialStoreId, IsDeleted, CreationTime) VALUES (@P1, @P2, @P3, 0, GETUTCDATE());",
        &[&a.tenant_id, &rt, &id],
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn store_op(State(s): State<App>, h: HeaderMap, Path(op): Path<String>) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(&h, "OR.Assets.Read", &["CredentialStores.View", "Assets.View"])
        .await?;
    if op == "UiPath.Server.Configuration.OData.GetAvailableCredentialStoreTypes" {
        return Ok(odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#Collection(Edm.String)", s.base.trim_end_matches('/')),
                "value": ["Database"],
            }),
        ));
    }
    if let Some(raw_rt) = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetDefaultStoreForResourceType(resourceType=")
        .and_then(|v| v.strip_suffix(')'))
    {
        let rt = parse_resource_type(raw_rt)?;
        let mut db = s.db.connect().await?;
        let default_id = ensure_default_store(&mut db, a.tenant_id).await?;
        let row = db
            .query(
                "SELECT TOP (1) CredentialStoreId FROM dbo.DefaultCredentialStores
                 WHERE TenantId = @P1 AND ResourceType = @P2 AND IsDeleted = 0",
                &[&a.tenant_id, &rt],
            )
            .await?
            .into_row()
            .await?;
        let sid = row.and_then(|r| r.get::<i64, _>(0)).unwrap_or(default_id);
        return Ok(odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#UiPath.Server.Configuration.OData.DefaultCredentialStoreDto", s.base.trim_end_matches('/')),
                "ResourceType": resource_type_name(rt),
                "Id": sid,
            }),
        ));
    }
    if let Some(inner) = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetResourcesForCredentialStoreTypes(")
        .or_else(|| op.strip_prefix("UiPath.Server.Configuration.OData.GetResourcesForCredentialsProxyResourceTypes("))
        .and_then(|v| v.strip_suffix(')'))
    {
        let _ = inner;
        return Ok(odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#Collection(Edm.String)", s.base.trim_end_matches('/')),
                "value": [],
            }),
        ));
    }
    Err(ApiError::missing())
}
