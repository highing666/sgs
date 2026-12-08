use serde::{Deserialize, Serialize};
pub use sgs_ai::AiPreset;
pub(crate) use sgs_core::Action;
pub use sgs_core::PromptId;
use sgs_core::{
    ActiveDecisionView, CardView, GeneralId, GodView, MatchResult, MatchStatus, Phase, PlayerView,
    ProcessingCardView, Role, SEAT_COUNT, Seat, SeatGodView, ViewEvent,
};

pub const PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_ROOM_ID: &str = "default";
pub const MAX_HUMAN_MEMBERS: u8 = 8;

/// Logical room identifier (single active room in v1, extensible to multi-room in v2).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RoomId(pub String);

impl RoomId {
    pub fn default_room() -> Self {
        Self(DEFAULT_ROOM_ID.to_owned())
    }
}

/// Public member identifier within a `Room` (never exposes secret `SessionToken`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct MemberId(pub String);

/// Public drafting coordination state broadcast during `RoomPhase::Drafting`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct DraftingPublicState {
    /// `true` during Stage 1 (`LordPick`); `false` during Stage 2 parallel `OthersPick`.
    pub is_lord_pick: bool,
    /// Revealed Lord `GeneralId` once Stage 1 completes (`None` while Lord is picking).
    pub lord_general: Option<GeneralId>,
    /// Public bitmask of locked seats (bit `s` is set once `Seat(s)` has locked its general pick).
    pub locked_seats: u8,
}

/// Lifecycle phase of a `Room`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum RoomPhase {
    #[default]
    Lobby,
    Drafting,
    Playing,
    Finished,
}

/// Host-configurable high-level `Room` parameters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RoomSettings {
    pub ai_preset: AiPreset,
    /// Maximum AI thinking budget per decision step (ms).
    pub ai_max_think_ms: u32,
    /// Minimum display pacing interval between consecutive AI steps (ms, default 500).
    pub ai_min_step_delay_ms: u32,
    /// Optional per-prompt decision time limit for human players (seconds; `None` = unlimited).
    pub human_turn_timeout_secs: Option<u32>,
}

impl Default for RoomSettings {
    fn default() -> Self {
        Self {
            ai_preset: AiPreset::Standard,
            ai_max_think_ms: 2500,
            ai_min_step_delay_ms: 500,
            human_turn_timeout_secs: None,
        }
    }
}

/// Public view of one human member in the `Room`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RoomMemberView {
    pub member_id: MemberId,
    pub nickname: String,
    pub online: bool,
    pub is_host: bool,
    pub seat: Option<Seat>,
    pub ai_takeover: bool,
}

/// Public snapshot of a `Room` broadcast via `ServerMessage::RoomSnapshot`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RoomPublicState {
    pub room_id: RoomId,
    pub phase: RoomPhase,
    pub host_member_id: Option<MemberId>,
    pub max_humans: u8,
    pub settings: RoomSettings,
    pub members: Vec<RoomMemberView>,
}

/// Structured server error codes for deterministic client handling.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ErrorCode {
    InvalidMessage,
    InvalidNickname,
    NicknameTaken,
    RoomFull,
    MatchInProgress,
    InvalidSessionToken,
    SessionSuperseded,
    NotInRoom,
    NotHost,
    InvalidSettings,
    MemberNotFound,
    MemberNotOffline,
    TargetNotOnline,
    InvalidPasscode,
    NotLocalhost,
    InvalidPhase,
    ConfirmationRequired,
}

/// Host & member room governance actions sent via `ClientMessage::RoomControl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum RoomControl {
    UpdateSettings {
        settings: RoomSettings,
    },
    KickOfflineMember {
        member_id: MemberId,
    },
    TransferHost {
        target_member_id: MemberId,
    },
    TakeoverHost {
        /// `None` uses localhost loopback privilege; `Some(code)` validates the startup one-time passcode.
        passcode: Option<String>,
    },
    LeaveRoom,
    StartMatch,
    SetAiManaged {
        member_id: MemberId,
        enabled: bool,
    },
    ReclaimSeat,
    AbortMatch {
        /// Must be `true` (enforces two-step confirmation before aborting a live match).
        confirmed: bool,
    },
    Rematch,
}

