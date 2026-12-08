use std::collections::HashMap;
use std::time::Duration;

#[cfg(test)]
use rand_chacha::ChaCha8Rng;
#[cfg(test)]
use rand_core::{RngCore, SeedableRng};
use tracing::error;

use crate::match_session::{
    AiTaskSpec, MatchSession, MatchStepDelta, PlayingTask, ReplayPersistTask, ReplayReadyInfo,
    TaskKey, TimeoutOutcome, TimeoutTaskSpec,
};
use crate::protocol::{
    Action, ErrorCode, MAX_HUMAN_MEMBERS, MemberId, PromptId, RoomControl, RoomId, RoomMemberView,
    RoomPhase, RoomPublicState, RoomSettings, ServerMessage,
};

const MAX_NICKNAME_CHARS: usize = 24;
const PASSCODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Pure typed side effects returned by `RoomCore` for the async `RoomHub` adapter to execute
/// after releasing the room mutex.
#[derive(Debug)]
pub(crate) enum RoomEffect {
    Send { conn_id: u64, msg: ServerMessage },
    SendAndClose { conn_id: u64, msg: ServerMessage },
    ScheduleAi(Box<AiTaskSpec>),
    ScheduleTimeout(TimeoutTaskSpec),
    PersistReplay(ReplayPersistTask),
}

#[derive(Clone, Debug)]
pub(crate) struct RoomCoreConfig {
    pub admin_passcode: String,
    pub fixed_seed: Option<u64>,
    pub ai_min_step_delay_override_ms: Option<u32>,
    pub ai_max_think_override_ms: Option<u32>,
    pub human_turn_timeout_override: Option<Duration>,
}

enum EntropySource {
    OsCsprng,
    #[cfg(test)]
    Deterministic(Box<ChaCha8Rng>),
}

impl EntropySource {
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        match self {
            Self::OsCsprng => getrandom::fill(dest).expect("OS CSPRNG unavailable"),
            #[cfg(test)]
            Self::Deterministic(rng) => rng.fill_bytes(dest),
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut bytes = [0u8; 8];
        self.fill_bytes(&mut bytes);
        u64::from_le_bytes(bytes)
    }

    fn random_hex(&mut self, byte_len: usize) -> String {
        let mut bytes = vec![0u8; byte_len];
        self.fill_bytes(&mut bytes);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(byte_len * 2);
        for b in bytes {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
        out
    }
}

struct MemberRecord {
    member_id: MemberId,
    nickname: String,
    session_token: String,
    active_conn: Option<u64>,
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

    fn emit_broadcast_snapshot(&self, effects: &mut Vec<RoomEffect>) {
        let msg = ServerMessage::RoomSnapshot {
            room: self.public_state(),
        };
        for member in &self.members {
            if let Some(conn_id) = member.active_conn {
                effects.push(RoomEffect::Send {
                    conn_id,
                    msg: msg.clone(),
                });
            }
        }
    }

    fn emit_broadcast_game_frames(
        &self,
        delta: Option<&MatchStepDelta>,
        effects: &mut Vec<RoomEffect>,
    ) {
        let Some(session) = &self.active_match else {
            return;
        };
        for member in &self.members {
            let Some(conn_id) = member.active_conn else {
                continue;
            };
            let Some(seat) = session.seat_of(&member.member_id) else {
                continue;
            };
            let frame = session.project_frame_for_seat(seat, member.ai_takeover, delta);
            effects.push(RoomEffect::Send {
                conn_id,
                msg: frame,
            });
        }
    }

    fn emit_game_frame_to_member(
        &self,
        member_idx: usize,
        delta: Option<&MatchStepDelta>,
        effects: &mut Vec<RoomEffect>,
    ) {
        let Some(session) = &self.active_match else {
            return;
        };
        let member = &self.members[member_idx];
        let Some(conn_id) = member.active_conn else {
            return;
        };
        let Some(seat) = session.seat_of(&member.member_id) else {
            return;
        };
        let frame = session.project_frame_for_seat(seat, member.ai_takeover, delta);
        effects.push(RoomEffect::Send {
            conn_id,
            msg: frame,
        });
    }

    fn emit_broadcast_replay_ready(&self, info: &ReplayReadyInfo, effects: &mut Vec<RoomEffect>) {
        let msg = ServerMessage::ReplayReady {
            match_id: info.match_id.clone(),
            result: info.result,
            final_state_hash_hex: info.final_state_hash_hex.clone(),
            total_actions: info.total_actions,
        };
        for member in &self.members {
            if let Some(conn_id) = member.active_conn {
                effects.push(RoomEffect::Send {
                    conn_id,
                    msg: msg.clone(),
                });
            }
        }
    }

    fn find_member_by_conn(&self, conn_id: u64) -> Option<usize> {
        self.members
            .iter()
            .position(|m| m.active_conn == Some(conn_id))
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

    fn ai_managed_map(&self) -> HashMap<MemberId, bool> {
        self.members
            .iter()
            .map(|m| (m.member_id.clone(), m.ai_takeover))
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
struct TimingOverrides {
    ai_delay_override_ms: Option<u32>,
    ai_max_think_override_ms: Option<u32>,
    human_timeout_override: Option<Duration>,
}

/// Pure synchronous `Room` + `Match` state machine with zero Tokio, WebSocket, or filesystem
/// dependencies. All external I/O and task scheduling are emitted as `Vec<RoomEffect>`.
pub(crate) struct RoomCore {
    rooms: HashMap<RoomId, Room>,
    default_room_id: RoomId,
    next_conn_id: u64,
    one_time_passcode: Option<String>,
    fixed_seed: Option<u64>,
    timing: TimingOverrides,
    entropy: EntropySource,
}

impl RoomCore {
    pub fn new(config: RoomCoreConfig) -> Self {
        Self::with_entropy(config, EntropySource::OsCsprng)
    }

    #[cfg(test)]
    pub fn new_deterministic(config: RoomCoreConfig, entropy_seed: u64) -> Self {
        Self::with_entropy(
            config,
            EntropySource::Deterministic(Box::new(ChaCha8Rng::seed_from_u64(entropy_seed))),
        )
    }

    fn with_entropy(config: RoomCoreConfig, entropy: EntropySource) -> Self {
        let default_room_id = RoomId::default_room();
        let mut rooms = HashMap::new();
        rooms.insert(default_room_id.clone(), Room::new(default_room_id.clone()));
        Self {
            rooms,
            default_room_id,
            next_conn_id: 1,
            one_time_passcode: Some(config.admin_passcode),
            fixed_seed: config.fixed_seed,
            timing: TimingOverrides {
                ai_delay_override_ms: config.ai_min_step_delay_override_ms,
                ai_max_think_override_ms: config.ai_max_think_override_ms,
                human_timeout_override: config.human_turn_timeout_override,
            },
            entropy,
        }
    }

    pub fn allocate_conn_id(&mut self) -> u64 {
        let id = self.next_conn_id;
        self.next_conn_id += 1;
        id
    }

    pub fn join_room(
        &mut self,
        conn_id: u64,
        nickname: String,
        session_token: Option<String>,
    ) -> Vec<RoomEffect> {
        let mut effects = Vec::new();
        let room_id = self.default_room_id.clone();

        // Reconnect / takeover flow when a SessionToken is supplied.
        if let Some(raw_token) = session_token {
            let token = raw_token.trim();
            if token.is_empty() {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::InvalidSessionToken,
                    "无效的会话凭证",
                );
                return effects;
            }

            let room = self
                .rooms
                .get_mut(&room_id)
                .expect("default room must exist");
            let Some(idx) = room.find_member_by_token(token) else {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::InvalidSessionToken,
                    "会话已失效或已被移出房间，请重新输入昵称加入",
                );
                return effects;
            };

            // Reject if this exact connection is already bound to a different member.
            if let Some(bound_idx) = room.find_member_by_conn(conn_id)
                && bound_idx != idx
            {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::InvalidMessage,
                    "当前连接已加入房间，请先离开后再切换身份",
                );
                return effects;
            }

            let old_conn = room.members[idx].active_conn.take();
            let member_id = room.members[idx].member_id.clone();
            let member_nickname = room.members[idx].nickname.clone();
            let member_token = room.members[idx].session_token.clone();

            if let Some(old_conn_id) = old_conn
                && old_conn_id != conn_id
            {
                effects.push(RoomEffect::SendAndClose {
                    conn_id: old_conn_id,
                    msg: ServerMessage::Error {
                        code: ErrorCode::SessionSuperseded,
                        reason: "该会话已在新标签页或新设备登录，当前连接已断开".to_owned(),
                    },
                });
            }

            room.members[idx].active_conn = Some(conn_id);

            effects.push(RoomEffect::Send {
                conn_id,
                msg: ServerMessage::SessionAssigned {
                    room_id,
                    member_id,
                    nickname: member_nickname,
                    session_token: member_token,
                    reconnected: true,
                },
            });
            room.emit_broadcast_snapshot(&mut effects);
            room.emit_game_frame_to_member(idx, None, &mut effects);
            if let Some(info) = room
                .active_match
                .as_ref()
                .and_then(|m| m.replay_ready())
                .cloned()
            {
                effects.push(RoomEffect::Send {
                    conn_id,
                    msg: ServerMessage::ReplayReady {
                        match_id: info.match_id,
                        result: info.result,
                        final_state_hash_hex: info.final_state_hash_hex,
                        total_actions: info.total_actions,
                    },
                });
            }
            return effects;
        }

        // Fresh join without SessionToken.
        {
            let room = self.rooms.get(&room_id).expect("default room must exist");
            if room.find_member_by_conn(conn_id).is_some() {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::InvalidMessage,
                    "当前连接已在房间中",
                );
                return effects;
            }

            if room.phase != RoomPhase::Lobby {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::MatchInProgress,
                    "对局已开始，暂不接受无会话凭证的新连接",
                );
                return effects;
            }

            let trimmed = nickname.trim();
            let char_count = trimmed.chars().count();
            if char_count == 0 || char_count > MAX_NICKNAME_CHARS {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::InvalidNickname,
                    "昵称不能为空且不能超过 24 个字符",
                );
                return effects;
            }

