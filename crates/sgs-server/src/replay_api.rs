use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, Query, State};
use axum::http::{Response, StatusCode, header};
use sgs_core::{
    ENGINE_VERSION, GameEvent, GameState, RULESET_ID, RecordingSink, Replay, ReplayError,
    SEAT_COUNT, Seat, StepOutcome, ViewerScope, apply_action, project_events, project_god_events,
    project_god_view, project_view, step_until_decision,
};

use crate::AppState;
use crate::protocol::{
    ApiErrorResponse, ReplayErrorCode, ReplayEventIndexEntry, ReplayFrameResponse, ReplayFrameView,
    ReplayGodView, ReplayLoadRequest, ReplayLoadResponse, ReplaySummary, format_state_hash_hex,
};

/// Default maximum number of decoded replays retained in memory (LRU eviction).
pub const DEFAULT_REPLAY_CACHE_CAPACITY: usize = 8;

/// Maximum accepted raw `Replay` JSON payload size (8 MiB).
pub const MAX_REPLAY_JSON_BYTES: usize = 8 * 1024 * 1024;

/// Maximum allowed length for a safe `match_id` path stem.
const MAX_MATCH_ID_LEN: usize = 128;

#[derive(Clone)]
pub(crate) struct ReplayStore {
    replays_dir: PathBuf,
    cache: Arc<Mutex<ReplayLruCache>>,
}

struct CachedFrame {
    state: GameState,
    events: Vec<GameEvent>,
}

struct CachedReplay {
    frames: Vec<CachedFrame>,
}

struct ReplayLruCache {
    capacity: usize,
    next_id: u64,
    entries: VecDeque<(String, Arc<CachedReplay>)>,
}

impl ReplayLruCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            next_id: 1,
            entries: VecDeque::with_capacity(capacity.max(1)),
        }
    }

    fn insert(&mut self, final_hash: u64, cached: CachedReplay) -> String {
        let seq = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let replay_id = format!("r-{seq}-{:08x}", final_hash as u32);

        if self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries
            .push_back((replay_id.clone(), Arc::new(cached)));
        replay_id
    }

    fn get(&mut self, replay_id: &str) -> Option<Arc<CachedReplay>> {
        let pos = self.entries.iter().position(|(id, _)| id == replay_id)?;
        let (id, entry) = self.entries.remove(pos)?;
        let cloned = Arc::clone(&entry);
        self.entries.push_back((id, entry));
        Some(cloned)
    }
}

impl ReplayStore {
    pub fn new(replays_dir: PathBuf, capacity: usize) -> Self {
        Self {
            replays_dir,
            cache: Arc::new(Mutex::new(ReplayLruCache::new(capacity))),
        }
    }
}

type ApiError = (StatusCode, Json<ApiErrorResponse>);

fn api_error(status: StatusCode, code: ReplayErrorCode, reason: impl Into<String>) -> ApiError {
    (
        status,
        Json(ApiErrorResponse {
            code,
            reason: reason.into(),
        }),
    )
}

/// Strict safe filename validation for `match_id`: allows only `[A-Za-z0-9_-]` (1..=128 chars),
/// rejecting `..`, `.`, `/`, `\`, NUL, and any other path or separator characters.
pub(crate) fn validate_safe_match_id(match_id: &str) -> Result<(), ApiError> {
    if match_id.is_empty() || match_id.len() > MAX_MATCH_ID_LEN {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::InvalidMatchId,
            "非法的 match_id 长度",
        ));
    }
    if !match_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::InvalidMatchId,
            "match_id 包含非法字符（仅允许字母、数字、'-' 与 '_'）",
        ));
    }
    Ok(())
}

