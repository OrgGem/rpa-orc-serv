//! NuGet v3 protocol server (`/nuget/v3/{feedId}/...`) verified against UiPath.Orchestrator.NuGet3.Server.dll 23.4.0.
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Multipart, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    access::{ApiError, extract_bearer},
    packages::{
        ensure_tenant_feeds, extract_nuspec_from_nupkg, ingest_package, normalize_version,
        parse_dependencies_column, safe_storage_path,
    },
    robots_service::authenticate_machine,
    service::{App, Services},
};

pub fn routes() -> Router<App> {
    let publish = put(push_package).layer(DefaultBodyLimit::max(101 * 1024 * 1024));
    Router::new()
        .route("/nuget/v3/index.json", get(default_index))
        .route("/nuget/v3/{feed}/index.json", get(feed_index))
        .route("/nuget/v3/{tenant}/{feed}/index.json", get(named_feed_index))
        .route("/nuget/v3/{feed}/search", get(search))
        .route("/nuget/v3/{feed}/packages", publish.clone())
        .route("/nuget/v3/{feed}/packages/", publish)
        .route(
            "/nuget/v3/{feed}/packages/{id}/index.json",
            get(package_versions),
        )
        .route(
            "/nuget/v3/{feed}/packages/{id}/{version}/{file}",
            get(download_package_file),
        )
        .route(
            "/nuget/v3/{feed}/registration/{id}/index.json",
            get(registration_index),
        )
        .route(
            "/nuget/v3/{feed}/registration/{id}/{version}",
            get(registration_leaf),
        )
}

#[derive(Clone, Debug)]
struct FeedInfo {
    id: Uuid,
    tenant_id: Option<i32>,
    purpose: i32,
    is_public: bool,
    api_key: Option<String>,
}

fn feed_not_found() -> Response {
    let body = json!({
        "code": "FeedNotFound",
        "message": "Feed does not exist or current user does not have access"
    });
    let mut resp = (StatusCode::NOT_FOUND, Json(body)).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp
}

async fn load_feed(s: &Services, feed_id: Uuid) -> Result<FeedInfo, Response> {
    let mut db = s.db.connect().await.map_err(|_| feed_not_found())?;
    let row = db
        .query(
            "SELECT TenantId, Purpose, IsPublic, ApiKey
             FROM dbo.PackageFeeds
             WHERE Id=@P1 AND IsDeleted=0",
            &[&feed_id],
        )
        .await
        .map_err(|_| feed_not_found())?
        .into_row()
        .await
        .map_err(|_| feed_not_found())?
        .ok_or_else(feed_not_found)?;
    Ok(FeedInfo {
        id: feed_id,
        tenant_id: row.get("TenantId"),
        purpose: row.get::<i32, _>("Purpose").unwrap_or(1),
        is_public: row.get::<bool, _>("IsPublic").unwrap_or(false),
        api_key: row.get::<&str, _>("ApiKey").map(str::to_owned),
    })
}

