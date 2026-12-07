//! NuGet `.nupkg` inspection, blob storage, `PackageFeeds`, `Processes`, and `Libraries` OData APIs.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, Query, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use orchestrator_sql::{Connection, DbError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
    path::{Path as FsPath, PathBuf},
};
use url::form_urlencoded;
use uuid::Uuid;
use zip::ZipArchive;

use crate::{
    access::{ApiError, has_folder_selector},
    odata::{Options, string_literal},
    service::{App, Services},
};

const MAX_PACKAGE_BYTES: usize = 100 * 1024 * 1024;
const MAX_METADATA_ENTRY_BYTES: u64 = 32 * 1024 * 1024;

const PROCESS_PROPERTIES: &[&str] = &[
    "IsActive",
    "Arguments",
    "SupportsMultipleEntryPoints",
    "MainEntryPointPath",
    "RequiresUserInteraction",
    "IsAttended",
    "TargetFramework",
    "Title",
    "Version",
    "Key",
    "Description",
    "Published",
    "IsLatestVersion",
    "ReleaseNotes",
    "Authors",
    "ProjectType",
    "Tags",
    "IsCompiled",
    "LicenseUrl",
    "ProjectUrl",
    "Id",
];

const LIBRARY_PROPERTIES: &[&str] = &[
    "Created",
    "LastUpdated",
    "Owners",
    "IconUrl",
    "Summary",
    "PackageSize",
    "IsPrerelease",
    "Title",
    "Version",
    "Key",
    "Description",
    "Published",
    "IsLatestVersion",
    "ReleaseNotes",
    "Authors",
    "ProjectType",
    "Tags",
    "IsCompiled",
    "LicenseUrl",
    "ProjectUrl",
    "Id",
];

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/PackageFeeds/GetFolderFeed", get(get_folder_feed))
        .route("/api/PackageFeeds/GetFeeds", get(get_feeds))
        .route("/api/PackageFeeds/GetAccessibleFeeds", get(get_feeds))
        .route("/odata/Processes", get(list_processes))
        .route(
            "/odata/Processes/UiPath.Server.Configuration.OData.UploadPackage",
            post(upload_process).layer(DefaultBodyLimit::max(MAX_PACKAGE_BYTES + 1024 * 1024)),
        )
        .route(
            "/odata/Processes/UiPath.Server.Configuration.OData.SetArguments",
            post(set_process_arguments),
        )
        .route(
            "/odata/Processes/{operation}",
            get(process_operation),
        )
        .route("/odata/Libraries", get(list_libraries))
        .route(
            "/odata/Libraries/UiPath.Server.Configuration.OData.UploadPackage",
            post(upload_library).layer(DefaultBodyLimit::max(MAX_PACKAGE_BYTES + 1024 * 1024)),
        )
        .route(
            "/odata/Libraries/{operation}",
            get(library_operation),
        )
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyItem {
    pub id: String,
    pub range: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyGroup {
    pub target_framework: String,
    pub dependencies: Vec<DependencyItem>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct EntryPointSeed {
    unique_id: String,
    path: String,
    input_arguments: Option<String>,
    output_arguments: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ParsedPackage {
    pub identifier: String,
    pub normalized_id: String,
    pub version: String,
    pub normalized_version: String,
    pub comparable_version: String,
    pub title: Option<String>,
    pub authors: String,
    pub owners: Option<String>,
    pub icon_url: Option<String>,
    pub license_url: Option<String>,
    pub project_url: Option<String>,
    pub require_license_acceptance: bool,
    pub description: Option<String>,
    pub summary: Option<String>,
    pub release_notes: Option<String>,
    pub language: Option<String>,
    pub tags: Option<String>,
    pub copyright: Option<String>,
    pub dependencies: Option<String>,
    pub package_size: i64,
    pub package_hash: String,
    pub is_prerelease: bool,
    pub is_semver2: bool,
    pub project_type: i32,
    pub target_framework: i32,
    pub main_entry_point_path: Option<String>,
    pub supports_multiple_entry_points: bool,
    pub requires_user_interaction: bool,
    pub is_attended: Option<bool>,
    pub input_arguments: Option<String>,
    pub output_arguments: Option<String>,
    pub project_json: Option<String>,
    entry_points: Vec<EntryPointSeed>,
}

fn valid_package_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn normalize_version(raw: &str) -> Result<(String, String, bool, bool), ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(ApiError::bad("Invalid NuGet package version."));
    }
    let (without_build, has_build) = match trimmed.split_once('+') {
        Some((left, _)) => (left, true),
        None => (trimmed, false),
    };
    let (ver_part, prerelease) = match without_build.split_once('-') {
        Some((left, right)) if !right.is_empty() => (left, Some(right.to_ascii_lowercase())),
        Some(_) => return Err(ApiError::bad("Invalid prerelease segment in version.")),
        None => (without_build, None),
    };
    let parts: Vec<&str> = ver_part.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return Err(ApiError::bad("Version must have 1 to 4 numeric components."));
    }
    let mut nums = [0u32; 4];
    for (i, part) in parts.iter().enumerate() {
        nums[i] = part
            .parse::<u32>()
            .map_err(|_| ApiError::bad("Invalid numeric segment in version."))?;
    }
    let base = if nums[3] == 0 {
        format!("{}.{}.{}", nums[0], nums[1], nums[2])
    } else {
        format!("{}.{}.{}.{}", nums[0], nums[1], nums[2], nums[3])
    };
    let normalized = match &prerelease {
        Some(pre) => format!("{base}-{pre}"),
        None => base,
    };
    let comparable = match &prerelease {
        Some(pre) => format!(
            "{:010} {:010} {:010} {:010} {}",
            nums[0], nums[1], nums[2], nums[3], pre
        ),
        None => format!(
            "{:010} {:010} {:010} {:010}.",
            nums[0], nums[1], nums[2], nums[3]
        ),
    };
    let is_prerelease = prerelease.is_some();
    let is_semver2 = has_build || prerelease.as_deref().is_some_and(|p| p.contains('.'));
    Ok((normalized, comparable, is_prerelease, is_semver2))
}