/// `POST /api/replay/load`
pub(crate) async fn load_replay_handler(
    State(state): State<AppState>,
    body_result: Result<Bytes, BytesRejection>,
) -> Result<Json<ReplayLoadResponse>, ApiError> {
    let bytes = body_result.map_err(|err| {
        if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
            api_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                ReplayErrorCode::PayloadTooLarge,
                "复盘请求体超过大小上限（8 MiB）",
            )
        } else {
            api_error(
                StatusCode::BAD_REQUEST,
                ReplayErrorCode::InvalidRequest,
                format!("无法读取请求体：{err}"),
            )
        }
    })?;

    if bytes.len() > MAX_REPLAY_JSON_BYTES + 1024 {
        return Err(api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ReplayErrorCode::PayloadTooLarge,
            "复盘请求体超过大小上限（8 MiB）",
        ));
    }

    let raw_obj: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&bytes)
        .map_err(|err| {
            api_error(
                StatusCode::BAD_REQUEST,
                ReplayErrorCode::InvalidRequest,
                format!("请求 JSON 格式错误（需传 match_id 或 replay_json）：{err}"),
            )
        })?;
    if raw_obj.len() != 1
        || !(raw_obj.contains_key("match_id") || raw_obj.contains_key("replay_json"))
    {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::InvalidRequest,
            "请求体必须仅包含 match_id 或 replay_json 其中之一",
        ));
    }
    let req: ReplayLoadRequest = serde_json::from_slice(&bytes).map_err(|err| {
        api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::InvalidRequest,
            format!("请求 JSON 格式错误（需传 match_id 或 replay_json）：{err}"),
        )
    })?;

    let (source_match_id, raw_json) = match req {
        ReplayLoadRequest::ByMatchId { match_id } => {
            validate_safe_match_id(&match_id)?;
            let file_path = state.replays.replays_dir.join(format!("{match_id}.json"));
            let content = read_replay_file(file_path).await?;
            (Some(match_id), content)
        }
        ReplayLoadRequest::ByReplayJson { replay_json } => {
            if replay_json.trim().is_empty() {
                return Err(api_error(
                    StatusCode::BAD_REQUEST,
                    ReplayErrorCode::InvalidReplayJson,
                    "replay_json 不能为空",
                ));
            }
            if replay_json.len() > MAX_REPLAY_JSON_BYTES {
                return Err(api_error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    ReplayErrorCode::PayloadTooLarge,
                    "复盘 JSON 超过 8 MiB 上限",
                ));
            }
            (None, replay_json)
        }
    };

    let (cached, mut response, final_hash) = tokio::task::spawn_blocking(move || {
        let replay = Replay::from_json(&raw_json).map_err(|err| {
            api_error(
                StatusCode::BAD_REQUEST,
                ReplayErrorCode::InvalidReplayJson,
                format!("无效的 Replay JSON：{err:?}"),
            )
        })?;
        replay_and_capture_frames(&replay, source_match_id)
    })
    .await
    .map_err(|err| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            ReplayErrorCode::VerificationFailed,
            format!("复盘重放任务异常中止：{err}"),
        )
    })??;

    let replay_id = {
        let mut guard = state.replays.cache.lock().expect("replay cache lock");
        guard.insert(final_hash, cached)
    };
    response.replay_id = replay_id;

    Ok(Json(response))
}

#[derive(Copy, Clone, Debug)]
enum RequestedView {
    God,
    Seat(Seat),
}

fn parse_view_query(raw: Option<&str>) -> Result<RequestedView, ApiError> {
    match raw {
        None | Some("god") => Ok(RequestedView::God),
        Some(other) => {
            if let Some(seat_str) = other.strip_prefix("seat:")
                && let Ok(seat_num) = seat_str.parse::<u8>()
                && seat_num < SEAT_COUNT
            {
                return Ok(RequestedView::Seat(Seat(seat_num)));
            }
            Err(api_error(
                StatusCode::BAD_REQUEST,
                ReplayErrorCode::InvalidViewQuery,
                "view 参数无效（仅支持 god 或 seat:0..7）",
            ))
        }
    }
}

/// `GET /api/replay/{replay_id}/frame/{idx}?view=god|seat:0..7`
pub(crate) async fn get_replay_frame_handler(
    State(state): State<AppState>,
    Path((replay_id, raw_idx)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<ReplayFrameResponse>, ApiError> {
    let view_mode = parse_view_query(query.get("view").map(String::as_str))?;
    let frame_idx: u32 = raw_idx.parse().map_err(|_| {
        api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::FrameOutOfBounds,
            format!("非法的帧号：{raw_idx}"),
        )
    })?;

    let cached = {
        let mut guard = state.replays.cache.lock().expect("replay cache lock");
        guard.get(&replay_id)
    }
    .ok_or_else(|| {
        api_error(
            StatusCode::NOT_FOUND,
            ReplayErrorCode::ReplayNotFound,
            format!("复盘会话不存在或已从缓存淘汰：{replay_id}"),
        )
    })?;

    let total_frames = u32::try_from(cached.frames.len()).unwrap_or(u32::MAX);
    let frame = cached.frames.get(frame_idx as usize).ok_or_else(|| {
        api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::FrameOutOfBounds,
            format!("帧号 {frame_idx} 越界（有效范围 0..{total_frames}）"),
        )
    })?;

    let state_hash = format_state_hash_hex(frame.state.state_hash());
    let (view, events) = match view_mode {
        RequestedView::God => (
            ReplayFrameView::God {
                god_view: Box::new(ReplayGodView::from_core(project_god_view(&frame.state))),
            },
            project_god_events(&frame.events),
        ),
        RequestedView::Seat(seat) => {
            let scope = ViewerScope::Seat(seat);
            (
                ReplayFrameView::Seat {
                    seat,
                    player_view: Box::new(project_view(&frame.state, scope)),
                },
                project_events(&frame.state, scope, &frame.events),
            )
        }
    };

    Ok(Json(ReplayFrameResponse {
        replay_id,
        frame_idx,
        total_frames,
        state_hash,
        view,
        events,
    }))
}

