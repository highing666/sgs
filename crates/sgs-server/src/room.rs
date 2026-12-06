use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::{Mutex, mpsc};

use crate::protocol::{
    ErrorCode, MAX_HUMAN_MEMBERS, MemberId, RoomControl, RoomId, RoomMemberView, RoomPhase,
    RoomPublicState, RoomSettings, ServerMessage,
};

const MAX_NICKNAME_CHARS: usize = 24;
const PASSCODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Debug)]
pub(crate) enum WsCommand {
    Send(ServerMessage),
    SendAndClose(ServerMessage),
}

pub(crate) type WsSender = mpsc::UnboundedSender<WsCommand>;

#[derive(Clone, Debug)]
pub(crate) struct ConnContext {
    pub conn_id: u64,
    pub is_loopback: bool,
    pub tx: WsSender,
}

struct MemberRecord {
    member_id: MemberId,
    nickname: String,
    session_token: String,
    active_conn: Option<(u64, WsSender)>,
}

struct Room {
    id: RoomId,
    phase: RoomPhase,
    settings: RoomSettings,
    members: Vec<MemberRecord>,
    host_member_id: Option<MemberId>,
}

impl Room {
    fn new(id: RoomId) -> Self {
        Self {
            id,
            phase: RoomPhase::Lobby,
            settings: RoomSettings::default(),
            members: Vec::new(),
            host_member_id: None,
        }
    }

    fn public_state(&self) -> RoomPublicState {
        let members = self
            .members
            .iter()
            .map(|m| RoomMemberView {
                member_id: m.member_id.clone(),
                nickname: m.nickname.clone(),
                online: m.active_conn.is_some(),
                is_host: self.host_member_id.as_ref() == Some(&m.member_id),
                seat: None,
                ai_takeover: false,
            })
            .collect();

        RoomPublicState {
            room_id: self.id.clone(),
            phase: self.phase,
            host_member_id: self.host_member_id.clone(),
            max_humans: MAX_HUMAN_MEMBERS,
            settings: self.settings.clone(),
            members,
        }
    }

    fn broadcast_snapshot(&self) {
        let msg = ServerMessage::RoomSnapshot {
            room: self.public_state(),
        };
        for member in &self.members {
            if let Some((_, tx)) = &member.active_conn {
                let _ = tx.send(WsCommand::Send(msg.clone()));
            }
        }
    }

    fn find_member_by_conn(&self, conn_id: u64) -> Option<usize> {
        self.members
            .iter()
            .position(|m| m.active_conn.as_ref().is_some_and(|(id, _)| *id == conn_id))
    }

    fn find_member_by_id(&self, member_id: &MemberId) -> Option<usize> {
        self.members.iter().position(|m| &m.member_id == member_id)
    }

    fn find_member_by_token(&self, token: &str) -> Option<usize> {
        self.members
            .iter()
            .position(|m| constant_time_eq(m.session_token.as_bytes(), token.as_bytes()))
    }

    fn promote_next_host(&mut self) {
        self.host_member_id = self
            .members
            .iter()
            .find(|m| m.active_conn.is_some())
            .or_else(|| self.members.first())
            .map(|m| m.member_id.clone());
    }
}

struct RoomRegistry {
    rooms: HashMap<RoomId, Room>,
    default_room_id: RoomId,
    next_conn_id: u64,
    one_time_passcode: Option<String>,
}

/// Thread-safe multi-room capable hub (single default room in v1).
#[derive(Clone)]
pub(crate) struct RoomHub {
    inner: Arc<Mutex<RoomRegistry>>,
}

impl RoomHub {
    pub fn new(admin_passcode: String) -> Self {
        let default_room_id = RoomId::default_room();
        let mut rooms = HashMap::new();
        rooms.insert(default_room_id.clone(), Room::new(default_room_id.clone()));
        Self {
            inner: Arc::new(Mutex::new(RoomRegistry {
                rooms,
                default_room_id,
                next_conn_id: 1,
                one_time_passcode: Some(admin_passcode),
            })),
        }
    }

    pub async fn allocate_conn_id(&self) -> u64 {
        let mut reg = self.inner.lock().await;
        let id = reg.next_conn_id;
        reg.next_conn_id += 1;
        id
    }