pub fn parse_dependencies_column(raw: Option<&str>) -> Vec<DependencyGroup> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return vec![];
    };
    let mut grouped: BTreeMap<String, Vec<DependencyItem>> = BTreeMap::new();
    for entry in raw.split('|') {
        let mut parts = entry.splitn(3, ':');
        let id = parts.next().unwrap_or("").trim();
        let version = parts.next().unwrap_or("").trim();
        let tf = parts.next().unwrap_or("").trim().to_owned();
        let list = grouped.entry(tf).or_default();
        if !id.is_empty() {
            list.push(DependencyItem {
                id: id.to_owned(),
                range: if version.is_empty() {
                    "[0.0.0, )".to_owned()
                } else {
                    version.to_owned()
                },
            });
        }
    }
    grouped
        .into_iter()
        .map(|(target_framework, dependencies)| DependencyGroup {
            target_framework,
            dependencies,
        })
        .collect()
}

fn read_zip_entry_capped(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    index: usize,
) -> Result<Vec<u8>, ApiError> {
    let mut file = archive
        .by_index(index)
        .map_err(|_| ApiError::bad("Corrupt .nupkg archive."))?;
    if file.size() > MAX_METADATA_ENTRY_BYTES {
        return Err(ApiError::bad("Package metadata entry exceeds size limit."));
    }
    let mut out = Vec::with_capacity(file.size().min(1024 * 1024) as usize);
    file.by_ref()
        .take(MAX_METADATA_ENTRY_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|_| ApiError::bad("Failed reading .nupkg entry."))?;
    if out.len() as u64 > MAX_METADATA_ENTRY_BYTES {
        return Err(ApiError::bad("Package metadata entry exceeds size limit."));
    }
    Ok(out)
}

