use orchestrator_sql::{Database, tiberius};
use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

use crate::Error;
use crate::model::{
    Access, CATALOG_FOLDER_PERMISSIONS, Entity, Event, EventKeys, Folder, Grant, Partition, Scope,
    access_for,
};
use orchestrator_identity::ServiceToken;

#[derive(Clone)]
pub struct Store {
    pub(crate) catalog: Database,
    orchestrator: Database,
}

#[derive(Default)]
pub(crate) struct FolderSelector {
    pub key: Option<Uuid>,
    pub id: Option<i64>,
    pub path: Option<String>,
}

pub(crate) struct Search {
    pub folder: Option<FolderSelector>,
    pub across_folders: bool,
    pub kind: Option<String>,
    pub name: Option<String>,
    pub skip: i64,
    pub take: i64,
}

fn payload<T: DeserializeOwned>(event: &Event) -> Result<T, Error> {
    serde_json::from_value(event.data.clone())
        .map_err(|_| Error::Invalid("invalid catalog event data"))
}

fn required_text(value: Option<&str>, max_utf16: usize) -> bool {
    value.is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= max_utf16)
}

fn normalize_event(partition: Partition, event: &Event) -> Result<(&'static str, String), Error> {
    if event.specversion != "1.0"
        || !required_text(Some(&event.id), 256)
        || event.source.trim().is_empty()
    {
        return Err(Error::Invalid(
            "a CloudEvents 1.0 id and source are required",
        ));
    }
    let keys: EventKeys = payload(event)?;
    if event.tenantid != partition.tenant
        || keys.account_key != partition.account
        || keys.tenant_key.is_some_and(|t| t != partition.tenant)
    {
        return Err(Error::Forbidden);
    }
    let (topic, data) = match event.event_type.as_str() {
        "com.uipath.orchestrator.folder.created" | "com.uipath.orchestrator.folder.updated" => {
            let folder: Folder = payload(event)?;
            if !required_text(folder.display_name.as_deref(), 128)
                || !required_text(folder.code.as_deref(), 128)
                || folder
                    .fully_qualified_name
                    .as_ref()
                    .is_some_and(|path| path.encode_utf16().count() > 1000)
            {
                return Err(Error::Invalid("invalid folder name, code or path"));
            }
            if !matches!(
                folder.folder_type.as_deref(),
                None | Some("Standard" | "Personal" | "Virtual" | "Solution")
            ) {
                return Err(Error::Invalid("invalid folder type"));
            }
            let name = if event.event_type.ends_with(".created") {
                "folders.create"
            } else {
                "folders.update"
            };
            (name, serde_json::to_string(&folder)?)
        }
        "com.uipath.orchestrator.folder.deleted" => {
            keys.key.ok_or(Error::Invalid("missing folder key"))?;
            ("folders.delete", serde_json::to_string(&keys)?)
        }
        "com.uipath.resourcecatalog.entity.created"
        | "com.uipath.resourcecatalog.entity.updated" => {
            let entity: Entity = payload(event)?;
            if !required_text(Some(&entity.entity_type), 450)
                || !required_text(entity.name.as_deref(), 450)
                || entity
                    .source
                    .as_ref()
                    .is_some_and(|s| s.encode_utf16().count() > 100)
            {
                return Err(Error::Invalid("invalid entity type, name or source"));
            }
            if entity.scope == Scope::Folder && entity.folder_key.is_none() {
                return Err(Error::Invalid(
                    "folder-scoped resource is missing folderKey",
                ));
            }
            if entity.scope == Scope::Account {
                return Err(Error::Unsupported(
                    "account-wide entity publication is not implemented",
                ));
            }
            let name = if event.event_type.ends_with(".created") {
                "entities.create"
            } else {
                "entities.update"
            };
            let tags = entity.tags.as_deref().map(crate::tags::index).transpose()?;
            let mut model = serde_json::to_value(entity)?;
            model["tags"] = serde_json::to_value(tags)?;
            (name, serde_json::to_string(&model)?)
        }
        "com.uipath.resourcecatalog.entity.deleted" => {
            keys.entity_key
                .ok_or(Error::Invalid("missing entity key"))?;
            ("entities.delete", serde_json::to_string(&keys)?)
        }
        "com.uipath.resourcecatalog.entity.linked"
        | "com.uipath.resourcecatalog.entity.unlinked" => {
            keys.entity_key
                .ok_or(Error::Invalid("missing entity key"))?;
            keys.folder_key
                .ok_or(Error::Invalid("missing folder key"))?;
            let name = if event.event_type.ends_with(".linked") {
                "entities.link"
            } else {
                "entities.unlink"
            };
            (name, serde_json::to_string(&keys)?)
        }
        _ => return Err(Error::Invalid("unsupported catalog event type")),
    };
    Ok((topic, data))
}

