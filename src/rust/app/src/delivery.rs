use crate::{
    access::ApiError,
    config::{Catalog, Publisher},
};
use axum::http::StatusCode;
use chrono::{NaiveDateTime, SecondsFormat};
use orchestrator_sql::{Connection, Database, DbError};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    error::Error,
    time::{Duration, Instant},
};
use uuid::Uuid;

const SUBSCRIBER: &str = "rust-orchestrator.resource-catalog";

/// Enqueue on the same SQL connection and transaction as the resource mutation.
/// Only our dedicated delivery records can be consumed by this subscriber.
pub async fn enqueue(
    conn: &mut Connection,
    tenant_id: i32,
    tenant: Uuid,
    kind: &str,
    entity_key: Uuid,
    data: &Value,
) -> Result<(), ApiError> {
    let (event, topic, state) = match kind {
        "entity.created" => ("com.uipath.resourcecatalog.entity.created", "entities.create", 1),
        "entity.updated" => ("com.uipath.resourcecatalog.entity.updated", "entities.update", 3),
        "entity.deleted" => ("com.uipath.resourcecatalog.entity.deleted", "entities.delete", 2),
        "entity.linked" => ("com.uipath.resourcecatalog.entity.linked", "entities.link", 3),
        "entity.unlinked" => ("com.uipath.resourcecatalog.entity.unlinked", "entities.unlink", 3),
        "folder.created" => ("com.uipath.orchestrator.folder.created", "folders.create", 1),
        "folder.updated" => ("com.uipath.orchestrator.folder.updated", "folders.update", 3),
        "folder.deleted" => ("com.uipath.orchestrator.folder.deleted", "folders.delete", 2),
        _ => return Err(ApiError::bad("Unknown Resource Catalog event type.")),
    };
    let id = Uuid::new_v4();
    let payload = serde_json::to_string(data).map_err(|_| ApiError::internal())?;
    conn.execute(
        "DECLARE @now datetime=GETUTCDATE();
         INSERT dbo.Ledger(EntityId,EntityName,CorrelationId,CustomData,State,CreationTime,TenantId,EventName,TenantKey)
         VALUES(CONVERT(nvarchar(36),@P1),@P2,@P3,@P4,@P5,@now,@P6,@P7,@P8);
         DECLARE @id bigint=CONVERT(bigint,SCOPE_IDENTITY());
         INSERT dbo.LedgerDeliveries(LedgerId,SubscriberId,ClientId,Lease,CreatedTime,LastUpdatedTime,VisibleAfter,Retries)
         VALUES(@id,@P9,@P9,@now,@now,@now,@now,0);",
        &[&entity_key,&topic,&id,&payload,&state,&tenant_id,&event,&tenant,&SUBSCRIBER]
    ).await.map_err(DbError::from)?;
    Ok(())
}

pub fn start(db: Database, client: Client, authority: &str, catalog: Catalog) {
    for publisher in catalog.publishers {
        let worker = Worker {
            db: db.clone(),
            client: client.clone(),
            token_url: format!("{}/connect/token", authority.trim_end_matches('/')),
            message_url: catalog.message_url.clone(),
            publisher,
            token: None,
        };
        tokio::spawn(worker.run());
    }
}

struct Worker {
    db: Database,
    client: Client,
    message_url: String,
    token_url: String,
    publisher: Publisher,
    token: Option<(Instant, String)>,
}
#[derive(Deserialize)]
struct AccessToken {
    access_token: String,
    expires_in: u64,
}
type Failure = Box<dyn Error + Send + Sync>;

impl Worker {
    async fn token(&mut self) -> Result<&str, Failure> {
        if self
            .token
            .as_ref()
            .is_none_or(|(until, _)| Instant::now() >= *until)
        {
            let secret = std::env::var(&self.publisher.secret_env)?;
            let client_id =
                url::form_urlencoded::byte_serialize(self.publisher.client_id.as_bytes())
                    .collect::<String>();
            let encoded_secret =
                url::form_urlencoded::byte_serialize(secret.as_bytes()).collect::<String>();
            let response = self
                .client
                .post(&self.token_url)
                .basic_auth(client_id, Some(encoded_secret))
                .form(&[
                    ("grant_type", "client_credentials"),
                    ("scope", "MB.Subscriber.ResourceCatalog"),
                ])
                .send()
                .await?
                .error_for_status()?
                .json::<AccessToken>()
                .await?;
            let cache_seconds = response.expires_in.min(3600).saturating_sub(15);
            self.token = Some((
                Instant::now() + Duration::from_secs(cache_seconds),
                response.access_token,
            ));
        }
        Ok(&self.token.as_ref().ok_or("no token acquired")?.1)
    }