pub fn parse_nupkg(bytes: &[u8], default_project_type: i32) -> Result<ParsedPackage, ApiError> {
    if bytes.is_empty() || bytes.len() > MAX_PACKAGE_BYTES {
        return Err(ApiError::bad("Package size must be between 1 byte and 100 MiB."));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| ApiError::bad("Invalid .nupkg ZIP archive."))?;
    let mut nuspec_index = None;
    let mut project_index = None;
    for i in 0..archive.len() {
        let file = archive
            .by_index(i)
            .map_err(|_| ApiError::bad("Corrupt .nupkg entry."))?;
        let name = file.name().replace('\\', "/");
        let lower = name.to_ascii_lowercase();
        if !name.contains('/') && lower.ends_with(".nuspec") {
            nuspec_index = Some(i);
        } else if matches!(lower.as_str(), "content/project.json" | "lib/net45/project.json") {
            project_index = Some(i);
        }
    }
    let nuspec_idx = nuspec_index.ok_or_else(|| ApiError::bad("Missing root .nuspec in .nupkg."))?;
    let nuspec_bytes = read_zip_entry_capped(&mut archive, nuspec_idx)?;
    let nuspec_str = std::str::from_utf8(&nuspec_bytes)
        .map_err(|_| ApiError::bad(".nuspec is not valid UTF-8."))?;
    let doc = roxmltree::Document::parse(nuspec_str)
        .map_err(|_| ApiError::bad("Invalid .nuspec XML."))?;
    let metadata = doc
        .descendants()
        .find(|n| n.has_tag_name("metadata"))
        .ok_or_else(|| ApiError::bad(".nuspec missing <metadata>."))?;

    let child_text = |tag: &str| -> Option<String> {
        metadata
            .children()
            .find(|n| n.is_element() && n.tag_name().name() == tag)
            .and_then(|n| n.text())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };

    let identifier = child_text("id")
        .filter(|id| valid_package_id(id))
        .ok_or_else(|| ApiError::bad("Invalid or missing package <id> in .nuspec."))?;
    let version = child_text("version")
        .ok_or_else(|| ApiError::bad("Missing package <version> in .nuspec."))?;
    let (normalized_version, comparable_version, is_prerelease, is_semver2) =
        normalize_version(&version)?;
    let normalized_id = identifier.to_ascii_lowercase();

    let mut dep_entries = Vec::new();
    if let Some(deps_node) = metadata
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "dependencies")
    {
        for child in deps_node.children().filter(|n| n.is_element()) {
            if child.tag_name().name() == "group" {
                let tf = child.attribute("targetFramework").unwrap_or("").trim();
                let mut group_deps = Vec::new();
                for dep in child
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "dependency")
                {
                    if let Some(id) = dep.attribute("id").map(str::trim).filter(|s| !s.is_empty()) {
                        let ver = dep.attribute("version").unwrap_or("").trim();
                        group_deps.push(format!("{id}:{ver}:{tf}"));
                    }
                }
                if group_deps.is_empty() {
                    dep_entries.push(format!("::{tf}"));
                } else {
                    dep_entries.extend(group_deps);
                }
            } else if child.tag_name().name() == "dependency"
                && let Some(id) = child
                    .attribute("id")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                let ver = child.attribute("version").unwrap_or("").trim();
                dep_entries.push(format!("{id}:{ver}:"));
            }
        }
    }
    let dependencies = (!dep_entries.is_empty()).then(|| dep_entries.join("|"));

    let mut project_type = default_project_type;
    let mut target_framework = 1i32; // Windows default
    let mut main_entry_point_path = if default_project_type == 1 {
        Some("Main.xaml".to_owned())
    } else {
        None
    };
    let mut supports_multiple_entry_points = false;
    let mut requires_user_interaction = false;
    let mut is_attended = Some(false);
    let mut input_arguments = None;
    let mut output_arguments = None;
    let mut project_json = None;
    let mut entry_points = Vec::new();

    if let Some(idx) = project_index {
        let pj_bytes = read_zip_entry_capped(&mut archive, idx)?;
        if let Ok(pj_text) = std::str::from_utf8(&pj_bytes)
            && let Ok(pj) = serde_json::from_str::<Value>(pj_text)
        {
            project_json = Some(pj_text.to_owned());
            if let Some(main) = pj.get("main").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                main_entry_point_path = Some(main.to_owned());
            }
            if let Some(tf) = pj.get("targetFramework").and_then(Value::as_str) {
                target_framework = match tf {
                    "Portable" | "Cross-Platform" => 2,
                    "Legacy" => 0,
                    _ => 1,
                };
            }
            if let Some(pt) = pj.get("projectType").and_then(Value::as_str) {
                project_type = match pt {
                    "Process" => 1,
                    "ProcessLibrary" | "Library" => 2,
                    "BusinessProcess" => 3,
                    "BusinessProcessLibrary" => 4,
                    "TestAutomationProcess" => 5,
                    _ => default_project_type,
                };
            }
            if let Some(rt) = pj.get("runtimeOptions") {
                if let Some(attended) = rt.get("isAttended").and_then(Value::as_bool) {
                    is_attended = Some(attended);
                }
                if let Some(req) = rt.get("requiresUserInteraction").and_then(Value::as_bool) {
                    requires_user_interaction = req;
                }
            }
            if let Some(eps) = pj.get("entryPoints").and_then(Value::as_array) {
                supports_multiple_entry_points = eps.len() > 1;
                for ep in eps {
                    let Some(path) = ep.get("filePath").and_then(Value::as_str) else {
                        continue;
                    };
                    let uid = ep
                        .get("uniqueId")
                        .and_then(Value::as_str)
                        .and_then(|s| Uuid::parse_str(s).ok())
                        .unwrap_or_else(Uuid::new_v4);
                    let ep_in = ep
                        .get("input")
                        .filter(|v| !v.is_null())
                        .map(|v| v.to_string());
                    let ep_out = ep
                        .get("output")
                        .filter(|v| !v.is_null())
                        .map(|v| v.to_string());
                    if input_arguments.is_none() {
                        input_arguments = ep_in.clone();
                    }
                    if output_arguments.is_none() {
                        output_arguments = ep_out.clone();
                    }
                    entry_points.push(EntryPointSeed {
                        unique_id: uid.to_string(),
                        path: path.to_owned(),
                        input_arguments: ep_in,
                        output_arguments: ep_out,
                    });
                }
            }
        }
    }

    if entry_points.is_empty()
        && let Some(ref main) = main_entry_point_path
    {
        entry_points.push(EntryPointSeed {
            unique_id: Uuid::new_v4().to_string(),
            path: main.clone(),
            input_arguments: input_arguments.clone(),
            output_arguments: output_arguments.clone(),
        });
    }

    let hash = STANDARD.encode(Sha512::digest(bytes));
    Ok(ParsedPackage {
        identifier,
        normalized_id,
        version,
        normalized_version,
        comparable_version,
        title: child_text("title"),
        authors: child_text("authors").unwrap_or_default(),
        owners: child_text("owners"),
        icon_url: child_text("iconUrl"),
        license_url: child_text("licenseUrl"),
        project_url: child_text("projectUrl"),
        require_license_acceptance: child_text("requireLicenseAcceptance")
            .is_some_and(|v| v.eq_ignore_ascii_case("true")),
        description: child_text("description"),
        summary: child_text("summary"),
        release_notes: child_text("releaseNotes"),
        language: child_text("language"),
        tags: child_text("tags"),
        copyright: child_text("copyright"),
        dependencies,
        package_size: bytes.len() as i64,
        package_hash: hash,
        is_prerelease,
        is_semver2,
        project_type,
        target_framework,
        main_entry_point_path,
        supports_multiple_entry_points,
        requires_user_interaction,
        is_attended,
        input_arguments,
        output_arguments,
        project_json,
        entry_points,
    })
}

pub fn extract_nuspec_from_nupkg(bytes: &[u8]) -> Result<Vec<u8>, ApiError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| ApiError::bad("Invalid .nupkg ZIP archive."))?;
    for i in 0..archive.len() {
        let name = archive
            .by_index(i)
            .map_err(|_| ApiError::bad("Corrupt .nupkg entry."))?
            .name()
            .replace('\\', "/");
        if !name.contains('/') && name.to_ascii_lowercase().ends_with(".nuspec") {
            return read_zip_entry_capped(&mut archive, i);
        }
    }
    Err(ApiError::missing())
}