async fn authorize_feed(
    s: &Services,
    headers: &HeaderMap,
    feed: &FeedInfo,
    write: bool,
    robot_request: Option<(&str, Option<&str>)>,
) -> Result<(), Response> {
    if !write && feed.is_public {
        return Ok(());
    }
    // 1. NuGet ApiKey header (for nuget push / feed key auth)
    if let Some(api_key) = headers
        .get("x-nuget-apikey")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        if feed.api_key.as_deref() == Some(api_key) {
            return Ok(());
        }
        // Check if it is a valid Machine LicenseKey in the feed's tenant
        if let Ok(mut db) = s.db.connect().await
            && let Ok(stream) = db
                .query(
                    "SELECT TenantId FROM dbo.Machines WHERE LicenseKey=@P1 AND IsDeleted=0",
                    &[&api_key],
                )
                .await
            && let Ok(Some(row)) = stream.into_row().await
        {
            let m_tenant: i32 = row.get("TenantId").unwrap_or(-1);
            if !write && (feed.tenant_id.is_none() || feed.tenant_id == Some(m_tenant)) {
                return Ok(());
            }
        }
    }

    // 2. Machine auth (`X-ROBOT-LICENSE` or Machine OAuth `Bearer` JWT `client_template_type=0`)
    if !write && let Ok(ctx) = authenticate_machine(s, headers, None, None).await {
        if feed.tenant_id.is_none() || feed.tenant_id == Some(ctx.tenant_id) {
            return Ok(());
        }
        return Err(feed_not_found());
    }

    if !write && let Some((package, version)) = robot_request
        && let Ok(Some(token)) = extract_bearer(headers)
        && let Ok(actor) = s.verifier.verify(orchestrator_identity::Scheme::OAuth, &token).await
        && actor.scopes.iter().any(|scope| scope == "Orchestrator")
        && let Some(subject) = actor.subject.as_deref().and_then(|v| Uuid::parse_str(v).ok())
    {
        let mut db = s.db.connect().await.map_err(|_| feed_not_found())?;
        let folders = db.query(include_str!("robots_service/robot_package.sql"),
            &[&actor.partition_id, &subject, &actor.client_id.as_deref(), &feed.id, &package, &version])
            .await.map_err(|_| feed_not_found())?.into_first_result().await.map_err(|_| feed_not_found())?;
        for row in folders {
            let folder: Uuid = row.get("FolderKey").ok_or_else(feed_not_found)?;
            if orchestrator_sql::has_folder_permission(&s.db, actor.partition_id, folder, None,
                Some(subject), "FolderPackages.View").await.map_err(|_| feed_not_found())? {
                return Ok(());
            }
        }
        return Err(feed_not_found());
    }

    // 3. Standard User/OAuth Bearer token (`OR.Execution`)
    if let Ok(Some(_)) = extract_bearer(headers) {
        let scope = if write {
            "OR.Execution.Write"
        } else {
            "OR.Execution.Read"
        };
        let perms: &[&str] = match (feed.purpose, write) {
            (2, false) => &["Libraries.View"],
            (2, true) => &["Libraries.Create", "Libraries.Edit"],
            (_, false) => &["Packages.View", "Processes.View"],
            (_, true) => &["Packages.Create", "Packages.Edit"],
        };
        if let Ok(access) = s.tenant_access(headers, scope, perms).await {
            if feed.tenant_id.is_none() && !write {
                return Ok(());
            }
            if feed.tenant_id == Some(access.tenant_id) {
                return Ok(());
            }
        }
    }

    Err(feed_not_found())
}

fn service_index_json(base: &str, feed_id: Uuid) -> Value {
    let prefix = format!("{}/nuget/v3/{feed_id}", base.trim_end_matches('/'));
    json!({
        "version": "3.0.0",
        "resources": [
            {"@id": format!("{prefix}/search"), "@type": "SearchQueryService"},
            {"@id": format!("{prefix}/search"), "@type": "SearchQueryService/3.0.0-beta"},
            {"@id": format!("{prefix}/packages/"), "@type": "PackageBaseAddress/3.0.0"},
            {"@id": format!("{prefix}/registration/"), "@type": "RegistrationsBaseUrl"},
            {"@id": format!("{prefix}/registration/"), "@type": "RegistrationsBaseUrl/3.0.0-beta"},
            {"@id": format!("{prefix}/packages/"), "@type": "PackagePublish/2.0.0"}
        ]
    })
}

async fn default_index(State(s): State<App>, headers: HeaderMap) -> Result<Response, Response> {
    let tenant_id = if let Ok(ctx) = authenticate_machine(&s, &headers, None, None).await {
        ctx.tenant_id
    } else if let Ok(access) = s
        .tenant_access(&headers, "OR.Execution.Read", &["Packages.View", "Processes.View"])
        .await
    {
        access.tenant_id
    } else {
        return Err(feed_not_found());
    };
    let mut db = s.db.connect().await.map_err(|_| feed_not_found())?;
    let (feed_id, _) = ensure_tenant_feeds(&mut db, tenant_id)
        .await
        .map_err(|_| feed_not_found())?;
    Ok((StatusCode::OK, Json(service_index_json(&s.base, feed_id))).into_response())
}

