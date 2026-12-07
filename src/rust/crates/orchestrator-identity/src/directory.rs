use crate::{Scheme, TokenIdentity, principal_guid};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// The partition-keyed `Tenants` object from the C# reference configuration.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(transparent)]
pub struct TenantDirectory(pub HashMap<Uuid, TenantRegistration>);

#[derive(Clone, Debug, Deserialize)]
pub struct TenantRegistration {
    #[serde(rename = "TenantId", alias = "tenantId")]
    pub tenant_id: i64,
    #[serde(default, rename = "Users", alias = "users")]
    pub users: HashMap<Uuid, i64>,
    #[serde(default, rename = "Applications", alias = "applications")]
    pub applications: HashMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalIdentity {
    pub tenant_id: i64,
    pub user_id: Option<i64>,
    pub application_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ResolvedIdentity {
    pub token: TokenIdentity,
    pub local: LocalIdentity,
}

impl TenantDirectory {
    pub fn resolve(&self, token: &TokenIdentity) -> Option<LocalIdentity> {
        let tenant = self
            .0
            .get(&token.partition_id)
            .filter(|t| t.tenant_id > 0)?;
        let application_id = if token.scheme == Scheme::OAuth {
            let client = token.client_id.as_ref()?;
            Some(*tenant.applications.get(client).filter(|id| **id > 0)?)
        } else {
            None
        };
        let user_id = if token.scheme == Scheme::User
            || (token.scheme == Scheme::OAuth && token.subject.is_some())
        {
            let subject = principal_guid(token.subject.as_deref()?)?;
            Some(*tenant.users.get(&subject).filter(|id| **id > 0)?)
        } else {
            None
        };
        Some(LocalIdentity {
            tenant_id: tenant.tenant_id,
            user_id,
            application_id,
        })
    }
}