pub async fn ensure_tenant_feeds(
    conn: &mut Connection,
    tenant_id: i32,
) -> Result<(Uuid, Uuid), ApiError> {
    let row = conn
        .query(include_str!("packages/ensure_feeds.sql"), &[&tenant_id])
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let proc_str = row
        .get::<&str, _>("ProcessesFeedId")
        .ok_or_else(ApiError::internal)?;
    let lib_str = row
        .get::<&str, _>("LibrariesFeedId")
        .ok_or_else(ApiError::internal)?;
    let proc_id = Uuid::parse_str(proc_str).map_err(|_| ApiError::internal())?;
    let lib_id = Uuid::parse_str(lib_str).map_err(|_| ApiError::internal())?;
    Ok((proc_id, lib_id))
}

pub async fn resolve_folder_processes_feed(
    conn: &mut Connection,
    tenant_id: i32,
    folder_id: i64,
) -> Result<Uuid, ApiError> {
    let (default_proc, _) = ensure_tenant_feeds(conn, tenant_id).await?;
    let row = conn
        .query(
            "SELECT TOP (1) LOWER(CONVERT(nvarchar(36), pf.Id)) AS FeedId
             FROM dbo.OrganizationUnitPackageFeeds oupf
             JOIN dbo.PackageFeeds pf ON pf.Id=oupf.PackageFeedId AND pf.IsDeleted=0
             WHERE oupf.TenantId=@P1 AND oupf.OrganizationUnitId=@P2 AND oupf.IsDeleted=0 AND pf.Purpose=1
             ORDER BY oupf.Id ASC",
            &[&tenant_id, &folder_id],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?;
    if let Some(row) = row
        && let Some(raw) = row.get::<&str, _>("FeedId")
        && let Ok(id) = Uuid::parse_str(raw)
    {
        return Ok(id);
    }
    Ok(default_proc)
}

pub fn safe_storage_path(root: &FsPath, rel: &str) -> Result<PathBuf, ApiError> {
    let clean = rel.replace('\\', "/");
    if clean.is_empty()
        || clean.starts_with('/')
        || clean.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return Err(ApiError::internal());
    }
    Ok(root.join(clean))
}

fn write_package_blob(root: &FsPath, rel: &str, bytes: &[u8]) -> Result<(), ApiError> {
    let dest = safe_storage_path(root, rel)?;
    let parent = dest.parent().ok_or_else(ApiError::internal)?;
    std::fs::create_dir_all(parent).map_err(|_| ApiError::internal())?;
    let mut file = std::fs::File::create_new(&dest).map_err(|_| ApiError::internal())?;
    if file.write_all(bytes).and_then(|_| file.sync_all()).is_err() {
        drop(file);
        let _ = std::fs::remove_file(&dest);
        return Err(ApiError::internal());
    }
    Ok(())
}

pub async fn ingest_package(
    s: &Services,
    feed_id: Uuid,
    tenant_id: Option<i32>,
    bytes: &[u8],
    default_project_type: i32,
) -> Result<ParsedPackage, ApiError> {
    let parsed = parse_nupkg(bytes, default_project_type)?;
    // Each publication owns its file, including a republish racing with a previous deletion.
    let rel_path = format!("{feed_id}/{}.nupkg", Uuid::new_v4().simple());
    let ep_json = serde_json::to_string(&parsed.entry_points).map_err(|_| ApiError::internal())?;

    let mut db = s.db.connect().await?;
    db.simple_query("BEGIN TRANSACTION")
        .await.map_err(DbError::from)?
        .into_results().await.map_err(DbError::from)?;
    let row = db
        .query(
            include_str!("packages/ingest.sql"),
            &[
                &feed_id,
                &tenant_id,
                &parsed.normalized_id,
                &parsed.identifier,
                &parsed.normalized_version,
                &parsed.version,
                &parsed.comparable_version,
                &parsed.title.as_deref(),
                &parsed.authors,
                &parsed.owners.as_deref(),
                &parsed.icon_url.as_deref(),
                &parsed.license_url.as_deref(),
                &parsed.project_url.as_deref(),
                &parsed.require_license_acceptance,
                &parsed.description.as_deref(),
                &parsed.summary.as_deref(),
                &parsed.release_notes.as_deref(),
                &parsed.language.as_deref(),
                &parsed.tags.as_deref(),
                &parsed.copyright.as_deref(),
                &parsed.is_semver2,
                &parsed.dependencies.as_deref(),
                &parsed.package_size,
                &parsed.package_hash,
                &rel_path,
                &parsed.is_prerelease,
                &parsed.input_arguments.as_deref(),
                &parsed.output_arguments.as_deref(),
                &parsed.project_type,
                &parsed.supports_multiple_entry_points,
                &parsed.requires_user_interaction,
                &parsed.project_json.as_deref(),
                &parsed.target_framework,
                &parsed.main_entry_point_path.as_deref(),
                &parsed.is_attended,
                &ep_json,
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => {
            write_package_blob(&s.package_storage_dir, &rel_path, bytes)?;
            // If the commit acknowledgement is lost, the database may already reference this file.
            db.simple_query("COMMIT TRANSACTION")
                .await.map_err(DbError::from)?
                .into_results().await.map_err(DbError::from)?;
            Ok(parsed)
        }
        1 => Err(ApiError::new(StatusCode::CONFLICT, "Package already exists.").with_code(1001)),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
struct FolderQuery {
    #[serde(alias = "folderId")]
    folder_id: i64,
}

async fn get_folder_feed(
    State(s): State<App>,
    headers: HeaderMap,
    Query(query): Query<FolderQuery>,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(
            &headers,
            "OR.Execution.Read",
            &["Packages.View", "Processes.View"],
        )
        .await?;
    let mut db = s.db.connect().await?;
    let feed_id = resolve_folder_processes_feed(&mut db, access.tenant_id, query.folder_id).await?;
    Ok((
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        )],
        Json(feed_id.to_string()),
    )
        .into_response())
}

async fn get_feeds(State(s): State<App>, headers: HeaderMap) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(
            &headers,
            "OR.Execution.Read",
            &["Packages.View", "Libraries.View", "Processes.View"],
        )
        .await?;
    let mut db = s.db.connect().await?;
    let _ = ensure_tenant_feeds(&mut db, access.tenant_id).await?;
    let rows = db
        .query(
            "SELECT LOWER(CONVERT(nvarchar(36), Id)) AS Id, Name,
                    CASE Purpose WHEN 1 THEN N'Processes' WHEN 2 THEN N'Libraries' ELSE N'Processes' END AS Purpose,
                    IsExternal, ExternalUrl, IsPublic
             FROM dbo.PackageFeeds
             WHERE TenantId=@P1 AND IsDeleted=0
             ORDER BY Purpose ASC, Name ASC",
            &[&access.tenant_id],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_first_result()
        .await
        .map_err(|_| ApiError::internal())?;
    let mut feeds = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row.get::<&str, _>("Id").unwrap_or_default();
        let name = row.get::<&str, _>("Name").unwrap_or_default();
        let purpose = row.get::<&str, _>("Purpose").unwrap_or("Processes");
        let is_external = row.get::<bool, _>("IsExternal").unwrap_or(false);
        let feed_url = row
            .get::<&str, _>("ExternalUrl")
            .filter(|_| is_external)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{}/nuget/v3/{id}/index.json", s.base));
        feeds.push(json!({
            "Id": id,
            "Name": name,
            "Purpose": purpose,
            "IsExternal": is_external,
            "IsPublic": row.get::<bool, _>("IsPublic").unwrap_or(false),
            "FeedUrl": feed_url,
        }));
    }
    Ok((
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        )],
        Json(Value::Array(feeds)),
    )
        .into_response())
}