            if room.members.len() >= usize::from(MAX_HUMAN_MEMBERS) {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::RoomFull,
                    "房间人数已满（最多 8 名真人）",
                );
                return effects;
            }

            if room.members.iter().any(|m| m.nickname == trimmed) {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::NicknameTaken,
                    format!("昵称「{trimmed}」已被占用，请更换其他昵称"),
                );
                return effects;
            }
        }

        let trimmed = nickname.trim().to_owned();
        let member_id = MemberId(format!("m-{}", self.entropy.random_hex(8)));
        let session_token = self.entropy.random_hex(32);

        let room = self
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");
        room.members.push(MemberRecord {
            member_id: member_id.clone(),
            nickname: trimmed.clone(),
            session_token: session_token.clone(),
            active_conn: Some(conn_id),
            ai_takeover: false,
        });

        if room.host_member_id.is_none() {
            room.host_member_id = Some(member_id.clone());
        }

        effects.push(RoomEffect::Send {
            conn_id,
            msg: ServerMessage::SessionAssigned {
                room_id,
                member_id,
                nickname: trimmed,
                session_token,
                reconnected: false,
            },
        });
        room.emit_broadcast_snapshot(&mut effects);
        effects
    }

    pub fn handle_room_control(
        &mut self,
        conn_id: u64,
        is_loopback: bool,
        control: RoomControl,
    ) -> Vec<RoomEffect> {
        let mut effects = Vec::new();
        let room_id = self.default_room_id.clone();
        let fixed_seed = self.fixed_seed;
        let timing = self.timing;

        let (caller_idx, caller_member_id) = {
            let room = self.rooms.get(&room_id).expect("default room must exist");
            let Some(caller_idx) = room.find_member_by_conn(conn_id) else {
                push_error(
                    &mut effects,
                    conn_id,
                    ErrorCode::NotInRoom,
                    "请先加入房间后再执行此操作",
                );
                return effects;
            };
            (caller_idx, room.members[caller_idx].member_id.clone())
        };

        match control {
            RoomControl::UpdateSettings { settings } => {
                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::NotHost,
                        "仅房主可以修改房间配置",
                    );
                    return effects;
                }
                if room.phase != RoomPhase::Lobby {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::InvalidPhase,
                        "仅等待开局阶段（Lobby）可修改房间配置",
                    );
                    return effects;
                }
                if let Err(msg) = validate_settings(&settings) {
                    push_error(&mut effects, conn_id, ErrorCode::InvalidSettings, msg);
                    return effects;
                }
                room.settings = settings;
                room.emit_broadcast_snapshot(&mut effects);
            }

            RoomControl::KickOfflineMember { member_id } => {
                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::NotHost,
                        "仅房主可以移除离线成员",
                    );
                    return effects;
                }
                if room.phase != RoomPhase::Lobby {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::InvalidPhase,
                        "仅等待开局阶段（Lobby）可移除成员",
                    );
                    return effects;
                }
                let Some(target_idx) = room.find_member_by_id(&member_id) else {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::MemberNotFound,
                        "目标成员不存在",
                    );
                    return effects;
                };
                if room.members[target_idx].active_conn.is_some() {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::MemberNotOffline,
                        "只能移除处于离线状态的成员",
                    );
                    return effects;
                }
                room.members.remove(target_idx);
                room.emit_broadcast_snapshot(&mut effects);
            }

            RoomControl::TransferHost { target_member_id } => {
                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::NotHost,
                        "仅房主可以转让房主权限",
                    );
                    return effects;
                }
                if target_member_id == caller_member_id {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::InvalidMessage,
                        "不能将房主转让给自己",
                    );
                    return effects;
                }
                let Some(target_idx) = room.find_member_by_id(&target_member_id) else {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::MemberNotFound,
                        "目标成员不存在",
                    );
                    return effects;
                };
                if room.members[target_idx].active_conn.is_none() {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::TargetNotOnline,
                        "只能将房主转让给在线真人成员",
                    );
                    return effects;
                }
                room.host_member_id = Some(target_member_id);
                room.emit_broadcast_snapshot(&mut effects);
            }

            RoomControl::TakeoverHost { passcode } => {
                match passcode {
                    None => {
                        if !is_loopback {
                            push_error(
                                &mut effects,
                                conn_id,
                                ErrorCode::NotLocalhost,
                                "仅 Mac 本机环回地址可免口令接管房主，局域网设备请输入启动口令",
                            );
                            return effects;
                        }
                    }
                    Some(raw_code) => {
                        let candidate = raw_code.trim();
                        let matched = self.one_time_passcode.as_deref().is_some_and(|expected| {
                            constant_time_eq(expected.as_bytes(), candidate.as_bytes())
                        });
                        if !matched {
                            push_error(
                                &mut effects,
                                conn_id,
                                ErrorCode::InvalidPasscode,
                                "一次性房主接管口令错误或已使用",
                            );
                            return effects;
                        }
                        self.one_time_passcode = None;
                    }
                }

                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                room.host_member_id = Some(caller_member_id);
                room.emit_broadcast_snapshot(&mut effects);
            }

            RoomControl::LeaveRoom => {
                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.phase != RoomPhase::Lobby {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::InvalidPhase,
                        "对局进行中无法直接离开房间",
                    );
                    return effects;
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
                    effects.push(RoomEffect::Send {
                        conn_id,
                        msg: snapshot,
                    });
                    room.emit_broadcast_snapshot(&mut effects);
                }
            }

            RoomControl::StartMatch => {
                {
                    let room = self.rooms.get(&room_id).expect("default room must exist");
                    if room.host_member_id.as_ref() != Some(&caller_member_id) {
                        push_error(
                            &mut effects,
                            conn_id,
                            ErrorCode::NotHost,
                            "仅房主可以开始对局",
                        );
                        return effects;
                    }
                    if room.phase != RoomPhase::Lobby {
                        push_error(
                            &mut effects,
                            conn_id,
                            ErrorCode::InvalidPhase,
                            "当前房间已在对局中或尚未返回准备阶段",
                        );
                        return effects;
                    }
                }

                let random_seed = match fixed_seed {
                    Some(_) => 0,
                    None => self.entropy.next_u64(),
                };

                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");

                // Seat only currently online humans and fill remaining seats with AI.
                room.members.retain(|m| m.active_conn.is_some());
                for member in &mut room.members {
                    member.ai_takeover = false;
                }

                let seed = match fixed_seed {
                    Some(base) => base.wrapping_add(room.match_counter),
                    None => random_seed,
                };
                room.match_counter += 1;
                let generation = room.next_generation;
                room.next_generation += 1;
                let match_id = format!("match-{}-{seed:016x}", room.match_counter);

                let member_ids: Vec<MemberId> =
                    room.members.iter().map(|m| m.member_id.clone()).collect();
                let preset = room.settings.ai_preset;
                let ai_managed = room.ai_managed_map();
                let is_ai_managed = |mid: &MemberId| ai_managed.get(mid).copied().unwrap_or(false);

                match MatchSession::start(
                    generation,
                    match_id,
                    seed,
                    &member_ids,
                    preset,
                    &is_ai_managed,
                ) {
                    Ok((session, delta)) => {
                        room.active_match = Some(session);
                        sync_room_phase_and_emit(room, delta, true, timing, &mut effects);
                    }
                    Err(err) => {
                        error!(error = %err, "failed starting match session");
                        push_error(&mut effects, conn_id, ErrorCode::InvalidPhase, err);
                    }
                }
            }

            RoomControl::SetAiManaged { member_id, enabled } => {
                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::NotHost,
                        "仅房主可以切换 AI 托管",
                    );
                    return effects;
                }
                if !matches!(room.phase, RoomPhase::Drafting | RoomPhase::Playing) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::InvalidPhase,
                        "仅在选将或对局进行中可切换 AI 托管",
                    );
                    return effects;
                }
                let Some(target_idx) = room.find_member_by_id(&member_id) else {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::MemberNotFound,
                        "目标成员不存在",
                    );
                    return effects;
                };
                room.members[target_idx].ai_takeover = enabled;

                let preset = room.settings.ai_preset;
                let ai_managed = room.ai_managed_map();
                let is_ai_managed = |mid: &MemberId| ai_managed.get(mid).copied().unwrap_or(false);

                let delta = match room.active_match.as_mut() {
                    Some(session) => match session.on_member_ai_managed_changed(
                        &member_id,
                        enabled,
                        preset,
                        &is_ai_managed,
                    ) {
                        Ok(d) => Some(d),
                        Err(err) => {
                            error!(error = %err, "failed updating AI takeover state");
                            push_error(&mut effects, conn_id, ErrorCode::InvalidPhase, err);
                            return effects;
                        }
                    },
                    None => None,
                };

                if let Some(delta) = delta {
                    sync_room_phase_and_emit(room, delta, true, timing, &mut effects);
                } else {
                    room.emit_broadcast_snapshot(&mut effects);
                }
            }

            RoomControl::ReclaimSeat => {
                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if !matches!(room.phase, RoomPhase::Drafting | RoomPhase::Playing) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::InvalidPhase,
                        "仅在对局进行中可接回席位控制权",
                    );
                    return effects;
                }
                room.members[caller_idx].ai_takeover = false;
                if let Some(session) = room.active_match.as_mut() {
                    session.on_member_reclaimed(&caller_member_id);
                }
                room.emit_broadcast_snapshot(&mut effects);
                room.emit_game_frame_to_member(caller_idx, None, &mut effects);
                schedule_playing_tasks(room, timing, &mut effects);
            }

            RoomControl::AbortMatch { confirmed } => {
                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::NotHost,
                        "仅房主可以中止对局",
                    );
                    return effects;
                }
                if !matches!(room.phase, RoomPhase::Drafting | RoomPhase::Playing) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::InvalidPhase,
                        "当前没有进行中的对局可中止",
                    );
                    return effects;
                }
                if !confirmed {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::ConfirmationRequired,
                        "请再次确认后再中止当前对局",
                    );
                    return effects;
                }

                room.next_generation += 1;
                room.active_match = None;
                room.phase = RoomPhase::Lobby;
                for member in &mut room.members {
                    member.ai_takeover = false;
                }
                room.emit_broadcast_snapshot(&mut effects);
            }

            RoomControl::Rematch => {
                let room = self
                    .rooms
                    .get_mut(&room_id)
                    .expect("default room must exist");
                if room.host_member_id.as_ref() != Some(&caller_member_id) {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::NotHost,
                        "仅房主可以发起再来一局",
                    );
                    return effects;
                }
                if room.phase != RoomPhase::Finished {
                    push_error(
                        &mut effects,
                        conn_id,
                        ErrorCode::InvalidPhase,
                        "仅对局结束后可发起再来一局",
                    );
                    return effects;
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
                room.emit_broadcast_snapshot(&mut effects);
            }
        }

        effects
    }

    pub fn submit_action(
        &mut self,
        conn_id: u64,
        prompt_id: PromptId,
        action: Action,
    ) -> Vec<RoomEffect> {
        let mut effects = Vec::new();
        let room_id = self.default_room_id.clone();
        let timing = self.timing;

        let room = self
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");

        let Some(caller_idx) = room.find_member_by_conn(conn_id) else {
            push_action_rejected(
                &mut effects,
                conn_id,
                prompt_id,
                "当前房间尚未进入对局决策阶段",
            );
            return effects;
        };
        if !matches!(room.phase, RoomPhase::Drafting | RoomPhase::Playing) {
            push_action_rejected(
                &mut effects,
                conn_id,
                prompt_id,
                "当前房间尚未进入对局决策阶段",
            );
            return effects;
        }
        if room.members[caller_idx].ai_takeover {
            push_action_rejected(
                &mut effects,
                conn_id,
                prompt_id,
                "当前席位正处于 AI 托管状态，请先接回控制权",
            );
            return effects;
        }

        let caller_member_id = room.members[caller_idx].member_id.clone();
        let preset = room.settings.ai_preset;
        let ai_managed = room.ai_managed_map();
        let is_ai_managed = |mid: &MemberId| ai_managed.get(mid).copied().unwrap_or(false);

        let Some(session) = room.active_match.as_mut() else {
            push_action_rejected(&mut effects, conn_id, prompt_id, "当前没有活跃对局");
            return effects;
        };

        match session.submit_human_action(
            &caller_member_id,
            prompt_id,
            action,
            preset,
            &is_ai_managed,
        ) {
            Ok(delta) => {
                sync_room_phase_and_emit(room, delta, false, timing, &mut effects);
            }
            Err(reason) => {
                push_action_rejected(&mut effects, conn_id, prompt_id, reason);
            }
        }

        effects
    }

    pub fn disconnect(&mut self, conn_id: u64) -> Vec<RoomEffect> {
        let mut effects = Vec::new();
        let room_id = self.default_room_id.clone();
        let room = self
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");

        // Only detach if `conn_id` is still the active connection for that member.
        if let Some(idx) = room.find_member_by_conn(conn_id) {
            room.members[idx].active_conn = None;
            room.emit_broadcast_snapshot(&mut effects);
        }
        effects
    }

    pub fn on_ai_action_completed(&mut self, key: TaskKey, candidate: Action) -> Vec<RoomEffect> {
        let mut effects = Vec::new();
        let room_id = self.default_room_id.clone();
        let timing = self.timing;
        let room = self
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");
        if room.phase != RoomPhase::Playing {
            return effects;
        }

        let ai_managed = room.ai_managed_map();
        let is_ai_managed = |mid: &MemberId| ai_managed.get(mid).copied().unwrap_or(false);
        let Some(session) = room.active_match.as_mut() else {
            return effects;
        };

        match session.complete_ai_action(key, candidate, &is_ai_managed) {
            Ok(Some(delta)) => {
                sync_room_phase_and_emit(room, delta, false, timing, &mut effects);
            }
            Ok(None) => {}
            Err(err) => {
                error!(error = %err, "AI step failed unexpectedly");
            }
        }
        effects
    }

    pub fn on_timeout(&mut self, key: TaskKey) -> Vec<RoomEffect> {
        let mut effects = Vec::new();
        let room_id = self.default_room_id.clone();
        let timing = self.timing;
        let room = self
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");
        if room.phase != RoomPhase::Playing {
            return effects;
        }

        let max_think_ms = timing
            .ai_max_think_override_ms
            .unwrap_or(room.settings.ai_max_think_ms);
        let ai_managed = room.ai_managed_map();
        let is_ai_managed = |mid: &MemberId| ai_managed.get(mid).copied().unwrap_or(false);
        let Some(session) = room.active_match.as_mut() else {
            return effects;
        };

        match session.complete_timeout(key, max_think_ms, &is_ai_managed) {
            Ok(TimeoutOutcome::Applied(delta)) => {
                sync_room_phase_and_emit(room, delta, false, timing, &mut effects);
            }
            Ok(TimeoutOutcome::OffloadAi(spec)) => {
                effects.push(RoomEffect::ScheduleAi(spec));
            }
            Ok(TimeoutOutcome::Ignored) => {}
            Err(err) => {
                error!(error = %err, "human timeout fallback failed unexpectedly");
            }
        }
        effects
    }

    /// Invoked by `RoomHub` AFTER `RoomEffect::PersistReplay` finishes atomic write + `fsync`.
    /// Ignores stale completions whose `generation` no longer matches (e.g. after `Rematch`).
    pub fn on_replay_persisted(
        &mut self,
        generation: u64,
        info: ReplayReadyInfo,
    ) -> Vec<RoomEffect> {
        let mut effects = Vec::new();
        let room_id = self.default_room_id.clone();
        let room = self
            .rooms
            .get_mut(&room_id)
            .expect("default room must exist");

        if room.phase != RoomPhase::Finished {
            return effects;
        }
        let Some(session) = room.active_match.as_mut() else {
            return effects;
        };
        if session.generation() != generation {
            return effects;
        }

        session.mark_replay_persisted(info.clone());
        room.emit_broadcast_replay_ready(&info, &mut effects);
        effects
    }
}

