use super::*;
use axum::{Json, Router, routing::get};
use axum_server::tls_rustls::RustlsConfig;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{EncodingKey, Header, encode};
use reqwest::StatusCode;
use rsa::{
    PrivateKey,
    pkcs1::{EncodeRsaPrivateKey, LineEnding},
    traits::PublicKeyParts,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::TcpListener;
use std::sync::{
    Arc, OnceLock, RwLock,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};

const PARTITION: &str = "00000000-0000-4000-8000-000000000011";
const ACCOUNT: &str = "00000000-0000-4000-8000-000000000012";
const SUBJECT: &str = "420b6c7e-99d3-47cf-927a-38e2f9782816";
const CLIENT: &str = "port-test";
const SECRET: &str = "port-test-fixture-secret";

fn key() -> &'static PrivateKey {
    static KEY: OnceLock<PrivateKey> = OnceLock::new();
    KEY.get_or_init(|| PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap())
}

fn sign(claims: &Value, kid: &str) -> String {
    sign_with(key(), claims, kid)
}

fn sign_with(signer: &PrivateKey, claims: &Value, kid: &str) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.to_owned());
    sign_header(signer, claims, &header)
}

fn sign_header(signer: &PrivateKey, claims: &Value, header: &Header) -> String {
    let der = signer.to_pkcs1_der().unwrap();
    encode(header, claims, &EncodingKey::from_rsa_der(der.as_bytes())).unwrap()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn issued_payload(issued: &Value) -> Value {
    let bytes = issued["access_token"]
        .as_str()
        .unwrap()
        .split('.')
        .nth(1)
        .unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(bytes).unwrap()).unwrap()
}

fn directory() -> TenantDirectory {
    serde_json::from_value(
        json!({(PARTITION):{"TenantId":21,"Users":{(SUBJECT):42},"Applications":{(CLIENT):63}}}),
    )
    .unwrap()
}