/// Response body for `GET /api/health`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub protocol_version: u32,
}

/// Client -> Server WebSocket message envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ClientMessage {
    Ping {
        seq: u32,
    },
    JoinRoom {
        nickname: String,
        session_token: Option<String>,
    },
    RoomControl {
        control: RoomControl,
    },
    SubmitAction {
        prompt_id: PromptId,
        action: Action,
    },
}

/// Server -> Client WebSocket message envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ServerMessage {
    Welcome {
        protocol_version: u32,
        server_version: String,
        is_loopback: bool,
    },
    SessionAssigned {
        room_id: RoomId,
        member_id: MemberId,
        nickname: String,
        session_token: String,
        reconnected: bool,
    },
    RoomSnapshot {
        room: RoomPublicState,
    },
    GameFrame {
        match_id: String,
        view: Box<PlayerView>,
        events: Vec<ViewEvent>,
        drafting: Option<DraftingPublicState>,
    },
    ReplayReady {
        match_id: String,
        result: MatchResult,
        final_state_hash_hex: String,
        total_actions: u32,
    },
    Pong {
        seq: u32,
    },
    ActionRejected {
        prompt_id: PromptId,
        reason: String,
    },
    Error {
        code: ErrorCode,
        reason: String,
    },
}

// =============================================================================
// Native Replay HTTP API DTOs (M3-5, zero bigint, lossless 64-bit hex hashes)
// =============================================================================

/// Structured error codes returned by `/api/*` HTTP endpoints (always 4xx JSON, never SPA HTML).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ReplayErrorCode {
    NotFound,
    InvalidRequest,
    InvalidMatchId,
    PayloadTooLarge,
    ReplayNotFound,
    InvalidReplayJson,
    VersionMismatch,
    RulesetMismatch,
    VerificationFailed,
    FrameOutOfBounds,
    InvalidViewQuery,
}

/// Structured JSON error envelope returned by `/api/*` endpoints.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ApiErrorResponse {
    pub code: ReplayErrorCode,
    pub reason: String,
}

/// Request body for `POST /api/replay/load`.
/// Accepts a persisted `match_id` in `--replays-dir`, a raw UTF-8 command-sourced `Replay` JSON
/// string (`replay_json`) so JS never parses/re-stringifies 64-bit hashes, or a direct `Replay`
/// JSON object (`replay`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ReplayLoadRequest {
    ByMatchId {
        match_id: String,
    },
    ByReplayJson {
        replay_json: String,
    },
    ByReplay {
        #[cfg_attr(feature = "ts-rs", ts(type = "Record<string, unknown>"))]
        replay: serde_json::Value,
    },
}

/// High-level metadata summary of a verified `Replay`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplaySummary {
    pub match_id: Option<String>,
    pub engine_version: String,
    pub ruleset_id: String,
    /// Deterministic 64-bit initial seed formatted as `0x0123456789abcdef` (lossless in JS).
    pub initial_seed_hex: String,
    pub result: MatchResult,
    pub total_actions: u32,
    pub total_rounds: u16,
    pub total_turns: u16,
    pub draft_picks: [GeneralId; SEAT_COUNT as usize],
    pub roles: [Role; SEAT_COUNT as usize],
}

/// Clickable battle-log index entry linking domain events back to their exact frame index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplayEventIndexEntry {
    pub frame_idx: u32,
    pub round: u16,
    pub turn_count: u16,
    pub active_turn_seat: Seat,
    pub active_phase: Option<Phase>,
    pub events: Vec<ViewEvent>,
}

/// Response body for `POST /api/replay/load`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplayLoadResponse {
    pub replay_id: String,
    pub summary: ReplaySummary,
    pub total_frames: u32,
    pub hash_verified: bool,
    /// Verified 64-bit `final_state_hash` formatted as `0x0123456789abcdef` (lossless in JS).
    pub final_state_hash: String,
    pub events_index: Vec<ReplayEventIndexEntry>,
}

