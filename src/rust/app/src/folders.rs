//! `/odata/Folders` hierarchy/permissions management and `/api/FoldersNavigation/*` UI navigation endpoints.

use crate::{
    access::{ApiError, TenantAccess, json_body},
    odata::{self, Options, string_literal},
    service::{App, Services, entity_id},
};
use axum::{
    Json, Router,
    extract::{Path, Query, RawQuery, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get as get_route, post, put as put_route},
};
use orchestrator_sql::{Connection, has_folder_permission, has_tenant_permission};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Folders", get_route(list).post(create))
        .route(
            "/odata/Folders/UiPath.Server.Configuration.OData.AssignUsers",
            post(assign_users),
        )
        .route("/odata/Folders/{operation}", get_route(folders_get_op))
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.MoveFolder",
            put_route(move_folder),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.RemoveUserFromFolder",
            post(remove_user_from_folder),
        )
        .route(
            "/api/FoldersNavigation/GetFoldersForCurrentUser",
            get_route(nav_get_folders),
        )
        .route(
            "/api/FoldersNavigation/GetAllFoldersForCurrentUser",
            get_route(nav_get_all_folders),
        )
        .route(
            "/api/FoldersNavigation/GetFolderNavigationContextForCurrentUser",
            get_route(nav_get_context),
        )
        .route(
            "/api/FoldersNavigation/GetAllRolesForUser",
            get_route(nav_get_all_roles),
        )
}

fn folder_row_to_json(r: &orchestrator_sql::tiberius::Row, selectable: Option<bool>) -> Value {
    let ftype = match r.get::<i32, _>("Type").unwrap_or(0) {
        1 => "PersonalWorkspace",
        2 => "Virtual",
        _ => "Standard",
    };
    let provision = match r.get::<i32, _>("ProvisionType").unwrap_or(1) {
        0 => "Classic",
        _ => "Modern",
    };
    let perm_model = match r.get::<i32, _>("PermissionModel").unwrap_or(1) {
        0 => "InheritFromTenant",
        _ => "FineGrained",
    };
    let code = r.get::<&str, _>("Code").unwrap_or("");
    let level = code.split('.').count();
    let has_children = r.get::<bool, _>("HasChildren").unwrap_or(false);
    let mut obj = json!({
        "Id": r.get::<i64, _>("Id"),
        "Key": r.get::<Uuid, _>("Key"),
        "DisplayName": r.get::<&str, _>("DisplayName").unwrap_or(""),
        "FullyQualifiedName": r.get::<&str, _>("FullyQualifiedName").unwrap_or(""),
        "Description": r.get::<&str, _>("Description"),
        "IsPersonal": r.get::<i32, _>("Type").unwrap_or(0) == 1,
        "ProvisionType": provision,
        "PermissionModel": perm_model,
        "ParentId": r.get::<i64, _>("ParentId"),
        "ParentKey": r.get::<Uuid, _>("ParentKey"),
        "FeedType": "Processes",
        "FolderType": ftype,
        "HasChildren": has_children,
        "Level": level,
    });
    if let Some(sel) = selectable {
        obj["IsSelectable"] = Value::Bool(sel);
    }
    obj
}

async fn query_folders(conn: &mut Connection, tenant_id: i32, id: Option<i64>, key: Option<Uuid>) -> Result<Vec<Value>, ApiError> {
    let rows = conn
        .query(
            "SELECT f.Id, f.[Key], f.DisplayName, f.FullyQualifiedName, f.Description,
                    f.ProvisionType, f.PermissionModel, f.ParentId, f.ParentKey, f.[Type], f.Code,
                    CONVERT(bit, CASE WHEN EXISTS (
                        SELECT 1 FROM dbo.OrganizationUnits ch
                        WHERE ch.TenantId = f.TenantId AND ch.ParentId = f.Id AND ch.IsDeleted = 0 AND ch.IsActive = 1
                    ) THEN 1 ELSE 0 END) AS HasChildren
             FROM dbo.OrganizationUnits f
             WHERE f.TenantId = @P1 AND f.IsDeleted = 0 AND f.IsActive = 1 AND f.[Type] <> 2
               AND (@P2 IS NULL OR f.Id = @P2)
               AND (@P3 IS NULL OR f.[Key] = @P3)
             ORDER BY f.FullyQualifiedName, f.Id",
            &[&tenant_id, &id, &key],
        )
        .await?
        .into_first_result()
        .await?;
    Ok(rows.iter().map(|r| folder_row_to_json(r, None)).collect())
}

async fn list(State(s): State<App>, h: HeaderMap, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let a = s
        .tenant_access(&h, "OR.Folders.Read", &["Units.View", "SubFolders.View", "Folders.View"])
        .await?;
    let opts = Options::parse(q.as_deref(), false)?;
    let mut db = s.db.connect().await?;
    let mut all = query_folders(&mut db, a.tenant_id, None, None).await?;
    let total = all.len() as i64;
    let start = usize::try_from(opts.skip).unwrap_or(usize::MAX).min(all.len());
    let len = usize::try_from(opts.top).unwrap_or(1000).min(all.len() - start);
    let page = all.drain(start..start + len).collect();
    opts.page(&s.base, "Folders", page, opts.count.then_some(total), StatusCode::OK)
}

