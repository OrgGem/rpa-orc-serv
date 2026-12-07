use super::{Grant, OAuthError, valid_scope};
use base64::{Engine, engine::general_purpose::STANDARD};
use orchestrator_sql::Database;
use sha2::{Digest, Sha256, Sha512};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const CLIENT_GRANT: &str = include_str!("client_grant.sql");
const RESOURCE_SCOPES: &str = include_str!("api_resource.sql");
const DISCOVERY_SCOPES: &str = "SELECT Name FROM [identity].ApiScopes WHERE Enabled = 1 AND ShowInDiscoveryDocument = 1 ORDER BY Name";
const UNAVAILABLE: OAuthError = OAuthError("temporarily_unavailable");
const UNKNOWN: OAuthError = OAuthError("invalid_client");

pub(super) async fn discovery_scopes(db: &Database) -> Result<Vec<String>, OAuthError> {
    let mut connection = db.connect().await.map_err(|_| UNAVAILABLE)?;
    let rows = connection
        .query(DISCOVERY_SCOPES, &[])
        .await
        .map_err(|_| UNAVAILABLE)?
        .into_first_result()
        .await
        .map_err(|_| UNAVAILABLE)?;
    rows.iter()
        .map(|row| {
            row.try_get::<&str, _>("Name")
                .ok()
                .flatten()
                .map(str::to_owned)
                .ok_or(UNAVAILABLE)
        })
        .collect()
}

pub(super) async fn authenticate(
    db: &Database,
    client_id: &str,
    secret: &str,
) -> Result<Grant, OAuthError> {
    let (sha256, sha512) = secret_hashes(secret);
    let mut connection = db.connect().await.map_err(|_| UNAVAILABLE)?;
    let rows = connection
        .query(CLIENT_GRANT, &[&client_id, &sha256, &sha512])
        .await
        .map_err(|_| UNAVAILABLE)?
        .into_first_result()
        .await
        .map_err(|_| UNAVAILABLE)?;
    let first = rows.first().ok_or(UNKNOWN)?;
    let partition_id: Uuid = first
        .try_get("PartitionId")
        .map_err(|_| UNAVAILABLE)?
        .filter(|id: &Uuid| !id.is_nil())
        .ok_or(UNKNOWN)?;
    let lifetime: i32 = first
        .try_get("AccessTokenLifetime")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let include_jti: bool = first
        .try_get("IncludeJwtId")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let count: i64 = first
        .try_get("ClaimCount")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let account_id = match count {
        0 => None,
        1 => Some(
            first
                .try_get::<&str, _>("AccountId")
                .map_err(|_| UNAVAILABLE)?
                .and_then(crate::principal_guid)
                .ok_or(UNKNOWN)?,
        ),
        _ => return Err(UNKNOWN),
    };
    let mut scopes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut blocked_scopes = BTreeSet::new();
    for row in &rows {
        let scope = row
            .try_get::<&str, _>("ScopeName")
            .map_err(|_| UNAVAILABLE)?;
        let resource = row
            .try_get::<&str, _>("ResourceName")
            .map_err(|_| UNAVAILABLE)?;
        let (Some(scope), Some(resource)) = (scope, resource) else {
            continue;
        };
        if !valid_scope(scope) || resource.trim().is_empty() {
            continue;
        }
        let algorithms = row
            .try_get::<&str, _>("Algorithms")
            .map_err(|_| UNAVAILABLE)?
            .unwrap_or("");
        if !algorithms.is_empty() && !algorithms.split([' ', ',']).any(|s| s == "RS256") {
            blocked_scopes.insert(scope);
        }
        scopes
            .entry(scope.to_owned())
            .or_default()
            .insert(resource.to_owned());
    }
    for scope in blocked_scopes {
        scopes.remove(scope);
    }
    Ok(Grant {
        partition_id,
        account_id,
        scopes,
        lifetime: u32::try_from(lifetime).map_err(|_| UNKNOWN)?,
        include_jti,
    })
}

fn secret_hashes(secret: &str) -> (String, String) {
    // Duende accepts both hashed shared secret formats. Only candidates leave
    // this process, and neither resource nor client queries return stored hashes.
    (
        STANDARD.encode(Sha256::digest(secret.as_bytes())),
        STANDARD.encode(Sha512::digest(secret.as_bytes())),
    )
}

pub(super) async fn api_scopes(
    db: &Database,
    resource: &str,
    secret: &str,
) -> Result<Option<BTreeSet<String>>, OAuthError> {
    let (sha256, sha512) = secret_hashes(secret);
    let mut connection = db.connect().await.map_err(|_| UNAVAILABLE)?;
    let rows = connection
        .query(RESOURCE_SCOPES, &[&resource, &sha256, &sha512])
        .await
        .map_err(|_| UNAVAILABLE)?
        .into_first_result()
        .await
        .map_err(|_| UNAVAILABLE)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut scopes = BTreeSet::new();
    for row in rows {
        if let Some(scope) = row
            .try_get::<&str, _>("ScopeName")
            .map_err(|_| UNAVAILABLE)?
        {
            scopes.insert(scope.to_owned());
        }
    }
    Ok(Some(scopes))
}