/// Unredacted full-state view DTO for Replay HTTP responses, carrying lossless hex `state_hash`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplayGodView {
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub match_id: u64,
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub frame_seq: u64,
    /// Exact 64-bit `state_hash` formatted as `0x0123456789abcdef` (lossless in JS).
    pub state_hash: String,
    pub turn_count: u16,
    pub round: u16,
    pub status: MatchStatus,
    pub result: Option<MatchResult>,
    pub active_turn_seat: Seat,
    pub active_phase: Option<Phase>,
    pub draw_pile: Vec<CardView>,
    pub discard_pile: Vec<CardView>,
    pub processing_zone: Vec<ProcessingCardView>,
    pub active_decision: Option<ActiveDecisionView>,
    pub seats: [SeatGodView; SEAT_COUNT as usize],
}

impl ReplayGodView {
    pub fn from_core(gv: GodView) -> Self {
        Self {
            match_id: gv.match_id,
            frame_seq: gv.frame_seq,
            state_hash: format_state_hash_hex(gv.state_hash),
            turn_count: gv.turn_count,
            round: gv.round,
            status: gv.status,
            result: gv.result,
            active_turn_seat: gv.active_turn_seat,
            active_phase: gv.active_phase,
            draw_pile: gv.draw_pile,
            discard_pile: gv.discard_pile,
            processing_zone: gv.processing_zone,
            active_decision: gv.active_decision,
            seats: gv.seats,
        }
    }
}

/// Discriminated view payload inside `ReplayFrameResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "view_mode")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ReplayFrameView {
    God {
        god_view: Box<ReplayGodView>,
    },
    Seat {
        seat: Seat,
        player_view: Box<PlayerView>,
    },
}

/// Response body for `GET /api/replay/{replay_id}/frame/{idx}?view=god|seat:0..7`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplayFrameResponse {
    pub replay_id: String,
    pub frame_idx: u32,
    pub total_frames: u32,
    /// Exact 64-bit `state_hash` for this frame formatted as `0x0123456789abcdef`.
    pub state_hash: String,
    pub view: ReplayFrameView,
    pub events: Vec<ViewEvent>,
}

/// Format any 64-bit deterministic hash / seed as canonical lowercase `0x`-prefixed 16-hex-digit string.
pub fn format_state_hash_hex(value: u64) -> String {
    format!("0x{value:016x}")
}

#[cfg(feature = "ts-rs")]
pub fn render_protocol_ts() -> String {
    use ts_rs::TS;

    let mut declarations = sgs_core::protocol::ts_declarations();
    declarations.extend([
        HealthResponse::decl(),
        RoomId::decl(),
        MemberId::decl(),
        AiPreset::decl(),
        DraftingPublicState::decl(),
        RoomPhase::decl(),
        RoomSettings::decl(),
        RoomMemberView::decl(),
        RoomPublicState::decl(),
        ErrorCode::decl(),
        RoomControl::decl(),
        ClientMessage::decl(),
        ServerMessage::decl(),
        ReplayErrorCode::decl(),
        ApiErrorResponse::decl(),
        ReplayLoadRequest::decl(),
        ReplaySummary::decl(),
        ReplayEventIndexEntry::decl(),
        ReplayLoadResponse::decl(),
        ReplayGodView::decl(),
        ReplayFrameView::decl(),
        ReplayFrameResponse::decl(),
    ]);

    let rendered: Vec<String> = declarations
        .into_iter()
        .map(|decl| {
            let trimmed = decl.trim();
            if trimmed.starts_with("export ") {
                trimmed.to_owned()
            } else {
                format!("export {trimmed}")
            }
        })
        .collect();

    format!(
        "// This file was generated by `make gen-ts` via ts-rs. Do not edit manually.\n\n{}\n",
        rendered.join("\n\n")
    )
}