    async fn send(&mut self, event: Value) -> Result<(), Failure> {
        let request = self.client.post(&self.message_url);
        let response = request
            .bearer_auth(self.token().await?)
            .header("Content-Type", "application/cloudevents+json")
            .json(&event)
            .send()
            .await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            self.token = None;
        }
        if !response.status().is_success() {
            return Err("Catalog has not acknowledged this event".into());
        }
        Ok(())
    }

    async fn deliver(&mut self) -> Result<bool, Failure> {
        let mut connection = self.db.connect().await?;
        let tenant = self.publisher.tenant;
        // The session lock serializes delivery for this tenant across replicas.
        // It is released by dropping the connection, including after a crash.
        let lock = format!("{SUBSCRIBER}/{tenant}");
        let row=connection.query(
            "DECLARE @r int; EXEC @r=sys.sp_getapplock @Resource=@P1,@LockMode='Exclusive',@LockOwner='Session',@LockTimeout=0;
             IF @r>=0 BEGIN
               SELECT entry.* FROM (SELECT TOP (1) d.Id,d.VisibleAfter,l.CorrelationId,l.EventName,l.CreationTime,l.CustomData
                 FROM dbo.LedgerDeliveries d WITH (READCOMMITTEDLOCK) JOIN dbo.Ledger l ON l.LedgerId=d.LedgerId
                 WHERE d.SubscriberId=@P2 AND d.ClientId=@P2 AND l.TenantKey=@P3 ORDER BY l.LedgerId) entry
               WHERE entry.VisibleAfter<=GETUTCDATE(); END",
            &[&lock,&SUBSCRIBER,&tenant]).await?.into_row().await?;
        let Some(row) = row else { return Ok(false) };
        let id: i64 = row.try_get("Id")?.ok_or("missing delivery id")?;
        let event_id: Uuid = row.try_get("CorrelationId")?.ok_or("missing event id")?;
        let timestamp: NaiveDateTime = row.try_get("CreationTime")?.ok_or("missing event time")?;
        let event = json!({"specversion":"1.0","id":event_id,"source":"/orchestrator","tenantid":tenant,
            "type":row.try_get::<&str,_>("EventName")?.ok_or("missing event name")?,
            "time":timestamp.and_utc().to_rfc3339_opts(SecondsFormat::Millis,true),
            "data":serde_json::from_str::<Value>(row.try_get::<&str,_>("CustomData")?.ok_or("missing event data")?)?});
        if self.send(event).await.is_err() {
            connection.execute(
                "UPDATE dbo.LedgerDeliveries SET Retries=Retries+1, LastUpdatedTime=GETUTCDATE(),
                 VisibleAfter=DATEADD(second,CASE WHEN Retries>=5 THEN 30 ELSE POWER(2,Retries) END,GETUTCDATE())
                 WHERE Id=@P1 AND SubscriberId=@P2",&[&id,&SUBSCRIBER]).await?;
            return Err("Catalog did not acknowledge the pending event".into());
        }
        connection
            .execute(
                "DELETE dbo.LedgerDeliveries WHERE Id=@P1 AND SubscriberId=@P2 AND ClientId=@P2",
                &[&id, &SUBSCRIBER],
            )
            .await?;
        Ok(true)
    }

    async fn run(mut self) {
        let mut failing = false;
        loop {
            match self.deliver().await {
                Ok(true) => {
                    failing = false;
                    continue;
                }
                Ok(false) => (),
                Err(_) => {
                    if !failing {
                        eprintln!(
                            "Catalog delivery for tenant {} will retry.",
                            self.publisher.tenant
                        );
                    }
                    failing = true;
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}