async fn feed_index(
    State(s): State<App>,
    headers: HeaderMap,
    Path(feed_id): Path<Uuid>,
) -> Result<Response, Response> {
    let feed = load_feed(&s, feed_id).await?;
    authorize_feed(&s, &headers, &feed, false, Some(("", None))).await?;
    Ok((StatusCode::OK, Json(service_index_json(&s.base, feed.id))).into_response())
}

async fn named_feed_index(
    State(s): State<App>,
    headers: HeaderMap,
    Path((tenant_name, feed_name)): Path<(String, String)>,
) -> Result<Response, Response> {
    let mut db = s.db.connect().await.map_err(|_| feed_not_found())?;
    let norm_feed = feed_name.trim().to_ascii_uppercase();
    let row = db
        .query(
            "SELECT pf.Id
             FROM dbo.PackageFeeds pf
             LEFT JOIN dbo.Tenants t ON t.Id=pf.TenantId AND t.IsActive=1 AND t.IsDeleted=0
             WHERE pf.IsDeleted=0 AND pf.NormalizedName=@P1
               AND (t.TenancyName=@P2 OR t.Name=@P2)",
            &[&norm_feed, &tenant_name.trim()],
        )
        .await
        .map_err(|_| feed_not_found())?
        .into_row()
        .await
        .map_err(|_| feed_not_found())?
        .ok_or_else(feed_not_found)?;
    let feed_id: Uuid = row.get("Id").ok_or_else(feed_not_found)?;
    let feed = load_feed(&s, feed_id).await?;
    authorize_feed(&s, &headers, &feed, false, Some(("", None))).await?;
    Ok((StatusCode::OK, Json(service_index_json(&s.base, feed.id))).into_response())
}

async fn package_versions(
    State(s): State<App>,
    headers: HeaderMap,
    Path((feed_id, id)): Path<(Uuid, String)>,
) -> Result<Response, Response> {
    let feed = load_feed(&s, feed_id).await?;
    authorize_feed(&s, &headers, &feed, false, Some((&id, None))).await?;
    let norm_id = id.trim().to_ascii_lowercase();
    let mut db = s.db.connect().await.map_err(|_| feed_not_found())?;
    let rows = db
        .query(
            "SELECT NormalizedVersion
             FROM dbo.PackageDefinitions
             WHERE FeedId=@P1 AND NormalizedId=@P2 AND IsDeleted=0 AND Listed=1
             ORDER BY ComparableVersion ASC, Id ASC",
            &[&feed.id, &norm_id],
        )
        .await
        .map_err(|_| feed_not_found())?
        .into_first_result()
        .await
        .map_err(|_| feed_not_found())?;
    let versions: Vec<String> = rows
        .into_iter()
        .filter_map(|r| r.get::<&str, _>("NormalizedVersion").map(str::to_owned))
        .collect();
    if versions.is_empty() {
        return Err((StatusCode::NOT_FOUND, Json(json!({"code":"PackageNotFound"}))).into_response());
    }
    Ok((StatusCode::OK, Json(json!({"versions": versions}))).into_response())
}

