use super::*;
use axum::response::IntoResponse;
use orchestrator_sql::Database;

fn admission(value: Value, max_kib: u32) -> Result<Admission, ApiError> {
    serde_json::from_value::<ItemData>(value)
        .unwrap()
        .validate(max_kib)
}

#[test]
fn original_dto_encodes_content_and_defaults() {
    let simple = admission(json!({"Name":"q"}), 1).ok().unwrap();
    assert_eq!((simple.priority, simple.specific.as_str()), (0, "null"));
    let simple = admission(json!({"Name":"q","SpecificContent":{}}), 1)
        .ok()
        .unwrap();
    assert_eq!(simple.specific, r#"{"DynamicProperties":{}}"#);
    let filled = admission(
        json!({"Name":"q","Priority":"Low","Reference":"  thử ","Progress":"ignored",
        "DeferDate":"2034-01-02T11:00:00.0000001+07:00","SpecificContent":{"z":"\u{2028}","a":4}}),
        1,
    )
    .ok()
    .unwrap();
    assert_eq!(
        filled.specific,
        r#"{"DynamicProperties":{"z":"\u2028","a":4}}"#
    );
    assert_eq!(filled.reference.as_deref(), Some("thử"));
    assert_eq!(filled.priority, 2);
    assert_eq!(filled.defer.as_deref(), Some("2034-01-02T04:00:00.0000001"));
    for key in ["a.b", "a:b", "a@b"] {
        assert!(admission(json!({"Name":"q","SpecificContent":{key:true}}), 1).is_err());
    }
    let wrapper = r#"{"DynamicProperties":{"x":""}}"#.len();
    let size = |n| admission(json!({"Name":"q","SpecificContent":{"x":"a".repeat(n)}}), 1);
    assert!(size(511 - wrapper).is_ok());
    assert!(size(512 - wrapper).is_err());
    assert!(admission(json!({"Name":"q","Reference":"💼".repeat(64)}), 1).is_ok());
    assert!(admission(json!({"Name":"q","Reference":"💼".repeat(65)}), 1).is_err());
    assert!(admission(json!({"Name":"q","DueDate":"1500-01-01T00:00:00Z"}), 1).is_err());
    assert!(admission(json!({"Name":"q","DueDate":"9999-12-31T23:59:59Z"}), 1).is_ok());
    assert!(admission(json!({"Name":"q","DueDate":"9999-12-31T23:59:59.001Z"}), 1).is_err());
}

#[test]
fn queue_options_reject_unknown_properties_before_mutation() {
    let (o, f) = options(
        Entity::Items,
        Some("$filter=Reference%20eq%20'A''B'&$count=true&$top=1"),
        false,
    )
    .ok()
    .unwrap();
    assert_eq!(f.text.as_deref(), Some("A'B"));
    assert!(o.count);
    assert!(options(Entity::Items, Some("$select=Unknown"), true).is_err());
    assert!(options(Entity::Items, Some("$filter=Id%20eq%201"), true).is_err());
    assert!(options(Entity::Items, Some("$filter=Name%20eq%20'x'"), false).is_err());
    assert!(options(Entity::Definitions, Some("$filter=Name%20eq%20'x'"), false).is_ok());
}

#[tokio::test]
async fn json_transfer_limit_allows_escaped_content_and_remains_bounded() {
    let request = |body: String| {
        Request::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body))
            .unwrap()
    };
    let escaped = r"\u0061".repeat(400_000);
    let body =
        format!(r#"{{"itemData":{{"Name":"q","SpecificContent":{{"message":"{escaped}"}}}}}}"#);
    assert!(body.len() > 2 * 1024 * 1024);
    let admitted = ok(request_data(request(body), 1024).await);
    assert_eq!(
        serde_json::from_str::<Value>(&admitted.specific).unwrap()["DynamicProperties"]["message"]
            .as_str()
            .unwrap()
            .len(),
        400_000
    );
    assert_eq!(request_limit(u32::MAX), 300 * 1024 * 1024);
    let too_large = request_data(request(" ".repeat(request_limit(1) + 1)), 1).await;
    assert_eq!(status(too_large).await.0, StatusCode::PAYLOAD_TOO_LARGE);
}

async fn command(conn: &mut Connection, sql: &str) {
    conn.simple_query(sql)
        .await
        .unwrap()
        .into_results()
        .await
        .unwrap();
}