impl Store {
    pub fn new(catalog: Database, orchestrator: Option<Database>) -> Self {
        Self {
            orchestrator: orchestrator.unwrap_or_else(|| catalog.clone()),
            catalog,
        }
    }

    pub fn from_config(config: &crate::Config) -> Result<Self, Error> {
        Ok(Self::new(
            Database::from_env(&config.database_env)?,
            config
                .orchestrator_database_env
                .as_deref()
                .map(Database::from_env)
                .transpose()?,
        ))
    }

    pub(crate) async fn resolve_folder(
        &self,
        part: Partition,
        mut selector: FolderSelector,
    ) -> Result<FolderSelector, Error> {
        if selector.key.is_none() {
            let selection = match (selector.id, selector.path.as_ref()) {
                (Some(id), None) => orchestrator_sql::FolderSelector::Id(id),
                (None, Some(path)) => orchestrator_sql::FolderSelector::Path(path.clone()),
                _ => return Err(Error::Invalid("invalid folder selector")),
            };
            selector.key =
                orchestrator_sql::resolve_folder(&self.orchestrator, part.tenant, selection)
                    .await?
                    .filter(|f| f.account_key == Some(part.account))
                    .map(|f| f.key);
        }
        Ok(selector)
    }

    pub(crate) async fn authorized(
        &self,
        part: Partition,
        principal: &ServiceToken,
        limits: &[Grant],
        query: &Search,
        parent: Option<Uuid>,
    ) -> Result<Vec<Access>, Error> {
        if (!query.across_folders && query.folder.is_none())
            || query.folder.as_ref().is_some_and(|f| f.key.is_none())
        {
            return Ok(Vec::new());
        }
        let subject = principal
            .subject
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| Error::Forbidden)?;
        let configured = access_for(
            limits,
            part,
            principal.subject.as_deref(),
            principal.client_id.as_deref(),
        );
        let mut db = self.catalog.connect().await?;
        let folder = query.folder.as_ref().and_then(|f| f.key);
        let pairs = db.query(
            "SELECT DISTINCT f.[Key],e.EntityType FROM resx.EntityFolders l JOIN resx.Entities e ON l.EntityId=e.Id
             JOIN resx.Folders f ON l.FolderId=f.Id WHERE e.AccountKey=@P1 AND e.TenantKey=@P2 AND e.[Scope]=2 AND e.SearchState=0
               AND f.AccountKey=@P1 AND f.TenantKey=@P2 AND l.AccountKey=@P1 AND l.TenantKey=@P2
               AND (@P3 IS NULL OR f.[Key]=@P3) AND (@P4 IS NULL OR e.EntityType=@P4)
               AND (@P5 IS NULL OR e.EntityKey=@P5 OR EXISTS (
                  SELECT 1 FROM resx.EntityDependencies d JOIN resx.Entities parent ON parent.Id=d.EntityId
                  WHERE d.DependsOnId=e.Id AND d.AccountKey=@P1 AND d.TenantKey=@P2 AND parent.EntityKey=@P5))",
            &[&part.account,&part.tenant,&folder,&query.kind,&parent],
        ).await?.into_first_result().await?;
        drop(db);
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let mut acl = self.orchestrator.connect().await?;
        let owner = acl
            .query(
                "SELECT Id FROM dbo.Tenants WHERE [Key]=CONVERT(nvarchar(36),@P1)
             AND TRY_CONVERT(uniqueidentifier,AccountId)=@P2 AND IsActive=1 AND IsDeleted=0",
                &[&part.tenant, &part.account],
            )
            .await?
            .into_row()
            .await?;
        if owner.is_none() {
            return Ok(Vec::new());
        }
        drop(acl);
        let mut authorized = Vec::new();
        for row in pairs {
            let folder = row.get::<Uuid, _>(0).ok_or(Error::Internal)?;
            let kind = row.get::<&str, _>(1).ok_or(Error::Internal)?;
            let Some(&(kind, permission)) = CATALOG_FOLDER_PERMISSIONS
                .iter()
                .find(|(ty, _)| *ty == kind)
            else {
                continue;
            };
            let candidate = Access {
                folder: Some(folder),
                kind,
            };
            if !limits.is_empty() && !configured.contains(&candidate) {
                continue;
            }
            if orchestrator_sql::has_folder_permission(
                &self.orchestrator,
                part.tenant,
                folder,
                principal.client_id.as_deref(),
                subject,
                permission,
            )
            .await?
            {
                authorized.push(candidate);
            }
        }
        Ok(authorized)
    }

    pub async fn ingest(&self, partition: Partition, event: &Event) -> Result<(), Error> {
        let (topic, data) = normalize_event(partition, event)?;
        let raw = serde_json::to_string(&event.data)?;
        let mut db = self.catalog.connect().await?;
        db.execute(
            include_str!("apply.sql"),
            &[
                &partition.account,
                &partition.tenant,
                &event.id,
                &topic,
                &event.time.naive_utc(),
                &data,
                &raw,
            ],
        )
        .await
        .map_err(write_error)?;
        Ok(())
    }

    pub(crate) async fn search(
        &self,
        part: Partition,
        grants: &[Access],
        query: Search,
        parent: Option<Uuid>,
    ) -> Result<Value, Error> {
        let mode = if query.folder.is_some() {
            "folder"
        } else if query.across_folders {
            "all"
        } else {
            "tenant"
        };
        let mut db = self.catalog.connect().await?;
        let folder_key = query.folder.and_then(|f| f.key);
        let rows = db
            .query(
                include_str!("read.sql"),
                &[
                    &part.account,
                    &part.tenant,
                    &serde_json::to_string(grants)?,
                    &mode,
                    &folder_key,
                    &query.kind,
                    &query.name,
                    &query.skip,
                    &query.take,
                    &parent,
                ],
            )
            .await?
            .into_first_result()
            .await?;
        let body = rows
            .first()
            .and_then(|r| r.get::<&str, _>("body"))
            .ok_or(Error::Internal)?;
        Ok(serde_json::from_str(body)?)
    }

    pub async fn ready(&self) -> Result<(), Error> {
        let mut db = self.catalog.connect().await?;
        db.simple_query("SELECT TOP (0) EntityKey FROM resx.Entities; SELECT TOP (0) EntityId, DependsOnId FROM resx.EntityDependencies; SELECT TOP (0) EntityKey, FolderKey FROM resx.EntityFolders; SELECT TOP (0) [Key] FROM resx.Folders; SELECT TOP (0) LedgerId FROM resx.Ledger; SELECT TOP (0) Id FROM resx.Tags; SELECT TOP (0) TagId FROM resx.EntityTags; SELECT TOP (0) Id FROM resx.TagLabels; SELECT TOP (0) TagLabelId FROM resx.TagValues;")
            .await?.into_results().await?;
        let mut acl = self.orchestrator.connect().await?;
        acl.simple_query("SELECT TOP (0) [Key],AccountId FROM dbo.Tenants; SELECT TOP (0) [Key],TenantId FROM dbo.OrganizationUnits; SELECT TOP (0) ExternalClientId FROM dbo.Users;")
            .await?.into_results().await?;
        Ok(())
    }
}

fn write_error(err: tiberius::error::Error) -> Error {
    if let tiberius::error::Error::Server(ref msg) = err {
        match msg.code() {
            51000 => return Error::Conflict("entity or folder has not been ingested"),
            2601 | 2627 => {
                return Error::Conflict("a resource key or folder code is already in use");
            }
            _ => {}
        }
    }
    Error::Sql(err)
}
