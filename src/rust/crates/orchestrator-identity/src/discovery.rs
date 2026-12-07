use crate::AuthError;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::DecodingKey;
use reqwest::{Client, Url};
use serde::{Deserialize, de::DeserializeOwned};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};

const TTL: Duration = Duration::from_secs(3600);
const RETRY_INTERVAL: Duration = Duration::from_secs(30);
const MAX_DOCUMENT_BYTES: usize = 1024 * 1024;

pub(super) fn https_url(value: &str) -> Option<Url> {
    if value.trim() != value {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

pub(super) struct SigningKeys {
    client: Client,
    endpoint: Url,
    cache: RwLock<Cache>,
    refresh: Mutex<()>,
}

type KeyMap = HashMap<String, Arc<DecodingKey>>;

#[derive(Default)]
struct Cache {
    keys: KeyMap,
    expires: Option<Instant>,
    retry_failure_after: Option<Instant>,
    retry_unknown_after: Option<Instant>,
}

impl Cache {
    fn fresh(&self, now: Instant) -> bool {
        self.expires.is_some_and(|expiry| expiry > now)
    }

    fn lookup(&self, kid: &str, now: Instant) -> Option<Result<Arc<DecodingKey>, AuthError>> {
        if self.fresh(now)
            && let Some(key) = self.keys.get(kid)
        {
            return Some(Ok(Arc::clone(key)));
        }
        if self.retry_failure_after.is_some_and(|until| until > now) {
            return Some(Err(AuthError::MetadataUnavailable));
        }
        if self.fresh(now) && self.retry_unknown_after.is_some_and(|until| until > now) {
            return Some(Err(AuthError::InvalidToken));
        }
        None
    }
}

impl SigningKeys {
    pub(super) fn new(client: Client, endpoint: Url) -> Self {
        Self {
            client,
            endpoint,
            cache: RwLock::default(),
            refresh: Mutex::default(),
        }
    }

    pub(super) async fn get(&self, kid: &str, issuer: &str) -> Result<Arc<DecodingKey>, AuthError> {
        if let Some(cached) = self.cache.read().await.lookup(kid, Instant::now()) {
            return cached;
        }
        // Only the refresher performs network I/O. Requests for known fresh keys
        // continue under a read lock while Identity rotates its signing keys.
        let _refresh = self.refresh.lock().await;
        let cache = self.cache.read().await;
        let now = Instant::now();
        if let Some(cached) = cache.lookup(kid, now) {
            return cached;
        }
        let fresh_before = cache.fresh(now);
        drop(cache);

        let fetched = self.fetch(issuer).await;
        let now = Instant::now();
        let mut cache = self.cache.write().await;
        let keys =
            fetched.inspect_err(|_| cache.retry_failure_after = Some(now + RETRY_INTERVAL))?;
        let key = keys.get(kid).cloned();
        *cache = Cache {
            keys,
            expires: Some(now + TTL),
            retry_failure_after: None,
            retry_unknown_after: (fresh_before || key.is_none()).then_some(now + RETRY_INTERVAL),
        };
        key.ok_or(AuthError::InvalidToken)
    }

    async fn fetch(&self, issuer: &str) -> Result<KeyMap, AuthError> {
        let doc: Discovery = self.document(&self.endpoint).await?;
        if doc.issuer != issuer {
            return Err(AuthError::MetadataUnavailable);
        }
        let jwks = https_url(&doc.jwks_uri).ok_or(AuthError::MetadataUnavailable)?;
        let set: JsonWebKeySet = self.document(&jwks).await?;
        set.signing_keys()
    }

    async fn document<T: DeserializeOwned>(&self, url: &Url) -> Result<T, AuthError> {
        let mut response = self
            .client
            .get(url.clone())
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(|_| AuthError::MetadataUnavailable)?;
        if response.url() != url
            || !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|size| size > MAX_DOCUMENT_BYTES as u64)
        {
            return Err(AuthError::MetadataUnavailable);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| AuthError::MetadataUnavailable)?
        {
            if bytes.len() + chunk.len() > MAX_DOCUMENT_BYTES {
                return Err(AuthError::MetadataUnavailable);
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| AuthError::MetadataUnavailable)
    }
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    jwks_uri: String,
}

#[derive(Deserialize)]
struct JsonWebKeySet {
    keys: Vec<JsonWebKey>,
}

#[derive(Deserialize)]
struct JsonWebKey {
    kty: String,
    #[serde(rename = "use")]
    usage: Option<String>,
    key_ops: Option<Vec<String>>,
    alg: Option<String>,
    kid: Option<String>,
    n: Option<String>,
    e: Option<String>,
}

impl JsonWebKeySet {
    fn signing_keys(self) -> Result<KeyMap, AuthError> {
        let mut keys = HashMap::new();
        for key in self.keys {
            if key.kty != "RSA"
                || key.alg.as_deref().is_some_and(|alg| alg != "RS256")
                || key.usage.as_deref().is_some_and(|usage| usage != "sig")
                || key
                    .key_ops
                    .as_ref()
                    .is_some_and(|ops| !ops.iter().any(|s| s == "verify"))
            {
                continue;
            }
            let Some(kid) = key.kid.filter(|s| !s.trim().is_empty()) else {
                continue;
            };
            let n = key.n.ok_or(AuthError::MetadataUnavailable)?;
            let e = key.e.ok_or(AuthError::MetadataUnavailable)?;
            let modulus = URL_SAFE_NO_PAD
                .decode(&n)
                .map_err(|_| AuthError::MetadataUnavailable)?;
            // RFC 7518 section 3.3 requires at least 2048 significant bits for RS256.
            if modulus.first().is_none_or(|first| *first == 0)
                || modulus.len() * 8 - (modulus[0].leading_zeros() as usize) < 2048
            {
                return Err(AuthError::MetadataUnavailable);
            }
            let public_key = DecodingKey::from_rsa_components(&n, &e)
                .map_err(|_| AuthError::MetadataUnavailable)?;
            if keys.insert(kid, Arc::new(public_key)).is_some() {
                return Err(AuthError::MetadataUnavailable);
            }
        }
        if keys.is_empty() {
            Err(AuthError::MetadataUnavailable)
        } else {
            Ok(keys)
        }
    }
}