#[derive(Default)]
struct Filter {
    composite_key: Option<String>,
    title: Option<String>,
}

fn filter(input: &str) -> Result<Filter, ApiError> {
    let (property, rest) = input
        .trim()
        .split_once(char::is_whitespace)
        .ok_or_else(ApiError::unsupported)?;
    let (op, raw) = rest
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or_else(ApiError::unsupported)?;
    if op != "eq" {
        return Err(ApiError::unsupported());
    }
    let val = string_literal(raw.trim())?;
    let mut out = Filter::default();
    match property {
        "Id" | "Key" => out.composite_key = Some(val),
        "Title" => out.title = Some(val),
        _ => return Err(ApiError::unsupported()),
    }
    Ok(out)
}

fn options(raw: Option<&str>, props: &[&str]) -> Result<(Options, Filter), ApiError> {
    let mut query = form_urlencoded::Serializer::new(String::new());
    let mut selection = None;
    for (k, v) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        if k == "$filter" {
            if selection.is_some() {
                return Err(ApiError::bad("Unexpected $filter."));
            }
            selection = Some(filter(&v)?);
        } else if k != "feedId" {
            query.append_pair(&k, &v);
        }
    }
    let parsed = Options::parse(Some(&query.finish()), false)?;
    if parsed.select.iter().any(|f| !props.contains(&f.as_str())) {
        return Err(ApiError::bad("Unknown or unavailable package property."));
    }
    Ok((parsed, selection.unwrap_or_default()))
}

fn parse_feed_id_query(raw: Option<&str>) -> Option<Uuid> {
    form_urlencoded::parse(raw.unwrap_or_default().as_bytes())
        .find(|(k, _)| k == "feedId")
        .and_then(|(_, v)| Uuid::parse_str(v.trim()).ok())
}

async fn resolve_process_scope(
    s: &Services,
    headers: &HeaderMap,
    raw_query: Option<&str>,
    scope: &str,
    tenant_perms: &[&str],
    folder_perm: &str,
) -> Result<(i32, Uuid), ApiError> {
    let explicit_feed = parse_feed_id_query(raw_query);
    if has_folder_selector(headers) {
        let access = s.access(headers, scope, folder_perm).await?;
        let mut db = s.db.connect().await?;
        let feed_id = match explicit_feed {
            Some(id) => id,
            None => resolve_folder_processes_feed(&mut db, access.folder.tenant_id, access.folder.id).await?,
        };
        Ok((access.folder.tenant_id, feed_id))
    } else {
        let access = s.tenant_access(headers, scope, tenant_perms).await?;
        let mut db = s.db.connect().await?;
        let (default_proc, _) = ensure_tenant_feeds(&mut db, access.tenant_id).await?;
        Ok((access.tenant_id, explicit_feed.unwrap_or(default_proc)))
    }
}

