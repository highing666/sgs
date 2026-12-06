use std::net::{IpAddr, SocketAddr};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Extension, State};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::AppState;
use crate::protocol::{ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerMessage};
use crate::room::{ConnContext, WsCommand};

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    let is_loopback =
        connect_info.is_some_and(|Extension(ConnectInfo(addr))| is_loopback_ip(addr.ip()));
    ws.on_upgrade(move |socket| handle_socket(socket, state, is_loopback))
}

/// Returns `true` for IPv4 loopback (`127.0.0.0/8`), IPv6 loopback (`::1`),
/// and IPv4-mapped IPv6 loopback (`::ffff:127.0.0.1`) received on dual-stack `[::]` sockets.
pub(crate) fn is_loopback_ip(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
}

async fn handle_socket(socket: WebSocket, state: AppState, is_loopback: bool) {
    let conn_id = state.hub.allocate_conn_id().await;
    let (tx, mut rx) = mpsc::unbounded_channel::<WsCommand>();
    let conn = ConnContext {
        conn_id,
        is_loopback,
        tx: tx.clone(),
    };

    let (mut ws_tx, mut ws_rx) = socket.split();

    let welcome = ServerMessage::Welcome {
        protocol_version: PROTOCOL_VERSION,
        server_version: env!("CARGO_PKG_VERSION").to_owned(),
        is_loopback,
    };
    if send_json(&mut ws_tx, &welcome).await.is_err() {
        return;
    }

    loop {
        tokio::select! {
            maybe_cmd = rx.recv() => {
                match maybe_cmd {
                    Some(WsCommand::Send(msg)) => {
                        if send_json(&mut ws_tx, &msg).await.is_err() {
                            break;
                        }
                    }
                    Some(WsCommand::SendAndClose(msg)) => {
                        let _ = send_json(&mut ws_tx, &msg).await;
                        let _ = ws_tx.send(Message::Close(None)).await;
                        break;
                    }
                    None => break,
                }
            }
            maybe_frame = ws_rx.next() => {
                match maybe_frame {
                    Some(Ok(Message::Text(text))) => {
                        match serde_json::from_str::<ClientMessage>(&text) {
                            Ok(ClientMessage::Ping { seq }) => {
                                let _ = tx.send(WsCommand::Send(ServerMessage::Pong { seq }));
                            }
                            Ok(ClientMessage::JoinRoom { nickname, session_token }) => {
                                state.hub.join_room(&conn, nickname, session_token).await;
                            }
                            Ok(ClientMessage::RoomControl { control }) => {
                                state.hub.handle_room_control(&conn, control).await;
                            }
                            Ok(ClientMessage::SubmitAction { prompt_id, .. }) => {
                                let _ = tx.send(WsCommand::Send(ServerMessage::ActionRejected {
                                    prompt_id,
                                    reason: "当前房间尚未进入对局决策阶段".to_owned(),
                                }));
                            }
                            Err(err) => {
                                debug!(error = %err, "invalid client ws message");
                                let _ = tx.send(WsCommand::Send(ServerMessage::Error {
                                    code: ErrorCode::InvalidMessage,
                                    reason: format!("invalid message: {err}"),
                                }));
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_))) => {}
                    Some(Err(err)) => {
                        warn!(error = %err, "websocket receive error");
                        break;
                    }
                }
            }
        }
    }

    state.hub.disconnect(conn_id).await;
}

async fn send_json(
    ws_tx: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    msg: &ServerMessage,
) -> Result<(), axum::Error> {
    let payload = serde_json::to_string(msg).expect("ServerMessage serialization cannot fail");
    ws_tx.send(Message::Text(payload.into())).await
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;

    #[test]
    fn detects_ipv4_ipv6_and_ipv4_mapped_loopback_addresses() {
        assert!(is_loopback_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_loopback_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        let mapped_loopback = Ipv4Addr::LOCALHOST.to_ipv6_mapped();
        assert!(is_loopback_ip(IpAddr::V6(mapped_loopback)));

        assert!(!is_loopback_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 42))));
        let mapped_lan = Ipv4Addr::new(192, 168, 1, 42).to_ipv6_mapped();
        assert!(!is_loopback_ip(IpAddr::V6(mapped_lan)));
        assert!(!is_loopback_ip(IpAddr::V6(
            "2001:db8::1".parse::<Ipv6Addr>().unwrap()
        )));
    }
}
