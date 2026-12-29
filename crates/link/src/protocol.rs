//! Paquetes del protocolo KDE Connect v7 (JSON delimitado por `\n`, ADR 0019).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// Paquete base del protocolo KDE Connect.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkPacket {
    pub id: i64,
    #[serde(rename = "type")]
    pub packet_type: String,
    #[serde(default)]
    pub body: Value,
    #[serde(rename = "payloadSize", skip_serializing_if = "Option::is_none")]
    pub payload_size: Option<i64>,
    #[serde(rename = "payloadTransferInfo", skip_serializing_if = "Option::is_none")]
    pub payload_transfer_info: Option<Value>,
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl NetworkPacket {
    pub fn new(packet_type: &str, body: Value) -> Self {
        Self {
            id: now_millis(),
            packet_type: packet_type.to_string(),
            body,
            payload_size: None,
            payload_transfer_info: None,
        }
    }

    pub fn new_identity(device_id: &str, device_name: &str, tcp_port: Option<u16>) -> Self {
        let mut body = serde_json::json!({
            "deviceId": device_id,
            "deviceName": device_name,
            "protocolVersion": 7,
            "deviceType": "desktop",
            "incomingCapabilities": [
                "kdeconnect.battery",
                "kdeconnect.clipboard",
                "kdeconnect.notification",
                "kdeconnect.ping",
                "kdeconnect.share.request",
                "kdeconnect.telephony",
                "kdeconnect.mpris"
            ],
            "outgoingCapabilities": [
                "kdeconnect.clipboard",
                "kdeconnect.findmyphone.request",
                "kdeconnect.notification.reply",
                "kdeconnect.notification.request",
                "kdeconnect.ping",
                "kdeconnect.share.request",
                "kdeconnect.mpris.request"
            ]
        });
        if let Some(port) = tcp_port {
            body["tcpPort"] = serde_json::json!(port);
        }
        Self::new("kdeconnect.identity", body)
    }

    pub fn new_pair(pair: bool) -> Self {
        Self::new("kdeconnect.pair", serde_json::json!({ "pair": pair }))
    }

    #[allow(dead_code)]
    pub fn new_ping() -> Self {
        Self::new("kdeconnect.ping", serde_json::json!({}))
    }

    pub fn new_ring_phone() -> Self {
        Self::new("kdeconnect.findmyphone.request", serde_json::json!({}))
    }

    pub fn new_clipboard(content: &str) -> Self {
        Self::new(
            "kdeconnect.clipboard",
            serde_json::json!({ "content": content }),
        )
    }

    pub fn new_notification_reply(reply_id: &str, message: &str) -> Self {
        Self::new(
            "kdeconnect.notification.reply",
            serde_json::json!({
                "requestReplyId": reply_id,
                "message": message,
            }),
        )
    }

    pub fn new_notification_cancel(phone_notif_id: &str) -> Self {
        Self::new(
            "kdeconnect.notification.request",
            serde_json::json!({ "cancel": phone_notif_id }),
        )
    }

    pub fn new_mpris_action(action: &str) -> Self {
        Self::new(
            "kdeconnect.mpris.request",
            serde_json::json!({
                "player": "",
                "action": action,
            }),
        )
    }

    pub fn new_share_file(filename: &str, size: i64, transfer_port: u16) -> Self {
        Self {
            id: now_millis(),
            packet_type: "kdeconnect.share.request".to_string(),
            body: serde_json::json!({
                "filename": filename,
                "numberOfFiles": 1,
                "totalPayloadSize": size,
            }),
            payload_size: Some(size),
            payload_transfer_info: Some(serde_json::json!({ "port": transfer_port })),
        }
    }

    pub fn new_share_url(url: &str) -> Self {
        Self::new("kdeconnect.share.request", serde_json::json!({ "url": url }))
    }

    /// Serializa como una única línea JSON terminada en `\n`.
    pub fn to_wire_line(&self) -> Result<Vec<u8>, String> {
        let mut bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}