async fn read_processes_sql(
    s: &Services,
    tenant_id: i32,
    feed_id: Uuid,
    package_id: Option<&str>,
    filter: Filter,
    latest_only: i32,
    query: &Options,
) -> Result<(Vec<Value>, Option<i64>), ApiError> {
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("packages/read_processes.sql"),
            &[
                &feed_id,
                &package_id,
                &filter.composite_key,
                &filter.title,
                &tenant_id,
                &latest_only,
                &i64::from(query.skip),
                &i64::from(query.top),
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let items = serde_json::from_str(row.get::<&str, _>("items").ok_or_else(ApiError::internal)?)
        .map_err(|_| ApiError::internal())?;
    let count = if query.count {
        row.get::<i64, _>("total")
    } else {
        None
    };
    Ok((items, count))
}

async fn read_libraries_sql(
    s: &Services,
    feed_id: Uuid,
    package_id: Option<&str>,
    filter: Filter,
    latest_only: i32,
    query: &Options,
) -> Result<(Vec<Value>, Option<i64>), ApiError> {
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("packages/read_libraries.sql"),
            &[
                &feed_id,
                &package_id,
                &filter.composite_key,
                &filter.title,
                &latest_only,
                &i64::from(query.skip),
                &i64::from(query.top),
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let items = serde_json::from_str(row.get::<&str, _>("items").ok_or_else(ApiError::internal)?)
        .map_err(|_| ApiError::internal())?;
    let count = if query.count {
        row.get::<i64, _>("total")
    } else {
        None
    };
    Ok((items, count))
}

async fn list_processes(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let (tenant_id, feed_id) = resolve_process_scope(
        &s,
        &headers,
        raw.as_deref(),
        "OR.Execution.Read",
        &["Packages.View"],
        "FolderPackages.View",
    )
    .await?;
    let (query, filter) = options(raw.as_deref(), PROCESS_PROPERTIES)?;
    let (items, count) = read_processes_sql(&s, tenant_id, feed_id, None, filter, 1, &query).await?;
    query.page(&s.base, "Processes", items, count, StatusCode::OK)
}

async fn list_libraries(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(&headers, "OR.Execution.Read", &["Libraries.View"])
        .await?;
    let mut db = s.db.connect().await?;
    let (_, feed_id) = ensure_tenant_feeds(&mut db, access.tenant_id).await?;
    let (query, filter) = options(raw.as_deref(), LIBRARY_PROPERTIES)?;
    let (items, count) = read_libraries_sql(&s, feed_id, None, filter, 1, &query).await?;
    query.page(&s.base, "Libraries", items, count, StatusCode::OK)
}

async fn collect_multipart_packages(mut multipart: Multipart) -> Result<Vec<Vec<u8>>, ApiError> {
    let mut files = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| ApiError::bad("Invalid multipart package upload."))?
    {
        if field.file_name().is_some()
            || field
                .name()
                .is_some_and(|n| n == "file" || n.starts_with("file"))
        {
            let bytes = field
                .bytes()
                .await
                .map_err(|_| ApiError::bad("Failed reading uploaded package stream."))?;
            if !bytes.is_empty() {
                files.push(bytes.to_vec());
            }
        }
    }
    if files.is_empty() {
        return Err(ApiError::bad("No .nupkg file was provided."));
    }
    Ok(files)
}

async fn upload_process(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
    multipart: Multipart,
) -> Result<Response, ApiError> {
    let (tenant_id, feed_id) = resolve_process_scope(
        &s,
        &headers,
        raw.as_deref(),
        "OR.Execution.Write",
        &["Packages.Create"],
        "FolderPackages.Create",
    )
    .await?;
    let files = collect_multipart_packages(multipart).await?;
    let mut bulk = Vec::with_capacity(files.len());
    for bytes in files {
        let parsed = ingest_package(&s, feed_id, Some(tenant_id), &bytes, 1).await?;
        let key = format!("{}:{}", parsed.identifier, parsed.version);
        let q = Options::parse(None, false)?;
        let (mut rows, _) = read_processes_sql(
            &s,
            tenant_id,
            feed_id,
            Some(&parsed.identifier),
            Filter {
                composite_key: Some(key.clone()),
                title: None,
            },
            0,
            &q,
        )
        .await?;
        let body = rows
            .pop()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "{}".to_owned());
        bulk.push(json!({"Key": key, "Status": "OK", "Body": body}));
    }
    Options::parse(None, false)?.page(
        &s.base,
        "Collection(UiPath.Server.Configuration.OData.BulkItemDtoOfString)",
        bulk,
        None,
        StatusCode::OK,
    )
}

async fn upload_library(
    State(s): State<App>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(&headers, "OR.Execution.Write", &["Libraries.Create"])
        .await?;
    let mut db = s.db.connect().await?;
    let (_, feed_id) = ensure_tenant_feeds(&mut db, access.tenant_id).await?;
    let files = collect_multipart_packages(multipart).await?;
    let mut bulk = Vec::with_capacity(files.len());
    for bytes in files {
        let parsed = ingest_package(&s, feed_id, Some(access.tenant_id), &bytes, 2).await?;
        let key = format!("{}:{}", parsed.identifier, parsed.version);
        let q = Options::parse(None, false)?;
        let (mut rows, _) = read_libraries_sql(
            &s,
            feed_id,
            Some(&parsed.identifier),
            Filter {
                composite_key: Some(key.clone()),
                title: None,
            },
            0,
            &q,
        )
        .await?;
        let body = rows
            .pop()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "{}".to_owned());
        bulk.push(json!({"Key": key, "Status": "OK", "Body": body}));
    }
    Options::parse(None, false)?.page(
        &s.base,
        "Collection(UiPath.Server.Configuration.OData.BulkItemDtoOfString)",
        bulk,
        None,
        StatusCode::OK,
    )
}

