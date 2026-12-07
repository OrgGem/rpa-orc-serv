use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Partition {
    pub account: Uuid,
    pub tenant: Uuid,
}

/// Resource Catalog receives the Orchestrator producer's structured CloudEvents.
#[derive(Debug, Deserialize, Serialize)]
pub struct Event {
    pub specversion: String,
    pub id: String,
    pub source: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub time: DateTime<Utc>,
    pub tenantid: Uuid,
    pub data: Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    #[serde(alias = "EntityKey")]
    pub entity_key: Uuid,
    #[serde(default, alias = "Name")]
    pub name: Option<String>,
    #[serde(default, alias = "Description")]
    pub description: Option<String>,
    #[serde(alias = "EntityType")]
    pub entity_type: String,
    #[serde(default, alias = "Tags")]
    pub tags: Option<Vec<Value>>,
    #[serde(default, alias = "Folders")]
    pub folders: Option<Vec<Folder>>,
    #[serde(default, alias = "Source")]
    pub source: Option<String>,
    #[serde(alias = "Scope")]
    pub scope: Scope,
    #[serde(default, alias = "SearchState")]
    pub search_state: SearchState,
    #[serde(default, alias = "Timestamp")]
    pub timestamp: Option<String>,
    #[serde(default, alias = "FolderKey")]
    pub folder_key: Option<Uuid>,
    #[serde(default, alias = "TenantKey")]
    pub tenant_key: Option<Uuid>,
    #[serde(alias = "AccountKey")]
    pub account_key: Uuid,
    #[serde(default, alias = "UserKey")]
    pub user_key: Option<Uuid>,
    #[serde(default, alias = "Dependencies")]
    pub dependencies: Option<Vec<Uuid>>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub enum Scope {
    Account,
    Tenant,
    Folder,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum SearchState {
    #[default]
    Indexed,
    Hidden,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    #[serde(default, alias = "Id")]
    pub id: Option<i64>,
    #[serde(alias = "Key")]
    pub key: Uuid,
    #[serde(default, alias = "DisplayName")]
    pub display_name: Option<String>,
    #[serde(default, alias = "Code")]
    pub code: Option<String>,
    #[serde(default, alias = "FullyQualifiedName")]
    pub fully_qualified_name: Option<String>,
    #[serde(default, alias = "Timestamp")]
    pub timestamp: Option<String>,
    #[serde(default, alias = "TenantKey")]
    pub tenant_key: Option<Uuid>,
    #[serde(alias = "AccountKey")]
    pub account_key: Uuid,
    #[serde(default, alias = "UserKey")]
    pub user_key: Option<Uuid>,
    #[serde(default, alias = "Type", rename = "type")]
    pub folder_type: Option<String>,
    #[serde(default, alias = "Permissions")]
    pub permissions: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EventKeys {
    #[serde(alias = "AccountKey")]
    pub account_key: Uuid,
    #[serde(default, alias = "TenantKey")]
    pub tenant_key: Option<Uuid>,
    #[serde(default, alias = "EntityKey")]
    pub entity_key: Option<Uuid>,
    #[serde(default, alias = "FolderKey")]
    pub folder_key: Option<Uuid>,
    #[serde(default, alias = "Key")]
    pub key: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Grant {
    pub account_key: Uuid,
    pub tenant_key: Uuid,
    pub client_id: Option<String>,
    pub subject: Option<String>,
    pub folder_key: Option<Uuid>,
    pub permissions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct Access {
    pub folder: Option<Uuid>,
    pub kind: &'static str,
}

impl Grant {
    pub(crate) fn check(&self) -> Result<(), Error> {
        let identity = match (&self.client_id, &self.subject) {
            (Some(value), None) | (None, Some(value)) => value,
            _ => {
                return Err(Error::Config(
                    "each grant needs exactly one subject or clientId",
                ));
            }
        };
        if identity.trim().is_empty() {
            return Err(Error::Config("grant identity is empty"));
        }
        Ok(())
    }
}

/// The visibility mapping used by the 23.4 Orchestrator ResourceSearch adapter.
/// Tenant and folder scopes have separate allowlists, including two package permissions.
pub fn searchable_type(permission: &str, folder: bool) -> Option<&'static str> {
    match (permission, folder) {
        ("Packages.View" | "FolderPackages.View", _) => Some("Package"),
        ("Machines.View", false) => Some("Machine"),
        ("Assets.View", true) => Some("Asset"),
        ("Queues.View", true) => Some("Queue"),
        ("Buckets.View", true) => Some("Bucket"),
        ("TaskCatalogs.View", true) => Some("TaskCatalog"),
        ("Processes.View", true) => Some("Process"),
        ("Schedules.View", true) => Some("Trigger"),
        _ => None,
    }
}

// Catalog's own PermissionMapper adds Apps.View and scopes Packages.View to the tenant.
pub(crate) const CATALOG_FOLDER_PERMISSIONS: &[(&str, &str)] = &[
    ("App", "Apps.View"),
    ("Asset", "Assets.View"),
    ("Queue", "Queues.View"),
    ("Bucket", "Buckets.View"),
    ("TaskCatalog", "TaskCatalogs.View"),
    ("Process", "Processes.View"),
    ("Trigger", "Schedules.View"),
    ("Package", "FolderPackages.View"),
];

pub(crate) fn access_for(
    grants: &[Grant],
    partition: Partition,
    subject: Option<&str>,
    client: Option<&str>,
) -> Vec<Access> {
    let mut access = Vec::new();
    for grant in grants {
        if grant.account_key != partition.account || grant.tenant_key != partition.tenant {
            continue;
        }
        // An on-behalf-of user receives only that user's grants.
        let matches = match subject {
            Some(sub) => grant.subject.as_deref() == Some(sub),
            None => client.is_some() && grant.client_id.as_deref() == client,
        };
        if matches {
            for permission in &grant.permissions {
                if let Some(&(kind, _)) = CATALOG_FOLDER_PERMISSIONS
                    .iter()
                    .find(|(_, p)| p == permission)
                {
                    let row = Access {
                        folder: grant.folder_key,
                        kind,
                    };
                    if !access.contains(&row) {
                        access.push(row);
                    }
                }
            }
        }
    }
    access
}