pub async fn get(s: &Services, h: &HeaderMap, id: i64, query: Option<&str>) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, h).await?;
    let opts = Options::parse(query, true)?;
    let mut db = s.db.connect().await?;
    let item = query_folders(&mut db, a.tenant_id, Some(id), None)
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    let fkey = item["Key"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(ApiError::internal)?;
    let has_tenant = has_tenant_permission(
        &s.db,
        a.partition(),
        a.client_id.as_deref(),
        a.subject,
        "Units.View",
    )
    .await?
    .is_some();
    if !has_tenant
        && !has_folder_permission(
            &s.db,
            a.partition(),
            fkey,
            a.client_id.as_deref(),
            a.subject,
            "SubFolders.View",
        )
        .await?
    {
        return Err(ApiError::forbidden());
    }
    opts.item(&s.base, "Folders", item)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NewFolder {
    display_name: String,
    description: Option<String>,
    parent_id: Option<i64>,
    provision_type: Option<String>,
    permission_model: Option<String>,
}

async fn authorize_folder_mutation(
    s: &Services,
    h: &HeaderMap,
    tenant_perm: &str,
    folder_id: Option<i64>,
    folder_perm: &str,
) -> Result<TenantAccess, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, h).await?;
    if has_tenant_permission(
        &s.db,
        a.partition(),
        a.client_id.as_deref(),
        a.subject,
        tenant_perm,
    )
    .await?
    .is_some()
    {
        return Ok(a);
    }
    if let Some(fid) = folder_id
        && let Some(folder) = orchestrator_sql::folder_context(&s.db, a.partition(), fid).await?
        && has_folder_permission(
            &s.db,
            a.partition(),
            folder.key,
            a.client_id.as_deref(),
            a.subject,
            folder_perm,
        )
        .await?
    {
        return Ok(a);
    }
    Err(ApiError::forbidden())
}