fn parse_quoted_arg<'a>(raw: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    raw.strip_prefix(prefix)?
        .strip_suffix(suffix)
        .filter(|s| !s.is_empty())
}

fn split_composite_key(key: &str) -> Result<(&str, &str), ApiError> {
    key.split_once(':')
        .filter(|(id, ver)| !id.is_empty() && !ver.is_empty())
        .ok_or_else(|| ApiError::bad("Expected package key '<PackageId>:<Version>'."))
}

async fn download_from_feed(
    s: &Services,
    feed_id: Uuid,
    key: &str,
) -> Result<Response, ApiError> {
    let (id, version) = split_composite_key(key)?;
    let (norm_ver, _, _, _) = normalize_version(version)?;
    let norm_id = id.to_ascii_lowercase();
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            "SELECT Identifier, Version, FullPath
             FROM dbo.PackageDefinitions
             WHERE FeedId=@P1 AND NormalizedId=@P2 AND NormalizedVersion=@P3 AND IsDeleted=0",
            &[&feed_id, &norm_id, &norm_ver],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::missing)?;
    let full_path = row
        .get::<&str, _>("FullPath")
        .ok_or_else(ApiError::missing)?;
    let path = safe_storage_path(&s.package_storage_dir, full_path)?;
    let bytes = tokio::fs::read(&path).await.map_err(|_| ApiError::missing())?;
    let filename = format!("{id}.{version}.nupkg");
    let mut resp = (StatusCode::OK, bytes).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
    }
    Ok(resp)
}

async fn process_operation(
    State(s): State<App>,
    headers: HeaderMap,
    Path(operation): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let (tenant_id, feed_id) = resolve_process_scope(
        &s,
        &headers,
        raw.as_deref(),
        "OR.Execution.Read",
        &["Packages.View"],
        "FolderPackages.View",
    )
    .await?;
    if let Some(process_id) = parse_quoted_arg(
        &operation,
        "UiPath.Server.Configuration.OData.GetProcessVersions(processId='",
        "')",
    ) {
        let (query, filter) = options(raw.as_deref(), PROCESS_PROPERTIES)?;
        let (items, count) =
            read_processes_sql(&s, tenant_id, feed_id, Some(process_id), filter, 0, &query).await?;
        return query.page(&s.base, "Processes", items, count, StatusCode::OK);
    }
    if let Some(key) = parse_quoted_arg(
        &operation,
        "UiPath.Server.Configuration.OData.DownloadPackage(key='",
        "')",
    ) {
        return download_from_feed(&s, feed_id, key).await;
    }
    if let Some(key) = parse_quoted_arg(
        &operation,
        "UiPath.Server.Configuration.OData.GetArguments(key='",
        "')",
    ) {
        let (id, version) = split_composite_key(key)?;
        let mut db = s.db.connect().await?;
        let row = db
            .query(
                "SELECT InputArguments, OutputArguments
                 FROM dbo.PackageMetadata
                 WHERE FeedId=@P1 AND Identifier=@P2 AND Version=@P3 AND IsDeleted=0",
                &[&feed_id, &id, &version],
            )
            .await
            .map_err(|_| ApiError::internal())?
            .into_row()
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::missing)?;
        let body = json!({
            "@odata.context": format!("{}/odata/$metadata#UiPath.Server.Configuration.OData.ArgumentMetadata", s.base),
            "Input": row.get::<&str, _>("InputArguments"),
            "Output": row.get::<&str, _>("OutputArguments"),
        });
        return Ok((StatusCode::OK, Json(body)).into_response());
    }
    Err(ApiError::missing())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetArgumentsReq {
    #[serde(alias = "Key")]
    key: String,
    #[serde(alias = "Arguments")]
    arguments: Option<ArgumentValuesReq>,
}

#[derive(Deserialize)]
struct ArgumentValuesReq {
    #[serde(alias = "Input")]
    input: Option<String>,
    #[serde(alias = "Output")]
    output: Option<String>,
}