fn sync_room_phase_and_emit(
    room: &mut Room,
    mut delta: MatchStepDelta,
    force_snapshot: bool,
    timing: TimingOverrides,
    effects: &mut Vec<RoomEffect>,
) {
    let target_phase = room
        .active_match
        .as_ref()
        .map_or(RoomPhase::Lobby, MatchSession::room_phase);
    let phase_changed = room.phase != target_phase;
    room.phase = target_phase;

    if force_snapshot
        || phase_changed
        || matches!(room.phase, RoomPhase::Drafting | RoomPhase::Finished)
    {
        room.emit_broadcast_snapshot(effects);
    }
    room.emit_broadcast_game_frames(Some(&delta), effects);

    if let Some(persist_task) = delta.take_persist_replay() {
        effects.push(RoomEffect::PersistReplay(persist_task));
        return;
    }

    if room.phase == RoomPhase::Playing {
        schedule_playing_tasks(room, timing, effects);
    }
}

fn schedule_playing_tasks(room: &mut Room, timing: TimingOverrides, effects: &mut Vec<RoomEffect>) {
    if room.phase != RoomPhase::Playing {
        return;
    }
    let ai_managed = room.ai_managed_map();
    let is_ai_managed = |mid: &MemberId| ai_managed.get(mid).copied().unwrap_or(false);
    let preset = room.settings.ai_preset;
    let max_think_ms = timing
        .ai_max_think_override_ms
        .unwrap_or(room.settings.ai_max_think_ms);
    let min_delay_ms = timing
        .ai_delay_override_ms
        .unwrap_or(room.settings.ai_min_step_delay_ms);
    let human_timeout = room.settings.human_turn_timeout_secs.map(|secs| {
        timing
            .human_timeout_override
            .unwrap_or_else(|| Duration::from_secs(u64::from(secs)))
    });

    let Some(session) = room.active_match.as_mut() else {
        return;
    };
    if let Some(task) = session.schedule_playing_task(
        preset,
        max_think_ms,
        min_delay_ms,
        human_timeout,
        &is_ai_managed,
    ) {
        match task {
            PlayingTask::Ai(spec) => effects.push(RoomEffect::ScheduleAi(spec)),
            PlayingTask::Timeout(spec) => effects.push(RoomEffect::ScheduleTimeout(spec)),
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

fn push_error(
    effects: &mut Vec<RoomEffect>,
    conn_id: u64,
    code: ErrorCode,
    reason: impl Into<String>,
) {
    effects.push(RoomEffect::Send {
        conn_id,
        msg: ServerMessage::Error {
            code,
            reason: reason.into(),
        },
    });
}

fn push_action_rejected(
    effects: &mut Vec<RoomEffect>,
    conn_id: u64,
    prompt_id: PromptId,
    reason: impl Into<String>,
) {
    effects.push(RoomEffect::Send {
        conn_id,
        msg: ServerMessage::ActionRejected {
            prompt_id,
            reason: reason.into(),
        },
    });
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

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use sgs_ai::{AiSeat, SearchBudget};
    use sgs_core::{
        GeneralId, MatchStatus, PlayerView, PromptKind, Role, Seat, SpecialPileKind, ViewEvent,
        Zone,
    };

    use super::*;
    use crate::match_session::{AiEventSync, AiTaskPurpose};
    use crate::protocol::{AiPreset, DraftingPublicState};

    fn test_config(fixed_seed: Option<u64>) -> RoomCoreConfig {
        RoomCoreConfig {
            admin_passcode: "TEST-9876".to_owned(),
            fixed_seed,
            ai_min_step_delay_override_ms: Some(0),
            ai_max_think_override_ms: None,
            human_turn_timeout_override: None,
        }
    }

    fn msgs_for(effects: &[RoomEffect], conn_id: u64) -> Vec<&ServerMessage> {
        effects
            .iter()
            .filter_map(|e| match e {
                RoomEffect::Send { conn_id: c, msg } if *c == conn_id => Some(msg),
                _ => None,
            })
            .collect()
    }

    fn closed_msgs_for(effects: &[RoomEffect], conn_id: u64) -> Vec<&ServerMessage> {
        effects
            .iter()
            .filter_map(|e| match e {
                RoomEffect::SendAndClose { conn_id: c, msg } if *c == conn_id => Some(msg),
                _ => None,
            })
            .collect()
    }

    fn join_new(core: &mut RoomCore, nickname: &str) -> (u64, MemberId, String, RoomPublicState) {
        let conn_id = core.allocate_conn_id();
        let effects = core.join_room(conn_id, nickname.to_owned(), None);
        let msgs = msgs_for(&effects, conn_id);
        let (member_id, token) = match msgs.first() {
            Some(ServerMessage::SessionAssigned {
                member_id,
                session_token,
                reconnected,
                ..
            }) => {
                assert!(!reconnected, "new join must report reconnected=false");
                assert!(session_token.len() >= 32);
                (member_id.clone(), session_token.clone())
            }
            other => panic!("expected SessionAssigned, got {other:?}"),
        };
        let snapshot = match msgs.get(1) {
            Some(ServerMessage::RoomSnapshot { room }) => room.clone(),
            other => panic!("expected RoomSnapshot, got {other:?}"),
        };
        (conn_id, member_id, token, snapshot)
    }

    type CapturedFrame = (
        String,
        PlayerView,
        Vec<ViewEvent>,
        Option<DraftingPublicState>,
    );

    #[derive(Default)]
    struct TestHarness {
        rooms: HashMap<u64, RoomPublicState>,
        frames: HashMap<u64, Vec<CapturedFrame>>,
        raw_frame_jsons: HashMap<u64, Vec<String>>,
        replay_ready: HashMap<u64, Vec<ReplayReadyInfo>>,
        rejected: HashMap<u64, Vec<(PromptId, String)>>,
        errors: HashMap<u64, Vec<(ErrorCode, String)>>,
        pending_ai: Vec<Box<AiTaskSpec>>,
        pending_timeouts: Vec<TimeoutTaskSpec>,
        pending_replays: Vec<ReplayPersistTask>,
        ai_seats: HashMap<u64, [Option<AiSeat>; 8]>,
    }

    impl TestHarness {
        fn ingest(&mut self, effects: Vec<RoomEffect>) {
            for eff in effects {
                match eff {
                    RoomEffect::Send { conn_id, msg } => self.record_msg(conn_id, msg),
                    RoomEffect::SendAndClose { conn_id, msg } => self.record_msg(conn_id, msg),
                    RoomEffect::ScheduleAi(spec) => self.pending_ai.push(spec),
                    RoomEffect::ScheduleTimeout(spec) => self.pending_timeouts.push(spec),
                    RoomEffect::PersistReplay(task) => self.pending_replays.push(task),
                }
            }
        }

        fn record_msg(&mut self, conn_id: u64, msg: ServerMessage) {
            match msg {
                ServerMessage::RoomSnapshot { room } => {
                    self.rooms.insert(conn_id, room);
                }
                ServerMessage::GameFrame {
                    match_id,
                    view,
                    events,
                    drafting,
                } => {
                    let wire = serde_json::to_string(&ServerMessage::GameFrame {
                        match_id: match_id.clone(),
                        view: view.clone(),
                        events: events.clone(),
                        drafting,
                    })
                    .unwrap();
                    self.raw_frame_jsons.entry(conn_id).or_default().push(wire);
                    self.frames
                        .entry(conn_id)
                        .or_default()
                        .push((match_id, *view, events, drafting));
                }
                ServerMessage::ReplayReady {
                    match_id,
                    result,
                    final_state_hash_hex,
                    total_actions,
                } => {
                    self.replay_ready
                        .entry(conn_id)
                        .or_default()
                        .push(ReplayReadyInfo {
                            match_id,
                            result,
                            final_state_hash_hex,
                            total_actions,
                        });
                }
                ServerMessage::ActionRejected { prompt_id, reason } => {
                    self.rejected
                        .entry(conn_id)
                        .or_default()
                        .push((prompt_id, reason));
                }
                ServerMessage::Error { code, reason } => {
                    self.errors.entry(conn_id).or_default().push((code, reason));
                }
                ServerMessage::Welcome { .. }
                | ServerMessage::SessionAssigned { .. }
                | ServerMessage::Pong { .. } => {}
            }
        }

        fn last_view(&self, conn_id: u64) -> Option<&PlayerView> {
            self.frames
                .get(&conn_id)
                .and_then(|v| v.last())
                .map(|(_, view, _, _)| view)
        }

        fn last_drafting(&self, conn_id: u64) -> Option<DraftingPublicState> {
            self.frames
                .get(&conn_id)
                .and_then(|v| v.last())
                .and_then(|(_, _, _, d)| *d)
        }

        fn decide_ai_spec(&mut self, spec: &AiTaskSpec) -> Action {
            let slots = self
                .ai_seats
                .entry(spec.key.generation)
                .or_insert_with(|| std::array::from_fn(|_| None));
            let ai = slots[spec.key.seat.index()].get_or_insert_with(|| {
                AiSeat::new(spec.key.seat, spec.preset)
                    .with_engine_mode(sgs_ai::AiEngineMode::HeuristicOnly)
            });
            ai.set_preset(spec.preset);
            match &spec.event_sync {
                AiEventSync::Rebuild(history) => ai.rebuild_from_history(history),
                AiEventSync::Incremental(delta) => {
                    for ev in delta {
                        ai.observe(ev);
                    }
                }
            }
            ai.decide(
                &spec.view,
                Some(spec.determinizer),
                spec.budget,
                spec.step_seed,
            )
        }

        fn pump_ai(&mut self, core: &mut RoomCore, max_steps: usize) -> usize {
            let mut steps = 0;
            while let Some(spec) = self.pending_ai.pop() {
                assert!(steps < max_steps, "AI loop exceeded {max_steps} steps");
                let candidate = self.decide_ai_spec(&spec);
                let effects = core.on_ai_action_completed(spec.key, candidate);
                self.ingest(effects);
                steps += 1;
            }
            steps
        }
    }

    fn complete_human_draft(core: &mut RoomCore, harness: &mut TestHarness, conns: &[u64]) {
        let mut submitted: HashSet<PromptId> = HashSet::new();
        for _ in 0..16 {
            if conns.iter().all(|&c| {
                harness
                    .last_view(c)
                    .is_some_and(|v| v.status == MatchStatus::Playing)
            }) {
                return;
            }
            for &c in conns {
                if let Some(prompt) = harness.last_view(c).and_then(|v| v.my_prompt.clone())
                    && !submitted.contains(&prompt.id)
                {
                    match &prompt.kind {
                        PromptKind::DraftLord { candidates }
                        | PromptKind::DraftOther { candidates, .. } => {
                            submitted.insert(prompt.id);
                            let eff = core.submit_action(
                                c,
                                prompt.id,
                                Action::PickGeneral {
                                    general_id: candidates[0],
                                },
                            );
                            harness.ingest(eff);
                        }
                        _ => {}
                    }
                }
            }
        }
        panic!("human draft did not transition to Playing");
    }

    fn is_hidden_zone(zone: Zone) -> bool {
        matches!(
            zone,
            Zone::DrawPile | Zone::Hand(_) | Zone::SpecialPile(_, SpecialPileKind::Qianxun)
        )
    }

    #[test]
    fn join_enforces_unique_nickname_length_and_max_8_humans() {
        let mut core = RoomCore::new_deterministic(test_config(None), 1);

        // Empty/whitespace and overlong nicknames rejected.
        let c1 = core.allocate_conn_id();
        let eff = core.join_room(c1, "   ".to_owned(), None);
        assert!(matches!(
            msgs_for(&eff, c1).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidNickname,
                ..
            }]
        ));
        let eff = core.join_room(c1, "一".repeat(25), None);
        assert!(matches!(
            msgs_for(&eff, c1).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidNickname,
                ..
            }]
        ));

        // First join succeeds and becomes host; RoomSnapshot never leaks session_token.
        let eff = core.join_room(c1, "曹操".to_owned(), None);
        let msgs = msgs_for(&eff, c1);
        let (m1, token1) = match msgs[0] {
            ServerMessage::SessionAssigned {
                member_id,
                session_token,
                reconnected: false,
                ..
            } => (member_id.clone(), session_token.clone()),
            other => panic!("expected SessionAssigned, got {other:?}"),
        };
        let snap1 = match msgs[1] {
            ServerMessage::RoomSnapshot { room } => room,
            other => panic!("expected RoomSnapshot, got {other:?}"),
        };
        assert_eq!(snap1.phase, RoomPhase::Lobby);
        assert_eq!(snap1.host_member_id, Some(m1));
        assert_eq!(snap1.members.len(), 1);
        assert!(snap1.members[0].is_host);
        assert!(snap1.members[0].online);
        assert!(!serde_json::to_string(snap1).unwrap().contains(&token1));

        // Same connection joining again rejected.
        let eff = core.join_room(c1, "二号".to_owned(), None);
        assert!(matches!(
            msgs_for(&eff, c1).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidMessage,
                ..
            }]
        ));

        // Duplicate nickname rejected.
        let c2 = core.allocate_conn_id();
        let eff = core.join_room(c2, "曹操".to_owned(), None);
        assert!(matches!(
            msgs_for(&eff, c2).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::NicknameTaken,
                ..
            }]
        ));

        // Fill up to 8 total human members, verifying existing connections receive broadcast snapshots.
        let mut conns = vec![c1];
        let eff = core.join_room(c2, "刘备".to_owned(), None);
        assert!(matches!(
            msgs_for(&eff, c1).as_slice(),
            [ServerMessage::RoomSnapshot { room }] if room.members.len() == 2
        ));
        conns.push(c2);

        for name in ["孙权", "吕布", "诸葛亮", "司马懿", "周瑜", "郭嘉"] {
            let cx = core.allocate_conn_id();
            let eff = core.join_room(cx, name.to_owned(), None);
            let expected_len = conns.len() + 1;
            for &existing in &conns {
                assert!(matches!(
                    msgs_for(&eff, existing).as_slice(),
                    [ServerMessage::RoomSnapshot { room }] if room.members.len() == expected_len
                ));
            }
            conns.push(cx);
        }
        assert_eq!(conns.len(), 8);

        // 9th human rejected with RoomFull.
        let c9 = core.allocate_conn_id();
        let eff = core.join_room(c9, "关羽".to_owned(), None);
        assert!(matches!(
            msgs_for(&eff, c9).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::RoomFull,
                ..
            }]
        ));
    }

    #[test]
    fn session_token_reconnect_and_same_token_supersede_emits_send_and_close() {
        let mut core = RoomCore::new_deterministic(test_config(None), 2);
        let (c1, m1, token1, _) = join_new(&mut core, "曹操");
        let (c2, _m2, _token2, _) = join_new(&mut core, "刘备");

        // Empty and unknown token rejected.
        let bad = core.allocate_conn_id();
        let eff = core.join_room(bad, String::new(), Some("   ".to_owned()));
        assert!(matches!(
            msgs_for(&eff, bad).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidSessionToken,
                ..
            }]
        ));
        let eff = core.join_room(bad, String::new(), Some("non-existent-token".to_owned()));
        assert!(matches!(
            msgs_for(&eff, bad).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidSessionToken,
                ..
            }]
        ));

        // Connection bound to m2 cannot hijack m1's token without leaving first.
        let eff = core.join_room(c2, String::new(), Some(token1.clone()));
        assert!(matches!(
            msgs_for(&eff, c2).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidMessage,
                ..
            }]
        ));

        // Disconnect c1: c2 observes m1 offline while preserving host status.
        let eff = core.disconnect(c1);
        match msgs_for(&eff, c2).as_slice() {
            [ServerMessage::RoomSnapshot { room }] => {
                let m1_view = room.members.iter().find(|m| m.member_id == m1).unwrap();
                assert!(!m1_view.online);
                assert!(m1_view.is_host);
            }
            other => panic!("expected RoomSnapshot on disconnect, got {other:?}"),
        }

        // Reconnect with token1 restores m1 online.
        let c1_reconn = core.allocate_conn_id();
        let eff = core.join_room(c1_reconn, "ignored".to_owned(), Some(token1.clone()));
        assert!(closed_msgs_for(&eff, c1).is_empty());
        let msgs = msgs_for(&eff, c1_reconn);
        assert!(matches!(
            msgs[0],
            ServerMessage::SessionAssigned {
                member_id,
                nickname,
                session_token,
                reconnected: true,
                ..
            } if *member_id == m1 && nickname == "曹操" && *session_token == token1
        ));
        assert!(matches!(
            msgs[1],
            ServerMessage::RoomSnapshot { room }
                if room.members.iter().find(|m| m.member_id == m1).unwrap().online
        ));

        // Same-token takeover from new tab emits SendAndClose(SessionSuperseded) to old conn.
        let c1_new_tab = core.allocate_conn_id();
        let eff = core.join_room(c1_new_tab, String::new(), Some(token1));
        assert!(matches!(
            closed_msgs_for(&eff, c1_reconn).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::SessionSuperseded,
                ..
            }]
        ));
        assert!(matches!(
            msgs_for(&eff, c1_new_tab).as_slice(),
            [
                ServerMessage::SessionAssigned {
                    reconnected: true,
                    ..
                },
                ServerMessage::RoomSnapshot { room },
            ] if room.members.iter().find(|m| m.member_id == m1).unwrap().online
        ));

        // Delayed disconnect of superseded old conn MUST NOT flip m1 offline!
        let eff = core.disconnect(c1_reconn);
        assert!(
            eff.is_empty(),
            "disconnecting superseded conn must be a no-op: {eff:?}"
        );
    }

    #[test]
    fn host_controls_settings_kick_offline_and_rejects_non_host() {
        let mut core = RoomCore::new_deterministic(test_config(None), 3);
        let (host, _host_id, _, _) = join_new(&mut core, "房主");
        let (guest, guest_id, guest_token, _) = join_new(&mut core, "访客");

        let updated = RoomSettings {
            ai_preset: AiPreset::Master,
            ai_max_think_ms: 4000,
            ai_min_step_delay_ms: 750,
            human_turn_timeout_secs: Some(45),
        };

        // Non-host rejected.
        let eff = core.handle_room_control(
            guest,
            true,
            RoomControl::UpdateSettings {
                settings: updated.clone(),
            },
        );
        assert!(matches!(
            msgs_for(&eff, guest).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::NotHost,
                ..
            }]
        ));

        // Invalid settings bounds rejected even for host.
        for bad_settings in [
            RoomSettings {
                ai_max_think_ms: 10,
                ..RoomSettings::default()
            },
            RoomSettings {
                ai_min_step_delay_ms: 5_001,
                ..RoomSettings::default()
            },
            RoomSettings {
                human_turn_timeout_secs: Some(5),
                ..RoomSettings::default()
            },
        ] {
            let eff = core.handle_room_control(
                host,
                true,
                RoomControl::UpdateSettings {
                    settings: bad_settings,
                },
            );
            assert!(matches!(
                msgs_for(&eff, host).as_slice(),
                [ServerMessage::Error {
                    code: ErrorCode::InvalidSettings,
                    ..
                }]
            ));
        }

        // Valid settings broadcast to both host and guest.
        let eff = core.handle_room_control(
            host,
            true,
            RoomControl::UpdateSettings {
                settings: updated.clone(),
            },
        );
        for conn in [host, guest] {
            assert!(matches!(
                msgs_for(&eff, conn).as_slice(),
                [ServerMessage::RoomSnapshot { room }] if room.settings == updated
            ));
        }

        // Cannot kick online member.
        let eff = core.handle_room_control(
            host,
            true,
            RoomControl::KickOfflineMember {
                member_id: guest_id.clone(),
            },
        );
        assert!(matches!(
            msgs_for(&eff, host).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::MemberNotOffline,
                ..
            }]
        ));

        // After guest disconnects, host can kick them and their token becomes invalid.
        let _ = core.disconnect(guest);
        let eff = core.handle_room_control(
            host,
            true,
            RoomControl::KickOfflineMember {
                member_id: guest_id.clone(),
            },
        );
        assert!(matches!(
            msgs_for(&eff, host).as_slice(),
            [ServerMessage::RoomSnapshot { room }]
                if room.members.len() == 1 && room.members.iter().all(|m| m.member_id != guest_id)
        ));

        let retry = core.allocate_conn_id();
        let eff = core.join_room(retry, String::new(), Some(guest_token));
        assert!(matches!(
            msgs_for(&eff, retry).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidSessionToken,
                ..
            }]
        ));
    }

    #[test]
    fn host_transfer_leave_auto_succession_and_loopback_plus_onetime_passcode_takeover() {
        let mut core = RoomCore::new_deterministic(test_config(None), 4);
        let (c1, m1, _, _) = join_new(&mut core, "甲");
        let (c2, m2, _, _) = join_new(&mut core, "乙");
        let (c3, m3, _, _) = join_new(&mut core, "丙");

        // Self-transfer rejected.
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::TransferHost {
                target_member_id: m1.clone(),
            },
        );
        assert!(matches!(
            msgs_for(&eff, c1).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidMessage,
                ..
            }]
        ));

        // Transfer host c1 -> c2.
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::TransferHost {
                target_member_id: m2.clone(),
            },
        );
        for c in [c1, c2, c3] {
            assert!(matches!(
                msgs_for(&eff, c).as_slice(),
                [ServerMessage::RoomSnapshot { room }] if room.host_member_id == Some(m2.clone())
            ));
        }

        // Non-loopback takeover without passcode rejected with NotLocalhost.
        let eff = core.handle_room_control(c3, false, RoomControl::TakeoverHost { passcode: None });
        assert!(matches!(
            msgs_for(&eff, c3).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::NotLocalhost,
                ..
            }]
        ));

        // Wrong passcode rejected.
        let eff = core.handle_room_control(
            c3,
            false,
            RoomControl::TakeoverHost {
                passcode: Some("WRONG-0000".to_owned()),
            },
        );
        assert!(matches!(
            msgs_for(&eff, c3).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidPasscode,
                ..
            }]
        ));

        // Loopback takeover (passcode: None) succeeds without consuming one-time passcode.
        let eff = core.handle_room_control(c3, true, RoomControl::TakeoverHost { passcode: None });
        assert!(matches!(
            msgs_for(&eff, c3).as_slice(),
            [ServerMessage::RoomSnapshot { room }] if room.host_member_id == Some(m3.clone())
        ));

        // One-time passcode takeover succeeds once for non-loopback c1...
        let eff = core.handle_room_control(
            c1,
            false,
            RoomControl::TakeoverHost {
                passcode: Some("TEST-9876".to_owned()),
            },
        );
        assert!(matches!(
            msgs_for(&eff, c1).as_slice(),
            [ServerMessage::RoomSnapshot { room }] if room.host_member_id == Some(m1.clone())
        ));

        // ...and reusing the consumed passcode is rejected.
        let eff = core.handle_room_control(
            c2,
            false,
            RoomControl::TakeoverHost {
                passcode: Some("TEST-9876".to_owned()),
            },
        );
        assert!(matches!(
            msgs_for(&eff, c2).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::InvalidPasscode,
                ..
            }]
        ));

        // Disconnect c2 (offline); when host c1 leaves, host auto-succeeds to online c3 (skipping offline c2).
        let _ = core.disconnect(c2);
        let eff = core.handle_room_control(c1, true, RoomControl::LeaveRoom);
        assert!(matches!(
            msgs_for(&eff, c1).as_slice(),
            [ServerMessage::RoomSnapshot { room }] if room.host_member_id == Some(m3.clone())
        ));
        assert!(matches!(
            msgs_for(&eff, c3).as_slice(),
            [ServerMessage::RoomSnapshot { room }]
                if room.host_member_id == Some(m3.clone())
                    && room.members.iter().all(|m| m.member_id != m1)
        ));
    }

    #[test]
    fn start_match_prunes_offline_members_and_parallel_draft_commits_in_seat_order_with_redacted_draws()
     {
        let mut core = RoomCore::new_deterministic(test_config(Some(2026_0303)), 5);
        let mut h = TestHarness::default();

        let (c1, m1, _, _) = join_new(&mut core, "主机");
        let (c2, m2, _, _) = join_new(&mut core, "二号");
        let (c3, m3, _, _) = join_new(&mut core, "三号");
        let (offline_c, offline_m, _, _) = join_new(&mut core, "掉线成员");
        let _ = core.disconnect(offline_c);

        let eff = core.handle_room_control(c1, true, RoomControl::StartMatch);
        h.ingest(eff);

        // Offline member pruned on StartMatch.
        let room = h.rooms[&c1].clone();
        assert_eq!(room.phase, RoomPhase::Drafting);
        assert_eq!(room.members.len(), 3);
        assert!(room.members.iter().all(|m| m.member_id != offline_m));

        // Fresh join without token rejected during Drafting.
        let intruder = core.allocate_conn_id();
        let eff = core.join_room(intruder, "旁观者".to_owned(), None);
        assert!(matches!(
            msgs_for(&eff, intruder).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::MatchInProgress,
                ..
            }]
        ));

        let conns = [c1, c2, c3];
        let member_ids = [m1.clone(), m2.clone(), m3.clone()];
        let seat_of: HashMap<MemberId, Seat> = room
            .members
            .iter()
            .map(|m| (m.member_id.clone(), m.seat.expect("seat assigned")))
            .collect();

        // If one human is Lord, submit DraftLord first.
        if let Some(lord_idx) = member_ids.iter().position(|id| seat_of[id] == Seat::LORD) {
            let lord_conn = conns[lord_idx];
            assert!(h.last_drafting(lord_conn).unwrap().is_lord_pick);
            let prompt = h.last_view(lord_conn).unwrap().my_prompt.clone().unwrap();
            let chosen = match &prompt.kind {
                PromptKind::DraftLord { candidates } => {
                    assert_eq!(candidates.len(), 5);
                    candidates[0]
                }
                other => panic!("expected DraftLord, got {other:?}"),
            };
            let eff = core.submit_action(
                lord_conn,
                prompt.id,
                Action::PickGeneral { general_id: chosen },
            );
            h.ingest(eff);
        }

        // Submit non-lord human picks in REVERSE Seat Order.
        let mut non_lord_humans: Vec<(usize, Seat)> = member_ids
            .iter()
            .enumerate()
            .filter_map(|(i, id)| {
                let s = seat_of[id];
                (s != Seat::LORD).then_some((i, s))
            })
            .collect();
        assert!(non_lord_humans.len() >= 2);
        non_lord_humans.sort_by_key(|a| std::cmp::Reverse(a.1.0));

        let mut chosen_by_seat = HashMap::new();
        for (step_idx, &(idx, seat)) in non_lord_humans.iter().enumerate() {
            let conn = conns[idx];
            let drafting = h.last_drafting(conn).unwrap();
            assert!(!drafting.is_lord_pick);
            assert!(drafting.lord_general.is_some());
            assert_eq!(drafting.locked_seats & (1 << seat.0), 0);

            let prompt = h.last_view(conn).unwrap().my_prompt.clone().unwrap();
            let chosen = match &prompt.kind {
                PromptKind::DraftOther { candidates, .. } => {
                    assert_eq!(candidates.len(), 3);
                    candidates[1]
                }
                other => panic!("expected DraftOther, got {other:?}"),
            };
            chosen_by_seat.insert(seat, chosen);

            // Wrong prompt_id rejected without locking seat.
            let bad_eff = core.submit_action(
                conn,
                PromptId(prompt.id.0 + 99),
                Action::PickGeneral { general_id: chosen },
            );
            assert!(matches!(
                msgs_for(&bad_eff, conn).as_slice(),
                [ServerMessage::ActionRejected { .. }]
            ));

            // Valid pick locks seat (and commits all 7 on the last human).
            let eff =
                core.submit_action(conn, prompt.id, Action::PickGeneral { general_id: chosen });
            h.ingest(eff);

            let is_last = step_idx + 1 == non_lord_humans.len();
            if !is_last {
                assert_ne!(
                    h.last_drafting(conn).unwrap().locked_seats & (1 << seat.0),
                    0
                );
            } else {
                assert_eq!(h.rooms[&conn].phase, RoomPhase::Playing);
            }
        }

        // Verify all 8 generals revealed, chosen generals match, and others' draw events are redacted.
        for (idx, id) in member_ids.iter().enumerate() {
            let conn = conns[idx];
            let my_seat = seat_of[id];
            let view = h.last_view(conn).unwrap();
            assert!(h.last_drafting(conn).is_none());
            assert_eq!(view.status, MatchStatus::Playing);
            for sv in &view.seats {
                assert!(sv.general.is_some());
            }
            for (&s, &g) in &chosen_by_seat {
                assert_eq!(view.seats[s.index()].general, Some(g));
            }
            assert!(view.my_hand.len() >= 4);

            for (_, _, events, _) in &h.frames[&conn] {
                for ev in events {
                    if let ViewEvent::CardsMoved {
                        cards,
                        from: Zone::DrawPile,
                        to: Zone::Hand(target_seat),
                        ..
                    } = ev
                        && *target_seat != my_seat
                    {
                        assert!(
                            cards.is_none(),
                            "other seat draw leaked CardIds to {my_seat:?}: {ev:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn three_layer_action_rejection_preserves_state_and_human_timeout_falls_back() {
        let mut cfg = test_config(Some(2026_0502));
        cfg.human_turn_timeout_override = Some(Duration::from_millis(800));
        let mut core = RoomCore::new_deterministic(cfg, 6);
        let mut h = TestHarness::default();

        let (c1, _, _, _) = join_new(&mut core, "甲");
        let (c2, _, _, _) = join_new(&mut core, "乙");

        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::UpdateSettings {
                settings: RoomSettings {
                    human_turn_timeout_secs: Some(15),
                    ..Default::default()
                },
            },
        );
        h.ingest(eff);

        let eff = core.handle_room_control(c1, true, RoomControl::StartMatch);
        h.ingest(eff);
        complete_human_draft(&mut core, &mut h, &[c1, c2]);

        // Pump AI turns until a human prompt triggers ScheduleTimeout.
        h.pump_ai(&mut core, 500);
        let timeout_spec = h
            .pending_timeouts
            .pop()
            .expect("human turn must emit ScheduleTimeout");
        assert_eq!(timeout_spec.duration, Duration::from_millis(800));

        let (active_conn, other_conn) =
            if h.last_view(c1).and_then(|v| v.my_prompt.as_ref()).is_some() {
                (c1, c2)
            } else {
                (c2, c1)
            };
        let active_prompt = h.last_view(active_conn).unwrap().my_prompt.clone().unwrap();
        let frame_seq_before = h.last_view(active_conn).unwrap().frame_seq;

        // Layer 1: wrong seat.
        let eff = core.submit_action(other_conn, active_prompt.id, Action::EndPlayPhase);
        h.ingest(eff);
        assert_eq!(h.rejected[&other_conn].last().unwrap().0, active_prompt.id);

        // Layer 2: stale prompt_id.
        let stale_pid = PromptId(active_prompt.id.0 + 777);
        let eff = core.submit_action(active_conn, stale_pid, Action::EndPlayPhase);
        h.ingest(eff);
        assert_eq!(h.rejected[&active_conn].last().unwrap().0, stale_pid);

        // Layer 3: invalid Action variant for Playing prompt.
        let eff = core.submit_action(
            active_conn,
            active_prompt.id,
            Action::PickGeneral {
                general_id: GeneralId(0),
            },
        );
        h.ingest(eff);
        assert_eq!(h.rejected[&active_conn].last().unwrap().0, active_prompt.id);

        // State must NOT have mutated across all 3 rejections.
        assert_eq!(
            h.last_view(active_conn).unwrap().frame_seq,
            frame_seq_before
        );

        // Timeout fires -> safe fallback advances frame_seq.
        let eff = core.on_timeout(timeout_spec.key);
        h.ingest(eff);
        assert!(h.last_view(active_conn).unwrap().frame_seq > frame_seq_before);
    }

    #[test]
    fn stale_timeout_and_ai_rejected_after_set_ai_managed_and_reclaim_seat() {
        let mut cfg = test_config(Some(2026_0502));
        cfg.human_turn_timeout_override = Some(Duration::from_millis(500));
        let mut core = RoomCore::new_deterministic(cfg, 7);
        let mut h = TestHarness::default();

        let (c1, m1, _, _) = join_new(&mut core, "房主");
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::UpdateSettings {
                settings: RoomSettings {
                    human_turn_timeout_secs: Some(15),
                    ..Default::default()
                },
            },
        );
        h.ingest(eff);

        let eff = core.handle_room_control(c1, true, RoomControl::StartMatch);
        h.ingest(eff);
        complete_human_draft(&mut core, &mut h, &[c1]);

        // Advance AI until c1's human prompt opens with Timeout T1.
        h.pump_ai(&mut core, 500);
        let timeout_t1 = h
            .pending_timeouts
            .pop()
            .expect("initial human turn emits timeout T1");
        let frame_seq_before = h.last_view(c1).unwrap().frame_seq;

        // Host enables AI management for c1 -> schedules AI task with a higher token.
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::SetAiManaged {
                member_id: m1,
                enabled: true,
            },
        );
        h.ingest(eff);
        let stale_ai = h
            .pending_ai
            .pop()
            .expect("SetAiManaged(true) emits ScheduleAi");
        assert!(stale_ai.key.task_token > timeout_t1.key.task_token);

        // Before AI completes, human reclaims seat -> schedules NEW Timeout T2 with higher token.
        let eff = core.handle_room_control(c1, true, RoomControl::ReclaimSeat);
        h.ingest(eff);
        let timeout_t2 = h
            .pending_timeouts
            .pop()
            .expect("ReclaimSeat emits fresh timeout T2");
        assert!(timeout_t2.key.task_token > stale_ai.key.task_token);
        assert_eq!(timeout_t2.key.prompt_id, timeout_t1.key.prompt_id);

        // Stale Timeout T1 arrives -> MUST be ignored!
        let stale_t1_eff = core.on_timeout(timeout_t1.key);
        assert!(
            stale_t1_eff.is_empty(),
            "stale timeout T1 must never auto-pass reclaimed turn"
        );
        assert_eq!(h.last_view(c1).unwrap().frame_seq, frame_seq_before);

        // Stale AI task completes -> MUST also be ignored!
        let stale_ai_eff = core.on_ai_action_completed(stale_ai.key, Action::Pass);
        assert!(stale_ai_eff.is_empty(), "stale AI task must be ignored");
        assert_eq!(h.last_view(c1).unwrap().frame_seq, frame_seq_before);

        // Fresh Timeout T2 arrives -> executes cleanly and advances frame_seq!
        let valid_eff = core.on_timeout(timeout_t2.key);
        assert!(!valid_eff.is_empty());
        h.ingest(valid_eff);
        assert!(h.last_view(c1).unwrap().frame_seq > frame_seq_before);
    }

    #[test]
    fn host_ai_takeover_immediate_handoff_self_reclaim_and_two_step_abort() {
        let mut core = RoomCore::new_deterministic(test_config(Some(2026_0503)), 8);
        let mut h = TestHarness::default();

        let (c1, m1, _, _) = join_new(&mut core, "房主");
        let (c2, m2, _, _) = join_new(&mut core, "客座");

        let eff = core.handle_room_control(c1, true, RoomControl::StartMatch);
        h.ingest(eff);
        complete_human_draft(&mut core, &mut h, &[c1, c2]);
        h.pump_ai(&mut core, 500);

        let (active_conn, active_mid) =
            if h.last_view(c1).and_then(|v| v.my_prompt.as_ref()).is_some() {
                (c1, m1.clone())
            } else {
                (c2, m2.clone())
            };
        let active_pid = h
            .last_view(active_conn)
            .unwrap()
            .my_prompt
            .as_ref()
            .unwrap()
            .id;
        let seq_before = h.last_view(active_conn).unwrap().frame_seq;

        // Host enables AI takeover -> active human cannot submit while AI-managed, AI advances step.
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::SetAiManaged {
                member_id: active_mid.clone(),
                enabled: true,
            },
        );
        h.ingest(eff);
        assert!(
            h.rooms[&c1]
                .members
                .iter()
                .find(|m| m.member_id == active_mid)
                .unwrap()
                .ai_takeover
        );
        let rej = core.submit_action(active_conn, active_pid, Action::Pass);
        assert!(matches!(
            msgs_for(&rej, active_conn).as_slice(),
            [ServerMessage::ActionRejected { prompt_id, .. }] if *prompt_id == active_pid
        ));

        // Complete the immediately scheduled AI step.
        let ai_spec = h
            .pending_ai
            .pop()
            .expect("takeover schedules AI immediately");
        let cand = h.decide_ai_spec(&ai_spec);
        let eff = core.on_ai_action_completed(ai_spec.key, cand);
        h.ingest(eff);
        assert!(h.last_view(c1).unwrap().frame_seq > seq_before);

        // Active human sends ReclaimSeat -> ai_takeover flips back to false.
        let eff = core.handle_room_control(active_conn, true, RoomControl::ReclaimSeat);
        h.ingest(eff);
        assert!(
            !h.rooms[&c1]
                .members
                .iter()
                .find(|m| m.member_id == active_mid)
                .unwrap()
                .ai_takeover
        );

        // Two-step abort: confirmed=false rejected without leaving Playing.
        let eff = core.handle_room_control(c1, true, RoomControl::AbortMatch { confirmed: false });
        assert!(matches!(
            msgs_for(&eff, c1).as_slice(),
            [ServerMessage::Error {
                code: ErrorCode::ConfirmationRequired,
                ..
            }]
        ));
        assert_eq!(h.rooms[&c1].phase, RoomPhase::Playing);

        // Capture any pending AI task before aborting so we can verify stale rejection after abort.
        let stale_pre_abort_ai = h.pending_ai.pop();

        // confirmed=true cleanly returns all humans to Lobby.
        let eff = core.handle_room_control(c1, true, RoomControl::AbortMatch { confirmed: true });
        h.ingest(eff);
        assert_eq!(h.rooms[&c1].phase, RoomPhase::Lobby);
        assert_eq!(h.rooms[&c2].phase, RoomPhase::Lobby);
        assert!(
            h.rooms[&c1]
                .members
                .iter()
                .all(|m| m.seat.is_none() && !m.ai_takeover)
        );

        if let Some(spec) = stale_pre_abort_ai {
            assert!(
                core.on_ai_action_completed(spec.key, Action::Pass)
                    .is_empty()
            );
        }
    }

    #[test]
    fn full_match_emits_finished_before_replay_ready_and_ignores_stale_persist_after_rematch() {
        let mut core = RoomCore::new_deterministic(test_config(Some(2026_0501)), 9);
        let mut h = TestHarness::default();

        let (c1, m1, token1, _) = join_new(&mut core, "曹操");
        let (c2, m2, _, _) = join_new(&mut core, "刘备");

        let custom_settings = RoomSettings {
            ai_preset: AiPreset::Fast,
            ai_max_think_ms: 1500,
            ai_min_step_delay_ms: 250,
            human_turn_timeout_secs: None,
        };
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::UpdateSettings {
                settings: custom_settings.clone(),
            },
        );
        h.ingest(eff);

        let eff = core.handle_room_control(c1, true, RoomControl::StartMatch);
        h.ingest(eff);
        for mid in [m1, m2] {
            let eff = core.handle_room_control(
                c1,
                true,
                RoomControl::SetAiManaged {
                    member_id: mid,
                    enabled: true,
                },
            );
            h.ingest(eff);
        }

        h.pump_ai(&mut core, 20_000);

        // Immediately upon finish: RoomSnapshot(Finished), GameFrame(Finished), and PersistReplay exist,
        // while ZERO ServerMessage::ReplayReady has been broadcast yet!
        assert_eq!(h.rooms[&c1].phase, RoomPhase::Finished);
        assert_eq!(h.rooms[&c2].phase, RoomPhase::Finished);
        let final_view = h.last_view(c1).unwrap();
        assert_eq!(final_view.status, MatchStatus::Finished);
        let mut role_counts = [0u8; 4];
        for s in &final_view.seats {
            match s.role.expect("all 8 roles revealed at Finished") {
                Role::Lord => role_counts[0] += 1,
                Role::Loyalist => role_counts[1] += 1,
                Role::Rebel => role_counts[2] += 1,
                Role::Renegade => role_counts[3] += 1,
            }
        }
        assert_eq!(role_counts, [1, 2, 4, 1]);

        assert!(
            h.replay_ready.is_empty(),
            "ReplayReady must NOT be emitted before on_replay_persisted"
        );
        let persist_task = h
            .pending_replays
            .pop()
            .expect("Finished match must emit RoomEffect::PersistReplay");

        // Reconnect BEFORE on_replay_persisted must NOT receive ReplayReady yet.
        let c1_pre = core.allocate_conn_id();
        let reconn_pre = core.join_room(c1_pre, String::new(), Some(token1.clone()));
        assert!(
            msgs_for(&reconn_pre, c1_pre)
                .iter()
                .all(|m| !matches!(m, ServerMessage::ReplayReady { .. })),
            "reconnect before disk persist must not receive ReplayReady"
        );

        // Verify the emitted Replay bit-exact before confirming persistence.
        let trace = persist_task
            .replay
            .verify_and_replay()
            .expect("emitted replay must verify bit-exact");
        assert_eq!(trace.result, persist_task.ready_info.result);
        assert_eq!(
            trace.total_steps,
            persist_task.ready_info.total_actions as usize
        );

        // Confirm disk persistence -> ReplayReady broadcasts to all online members!
        let ready_eff =
            core.on_replay_persisted(persist_task.generation, persist_task.ready_info.clone());
        h.ingest(ready_eff);
        assert_eq!(
            h.replay_ready[&c1_pre],
            vec![persist_task.ready_info.clone()]
        );
        assert_eq!(h.replay_ready[&c2], vec![persist_task.ready_info.clone()]);

        // Reconnect AFTER on_replay_persisted DOES receive ReplayReady.
        let c1_post = core.allocate_conn_id();
        let reconn_post = core.join_room(c1_post, String::new(), Some(token1));
        assert!(
            msgs_for(&reconn_post, c1_post)
                .iter()
                .any(|m| matches!(m, ServerMessage::ReplayReady { .. })),
            "reconnect after disk persist must receive ReplayReady"
        );

        // Rematch returns to Lobby preserving settings and clearing seats/ai_takeover.
        let eff = core.handle_room_control(c1_post, true, RoomControl::Rematch);
        h.ingest(eff);
        assert_eq!(h.rooms[&c1_post].phase, RoomPhase::Lobby);
        assert_eq!(h.rooms[&c1_post].settings, custom_settings);
        assert!(
            h.rooms[&c1_post]
                .members
                .iter()
                .all(|m| m.seat.is_none() && !m.ai_takeover)
        );

        // Stale on_replay_persisted arriving AFTER Rematch MUST be ignored!
        let stale_eff = core.on_replay_persisted(persist_task.generation, persist_task.ready_info);
        assert!(
            stale_eff.is_empty(),
            "stale on_replay_persisted after Rematch must be ignored"
        );
    }

    #[test]
    fn eight_seat_full_match_and_dead_pre_finish_zero_leakage_audit() {
        let mut core = RoomCore::new_deterministic(test_config(Some(2026_0504)), 10);
        let mut h = TestHarness::default();

        let mut conns = Vec::with_capacity(8);
        let mut member_ids = Vec::with_capacity(8);
        for idx in 0..8 {
            let (c, mid, _, _) = join_new(&mut core, &format!("玩家{idx}"));
            conns.push(c);
            member_ids.push(mid);
        }

        let eff = core.handle_room_control(conns[0], true, RoomControl::StartMatch);
        h.ingest(eff);
        for mid in &member_ids {
            let eff = core.handle_room_control(
                conns[0],
                true,
                RoomControl::SetAiManaged {
                    member_id: mid.clone(),
                    enabled: true,
                },
            );
            h.ingest(eff);
        }

        h.pump_ai(&mut core, 20_000);
        assert_eq!(h.rooms[&conns[0]].phase, RoomPhase::Finished);

        let mut observed_dead_pre_finish_frames = 0usize;
        for &conn in &conns {
            for (raw_text, (_, view, events, _)) in
                h.raw_frame_jsons[&conn].iter().zip(h.frames[&conn].iter())
            {
                assert!(
                    !raw_text.contains("\"is_ai\"")
                        && !raw_text.contains("\"ai_takeover\"")
                        && !raw_text.contains("\"ai_thinking\"")
                        && !raw_text.contains("\"draw_pile\":"),
                    "GameFrame leaked forbidden field: {raw_text}"
                );

                let viewer_seat = view.viewer_seat.expect("GameFrame must have viewer_seat");
                let viewer_alive = view.seats[viewer_seat.index()].alive;

                if view.status != MatchStatus::Finished {
                    for (s, sv) in view.seats.iter().enumerate() {
                        let target = Seat(s as u8);
                        if target != viewer_seat && target != Seat::LORD && sv.alive {
                            assert!(
                                sv.role.is_none(),
                                "hidden role of alive {target:?} leaked to {viewer_seat:?}"
                            );
                        }
                    }

                    if !viewer_alive {
                        observed_dead_pre_finish_frames += 1;
                        assert!(view.my_hand.is_empty());
                        assert!(view.my_prompt.is_none());
                        for sv in &view.seats {
                            assert!(sv.distance_from_me.is_none());
                            assert!(!sv.in_my_attack_range);
                        }
                        for ev in events {
                            match ev {
                                ViewEvent::CardsMoved {
                                    cards, from, to, ..
                                } if is_hidden_zone(*from) && is_hidden_zone(*to) => {
                                    assert!(
                                        cards.is_none(),
                                        "dead pre-finish {viewer_seat:?} leaked CardsMoved: {ev:?}"
                                    );
                                }
                                ViewEvent::CardMoveSkipped {
                                    card_id,
                                    expected_from,
                                    actual_zone,
                                    ..
                                } if is_hidden_zone(*expected_from)
                                    && is_hidden_zone(*actual_zone) =>
                                {
                                    assert!(
                                        card_id.is_none(),
                                        "dead pre-finish {viewer_seat:?} leaked CardMoveSkipped: {ev:?}"
                                    );
                                }
                                _ => {}
                            }
                        }
                    } else {
                        for ev in events {
                            if let ViewEvent::CardsMoved {
                                cards, from, to, ..
                            } = ev
                            {
                                let touches_me = *from == Zone::Hand(viewer_seat)
                                    || *to == Zone::Hand(viewer_seat)
                                    || *from
                                        == Zone::SpecialPile(viewer_seat, SpecialPileKind::Qianxun)
                                    || *to
                                        == Zone::SpecialPile(viewer_seat, SpecialPileKind::Qianxun);
                                if !touches_me && is_hidden_zone(*from) && is_hidden_zone(*to) {
                                    assert!(
                                        cards.is_none(),
                                        "alive {viewer_seat:?} leaked other hidden CardsMoved: {ev:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        assert!(
            observed_dead_pre_finish_frames > 0,
            "audit must observe at least one real dead pre-finish frame"
        );
    }

    #[test]
    fn schedule_ai_wires_settings_determinizer_rebuild_on_takeover_and_incremental_on_next_turn() {
        let mut core = RoomCore::new_deterministic(test_config(Some(2026_0515)), 42);
        let mut h = TestHarness::default();

        let (c1, m1, _, _) = join_new(&mut core, "主公测试");

        // Configure non-default ai_preset and ai_max_think_ms in Lobby settings.
        let custom_settings = RoomSettings {
            ai_preset: AiPreset::Master,
            ai_max_think_ms: 4250,
            ai_min_step_delay_ms: 0,
            human_turn_timeout_secs: None,
        };
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::UpdateSettings {
                settings: custom_settings,
            },
        );
        h.ingest(eff);

        let eff = core.handle_room_control(c1, true, RoomControl::StartMatch);
        h.ingest(eff);
        complete_human_draft(&mut core, &mut h, &[c1]);

        // Advance AI seats until human m1 gets an active Playing prompt; verify every AI task
        // wired preset, TimeLimit(4250ms), determinizer pinned to spec.seat, and initial Rebuild
        // followed by Incremental on subsequent turns of any AI seat.
        let mut seat_ais: [Option<AiSeat>; 8] = std::array::from_fn(|_| None);
        let mut seat_saw_rebuild = [false; 8];
        while let Some(spec) = h.pending_ai.pop() {
            assert_eq!(spec.preset, AiPreset::Master);
            assert_eq!(
                spec.budget,
                SearchBudget::TimeLimit(Duration::from_millis(4250))
            );
            assert_eq!(spec.determinizer.viewer_seat(), spec.key.seat);

            let idx = spec.key.seat.index();
            let ai = seat_ais[idx].get_or_insert_with(|| {
                AiSeat::new(spec.key.seat, spec.preset)
                    .with_engine_mode(sgs_ai::AiEngineMode::HeuristicOnly)
            });
            match &spec.event_sync {
                AiEventSync::Rebuild(history) => {
                    assert!(
                        !seat_saw_rebuild[idx],
                        "pure AI seat {:?} must only Rebuild on its first turn",
                        spec.key.seat
                    );
                    assert!(
                        !history.is_empty(),
                        "initial Rebuild must contain opening deal events"
                    );
                    seat_saw_rebuild[idx] = true;
                    ai.rebuild_from_history(history);
                }
                AiEventSync::Incremental(delta) => {
                    assert!(
                        seat_saw_rebuild[idx],
                        "seat {:?} must Rebuild before receiving Incremental events",
                        spec.key.seat
                    );
                    for ev in delta {
                        ai.observe(ev);
                    }
                }
            }
            let cand = ai.decide(
                &spec.view,
                Some(spec.determinizer),
                spec.budget,
                spec.step_seed,
            );
            let eff = core.on_ai_action_completed(spec.key, cand);
            h.ingest(eff);
        }

        // Now m1 is at a Playing prompt. Record m1's seat and trigger mid-match SetAiManaged(true).
        let m1_view = h.last_view(c1).expect("m1 frame");
        assert!(m1_view.my_prompt.is_some(), "m1 must have an active prompt");
        let m1_seat = m1_view.viewer_seat.expect("m1 seat");

        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::SetAiManaged {
                member_id: m1.clone(),
                enabled: true,
            },
        );
        h.ingest(eff);

        // First AI task after mid-match takeover MUST be Rebuild with full non-empty zero-leakage history!
        let takeover_spec = h
            .pending_ai
            .pop()
            .expect("SetAiManaged(true) must immediately schedule AI task");
        assert_eq!(takeover_spec.key.seat, m1_seat);
        assert_eq!(takeover_spec.preset, AiPreset::Master);
        assert_eq!(
            takeover_spec.budget,
            SearchBudget::TimeLimit(Duration::from_millis(4250))
        );
        assert_eq!(takeover_spec.determinizer.viewer_seat(), m1_seat);

        let takeover_history = match &takeover_spec.event_sync {
            AiEventSync::Rebuild(hist) => hist.clone(),
            AiEventSync::Incremental(_) => {
                panic!("fresh mid-match SetAiManaged(true) MUST emit AiEventSync::Rebuild")
            }
        };
        assert!(
            !takeover_history.is_empty(),
            "mid-match takeover Rebuild history must not be empty"
        );
        // Zero-leakage check on Rebuild history: no other seat's hidden card IDs may be exposed.
        for ev in &takeover_history {
            if let ViewEvent::CardsMoved {
                cards, from, to, ..
            } = ev
            {
                let touches_me = *from == Zone::Hand(m1_seat)
                    || *to == Zone::Hand(m1_seat)
                    || *from == Zone::SpecialPile(m1_seat, SpecialPileKind::Qianxun)
                    || *to == Zone::SpecialPile(m1_seat, SpecialPileKind::Qianxun);
                if !touches_me && is_hidden_zone(*from) && is_hidden_zone(*to) {
                    assert!(
                        cards.is_none(),
                        "mid-match Rebuild history leaked hidden cards to {m1_seat:?}: {ev:?}"
                    );
                }
            }
        }

        let mut m1_ai = AiSeat::new(m1_seat, takeover_spec.preset)
            .with_engine_mode(sgs_ai::AiEngineMode::HeuristicOnly);
        m1_ai.rebuild_from_history(&takeover_history);
        let mut m1_observed_stream = takeover_history.clone();
        let first_count = m1_ai.observed_events();
        let cand = m1_ai.decide(
            &takeover_spec.view,
            Some(takeover_spec.determinizer),
            takeover_spec.budget,
            takeover_spec.step_seed,
        );
        let eff = core.on_ai_action_completed(takeover_spec.key, cand);
        h.ingest(eff);

        // Advance until m1_seat gets a SECOND AI turn while still AI-managed -> MUST be Incremental!
        let mut saw_m1_incremental = false;
        for _ in 0..500 {
            let Some(spec) = h.pending_ai.pop() else {
                break;
            };
            if spec.key.seat == m1_seat {
                match &spec.event_sync {
                    AiEventSync::Incremental(delta) => {
                        for ev in delta {
                            m1_ai.observe(ev);
                        }
                        m1_observed_stream.extend(delta.iter().cloned());
                        assert!(
                            m1_ai.observed_events() >= first_count,
                            "incremental events must append cleanly"
                        );
                        saw_m1_incremental = true;
                        let cand = m1_ai.decide(
                            &spec.view,
                            Some(spec.determinizer),
                            spec.budget,
                            spec.step_seed,
                        );
                        let eff = core.on_ai_action_completed(spec.key, cand);
                        h.ingest(eff);
                        break;
                    }
                    AiEventSync::Rebuild(_) => {
                        panic!(
                            "subsequent AI turn for {m1_seat:?} must use Incremental, not Rebuild"
                        );
                    }
                }
            } else {
                let idx = spec.key.seat.index();
                let ai = seat_ais[idx].get_or_insert_with(|| {
                    AiSeat::new(spec.key.seat, spec.preset)
                        .with_engine_mode(sgs_ai::AiEngineMode::HeuristicOnly)
                });
                match &spec.event_sync {
                    AiEventSync::Rebuild(hist) => ai.rebuild_from_history(hist),
                    AiEventSync::Incremental(delta) => {
                        for ev in delta {
                            ai.observe(ev);
                        }
                    }
                }
                let cand = ai.decide(
                    &spec.view,
                    Some(spec.determinizer),
                    spec.budget,
                    spec.step_seed,
                );
                let eff = core.on_ai_action_completed(spec.key, cand);
                h.ingest(eff);
            }
        }
        assert!(
            saw_m1_incremental,
            "m1_seat must receive an Incremental AI turn after its initial takeover Rebuild"
        );

        // ReclaimSeat followed by another SetAiManaged(true) MUST trigger Rebuild again,
        // and its prefix must match the exact Rebuild + Incremental stream observed so far!
        let eff = core.handle_room_control(c1, true, RoomControl::ReclaimSeat);
        h.ingest(eff);
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::SetAiManaged {
                member_id: m1,
                enabled: true,
            },
        );
        h.ingest(eff);

        let mut saw_second_rebuild = false;
        for _ in 0..500 {
            let Some(spec) = h.pending_ai.pop() else {
                break;
            };
            if spec.key.seat == m1_seat {
                match &spec.event_sync {
                    AiEventSync::Rebuild(hist) => {
                        assert!(
                            hist.len() >= m1_observed_stream.len(),
                            "second Rebuild after ReclaimSeat must carry full history"
                        );
                        assert_eq!(
                            &hist[..m1_observed_stream.len()],
                            m1_observed_stream.as_slice(),
                            "Rebuild + Incremental stream must match full emit-time history with zero gaps or duplicates"
                        );
                        saw_second_rebuild = true;
                        break;
                    }
                    AiEventSync::Incremental(_) => {
                        panic!(
                            "ReclaimSeat + SetAiManaged(true) must force Rebuild, not Incremental"
                        );
                    }
                }
            } else {
                let idx = spec.key.seat.index();
                let ai = seat_ais[idx].get_or_insert_with(|| {
                    AiSeat::new(spec.key.seat, spec.preset)
                        .with_engine_mode(sgs_ai::AiEngineMode::HeuristicOnly)
                });
                match &spec.event_sync {
                    AiEventSync::Rebuild(hist) => ai.rebuild_from_history(hist),
                    AiEventSync::Incremental(delta) => {
                        for ev in delta {
                            ai.observe(ev);
                        }
                    }
                }
                let cand = ai.decide(
                    &spec.view,
                    Some(spec.determinizer),
                    spec.budget,
                    spec.step_seed,
                );
                let eff = core.on_ai_action_completed(spec.key, cand);
                h.ingest(eff);
            }
        }
        assert!(
            saw_second_rebuild || h.rooms[&c1].phase == RoomPhase::Finished,
            "m1_seat must Rebuild after ReclaimSeat + SetAiManaged(true) unless match ended first"
        );
    }

    fn advance_human_to_discard_phase(
        core: &mut RoomCore,
        h: &mut TestHarness,
        conn: u64,
    ) -> (TimeoutTaskSpec, PromptId, Vec<sgs_core::CardId>, u8) {
        for _ in 0..200 {
            h.pump_ai(core, 500);
            let Some(view) = h.last_view(conn).cloned() else {
                panic!("missing view for human conn");
            };
            let Some(prompt) = view.my_prompt else {
                panic!("expected active human prompt after pumping AI");
            };
            let timeout = h
                .pending_timeouts
                .pop()
                .expect("human prompt must emit ScheduleTimeout");
            match prompt.kind {
                PromptKind::SelectCards {
                    reason: sgs_core::SelectCardsReason::DiscardPhase,
                    allow_pass: false,
                    min_count,
                    selectable_cards,
                    ..
                } => {
                    return (timeout, prompt.id, selectable_cards, min_count);
                }
                PromptKind::PlayPhase { .. } => {
                    // Ending PlayPhase immediately after drawing 2 cards triggers mandatory DiscardPhase.
                    let eff = core.submit_action(conn, prompt.id, Action::EndPlayPhase);
                    h.ingest(eff);
                }
                _ => {
                    let eff = core.on_timeout(timeout.key);
                    h.ingest(eff);
                    h.pump_ai(core, 50);
                }
            }
        }
        panic!("human never reached mandatory DiscardPhase");
    }

    #[test]
    fn non_passable_human_timeout_offloads_ai_fallback_and_rejects_stale_if_human_acts_first() {
        // Sub-case A: DiscardPhase timeout offloads AI via ScheduleAi and completes for human seat.
        let mut cfg = test_config(Some(2026_0530));
        cfg.human_turn_timeout_override = Some(Duration::from_millis(500));
        let mut core = RoomCore::new_deterministic(cfg.clone(), 55);
        let mut h = TestHarness::default();

        let (c1, _, _, _) = join_new(&mut core, "超时测试甲");
        let eff = core.handle_room_control(
            c1,
            true,
            RoomControl::UpdateSettings {
                settings: RoomSettings {
                    human_turn_timeout_secs: Some(15),
                    ..Default::default()
                },
            },
        );
        h.ingest(eff);
        let eff = core.handle_room_control(c1, true, RoomControl::StartMatch);
        h.ingest(eff);
        complete_human_draft(&mut core, &mut h, &[c1]);

        let (discard_timeout, discard_pid, _selectable, _min_count) =
            advance_human_to_discard_phase(&mut core, &mut h, c1);
        let seq_before = h.last_view(c1).unwrap().frame_seq;
        assert!(h.pending_ai.is_empty());

        // Firing timeout on non-passable DiscardPhase MUST NOT advance state synchronously;
        // it must emit RoomEffect::ScheduleAi instead!
        let timeout_eff = core.on_timeout(discard_timeout.key);
        assert!(
            timeout_eff.iter().all(|e| !matches!(
                e,
                RoomEffect::Send {
                    msg: ServerMessage::GameFrame { .. },
                    ..
                }
            )),
            "non-passable timeout must offload AI off mutex rather than emitting GameFrame synchronously"
        );
        h.ingest(timeout_eff);
        assert_eq!(h.last_view(c1).unwrap().frame_seq, seq_before);

        let fallback_ai = h
            .pending_ai
            .pop()
            .expect("non-passable DiscardPhase timeout must emit RoomEffect::ScheduleAi");
        assert_eq!(fallback_ai.purpose, AiTaskPurpose::TimeoutFallback);
        assert_eq!(fallback_ai.preset, AiPreset::Fast);
        assert_eq!(fallback_ai.min_delay_ms, 0);
        assert!(fallback_ai.key.task_token > discard_timeout.key.task_token);
        assert_eq!(fallback_ai.key.seat, discard_timeout.key.seat);
        assert_eq!(fallback_ai.key.prompt_id, discard_pid);
        assert_eq!(
            fallback_ai.determinizer.viewer_seat(),
            discard_timeout.key.seat
        );

        // Duplicate firing of the expired timeout must now be ignored.
        assert!(core.on_timeout(discard_timeout.key).is_empty());

        // Completing the offloaded TimeoutFallback AI advances the human-controlled seat cleanly!
        let cand = h.decide_ai_spec(&fallback_ai);
        let done_eff = core.on_ai_action_completed(fallback_ai.key, cand);
        assert!(!done_eff.is_empty());
        h.ingest(done_eff);
        assert!(
            h.last_view(c1).unwrap().frame_seq > seq_before,
            "offloaded TimeoutFallback AI must advance frame_seq for human seat"
        );

        // Sub-case B: Human submits valid discard BEFORE offloaded TimeoutFallback AI completes ->
        // late TimeoutFallback AI completion MUST be rejected by task_token!
        let mut core2 = RoomCore::new_deterministic(cfg.clone(), 56);
        let mut h2 = TestHarness::default();

        let (c2, _, _, _) = join_new(&mut core2, "超时测试乙");
        let eff = core2.handle_room_control(
            c2,
            true,
            RoomControl::UpdateSettings {
                settings: RoomSettings {
                    human_turn_timeout_secs: Some(15),
                    ..Default::default()
                },
            },
        );
        h2.ingest(eff);
        let eff = core2.handle_room_control(c2, true, RoomControl::StartMatch);
        h2.ingest(eff);
        complete_human_draft(&mut core2, &mut h2, &[c2]);

        let (discard_timeout2, discard_pid2, selectable2, min_count2) =
            advance_human_to_discard_phase(&mut core2, &mut h2, c2);
        let seq_before2 = h2.last_view(c2).unwrap().frame_seq;

        let timeout_eff2 = core2.on_timeout(discard_timeout2.key);
        h2.ingest(timeout_eff2);
        let stale_fallback_ai = h2
            .pending_ai
            .pop()
            .expect("non-passable DiscardPhase timeout must emit ScheduleAi");
        assert_eq!(stale_fallback_ai.purpose, AiTaskPurpose::TimeoutFallback);

        // Human submits valid discard before the offloaded AI finishes!
        let human_cards = selectable2[..usize::from(min_count2)].to_vec();
        let human_eff = core2.submit_action(
            c2,
            discard_pid2,
            Action::ConfirmCards { cards: human_cards },
        );
        h2.ingest(human_eff);
        let seq_after_human = h2.last_view(c2).unwrap().frame_seq;
        assert!(seq_after_human > seq_before2);

        // Late TimeoutFallback AI result arrives -> MUST be structurally rejected!
        let stale_cand = h2.decide_ai_spec(&stale_fallback_ai);
        let late_eff = core2.on_ai_action_completed(stale_fallback_ai.key, stale_cand);
        assert!(
            late_eff.is_empty(),
            "stale TimeoutFallback AI result must be rejected after human already acted"
        );
        assert_eq!(h2.last_view(c2).unwrap().frame_seq, seq_after_human);

        // Sub-case C: Host switches SetAiManaged(true) while TimeoutFallback AI is in-flight ->
        // TimeoutFallback is superseded by a higher-token AiControlled task and rejected!
        let mut core3 = RoomCore::new_deterministic(cfg, 57);
        let mut h3 = TestHarness::default();

        let (c3, m3, _, _) = join_new(&mut core3, "超时测试丙");
        let eff = core3.handle_room_control(
            c3,
            true,
            RoomControl::UpdateSettings {
                settings: RoomSettings {
                    human_turn_timeout_secs: Some(15),
                    ..Default::default()
                },
            },
        );
        h3.ingest(eff);
        let eff = core3.handle_room_control(c3, true, RoomControl::StartMatch);
        h3.ingest(eff);
        complete_human_draft(&mut core3, &mut h3, &[c3]);

        let (discard_timeout3, _, _, _) = advance_human_to_discard_phase(&mut core3, &mut h3, c3);
        let seq_before3 = h3.last_view(c3).unwrap().frame_seq;

        let eff = core3.on_timeout(discard_timeout3.key);
        h3.ingest(eff);
        let superseded_fallback = h3
            .pending_ai
            .pop()
            .expect("DiscardPhase timeout must emit TimeoutFallback ScheduleAi");
        assert_eq!(superseded_fallback.purpose, AiTaskPurpose::TimeoutFallback);

        // Host enables AI management before TimeoutFallback finishes.
        let eff = core3.handle_room_control(
            c3,
            true,
            RoomControl::SetAiManaged {
                member_id: m3,
                enabled: true,
            },
        );
        h3.ingest(eff);
        let takeover_ai = h3
            .pending_ai
            .pop()
            .expect("SetAiManaged(true) must schedule AiControlled task");
        assert_eq!(takeover_ai.purpose, AiTaskPurpose::AiControlled);
        assert!(takeover_ai.key.task_token > superseded_fallback.key.task_token);

        // Stale TimeoutFallback completes -> rejected!
        let stale_cand3 = h3.decide_ai_spec(&superseded_fallback);
        assert!(
            core3
                .on_ai_action_completed(superseded_fallback.key, stale_cand3)
                .is_empty(),
            "stale TimeoutFallback AI must be rejected after SetAiManaged(true)"
        );
        assert_eq!(h3.last_view(c3).unwrap().frame_seq, seq_before3);

        // Authoritative AiControlled task completes -> advances!
        let takeover_cand = h3.decide_ai_spec(&takeover_ai);
        let eff = core3.on_ai_action_completed(takeover_ai.key, takeover_cand);
        assert!(!eff.is_empty());
        h3.ingest(eff);
        assert!(h3.last_view(c3).unwrap().frame_seq > seq_before3);
    }
}
