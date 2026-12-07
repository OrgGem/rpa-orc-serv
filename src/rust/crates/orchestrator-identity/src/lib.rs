//! Authentication on the Orchestrator side of a UiPath Identity Server deployment.

mod directory;
mod discovery;
mod provider;

#[cfg(test)]
mod tests;

pub use directory::{LocalIdentity, ResolvedIdentity, TenantDirectory, TenantRegistration};
use discovery::SigningKeys;
use jsonwebtoken::{Algorithm, Validation, decode, decode_header};
pub use provider::password::{hash_password, verify_password};
pub use provider::{ClientRegistration, IssuerConfig, Provider, ProviderError};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scheme {
    User,
    S2S,
    OAuth,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Audiences {
    #[serde(alias = "User")]
    pub user: String,
    #[serde(alias = "S2S")]
    pub s2s: String,
    #[serde(alias = "OAuth")]
    pub oauth: String,
}

impl Default for Audiences {
    fn default() -> Self {
        Self {
            user: "OrchestratorApiUserAccess".into(),
            s2s: "OrchestratorApiS2sAccess".into(),
            oauth: "UiPath.Orchestrator".into(),
        }
    }
}

impl Audiences {
    fn for_scheme(&self, scheme: Scheme) -> &str {
        match scheme {
            Scheme::User => &self.user,
            Scheme::S2S => &self.s2s,
            Scheme::OAuth => &self.oauth,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AuthError {
    #[error("invalid Identity Server configuration: {0}")]
    InvalidConfiguration(&'static str),
    #[error("bearer token rejected")]
    InvalidToken,
    #[error("Identity Server signing keys are unavailable")]
    MetadataUnavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenIdentity {
    pub scheme: Scheme,
    pub partition_id: Uuid,
    pub subject: Option<String>,
    pub client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_template_type: Option<String>,
    pub scopes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceToken {
    pub partition_id: Option<Uuid>,
    pub account_id: Option<Uuid>,
    pub client_id: Option<String>,
    pub subject: Option<String>,
    pub scopes: Vec<String>,
}

/// A `Verifier` is intended to be shared across requests. The HTTP client may
/// include the deployment's public CA. Discovery requests send no bearer token.
pub struct Verifier {
    authority: String,
    audiences: Audiences,
    keys: SigningKeys,
}

impl Verifier {
    pub fn new(authority: &str, audiences: Audiences, client: Client) -> Result<Self, AuthError> {
        let issuer = discovery::https_url(authority).ok_or(AuthError::InvalidConfiguration(
            "authority must be an absolute HTTPS URL without user information, query, or fragment",
        ))?;
        if issuer.query().is_some() {
            return Err(AuthError::InvalidConfiguration(
                "authority contains a query",
            ));
        }
        let values = [&audiences.user, &audiences.s2s, &audiences.oauth];
        if values.iter().any(|s| s.trim().is_empty())
            || values.into_iter().collect::<HashSet<_>>().len() != 3
        {
            return Err(AuthError::InvalidConfiguration(
                "configure three distinct nonempty audiences",
            ));
        }
        let endpoint = format!(
            "{}/.well-known/openid-configuration",
            authority.trim_end_matches('/')
        );
        let endpoint = Url::parse(&endpoint)
            .map_err(|_| AuthError::InvalidConfiguration("invalid discovery URL"))?;
        Ok(Self {
            authority: authority.to_owned(),
            audiences,
            keys: SigningKeys::new(client, endpoint),
        })
    }

    /// Validate the signature and claims for the scheme selected by the route.
    /// Call `authenticate` to also require a matching local tenant and principal.
    pub async fn verify(&self, scheme: Scheme, token: &str) -> Result<TokenIdentity, AuthError> {
        self.validated_claims(self.audiences.for_scheme(scheme), token)
            .await?
            .identity(scheme)
    }

    /// Validate a machine client-credentials access token (`MachineAccessToken` scheme).
    /// Matches `MachineAccessTokenAuthenticationHandler`: requires `prt_id`, `client_id`
    /// and `client_template_type == "0"`.
    pub async fn verify_machine(&self, token: &str) -> Result<TokenIdentity, AuthError> {
        for scheme in [Scheme::User, Scheme::OAuth] {
            match self.validated_claims(self.audiences.for_scheme(scheme), token).await {
                Ok(claims) => {
                    let identity = claims.identity(Scheme::OAuth)?;
                    if identity.client_template_type.as_deref() == Some("0") {
                        return Ok(identity);
                    }
                    return Err(AuthError::InvalidToken);
                }
                Err(AuthError::InvalidToken) => continue,
                Err(err) => return Err(err),
            }
        }
        Err(AuthError::InvalidToken)
    }

    /// `audience` is the API's configured audience, selected by the server.
    pub async fn verify_access_token(
        &self,
        audience: &str,
        token: &str,
    ) -> Result<ServiceToken, AuthError> {
        if audience.trim().is_empty() {
            return Err(AuthError::InvalidConfiguration(
                "resource audience is empty",
            ));
        }
        self.validated_claims(audience, token).await?.service()
    }

    async fn validated_claims(&self, audience: &str, token: &str) -> Result<Claims, AuthError> {
        if token.len() > 64 * 1024 {
            return Err(AuthError::InvalidToken);
        }
        let header = decode_header(token).map_err(|_| AuthError::InvalidToken)?;
        if header.alg != Algorithm::RS256 {
            return Err(AuthError::InvalidToken);
        }
        let kid = header
            .kid
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or(AuthError::InvalidToken)?;
        let key = self.keys.get(kid, &self.authority).await?;
        let mut validation = access_validation(&self.authority, audience);
        validation.leeway = 30;
        let claims = decode::<Claims>(token, &key, &validation)
            .map_err(|_| AuthError::InvalidToken)?
            .claims;
        if claims.nbf.is_some_and(|nbf| nbf > claims.exp) {
            return Err(AuthError::InvalidToken);
        }
        Ok(claims)
    }

    pub async fn authenticate(
        &self,
        scheme: Scheme,
        token: &str,
        directory: &TenantDirectory,
    ) -> Result<ResolvedIdentity, AuthError> {
        let token = self.verify(scheme, token).await?;
        let local = directory.resolve(&token).ok_or(AuthError::InvalidToken)?;
        Ok(ResolvedIdentity { token, local })
    }
}

fn access_validation(issuer: &str, audience: &str) -> Validation {
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_required_spec_claims(&["exp", "iss", "aud"]);
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[audience]);
    validation.validate_nbf = true;
    validation.leeway = 0;
    validation
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ClaimValues {
    One(String),
    Many(Vec<String>),
}

impl ClaimValues {
    fn one(value: Option<Self>) -> Result<Option<String>, AuthError> {
        let single = match value {
            None => None,
            Some(Self::One(s)) => Some(s),
            Some(Self::Many(mut items)) if items.len() <= 1 => items.pop(),
            Some(Self::Many(_)) => return Err(AuthError::InvalidToken),
        };
        if single.as_ref().is_some_and(|s| s.trim().is_empty()) {
            return Err(AuthError::InvalidToken);
        }
        Ok(single)
    }

    fn as_slice(&self) -> &[String] {
        match self {
            Self::One(s) => std::slice::from_ref(s),
            Self::Many(values) => values,
        }
    }
}

#[derive(Deserialize)]
struct Claims {
    // Enforce the OIDC scalar issuer shape as well as the library's issuer match.
    #[serde(rename = "iss")]
    _issuer: String,
    exp: u64,
    nbf: Option<u64>,
    prt_id: Option<ClaimValues>,
    account_id: Option<ClaimValues>,
    sub: Option<ClaimValues>,
    client_id: Option<ClaimValues>,
    client_template_type: Option<ClaimValues>,
    scope: Option<ClaimValues>,
}

impl Claims {
    fn service(self) -> Result<ServiceToken, AuthError> {
        fn guid_claim(value: Option<ClaimValues>) -> Result<Option<Uuid>, AuthError> {
            ClaimValues::one(value)?
                .as_deref()
                .map(|s| principal_guid(s).ok_or(AuthError::InvalidToken))
                .transpose()
        }
        Ok(ServiceToken {
            partition_id: guid_claim(self.prt_id)?,
            account_id: guid_claim(self.account_id)?,
            client_id: ClaimValues::one(self.client_id)?,
            subject: ClaimValues::one(self.sub)?,
            scopes: scopes(self.scope.as_ref()),
        })
    }

    fn identity(self, scheme: Scheme) -> Result<TokenIdentity, AuthError> {
        let partition_id = ClaimValues::one(self.prt_id)?
            .as_deref()
            .and_then(principal_guid)
            .ok_or(AuthError::InvalidToken)?;
        let subject = ClaimValues::one(self.sub)?;
        let client_id = ClaimValues::one(self.client_id)?;
        let client_template_type = ClaimValues::one(self.client_template_type)?;
        if scheme == Scheme::User && subject.as_deref().and_then(principal_guid).is_none()
            || scheme == Scheme::OAuth && client_id.is_none()
        {
            return Err(AuthError::InvalidToken);
        }
        let scopes = scopes(self.scope.as_ref());
        Ok(TokenIdentity {
            scheme,
            partition_id,
            subject,
            client_id,
            client_template_type,
            scopes,
        })
    }
}

fn scopes(scope: Option<&ClaimValues>) -> Vec<String> {
    let mut seen = HashSet::new();
    scope
        .into_iter()
        .flat_map(ClaimValues::as_slice)
        .flat_map(|s| s.split(' '))
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .map(str::to_owned)
        .collect()
}

fn principal_guid(value: &str) -> Option<Uuid> {
    let value = value.trim();
    let value = value
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(value);
    if value.starts_with("urn:") {
        return None;
    }
    Uuid::try_parse(value).ok().filter(|id| !id.is_nil())
}