#[cfg(feature = "ts-rs")]
pub fn render_generals_ts() -> String {
    use std::fmt::Write;

    let mut out = String::from(concat!(
        "// This file was generated by `make gen-ts` from `sgs_core::GENERALS`. Do not edit manually.\n\n",
        "import type { Gender, GeneralId, Kingdom, SkillId } from \"./protocol\";\n\n",
        "export interface GeneralCatalogEntry {\n",
        "  readonly id: GeneralId;\n",
        "  readonly code: string;\n",
        "  readonly kingdom: Kingdom;\n",
        "  readonly gender: Gender;\n",
        "  readonly max_hp: number;\n",
        "  readonly is_lord_general: boolean;\n",
        "  readonly skills: readonly SkillId[];\n",
        "}\n\n",
        "export const GENERAL_CATALOG = [\n",
    ));

    for def in sgs_core::GENERALS {
        let kingdom = serde_json::to_string(&def.kingdom).expect("serialize Kingdom");
        let gender = serde_json::to_string(&def.gender).expect("serialize Gender");
        let skills: Vec<String> = def
            .skills
            .iter()
            .map(|sid| serde_json::to_string(sid).expect("serialize SkillId"))
            .collect();
        let _ = writeln!(out, "  {{");
        let _ = writeln!(out, "    id: {},", def.id.0);
        let _ = writeln!(out, "    code: \"{}\",", def.code);
        let _ = writeln!(out, "    kingdom: {kingdom},");
        let _ = writeln!(out, "    gender: {gender},");
        let _ = writeln!(out, "    max_hp: {},", def.max_hp);
        let _ = writeln!(out, "    is_lord_general: {},", def.is_lord_general);
        let _ = writeln!(out, "    skills: [{}],", skills.join(", "));
        let _ = writeln!(out, "  }},");
    }

    out.push_str(
        "] as const satisfies readonly GeneralCatalogEntry[];\n\n\
         export type GeneralCode = (typeof GENERAL_CATALOG)[number][\"code\"];\n",
    );
    out
}

#[cfg(test)]
mod room_settings_tests {
    use super::*;

    #[test]
    fn default_room_settings_match_m4_standard_think_budget() {
        let defaults = RoomSettings::default();
        assert_eq!(defaults.ai_preset, AiPreset::Standard);
        assert_eq!(defaults.ai_max_think_ms, 2500);
        assert_eq!(
            u64::from(defaults.ai_max_think_ms),
            AiPreset::Standard.default_time_cap_ms()
        );
        assert_eq!(defaults.ai_min_step_delay_ms, 500);
        assert_eq!(defaults.human_turn_timeout_secs, None);
    }
}

#[cfg(all(test, feature = "ts-rs"))]
mod ts_export_tests {
    use super::*;

    #[test]
    fn renders_all_protocol_types_as_exported_typescript_without_bigint() {
        let ts = render_protocol_ts();
        for expected in [
            "export type Seat =",
            "export type Role =",
            "export type PromptId = number;",
            "export type HiddenHandSlot =",
            "export type PlayerView =",
            "export type GodView =",
            "export type Prompt =",
            "export type PromptKind =",
            "export type EquipZoneCardView =",
            "export type SkillWireKind =",
            "export type SkillCardCountRule =",
            "export type RangeBypassRule =",
            "export type CardTargetCapOverride =",
            "export type SkillOptionHint =",
            "export type UsableSkillHint =",
            "export type RespondReason =",
            "export type RespondSkillHint =",
            "export type PromptOptionKey =",
            "export type Action =",
            "export type GameEvent =",
            "export type ViewEvent =",
            "export type HealthResponse =",
            "export type RoomId =",
            "export type MemberId =",
            "export type AiPreset =",
            "export type DraftingPublicState =",
            "export type RoomPhase =",
            "export type RoomSettings =",
            "export type RoomMemberView =",
            "export type RoomPublicState =",
            "export type ErrorCode =",
            "export type RoomControl =",
            "export type ClientMessage =",
            "export type ServerMessage =",
            "\"StartMatch\"",
            "\"SetAiManaged\"",
            "\"ReclaimSeat\"",
            "\"AbortMatch\"",
            "\"Rematch\"",
            "\"GameFrame\"",
            "\"ReplayReady\"",
            "export type ReplayErrorCode =",
            "export type ApiErrorResponse =",
            "export type ReplayLoadRequest =",
            "export type ReplaySummary =",
            "export type ReplayEventIndexEntry =",
            "export type ReplayLoadResponse =",
            "export type ReplayGodView =",
            "export type ReplayFrameView =",
            "export type ReplayFrameResponse =",
        ] {
            assert!(ts.contains(expected), "missing `{expected}`:\n{ts}");
        }
        for prompt_variant in [
            "\"DraftLord\"",
            "\"DraftOther\"",
            "\"PlayPhase\"",
            "\"RespondCard\"",
            "\"ChooseZoneCard\"",
            "\"GuanxingArrange\"",
            "\"DistributeCards\"",
            "\"SelectCards\"",
            "\"SelectTargets\"",
            "\"ChooseTriggerSkill\"",
            "\"ChooseOption\"",
        ] {
            assert!(
                ts.contains(prompt_variant),
                "missing PromptKind variant `{prompt_variant}`"
            );
        }
        assert!(
            !ts.contains("bigint"),
            "JSON wire protocol should not emit bigint:\n{ts}"
        );
        assert!(
            !ts.contains("Hook"),
            "production TypeScript protocol must not expose test-only Hook* variants:\n{ts}"
        );
        assert!(
            ts.contains("match_id: number"),
            "PlayerView/GodView must expose match_id: number:\n{ts}"
        );
        assert!(
            ts.contains("hand_cards_banned: boolean") && ts.contains("max_hand_size: number"),
            "SeatPublicView must expose hand_cards_banned and max_hand_size:\n{ts}"
        );
    }