async fn set_process_arguments(
    State(s): State<App>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let (tenant_id, feed_id) = resolve_process_scope(
        &s,
        request.headers(),
        None,
        "OR.Execution.Write",
        &["Packages.Edit"],
        "FolderPackages.Edit",
    )
    .await?;
    let input: SetArgumentsReq = crate::access::json_body(request).await?;
    let (id, version) = split_composite_key(input.key.trim())?;
    let (in_args, out_args) = match input.arguments {
        Some(a) => (a.input, a.output),
        None => (None, None),
    };
    let mut db = s.db.connect().await?;
    let res = db
        .execute(
            "UPDATE m
             SET InputArguments = COALESCE(@P4, m.InputArguments),
                 OutputArguments = COALESCE(@P5, m.OutputArguments)
             FROM dbo.PackageMetadata m
             JOIN dbo.PackageDefinitions d ON d.FeedId = m.FeedId AND d.Identifier = m.Identifier AND d.IsDeleted = 0
             WHERE m.FeedId = @P1 AND m.Identifier = @P2 AND m.Version = @P3 AND m.IsDeleted = 0 AND d.TenantId = @P6",
            &[&feed_id, &id, &version, &in_args.as_deref(), &out_args.as_deref(), &tenant_id],
        )
        .await
        .map_err(|_| ApiError::internal())?;
    if res.total() == 0 {
        return Err(ApiError::missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn library_operation(
    State(s): State<App>,
    headers: HeaderMap,
    Path(operation): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(&headers, "OR.Execution.Read", &["Libraries.View"])
        .await?;
    let mut db = s.db.connect().await?;
    let (_, feed_id) = ensure_tenant_feeds(&mut db, access.tenant_id).await?;
    if let Some(pkg_id) = parse_quoted_arg(
        &operation,
        "UiPath.Server.Configuration.OData.GetVersions(packageId='",
        "')",
    ) {
        let (query, filter) = options(raw.as_deref(), LIBRARY_PROPERTIES)?;
        let (items, count) =
            read_libraries_sql(&s, feed_id, Some(pkg_id), filter, 0, &query).await?;
        return query.page(&s.base, "Libraries", items, count, StatusCode::OK);
    }
    if let Some(key) = parse_quoted_arg(
        &operation,
        "UiPath.Server.Configuration.OData.DownloadPackage(key='",
        "')",
    ) {
        return download_from_feed(&s, feed_id, key).await;
    }
    Err(ApiError::missing())
}

async fn delete_from_feed(
    s: &Services,
    feed_id: Uuid,
    tenant_id: Option<i32>,
    key: &str,
) -> Result<StatusCode, ApiError> {
    let (id, version) = split_composite_key(key)?;
    let (norm_ver, _, _, _) = normalize_version(version)?;
    let norm_id = id.to_ascii_lowercase();
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("packages/delete.sql"),
            &[&feed_id, &norm_id, &norm_ver, &tenant_id],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => {
            if let Some(rel) = row.get::<&str, _>("FullPath")
                && let Ok(path) = safe_storage_path(&s.package_storage_dir, rel)
            {
                let _ = tokio::fs::remove_file(path).await;
            }
            Ok(StatusCode::NO_CONTENT)
        }
        1 => Err(ApiError::missing()),
        2 => Err(ApiError::new(
            StatusCode::CONFLICT,
            "Package version is currently used by an active process release.",
        )
        .with_code(1001)),
        _ => Err(ApiError::internal()),
    }
}

/// Attempts to delete a `Processes('...')` or `Libraries('...')` package entity by OData key segment.
pub async fn try_delete_key(
    s: &Services,
    headers: &HeaderMap,
    segment: &str,
    raw_query: Option<&str>,
) -> Result<Option<StatusCode>, ApiError> {
    if let Some(key) = parse_quoted_arg(segment, "Processes('", "')") {
        let (tenant_id, feed_id) = resolve_process_scope(
            s,
            headers,
            raw_query,
            "OR.Execution.Write",
            &["Packages.Delete"],
            "FolderPackages.Delete",
        )
        .await?;
        return delete_from_feed(s, feed_id, Some(tenant_id), key)
            .await
            .map(Some);
    }
    if let Some(key) = parse_quoted_arg(segment, "Libraries('", "')") {
        let access = s
            .tenant_access(headers, "OR.Execution.Write", &["Libraries.Delete"])
            .await?;
        let mut db = s.db.connect().await?;
        let (_, feed_id) = ensure_tenant_feeds(&mut db, access.tenant_id).await?;
        return delete_from_feed(s, feed_id, Some(access.tenant_id), key)
            .await
            .map(Some);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    pub(crate) fn build_test_nupkg(
        id: &str,
        version: &str,
        deps_xml: &str,
        project_json: Option<&str>,
    ) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zw.start_file(format!("{id}.nuspec"), opts).unwrap();
            let nuspec = format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://schemas.microsoft.com/packaging/2013/05/nuspec.xsd">
  <metadata>
    <id>{id}</id>
    <version>{version}</version>
    <authors>Acme</authors>
    <description>Test package</description>
    {deps_xml}
  </metadata>
</package>"#
            );
            zw.write_all(nuspec.as_bytes()).unwrap();
            if let Some(pj) = project_json {
                zw.start_file("content/project.json", opts).unwrap();
                zw.write_all(pj.as_bytes()).unwrap();
                zw.start_file("content/Main.xaml", opts).unwrap();
                zw.write_all(b"<Activity />").unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn parses_nupkg_dependencies_semver_and_project_json() {
        let bytes = build_test_nupkg(
            "Acme.Invoice",
            "1.2.0-beta.1+meta",
            r#"<dependencies><group targetFramework="net6.0-windows"><dependency id="Acme.Helper" version="[1.0.0, )" /></group></dependencies>"#,
            Some(r#"{"main":"Flow.xaml","targetFramework":"Windows","projectType":"Process","runtimeOptions":{"isAttended":false,"requiresUserInteraction":false}}"#),
        );
        let parsed = parse_nupkg(&bytes, 1).unwrap();
        assert_eq!(parsed.identifier, "Acme.Invoice");
        assert_eq!(parsed.normalized_id, "acme.invoice");
        assert_eq!(parsed.normalized_version, "1.2.0-beta.1");
        assert!(parsed.is_prerelease);
        assert!(parsed.is_semver2);
        assert_eq!(
            parsed.dependencies.as_deref(),
            Some("Acme.Helper:[1.0.0, ):net6.0-windows")
        );
        assert_eq!(parsed.main_entry_point_path.as_deref(), Some("Flow.xaml"));
        assert_eq!(parsed.target_framework, 1);
        assert!(!parsed.requires_user_interaction);
        let groups = parse_dependencies_column(parsed.dependencies.as_deref());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].target_framework, "net6.0-windows");
        assert_eq!(groups[0].dependencies[0].id, "Acme.Helper");
    }
}