    pub async fn join_room(
        &self,
        conn: &ConnContext,
        nickname: String,
        session_token: Option<String>,
    ) {
        let mut reg = self.inner.lock().await;
        let room_id = reg.default_room_id.clone();
        let room = reg
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");

        // Reconnect / takeover flow when a SessionToken is supplied.
        if let Some(raw_token) = session_token {
            let token = raw_token.trim();
            if token.is_empty() {
                send_error(&conn.tx, ErrorCode::InvalidSessionToken, "无效的会话凭证");
                return;
            }

            let Some(idx) = room.find_member_by_token(token) else {
                send_error(
                    &conn.tx,
                    ErrorCode::InvalidSessionToken,
                    "会话已失效或已被移出房间，请重新输入昵称加入",
                );
                return;
            };

            // Reject if this exact connection is already bound to a different member.
            if let Some(bound_idx) = room.find_member_by_conn(conn.conn_id)
                && bound_idx != idx
            {
                send_error(
                    &conn.tx,
                    ErrorCode::InvalidMessage,
                    "当前连接已加入房间，请先离开后再切换身份",
                );
                return;
            }

            let old_conn = room.members[idx].active_conn.take();
            let member_id = room.members[idx].member_id.clone();
            let member_nickname = room.members[idx].nickname.clone();
            let member_token = room.members[idx].session_token.clone();

            if let Some((old_conn_id, old_tx)) = old_conn
                && old_conn_id != conn.conn_id
            {
                let _ = old_tx.send(WsCommand::SendAndClose(ServerMessage::Error {
                    code: ErrorCode::SessionSuperseded,
                    reason: "该会话已在新标签页或新设备登录，当前连接已断开".to_owned(),
                }));
            }

            room.members[idx].active_conn = Some((conn.conn_id, conn.tx.clone()));

            let _ = conn
                .tx
                .send(WsCommand::Send(ServerMessage::SessionAssigned {
                    room_id,
                    member_id,
                    nickname: member_nickname,
                    session_token: member_token,
                    reconnected: true,
                }));
            room.broadcast_snapshot();
            return;
        }

        // Fresh join without SessionToken.
        if room.find_member_by_conn(conn.conn_id).is_some() {
            send_error(&conn.tx, ErrorCode::InvalidMessage, "当前连接已在房间中");
            return;
        }

        if room.phase != RoomPhase::Lobby {
            send_error(
                &conn.tx,
                ErrorCode::MatchInProgress,
                "对局已开始，暂不接受无会话凭证的新连接",
            );
            return;
        }

        let trimmed = nickname.trim();
        let char_count = trimmed.chars().count();
        if char_count == 0 || char_count > MAX_NICKNAME_CHARS {
            send_error(
                &conn.tx,
                ErrorCode::InvalidNickname,
                "昵称不能为空且不能超过 24 个字符",
            );
            return;
        }

        if room.members.len() >= usize::from(MAX_HUMAN_MEMBERS) {
            send_error(
                &conn.tx,
                ErrorCode::RoomFull,
                "房间人数已满（最多 8 名真人）",
            );
            return;
        }

        if room.members.iter().any(|m| m.nickname == trimmed) {
            send_error(
                &conn.tx,
                ErrorCode::NicknameTaken,
                format!("昵称「{trimmed}」已被占用，请更换其他昵称"),
            );
            return;
        }

        let member_id = MemberId(format!("m-{}", random_hex(8)));
        let session_token = random_hex(32);

        room.members.push(MemberRecord {
            member_id: member_id.clone(),
            nickname: trimmed.to_owned(),
            session_token: session_token.clone(),
            active_conn: Some((conn.conn_id, conn.tx.clone())),
        });

        if room.host_member_id.is_none() {
            room.host_member_id = Some(member_id.clone());
        }

        let _ = conn
            .tx
            .send(WsCommand::Send(ServerMessage::SessionAssigned {
                room_id,
                member_id,
                nickname: trimmed.to_owned(),
                session_token,
                reconnected: false,
            }));
        room.broadcast_snapshot();
    }

    pub async fn handle_room_control(&self, conn: &ConnContext, control: RoomControl) {
        let mut reg = self.inner.lock().await;
        let room_id = reg.default_room_id.clone();

        // Check caller membership first.
        let caller_member_id = {
            let room = reg.rooms.get(&room_id).expect("default room must exist");
            let Some(caller_idx) = room.find_member_by_conn(conn.conn_id) else {
                send_error(&conn.tx, ErrorCode::NotInRoom, "请先加入房间后再执行此操作");
                return;
            };
            room.members[caller_idx].member_id.clone()
        };

        match control {
            RoomControl::UpdateSettings { settings } => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    send_error(&conn.tx, ErrorCode::NotHost, "仅房主可以修改房间配置");
                    return;
                }
                if room.phase != RoomPhase::Lobby {
                    send_error(
                        &conn.tx,
                        ErrorCode::InvalidPhase,
                        "仅等待开局阶段（Lobby）可修改房间配置",
                    );
                    return;
                }
                if let Err(msg) = validate_settings(&settings) {
                    send_error(&conn.tx, ErrorCode::InvalidSettings, msg);
                    return;
                }
                room.settings = settings;
                room.broadcast_snapshot();
            }