async fn download_package_file(
    State(s): State<App>,
    headers: HeaderMap,
    Path((feed_id, id, version, file)): Path<(Uuid, String, String, String)>,
) -> Result<Response, Response> {
    let feed = load_feed(&s, feed_id).await?;
    authorize_feed(&s, &headers, &feed, false, Some((&id, Some(&version)))).await?;
    let norm_id = id.trim().to_ascii_lowercase();
    let Ok((norm_ver, _, _, _)) = normalize_version(&version) else {
        return Err(StatusCode::NOT_FOUND.into_response());
    };
    let mut db = s.db.connect().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?;
    let row = db
        .query(
            "SELECT Id, FullPath
             FROM dbo.PackageDefinitions
             WHERE FeedId=@P1 AND NormalizedId=@P2 AND NormalizedVersion=@P3 AND IsDeleted=0",
            &[&feed.id, &norm_id, &norm_ver],
        )
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?
        .into_row()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let pkg_db_id: i64 = row.get("Id").ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let rel_path = row
        .get::<&str, _>("FullPath")
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let full_path = safe_storage_path(&s.package_storage_dir, rel_path)
        .map_err(|_| StatusCode::NOT_FOUND.into_response())?;
    let bytes = tokio::fs::read(&full_path)
        .await
        .map_err(|_| StatusCode::NOT_FOUND.into_response())?;

    let lower_file = file.to_ascii_lowercase();
    if lower_file.ends_with(".nuspec") {
        let nuspec = extract_nuspec_from_nupkg(&bytes)
            .map_err(|_| StatusCode::NOT_FOUND.into_response())?;
        return Ok((
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/xml; charset=utf-8"),
            )],
            nuspec,
        )
            .into_response());
    }
    if lower_file.ends_with(".nupkg") {
        let _ = db
            .execute(
                "UPDATE dbo.PackageDefinitions SET DownloadCount = DownloadCount + 1 WHERE Id=@P1",
                &[&pkg_db_id],
            )
            .await;
        return Ok((
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            )],
            bytes,
        )
            .into_response());
    }
    Err(StatusCode::NOT_FOUND.into_response())
}

fn registration_entry(base: &str, feed_id: Uuid, row: &orchestrator_sql::tiberius::Row) -> Value {
    let id = row.get::<&str, _>("Identifier").unwrap_or_default();
    let norm_id = row.get::<&str, _>("NormalizedId").unwrap_or_default();
    let ver = row.get::<&str, _>("Version").unwrap_or_default();
    let norm_ver = row.get::<&str, _>("NormalizedVersion").unwrap_or_default();
    let prefix = format!("{}/nuget/v3/{feed_id}", base.trim_end_matches('/'));
    let leaf_url = format!("{prefix}/registration/{norm_id}/{norm_ver}.json");
    let content_url = format!("{prefix}/packages/{norm_id}/{norm_ver}/{norm_id}.{norm_ver}.nupkg");
    let dep_groups = parse_dependencies_column(row.get::<&str, _>("Dependencies"));
    let tags: Vec<&str> = row
        .get::<&str, _>("Tags")
        .unwrap_or("")
        .split([' ', ','])
        .filter(|s| !s.is_empty())
        .collect();
    json!({
        "@id": leaf_url,
        "packageContent": content_url,
        "catalogEntry": {
            "@id": leaf_url,
            "id": id,
            "version": ver,
            "authors": row.get::<&str, _>("Authors").unwrap_or(""),
            "description": row.get::<&str, _>("Description").unwrap_or(""),
            "summary": row.get::<&str, _>("Summary").unwrap_or(""),
            "title": row.get::<&str, _>("Title").unwrap_or(id),
            "listed": row.get::<bool, _>("Listed").unwrap_or(true),
            "packageContent": content_url,
            "published": row.get::<&str, _>("PublishedIso").unwrap_or("1970-01-01T00:00:00Z"),
            "requireLicenseAcceptance": row.get::<bool, _>("RequireLicenseAcceptance").unwrap_or(false),
            "tags": tags,
            "dependencyGroups": dep_groups,
        }
    })
}

