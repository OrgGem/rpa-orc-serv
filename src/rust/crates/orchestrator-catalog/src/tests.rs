use crate::model::{Access, Event, Partition, searchable_type};
use crate::store::{FolderSelector, Search, Store};
use crate::{Config, Error, router};
use axum::{body::Body, http::Request};
use chrono::{TimeZone, Utc};
use orchestrator_sql::Database;
use serde_json::{Value, json};
use std::path::Path;
use tower::ServiceExt;
use uuid::Uuid;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn event(tenant: Uuid, ty: &str, data: Value) -> Event {
    Event {
        specversion: "1.0".to_owned(),
        id: Uuid::new_v4().to_string(),
        source: "/orchestrator".to_owned(),
        event_type: ty.to_owned(),
        time: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
        tenantid: tenant,
        data,
    }
}

#[test]
fn permission_mapping_matches_the_installed_orchestrator_dll() {
    // Original PermissionScopesToEntityTypes invoked for each input in both scopes.
    let captures = [
        ("Assets.View", None, Some("Asset")),
        ("Machines.View", Some("Machine"), None),
        ("Packages.View", Some("Package"), Some("Package")),
        ("FolderPackages.View", Some("Package"), Some("Package")),
        ("Queues.View", None, Some("Queue")),
        ("TaskCatalogs.View", None, Some("TaskCatalog")),
        ("Buckets.View", None, Some("Bucket")),
        ("Schedules.View", None, Some("Trigger")),
        ("Processes.View", None, Some("Process")),
        ("Apps.View", None, None),
        ("assets.view", None, None),
    ];
    for (input, tenant, folder) in captures {
        assert_eq!(searchable_type(input, false), tenant);
        assert_eq!(searchable_type(input, true), folder);
    }
}

#[test]
fn encoded_folder_paths_use_base64_utf16le() {
    use axum::http::{HeaderMap, HeaderValue};
    use base64::{Engine, engine::general_purpose::STANDARD};
    let path = "Tài chính/😀";
    let bytes: Vec<_> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-uipath-folderpath-encoded",
        HeaderValue::from_str(&STANDARD.encode(bytes)).unwrap(),
    );
    assert_eq!(
        super::folder_selector(&headers)
            .unwrap()
            .unwrap()
            .path
            .as_deref(),
        Some(path)
    );
    for invalid in [&[0xd8_u8][..], &[0, 0xd8][..]] {
        headers.insert(
            "x-uipath-folderpath-encoded",
            HeaderValue::from_str(&STANDARD.encode(invalid)).unwrap(),
        );
        assert!(super::folder_selector(&headers).is_err());
    }
}

#[tokio::test]
async fn original_anonymous_challenge_and_version() {
    let s = "Server=tcp:127.0.0.1,9;Database=offline;User ID=offline;Password=offline";
    let authority = "https://localhost:18443/identity";
    let config: Config = serde_json::from_value(
        json!({"bind":"127.0.0.1:0","databaseEnv":"UNUSED","authority":authority,
        "audience":"catalog","s2sAudience":"catalog-s2s"}),
    )
    .unwrap();
    let app = router(
        config,
        Store::new(Database::new(s).unwrap(), None),
        Path::new("."),
    )
    .unwrap();
    for path in [
        "/Entities?skip=0&take=1",
        "/Entities/11111111-1111-1111-1111-111111111111/Dependencies",
    ] {
        let res = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), 401);
        assert_eq!(
            res.headers()["www-authenticate"],
            format!("Bearer realm=\"{authority}\"")
        );
        assert!(
            axum::body::to_bytes(res.into_body(), 64)
                .await
                .unwrap()
                .is_empty()
        );
    }
    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/status/version")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(
        axum::body::to_bytes(res.into_body(), 100).await.unwrap(),
        r#"{"version":"23.4.0","timestamp":"0001-01-01T00:00:00"}"#
    );
}

fn query(folder: Option<Uuid>, take: i64) -> Search {
    Search {
        folder: folder.map(|f| FolderSelector {
            key: Some(f),
            ..Default::default()
        }),
        across_folders: true,
        kind: None,
        name: None,
        skip: 0,
        take,
    }
}