            RoomControl::KickOfflineMember { member_id } => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    send_error(&conn.tx, ErrorCode::NotHost, "仅房主可以移除离线成员");
                    return;
                }
                if room.phase != RoomPhase::Lobby {
                    send_error(
                        &conn.tx,
                        ErrorCode::InvalidPhase,
                        "仅等待开局阶段（Lobby）可移除成员",
                    );
                    return;
                }
                let Some(target_idx) = room.find_member_by_id(&member_id) else {
                    send_error(&conn.tx, ErrorCode::MemberNotFound, "目标成员不存在");
                    return;
                };
                if room.members[target_idx].active_conn.is_some() {
                    send_error(
                        &conn.tx,
                        ErrorCode::MemberNotOffline,
                        "只能移除处于离线状态的成员",
                    );
                    return;
                }
                room.members.remove(target_idx);
                room.broadcast_snapshot();
            }

            RoomControl::TransferHost { target_member_id } => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    send_error(&conn.tx, ErrorCode::NotHost, "仅房主可以转让房主权限");
                    return;
                }
                if target_member_id == caller_member_id {
                    send_error(&conn.tx, ErrorCode::InvalidMessage, "不能将房主转让给自己");
                    return;
                }
                let Some(target_idx) = room.find_member_by_id(&target_member_id) else {
                    send_error(&conn.tx, ErrorCode::MemberNotFound, "目标成员不存在");
                    return;
                };
                if room.members[target_idx].active_conn.is_none() {
                    send_error(
                        &conn.tx,
                        ErrorCode::TargetNotOnline,
                        "只能将房主转让给在线真人成员",
                    );
                    return;
                }
                room.host_member_id = Some(target_member_id);
                room.broadcast_snapshot();
            }

            RoomControl::TakeoverHost { passcode } => {
                match passcode {
                    None => {
                        if !conn.is_loopback {
                            send_error(
                                &conn.tx,
                                ErrorCode::NotLocalhost,
                                "仅 Mac 本机环回地址可免口令接管房主，局域网设备请输入启动口令",
                            );
                            return;
                        }
                    }
                    Some(raw_code) => {
                        let candidate = raw_code.trim();
                        let matched = reg.one_time_passcode.as_deref().is_some_and(|expected| {
                            constant_time_eq(expected.as_bytes(), candidate.as_bytes())
                        });
                        if !matched {
                            send_error(
                                &conn.tx,
                                ErrorCode::InvalidPasscode,
                                "一次性房主接管口令错误或已使用",
                            );
                            return;
                        }
                        // Consume one-time passcode upon successful verification.
                        reg.one_time_passcode = None;
                    }
                }

                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                room.host_member_id = Some(caller_member_id);
                room.broadcast_snapshot();
            }

            RoomControl::LeaveRoom => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.phase != RoomPhase::Lobby {
                    send_error(
                        &conn.tx,
                        ErrorCode::InvalidPhase,
                        "对局进行中无法直接离开房间",
                    );
                    return;
                }
                if let Some(idx) = room.find_member_by_id(&caller_member_id) {
                    let was_host = room.host_member_id.as_ref() == Some(&caller_member_id);
                    room.members.remove(idx);
                    if was_host {
                        room.promote_next_host();
                    }
                    let snapshot = ServerMessage::RoomSnapshot {
                        room: room.public_state(),
                    };
                    // Notify the leaving connection so its UI transitions cleanly.
                    let _ = conn.tx.send(WsCommand::Send(snapshot));
                    room.broadcast_snapshot();
                }
            }
        }
    }

    pub async fn disconnect(&self, conn_id: u64) {
        let mut reg = self.inner.lock().await;
        let room_id = reg.default_room_id.clone();
        let room = reg
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");

        // Only detach if `conn_id` is still the active connection for that member.
        // Superseded old connections will not match and must NOT mark the new connection offline.
        if let Some(idx) = room.find_member_by_conn(conn_id) {
            room.members[idx].active_conn = None;
            room.broadcast_snapshot();
        }
    }
}

fn validate_settings(settings: &RoomSettings) -> Result<(), &'static str> {
    if !(100..=30_000).contains(&settings.ai_max_think_ms) {
        return Err("AI 单步最大思考时长须在 100 至 30000 毫秒之间");
    }
    if settings.ai_min_step_delay_ms > 5_000 {
        return Err("AI 最小展示步进间隔须在 0 至 5000 毫秒之间");
    }
    if let Some(secs) = settings.human_turn_timeout_secs
        && !(10..=300).contains(&secs)
    {
        return Err("真人步时上限须在 10 至 300 秒之间");
    }
    Ok(())
}

fn send_error(tx: &WsSender, code: ErrorCode, reason: impl Into<String>) {
    let _ = tx.send(WsCommand::Send(ServerMessage::Error {
        code,
        reason: reason.into(),
    }));
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn random_hex(byte_len: usize) -> String {
    let mut bytes = vec![0u8; byte_len];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable");
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(byte_len * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Generate a human-readable one-time admin host takeover passcode (e.g. `K7M9-P4X2`).
pub fn generate_admin_passcode() -> String {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).expect("OS CSPRNG unavailable");
    let mut out = String::with_capacity(9);
    for (i, b) in raw.into_iter().enumerate() {
        if i == 4 {
            out.push('-');
        }
        // PASSCODE_ALPHABET has length 32 (power of 2), so modulo is unbiased.
        out.push(PASSCODE_ALPHABET[(b as usize) % PASSCODE_ALPHABET.len()] as char);
    }
    out
}