/// `GET /api/replay/{match_id}/download`
pub(crate) async fn download_replay_handler(
    State(state): State<AppState>,
    Path(match_id): Path<String>,
) -> Result<Response<Body>, ApiError> {
    validate_safe_match_id(&match_id)?;
    let file_path = state.replays.replays_dir.join(format!("{match_id}.json"));
    let content = read_replay_file(file_path).await?;

    let disposition = format!("attachment; filename=\"{match_id}.json\"");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CONTENT_DISPOSITION, disposition)
        .body(Body::from(content))
        .map_err(|err| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                ReplayErrorCode::InvalidRequest,
                format!("构造下载响应失败：{err}"),
            )
        })
}

async fn read_replay_file(file_path: PathBuf) -> Result<String, ApiError> {
    tokio::task::spawn_blocking(move || {
        let meta = fs::metadata(&file_path)?;
        if meta.len() > MAX_REPLAY_JSON_BYTES as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "replay file exceeds maximum size",
            ));
        }
        fs::read_to_string(&file_path)
    })
    .await
    .map_err(|err| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            ReplayErrorCode::InvalidRequest,
            format!("读取复盘文件任务失败：{err}"),
        )
    })?
    .map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => api_error(
            StatusCode::NOT_FOUND,
            ReplayErrorCode::ReplayNotFound,
            "未找到对应的复盘档案",
        ),
        io::ErrorKind::InvalidData => api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            ReplayErrorCode::PayloadTooLarge,
            "复盘文件超过 8 MiB 大小限制",
        ),
        _ => api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::InvalidReplayJson,
            format!("读取复盘文件失败：{err}"),
        ),
    })
}

fn verify_checkpoints_at(
    replay: &Replay,
    step_index: u32,
    state: &GameState,
) -> Result<(), ReplayError> {
    for cp in &replay.checkpoint_hashes {
        if cp.step_index == step_index {
            let actual = state.state_hash();
            if actual != cp.state_hash {
                return Err(ReplayError::CheckpointHashMismatch {
                    step_index,
                    expected: cp.state_hash,
                    actual,
                });
            }
        }
    }
    Ok(())
}

