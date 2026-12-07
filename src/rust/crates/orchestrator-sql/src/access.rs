use crate::{Database, DbError};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct Folder {
    pub id: i64,
    pub key: Uuid,
    pub name: String,
    pub account_key: Option<Uuid>,
    pub tenant_id: i32,
}

pub enum FolderSelector {
    Id(i64),
    Key(Uuid),
    Path(String),
}

pub async fn folder_context(
    db: &Database,
    tenant: Uuid,
    folder_id: i64,
) -> Result<Option<Folder>, DbError> {
    resolve_folder(db, tenant, FolderSelector::Id(folder_id)).await
}

pub async fn resolve_folder(
    db: &Database,
    tenant: Uuid,
    selector: FolderSelector,
) -> Result<Option<Folder>, DbError> {
    let (id, key, path) = match &selector {
        FolderSelector::Id(id) => (Some(*id), None, None),
        FolderSelector::Key(key) => (None, Some(*key), None),
        FolderSelector::Path(path) => (None, None, Some(path.as_str())),
    };
    let mut connection = db.connect().await?;
    let row = connection.query(
        "SELECT f.Id, f.[Key], f.DisplayName, TRY_CONVERT(uniqueidentifier,t.AccountId), t.Id
         FROM dbo.Tenants AS t JOIN dbo.OrganizationUnits AS f ON f.TenantId=t.Id
         WHERE t.[Key]=CONVERT(nvarchar(36),@P1) AND t.IsActive=1 AND t.IsDeleted=0
           AND (f.Id=@P2 OR f.[Key]=@P3 OR f.FullyQualifiedName=@P4) AND f.IsActive=1 AND f.IsDeleted=0 AND f.ProvisionType=1",
        &[&tenant, &id, &key, &path]).await?.into_row().await?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(Folder {
        id: row.try_get(0)?.ok_or(DbError::InvalidRow)?,
        key: row.try_get(1)?.ok_or(DbError::InvalidRow)?,
        name: row
            .try_get::<&str, _>(2)?
            .ok_or(DbError::InvalidRow)?
            .to_owned(),
        account_key: row.try_get(3)?,
        tenant_id: row.try_get(4)?.ok_or(DbError::InvalidRow)?,
    }))
}

/// Evaluate explicit grants on a modern folder. Both identities on a delegated
/// token must qualify. Inherited/group-only grants are outside this native subset.
pub async fn has_folder_permission(
    db: &Database,
    tenant: Uuid,
    folder_key: Uuid,
    client_id: Option<&str>,
    subject: Option<Uuid>,
    permission: &str,
) -> Result<bool, DbError> {
    if client_id.is_none() && subject.is_none() {
        return Ok(false);
    }
    let mut connection = db.connect().await?;
    let rows = connection
        .query(
            include_str!("folder_permission.sql"),
            &[&tenant, &folder_key, &client_id, &subject, &permission],
        )
        .await?
        .into_first_result()
        .await?;
    let mut client = client_id.is_none();
    let mut user = subject.is_none();
    for row in rows {
        if row.try_get::<bool, _>(0)? == Some(true) {
            client = true;
        }
        if row.try_get::<bool, _>(1)? == Some(true) {
            user = true;
        }
    }
    Ok(client && user)
}

/// Evaluate explicit tenant-level grants (`dbo.UserRoles` / `dbo.Permissions`).
/// Returns the active numeric `dbo.Tenants.Id` when every identity on the token
/// holds the permission without an explicit denial.
pub async fn has_tenant_permission(
    db: &Database,
    tenant: Uuid,
    client_id: Option<&str>,
    subject: Option<Uuid>,
    permission: &str,
) -> Result<Option<i32>, DbError> {
    if client_id.is_none() && subject.is_none() {
        return Ok(None);
    }
    let mut connection = db.connect().await?;
    let rows = connection
        .query(
            include_str!("tenant_permission.sql"),
            &[&tenant, &client_id, &subject, &permission],
        )
        .await?
        .into_first_result()
        .await?;
    let mut tenant_id = None;
    let mut client = client_id.is_none();
    let mut user = subject.is_none();
    for row in rows {
        if tenant_id.is_none() {
            tenant_id = row.try_get::<i32, _>(0)?;
        }
        if row.try_get::<bool, _>(1)? == Some(true) {
            client = true;
        }
        if row.try_get::<bool, _>(2)? == Some(true) {
            user = true;
        }
    }
    if client && user {
        Ok(tenant_id)
    } else {
        Ok(None)
    }
}

/// List effective permission names held by the caller either globally at tenant level
/// (`folder_id == None`) or inside a specific folder (`folder_id == Some(id)`).
pub async fn list_effective_permissions(
    db: &Database,
    tenant: Uuid,
    folder_id: Option<i64>,
    client_id: Option<&str>,
    subject: Option<Uuid>,
) -> Result<Vec<String>, DbError> {
    if client_id.is_none() && subject.is_none() {
        return Ok(vec![]);
    }
    let mut connection = db.connect().await?;
    let rows = connection
        .query(
            include_str!("list_permissions.sql"),
            &[&tenant, &folder_id, &client_id, &subject],
        )
        .await?
        .into_first_result()
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| r.try_get::<&str, _>(0).ok().flatten().map(str::to_owned))
        .collect())
}