async fn fixture() -> (Database, i32) {
    let db = Database::from_env("ORCHESTRATOR_TEST_SQL")
        .expect("Set ORCHESTRATOR_TEST_SQL to the disposable fixture.");
    let mut c = db.connect().await.unwrap();
    let row=c.query("SELECT Id FROM dbo.Tenants WHERE [Key]=N'00000000-0000-4000-8000-000000000011'
        AND DB_NAME() LIKE N'Rust234Test[_]%' AND EXISTS (SELECT 1 FROM sys.extended_properties WHERE class=0 AND name=N'RustPortTestOwner')",&[])
        .await.unwrap().into_row().await.unwrap().expect("A marked disposable database with the synthetic tenant is required.");
    (db, row.get(0).unwrap())
}

fn item(queue: &str, reference: &str) -> Admission {
    admission(
        json!({"Name":queue,"Reference":reference,"Priority":"Low",
        "SpecificContent":{"Code":"A","lines":[1,2]},"DeferDate":"2034-01-02T03:00:00.100Z"}),
        1024,
    )
    .ok()
    .unwrap()
}

fn ok<T>(v: Result<T, ApiError>) -> T {
    v.unwrap_or_else(|e| panic!("Unexpected queue error: {}", e.into_response().status()))
}

async fn status<T>(v: Result<T, ApiError>) -> (StatusCode, u64) {
    let e = v.err().expect("Expected a queue error").into_response();
    let status = e.status();
    let bytes = axum::body::to_bytes(e.into_body(), 65536).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    (status, body["errorCode"].as_u64().unwrap())
}

const CLIENT: (Option<&str>, Option<Uuid>) = (Some("port-test"), None);

#[tokio::test]
#[ignore = "requires the marked 23.4 SQL Server fixture, queue and folder permission seeds"]
async fn sql_server_queue_reference_is_atomic_and_scoped() {
    let (db, tenant) = fixture().await;
    let reference = format!("rust-{}", Uuid::new_v4());
    let row = item("RustNativeQueue", &reference);
    let (o, _) = ok(options(Entity::Items, Some("$count=true"), false));
    let mut c = db.connect().await.unwrap();
    command(&mut c, "BEGIN TRANSACTION").await;
    let id = ok(insert(&mut c, tenant, 1, CLIENT, &row).await);
    let filter = Filter {
        id: Some(id),
        ..Default::default()
    };
    let (data, count) = ok(read(&mut c, tenant, 1, Entity::Items, &o, &filter).await);
    assert_eq!(count, Some(1));
    let v = &data[0];
    assert_eq!(v["Reference"], reference);
    assert_eq!(v["Priority"], "Low");
    assert_eq!(v["ReviewStatus"], "None");
    assert_eq!(v["Status"], "New");
    assert_eq!(v["SpecificContent"], json!({"Code":"A","lines":[1,2]}));
    assert_eq!(
        v["SpecificData"],
        r#"{"DynamicProperties":{"Code":"A","lines":[1,2]}}"#
    );
    assert_eq!(v["DeferDate"], "2034-01-02T03:00:00.100Z");
    assert_eq!(v["RowVersion"].as_str().unwrap().len(), 12);
    let (other, count) = ok(read(&mut c, tenant, 2, Entity::Items, &o, &filter).await);
    assert!(other.is_empty());
    assert_eq!(count, Some(0));
    let (other, _) = ok(read(
        &mut c,
        tenant.wrapping_add(1),
        1,
        Entity::Items,
        &o,
        &filter,
    )
    .await);
    assert!(other.is_empty());
    let duplicate_db = db.clone();
    let duplicate_ref = reference.clone();
    let (started, waiting) = tokio::sync::oneshot::channel();
    let mut duplicate = tokio::spawn(async move {
        let mut c = duplicate_db.connect().await.unwrap();
        command(&mut c, "BEGIN TRANSACTION").await;
        started.send(()).unwrap();
        status(
            insert(
                &mut c,
                tenant,
                1,
                CLIENT,
                &item("RustNativeQueue", &duplicate_ref),
            )
            .await,
        )
        .await
    });
    waiting.await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), &mut duplicate)
            .await
            .is_err()
    );
    command(&mut c, "COMMIT TRANSACTION").await;
    assert_eq!(duplicate.await.unwrap(), (StatusCode::CONFLICT, 1016));
    let audit=c.query("SELECT (SELECT COUNT_BIG(*) FROM dbo.QueueItems WHERE TenantId=@P1 AND Reference=@P3) AS ItemCount,
       (SELECT COUNT_BIG(*) FROM dbo.QueueItemUniqueReferences WHERE TenantId=@P1 AND Reference=@P3) AS ReferenceCount,
       (SELECT COUNT_BIG(*) FROM dbo.QueueItemEvents WHERE TenantId=@P1 AND QueueItemId=@P2 AND Action=1 AND Status=0 AND
         ReviewStatus=0 AND ExternalClientId=N'port-test' AND UserId IS NOT NULL AND OrganizationUnitId=1) AS EventCount",
       &[&tenant,&id,&reference]).await.unwrap().into_row().await.unwrap().unwrap();
    for col in ["ItemCount", "ReferenceCount", "EventCount"] {
        assert_eq!(audit.get::<i64, _>(col), Some(1));
    }
    let project = ok(options(
        Entity::Definitions,
        Some("$filter=Name%20eq%20'RustNativeQueue'&$count=true"),
        false,
    ));
    let (defs, count) = ok(read(
        &mut c,
        tenant,
        1,
        Entity::Definitions,
        &project.0,
        &project.1,
    )
    .await);
    assert_eq!(count, Some(1));
    assert_eq!(defs[0]["EnforceUniqueReference"], true);
    assert_eq!(defs[0]["Id"], v["QueueDefinitionId"]);
    let (zero, _) = ok(options(Entity::Items, Some("$top=0&$count=true"), false));
    assert_eq!(
        ok(read(&mut c, tenant, 1, Entity::Items, &zero, &filter).await),
        (vec![], Some(1))
    );
    // Remove just this test's committed row. Other tests and callers use their own UUID references.
    c.query("BEGIN TRAN; DELETE dbo.QueueItemEvents WHERE TenantId=@P1 AND QueueItemId=@P2;
        DELETE dbo.QueueItems WHERE TenantId=@P1 AND Id=@P2 AND Reference=@P3;
        DELETE dbo.QueueItemUniqueReferences WHERE TenantId=@P1 AND QueueDefinitionId=@P4 AND Reference=@P3; COMMIT;",
        &[&tenant,&id,&reference,&v["QueueDefinitionId"].as_i64().unwrap()]).await.unwrap().into_results().await.unwrap();
    command(&mut c, "BEGIN TRANSACTION").await;
    assert_eq!(
        status(insert(&mut c, tenant, 1, CLIENT, &item("RustNativeQueue", "  ")).await).await,
        (StatusCode::BAD_REQUEST, 1850)
    );
    let mut c = db.connect().await.unwrap();
    command(&mut c, "BEGIN TRANSACTION").await;
    assert_eq!(
        status(insert(&mut c, tenant, 2, CLIENT, &row).await)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
#[ignore = "requires the marked 23.4 SQL Server fixture, queue and folder permission seeds"]
async fn sql_server_shared_queue_sla_and_unsupported_admission() {
    let (db, tenant) = fixture().await;
    let name = format!("test-{}", Uuid::new_v4());
    let mut c = db.connect().await.unwrap();
    command(&mut c, "BEGIN TRANSACTION").await;
    let result=c.query("INSERT dbo.QueueDefinitions (TenantId,OrganizationUnitId,Name,MaxNumberOfRetries,AcceptAutomaticallyRetry,
        SlaInMinutes,RiskSlaInMinutes,IsDeleted,CreationTime) VALUES (@P1,1,@P2,0,0,90,35,0,GETUTCDATE());
        DECLARE @def bigint=SCOPE_IDENTITY();
        INSERT dbo.QueueOrganizationUnits (TenantId,QueueName,QueueDefinitionId,OrganizationUnitId,IsDeleted,CreationTime)
        VALUES (@P1,@P2,@def,1,0,GETUTCDATE()),(@P1,@P2,@def,2,0,GETUTCDATE());
        SELECT @def AS Id;",&[&tenant,&name]).await.unwrap().into_row().await.unwrap().unwrap();
    let def = result.get::<i64, _>("Id").unwrap();
    let id = ok(insert(&mut c, tenant, 2, CLIENT, &item(&name, "shared")).await);
    let check=c.query("SELECT i.OrganizationUnitId,i.Priority,i.HasDueDate,
        DATEDIFF(minute,i.CreationTime,i.DueDate) AS Deadline,DATEDIFF(minute,i.CreationTime,i.RiskSlaDate) AS Risk,
        e.OrganizationUnitId AS EventFolder FROM dbo.QueueItems i JOIN dbo.QueueItemEvents e ON e.QueueItemId=i.Id AND e.TenantId=i.TenantId
        WHERE i.Id=@P1 AND i.TenantId=@P2",&[&id,&tenant]).await.unwrap().into_row().await.unwrap().unwrap();
    assert_eq!(check.get::<i64, _>("OrganizationUnitId"), Some(1));
    assert_eq!(check.get::<i64, _>("EventFolder"), Some(2));
    assert_eq!(check.get::<i32, _>("Priority"), Some(0));
    assert_eq!(check.get::<bool, _>("HasDueDate"), Some(true));
    assert_eq!(check.get::<i32, _>("Deadline"), Some(90));
    assert_eq!(check.get::<i32, _>("Risk"), Some(35));
    let (o, _) = ok(options(Entity::Items, None, false));
    let f = Filter {
        id: Some(id),
        ..Default::default()
    };
    for folder in [1, 2] {
        assert_eq!(
            ok(read(&mut c, tenant, folder, Entity::Items, &o, &f).await)
                .0
                .len(),
            1
        );
    }
    c.query(
        "UPDATE dbo.QueueDefinitions SET Encrypted=1 WHERE TenantId=@P1 AND Id=@P2",
        &[&tenant, &def],
    )
    .await
    .unwrap()
    .into_results()
    .await
    .unwrap();
    let (redacted, _) = ok(read(&mut c, tenant, 1, Entity::Items, &o, &f).await);
    assert_eq!(redacted[0]["Encrypted"], true);
    assert!(redacted[0]["SpecificData"].is_null());
    assert!(redacted[0]["SpecificContent"].is_null());
    // THROW with XACT_ABORT rolls back this entire temporary queue and its links/items.
    assert_eq!(
        status(insert(&mut c, tenant, 1, CLIENT, &item(&name, "denied")).await)
            .await
            .0,
        StatusCode::NOT_IMPLEMENTED
    );
}