/// Deterministically replay a command-sourced `Replay` from `(match_config, initial_seed)`
/// via native `sgs-core`, verifying version, ruleset, every invariant, every checkpoint hash,
/// `draft_picks`, `result`, and `final_state_hash`, while caching every resting frame's
/// `GameState` and raw `GameEvent`s.
fn replay_and_capture_frames(
    replay: &Replay,
    source_match_id: Option<String>,
) -> Result<(CachedReplay, ReplayLoadResponse, u64), ApiError> {
    if replay.engine_version != ENGINE_VERSION {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VersionMismatch,
            format!(
                "引擎版本不匹配：期望 {ENGINE_VERSION}，实际 {}",
                replay.engine_version
            ),
        ));
    }
    if replay.ruleset_id != RULESET_ID {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::RulesetMismatch,
            format!(
                "规则集不匹配：期望 {RULESET_ID}，实际 {}",
                replay.ruleset_id
            ),
        ));
    }

    for cp in &replay.checkpoint_hashes {
        if usize::try_from(cp.step_index).unwrap_or(usize::MAX) > replay.actions.len() {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                ReplayErrorCode::VerificationFailed,
                format!(
                    "检查点步数越界：step_index={} > total_actions={}",
                    cp.step_index,
                    replay.actions.len()
                ),
            ));
        }
    }

    let mut state = GameState::new_match(replay.match_config, replay.initial_seed);
    state.verify_invariants().map_err(|error| {
        api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VerificationFailed,
            format!("初始状态不变量校验失败：{error:?}"),
        )
    })?;
    verify_checkpoints_at(replay, 0, &state).map_err(|err| {
        api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VerificationFailed,
            format!("初始检查点哈希校验失败：{err:?}"),
        )
    })?;

    let mut frames = Vec::with_capacity(replay.actions.len() + 1);
    let mut init_sink = RecordingSink::new();
    let mut next_outcome = step_until_decision(&mut state, &mut init_sink);
    frames.push(CachedFrame {
        state,
        events: init_sink.take_events(),
    });

    for (step_idx, rec) in replay.actions.iter().enumerate() {
        let prompt = match next_outcome {
            StepOutcome::NeedDecision(p) => p,
            StepOutcome::Finished(_) => {
                return Err(api_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    ReplayErrorCode::VerificationFailed,
                    format!("第 {step_idx} 步动作之前对局已提前结束"),
                ));
            }
        };

        if prompt.id != rec.prompt_id {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                ReplayErrorCode::VerificationFailed,
                format!(
                    "第 {step_idx} 步 prompt_id 不匹配：期望 {:?}，实际 {:?}",
                    prompt.id, rec.prompt_id
                ),
            ));
        }
        if prompt.seat != rec.seat {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                ReplayErrorCode::VerificationFailed,
                format!(
                    "第 {step_idx} 步席位不匹配：期望 {:?}，实际 {:?}",
                    prompt.seat, rec.seat
                ),
            ));
        }

        let mut step_sink = RecordingSink::new();
        apply_action(&mut state, rec.action.clone(), &mut step_sink).map_err(|error| {
            api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                ReplayErrorCode::VerificationFailed,
                format!("第 {step_idx} 步动作重放失败：{error:?}"),
            )
        })?;
        state.verify_invariants().map_err(|error| {
            api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                ReplayErrorCode::VerificationFailed,
                format!("第 {} 步状态不变量校验失败：{error:?}", step_idx + 1),
            )
        })?;
        verify_checkpoints_at(replay, (step_idx + 1) as u32, &state).map_err(|err| {
            api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                ReplayErrorCode::VerificationFailed,
                format!("检查点哈希校验失败：{err:?}"),
            )
        })?;

        next_outcome = step_until_decision(&mut state, &mut step_sink);
        frames.push(CachedFrame {
            state,
            events: step_sink.take_events(),
        });
    }

    let actual_result = match next_outcome {
        StepOutcome::Finished(r) => r,
        StepOutcome::NeedDecision(_) => {
            return Err(api_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                ReplayErrorCode::VerificationFailed,
                "动作序列重放完毕后对局仍未结束",
            ));
        }
    };

    state.verify_invariants().map_err(|error| {
        api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VerificationFailed,
            format!("终局状态不变量校验失败：{error:?}"),
        )
    })?;

    if state.draft_picks != replay.draft_picks {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VerificationFailed,
            "选将记录 draft_picks 与确定性重放结果不一致",
        ));
    }
    if actual_result != replay.result {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VerificationFailed,
            format!(
                "终局胜负结果不一致：期望 {:?}，实际 {:?}",
                replay.result, actual_result
            ),
        ));
    }

    let actual_hash = state.state_hash();
    if actual_hash != replay.final_state_hash {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VerificationFailed,
            format!(
                "终局 state_hash 校验失败：期望 {}，实际 {}",
                format_state_hash_hex(replay.final_state_hash),
                format_state_hash_hex(actual_hash)
            ),
        ));
    }

    let events_index = frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| !frame.events.is_empty())
        .map(|(idx, frame)| ReplayEventIndexEntry {
            frame_idx: u32::try_from(idx).unwrap_or(u32::MAX),
            round: frame.state.round,
            turn_count: frame.state.turn_count,
            active_turn_seat: frame.state.active_turn_seat,
            active_phase: frame.state.active_phase,
            events: project_god_events(&frame.events),
        })
        .collect();

    let roles = core::array::from_fn(|i| state.players[i].role);
    let summary = ReplaySummary {
        match_id: source_match_id,
        engine_version: replay.engine_version.clone(),
        ruleset_id: replay.ruleset_id.clone(),
        initial_seed_hex: format_state_hash_hex(replay.initial_seed),
        result: actual_result,
        total_actions: u32::try_from(replay.actions.len()).unwrap_or(u32::MAX),
        total_rounds: state.round,
        total_turns: state.turn_count,
        draft_picks: state.draft_picks,
        roles,
    };

    let response = ReplayLoadResponse {
        replay_id: String::new(),
        summary,
        total_frames: u32::try_from(frames.len()).unwrap_or(u32::MAX),
        hash_verified: true,
        final_state_hash: format_state_hash_hex(actual_hash),
        events_index,
    };

    Ok((CachedReplay { frames }, response, actual_hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_match_id_rejects_traversal_and_accepts_standard_ids() {
        assert!(validate_safe_match_id("match-1-0000000001351403").is_ok());
        assert!(validate_safe_match_id("test_replay_01").is_ok());

        for bad in [
            "",
            ".",
            "..",
            "../secret",
            "a/b",
            "a\\b",
            "match.json",
            "match\0id",
            "match id",
        ] {
            assert!(
                validate_safe_match_id(bad).is_err(),
                "expected `{bad}` to be rejected"
            );
        }
    }
}