struct Fixture {
    issuer: String,
    client: Client,
    verifier: Verifier,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fixture {
    async fn serve(make: impl FnOnce(&str) -> Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let issuer = format!(
            "https://localhost:{}/identity",
            listener.local_addr().unwrap().port()
        );
        let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let client = Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .add_root_certificate(reqwest::Certificate::from_der(certificate.cert.der()).unwrap())
            .build()
            .unwrap();
        let tls = RustlsConfig::from_der(
            vec![certificate.cert.der().to_vec()],
            certificate.signing_key.serialize_der(),
        )
        .await
        .unwrap();
        let app = make(&issuer);
        let server = axum_server::from_tcp_rustls(listener, tls).unwrap();
        let task =
            tokio::spawn(async move { server.serve(app.into_make_service()).await.unwrap() });
        let verifier = Verifier::new(&issuer, Audiences::default(), client.clone()).unwrap();
        Self {
            issuer,
            client,
            verifier,
            task,
        }
    }

    async fn provider(database_env: Option<&str>) -> Self {
        Self::serve(|issuer| {
            let mut config = json!({"issuer":issuer,"key_id":"fixture","signing_key_pem_file":"fixture-in-memory"});
            if let Some(var) = database_env { config["database_env"] = json!(var); }
            else { config["clients"] = json!([{"client_id":CLIENT,"secret_sha256":hex::encode(Sha256::digest(SECRET.as_bytes())),"partition_id":PARTITION,"account_id":ACCOUNT,"scopes":{"OR.Jobs.Read":"UiPath.Orchestrator","RCS.FolderAuthorization":"catalog"}}]); }
            Provider::from_pem(serde_json::from_value(config).unwrap(),&key().to_pkcs1_pem(LineEnding::LF).unwrap()).unwrap().router()
        }).await
    }

    async fn post(
        &self,
        fields: &[(&str, &str)],
        basic: Option<(&str, &str)>,
    ) -> (StatusCode, Value) {
        let mut request = self
            .client
            .post(format!("{}/connect/token", self.issuer))
            .form(fields);
        if let Some((id, secret)) = basic {
            request = request.basic_auth(id, Some(secret));
        }
        let response = request.send().await.unwrap();
        assert!(
            response.headers()["cache-control"]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        (response.status(), response.json().await.unwrap())
    }
}

async fn successful_grant(f: &Fixture, expires_in: u64) {
    let (status, issued) = f
        .post(
            &[
                ("grant_type", "client_credentials"),
                ("scope", "OR.Jobs.Read RCS.FolderAuthorization"),
            ],
            Some((CLIENT, SECRET)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{issued}");
    assert_eq!(issued["expires_in"], expires_in);
    assert_eq!(issued["token_type"], "Bearer");
    assert_eq!(issued["scope"], "OR.Jobs.Read RCS.FolderAuthorization");
    assert_eq!(issued_payload(&issued)["aud"].as_array().unwrap().len(), 2);
    assert!(issued.get("refresh_token").is_none());
    let token = issued["access_token"].as_str().unwrap();
    let auth = f
        .verifier
        .authenticate(Scheme::OAuth, token, &directory())
        .await
        .unwrap();
    assert_eq!(
        auth.local,
        LocalIdentity {
            tenant_id: 21,
            user_id: None,
            application_id: Some(63)
        }
    );
    assert_eq!(auth.token.partition_id.to_string(), PARTITION);
    let service = f
        .verifier
        .verify_access_token("catalog", token)
        .await
        .unwrap();
    assert_eq!(service.account_id.unwrap().to_string(), ACCOUNT);
    assert_eq!(service.scopes, ["OR.Jobs.Read", "RCS.FolderAuthorization"]);
    assert_eq!(
        f.verifier.verify(Scheme::User, token).await,
        Err(AuthError::InvalidToken)
    );
    assert_eq!(
        f.verifier.verify_access_token("catalog-s2s", token).await,
        Err(AuthError::InvalidToken)
    );
}

#[tokio::test]
async fn signed_client_credentials_flow_and_oauth_errors() {
    let f = Fixture::provider(None).await;
    let metadata: Value = f
        .client
        .get(format!("{}/.well-known/openid-configuration", f.issuer))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(metadata["issuer"], f.issuer);
    assert!(metadata.get("introspection_endpoint").is_none());
    assert_eq!(
        metadata["grant_types_supported"],
        json!(["client_credentials"])
    );
    let jwks: Value = f
        .client
        .get(metadata["jwks_uri"].as_str().unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(jwks["keys"][0]["alg"], "RS256");
    assert!(jwks["keys"][0].get("d").is_none());
    successful_grant(&f, 3600).await;
    for (grant, scope, secret, error) in [
        (
            "client_credentials",
            "OR.Jobs.Read",
            "wrong",
            "invalid_client",
        ),
        (
            "client_credentials",
            "unregistered",
            SECRET,
            "invalid_scope",
        ),
        ("password", "OR.Jobs.Read", SECRET, "unsupported_grant_type"),
    ] {
        let (status, body) = f
            .post(
                &[
                    ("grant_type", grant),
                    ("client_id", CLIENT),
                    ("client_secret", secret),
                    ("scope", scope),
                ],
                None,
            )
            .await;
        assert_eq!(
            (status, body),
            (StatusCode::BAD_REQUEST, json!({"error":error}))
        );
    }
    for (extra, expected) in [
        ("client_secret", "invalid_request"),
        ("audience", "invalid_target"),
        ("resource", "invalid_target"),
    ] {
        assert_eq!(
            f.post(
                &[("grant_type", "client_credentials"), (extra, "ignored")],
                Some((CLIENT, SECRET))
            )
            .await
            .1,
            json!({"error":expected})
        );
    }
    let allowed = f
        .post(
            &[
                ("grant_type", "client_credentials"),
                ("client_id", CLIENT),
                ("client_secret", SECRET),
                ("scope", "OR.Jobs.Read"),
            ],
            None,
        )
        .await
        .1;
    assert_eq!(issued_payload(&allowed)["aud"], "UiPath.Orchestrator");
    assert!(
        f.verifier
            .verify_access_token("catalog", allowed["access_token"].as_str().unwrap())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn matches_tenant_directory_and_rejects_invalid_reference_cases() {
    let f = Fixture::provider(None).await;
    let local = directory();
    let now = unix_now();
    let base = json!({"iss":f.issuer,"aud":"UiPath.Orchestrator","exp":now+180,"prt_id":PARTITION,"client_id":CLIENT,"scope":["jobs.read jobs.list","jobs.read"]});
    for (scheme, audience, subject, expected_user, app) in [
        (
            Scheme::User,
            "OrchestratorApiUserAccess",
            Some(SUBJECT),
            Some(42),
            None,
        ),
        (Scheme::S2S, "OrchestratorApiS2sAccess", None, None, None),
        (
            Scheme::OAuth,
            "UiPath.Orchestrator",
            Some(SUBJECT),
            Some(42),
            Some(63),
        ),
    ] {
        let mut claims = base.clone();
        claims["aud"] = json!(["another-api", audience]);
        if let Some(subject) = subject {
            claims["sub"] = json!(subject);
        }
        let auth = f
            .verifier
            .authenticate(scheme, &sign(&claims, "fixture"), &local)
            .await
            .unwrap();
        assert_eq!(
            auth.local,
            LocalIdentity {
                tenant_id: 21,
                user_id: expected_user,
                application_id: app
            }
        );
        assert_eq!(auth.token.scopes, ["jobs.read", "jobs.list"]);
    }
    for (field, value) in [
        ("iss", json!("https://wrong.example")),
        ("iss", json!([f.issuer])),
        ("aud", json!("OrchestratorApiS2sAccess")),
        ("exp", json!(now - 180)),
        ("exp", Value::Null),
        ("nbf", json!(now + 120)),
        ("prt_id", Value::Null),
        ("prt_id", json!("not-a-uuid")),
        ("prt_id", json!(Uuid::new_v4())),
        ("client_id", json!("unknown")),
        ("client_id", json!([CLIENT, CLIENT])),
        ("client_id", Value::Null),
        ("sub", json!(Uuid::new_v4())),
    ] {
        let mut claims = base.clone();
        claims[field] = value;
        assert_eq!(
            f.verifier
                .authenticate(Scheme::OAuth, &sign(&claims, "fixture"), &local)
                .await,
            Err(AuthError::InvalidToken),
            "{field}"
        );
    }
    let mut bytes = sign(&base, "fixture").into_bytes();
    let start = bytes.iter().rposition(|&b| b == b'.').unwrap() + 1;
    bytes[start] = if bytes[start] == b'A' { b'B' } else { b'A' };
    assert_eq!(
        f.verifier
            .verify(Scheme::OAuth, std::str::from_utf8(&bytes).unwrap())
            .await,
        Err(AuthError::InvalidToken)
    );
}

#[tokio::test]
async fn refreshes_unknown_kid_and_expires_removed_keys() {
    let kid = Arc::new(RwLock::new("old"));
    let count = Arc::new(AtomicUsize::new(0));
    let next_key = Arc::new(PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap());
    let f = Fixture::serve(|url| {
        let doc = json!({"issuer":url,"jwks_uri":format!("{url}/keys")});
        let kid = kid.clone();
        let count = count.clone();
        let replacement = next_key.clone();
        let key_handler = move || {
            let id = *kid.read().unwrap();
            let public = if id == "old" { key() } else { replacement.as_ref() };
            let jwk = json!({"kty":"RSA", "kid":id, "alg":"RS256", "n":URL_SAFE_NO_PAD.encode(public.n_bytes()), "e":URL_SAFE_NO_PAD.encode(public.e_bytes())});
            count.fetch_add(1, Ordering::SeqCst);
            async move { Json(json!({"keys":[jwk]})) }
        };
        Router::new()
            .route("/identity/.well-known/openid-configuration", get(move || async move { Json(doc) }))
            .route("/identity/keys", get(key_handler))
    }).await;
    let claims = json!({"iss":f.issuer,"exp":unix_now()+120,"aud":"catalog","scope":"read"});
    for _ in 0..2 {
        f.verifier
            .verify_access_token("catalog", &sign(&claims, "old"))
            .await
            .unwrap();
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
    *kid.write().unwrap() = "new";
    f.verifier
        .verify_access_token("catalog", &sign_with(&next_key, &claims, "new"))
        .await
        .unwrap();
    assert_eq!(
        f.verifier
            .verify_access_token("catalog", &sign(&claims, "new"))
            .await,
        Err(AuthError::InvalidToken)
    );
    for missing in ["old", "unknown"] {
        assert_eq!(
            f.verifier
                .verify_access_token("catalog", &sign(&claims, missing))
                .await,
            Err(AuthError::InvalidToken)
        );
    }
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[tokio::test]
#[ignore = "requires the marked SQL Server 23.4 schema clone seeded with tests/fixture_23_4.sql"]
async fn authenticates_clients_using_the_23_4_schema() {
    let f = Fixture::provider(Some("UIPATH_RUST_IDENTITY_TEST_SQL")).await;
    successful_grant(&f, 600).await;
    let publisher = ("port-catalog-publisher", "port-catalog-fixture-secret");
    for id in ["port-test-disabled", "port-test-expired"] {
        let denied = f
            .post(
                &[
                    ("grant_type", "client_credentials"),
                    ("scope", "OR.Jobs.Read"),
                ],
                Some((id, SECRET)),
            )
            .await;
        assert_eq!(
            denied,
            (StatusCode::BAD_REQUEST, json!({"error":"invalid_client"}))
        );
    }
    let sha512 = f
        .post(
            &[
                ("grant_type", "client_credentials"),
                ("scope", "OR.Jobs.Read"),
            ],
            Some(("port-sha512", publisher.1)),
        )
        .await;
    assert_eq!(sha512.0, StatusCode::OK);
    let signed = f
        .verifier
        .verify(Scheme::OAuth, sha512.1["access_token"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(signed.client_id.as_deref(), Some("port-sha512"));
    assert_eq!(
        f.post(
            &[
                ("grant_type", "client_credentials"),
                ("scope", "OR.Jobs.Read")
            ],
            Some(publisher)
        )
        .await
        .1,
        json!({"error":"invalid_scope"})
    );
    let result = f
        .post(
            &[
                ("grant_type", "client_credentials"),
                ("scope", "MB.Subscriber.ResourceCatalog"),
            ],
            Some(publisher),
        )
        .await
        .1;
    let token = result["access_token"].as_str().unwrap();
    assert_eq!(
        f.verifier
            .verify_access_token("catalog-s2s", token)
            .await
            .unwrap()
            .account_id
            .unwrap()
            .to_string(),
        ACCOUNT
    );
    assert_eq!(
        f.verifier.verify_access_token("catalog", token).await,
        Err(AuthError::InvalidToken)
    );
    assert_eq!(
        f.post(
            &[("grant_type", "client_credentials")],
            Some((CLIENT, "wrong"))
        )
        .await
        .1,
        json!({"error":"invalid_client"})
    );
}

#[tokio::test]
#[ignore = "requires the marked SQL Server 23.4 schema clone seeded with tests/fixture_23_4.sql"]
async fn introspection_checks_api_credentials_recipient_lifetime_and_allowed_scopes() {
    let f = Fixture::provider(Some("UIPATH_RUST_IDENTITY_TEST_SQL")).await;
    let endpoint = format!("{}/connect/introspect", f.issuer);
    let registered = (
        "UiPath.Orchestrator",
        "port-introspect-orchestrator-fixture",
    );
    let request = |id: &str, secret: &str, token: &str| {
        f.client
            .post(&endpoint)
            .basic_auth(id, Some(secret))
            .form(&[("token", token)])
            .send()
    };
    let issued = f
        .post(
            &[
                ("grant_type", "client_credentials"),
                ("scope", "OR.Jobs.Read RCS.FolderAuthorization"),
            ],
            Some((CLIENT, SECRET)),
        )
        .await
        .1;
    let token = issued["access_token"].as_str().unwrap();
    let response = request(registered.0, registered.1, token).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let checked: Value = response.json().await.unwrap();
    assert_eq!(checked["active"], true);
    assert_eq!(checked["scope"], "OR.Jobs.Read");
    assert_eq!(checked["client_id"], CLIENT);
    assert_eq!(checked["prt_id"], PARTITION);
    assert_eq!(checked["aud"].as_array().unwrap().len(), 2);
    let catalog: Value = f
        .client
        .post(&endpoint)
        .form(&[
            ("client_id", "catalog"),
            ("client_secret", "port-introspect-catalog-fixture"),
            ("token", token),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(catalog["scope"], "RCS.FolderAuthorization");
    for (id, secret) in [
        (CLIENT, SECRET),
        (registered.0, "port-introspect-expired-fixture"),
        ("catalog", registered.1),
    ] {
        let denied = request(id, secret, token).await.unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
        assert!(denied.bytes().await.unwrap().is_empty());
    }
    let missing = f
        .client
        .post(&endpoint)
        .basic_auth(registered.0, Some(registered.1))
        .form(&[("token_type_hint", "access_token")])
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        missing.json::<Value>().await.unwrap(),
        json!({"error":"missing_token"})
    );
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some("fixture".into());
    header.typ = Some("at+jwt".into());
    let now = unix_now();
    let base = json!({"iss":f.issuer,"aud":registered.0,"exp":now+300,"client_id":CLIENT,"scope":"OR.Jobs.Read"});
    for (field, value) in [
        ("iss", json!("https://different.example")),
        ("aud", json!("catalog")),
        ("exp", json!(now - 1)),
        ("nbf", json!(now + 120)),
        ("scope", json!("RCS.FolderAuthorization")),
    ] {
        let mut claims = base.clone();
        claims[field] = value;
        let candidate = sign_header(key(), &claims, &header);
        let inactive = request(registered.0, registered.1, &candidate)
            .await
            .unwrap();
        assert_eq!(inactive.status(), StatusCode::OK);
        assert_eq!(
            inactive.json::<Value>().await.unwrap(),
            json!({"active":false}),
            "{field}"
        );
    }
    let signed = sign_header(key(), &base, &header);
    let (prefix, sig) = signed.rsplit_once('.').unwrap();
    let wrong_signature = format!(
        "{prefix}.{}{rest}",
        if sig.starts_with('A') { 'B' } else { 'A' },
        rest = &sig[1..]
    );
    header.kid = Some("different-key".into());
    for invalid in [
        wrong_signature,
        sign_header(key(), &base, &header),
        sign(&base, "fixture"),
        "opaque-reference-token".to_owned(),
    ] {
        let inactive = request(registered.0, registered.1, &invalid).await.unwrap();
        assert_eq!(inactive.status(), StatusCode::OK);
        assert_eq!(
            inactive.json::<Value>().await.unwrap(),
            json!({"active":false})
        );
    }
}

#[tokio::test]
#[ignore = "requires the marked SQL Server 23.4 schema clone seeded with tests/fixture_23_4.sql"]
async fn oidc_authorization_code_pkce_refresh_and_ropc_flow() {
    let f = Fixture::provider(Some("UIPATH_RUST_IDENTITY_TEST_SQL")).await;
    let meta: Value = f
        .client
        .get(format!("{}/.well-known/openid-configuration", f.issuer))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        meta["authorization_endpoint"],
        format!("{}/connect/authorize", f.issuer)
    );
    assert_eq!(
        meta["code_challenge_methods_supported"],
        json!(["S256"])
    );

    let pkce_client = "744bb958-ae15-4d8d-8a0a-9d480d73e00d";
    let verifier = "test_pkce_verifier_string_with_at_least_43_chars_12345";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let port = f.issuer.rsplit_once(':').unwrap().1.split('/').next().unwrap();
    let redirect_uri = format!("https://localhost:{port}/oidc/login");
    let auth_url = format!(
        "{}/connect/authorize?client_id={pkce_client}&redirect_uri={}&response_type=code&scope={}&state=st1&nonce=nc1&code_challenge={challenge}&code_challenge_method=S256&acr_values=tenant:RustPortTest",
        f.issuer,
        redirect_uri,
        "openid%20profile%20email%20offline_access%20OrchestratorApiUserAccess"
    );
    let r1 = f.client.get(&auth_url).send().await.unwrap();
    assert_eq!(r1.status(), StatusCode::FOUND);
    let login_loc = r1.headers()["location"].to_str().unwrap().to_owned();
    assert!(login_loc.contains("/Account/Login?"));

    let origin = format!("https://localhost:{port}");
    let r2 = f
        .client
        .post(format!("{}/Account/Login", f.issuer))
        .form(&[
            ("tenant", "RustPortTest"),
            ("username", "port-admin"),
            ("password", "PortTestUser!23"),
            ("ReturnUrl", &format!("/identity/connect/authorize?{}", auth_url.split_once('?').unwrap().1)),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::FOUND);
    let session_cookie = r2.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let cb_loc = r2.headers()["location"].to_str().unwrap().to_owned();
    assert!(cb_loc.starts_with(&redirect_uri), "{cb_loc}");
    let cb_url = Url::parse(&cb_loc).unwrap();
    let code = cb_url
        .query_pairs()
        .find_map(|(k, v)| (k == "code").then(|| v.into_owned()))
        .unwrap();

    // Reuse session cookie without re-posting credentials.
    let r_sso = f
        .client
        .get(&auth_url)
        .header("cookie", &session_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r_sso.status(), StatusCode::FOUND);
    assert!(r_sso.headers()["location"].to_str().unwrap().starts_with(&redirect_uri));
    let _ = origin;

    // Wrong verifier must fail.
    let (bad_st, bad_body) = f
        .post(
            &[
                ("grant_type", "authorization_code"),
                ("client_id", pkce_client),
                ("code", &code),
                ("redirect_uri", &redirect_uri),
                ("code_verifier", "wrong_verifier_with_more_than_43_characters_padding"),
            ],
            None,
        )
        .await;
    assert_eq!(bad_st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_body["error"], "invalid_grant");

    // Re-issue fresh code and exchange with matching PKCE verifier.
    let r_code = f
        .client
        .get(&auth_url)
        .header("cookie", &session_cookie)
        .send()
        .await
        .unwrap();
    let code2 = Url::parse(r_code.headers()["location"].to_str().unwrap())
        .unwrap()
        .query_pairs()
        .find_map(|(k, v)| (k == "code").then(|| v.into_owned()))
        .unwrap();
    let (ok_st, tokens) = f
        .post(
            &[
                ("grant_type", "authorization_code"),
                ("client_id", pkce_client),
                ("code", &code2),
                ("redirect_uri", &redirect_uri),
                ("code_verifier", verifier),
            ],
            None,
        )
        .await;
    assert_eq!(ok_st, StatusCode::OK, "{tokens}");
    let access_token = tokens["access_token"].as_str().unwrap();
    let user_id = f.verifier.verify(Scheme::User, access_token).await.unwrap();
    assert_eq!(user_id.partition_id.to_string(), PARTITION);
    assert_eq!(user_id.subject.as_deref(), Some(SUBJECT));
    assert!(tokens["id_token"].as_str().is_some());
    let refresh_token = tokens["refresh_token"].as_str().unwrap();

    let (ref_st, refreshed) = f
        .post(
            &[
                ("grant_type", "refresh_token"),
                ("client_id", pkce_client),
                ("refresh_token", refresh_token),
            ],
            None,
        )
        .await;
    assert_eq!(ref_st, StatusCode::OK, "{refreshed}");
    f.verifier
        .verify(Scheme::User, refreshed["access_token"].as_str().unwrap())
        .await
        .unwrap();

    let ui: Value = f
        .client
        .get(format!("{}/connect/userinfo", f.issuer))
        .bearer_auth(access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ui["sub"], SUBJECT);
    assert_eq!(ui["preferred_username"], "port-admin");

    // ROPC grant (`Orchestrator.Ropc`)
    let (ropc_st, ropc) = f
        .post(
            &[
                ("grant_type", "password"),
                ("client_id", "4d7f2bf2-9093-4959-9d52-b4a660f1485f"),
                ("username", "port-admin"),
                ("password", "PortTestUser!23"),
                ("tenant", "RustPortTest"),
                ("scope", "OrchestratorApiUserAccess"),
            ],
            None,
        )
        .await;
    assert_eq!(ropc_st, StatusCode::OK, "{ropc}");
    let ropc_id = f
        .verifier
        .verify(Scheme::User, ropc["access_token"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(ropc_id.subject.as_deref(), Some(SUBJECT));
}
