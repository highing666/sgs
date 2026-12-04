use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use sgs_core::PROTOCOL_VERSION;
use tracing::{debug, warn};

use crate::protocol::{ClientMessage, ServerMessage};

pub async fn ws_handler(ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(handle_socket)
}

async fn handle_socket(mut socket: WebSocket) {
    let welcome = ServerMessage::Welcome {
        protocol_version: PROTOCOL_VERSION,
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    if send_json(&mut socket, &welcome).await.is_err() {
        return;
    }

    while let Some(frame) = socket.recv().await {
        match frame {
            Ok(Message::Text(text)) => {
                let reply = match serde_json::from_str::<ClientMessage>(&text) {
                    Ok(ClientMessage::Ping { seq }) => ServerMessage::Pong { seq },
                    Ok(ClientMessage::JoinRoom { .. }) => ServerMessage::ActionRejected {
                        prompt_id: 0,
                        reason: "room lifecycle not implemented yet (M3)".to_owned(),
                    },
                    Ok(ClientMessage::SubmitAction { prompt_id, .. }) => {
                        ServerMessage::ActionRejected {
                            prompt_id,
                            reason: "no active match prompt (M0 smoke server)".to_owned(),
                        }
                    }
                    Err(err) => {
                        debug!(error = %err, "invalid client ws message");
                        ServerMessage::ActionRejected {
                            prompt_id: 0,
                            reason: format!("invalid message: {err}"),
                        }
                    }
                };
                if send_json(&mut socket, &reply).await.is_err() {
                    break;
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_)) => {}
            Err(err) => {
                warn!(error = %err, "websocket receive error");
                break;
            }
        }
    }
}

async fn send_json(socket: &mut WebSocket, msg: &ServerMessage) -> Result<(), axum::Error> {
    let payload = serde_json::to_string(msg).expect("ServerMessage serialization cannot fail");
    socket.send(Message::Text(payload.into())).await
}
