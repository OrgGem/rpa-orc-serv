use crate::discovery::https_url;
use axum::extract::{DefaultBodyLimit, Form, State, rejection::FormRejection};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, encode};
use orchestrator_sql::Database;
use percent_encoding::percent_decode_str;
use rsa::{
    PrivateKey,
    pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey},
    pkcs8::DecodePrivateKey,
    traits::PublicKeyParts,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssuerConfig {
    pub issuer: String,
    pub signing_key_pem_file: PathBuf,
    pub key_id: String,
    pub database_env: Option<String>,
    #[serde(default)]
    pub clients: Vec<ClientRegistration>,
    #[serde(default = "default_lifetime")]
    pub token_lifetime_seconds: u32,
}

fn default_lifetime() -> u32 {
    3600
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientRegistration {
    pub client_id: String,
    pub secret_sha256: String,
    pub partition_id: Uuid,
    pub account_id: Option<Uuid>,
    /// Permitted scope to resource-server audience, matched case-sensitively.
    pub scopes: BTreeMap<String, String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("invalid issuer configuration: {0}")]
    Configuration(&'static str),
    #[error("cannot read the issuer signing key: {0}")]
    KeyFile(#[source] std::io::Error),
}

struct RegisteredClient {
    digest: [u8; 32],
    grant: Grant,
}

#[derive(Clone)]
pub(super) struct Grant {
    robot_subject: Option<Uuid>,
    partition_id: Uuid,
    account_id: Option<Uuid>,
    client_template_type: Option<String>,
    scopes: BTreeMap<String, BTreeSet<String>>,
    lifetime: u32,
    include_jti: bool,
}

mod introspection;
mod oidc;
pub mod password;
mod sql;

struct Issuer {
    name: String,
    prefix: String,
    key: EncodingKey,
    public_key: DecodingKey,
    header: Header,
    jwks: Value,
    metadata: Value,
    clients: HashMap<String, RegisteredClient>,
    database: Option<Database>,
    oidc: std::sync::Mutex<oidc::OidcStore>,
}

#[derive(Clone)]
pub struct Provider(Arc<Issuer>);

impl Provider {
    /// Load the explicitly provisioned key and client registrations once at startup.
    pub fn from_config(config: IssuerConfig) -> Result<Self, ProviderError> {
        let pem = std::fs::read_to_string(&config.signing_key_pem_file)
            .map_err(ProviderError::KeyFile)?;
        Self::from_pem(config, &pem)
    }

    pub(super) fn from_pem(config: IssuerConfig, pem: &str) -> Result<Self, ProviderError> {
        let invalid = ProviderError::Configuration;
        let url = https_url(&config.issuer)
            .filter(|u| u.query().is_none())
            .ok_or(invalid(
                "issuer must be an HTTPS URL without credentials, query, or fragment",
            ))?;
        // Static literal routes from a configured issuer path, never a route pattern.
        let prefix = url.path().trim_end_matches('/').to_owned();
        if prefix.contains(['{', '}', '*', ':'])
            || config.key_id.trim().is_empty()
            || config.token_lifetime_seconds == 0
        {
            return Err(invalid("invalid issuer path, key ID, or token lifetime"));
        }
        let rsa = PrivateKey::from_pkcs8_pem(pem)
            .or_else(|_| PrivateKey::from_pkcs1_pem(pem))
            .map_err(|_| invalid("expected a PKCS#8 or PKCS#1 RSA private key in PEM format"))?;
        if rsa.n().bit_width() < 2048 || rsa.validate().is_err() {
            return Err(invalid(
                "RS256 requires a valid RSA signing key of at least 2048 bits",
            ));
        }
        let der = rsa
            .to_pkcs1_der()
            .map_err(|_| invalid("cannot initialize RSA signing key"))?;
        let jwks = json!({"keys":[{"kid":config.key_id,"kty":"RSA","use":"sig","alg":"RS256","n":URL_SAFE_NO_PAD.encode(rsa.n_bytes()),"e":URL_SAFE_NO_PAD.encode(rsa.e_bytes())}]});
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(config.key_id);
        header.typ = Some("at+jwt".into());
        let mut clients = HashMap::new();
        let mut scopes = BTreeSet::new();
        if config.database_env.is_some() && !config.clients.is_empty() {
            return Err(invalid("choose database_env or configured clients"));
        }
        let database = config
            .database_env
            .as_deref()
            .map(Database::from_env)
            .transpose()
            .map_err(|_| invalid("invalid or missing database connection environment variable"))?;
        for registration in config.clients {
            if registration.client_id.trim().is_empty()
                || registration.partition_id.is_nil()
                || registration.account_id.is_some_and(|id| id.is_nil())
                || registration.scopes.is_empty()
                || registration
                    .scopes
                    .iter()
                    .any(|(scope, aud)| !valid_scope(scope) || aud.trim().is_empty())
            {
                return Err(invalid(
                    "client registration requires an ID, partition, and named resource scopes",
                ));
            }
            let mut digest = [0; 32];
            hex::decode_to_slice(&registration.secret_sha256, &mut digest)
                .map_err(|_| invalid("client secret hash must be 64 hex digits"))?;
            scopes.extend(registration.scopes.keys().cloned());
            let client = RegisteredClient {
                digest,
                grant: Grant {
                    robot_subject: None,
                    partition_id: registration.partition_id,
                    account_id: registration.account_id,
                    client_template_type: None,
                    scopes: registration
                        .scopes
                        .into_iter()
                        .map(|(s, a)| (s, BTreeSet::from([a])))
                        .collect(),
                    lifetime: config.token_lifetime_seconds,
                    include_jti: true,
                },
            };
            if clients.insert(registration.client_id, client).is_some() {
                return Err(invalid("duplicate client ID"));
            }
        }
        let base = config.issuer.trim_end_matches('/');
        let mut metadata = json!({
            "issuer":config.issuer,"jwks_uri":format!("{base}/.well-known/openid-configuration/jwks"),
            "token_endpoint":format!("{base}/connect/token"),"grant_types_supported":["client_credentials"],
            "token_endpoint_auth_methods_supported":["client_secret_basic","client_secret_post"],
            "scopes_supported":scopes,"claims_supported":["iss","aud","iat","nbf","exp","jti","client_id","prt_id","account_id","scope"]
        });
        if database.is_some() {
            metadata["authorization_endpoint"] = json!(format!("{base}/connect/authorize"));
            metadata["userinfo_endpoint"] = json!(format!("{base}/connect/userinfo"));
            metadata["end_session_endpoint"] = json!(format!("{base}/connect/endsession"));
            metadata["introspection_endpoint"] = json!(format!("{base}/connect/introspect"));
            metadata["grant_types_supported"] = json!([
                "client_credentials",
                "authorization_code",
                "refresh_token",
                "password"
            ]);
            metadata["response_types_supported"] = json!(["code"]);
            metadata["subject_types_supported"] = json!(["public"]);
            metadata["id_token_signing_alg_values_supported"] = json!(["RS256"]);
            metadata["code_challenge_methods_supported"] = json!(["S256"]);
        }
        Ok(Self(Arc::new(Issuer {
            name: config.issuer,
            prefix,
            key: EncodingKey::from_rsa_der(der.as_bytes()),
            public_key: DecodingKey::from_rsa_raw_components(&rsa.n_bytes(), &rsa.e_bytes()),
            header,
            jwks,
            metadata,
            clients,
            database,
            oidc: oidc::new_store(),
        })))
    }

    /// Full paths include the configured issuer prefix, for example `/identity`.
    pub fn router(&self) -> Router {
        let prefix = &self.0.prefix;
        let mut router = Router::new()
            .route(
                &format!("{prefix}/.well-known/openid-configuration"),
                get(metadata),
            )
            .route(
                &format!("{prefix}/.well-known/openid-configuration/jwks"),
                get(jwks),
            )
            .route(&format!("{prefix}/connect/token"), post(token));
        if self.0.database.is_some() {
            router = router
                .route(
                    &format!("{prefix}/connect/introspect"),
                    post(introspection::handle),
                )
                .route(&format!("{prefix}/connect/authorize"), get(oidc::authorize))
                .route(&format!("{prefix}/connect/userinfo"), get(oidc::userinfo))
                .route(
                    &format!("{prefix}/connect/endsession"),
                    get(oidc::endsession).post(oidc::endsession),
                )
                .route(
                    &format!("{prefix}/Account/Login"),
                    get(oidc::login_get).post(oidc::login_post),
                );
        }
        router
            .layer(DefaultBodyLimit::max(16 * 1024))
            .with_state(self.clone())
    }
}

fn valid_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope
            .bytes()
            .all(|b| matches!(b, 0x21 | 0x23..=0x5b | 0x5d..=0x7e))
}

async fn metadata(State(provider): State<Provider>) -> Result<Json<Value>, OAuthError> {
    let mut doc = provider.0.metadata.clone();
    if let Some(db) = &provider.0.database {
        doc["scopes_supported"] = json!(sql::discovery_scopes(db).await?);
    }
    Ok(Json(doc))
}
async fn jwks(State(provider): State<Provider>) -> Json<Value> {
    Json(provider.0.jwks.clone())
}

#[derive(Deserialize)]
pub(super) struct TokenRequest {
    grant_type: Option<String>,
    scope: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    audience: Option<String>,
    resource: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    username: Option<String>,
    password: Option<String>,
    tenant: Option<String>,
    acr_values: Option<String>,
}

#[derive(Clone, Copy)]
struct OAuthError(&'static str);

impl IntoResponse for OAuthError {
    fn into_response(self) -> Response {
        let status = match self.0 {
            "server_error" => StatusCode::INTERNAL_SERVER_ERROR,
            "temporarily_unavailable" => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::BAD_REQUEST,
        };
        (status, no_cache(), Json(json!({"error":self.0}))).into_response()
    }
}

fn no_cache() -> [(header::HeaderName, &'static str); 2] {
    [
        (header::CACHE_CONTROL, "no-store, no-cache, max-age=0"),
        (header::PRAGMA, "no-cache"),
    ]
}

fn credentials(
    headers: &HeaderMap,
    client_id: Option<String>,
    client_secret: Option<String>,
) -> Result<(String, String), OAuthError> {
    let invalid = OAuthError("invalid_client");
    let mut auth = headers.get_all(header::AUTHORIZATION).iter();
    let Some(value) = auth.next() else {
        return Ok((client_id.ok_or(invalid)?, client_secret.ok_or(invalid)?));
    };
    if auth.next().is_some() || client_id.is_some() || client_secret.is_some() {
        return Err(OAuthError("invalid_request"));
    }
    let (method, param) = value
        .to_str()
        .ok()
        .and_then(|s| s.split_once(' '))
        .ok_or(invalid)?;
    if !method.eq_ignore_ascii_case("basic") {
        return Err(invalid);
    }
    let bytes = STANDARD.decode(param).map_err(|_| invalid)?;
    let (id, secret) = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.split_once(':'))
        .ok_or(invalid)?;
    let unescape = |s: &str| {
        percent_decode_str(&s.replace('+', " "))
            .decode_utf8()
            .map(|s| s.into_owned())
            .map_err(|_| invalid)
    };
    Ok((unescape(id)?, unescape(secret)?))
}

async fn token(
    State(provider): State<Provider>,
    headers: HeaderMap,
    form: Result<Form<TokenRequest>, FormRejection>,
) -> Result<Response, OAuthError> {
    let Form(request) = form.map_err(|_| OAuthError("invalid_request"))?;
    match request.grant_type.as_deref() {
        Some("client_credentials") => {}
        Some("authorization_code" | "refresh_token" | "password") => {
            return oidc::handle_user_grant(&provider, &headers, request).await;
        }
        None | Some("") => return Err(OAuthError("invalid_request")),
        _ => return Err(OAuthError("unsupported_grant_type")),
    }
    let (id, secret) = credentials(&headers, request.client_id, request.client_secret)?;
    if secret.is_empty() || id.is_empty() {
        return Err(OAuthError("invalid_client"));
    }
    let client = if let Some(db) = &provider.0.database {
        sql::authenticate(db, &id, &secret).await?
    } else {
        let registered = provider.0.clients.get(&id);
        let expected = registered.map(|c| &c.digest).unwrap_or(&[0; 32]);
        if !bool::from(
            expected
                .as_slice()
                .ct_eq(Sha256::digest(secret.as_bytes()).as_slice()),
        ) {
            return Err(OAuthError("invalid_client"));
        }
        registered
            .ok_or(OAuthError("invalid_client"))?
            .grant
            .clone()
    };
    if request.audience.is_some() || request.resource.is_some() {
        return Err(OAuthError("invalid_target"));
    }
    let scopes: Vec<String> = match &request.scope {
        None => client.scopes.keys().cloned().collect(),
        Some(value) => {
            let mut seen = BTreeSet::new();
            let mut authorized = Vec::new();
            for scope in value.split(' ').filter(|s| !s.is_empty()) {
                if !client.scopes.contains_key(scope) {
                    return Err(OAuthError("invalid_scope"));
                }
                if seen.insert(scope) {
                    authorized.push(scope.to_owned());
                }
            }
            if authorized.is_empty() {
                return Err(OAuthError("invalid_scope"));
            }
            authorized
        }
    };
    let audiences: BTreeSet<String> = scopes
        .iter()
        .flat_map(|scope| client.scopes[scope].iter().cloned())
        .collect();
    if audiences.is_empty() {
        return Err(OAuthError("invalid_scope"));
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| OAuthError("server_error"))?
        .as_secs();
    let scope = scopes.join(" ");
    let claims = AccessClaims {
        sub: client.robot_subject,
        iss: provider.0.name.clone(),
        aud: audiences,
        iat: now,
        nbf: now,
        exp: now + u64::from(client.lifetime),
        jti: client.include_jti.then(Uuid::new_v4),
        client_id: id,
        prt_id: client.partition_id,
        account_id: client.account_id,
        client_template_type: client.client_template_type,
        scope: scopes,
    };
    let token =
        tokio::task::spawn_blocking(move || encode(&provider.0.header, &claims, &provider.0.key))
            .await
            .map_err(|_| OAuthError("server_error"))?
            .map_err(|_| OAuthError("server_error"))?;
    let response = json!({"access_token":token, "expires_in":client.lifetime, "token_type":"Bearer", "scope":scope});
    Ok((no_cache(), Json(response)).into_response())
}

#[derive(Serialize)]
struct AccessClaims {
    #[serde(skip_serializing_if = "Option::is_none")]
    sub: Option<Uuid>,
    iss: String,
    #[serde(serialize_with = "serialize_audiences")]
    aud: BTreeSet<String>,
    iat: u64,
    nbf: u64,
    exp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    jti: Option<Uuid>,
    client_id: String,
    prt_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_template_type: Option<String>,
    scope: Vec<String>,
}

// Duende 6.1.5 TokenExtensions.CreateJwtPayloadDictionary emits a scalar for
// a single recipient and an array when the access token covers multiple APIs.
fn serialize_audiences<S: serde::Serializer>(
    audiences: &BTreeSet<String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if audiences.len() == 1
        && let Some(recipient) = audiences.first()
    {
        serializer.serialize_str(recipient)
    } else {
        audiences.serialize(serializer)
    }
}
