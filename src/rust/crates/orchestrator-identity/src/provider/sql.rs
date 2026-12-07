use super::{Grant, OAuthError, password, valid_scope};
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

#[derive(Clone)]
pub(super) struct InteractiveClient {
    pub client_id: String,
    pub require_pkce: bool,
    pub allow_offline_access: bool,
    pub include_jti: bool,
    pub access_token_lifetime: u32,
    pub identity_token_lifetime: u32,
    pub redirect_uris: Vec<String>,
    pub post_logout_redirect_uris: Vec<String>,
    pub identity_scopes: BTreeSet<String>,
    pub api_scopes: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Clone, Debug)]
pub(super) struct AuthenticatedUser {
    pub user_id: Uuid,
    pub user_name: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub partition_global_id: Uuid,
    pub partition_name: String,
}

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
    let template_count: i64 = first
        .try_get("TemplateCount")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let client_template_type = match template_count {
        0 => None,
        1 => Some(
            first
                .try_get::<&str, _>("ClientTemplateType")
                .map_err(|_| UNAVAILABLE)?
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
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
        robot_subject: first.try_get("RobotSubject").map_err(|_| UNAVAILABLE)?,
        partition_id,
        account_id,
        client_template_type,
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

pub(super) async fn load_client_for_grant(
    db: &Database,
    client_id: &str,
    client_secret: Option<&str>,
    grant_type: &str,
) -> Result<InteractiveClient, OAuthError> {
    let mut connection = db.connect().await.map_err(|_| UNAVAILABLE)?;
    let row = connection
        .query(
            "SELECT c.Id, c.ClientId, c.RequireClientSecret, c.RequirePkce, c.AllowOfflineAccess,
                    c.IncludeJwtId, c.AccessTokenLifetime, c.IdentityTokenLifetime
             FROM [identity].Clients AS c
             WHERE c.ClientId COLLATE Latin1_General_100_BIN2 = @P1
               AND DATALENGTH(c.ClientId) = DATALENGTH(@P1)
               AND c.Enabled = 1
               AND c.ProtocolType = N'oidc'
               AND c.AccessTokenType = 0
               AND c.AccessTokenLifetime > 0
               AND (
                   EXISTS (SELECT 1 FROM [identity].ClientGrantTypes AS g WHERE g.ClientId = c.Id AND g.GrantType = @P2)
                   OR (@P2 = N'refresh_token' AND c.AllowOfflineAccess = 1)
               )",
            &[&client_id, &grant_type],
        )
        .await
        .map_err(|_| UNAVAILABLE)?
        .into_row()
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;

    let internal_id: i32 = row.try_get("Id").map_err(|_| UNAVAILABLE)?.ok_or(UNKNOWN)?;
    let canonical_id: String = row
        .try_get::<&str, _>("ClientId")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?
        .to_owned();
    let require_client_secret: bool = row
        .try_get("RequireClientSecret")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let require_pkce: bool = row
        .try_get("RequirePkce")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let allow_offline_access: bool = row
        .try_get("AllowOfflineAccess")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let include_jti: bool = row
        .try_get("IncludeJwtId")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let access_lifetime: i32 = row
        .try_get("AccessTokenLifetime")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;
    let id_lifetime: i32 = row
        .try_get("IdentityTokenLifetime")
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNKNOWN)?;

    if require_client_secret {
        let Some(secret) = client_secret.filter(|s| !s.is_empty()) else {
            return Err(UNKNOWN);
        };
        let (sha256, sha512) = secret_hashes(secret);
        let matched = connection
            .query(
                "SELECT TOP (1) 1
                 FROM [identity].ClientSecrets AS sec
                 WHERE sec.ClientId = @P1 AND sec.Type = N'SharedSecret'
                   AND (sec.Expiration IS NULL OR sec.Expiration > SYSUTCDATETIME())
                   AND ((sec.Value COLLATE Latin1_General_100_BIN2 = @P2 AND DATALENGTH(sec.Value) = DATALENGTH(@P2))
                     OR (sec.Value COLLATE Latin1_General_100_BIN2 = @P3 AND DATALENGTH(sec.Value) = DATALENGTH(@P3)))",
                &[&internal_id, &sha256, &sha512],
            )
            .await
            .map_err(|_| UNAVAILABLE)?
            .into_row()
            .await
            .map_err(|_| UNAVAILABLE)?
            .is_some();
        if !matched {
            return Err(UNKNOWN);
        }
    }

    let redirect_rows = connection
        .query(
            "SELECT RedirectUri FROM [identity].ClientRedirectUris WHERE ClientId = @P1 ORDER BY Id",
            &[&internal_id],
        )
        .await
        .map_err(|_| UNAVAILABLE)?
        .into_first_result()
        .await
        .map_err(|_| UNAVAILABLE)?;
    let redirect_uris = redirect_rows
        .into_iter()
        .filter_map(|r| r.try_get::<&str, _>("RedirectUri").ok().flatten().map(str::to_owned))
        .collect();

    let post_logout_rows = connection
        .query(
            "SELECT PostLogoutRedirectUri FROM [identity].ClientPostLogoutRedirectUris WHERE ClientId = @P1 ORDER BY Id",
            &[&internal_id],
        )
        .await
        .map_err(|_| UNAVAILABLE)?
        .into_first_result()
        .await
        .map_err(|_| UNAVAILABLE)?;
    let post_logout_redirect_uris = post_logout_rows
        .into_iter()
        .filter_map(|r| {
            r.try_get::<&str, _>("PostLogoutRedirectUri")
                .ok()
                .flatten()
                .map(str::to_owned)
        })
        .collect();

    let scope_rows = connection
        .query(
            "SELECT cs.Scope, s.Name AS ApiScopeName, r.Name AS ResourceName,
                    r.AllowedAccessTokenSigningAlgorithms AS Algorithms, ir.Name AS IdScopeName
             FROM [identity].ClientScopes AS cs
             LEFT JOIN [identity].ApiScopes AS s ON s.Name COLLATE Latin1_General_100_BIN2 = cs.Scope AND s.Enabled = 1
             LEFT JOIN [identity].ApiResourceScopes AS ars ON ars.Scope COLLATE Latin1_General_100_BIN2 = s.Name
             LEFT JOIN [identity].ApiResources AS r ON r.Id = ars.ApiResourceId AND r.Enabled = 1
             LEFT JOIN [identity].IdentityResources AS ir ON ir.Name COLLATE Latin1_General_100_BIN2 = cs.Scope AND ir.Enabled = 1
             WHERE cs.ClientId = @P1",
            &[&internal_id],
        )
        .await
        .map_err(|_| UNAVAILABLE)?
        .into_first_result()
        .await
        .map_err(|_| UNAVAILABLE)?;

    let mut identity_scopes = BTreeSet::new();
    let mut api_scopes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut blocked_scopes = BTreeSet::new();
    for row in scope_rows {
        let Some(cs_scope) = row.try_get::<&str, _>("Scope").map_err(|_| UNAVAILABLE)? else {
            continue;
        };
        if !valid_scope(cs_scope) {
            continue;
        }
        if matches!(cs_scope, "openid" | "profile" | "email" | "tenant" | "offline_access")
            || row
                .try_get::<&str, _>("IdScopeName")
                .map_err(|_| UNAVAILABLE)?
                .is_some()
        {
            identity_scopes.insert(cs_scope.to_owned());
        }
        let api_scope = row
            .try_get::<&str, _>("ApiScopeName")
            .map_err(|_| UNAVAILABLE)?;
        let resource = row
            .try_get::<&str, _>("ResourceName")
            .map_err(|_| UNAVAILABLE)?;
        if let (Some(scope), Some(res)) = (api_scope, resource)
            && !res.trim().is_empty()
        {
            let algorithms = row
                .try_get::<&str, _>("Algorithms")
                .map_err(|_| UNAVAILABLE)?
                .unwrap_or("");
            if !algorithms.is_empty() && !algorithms.split([' ', ',']).any(|s| s == "RS256") {
                blocked_scopes.insert(scope.to_owned());
            }
            api_scopes
                .entry(scope.to_owned())
                .or_default()
                .insert(res.to_owned());
        }
    }
    for scope in blocked_scopes {
        api_scopes.remove(&scope);
    }
    if allow_offline_access {
        identity_scopes.insert("offline_access".to_owned());
    }

    Ok(InteractiveClient {
        client_id: canonical_id,
        require_pkce,
        allow_offline_access,
        include_jti,
        access_token_lifetime: u32::try_from(access_lifetime).map_err(|_| UNKNOWN)?,
        identity_token_lifetime: u32::try_from(id_lifetime.max(60)).unwrap_or(300),
        redirect_uris,
        post_logout_redirect_uris,
        identity_scopes,
        api_scopes,
    })
}

pub(super) async fn authenticate_user(
    db: &Database,
    tenant_name: Option<&str>,
    username_or_email: &str,
    password: &str,
) -> Result<AuthenticatedUser, &'static str> {
    let login = username_or_email.trim();
    if login.is_empty() || password.is_empty() {
        return Err("Invalid username or password.");
    }
    let tenant = tenant_name.map(str::trim).filter(|s| !s.is_empty());
    let mut connection = db.connect().await.map_err(|_| "Identity service is unavailable.")?;
    let rows = connection
        .query(
            "SELECT TOP (5) u.Id, u.UserName, u.Email,
                    COALESCE(NULLIF(u.DisplayName, N''), LTRIM(RTRIM(CONCAT(u.Name, N' ', u.Surname))), u.UserName) AS FullName,
                    u.PasswordHash, u.LockoutEnabled, u.LockoutEnd,
                    p.GlobalId AS PartitionGlobalId, p.Name AS PartitionName
             FROM [identity].AspNetUsers AS u
             JOIN [identity].UserPartitions AS up ON up.UserId = u.Id
             JOIN [identity].Partitions AS p ON p.Id = up.PartitionId
             WHERE p.Status = 0
               AND u.IsDeleted = 0 AND u.IsActive = 1
               AND (u.LockoutEnabled = 0 OR u.LockoutEnd IS NULL OR u.LockoutEnd <= SYSDATETIMEOFFSET())
               AND (@P2 IS NULL OR LOWER(p.Name) = LOWER(@P2) OR CONVERT(nvarchar(36), p.GlobalId) = @P2)
               AND (u.NormalizedUserName = UPPER(@P1) OR u.NormalizedEmail = UPPER(@P1)
                 OR LOWER(u.UserName) = LOWER(@P1) OR LOWER(u.Email) = LOWER(@P1))
             ORDER BY CASE WHEN p.Name = N'Default' THEN 0 WHEN p.Type = 1 THEN 1 ELSE 2 END, p.Id",
            &[&login, &tenant],
        )
        .await
        .map_err(|_| "Identity service is unavailable.")?
        .into_first_result()
        .await
        .map_err(|_| "Identity service is unavailable.")?;

    for row in rows {
        let Some(hash) = row.try_get::<&str, _>("PasswordHash").ok().flatten() else {
            continue;
        };
        if !password::verify_password(password, hash) {
            continue;
        }
        let Some(user_id) = row.try_get::<Uuid, _>("Id").ok().flatten() else {
            continue;
        };
        let Some(user_name) = row.try_get::<&str, _>("UserName").ok().flatten().map(str::to_owned) else {
            continue;
        };
        let email = row
            .try_get::<&str, _>("Email")
            .ok()
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let display_name = row
            .try_get::<&str, _>("FullName")
            .ok()
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let Some(partition_global_id) = row.try_get::<Uuid, _>("PartitionGlobalId").ok().flatten() else {
            continue;
        };
        let Some(partition_name) = row
            .try_get::<&str, _>("PartitionName")
            .ok()
            .flatten()
            .map(str::to_owned)
        else {
            continue;
        };
        return Ok(AuthenticatedUser {
            user_id,
            user_name,
            email,
            display_name,
            partition_global_id,
            partition_name,
        });
    }
    Err("Invalid username or password.")
}
