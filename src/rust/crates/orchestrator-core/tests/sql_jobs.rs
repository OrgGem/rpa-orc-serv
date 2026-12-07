use orchestrator_core::{JobQuery, JobSort, JobState, SqlJobStore, StopStrategy};
use orchestrator_sql::Database;
use serde_json::{Value, json};
use uuid::Uuid;

const TENANT: &str = "00000000-0000-4000-8000-000000000011";
const OTHER_TENANT: &str = "00000000-0000-4000-8000-000000000099";
const RELEASE: &str = "00000000-0000-4000-8000-000000000031";

#[tokio::test]
#[ignore = "requires ORCHESTRATOR_TEST_SQL and tests/seed-23.4.sql in an owned schema-only SQL fixture"]
async fn real_schema_enqueue_read_stop_statistics_and_isolation()
-> Result<(), Box<dyn std::error::Error>> {
    let database = Database::from_env("ORCHESTRATOR_TEST_SQL")?;
    let mut sql = database.connect().await?;
    let marker = sql
        .simple_query(
            "SELECT COUNT(*) AS matches FROM sys.extended_properties WHERE class=0
         AND name=N'RustPortTestOwner' AND DB_NAME() LIKE N'Rust234Test[_]%'",
        )
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(
        marker.get::<i32, _>("matches"),
        Some(1),
        "Expected a disposable test database"
    );
    let store = SqlJobStore::new(database.clone());
    let reference = Uuid::new_v4().to_string();
    let input = json!({
        "ReleaseKey": RELEASE, "Strategy": "ModernJobsCount", "JobsCount": 2,
        "Reference": reference, "InputArguments": "{\"text\":\"xin chào\"}"
    });
    let jobs = store.start_jobs(TENANT, 1, &input).await?;
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0]["BatchExecutionKey"], jobs[1]["BatchExecutionKey"]);
    assert_ne!(jobs[0]["Key"], jobs[1]["Key"]);
    let filter = JobQuery {
        id: jobs[0]["Id"].as_i64(),
        state: Some(JobState::Pending),
        sort: JobSort::CreationTime,
        descending: true,
        ..JobQuery::default()
    };
    let (page, total) = store.page(TENANT, 1, &filter, 0, 1, true).await?;
    assert_eq!(total, Some(1));
    assert_eq!(page[0]["Key"], jobs[0]["Key"]);
    let (empty, total) = store.page(TENANT, 1, &filter, 0, 0, true).await?;
    assert!(empty.is_empty());
    assert_eq!(total, Some(1));
    assert!(
        store
            .page(OTHER_TENANT, 1, &filter, 0, 10, false)
            .await?
            .0
            .is_empty()
    );
    let id = jobs[0]["Id"].as_i64().unwrap();
    let second = jobs[1]["Id"].as_i64().unwrap();
    assert_eq!(jobs[0]["State"], "Pending");
    assert_eq!(jobs[0]["SpecificPriorityValue"], 45);
    assert_eq!(jobs[0]["InputArguments"], input["InputArguments"]);
    assert_eq!(jobs[0]["Reference"], reference);
    assert!(jobs[0]["ReleaseVersionId"].is_number());
    assert_eq!(store.get(TENANT, 1, id).await?.unwrap(), jobs[0]);
    assert!(store.get(TENANT, 2, id).await?.is_none());
    assert!(store.get(OTHER_TENANT, 1, id).await?.is_none());
    assert_eq!(
        store
            .start_jobs(TENANT, 2, &input)
            .await
            .unwrap_err()
            .http_status(),
        404
    );
    assert_eq!(
        store
            .stop_job(OTHER_TENANT, 1, id, StopStrategy::Kill)
            .await
            .unwrap_err()
            .code(),
        Some(1002)
    );
    assert_eq!(
        store
            .stop_job(TENANT, 2, id, StopStrategy::Kill)
            .await
            .unwrap_err()
            .code(),
        Some(1002)
    );
    assert!(
        store
            .list(TENANT, 1, 0, 100_000)
            .await?
            .iter()
            .any(|j| j["Id"] == id)
    );
    assert!(store.list(TENANT, 1, 0, 0).await?.is_empty());
    assert!(store.count(TENANT, 1).await? >= 2);
    let stats = store.stats(TENANT, 1).await?;
    assert_eq!(stats.len(), 9);
    assert_eq!(stats[0].title, JobState::Successful);
    assert!(stats[4].count >= 2);
    assert!(stats.iter().all(|s| s.has_permissions));

    let (first, retry) = tokio::join!(
        store.stop_job(TENANT, 1, id, StopStrategy::SoftStop),
        store.stop_job(TENANT, 1, id, StopStrategy::SoftStop)
    );
    assert_eq!(usize::from(first.is_ok()) + usize::from(retry.is_ok()), 1);
    assert_eq!(
        first.err().or_else(|| retry.err()).unwrap().code(),
        Some(1658)
    );
    store
        .stop_jobs(TENANT, 1, &[id, second, second, -1], StopStrategy::Kill)
        .await?;
    let updated = SqlJobStore::new(database.clone())
        .get(TENANT, 1, id)
        .await?
        .unwrap();
    assert_eq!(updated["State"], "Stopped");
    assert_eq!(updated["StopStrategy"], "SoftStop");
    assert!(updated["StartTime"].is_string());
    assert_eq!(updated["EndTime"], updated["StartTime"]);

    let refs: Value = serde_json::from_str(include_str!("reference-23.4.json"))?;
    for case in refs["states"].as_array().unwrap() {
        for stop in case["stop"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["force"] == false && c["fault"] == false)
        {
            let mut one = input.clone();
            one["JobsCount"] = json!(1);
            let seeded = store.start_jobs(TENANT, 1, &one).await?;
            let test_id = seeded[0]["Id"].as_i64().unwrap();
            let original: i32 = serde_json::from_value(case["number"].clone())?;
            sql.execute(
                "UPDATE dbo.Jobs SET State=@P1 WHERE Id=@P2 AND Reference=@P3",
                &[&original, &test_id, &reference.as_str()],
            )
            .await?;
            let strategy: StopStrategy = serde_json::from_value(stop["strategy"].clone())?;
            let result = store.stop_job(TENANT, 1, test_id, strategy).await;
            if stop["next"].is_null() {
                let error = result.unwrap_err();
                assert_eq!(error.http_status(), 409);
                assert_eq!(
                    error.code(),
                    Some(if strategy == StopStrategy::Kill {
                        1659
                    } else {
                        1658
                    })
                );
            } else {
                result?;
                assert_eq!(
                    store.get(TENANT, 1, test_id).await?.unwrap()["State"],
                    stop["next"]
                );
            }
        }
    }
    let count = sql
        .query(
            "SELECT COUNT(*) AS events FROM dbo.JobEvents WHERE JobId=@P1 AND Action=4",
            &[&id],
        )
        .await?
        .into_row()
        .await?
        .unwrap();
    assert_eq!(count.get::<i32, _>("events"), Some(1));
    sql.execute(
        "BEGIN TRANSACTION;
         DELETE e FROM dbo.JobEvents e JOIN dbo.Jobs j ON j.Id=e.JobId WHERE j.Reference=@P1;
         DELETE FROM dbo.Jobs WHERE Reference=@P1;
         COMMIT TRANSACTION;",
        &[&reference.as_str()],
    )
    .await?;
    Ok(())
}
