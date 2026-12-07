//! Native ASP.NET Core SignalR Hub (`/signalr/robots`) implementing JSON Hub Protocol v1.
//!
//! Evidence sources: `UiPath.Orchestrator.Web.SignalR.dll` (`ApplicationBuilderExtensions`,
//! `RobotHub`, `RobotHubEventHandler`, `LicenseKeyAuthenticationHandler`).
use axum::{
    Json, Router,
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{RwLock, mpsc};
use uuid::Uuid;

use crate::{
    robots_service::{MachineContext, authenticate_machine},
    service::{App, Services},
};

/// ASP.NET Core SignalR JSON Hub Protocol record separator (ASCII 0x1E).
pub const RECORD_SEPARATOR: char = '\x1e';

#[derive(Clone, Default)]
pub struct RobotHubState {
    inner: Arc<RwLock<HubRegistry>>,
}

struct NegotiatedSession {
    context: MachineContext,
    expires_at: Instant,
}

struct RobotConnection {
    tx: mpsc::UnboundedSender<String>,
    machine_group: String,
    topic: String,
}

#[derive(Default)]
struct HubRegistry {
    connections: HashMap<String, RobotConnection>,
    groups: HashMap<String, HashSet<String>>,
    negotiated: HashMap<String, NegotiatedSession>,
}

impl RobotHubState {
    pub fn new() -> Self {
        Self::default()
    }

    async fn create_negotiation(&self, ctx: MachineContext) -> (String, String) {
        let connection_id = Uuid::new_v4().simple().to_string();
        let connection_token = Uuid::new_v4().simple().to_string();
        let mut guard = self.inner.write().await;
        let now = Instant::now();
        guard.negotiated.retain(|_, v| v.expires_at > now);
        guard.negotiated.insert(
            connection_token.clone(),
            NegotiatedSession {
                context: ctx,
                expires_at: now + Duration::from_secs(60),
            },
        );
        (connection_id, connection_token)
    }

    async fn take_negotiation(&self, token: &str) -> Option<MachineContext> {
        let mut guard = self.inner.write().await;
        let entry = guard.negotiated.remove(token)?;
        if entry.expires_at > Instant::now() {
            Some(entry.context)
        } else {
            None
        }
    }

    async fn register(
        &self,
        connection_id: String,
        tx: mpsc::UnboundedSender<String>,
        initial_groups: Vec<String>,
        machine_group: String,
        topic: String,
    ) {
        let mut guard = self.inner.write().await;
        guard.connections.insert(connection_id.clone(), RobotConnection { tx, machine_group, topic });
        for group in initial_groups {
            if !group.is_empty() {
                guard
                    .groups
                    .entry(group)
                    .or_default()
                    .insert(connection_id.clone());
            }
        }
    }

    async fn subscribe(&self, connection_id: &str, group: String) {
        if group.is_empty() {
            return;
        }
        let mut guard = self.inner.write().await;
        if guard.connections.contains_key(connection_id) {
            guard
                .groups
                .entry(group)
                .or_default()
                .insert(connection_id.to_owned());
        }
    }

    async fn unsubscribe(&self, connection_id: &str, group: &str) {
        let mut guard = self.inner.write().await;
        if let Some(members) = guard.groups.get_mut(group) {
            members.remove(connection_id);
            if members.is_empty() {
                guard.groups.remove(group);
            }
        }
    }

    async fn disconnect(&self, connection_id: &str) {
        let mut guard = self.inner.write().await;
        guard.connections.remove(connection_id);
        guard.groups.retain(|_, members| {
            members.remove(connection_id);
            !members.is_empty()
        });
    }

    /// The client subscribes to its own machine key as the SignalR method name.
    /// RetrieveConfiguration (3) wakes the heartbeat, which claims commands transactionally.
    pub async fn notify_machine(&self, machine_group: &str) {
        let notification = json!({"id": Uuid::new_v4(), "type": 3}).to_string();
        let args = [Value::String(notification)];
        let guard = self.inner.read().await;
        if let Some(members) = guard.groups.get(machine_group) {
            for member in members {
                if let Some(conn) = guard.connections.get(member)
                    && conn.machine_group == machine_group
                {
                    let _ = conn.tx.send(format_invocation(&conn.topic, &args));
                }
            }
        }
    }

}

pub fn format_frame(value: &Value) -> String {
    let mut text = value.to_string();
    text.push(RECORD_SEPARATOR);
    text
}

pub fn format_invocation(target: &str, arguments: &[Value]) -> String {
    format_frame(&json!({
        "type": 1,
        "target": target,
        "arguments": arguments,
    }))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/signalr/robots/negotiate", post(negotiate))
        .route("/signalr/robots", get(connect))
}

#[derive(Default, Deserialize)]
struct SignalRQuery {
    #[serde(rename = "negotiateVersion")]
    negotiate_version: Option<u32>,
    id: Option<String>,
    access_token: Option<String>,
}

async fn authenticate_signalr(
    s: &Services,
    headers: &HeaderMap,
    query: &SignalRQuery,
) -> Result<MachineContext, StatusCode> {
    if let Some(ref token) = query.id
        && let Some(ctx) = s.robot_hub.take_negotiation(token).await
    {
        return Ok(ctx);
    }
    authenticate_machine(s, headers, query.access_token.as_deref(), None)
        .await
        .map_err(|_| StatusCode::UNAUTHORIZED)
}

async fn negotiate(
    State(s): State<App>,
    headers: HeaderMap,
    Query(query): Query<SignalRQuery>,
) -> Result<Response, StatusCode> {
    let ctx = authenticate_signalr(&s, &headers, &query).await?;
    let (connection_id, connection_token) = s.robot_hub.create_negotiation(ctx).await;
    let body = if query.negotiate_version.unwrap_or(0) >= 1 {
        json!({
            "negotiateVersion": 1,
            "connectionId": connection_id,
            "connectionToken": connection_token,
            "availableTransports": [
                {
                    "transport": "WebSockets",
                    "transferFormats": ["Text"]
                }
            ]
        })
    } else {
        json!({
            "connectionId": connection_token,
            "availableTransports": [
                {
                    "transport": "WebSockets",
                    "transferFormats": ["Text"]
                }
            ]
        })
    };
    Ok((StatusCode::OK, Json(body)).into_response())
}

async fn connect(
    State(s): State<App>,
    headers: HeaderMap,
    Query(query): Query<SignalRQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let ctx = authenticate_signalr(&s, &headers, &query).await?;
    let hub = s.robot_hub.clone();
    Ok(ws.on_upgrade(move |socket| serve_socket(socket, hub, ctx)))
}

async fn serve_socket(socket: WebSocket, hub: RobotHubState, ctx: MachineContext) {
    let (mut sink, mut stream) = socket.split();

    // 1. SignalR JSON Hub Protocol handshake: client sends {"protocol":"json","version":1}\x1e
    let mut handshake_done = false;
    while let Some(Ok(msg)) = stream.next().await {
        match msg {
            Message::Text(text) => {
                if let Some(frame) = text.split(RECORD_SEPARATOR).next()
                    && let Ok(val) = serde_json::from_str::<Value>(frame)
                {
                    let protocol = val.get("protocol").and_then(Value::as_str);
                    let version = val.get("version").and_then(Value::as_u64);
                    if protocol == Some("json") && version == Some(1) {
                        let _ = sink.send(Message::Text(format_frame(&json!({})).into())).await;
                        handshake_done = true;
                        break;
                    } else {
                        let err = json!({"error": "Only SignalR JSON protocol v1 is supported."});
                        let _ = sink.send(Message::Text(format_frame(&err).into())).await;
                        return;
                    }
                }
                return;
            }
            Message::Close(_) => return,
            _ => {}
        }
    }
    if !handshake_done {
        return;
    }

    // 2. Register connection in `RobotHub.OnConnectedAsync` groups:
    //    - LicenseKey
    //    - RobotGroupName(HostMachineName, ServiceUserName, LicenseKey)
    //    - X-UIPATH-INSTALLATION-ID (when present)
    let connection_id = Uuid::new_v4().simple().to_string();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let mut initial_groups = vec![ctx.license_key.clone(), ctx.group_name()];
    if let Some(inst) = ctx.installation_id {
        initial_groups.push(inst.to_string());
    }
    hub.register(connection_id.clone(), tx.clone(), initial_groups, ctx.license_key, ctx.notification_topic)
        .await;

    let writer = tokio::spawn(async move {
        let mut keepalive = tokio::time::interval(Duration::from_secs(15));
        keepalive.tick().await;
        loop {
            tokio::select! {
                maybe = rx.recv() => {
                    let Some(frame) = maybe else { break; };
                    if sink.send(Message::Text(frame.into())).await.is_err() {
                        break;
                    }
                }
                _ = keepalive.tick() => {
                    if sink.send(Message::Text(format_frame(&json!({"type": 6})).into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    while let Some(Ok(msg)) = stream.next().await {
        match msg {
            Message::Text(text) => {
                for raw in text.split(RECORD_SEPARATOR) {
                    let raw = raw.trim();
                    if raw.is_empty() {
                        continue;
                    }
                    let Ok(frame) = serde_json::from_str::<Value>(raw) else {
                        continue;
                    };
                    match frame.get("type").and_then(Value::as_u64) {
                        Some(6) => {
                            let _ = tx.send(format_frame(&json!({"type": 6})));
                        }
                        Some(1) => {
                            let target = frame.get("target").and_then(Value::as_str).unwrap_or("");
                            let invocation_id = frame.get("invocationId").and_then(Value::as_str);
                            let arg0 = frame
                                .get("arguments")
                                .and_then(Value::as_array)
                                .and_then(|a| a.first())
                                .and_then(Value::as_str);
                            let error = match (target, arg0) {
                                ("Subscribe", Some(group)) => {
                                    hub.subscribe(&connection_id, group.to_owned()).await;
                                    None
                                }
                                ("Unsubscribe", Some(group)) => {
                                    hub.unsubscribe(&connection_id, group).await;
                                    None
                                }
                                _ => Some(format!("Unknown RobotHub method '{target}'.")),
                            };
                            if let Some(id) = invocation_id {
                                let reply = if let Some(err) = error {
                                    json!({"type": 3, "invocationId": id, "error": err})
                                } else {
                                    json!({"type": 3, "invocationId": id})
                                };
                                let _ = tx.send(format_frame(&reply));
                            }
                        }
                        Some(7) => break,
                        _ => {}
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    hub.disconnect(&connection_id).await;
    drop(tx);
    let _ = writer.await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hub_routes_notifications_to_subscribed_groups() {
        let hub = RobotHubState::new();
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.register("conn-1".into(), tx, vec!["lic-a".into()], "lic-a".into(), "topic-a".into()).await;
        let (tx, mut other) = mpsc::unbounded_channel();
        hub.register("conn-2".into(), tx, vec!["lic-b".into()], "lic-b".into(), "topic-b".into()).await;
        hub.subscribe("conn-2", "lic-a".into()).await;
        hub.notify_machine("lic-a").await;
        assert!(other.try_recv().is_err());
        let frame = rx.recv().await.expect("expected notification");
        assert!(frame.ends_with(RECORD_SEPARATOR));
        let parsed: Value =
            serde_json::from_str(frame.trim_end_matches(RECORD_SEPARATOR)).unwrap();
        assert_eq!(parsed["type"], 1);
        assert_eq!(parsed["target"], "topic-a");
        let inner: Value =
            serde_json::from_str(parsed["arguments"][0].as_str().unwrap()).unwrap();
        assert_eq!(inner["type"], 3);

        hub.unsubscribe("conn-1", "lic-a").await;
        hub.notify_machine("lic-a").await;
        assert!(rx.try_recv().is_err());
    }
}
