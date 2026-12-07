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
    access::{Access, ApiError, json_body},
    delivery::enqueue,
    odata::Options,
    service::{App, Services},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Assets", get_route(list).post(create))
        .route(
            "/odata/Assets/UiPath.Server.Configuration.OData.GetFiltered",
            get_route(list),
        )
        .route(
            "/odata/Assets/UiPath.Server.Configuration.OData.ShareToFolders",
            post(share),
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

async fn list(
    State(s): State<App>,
    h: HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let access = s.access(&h, "OR.Assets.Read", "Assets.View").await?;
    let options = Options::parse(query.as_deref(), false)?;
    let mut conn = s.db.connect().await?;
    let items = rows(
        &mut conn,
        access.folder.tenant_id,
        access.folder.id,
        None,
        &options,
    )
    .await?;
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
    let access = s.access(h, "OR.Assets.Read", "Assets.View").await?;
    let options = Options::parse(query, true)?;
    let mut conn = s.db.connect().await?;
    let asset = rows(
        &mut conn,
        access.folder.tenant_id,
        access.folder.id,
        Some(id),
        &options,
    )
    .await?
    .pop()
    .ok_or_else(ApiError::missing)?;
    options.item(&s.base, "Assets", asset)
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
    description: Option<String>,
    #[serde(flatten)]
    other: serde_json::Map<String, Value>,
}

impl NewAsset {
    fn encoded(&self) -> Result<(i32, Option<String>), ApiError> {
        if self.value_scope != "Global" {
            return Err(ApiError::unsupported());
        }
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
        for (key, value) in &self.other {
            let default = match key.as_str() {
                "RobotValues" | "UserValues" | "Tags" | "KeyValueList" => {
                    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
                }
                "HasDefaultValue" => value.is_boolean() || value.is_null(),
                "CanBeDeleted" => value.is_boolean(),
                "Value" | "CredentialStoreId" | "CredentialUsername" | "CredentialPassword"
                | "ExternalName" => {
                    value.is_null()
                        || value.as_str() == Some("")
                        || (key == "Value" && value.is_string())
                }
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
            if !default {
                return Err(ApiError::unsupported());
            }
        }
        match self.value_type.as_str() {
            "Text" => {
                let text = self
                    .string_value
                    .as_deref()
                    .ok_or_else(|| ApiError::bad("A text asset requires StringValue."))?;
                if text.encode_utf16().count() > 1_000_000 {
                    return Err(ApiError::bad("StringValue exceeds 1000000 characters."));
                }
                Ok((2, Some(text.to_string())))
            }
            "Bool" => Ok((
                3,
                self.bool_value
                    .map(|v| if v { "True" } else { "False" }.to_string()),
            )),
            "Integer" => Ok((4, self.int_value.map(|v| v.to_string()))),
            _ => Err(ApiError::unsupported()),
        }
    }
}

async fn create(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let access = s
        .access(request.headers(), "OR.Assets.Write", "Assets.Create")
        .await?;
    if s.asset_encryption_enabled {
        return Err(ApiError::unsupported());
    }
    let input: NewAsset = json_body(request).await?;
    let (kind, value) = input.encoded()?;
    let account = access.folder.account_key.ok_or_else(ApiError::internal)?;
    let key = Uuid::new_v4();
    let mut conn = s.db.connect().await?;
    begin(&mut conn).await?;
    // Each exit before COMMIT drops this connection, rolling back the mutation and its outbox entries.
    let row = conn
        .query(
            include_str!("assets/create.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &key,
                &input.name.as_str(),
                &kind,
                &value.as_deref(),
                &input.description.as_deref(),
            ],
        )
        .await
        .map_err(db_error)?
        .into_row()
        .await
        .map_err(db_error)?
        .ok_or_else(ApiError::internal)?;
    let id = row.get::<i64, _>("id").ok_or_else(ApiError::internal)?;
    enqueue(&mut conn,access.folder.tenant_id,access.partition(),"entity.created",key,
        &json!({"entityKey":key,"name":input.name,"description":input.description,"entityType":"Asset",
            "scope":"Folder","searchState":"Indexed","source":"Orchestrator","folderKey":access.folder.key,
            "accountKey":account,"tenantKey":access.partition(),"tags":[],"dependencies":[]})).await?;
    let options = Options::parse(None, true)?;
    let asset = rows(
        &mut conn,
        access.folder.tenant_id,
        access.folder.id,
        Some(id),
        &options,
    )
    .await?
    .pop()
    .ok_or_else(ApiError::internal)?;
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
    if s.asset_encryption_enabled {
        return Err(ApiError::unsupported());
    }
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
    let (kind, value) = input.encoded()?;
    let mut conn = s.db.connect().await?;
    begin(&mut conn).await?;
    let row = conn
        .query(
            include_str!("assets/update.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &id,
                &input.name.as_str(),
                &kind,
                &value.as_deref(),
                &input.description.as_deref(),
            ],
        )
        .await
        .map_err(db_error)?
        .into_row()
        .await
        .map_err(db_error)?
        .ok_or_else(ApiError::internal)?;
    match row.get::<&str, _>("action") {
        Some("missing") => return Err(ApiError::missing()),
        Some("unsupported") => return Err(ApiError::unsupported()),
        Some("protected") => {
            return Err(ApiError::bad("This asset is protected from modification."));
        }
        Some("unchanged") => (),
        Some("entity.updated") => {
            let key = row
                .get::<Uuid, _>("assetKey")
                .ok_or_else(ApiError::internal)?;
            let account = access.folder.account_key.ok_or_else(ApiError::internal)?;
            enqueue(&mut conn,access.folder.tenant_id,access.partition(),"entity.updated",key,
                &json!({"entityKey":key,"name":input.name,"description":input.description,"entityType":"Asset",
                    "scope":"Folder","searchState":"Indexed","source":"Orchestrator","folderKey":access.folder.key,
                    "accountKey":account,"tenantKey":access.partition(),"tags":[],"dependencies":[]})).await?;
        }
        _ => return Err(ApiError::internal()),
    }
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

async fn folders(
    State(s): State<App>,
    h: HeaderMap,
    Path(operation): Path<String>,
) -> Result<Response, ApiError> {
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
