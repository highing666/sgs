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
    GameEvent, GameState, Replay, ReplayError, SEAT_COUNT, Seat, ViewerScope, project_events,
    project_god_events, project_god_view, project_view,
};

use crate::AppState;
use crate::protocol::{
    ApiErrorResponse, ReplayErrorCode, ReplayEventIndexEntry, ReplayFrameResponse, ReplayFrameView,
    ReplayGodView, ReplayLoadResponse, ReplaySummary, format_state_hash_hex,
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

    let mut raw_obj: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&bytes)
        .map_err(|err| {
            api_error(
                StatusCode::BAD_REQUEST,
                ReplayErrorCode::InvalidRequest,
                format!("请求 JSON 格式错误（需传 match_id、replay_json 或 replay）：{err}"),
            )
        })?;
    if raw_obj.len() != 1 {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::InvalidRequest,
            "请求体必须仅包含 match_id、replay_json 或 replay 其中之一",
        ));
    }

    enum ReplayInput {
        RawJson {
            source_match_id: Option<String>,
            raw_json: String,
        },
        DirectObject(serde_json::Value),
    }

    let input = if let Some(val) = raw_obj.remove("match_id") {
        let match_id = val.as_str().map(str::to_owned).ok_or_else(|| {
            api_error(
                StatusCode::BAD_REQUEST,
                ReplayErrorCode::InvalidRequest,
                "match_id 必须为字符串",
            )
        })?;
        validate_safe_match_id(&match_id)?;
        let file_path = state.replays.replays_dir.join(format!("{match_id}.json"));
        let content = read_replay_file(file_path).await?;
        ReplayInput::RawJson {
            source_match_id: Some(match_id),
            raw_json: content,
        }
    } else if let Some(val) = raw_obj.remove("replay_json") {
        let replay_json = val.as_str().map(str::to_owned).ok_or_else(|| {
            api_error(
                StatusCode::BAD_REQUEST,
                ReplayErrorCode::InvalidRequest,
                "replay_json 必须为字符串",
            )
        })?;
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
        ReplayInput::RawJson {
            source_match_id: None,
            raw_json: replay_json,
        }
    } else if let Some(val) = raw_obj.remove("replay") {
        if !val.is_object() {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                ReplayErrorCode::InvalidReplayJson,
                "replay 必须为合法的 Replay JSON 对象",
            ));
        }
        ReplayInput::DirectObject(val)
    } else {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            ReplayErrorCode::InvalidRequest,
            "请求体必须仅包含 match_id、replay_json 或 replay 其中之一",
        ));
    };

    let (cached, mut response, final_hash) = tokio::task::spawn_blocking(move || {
        let (source_match_id, replay) = match input {
            ReplayInput::RawJson {
                source_match_id,
                raw_json,
            } => {
                let replay = Replay::from_json(&raw_json).map_err(|err| {
                    api_error(
                        StatusCode::BAD_REQUEST,
                        ReplayErrorCode::InvalidReplayJson,
                        format!("无效的 Replay JSON：{err:?}"),
                    )
                })?;
                (source_match_id, replay)
            }
            ReplayInput::DirectObject(val) => {
                let replay: Replay = serde_json::from_value(val).map_err(|err| {
                    api_error(
                        StatusCode::BAD_REQUEST,
                        ReplayErrorCode::InvalidReplayJson,
                        format!("无效的 Replay JSON 对象：{err}"),
                    )
                })?;
                (None, replay)
            }
        };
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

fn map_replay_error(err: ReplayError) -> ApiError {
    match err {
        ReplayError::VersionMismatch { expected, actual } => api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VersionMismatch,
            format!("引擎版本不匹配：期望 {expected}，实际 {actual}"),
        ),
        ReplayError::RulesetMismatch { expected, actual } => api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::RulesetMismatch,
            format!("规则集不匹配：期望 {expected}，实际 {actual}"),
        ),
        ReplayError::HashMismatch { expected, actual } => api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VerificationFailed,
            format!(
                "终局 state_hash 校验失败：期望 {}，实际 {}",
                format_state_hash_hex(expected),
                format_state_hash_hex(actual)
            ),
        ),
        other => api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            ReplayErrorCode::VerificationFailed,
            format!("确定性重放校验失败：{other:?}"),
        ),
    }
}

/// Deterministically replay a command-sourced `Replay` from `(match_config, initial_seed)`
/// via `sgs_core::Replay::verify_and_replay_with_observer`, verifying version, ruleset,
/// invariants, checkpoint hashes, `draft_picks`, `result`, and `final_state_hash`, while
/// caching every resting frame's `GameState` and raw `GameEvent`s.
fn replay_and_capture_frames(
    replay: &Replay,
    source_match_id: Option<String>,
) -> Result<(CachedReplay, ReplayLoadResponse, u64), ApiError> {
    let mut frames = Vec::with_capacity(replay.actions.len() + 1);
    let trace = replay
        .verify_and_replay_with_observer(|_idx, state, events| {
            frames.push(CachedFrame {
                state: *state,
                events,
            });
        })
        .map_err(map_replay_error)?;

    let final_state = &frames
        .last()
        .expect("verified replay always produces at least one frame")
        .state;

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

    let roles = core::array::from_fn(|i| final_state.players[i].role);
    let summary = ReplaySummary {
        match_id: source_match_id,
        engine_version: replay.engine_version.clone(),
        ruleset_id: replay.ruleset_id.clone(),
        initial_seed_hex: format_state_hash_hex(replay.initial_seed),
        result: trace.result,
        total_actions: u32::try_from(replay.actions.len()).unwrap_or(u32::MAX),
        total_rounds: final_state.round,
        total_turns: final_state.turn_count,
        draft_picks: trace.draft_picks,
        roles,
    };

    let response = ReplayLoadResponse {
        replay_id: String::new(),
        summary,
        total_frames: u32::try_from(frames.len()).unwrap_or(u32::MAX),
        hash_verified: true,
        final_state_hash: format_state_hash_hex(trace.final_state_hash),
        events_index,
    };

    Ok((CachedReplay { frames }, response, trace.final_state_hash))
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
