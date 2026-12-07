use super::{ApiError, App, HeaderMap, Response, Services, State, authenticate_machine};
use base64::{Engine, engine::general_purpose::STANDARD};
use orchestrator_sql::{Connection, DbError};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

type Settings = BTreeMap<String, String>;

fn hash(values: &Settings) -> String {
    let mut hash = Sha256::new();
    for value in values.values() {
        let value = if value.is_empty() { "<empty>" } else { value };
        hash.update(
            value
                .encode_utf16()
                .map(|c| if c < 128 { c as u8 } else { b'?' })
                .collect::<Vec<_>>(),
        );
    }
    STANDARD.encode(hash.finalize())
}

pub(super) async fn load(
    s: &Services,
    db: &mut Connection,
    tenant_id: i32,
    processes: Uuid,
    libraries: Uuid,
) -> Result<Settings, ApiError> {
    let tenant = db.query("SELECT Name, [Key], AccountId FROM dbo.Tenants WHERE Id=@P1 AND IsActive=1 AND IsDeleted=0", &[&tenant_id])
        .await.map_err(DbError::from)?.into_row().await.map_err(DbError::from)?.ok_or_else(ApiError::missing)?;
    let base = format!("{}/", s.base.trim_end_matches('/'));
    let mut app = Settings::new();
    for key in [
        "ConfigurationUrl",
        "MonitoringUrl",
        "MediaRecordingUrl",
        "QueuesSvcUrl",
        "LoggingUrl",
        "NotificationHubUrl",
    ] {
        app.insert(key.into(), base.clone());
    }
    app.extend([
        ("DeploymentType".into(), "OnPrem".into()),
        ("Scalability.Heartbeat.PeriodSeconds".into(), "30".into()),
        (
            "Auth.OAuth.SharedRobotOAuthAuthority".into(),
            s.authority.clone(),
        ),
    ]);
    let registration = db.query("SELECT c.ClientId FROM [identity].Clients c
        JOIN [identity].ClientDetails d ON d.ClientId=c.Id AND d.IsDeleted=0
        JOIN [identity].Partitions p ON p.Id=d.PartitionId AND p.Status=0
        JOIN dbo.Tenants t ON TRY_CONVERT(uniqueidentifier,t.[Key])=p.GlobalId
        WHERE t.Id=@P1 AND c.ClientName=N'Robot.S2S' AND c.NonEditable=1 AND c.Enabled=1",
        &[&tenant_id]).await.map_err(DbError::from)?.into_first_result().await.map_err(DbError::from)?;
    if let [client] = registration.as_slice() {
        let id: &str = client.get("ClientId").ok_or_else(ApiError::internal)?;
        app.insert("Auth.OAuth.SharedRobotOAuthClientId".into(), id.to_owned());
    }
    let mut settings = Settings::new();
    for (name, column) in [
        ("TenantName", "Name"),
        ("TenantKey", "Key"),
        ("AccountId", "AccountId"),
        ("PartitionKey", "AccountId"),
    ] {
        if let Some(value) = tenant.try_get::<&str, _>(column).map_err(DbError::from)? {
            settings.insert(name.into(), value.into());
        }
    }
    settings.extend([
        ("TenantId".into(), tenant_id.to_string()),
        ("IsMsiDeployment".into(), "True".into()),
        ("Scalability.SignalR.Enabled".into(), "True".into()),
        ("Scalability.SignalR.Transport".into(), "0".into()),
        (
            "Scalability.SignalR.Robot.SkipNegotiation".into(),
            "False".into(),
        ),
        ("AttendedRobot.RunDisconnectedHours".into(), "0".into()),
    ]);
    // Application defaults precede tenant overrides. Never expose arbitrary Settings rows.
    let rows = db.query("SELECT Name, Value FROM dbo.Settings WHERE UserId IS NULL
        AND ((TenantId IS NULL AND Name IN ('InstallationId','ConfigurationUrl','MonitoringUrl','QueuesSvcUrl','LoggingUrl','MediaRecordingUrl','NotificationHubUrl'))
          OR ((TenantId IS NULL OR TenantId=@P1) AND Name IN ('AttendedRobot.RunDisconnectedHours','Scalability.SignalR.Enabled')))
        ORDER BY CASE WHEN TenantId IS NULL THEN 0 ELSE 1 END, Id", &[&tenant_id])
        .await.map_err(DbError::from)?.into_first_result().await.map_err(DbError::from)?;
    for row in rows {
        let (Some(name), Some(value)) = (row.get::<&str, _>("Name"), row.get::<&str, _>("Value"))
        else {
            continue;
        };
        if app.contains_key(name) || name == "InstallationId" {
            if !value.trim().is_empty() {
                app.insert(name.into(), value.into());
            }
        } else {
            settings.insert(name.into(), value.into());
        }
    }
    let signalr = settings["Scalability.SignalR.Enabled"].eq_ignore_ascii_case("true");
    settings.insert(
        "Scalability.SignalR.AvailableTransports".into(),
        if signalr { "1" } else { "0" }.into(),
    );
    if signalr {
        settings.insert("SignalRCoreUrl".into(), format!("{base}signalr/robots"));
    }
    let mut feeds = Vec::new();
    for (purpose, entity, id) in [
        ("Processes", "Processes", processes),
        ("Libraries", "Libraries", libraries),
    ] {
        let url = format!("{base}nuget/v3/{id}/index.json");
        feeds.push(json!({"DisplayName":purpose,"PackagePurpose":purpose,"DeploymentUrl":url,
            "PublishRelativeUrl":format!("odata/{entity}/UiPath.Server.Configuration.OData.UploadPackage"),
            "AuthenticationType":"Secure"}));
        if purpose == "Processes" {
            settings.insert("DeploymentUrl".into(), url);
            settings.insert("InternalDeployment".into(), "true".into());
        } else {
            settings.insert("ActivitiesFeed".into(), url.clone());
            settings.insert("Deployment.Libraries.Url".into(), url);
            settings.insert("Deployment.Libraries.Internal".into(), "true".into());
        }
    }
    settings.insert("Deployment.Nuget.Feeds".into(), json!(feeds).to_string());
    let stamp = format!("{}-{}", hash(&app), hash(&settings));
    settings.extend(app);
    settings.insert("ServiceSettingsStamp".into(), stamp);
    Ok(settings)
}

pub(super) async fn get(State(s): State<App>, headers: HeaderMap) -> Result<Response, ApiError> {
    let machine = authenticate_machine(&s, &headers, None, None).await?;
    let mut db = s.db.connect().await?;
    let (p, l) = crate::packages::ensure_tenant_feeds(&mut db, machine.tenant_id).await?;
    let settings = load(&s, &mut db, machine.tenant_id, p, l).await?;
    let (keys, values): (Vec<_>, Vec<_>) = settings.into_iter().unzip();
    Ok(crate::odata::response(
        axum::http::StatusCode::OK,
        json!({
            "@odata.context":format!("{}/odata/$metadata#UiPath.Server.Configuration.OData.Dictionary_2OfString_String",s.base),
            "Keys":keys,"Values":values
        }),
    ))
}
