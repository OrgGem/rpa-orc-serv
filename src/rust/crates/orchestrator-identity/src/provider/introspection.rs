use super::{Issuer, OAuthError, Provider, credentials, no_cache, sql};
use crate::{ClaimValues, access_validation, scopes};
use axum::{
    Json,
    extract::{Form, State, rejection::FormRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use jsonwebtoken::{Algorithm, decode, decode_header, get_current_timestamp};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Deserialize)]
pub(super) struct IntrospectionRequest {
    token: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
}

pub(super) async fn handle(
    State(provider): State<Provider>,
    headers: HeaderMap,
    form: Result<Form<IntrospectionRequest>, FormRejection>,
) -> Response {
    let request = match form {
        Ok(Form(request)) => request,
        Err(error) => {
            let status = match error.status() {
                StatusCode::UNSUPPORTED_MEDIA_TYPE => StatusCode::UNSUPPORTED_MEDIA_TYPE,
                StatusCode::PAYLOAD_TOO_LARGE => StatusCode::PAYLOAD_TOO_LARGE,
                _ => StatusCode::BAD_REQUEST,
            };
            return status.into_response();
        }
    };
    let (resource, secret) = match credentials(&headers, request.client_id, request.client_secret) {
        Ok((id, secret)) if !id.is_empty() && !secret.is_empty() => (id, secret),
        _ => return StatusCode::UNAUTHORIZED.into_response(),
    };
    let Some(database) = &provider.0.database else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let allowed = match sql::api_scopes(database, &resource, &secret).await {
        Ok(Some(scopes)) => scopes,
        Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(error) => return error.into_response(),
    };
    let Some(token) = request.token else {
        return OAuthError("missing_token").into_response();
    };
    let verified =
        tokio::task::spawn_blocking(move || check(&provider.0, &token, &resource, &allowed)).await;
    match verified {
        Ok(result) => (
            no_cache(),
            Json(result.unwrap_or_else(|| json!({"active": false}))),
        )
            .into_response(),
        Err(_) => OAuthError("server_error").into_response(),
    }
}

// Duende exposes the intersection of token scopes and the calling API's
// registrations. Restrict this endpoint to self-contained access tokens for
// the configured issuer, signing key, and named API resource.
fn check(
    issuer: &Issuer,
    token: &str,
    resource: &str,
    allowed: &BTreeSet<String>,
) -> Option<Value> {
    let header = decode_header(token).ok()?;
    if header.alg != Algorithm::RS256
        || header.kid != issuer.header.kid
        || header.typ.as_deref() != Some("at+jwt")
    {
        return None;
    }
    let validation = access_validation(&issuer.name, resource);
    let mut claims = decode::<Value>(token, &issuer.public_key, &validation)
        .ok()?
        .claims;
    if claims["iss"].as_str()? != issuer.name || claims["exp"].as_u64()? <= get_current_timestamp()
    {
        return None;
    }
    let scope_claim: ClaimValues = serde_json::from_value(claims.get_mut("scope")?.take()).ok()?;
    let permitted: Vec<_> = scopes(Some(&scope_claim))
        .into_iter()
        .filter(|s| allowed.contains(s))
        .collect();
    if permitted.is_empty() {
        return None;
    }
    let mut response = json!({"active": true, "scope": permitted.join(" ")});
    for name in [
        "iss",
        "aud",
        "exp",
        "nbf",
        "iat",
        "jti",
        "client_id",
        "sub",
        "prt_id",
        "account_id",
    ] {
        if let Some(value) = claims.get_mut(name) {
            response[name] = value.take();
        }
    }
    if let Some([only]) = response["aud"].as_array().map(Vec::as_slice) {
        response["aud"] = only.clone();
    }
    Some(response)
}