async fn create(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let headers = request.headers().clone();
    let input: NewFolder = json_body(request).await?;
    let name = input.display_name.trim();
    if name.is_empty() || name.contains('/') || name.len() > 128 {
        return Err(ApiError::bad("Invalid folder DisplayName."));
    }
    let a = if let Some(pid) = input.parent_id {
        authorize_folder_mutation(&s, &headers, "Units.Create", Some(pid), "SubFolders.Create").await?
    } else {
        s.tenant_access(&headers, "OR.Folders.Write", &["Units.Create"]).await?
    };
    let provision = match input.provision_type.as_deref() {
        Some("Classic") => 0,
        _ => 1,
    };
    let perm_model = match input.permission_model.as_deref() {
        Some("InheritFromTenant") => 0,
        _ => 1,
    };
    let key = Uuid::new_v4();
    let mut db = s.db.connect().await?;
    // Allocate a unique dotted 10-digit code preserving UiPath's 0000000001.0000000002 tree encoding.
    let (parent_code, parent_fqn, parent_key) = if let Some(pid) = input.parent_id {
        let prow = db
            .query(
                "SELECT Code, FullyQualifiedName, [Key] FROM dbo.OrganizationUnits
                 WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0 AND IsActive = 1",
                &[&a.tenant_id, &pid],
            )
            .await?
            .into_row()
            .await?
            .ok_or_else(ApiError::missing)?;
        (
            Some(prow.get::<&str, _>("Code").unwrap_or("").to_owned()),
            Some(prow.get::<&str, _>("FullyQualifiedName").unwrap_or("").to_owned()),
            prow.get::<Uuid, _>("Key"),
        )
    } else {
        (None, None, None)
    };
    let sib_rows = db
        .query(
            "SELECT Code FROM dbo.OrganizationUnits WHERE TenantId = @P1 AND IsDeleted = 0
             AND ((@P2 IS NULL AND ParentId IS NULL) OR ParentId = @P2)",
            &[&a.tenant_id, &input.parent_id],
        )
        .await?
        .into_first_result()
        .await?;
    let mut max_seg: u64 = 0;
    for r in sib_rows {
        if let Some(code) = r.get::<&str, _>(0)
            && let Some(last) = code.rsplit('.').next()
            && let Ok(n) = last.parse::<u64>()
        {
            max_seg = max_seg.max(n);
        }
    }
    let seg = format!("{:010}", max_seg + 1);
    let code = match &parent_code {
        Some(pc) => format!("{pc}.{seg}"),
        None => seg,
    };
    let fqn = match &parent_fqn {
        Some(pf) => format!("{pf}/{name}"),
        None => name.to_owned(),
    };

    let row = db
        .query(
            "SET NOCOUNT ON;
             IF EXISTS (SELECT 1 FROM dbo.OrganizationUnits WHERE TenantId = @P1 AND FullyQualifiedName = @P6 AND IsDeleted = 0)
                 THROW 50301, 'A folder with this name already exists.', 1;
             INSERT dbo.OrganizationUnits (
                 TenantId, ParentId, Code, DisplayName, IsDeleted, CreationTime,
                 ProvisionType, PermissionModel, Description, FullyQualifiedName,
                 Discriminator, [Type], IsActive, [Key], ParentKey
             ) VALUES (
                 @P1, @P2, @P3, @P4, 0, GETUTCDATE(),
                 @P7, @P8, @P5, @P6,
                 N'OrganizationUnit', 0, 1, @P9, @P10
             );
             SELECT CONVERT(bigint, SCOPE_IDENTITY()) AS Id;",
            &[
                &a.tenant_id,
                &input.parent_id,
                &code.as_str(),
                &name,
                &input.description.as_deref(),
                &fqn.as_str(),
                &provision,
                &perm_model,
                &key,
                &parent_key,
            ],
        )
        .await
        .map_err(|e| {
            if let orchestrator_sql::tiberius::error::Error::Server(ref srv) = e
                && srv.code() == 50301
            {
                return ApiError::new(StatusCode::CONFLICT, "A folder with this name already exists.");
            }
            ApiError::from(e)
        })?
        .into_row()
        .await?
        .ok_or_else(ApiError::internal)?;
    let id = row.get::<i64, _>("Id").ok_or_else(ApiError::internal)?;
    enqueue_folder_subtree_sync(&mut db, a.tenant_id, a.partition(), id, &format!("{code}.%"), "folder.created").await?;
    let folder = query_folders(&mut db, a.tenant_id, Some(id), None)
        .await?
        .pop()
        .ok_or_else(ApiError::internal)?;
    let mut reply = Options::parse(None, true)?.item(&s.base, "Folders", folder)?;
    *reply.status_mut() = StatusCode::CREATED;
    Ok(reply)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UpdateFolder {
    display_name: Option<String>,
    description: Option<String>,
    permission_model: Option<String>,
}

pub async fn put(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    let a = authorize_folder_mutation(s, request.headers(), "Units.Edit", Some(id), "SubFolders.Edit").await?;
    let input: UpdateFolder = json_body(request).await?;
    let mut db = s.db.connect().await?;
    let cur = db
        .query(
            "SELECT DisplayName, Code, FullyQualifiedName FROM dbo.OrganizationUnits
             WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0",
            &[&a.tenant_id, &id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::missing)?;
    let old_name = cur.get::<&str, _>("DisplayName").unwrap_or("").to_owned();
    let code = cur.get::<&str, _>("Code").unwrap_or("").to_owned();
    let old_fqn = cur.get::<&str, _>("FullyQualifiedName").unwrap_or("").to_owned();
    let new_name = input
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(&old_name)
        .to_owned();
    if new_name.contains('/') {
        return Err(ApiError::bad("DisplayName cannot contain '/'."));
    }
    let new_fqn = if let Some((parent_part, _)) = old_fqn.rsplit_once('/') {
        format!("{parent_part}/{new_name}")
    } else {
        new_name.clone()
    };
    let perm_model = input.permission_model.as_deref().map(|p| {
        if p == "InheritFromTenant" { 0 } else { 1 }
    });
    let like_prefix = format!("{code}.%");
    db.query(
        "SET NOCOUNT ON;
         UPDATE dbo.OrganizationUnits
         SET DisplayName = @P3,
             Description = COALESCE(@P4, Description),
             PermissionModel = COALESCE(@P5, PermissionModel),
             FullyQualifiedName = @P6,
             LastModificationTime = GETUTCDATE()
         WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0;
         IF @P7 <> @P6
             UPDATE dbo.OrganizationUnits
             SET FullyQualifiedName = @P6 + SUBSTRING(FullyQualifiedName, LEN(@P7) + 1, 4000),
                 LastModificationTime = GETUTCDATE()
             WHERE TenantId = @P1 AND IsDeleted = 0 AND Code LIKE @P8;",
        &[
            &a.tenant_id,
            &id,
            &new_name.as_str(),
            &input.description.as_deref(),
            &perm_model,
            &new_fqn.as_str(),
            &old_fqn.as_str(),
            &like_prefix.as_str(),
        ],
    )
    .await?;
    enqueue_folder_subtree_sync(&mut db, a.tenant_id, a.partition(), id, &like_prefix, "folder.updated").await?;
    let folder = query_folders(&mut db, a.tenant_id, Some(id), None)
        .await?
        .pop()
        .ok_or_else(ApiError::missing)?;
    Options::parse(None, true)?.item(&s.base, "Folders", folder)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoveFolderQuery {
    target_parent_id: Option<i64>,
}

async fn move_folder(
    State(s): State<App>,
    Path(key): Path<String>,
    Query(q): Query<MoveFolderQuery>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let folder_id = entity_id(&key, "Folders").ok_or_else(ApiError::missing)?;
    let a = authorize_folder_mutation(&s, &headers, "Units.Edit", Some(folder_id), "SubFolders.Edit").await?;
    let mut db = s.db.connect().await?;
    let cur = db
        .query(
            "SELECT DisplayName, Code, FullyQualifiedName FROM dbo.OrganizationUnits
             WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0",
            &[&a.tenant_id, &folder_id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::missing)?;
    let display = cur.get::<&str, _>("DisplayName").unwrap_or("").to_owned();
    let old_code = cur.get::<&str, _>("Code").unwrap_or("").to_owned();
    let old_fqn = cur.get::<&str, _>("FullyQualifiedName").unwrap_or("").to_owned();

    let (parent_code, parent_fqn, parent_key) = if let Some(target_id) = q.target_parent_id {
        if target_id == folder_id {
            return Err(ApiError::bad("Cannot move a folder into itself."));
        }
        let prow = db
            .query(
                "SELECT Code, FullyQualifiedName, [Key] FROM dbo.OrganizationUnits
                 WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0 AND IsActive = 1",
                &[&a.tenant_id, &target_id],
            )
            .await?
            .into_row()
            .await?
            .ok_or_else(ApiError::missing)?;
        let tc = prow.get::<&str, _>("Code").unwrap_or("").to_owned();
        if tc.starts_with(&format!("{old_code}.")) {
            return Err(ApiError::bad("Cannot move a folder into its own descendant."));
        }
        (
            Some(tc),
            Some(prow.get::<&str, _>("FullyQualifiedName").unwrap_or("").to_owned()),
            prow.get::<Uuid, _>("Key"),
        )
    } else {
        (None, None, None)
    };

    let sib_rows = db
        .query(
            "SELECT Code FROM dbo.OrganizationUnits WHERE TenantId = @P1 AND IsDeleted = 0
             AND ((@P2 IS NULL AND ParentId IS NULL) OR ParentId = @P2)",
            &[&a.tenant_id, &q.target_parent_id],
        )
        .await?
        .into_first_result()
        .await?;
    let mut max_seg: u64 = 0;
    for r in sib_rows {
        if let Some(code) = r.get::<&str, _>(0)
            && let Some(last) = code.rsplit('.').next()
            && let Ok(n) = last.parse::<u64>()
        {
            max_seg = max_seg.max(n);
        }
    }
    let seg = format!("{:010}", max_seg + 1);
    let new_code = match &parent_code {
        Some(pc) => format!("{pc}.{seg}"),
        None => seg,
    };
    let new_fqn = match &parent_fqn {
        Some(pf) => format!("{pf}/{display}"),
        None => display,
    };
    let like_old_code = format!("{old_code}.%");
    db.query(
        "SET NOCOUNT ON;
         BEGIN TRANSACTION;
         UPDATE dbo.OrganizationUnits
         SET ParentId = @P3, ParentKey = @P4, Code = @P5, FullyQualifiedName = @P6, LastModificationTime = GETUTCDATE()
         WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0;
         UPDATE dbo.OrganizationUnits
         SET Code = @P5 + SUBSTRING(Code, LEN(@P7) + 1, 4000),
             FullyQualifiedName = @P6 + SUBSTRING(FullyQualifiedName, LEN(@P8) + 1, 4000),
             LastModificationTime = GETUTCDATE()
         WHERE TenantId = @P1 AND IsDeleted = 0 AND Code LIKE @P9;
         COMMIT TRANSACTION;",
        &[
            &a.tenant_id,
            &folder_id,
            &q.target_parent_id,
            &parent_key,
            &new_code.as_str(),
            &new_fqn.as_str(),
            &old_code.as_str(),
            &old_fqn.as_str(),
            &like_old_code.as_str(),
        ],
    )
    .await?;
    enqueue_folder_subtree_sync(
        &mut db,
        a.tenant_id,
        a.partition(),
        folder_id,
        &format!("{new_code}.%"),
        "folder.updated",
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete(s: &Services, h: &HeaderMap, id: i64) -> Result<StatusCode, ApiError> {
    let a = authorize_folder_mutation(s, h, "Units.Delete", Some(id), "SubFolders.Delete").await?;
    let mut db = s.db.connect().await?;
    let cur = db
        .query(
            "SELECT Code, [Key] FROM dbo.OrganizationUnits WHERE Id = @P2 AND TenantId = @P1 AND IsDeleted = 0",
            &[&a.tenant_id, &id],
        )
        .await?
        .into_row()
        .await?
        .ok_or_else(ApiError::missing)?;
    let code = cur.get::<&str, _>("Code").unwrap_or("").to_owned();
    let folder_key = cur.get::<Uuid, _>("Key");
    let like_code = format!("{code}.%");
    db.query(
        "SET NOCOUNT ON;
         IF EXISTS (SELECT 1 FROM dbo.OrganizationUnits ch WHERE ch.TenantId = @P1 AND ch.IsDeleted = 0 AND ch.Code LIKE @P3)
             THROW 50302, 'Folder has active subfolders.', 1;
         UPDATE dbo.UserOrganizationUnits SET IsDeleted = 1, DeletionTime = GETUTCDATE()
         WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND IsDeleted = 0;
         UPDATE dbo.MachineOrganizationUnits SET IsDeleted = 1, DeletionTime = GETUTCDATE()
         WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND IsDeleted = 0;
         UPDATE dbo.OrganizationUnits SET IsDeleted = 1, IsActive = 0, DeletionTime = GETUTCDATE()
         WHERE TenantId = @P1 AND Id = @P2;",
        &[&a.tenant_id, &id, &like_code.as_str()],
    )
    .await
    .map_err(|e| {
        if let orchestrator_sql::tiberius::error::Error::Server(ref srv) = e
            && srv.code() == 50302
        {
            return ApiError::new(StatusCode::CONFLICT, "Folder has active subfolders.");
        }
        ApiError::from(e)
    })?;
    if let (Some(fkey), Some(account_key)) = (folder_key, tenant_account_key(&mut db, a.tenant_id).await?) {
        crate::delivery::enqueue(
            &mut db,
            a.tenant_id,
            a.partition(),
            "folder.deleted",
            fkey,
            &json!({"key": fkey, "accountKey": account_key, "tenantKey": a.partition()}),
        )
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn tenant_account_key(db: &mut Connection, tenant_id: i32) -> Result<Option<Uuid>, ApiError> {
    Ok(db
        .query(
            "SELECT TRY_CONVERT(uniqueidentifier, AccountId) FROM dbo.Tenants WHERE Id = @P1",
            &[&tenant_id],
        )
        .await?
        .into_row()
        .await?
        .and_then(|r| r.get::<Uuid, _>(0)))
}

async fn enqueue_folder_subtree_sync(
    db: &mut Connection,
    tenant_id: i32,
    tenant_key: Uuid,
    root_id: i64,
    code_prefix: &str,
    kind: &str,
) -> Result<(), ApiError> {
    let Some(account_key) = tenant_account_key(db, tenant_id).await? else {
        return Ok(());
    };
    let rows = db
        .query(
            "SELECT [Key], DisplayName, FullyQualifiedName, Code, [Type]
             FROM dbo.OrganizationUnits
             WHERE TenantId = @P1 AND IsDeleted = 0 AND (Id = @P2 OR Code LIKE @P3)
             ORDER BY Code",
            &[&tenant_id, &root_id, &code_prefix],
        )
        .await?
        .into_first_result()
        .await?;
    for r in rows {
        let Some(fkey) = r.get::<Uuid, _>("Key") else {
            continue;
        };
        let folder_type = match r.get::<i32, _>("Type").unwrap_or(0) {
            1 => "Personal",
            2 => "Virtual",
            _ => "Standard",
        };
        let payload = json!({
            "key": fkey,
            "displayName": r.get::<&str, _>("DisplayName").unwrap_or(""),
            "fullyQualifiedName": r.get::<&str, _>("FullyQualifiedName").unwrap_or(""),
            "code": r.get::<&str, _>("Code").unwrap_or(""),
            "accountKey": account_key,
            "tenantKey": tenant_key,
            "type": folder_type,
        });
        crate::delivery::enqueue(db, tenant_id, tenant_key, kind, fkey, &payload).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignUsersEnvelope {
    assignments: UserAssignmentsBody,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct UserAssignmentsBody {
    user_ids: Vec<i64>,
    roles_per_folder: Vec<FolderRolesBody>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct FolderRolesBody {
    folder_id: i64,
    role_ids: Vec<i32>,
}

async fn assign_users(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let headers = request.headers().clone();
    let input: AssignUsersEnvelope = json_body(request).await?;
    if input.assignments.user_ids.is_empty() || input.assignments.roles_per_folder.is_empty() {
        return Err(ApiError::bad("assignments.UserIds and assignments.RolesPerFolder are required."));
    }
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &headers).await?;
    let has_tenant = has_tenant_permission(&s.db, a.partition(), a.client_id.as_deref(), a.subject, "Units.Edit")
        .await?
        .is_some();
    for fr in &input.assignments.roles_per_folder {
        let f = orchestrator_sql::folder_context(&s.db, a.partition(), fr.folder_id)
            .await?
            .ok_or_else(ApiError::missing)?;
        if !has_tenant
            && !has_folder_permission(&s.db, a.partition(), f.key, a.client_id.as_deref(), a.subject, "SubFolders.Edit").await?
        {
            return Err(ApiError::forbidden());
        }
    }
    let uids_json = json!(input.assignments.user_ids).to_string();
    let mut db = s.db.connect().await?;
    for fr in &input.assignments.roles_per_folder {
        let rids_json = json!(fr.role_ids).to_string();
        db.query(
            "SET NOCOUNT ON;
             INSERT dbo.UserOrganizationUnits (TenantId, UserId, OrganizationUnitId, RoleId, IsDeleted, CreationTime, Discriminator)
             SELECT DISTINCT @P1, u.Id, @P2, r.Id, 0, GETUTCDATE(), N'UiUserOrganizationUnitRole'
             FROM OPENJSON(@P3) uj
             JOIN dbo.Users u ON u.Id = TRY_CONVERT(bigint, uj.value) AND u.TenantId = @P1 AND u.IsDeleted = 0
             CROSS JOIN OPENJSON(@P4) rj
             JOIN dbo.Roles r ON r.Id = TRY_CONVERT(int, rj.value) AND (r.TenantId = @P1 OR r.TenantId IS NULL) AND r.IsDeleted = 0
             WHERE NOT EXISTS (
                 SELECT 1 FROM dbo.UserOrganizationUnits ex
                 WHERE ex.TenantId = @P1 AND ex.UserId = u.Id AND ex.OrganizationUnitId = @P2 AND ex.RoleId = r.Id AND ex.IsDeleted = 0
             );",
            &[&a.tenant_id, &fr.folder_id, &uids_json.as_str(), &rids_json.as_str()],
        )
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoveUserReq {
    #[serde(alias = "UserId")]
    user_id: i64,
}

async fn remove_user_from_folder(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let fid = entity_id(&key, "Folders").ok_or_else(ApiError::missing)?;
    let a = authorize_folder_mutation(&s, request.headers(), "Units.Edit", Some(fid), "SubFolders.Edit").await?;
    let input: RemoveUserReq = json_body(request).await?;
    let mut db = s.db.connect().await?;
    db.query(
        "UPDATE dbo.UserOrganizationUnits SET IsDeleted = 1, DeletionTime = GETUTCDATE()
         WHERE TenantId = @P1 AND OrganizationUnitId = @P2 AND UserId = @P3 AND IsDeleted = 0;",
        &[&a.tenant_id, &fid, &input.user_id],
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn folders_get_op(
    State(s): State<App>,
    h: HeaderMap,
    Path(op): Path<String>,
    RawQuery(q): RawQuery,
) -> Result<Response, ApiError> {
    if let Some(raw_ident) = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetByKey(identifier=")
        .and_then(|v| v.strip_suffix(')'))
    {
        let key = Uuid::parse_str(raw_ident.trim().trim_matches('\''))
            .map_err(|_| ApiError::bad("Invalid folder identifier."))?;
        let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
        let mut db = s.db.connect().await?;
        let item = query_folders(&mut db, a.tenant_id, None, Some(key))
            .await?
            .pop()
            .ok_or_else(ApiError::missing)?;
        return Options::parse(q.as_deref(), true)?.item(&s.base, "Folders", item);
    }

    if let Some(inner) = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetUsersForFolder(")
        .and_then(|v| v.strip_suffix(')'))
    {
        let mut folder_id = None;
        let mut include_inherited = false;
        for part in inner.split(',') {
            if let Some((k, v)) = part.split_once('=') {
                match k.trim() {
                    "key" => folder_id = v.trim().parse::<i64>().ok(),
                    "includeInherited" => include_inherited = v.trim().eq_ignore_ascii_case("true"),
                    _ => {}
                }
            }
        }
        let fid = folder_id.ok_or_else(|| ApiError::bad("Invalid folder key."))?;
        let a = authorize_folder_mutation(&s, &h, "Units.View", Some(fid), "SubFolders.View").await?;
        let mut db = s.db.connect().await?;
        let rows = db
            .query(
                "SELECT u.Id, u.UserName, u.Name, u.Surname, u.EmailAddress, u.IsActive, u.[Type], u.[Key],
                        r.Id AS RoleId, r.Name AS RoleName, r.DisplayName AS RoleDisplayName,
                        CONVERT(bit, CASE WHEN anc.Id = target.Id THEN 0 ELSE 1 END) AS IsInherited
                 FROM dbo.OrganizationUnits target
                 JOIN dbo.OrganizationUnits anc ON anc.TenantId = target.TenantId AND anc.IsDeleted = 0
                  AND (anc.Id = target.Id OR (@P3 = 1 AND target.Code LIKE anc.Code + N'.%'))
                 JOIN dbo.UserOrganizationUnits uo ON uo.TenantId = target.TenantId AND uo.OrganizationUnitId = anc.Id AND uo.IsDeleted = 0
                 JOIN dbo.Users u ON u.Id = uo.UserId AND u.TenantId = target.TenantId AND u.IsDeleted = 0
                 JOIN dbo.Roles r ON r.Id = uo.RoleId AND (r.TenantId = target.TenantId OR r.TenantId IS NULL) AND r.IsDeleted = 0
                 WHERE target.Id = @P2 AND target.TenantId = @P1 AND target.IsDeleted = 0
                 ORDER BY u.Id, IsInherited, r.Id",
                &[&a.tenant_id, &fid, &include_inherited],
            )
            .await?
            .into_first_result()
            .await?;

        let mut grouped: BTreeMap<i64, Value> = BTreeMap::new();
        for r in rows {
            let uid = r.get::<i64, _>("Id").unwrap_or(0);
            let inherited = r.get::<bool, _>("IsInherited").unwrap_or(false);
            let role_entry = json!({
                "Id": r.get::<i32, _>("RoleId"),
                "Name": r.get::<&str, _>("RoleName").unwrap_or(""),
                "DisplayName": r.get::<&str, _>("RoleDisplayName").unwrap_or(""),
            });
            let entry = grouped.entry(uid).or_insert_with(|| {
                json!({
                    "Id": uid,
                    "UserName": r.get::<&str, _>("UserName").unwrap_or(""),
                    "Name": r.get::<&str, _>("Name").unwrap_or(""),
                    "Surname": r.get::<&str, _>("Surname").unwrap_or(""),
                    "EmailAddress": r.get::<&str, _>("EmailAddress").unwrap_or(""),
                    "IsActive": r.get::<bool, _>("IsActive").unwrap_or(true),
                    "Key": r.get::<Uuid, _>("Key"),
                    "IsInherited": inherited,
                    "Roles": [],
                })
            });
            if !inherited {
                entry["IsInherited"] = json!(false);
            }
            if let Some(arr) = entry.get_mut("Roles").and_then(Value::as_array_mut) {
                arr.push(role_entry);
            }
        }
        let items: Vec<Value> = grouped.into_values().collect();
        return Options::parse(q.as_deref(), false)?.page(&s.base, "Users", items, None, StatusCode::OK);
    }

    if let Some(inner) = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetAllRolesForUser(")
        .and_then(|v| v.strip_suffix(')'))
    {
        let mut username = None;
        for part in inner.split(',') {
            if let Some((k, v)) = part.split_once('=')
                && k.trim() == "username"
            {
                username = Some(string_literal(v.trim())?);
            }
        }
        let uname = username.ok_or_else(|| ApiError::bad("username is required."))?;
        let a = s.tenant_access(&h, "OR.Folders.Read", &["Units.View", "Users.View"]).await?;
        let items = query_user_folder_roles(&s.db, a.tenant_id, &uname).await?;
        return Ok(odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#Collection(UiPath.Server.Configuration.OData.UserRoleAssignmentsDto)", s.base.trim_end_matches('/')),
                "value": items,
            }),
        ));
    }

    if let Some(raw_key) = op
        .strip_prefix("UiPath.Server.Configuration.OData.GetMachinesForFolder(key=")
        .and_then(|v| v.strip_suffix(')'))
    {
        let fid: i64 = raw_key.trim().parse().map_err(|_| ApiError::bad("Invalid folder key."))?;
        let a = authorize_folder_mutation(&s, &h, "Machines.View", Some(fid), "Machines.View").await?;
        let mut db = s.db.connect().await?;
        let rows = db
            .query(
                "SELECT m.Id, m.[Key], m.Name, m.Description, m.[Type], m.Scope,
                        m.UnattendedSlots, m.NonProductionSlots, m.HeadlessSlots, m.TestAutomationSlots
                 FROM dbo.MachineOrganizationUnits mo
                 JOIN dbo.Machines m ON m.Id = mo.MachineId AND m.TenantId = mo.TenantId AND m.IsDeleted = 0
                 WHERE mo.TenantId = @P1 AND mo.OrganizationUnitId = @P2 AND mo.IsDeleted = 0
                 ORDER BY m.Id",
                &[&a.tenant_id, &fid],
            )
            .await?
            .into_first_result()
            .await?;
        let items: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                json!({
                    "Id": r.get::<i64, _>("Id"),
                    "Key": r.get::<Uuid, _>("Key"),
                    "Name": r.get::<&str, _>("Name").unwrap_or(""),
                    "Description": r.get::<&str, _>("Description"),
                    "IsAssignedToFolder": true,
                    "HasMachineRobots": true,
                    "IsInherited": false,
                    "UnattendedSlots": r.get::<i32, _>("UnattendedSlots").unwrap_or(0),
                })
            })
            .collect();
        return Ok(odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#Collection(UiPath.Server.Configuration.OData.MachineFolderDto)", s.base.trim_end_matches('/')),
                "value": items,
            }),
        ));
    }

    Err(ApiError::missing())
}

async fn query_user_folder_roles(
    db: &orchestrator_sql::Database,
    tenant_id: i32,
    username: &str,
) -> Result<Vec<Value>, ApiError> {
    let mut conn = db.connect().await?;
    let rows = conn
        .query(
            "SELECT f.Id AS FolderId, f.DisplayName, f.FullyQualifiedName, r.Id AS RoleId, r.Name AS RoleName
             FROM dbo.Users u
             JOIN dbo.UserOrganizationUnits uo ON uo.UserId = u.Id AND uo.TenantId = u.TenantId AND uo.IsDeleted = 0
             JOIN dbo.OrganizationUnits f ON f.Id = uo.OrganizationUnitId AND f.TenantId = u.TenantId AND f.IsDeleted = 0
             JOIN dbo.Roles r ON r.Id = uo.RoleId AND (r.TenantId = u.TenantId OR r.TenantId IS NULL) AND r.IsDeleted = 0
             WHERE u.TenantId = @P1 AND u.NormalizedUserName = UPPER(@P2) AND u.IsDeleted = 0
             ORDER BY f.Id, r.Id",
            &[&tenant_id, &username],
        )
        .await?
        .into_first_result()
        .await?;
    let mut by_folder: BTreeMap<i64, Value> = BTreeMap::new();
    for r in rows {
        let fid = r.get::<i64, _>("FolderId").unwrap_or(0);
        let entry = by_folder.entry(fid).or_insert_with(|| {
            json!({
                "FolderId": fid,
                "FolderName": r.get::<&str, _>("DisplayName").unwrap_or(""),
                "FullyQualifiedName": r.get::<&str, _>("FullyQualifiedName").unwrap_or(""),
                "Roles": [],
            })
        });
        if let Some(arr) = entry.get_mut("Roles").and_then(Value::as_array_mut) {
            arr.push(json!({
                "Id": r.get::<i32, _>("RoleId"),
                "Name": r.get::<&str, _>("RoleName").unwrap_or(""),
            }));
        }
    }
    Ok(by_folder.into_values().collect())
}

async fn current_user_folders(db: &orchestrator_sql::Database, a: &TenantAccess) -> Result<Vec<Value>, ApiError> {
    let mut conn = db.connect().await?;
    let all_rows = conn
        .query(
            "SELECT f.Id, f.[Key], f.DisplayName, f.FullyQualifiedName, f.Description,
                    f.ProvisionType, f.PermissionModel, f.ParentId, f.ParentKey, f.[Type], f.Code,
                    CONVERT(bit, CASE WHEN EXISTS (
                        SELECT 1 FROM dbo.OrganizationUnits ch
                        WHERE ch.TenantId = f.TenantId AND ch.ParentId = f.Id AND ch.IsDeleted = 0 AND ch.IsActive = 1
                    ) THEN 1 ELSE 0 END) AS HasChildren
             FROM dbo.OrganizationUnits f
             WHERE f.TenantId = @P1 AND f.IsDeleted = 0 AND f.IsActive = 1 AND f.ProvisionType = 1 AND f.[Type] <> 2
             ORDER BY f.FullyQualifiedName, f.Id",
            &[&a.tenant_id],
        )
        .await?
        .into_first_result()
        .await?;

    let mut selectable_codes = Vec::new();
    let mut all_by_id = Vec::new();
    for r in all_rows {
        let fkey = r.get::<Uuid, _>("Key").ok_or_else(ApiError::internal)?;
        let code = r.get::<&str, _>("Code").unwrap_or("").to_owned();
        let can_select = has_folder_permission(
            db,
            a.partition(),
            fkey,
            a.client_id.as_deref(),
            a.subject,
            "Folders.View",
        )
        .await?
            || has_folder_permission(
                db,
                a.partition(),
                fkey,
                a.client_id.as_deref(),
                a.subject,
                "Jobs.View",
            )
            .await?
            || has_folder_permission(
                db,
                a.partition(),
                fkey,
                a.client_id.as_deref(),
                a.subject,
                "Assets.View",
            )
            .await?
            || has_folder_permission(
                db,
                a.partition(),
                fkey,
                a.client_id.as_deref(),
                a.subject,
                "Processes.View",
            )
            .await?
            || has_folder_permission(
                db,
                a.partition(),
                fkey,
                a.client_id.as_deref(),
                a.subject,
                "Queues.View",
            )
            .await?;
        if can_select {
            selectable_codes.push(code.clone());
        }
        all_by_id.push((code, can_select, folder_row_to_json(&r, Some(can_select))));
    }

    let mut visible = Vec::new();
    for (code, can_select, val) in all_by_id {
        let is_ancestor = selectable_codes
            .iter()
            .any(|sc| sc.starts_with(&format!("{code}.")));
        if can_select || is_ancestor {
            visible.push(val);
        }
    }
    Ok(visible)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NavFoldersQuery {
    skip: Option<usize>,
    take: Option<usize>,
    search_text: Option<String>,
}

async fn nav_get_folders(
    State(s): State<App>,
    h: HeaderMap,
    Query(q): Query<NavFoldersQuery>,
) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let mut items = current_user_folders(&s.db, &a).await?;
    if let Some(search) = q.search_text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let lower = search.to_lowercase();
        items.retain(|v| {
            v["DisplayName"]
                .as_str()
                .is_some_and(|s| s.to_lowercase().contains(&lower))
        });
    }
    let count = items.len();
    let skip = q.skip.unwrap_or(0).min(count);
    let take = q.take.unwrap_or(50).min(count - skip);
    let page: Vec<Value> = items.drain(skip..skip + take).collect();
    Ok(Json(json!({ "PageItems": page, "Count": count })).into_response())
}

async fn nav_get_all_folders(State(s): State<App>, h: HeaderMap) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let items = current_user_folders(&s.db, &a).await?;
    Ok(Json(json!(items)).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NavContextQuery {
    folder_id: Option<i64>,
}

async fn nav_get_context(
    State(s): State<App>,
    h: HeaderMap,
    Query(q): Query<NavContextQuery>,
) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let all = current_user_folders(&s.db, &a).await?;
    if let Some(fid) = q.folder_id {
        let target = all
            .iter()
            .find(|v| v["Id"].as_i64() == Some(fid))
            .cloned()
            .ok_or_else(ApiError::missing)?;
        let mut ancestors = Vec::new();
        let mut parent_id = target["ParentId"].as_i64();
        let mut guard = 0;
        while let Some(pid) = parent_id
            && guard < 32
        {
            guard += 1;
            if let Some(p) = all.iter().find(|v| v["Id"].as_i64() == Some(pid)) {
                ancestors.push(p.clone());
                parent_id = p["ParentId"].as_i64();
            } else {
                break;
            }
        }
        ancestors.reverse();
        let children: Vec<Value> = all
            .iter()
            .filter(|v| v["ParentId"].as_i64() == Some(fid))
            .cloned()
            .collect();
        let child_count = children.len();
        Ok(Json(json!({
            "Id": target["Id"],
            "DisplayName": target["DisplayName"],
            "IsSelectable": target["IsSelectable"],
            "IsPersonal": target["IsPersonal"],
            "ProvisionType": target["ProvisionType"],
            "Ancestors": ancestors,
            "ChildrenPage": children,
            "ChildrenCount": child_count,
        }))
        .into_response())
    } else {
        let roots: Vec<Value> = all
            .iter()
            .filter(|v| v["ParentId"].is_null())
            .cloned()
            .collect();
        let count = roots.len();
        Ok(Json(json!({
            "Id": Value::Null,
            "DisplayName": Value::Null,
            "IsSelectable": false,
            "IsPersonal": false,
            "ProvisionType": "Modern",
            "Ancestors": [],
            "ChildrenPage": roots,
            "ChildrenCount": count,
        }))
        .into_response())
    }
}

#[derive(Deserialize)]
struct NavRolesQuery {
    username: Option<String>,
}

async fn nav_get_all_roles(
    State(s): State<App>,
    h: HeaderMap,
    Query(q): Query<NavRolesQuery>,
) -> Result<Response, ApiError> {
    let a = TenantAccess::authenticated(&s.db, &s.verifier, &h).await?;
    let uname = if let Some(u) = q.username.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        u.to_owned()
    } else if let Some(sub) = a.subject {
        let mut db = s.db.connect().await?;
        let r = db
            .query(
                "SELECT UserName FROM dbo.Users WHERE TenantId=@P1 AND [Key]=@P2 AND IsDeleted=0",
                &[&a.tenant_id, &sub],
            )
            .await?
            .into_row()
            .await?
            .ok_or_else(ApiError::missing)?;
        r.get::<&str, _>(0).unwrap_or("").to_owned()
    } else {
        return Err(ApiError::bad("username is required."));
    };
    let items = query_user_folder_roles(&s.db, a.tenant_id, &uname).await?;
    let total = items.len();
    Ok(Json(json!({ "PageItems": items, "Count": total })).into_response())
}