#[tokio::test]
#[ignore = "requires a disposable SQL Server 23.4 schema in CATALOG_TEST_DB"]
async fn sql_server_folder_links_dependencies_idempotency_and_isolation()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::from_env("CATALOG_TEST_DB")?;
    let store = Store::new(db.clone(), None);
    let part = Partition {
        account: Uuid::new_v4(),
        tenant: Uuid::new_v4(),
    };
    let (first, second, item, process, unknown) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        id(0),
    );
    let folder_msg = |folder| {
        event(
            part.tenant,
            "com.uipath.orchestrator.folder.created",
            json!({
        "key":folder,"displayName":"Folder","code":folder,"fullyQualifiedName":"Synthetic","accountKey":part.account,"type":"Standard"}),
        )
    };
    let asset_msg = event(
        part.tenant,
        "com.uipath.resourcecatalog.entity.created",
        json!({
        "entityKey":item,"name":"Hồ sơ 🎈","entityType":"Asset","source":"Orchestrator","scope":"Folder",
        "searchState":"Indexed","folderKey":first,"tenantKey":null,"accountKey":part.account,"tags":[],"dependencies":[]}),
    );
    let access = [
        Access {
            folder: Some(first),
            kind: "Asset",
        },
        Access {
            folder: Some(first),
            kind: "Process",
        },
    ];
    store.ready().await?;
    assert!(matches!(
        store.ingest(part, &asset_msg).await,
        Err(Error::Conflict(_))
    ));
    store.ingest(part, &folder_msg(first)).await?;
    store.ingest(part, &folder_msg(second)).await?;
    let (a, b) = tokio::join!(
        store.ingest(part, &asset_msg),
        store.ingest(part, &asset_msg)
    );
    a?;
    b?;
    let mut changed = event(
        part.tenant,
        "com.uipath.resourcecatalog.entity.created",
        asset_msg.data.clone(),
    );
    changed.id = asset_msg.id.clone();
    changed.data["name"] = json!("Duplicate ignored");
    store.ingest(part, &changed).await?;
    let process_msg = event(
        part.tenant,
        "com.uipath.resourcecatalog.entity.created",
        json!({
        "entityKey":process,"name":"Process","entityType":"Process","scope":"Folder","source":"Orchestrator",
        "accountKey":part.account,"folderKey":first,"dependencies":[item,item,unknown]}),
    );
    store.ingest(part, &process_msg).await?;
    let second_access = [Access {
        folder: Some(second),
        kind: "Asset",
    }];
    assert_eq!(
        store
            .search(part, &second_access, query(Some(second), 10), None)
            .await?["count"],
        0
    );
    let link_data =
        json!({"FolderKey":second,"EntityKey":item,"AccountKey":part.account,"EntityType":"Asset"});
    store
        .ingest(
            part,
            &event(
                part.tenant,
                "com.uipath.resourcecatalog.entity.linked",
                link_data.clone(),
            ),
        )
        .await?;
    let reopened = Store::new(db, None);
    let page = reopened
        .search(part, &second_access, query(Some(second), 10), None)
        .await?;
    assert_eq!(page["value"].as_array().unwrap().len(), 1);
    assert_eq!(page["value"][0]["name"], "Hồ sơ 🎈");
    assert_eq!(page["value"][0]["folders"].as_array().unwrap().len(), 1);
    assert_eq!(page["value"][0]["folders"][0]["key"], second.to_string());
    let mut edited = asset_msg.data.clone();
    edited["tags"] = json!([
        {"name":" Nhóm  sở hữu ","value":" Vận Hành "},
        {"Name":"nhóm sở hữu","Value":"vận hành"},
        {"name":"Reviewed"}
    ]);
    let update = |data| {
        event(
            part.tenant,
            "com.uipath.resourcecatalog.entity.updated",
            data,
        )
    };
    reopened.ingest(part, &update(edited.clone())).await?;
    let listed = reopened
        .search(part, &second_access, query(Some(second), 10), None)
        .await?;
    let tags = listed["value"][0]["tags"].as_array().unwrap();
    assert_eq!(tags.len(), 2);
    assert!(tags.iter().all(|t| t["key"].is_null()
        && t["userKey"].is_null()
        && t["tenantKey"] == part.tenant.to_string()
        && t["accountKey"] == part.account.to_string()));
    assert!(tags.iter().any(|t| t["name"] == "nhóm sở hữu"
        && t["value"] == "vận hành"
        && t["displayName"] == " Nhóm  sở hữu "
        && t["displayValue"] == " Vận Hành "
        && t["type"] == "KeyValue"));
    assert!(
        tags.iter()
            .any(|t| t["name"] == "reviewed" && t["value"] == "" && t["type"] == "Label")
    );
    let mut db = reopened.catalog.connect().await?;
    let counts = db.query(
        "SELECT (SELECT COUNT(*) FROM resx.TagLabels WHERE AccountKey=@P1 AND TenantKey=@P2) labels,
                (SELECT COUNT(*) FROM resx.TagValues WHERE AccountKey=@P1 AND TenantKey=@P2) vals",
        &[&part.account,&part.tenant]).await?.into_row().await?.unwrap();
    assert_eq!(counts.get::<i32, _>("labels"), Some(2));
    assert_eq!(counts.get::<i32, _>("vals"), Some(1));
    drop(db);
    edited.as_object_mut().unwrap().remove("tags");
    reopened.ingest(part, &update(edited.clone())).await?;
    let preserved = reopened
        .search(part, &second_access, query(Some(second), 10), None)
        .await?;
    assert_eq!(preserved["value"][0]["tags"], Value::Array(tags.clone()));
    edited["tags"] = json!([]);
    reopened.ingest(part, &update(edited)).await?;
    let cleared = reopened
        .search(part, &second_access, query(Some(second), 10), None)
        .await?;
    assert_eq!(cleared["value"][0].get("tags"), Some(&Value::Null));
    let page = reopened
        .search(part, &access, query(Some(first), 0), None)
        .await?;
    assert_eq!(page["count"], 2);
    assert_eq!(page["value"], json!([]));
    let dependencies = reopened
        .search(part, &access, query(None, 100), Some(process))
        .await?;
    assert_eq!(dependencies.as_array().unwrap().len(), 1);
    assert_eq!(dependencies[0]["entityKey"], item.to_string());
    assert_eq!(
        reopened
            .search(part, &second_access, query(None, 100), Some(process))
            .await?,
        json!([])
    );
    let wrong = Partition {
        tenant: Uuid::new_v4(),
        ..part
    };
    assert!(matches!(
        store.ingest(wrong, &asset_msg).await,
        Err(Error::Forbidden)
    ));
    assert_eq!(
        reopened
            .search(wrong, &access, query(None, 100), Some(process))
            .await?,
        json!([])
    );
    for ty in [
        "com.uipath.resourcecatalog.entity.unlinked",
        "com.uipath.resourcecatalog.entity.unlinked",
    ] {
        reopened
            .ingest(part, &event(part.tenant, ty, link_data.clone()))
            .await?;
    }
    assert_eq!(
        reopened
            .search(part, &second_access, query(Some(second), 10), None)
            .await?["count"],
        0
    );
    for k in [item, process] {
        reopened
            .ingest(
                part,
                &event(
                    part.tenant,
                    "com.uipath.resourcecatalog.entity.deleted",
                    json!({"accountKey":part.account,"entityKey":k}),
                ),
            )
            .await?;
    }
    for k in [first, second] {
        reopened
            .ingest(
                part,
                &event(
                    part.tenant,
                    "com.uipath.orchestrator.folder.deleted",
                    json!({"accountKey":part.account,"key":k}),
                ),
            )
            .await?;
    }
    assert_eq!(
        reopened
            .search(part, &access, query(None, 10), None)
            .await?["count"],
        0
    );
    if std::env::var_os("CATALOG_TEST_ORCHESTRATOR_DB").is_some() {
        separate_catalog_and_acl_databases().await?;
    }
    Ok(())
}