async fn registration_index(
    State(s): State<App>,
    headers: HeaderMap,
    Path((feed_id, id)): Path<(Uuid, String)>,
) -> Result<Response, Response> {
    let feed = load_feed(&s, feed_id).await?;
    authorize_feed(&s, &headers, &feed, false, Some((&id, None))).await?;
    let norm_id = id.trim().to_ascii_lowercase();
    let mut db = s.db.connect().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?;
    let rows = db
        .query(
            "SELECT Identifier, NormalizedId, Version, NormalizedVersion, Authors, Description,
                    Summary, Title, Listed, RequireLicenseAcceptance, Tags, Dependencies, DownloadCount,
                    CONVERT(varchar(33), Published, 127) + 'Z' AS PublishedIso
             FROM dbo.PackageDefinitions
             WHERE FeedId=@P1 AND NormalizedId=@P2 AND IsDeleted=0
             ORDER BY ComparableVersion ASC, Id ASC",
            &[&feed.id, &norm_id],
        )
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?
        .into_first_result()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?;
    if rows.is_empty() {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    let lower = rows[0].get::<&str, _>("NormalizedVersion").unwrap_or_default().to_owned();
    let upper = rows[rows.len() - 1]
        .get::<&str, _>("NormalizedVersion")
        .unwrap_or_default()
        .to_owned();
    let total_downloads: i64 = rows
        .iter()
        .map(|r| i64::from(r.get::<i32, _>("DownloadCount").unwrap_or(0)))
        .sum();
    let items: Vec<Value> = rows
        .iter()
        .map(|r| registration_entry(&s.base, feed.id, r))
        .collect();
    let prefix = format!("{}/nuget/v3/{}", s.base.trim_end_matches('/'), feed.id);
    let page_url = format!("{prefix}/registration/{norm_id}/index.json#page/{lower}/{upper}");
    let body = json!({
        "count": 1,
        "totalDownloads": total_downloads,
        "items": [{
            "@id": page_url,
            "count": items.len(),
            "lower": lower,
            "upper": upper,
            "items": items
        }]
    });
    Ok((StatusCode::OK, Json(body)).into_response())
}

async fn registration_leaf(
    State(s): State<App>,
    headers: HeaderMap,
    Path((feed_id, id, version_segment)): Path<(Uuid, String, String)>,
) -> Result<Response, Response> {
    let feed = load_feed(&s, feed_id).await?;
    authorize_feed(&s, &headers, &feed, false, Some((&id, Some(version_segment.trim_end_matches(".json"))))).await?;
    let version = version_segment
        .strip_suffix(".json")
        .unwrap_or(&version_segment);
    let Ok((norm_ver, _, _, _)) = normalize_version(version) else {
        return Err(StatusCode::NOT_FOUND.into_response());
    };
    let norm_id = id.trim().to_ascii_lowercase();
    let mut db = s.db.connect().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?;
    let row = db
        .query(
            "SELECT Identifier, NormalizedId, Version, NormalizedVersion, Authors, Description,
                    Summary, Title, Listed, RequireLicenseAcceptance, Tags, Dependencies, DownloadCount,
                    CONVERT(varchar(33), Published, 127) + 'Z' AS PublishedIso
             FROM dbo.PackageDefinitions
             WHERE FeedId=@P1 AND NormalizedId=@P2 AND NormalizedVersion=@P3 AND IsDeleted=0",
            &[&feed.id, &norm_id, &norm_ver],
        )
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?
        .into_row()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let entry = registration_entry(&s.base, feed.id, &row);
    let prefix = format!("{}/nuget/v3/{}", s.base.trim_end_matches('/'), feed.id);
    let body = json!({
        "@id": entry["@id"],
        "listed": row.get::<bool, _>("Listed").unwrap_or(true),
        "downloads": row.get::<i32, _>("DownloadCount").unwrap_or(0),
        "packageContent": entry["packageContent"],
        "published": row.get::<&str, _>("PublishedIso").unwrap_or("1970-01-01T00:00:00Z"),
        "registration": format!("{prefix}/registration/{norm_id}/index.json"),
        "catalogEntry": entry["catalogEntry"],
    });
    Ok((StatusCode::OK, Json(body)).into_response())
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    skip: Option<i64>,
    take: Option<i64>,
    prerelease: Option<bool>,
}

async fn search(
    State(s): State<App>,
    headers: HeaderMap,
    Path(feed_id): Path<Uuid>,
    Query(query): Query<SearchQuery>,
) -> Result<Response, Response> {
    let feed = load_feed(&s, feed_id).await?;
    authorize_feed(&s, &headers, &feed, false, None).await?;
    let pattern = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| format!("%{q}%"));
    let skip = query.skip.unwrap_or(0).max(0);
    let take = query.take.unwrap_or(20).clamp(1, 100);
    let include_pre: i32 = i32::from(query.prerelease.unwrap_or(false));
    let mut db = s.db.connect().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?;
    let rows = db
        .query(
            "WITH ranked AS (
                SELECT *, ROW_NUMBER() OVER (PARTITION BY NormalizedId ORDER BY ComparableVersion DESC, Id DESC) AS rn
                FROM dbo.PackageDefinitions
                WHERE FeedId=@P1 AND IsDeleted=0 AND Listed=1
                  AND (@P2 = 1 OR IsPrerelease=0)
                  AND (@P3 IS NULL OR Identifier LIKE @P3 OR Title LIKE @P3 OR Description LIKE @P3)
            )
            SELECT Identifier, NormalizedId, Version, NormalizedVersion, Title, Description, Summary, Authors, Tags, DownloadCount
            FROM ranked
            WHERE rn = 1
            ORDER BY Identifier ASC
            OFFSET @P4 ROWS FETCH NEXT @P5 ROWS ONLY",
            &[&feed.id, &include_pre, &pattern.as_deref(), &skip, &take],
        )
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?
        .into_first_result()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())?;
    let prefix = format!("{}/nuget/v3/{}", s.base.trim_end_matches('/'), feed.id);
    let mut data = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = row.get::<&str, _>("Identifier").unwrap_or_default();
        let norm_id = row.get::<&str, _>("NormalizedId").unwrap_or_default();
        let ver = row.get::<&str, _>("Version").unwrap_or_default();
        let norm_ver = row.get::<&str, _>("NormalizedVersion").unwrap_or_default();
        let authors: Vec<&str> = row
            .get::<&str, _>("Authors")
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let reg_url = format!("{prefix}/registration/{norm_id}/index.json");
        let leaf_url = format!("{prefix}/registration/{norm_id}/{norm_ver}.json");
        let downloads = i64::from(row.get::<i32, _>("DownloadCount").unwrap_or(0));
        data.push(json!({
            "registration": reg_url,
            "id": id,
            "version": ver,
            "title": row.get::<&str, _>("Title").unwrap_or(id),
            "description": row.get::<&str, _>("Description").unwrap_or(""),
            "summary": row.get::<&str, _>("Summary").unwrap_or(""),
            "authors": authors,
            "totalDownloads": downloads,
            "versions": [{"@id": leaf_url, "version": ver, "downloads": downloads}]
        }));
    }
    Ok((
        StatusCode::OK,
        Json(json!({"totalHits": data.len(), "data": data})),
    )
        .into_response())
}

