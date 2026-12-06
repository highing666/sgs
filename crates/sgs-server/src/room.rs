use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sgs_core::{
    Action, GameEvent, MatchResult, MatchStatus, PromptId, Seat, ViewerScope, current_prompt,
    legal_actions, project_view, validate_action,
};
use tokio::sync::{Mutex, mpsc};
use tracing::error;

use crate::match_session::{MatchSession, ReplayReadyInfo};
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
    ai_takeover: bool,
}

struct Room {
    id: RoomId,
    phase: RoomPhase,
    settings: RoomSettings,
    members: Vec<MemberRecord>,
    host_member_id: Option<MemberId>,
    match_counter: u64,
    next_generation: u64,
    active_match: Option<MatchSession>,
}

impl Room {
    fn new(id: RoomId) -> Self {
        Self {
            id,
            phase: RoomPhase::Lobby,
            settings: RoomSettings::default(),
            members: Vec::new(),
            host_member_id: None,
            match_counter: 0,
            next_generation: 1,
            active_match: None,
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
                seat: self
                    .active_match
                    .as_ref()
                    .and_then(|session| session.seat_of(&m.member_id)),
                ai_takeover: m.ai_takeover,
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

    fn broadcast_game_frames(&self, raw_events: &[GameEvent]) {
        let Some(session) = &self.active_match else {
            return;
        };
        for member in &self.members {
            let Some((_, tx)) = &member.active_conn else {
                continue;
            };
            let Some(seat) = session.seat_of(&member.member_id) else {
                continue;
            };
            let frame = session.project_frame_for_seat(seat, member.ai_takeover, raw_events);
            let _ = tx.send(WsCommand::Send(frame));
        }
    }

    fn send_game_frame_to_member(&self, member_idx: usize, raw_events: &[GameEvent]) {
        let Some(session) = &self.active_match else {
            return;
        };
        let member = &self.members[member_idx];
        let Some((_, tx)) = &member.active_conn else {
            return;
        };
        let Some(seat) = session.seat_of(&member.member_id) else {
            return;
        };
        let frame = session.project_frame_for_seat(seat, member.ai_takeover, raw_events);
        let _ = tx.send(WsCommand::Send(frame));
    }

    fn broadcast_replay_ready(&self, info: &ReplayReadyInfo) {
        let msg = ServerMessage::ReplayReady {
            match_id: info.match_id.clone(),
            result: info.result,
            final_state_hash_hex: info.final_state_hash_hex.clone(),
            total_actions: info.total_actions,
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
    replays_dir: PathBuf,
    fixed_seed: Option<u64>,
    ai_min_step_delay_override_ms: Option<u32>,
    human_turn_timeout_override: Option<Duration>,
}

/// Thread-safe multi-room capable hub (single default room in v1).
#[derive(Clone)]
pub(crate) struct RoomHub {
    inner: Arc<Mutex<RoomRegistry>>,
}

impl RoomHub {
    pub fn new(
        admin_passcode: String,
        replays_dir: PathBuf,
        fixed_seed: Option<u64>,
        ai_min_step_delay_override_ms: Option<u32>,
        human_turn_timeout_override: Option<Duration>,
    ) -> Self {
        let default_room_id = RoomId::default_room();
        let mut rooms = HashMap::new();
        rooms.insert(default_room_id.clone(), Room::new(default_room_id.clone()));
        Self {
            inner: Arc::new(Mutex::new(RoomRegistry {
                rooms,
                default_room_id,
                next_conn_id: 1,
                one_time_passcode: Some(admin_passcode),
                replays_dir,
                fixed_seed,
                ai_min_step_delay_override_ms,
                human_turn_timeout_override,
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
            room.send_game_frame_to_member(idx, &[]);
            if let Some(info) = room
                .active_match
                .as_ref()
                .and_then(|m| m.replay_ready.as_ref())
            {
                let _ = conn.tx.send(WsCommand::Send(ServerMessage::ReplayReady {
                    match_id: info.match_id.clone(),
                    result: info.result,
                    final_state_hash_hex: info.final_state_hash_hex.clone(),
                    total_actions: info.total_actions,
                }));
            }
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
            ai_takeover: false,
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
        let replays_dir = reg.replays_dir.clone();
        let fixed_seed = reg.fixed_seed;
        let ai_delay_override = reg.ai_min_step_delay_override_ms;
        let human_timeout_override = reg.human_turn_timeout_override;

        // Check caller membership first.
        let (caller_idx, caller_member_id) = {
            let room = reg.rooms.get(&room_id).expect("default room must exist");
            let Some(caller_idx) = room.find_member_by_conn(conn.conn_id) else {
                send_error(&conn.tx, ErrorCode::NotInRoom, "请先加入房间后再执行此操作");
                return;
            };
            (caller_idx, room.members[caller_idx].member_id.clone())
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
                    let _ = conn.tx.send(WsCommand::Send(snapshot));
                    room.broadcast_snapshot();
                }
            }

            RoomControl::StartMatch => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    send_error(&conn.tx, ErrorCode::NotHost, "仅房主可以开始对局");
                    return;
                }
                if room.phase != RoomPhase::Lobby {
                    send_error(
                        &conn.tx,
                        ErrorCode::InvalidPhase,
                        "当前房间已在对局中或尚未返回准备阶段",
                    );
                    return;
                }

                for member in &mut room.members {
                    member.ai_takeover = false;
                }

                let seed = match fixed_seed {
                    Some(base) => base.wrapping_add(room.match_counter),
                    None => random_u64(),
                };
                room.match_counter += 1;
                let generation = room.next_generation;
                room.next_generation += 1;
                let match_id = format!("match-{}-{seed:016x}", room.match_counter);

                let member_ids: Vec<MemberId> =
                    room.members.iter().map(|m| m.member_id.clone()).collect();
                let mut session = MatchSession::start(generation, match_id, seed, &member_ids);
                let preset = room.settings.ai_preset;

                let ai_managed_set: HashMap<MemberId, bool> = room
                    .members
                    .iter()
                    .map(|m| (m.member_id.clone(), m.ai_takeover))
                    .collect();
                let is_ai_managed =
                    |mid: &MemberId| ai_managed_set.get(mid).copied().unwrap_or(false);

                let mut transition_events = Vec::new();
                let mut finished_result = None;

                // If Lord is an AI seat, immediately pick Lord general and enter parallel OthersPick.
                match session.maybe_auto_pick_lord(preset, &is_ai_managed) {
                    Ok(true) => match session.enter_parallel_others_pick(preset, &is_ai_managed) {
                        Ok(Some((events, finished))) => {
                            transition_events = events;
                            finished_result = finished;
                        }
                        Ok(None) => {}
                        Err(err) => {
                            error!(error = %err, "failed entering parallel OthersPick");
                            send_error(&conn.tx, ErrorCode::InvalidPhase, err);
                            return;
                        }
                    },
                    Ok(false) => {}
                    Err(err) => {
                        error!(error = %err, "failed auto-picking Lord general");
                        send_error(&conn.tx, ErrorCode::InvalidPhase, err);
                        return;
                    }
                }

                room.active_match = Some(session);
                self.sync_room_phase_and_broadcast(
                    room,
                    &transition_events,
                    finished_result,
                    true,
                    &replays_dir,
                    ai_delay_override,
                    human_timeout_override,
                );
            }

            RoomControl::SetAiManaged { member_id, enabled } => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    send_error(&conn.tx, ErrorCode::NotHost, "仅房主可以切换 AI 托管");
                    return;
                }
                if !matches!(room.phase, RoomPhase::Drafting | RoomPhase::Playing) {
                    send_error(
                        &conn.tx,
                        ErrorCode::InvalidPhase,
                        "仅在选将或对局进行中可切换 AI 托管",
                    );
                    return;
                }
                let Some(target_idx) = room.find_member_by_id(&member_id) else {
                    send_error(&conn.tx, ErrorCode::MemberNotFound, "目标成员不存在");
                    return;
                };
                room.members[target_idx].ai_takeover = enabled;

                let preset = room.settings.ai_preset;
                let ai_managed_set: HashMap<MemberId, bool> = room
                    .members
                    .iter()
                    .map(|m| (m.member_id.clone(), m.ai_takeover))
                    .collect();
                let is_ai_managed =
                    |mid: &MemberId| ai_managed_set.get(mid).copied().unwrap_or(false);

                let mut transition_events = Vec::new();
                let mut finished_result = None;

                if enabled && let Some(session) = room.active_match.as_mut() {
                    if session.state.status == MatchStatus::Drafting {
                        if session.parallel_draft.is_none() {
                            if let Ok(true) = session.maybe_auto_pick_lord(preset, &is_ai_managed)
                                && let Ok(Some((events, finished))) =
                                    session.enter_parallel_others_pick(preset, &is_ai_managed)
                            {
                                transition_events = events;
                                finished_result = finished;
                            }
                        } else if let Ok(Some((events, finished))) =
                            session.auto_lock_ai_others_pick(preset, &is_ai_managed)
                        {
                            transition_events = events;
                            finished_result = finished;
                        }
                    }
                } else if !enabled && let Some(session) = room.active_match.as_mut() {
                    // Allow fresh timeout scheduling if control returns to human on active prompt.
                    session.scheduled_ai_prompt = None;
                    session.scheduled_timeout_prompt = None;
                }

                self.sync_room_phase_and_broadcast(
                    room,
                    &transition_events,
                    finished_result,
                    true,
                    &replays_dir,
                    ai_delay_override,
                    human_timeout_override,
                );
            }

            RoomControl::ReclaimSeat => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if !matches!(room.phase, RoomPhase::Drafting | RoomPhase::Playing) {
                    send_error(
                        &conn.tx,
                        ErrorCode::InvalidPhase,
                        "仅在对局进行中可接回席位控制权",
                    );
                    return;
                }
                room.members[caller_idx].ai_takeover = false;
                if let Some(session) = room.active_match.as_mut() {
                    session.scheduled_ai_prompt = None;
                    session.scheduled_timeout_prompt = None;
                }
                room.broadcast_snapshot();
                room.send_game_frame_to_member(caller_idx, &[]);
                self.schedule_playing_tasks(room, ai_delay_override, human_timeout_override);
            }

            RoomControl::AbortMatch { confirmed } => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    send_error(&conn.tx, ErrorCode::NotHost, "仅房主可以中止对局");
                    return;
                }
                if !matches!(room.phase, RoomPhase::Drafting | RoomPhase::Playing) {
                    send_error(
                        &conn.tx,
                        ErrorCode::InvalidPhase,
                        "当前没有进行中的对局可中止",
                    );
                    return;
                }
                if !confirmed {
                    send_error(
                        &conn.tx,
                        ErrorCode::ConfirmationRequired,
                        "请再次确认后再中止当前对局",
                    );
                    return;
                }

                room.next_generation += 1;
                room.active_match = None;
                room.phase = RoomPhase::Lobby;
                for member in &mut room.members {
                    member.ai_takeover = false;
                }
                room.broadcast_snapshot();
            }

            RoomControl::Rematch => {
                let room = reg
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    send_error(&conn.tx, ErrorCode::NotHost, "仅房主可以发起再来一局");
                    return;
                }
                if room.phase != RoomPhase::Finished {
                    send_error(
                        &conn.tx,
                        ErrorCode::InvalidPhase,
                        "仅对局结束后可发起再来一局",
                    );
                    return;
                }

                room.next_generation += 1;
                room.active_match = None;
                room.phase = RoomPhase::Lobby;
                // Keep all currently online humans and room settings; clean up disconnected ghosts.
                room.members.retain(|m| m.active_conn.is_some());
                for member in &mut room.members {
                    member.ai_takeover = false;
                }
                if room
                    .host_member_id
                    .as_ref()
                    .is_none_or(|hid| room.find_member_by_id(hid).is_none())
                {
                    room.promote_next_host();
                }
                room.broadcast_snapshot();
            }
        }
    }

    pub async fn submit_action(&self, conn: &ConnContext, prompt_id: PromptId, action: Action) {
        let mut reg = self.inner.lock().await;
        let room_id = reg.default_room_id.clone();
        let replays_dir = reg.replays_dir.clone();
        let ai_delay_override = reg.ai_min_step_delay_override_ms;
        let human_timeout_override = reg.human_turn_timeout_override;

        let room = reg
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");

        let Some(caller_idx) = room.find_member_by_conn(conn.conn_id) else {
            send_action_rejected(&conn.tx, prompt_id, "当前房间尚未进入对局决策阶段");
            return;
        };
        if !matches!(room.phase, RoomPhase::Drafting | RoomPhase::Playing) {
            send_action_rejected(&conn.tx, prompt_id, "当前房间尚未进入对局决策阶段");
            return;
        }
        if room.members[caller_idx].ai_takeover {
            send_action_rejected(
                &conn.tx,
                prompt_id,
                "当前席位正处于 AI 托管状态，请先接回控制权",
            );
            return;
        }

        let caller_member_id = room.members[caller_idx].member_id.clone();
        let preset = room.settings.ai_preset;
        let ai_managed_set: HashMap<MemberId, bool> = room
            .members
            .iter()
            .map(|m| (m.member_id.clone(), m.ai_takeover))
            .collect();
        let is_ai_managed = |mid: &MemberId| ai_managed_set.get(mid).copied().unwrap_or(false);

        let Some(session) = room.active_match.as_mut() else {
            send_action_rejected(&conn.tx, prompt_id, "当前没有活跃对局");
            return;
        };
        let Some(caller_seat) = session.seat_of(&caller_member_id) else {
            send_action_rejected(&conn.tx, prompt_id, "当前会话未分配对局席位");
            return;
        };

        let result: Result<(Vec<GameEvent>, Option<MatchResult>), String> =
            if session.state.status == MatchStatus::Drafting {
                if session.parallel_draft.is_some() {
                    match session.submit_parallel_draft_pick(caller_seat, prompt_id, action) {
                        Ok(Some(res)) => Ok(res),
                        Ok(None) => Ok((Vec::new(), None)),
                        Err(reason) => Err(reason),
                    }
                } else {
                    // Stage 1: LordPick.
                    match session.apply_validated_step(caller_seat, prompt_id, action) {
                        Ok((_lord_events, None)) => {
                            match session.enter_parallel_others_pick(preset, &is_ai_managed) {
                                Ok(Some(res)) => Ok(res),
                                Ok(None) => Ok((Vec::new(), None)),
                                Err(reason) => Err(reason),
                            }
                        }
                        Ok(finished) => Ok(finished),
                        Err(reason) => Err(reason),
                    }
                }
            } else {
                session.apply_validated_step(caller_seat, prompt_id, action)
            };

        match result {
            Ok((events, finished)) => {
                self.sync_room_phase_and_broadcast(
                    room,
                    &events,
                    finished,
                    false,
                    &replays_dir,
                    ai_delay_override,
                    human_timeout_override,
                );
            }
            Err(reason) => {
                send_action_rejected(&conn.tx, prompt_id, reason);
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
        if let Some(idx) = room.find_member_by_conn(conn_id) {
            room.members[idx].active_conn = None;
            room.broadcast_snapshot();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_room_phase_and_broadcast(
        &self,
        room: &mut Room,
        raw_events: &[GameEvent],
        finished_result: Option<MatchResult>,
        force_snapshot: bool,
        replays_dir: &Path,
        ai_delay_override: Option<u32>,
        human_timeout_override: Option<Duration>,
    ) {
        if let Some(result) = finished_result {
            room.phase = RoomPhase::Finished;
            let replay_info = room.active_match.as_mut().and_then(|session| {
                match session.finalize_and_persist_replay(result, replays_dir) {
                    Ok(info) => Some(info),
                    Err(err) => {
                        error!(error = %err, "failed to persist replay JSON to disk");
                        None
                    }
                }
            });
            room.broadcast_snapshot();
            room.broadcast_game_frames(raw_events);
            if let Some(info) = replay_info {
                room.broadcast_replay_ready(&info);
            }
            return;
        }

        let target_phase =
            room.active_match
                .as_ref()
                .map_or(RoomPhase::Lobby, |s| match s.state.status {
                    MatchStatus::Drafting => RoomPhase::Drafting,
                    MatchStatus::Playing => RoomPhase::Playing,
                    MatchStatus::Finished => RoomPhase::Finished,
                });
        let phase_changed = room.phase != target_phase;
        room.phase = target_phase;

        if force_snapshot
            || phase_changed
            || matches!(room.phase, RoomPhase::Drafting | RoomPhase::Finished)
        {
            room.broadcast_snapshot();
        }
        room.broadcast_game_frames(raw_events);

        if room.phase == RoomPhase::Playing {
            self.schedule_playing_tasks(room, ai_delay_override, human_timeout_override);
        }
    }

    fn schedule_playing_tasks(
        &self,
        room: &mut Room,
        ai_delay_override: Option<u32>,
        human_timeout_override: Option<Duration>,
    ) {
        if room.phase != RoomPhase::Playing {
            return;
        }
        let ai_managed_set: HashMap<MemberId, bool> = room
            .members
            .iter()
            .map(|m| (m.member_id.clone(), m.ai_takeover))
            .collect();
        let is_ai_managed = |mid: &MemberId| ai_managed_set.get(mid).copied().unwrap_or(false);

        let Some(session) = room.active_match.as_mut() else {
            return;
        };
        let Some(prompt) = current_prompt(&session.state) else {
            return;
        };

        let generation = session.generation;
        if session.is_seat_ai_controlled(prompt.seat, &is_ai_managed) {
            if session.scheduled_ai_prompt == Some(prompt.id) {
                return;
            }
            session.scheduled_ai_prompt = Some(prompt.id);
            let delay_ms = ai_delay_override.unwrap_or(room.settings.ai_min_step_delay_ms);
            let preset = room.settings.ai_preset;
            let step_seed = session.step_seed(prompt.id);
            // Zero-cheating boundary: AI task receives ONLY the acting seat's projected `PlayerView`.
            let view = project_view(&session.state, ViewerScope::Seat(prompt.seat));
            let hub = self.clone();
            let seat = prompt.seat;
            let prompt_id = prompt.id;

            tokio::spawn(async move {
                let chosen = sgs_ai::choose_action(&view, preset, step_seed);
                if delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(u64::from(delay_ms))).await;
                } else {
                    tokio::task::yield_now().await;
                }
                hub.complete_ai_step(generation, seat, prompt_id, chosen)
                    .await;
            });
        } else if let Some(secs) = room.settings.human_turn_timeout_secs {
            if session.scheduled_timeout_prompt == Some(prompt.id) {
                return;
            }
            session.scheduled_timeout_prompt = Some(prompt.id);
            let dur =
                human_timeout_override.unwrap_or_else(|| Duration::from_secs(u64::from(secs)));
            let hub = self.clone();
            let seat = prompt.seat;
            let prompt_id = prompt.id;

            tokio::spawn(async move {
                tokio::time::sleep(dur).await;
                hub.complete_human_timeout(generation, seat, prompt_id)
                    .await;
            });
        }
    }

    async fn complete_ai_step(
        &self,
        generation: u64,
        seat: Seat,
        prompt_id: PromptId,
        candidate: Action,
    ) {
        let mut reg = self.inner.lock().await;
        let room_id = reg.default_room_id.clone();
        let replays_dir = reg.replays_dir.clone();
        let ai_delay_override = reg.ai_min_step_delay_override_ms;
        let human_timeout_override = reg.human_turn_timeout_override;

        let room = reg
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");
        if room.phase != RoomPhase::Playing {
            return;
        }
        let ai_managed_set: HashMap<MemberId, bool> = room
            .members
            .iter()
            .map(|m| (m.member_id.clone(), m.ai_takeover))
            .collect();
        let is_ai_managed = |mid: &MemberId| ai_managed_set.get(mid).copied().unwrap_or(false);

        let Some(session) = room.active_match.as_mut() else {
            return;
        };
        if session.generation != generation {
            return;
        }
        let Some(prompt) = current_prompt(&session.state) else {
            return;
        };
        if prompt.id != prompt_id || prompt.seat != seat {
            return;
        }
        if !session.is_seat_ai_controlled(seat, &is_ai_managed) {
            return;
        }

        let action = if validate_action(&session.state, &prompt, &candidate).is_ok() {
            candidate
        } else {
            let mut legal = Vec::new();
            legal_actions(&session.state, &prompt, &mut legal);
            legal.into_iter().next().unwrap_or(Action::Pass)
        };

        match session.apply_validated_step(seat, prompt_id, action) {
            Ok((events, finished)) => {
                self.sync_room_phase_and_broadcast(
                    room,
                    &events,
                    finished,
                    false,
                    &replays_dir,
                    ai_delay_override,
                    human_timeout_override,
                );
            }
            Err(err) => {
                error!(error = %err, "AI step failed unexpectedly");
            }
        }
    }

    async fn complete_human_timeout(&self, generation: u64, seat: Seat, prompt_id: PromptId) {
        let mut reg = self.inner.lock().await;
        let room_id = reg.default_room_id.clone();
        let replays_dir = reg.replays_dir.clone();
        let ai_delay_override = reg.ai_min_step_delay_override_ms;
        let human_timeout_override = reg.human_turn_timeout_override;

        let room = reg
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");
        if room.phase != RoomPhase::Playing {
            return;
        }
        let ai_managed_set: HashMap<MemberId, bool> = room
            .members
            .iter()
            .map(|m| (m.member_id.clone(), m.ai_takeover))
            .collect();
        let is_ai_managed = |mid: &MemberId| ai_managed_set.get(mid).copied().unwrap_or(false);

        let Some(session) = room.active_match.as_mut() else {
            return;
        };
        if session.generation != generation {
            return;
        }
        let Some(prompt) = current_prompt(&session.state) else {
            return;
        };
        if prompt.id != prompt_id || prompt.seat != seat {
            return;
        }
        if session.is_seat_ai_controlled(seat, &is_ai_managed) {
            return;
        }

        let Some((fallback_seat, fallback_pid, action)) = session.choose_timeout_fallback_action()
        else {
            return;
        };

        match session.apply_validated_step(fallback_seat, fallback_pid, action) {
            Ok((events, finished)) => {
                self.sync_room_phase_and_broadcast(
                    room,
                    &events,
                    finished,
                    false,
                    &replays_dir,
                    ai_delay_override,
                    human_timeout_override,
                );
            }
            Err(err) => {
                error!(error = %err, "human timeout fallback failed unexpectedly");
            }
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

fn send_action_rejected(tx: &WsSender, prompt_id: PromptId, reason: impl Into<String>) {
    let _ = tx.send(WsCommand::Send(ServerMessage::ActionRejected {
        prompt_id,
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

fn random_u64() -> u64 {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable");
    u64::from_le_bytes(bytes)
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
        out.push(PASSCODE_ALPHABET[(b as usize) % PASSCODE_ALPHABET.len()] as char);
    }
    out
}