async fn separate_catalog_and_acl_databases() -> Result<(), Box<dyn std::error::Error>> {
    use orchestrator_identity::ServiceToken;
    let catalog_db = Database::from_env("CATALOG_TEST_DB")?;
    let acl_db = Database::from_env("CATALOG_TEST_ORCHESTRATOR_DB")?;
    async fn db_name(db: &Database) -> Result<String, Box<dyn std::error::Error>> {
        let mut connection = db.connect().await?;
        let row = connection
            .simple_query("SELECT DB_NAME()")
            .await?
            .into_row()
            .await?
            .unwrap();
        Ok(row.get::<&str, _>(0).unwrap().to_owned())
    }
    assert_ne!(db_name(&catalog_db).await?, db_name(&acl_db).await?);
    let store = Store::new(catalog_db, Some(acl_db));
    store.ready().await?;
    let part = Partition {
        tenant: Uuid::parse_str("00000000-0000-4000-8000-000000000011")?,
        account: Uuid::parse_str("00000000-0000-4000-8000-000000000012")?,
    };
    let folder = Uuid::parse_str("00000000-0000-4000-8000-000000000021")?;
    for selector in [
        FolderSelector {
            id: Some(1),
            ..Default::default()
        },
        FolderSelector {
            path: Some("Shared".to_owned()),
            ..Default::default()
        },
    ] {
        assert_eq!(
            store.resolve_folder(part, selector).await?.key,
            Some(folder)
        );
    }
    let asset = Uuid::new_v4();
    store.ingest(part, &event(part.tenant, "com.uipath.orchestrator.folder.created",
        json!({"key":folder,"displayName":"Shared","code":"00001","accountKey":part.account,"type":"Standard"}))).await?;
    store.ingest(part,&event(part.tenant,"com.uipath.resourcecatalog.entity.created",
        json!({"entityKey":asset,"name":"Split database asset","entityType":"Asset","source":"Orchestrator",
            "scope":"Folder","folderKey":folder,"accountKey":part.account}))).await?;
    let mut principal = ServiceToken {
        partition_id: Some(part.tenant),
        account_id: Some(part.account),
        client_id: Some("port-test".to_owned()),
        subject: None,
        scopes: vec!["RCS.FolderAuthorization".to_owned()],
    };
    let mut request = query(Some(folder), 10);
    request.kind = Some("Asset".to_owned());
    let access = store
        .authorized(part, &principal, &[], &request, None)
        .await?;
    assert_eq!(
        access,
        vec![Access {
            folder: Some(folder),
            kind: "Asset"
        }]
    );
    let result = store.search(part, &access, request, None).await?;
    assert!(
        result["value"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["entityKey"] == asset.to_string())
    );
    principal.client_id = Some("unregistered-test-client".to_owned());
    let denied = store
        .authorized(part, &principal, &[], &query(Some(folder), 10), None)
        .await?;
    assert!(denied.is_empty());
    store
        .ingest(
            part,
            &event(
                part.tenant,
                "com.uipath.resourcecatalog.entity.deleted",
                json!({"accountKey":part.account,"entityKey":asset}),
            ),
        )
        .await?;
    Ok(())
}