    #[test]
    fn generated_protocol_ts_has_no_drift() {
        let expected = render_protocol_ts();
        let committed = include_str!("../../../web/src/generated/protocol.ts");
        assert_eq!(
            committed, expected,
            "web/src/generated/protocol.ts is out of sync with Rust ts-rs types; run `make gen-ts`"
        );
    }

    #[test]
    fn generated_generals_ts_has_no_drift() {
        let expected = render_generals_ts();
        assert!(
            !expected.contains("Hook"),
            "generated generals catalog must not expose test-only Hook* variants"
        );
        assert!(
            expected.contains("export const GENERAL_CATALOG ="),
            "generated generals catalog must export GENERAL_CATALOG"
        );
        let committed = include_str!("../../../web/src/generated/generals.ts");
        assert_eq!(
            committed, expected,
            "web/src/generated/generals.ts is out of sync with `sgs_core::GENERALS`; run `make gen-ts`"
        );
    }

    /// Guards against exporting dead `pub` wire-protocol `*Reason` enum variants
    /// (invisible to rustc's `dead_code` lint) to `web/src/generated/protocol.ts`.
    #[test]
    fn every_protocol_reason_variant_is_constructed_in_engine() {
        use std::fs;
        use std::path::{Path, PathBuf};

        fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).expect("read src dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    collect_rs_files(&path, out);
                } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }

        let core_src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sgs-core/src");
        let proto_path = core_src_dir.join("protocol.rs");
        let proto_src = fs::read_to_string(&proto_path).expect("read protocol.rs");

        let mut files = Vec::new();
        collect_rs_files(&core_src_dir, &mut files);
        let mut engine_src = String::new();
        for path in files {
            if path == proto_path {
                continue;
            }
            let text = fs::read_to_string(&path).expect("read rs file");
            let non_test = text.split("#[cfg(test)]").next().unwrap_or(&text);
            engine_src.push_str(non_test);
            engine_src.push('\n');
        }

        let mut dead_variants = Vec::new();
        for enum_name in [
            "RespondReason",
            "ChooseZoneReason",
            "SelectCardsReason",
            "SelectTargetsReason",
            "ChooseOptionReason",
            "PromptOptionKey",
        ] {
            let header = format!("pub enum {enum_name} {{");
            let after = proto_src
                .split_once(&header)
                .unwrap_or_else(|| panic!("missing `{header}` in protocol.rs"))
                .1;
            let body = after
                .split_once('}')
                .unwrap_or_else(|| panic!("unterminated `{header}` in protocol.rs"))
                .0;

            let mut variant_count = 0usize;
            for raw_line in body.lines() {
                let line = raw_line.trim();
                if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                    continue;
                }
                let variant = line.trim_end_matches(',').trim();
                if variant.is_empty() {
                    continue;
                }
                variant_count += 1;
                let qualified = format!("{enum_name}::{variant}");
                if !engine_src.contains(&qualified) {
                    dead_variants.push(qualified);
                }
            }
            assert!(variant_count > 0, "parsed 0 variants for {enum_name}");
        }

        assert!(
            dead_variants.is_empty(),
            "unused wire-protocol *Reason enum variants found in crates/sgs-core/src/protocol.rs \
             (remove dead variants and re-run `make gen-ts`): {dead_variants:?}"
        );
    }
}
