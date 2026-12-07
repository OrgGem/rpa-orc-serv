use orchestrator_sql::{
    Database, FolderSelector, folder_context, has_folder_permission, resolve_folder,
};
use uuid::Uuid;

#[tokio::test]
#[ignore = "uses the synthetic folder-access-23.4.sql fixture via ORCHESTRATOR_TEST_SQL"]
async fn distinguish_tenant_folder_and_principal_in_the_original_schema()
-> Result<(), Box<dyn std::error::Error>> {
    let db = Database::from_env("ORCHESTRATOR_TEST_SQL")?;
    let tenant = Uuid::parse_str("00000000-0000-4000-8000-000000000011")?;
    let f = folder_context(&db, tenant, 1)
        .await?
        .ok_or("Missing seeded folder")?;
    assert_eq!(
        resolve_folder(&db, tenant, FolderSelector::Key(f.key))
            .await?
            .unwrap()
            .id,
        f.id
    );
    assert_eq!(
        resolve_folder(&db, tenant, FolderSelector::Path("Shared".into()))
            .await?
            .unwrap()
            .id,
        f.id
    );
    assert!(has_folder_permission(&db, tenant, f.key, Some("port-test"), None, "Jobs.View").await?);
    assert!(
        !has_folder_permission(&db, tenant, f.key, Some("port-test"), None, "Roles.Delete").await?
    );
    assert!(
        !has_folder_permission(&db, tenant, f.key, Some("unregistered"), None, "Jobs.View").await?
    );
    let app_key = Uuid::parse_str("00000000-0000-4000-8000-000000000041")?;
    assert!(!has_folder_permission(&db, tenant, f.key, None, Some(app_key), "Jobs.View").await?);
    assert!(
        !has_folder_permission(
            &db,
            tenant,
            f.key,
            Some("port-test"),
            Some(app_key),
            "Jobs.View"
        )
        .await?
    );
    assert!(
        !has_folder_permission(
            &db,
            Uuid::nil(),
            f.key,
            Some("port-test"),
            None,
            "Jobs.View"
        )
        .await?
    );
    Ok(())
}