async fn push_package(
    State(s): State<App>,
    headers: HeaderMap,
    Path(feed_id): Path<Uuid>,
    request: Request,
) -> Result<Response, Response> {
    let feed = load_feed(&s, feed_id).await?;
    authorize_feed(&s, &headers, &feed, true, None).await?;
    let is_multipart = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("multipart/form-data"));
    let bytes = if is_multipart {
        use axum::extract::FromRequest;
        let mut mp = Multipart::from_request(request, &s)
            .await
            .map_err(|_| ApiError::bad("Invalid multipart upload.").into_response())?;
        let mut found = None;
        while let Some(field) = mp
            .next_field()
            .await
            .map_err(|_| ApiError::bad("Invalid multipart field.").into_response())?
        {
            let data = field
                .bytes()
                .await
                .map_err(|_| ApiError::bad("Failed reading package bytes.").into_response())?;
            if !data.is_empty() {
                found = Some(data.to_vec());
                break;
            }
        }
        found.ok_or_else(|| ApiError::bad("Missing package payload.").into_response())?
    } else {
        use axum::extract::FromRequest;
        let b = Bytes::from_request(request, &s)
            .await
            .map_err(|_| ApiError::bad("Failed reading package body.").into_response())?;
        b.to_vec()
    };
    let default_pt = if feed.purpose == 2 { 2 } else { 1 };
    ingest_package(&s, feed.id, feed.tenant_id, &bytes, default_pt)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok(StatusCode::CREATED.into_response())
}
