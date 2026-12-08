use std::fs;
use std::path::Path;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use sgs_ai::{AiEngineMode, AiPreset, AiSeat, SearchBudget};
use sgs_core::{
    GameState, MatchConfig, MatchStatus, RecordingSink, Replay, ReplayRecorder, SEAT_COUNT, Seat,
    SeatDeterminizer, SpecialPileKind, StepOutcome, ViewEvent, ViewerScope, Zone, apply_action,
    project_events, project_view, step_until_decision, verify_zero_leakage_with_events,
};
use sgs_server::protocol::{
    ApiErrorResponse, ReplayErrorCode, ReplayFrameResponse, ReplayFrameView, ReplayLoadRequest,
    ReplayLoadResponse,
};
use sgs_server::{ServerConfig, build_router};
use tempfile::TempDir;
use tower::ServiceExt;

/// Deterministically play a full 8-player stateful `AiSeat` match in memory and produce a valid `Replay`.
fn generate_valid_replay(seed: u64) -> Replay {
    let config = MatchConfig::standard_eight_player();
    let mut state = GameState::new_match(config, seed);
    let mut recorder = ReplayRecorder::new(config, seed, Some(50));
    let mut sink = RecordingSink::new();
    let mut ai_seats: [AiSeat; SEAT_COUNT as usize] = core::array::from_fn(|s| {
        AiSeat::new(Seat(s as u8), AiPreset::Fast).with_engine_mode(AiEngineMode::HeuristicOnly)
    });
    let budget = SearchBudget::default_for_preset(AiPreset::Fast);

    let feed_events = |state: &GameState,
                       sink: &mut RecordingSink,
                       ai_seats: &mut [AiSeat; SEAT_COUNT as usize]| {
        let raw = sink.events();
        if !raw.is_empty() {
            for s in 0..SEAT_COUNT {
                let projected = project_events(state, ViewerScope::Seat(Seat(s)), raw);
                for ev in &projected {
                    ai_seats[usize::from(s)].observe(ev);
                }
            }
            sink.clear();
        }
    };

    let result = loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::Finished(res) => {
                feed_events(&state, &mut sink, &mut ai_seats);
                break res;
            }
            StepOutcome::NeedDecision(prompt) => {
                feed_events(&state, &mut sink, &mut ai_seats);
                let view = project_view(&state, ViewerScope::Seat(prompt.seat));
                let determinizer = SeatDeterminizer::from_state(&state, prompt.seat);
                let step_seed = seed ^ prompt.id.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                let action = ai_seats[prompt.seat.index()].decide(
                    &view,
                    Some(determinizer),
                    budget,
                    step_seed,
                );
                apply_action(&mut state, action.clone(), &mut sink).expect("ai action valid");
                feed_events(&state, &mut sink, &mut ai_seats);
                recorder.record_action(&prompt, &action, &state);
            }
        }
    };

    recorder.finish(&state, result)
}

fn persist_replay(dir: &Path, match_id: &str, replay: &Replay) -> String {
    let json = replay.to_json().expect("serialize replay");
    fs::write(dir.join(format!("{match_id}.json")), &json).expect("write replay json");
    json
}

#[tokio::test]
async fn load_by_match_id_download_bit_exact_and_upload_raw_json_roundtrip() {
    let dir = TempDir::new().unwrap();
    let replay = generate_valid_replay(2026_0501);
    let match_id = "match-1-0000000001351401";
    let expected_raw_json = persist_replay(dir.path(), match_id, &replay);
    let expected_hash_hex = format!("0x{:016x}", replay.final_state_hash);

    let app = build_router(ServerConfig {
        replays_dir: dir.path().to_path_buf(),
        ..Default::default()
    });

    // 1. POST /api/replay/load by match_id
    let load_body = serde_json::to_vec(&ReplayLoadRequest::ByMatchId {
        match_id: match_id.to_owned(),
    })
    .unwrap();
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(load_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let loaded: ReplayLoadResponse = serde_json::from_slice(&body).unwrap();
    assert!(loaded.hash_verified);
    assert_eq!(loaded.final_state_hash, expected_hash_hex);
    assert_eq!(loaded.total_frames as usize, replay.actions.len() + 1);
    assert_eq!(loaded.summary.match_id.as_deref(), Some(match_id));
    assert_eq!(loaded.summary.result, replay.result);
    assert_eq!(loaded.summary.draft_picks, replay.draft_picks);
    assert!(!loaded.events_index.is_empty());

    // 2. GET /api/replay/{match_id}/download returns bit-exact JSON with Content-Disposition: attachment
    let dl_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/replay/{match_id}/download"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_resp.status(), StatusCode::OK);
    let cd = dl_resp
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        cd.contains("attachment") && cd.contains(&format!("{match_id}.json")),
        "unexpected Content-Disposition: {cd}"
    );
    let dl_bytes = dl_resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(dl_bytes.as_ref(), expected_raw_json.as_bytes());

    // 3. POST /api/replay/load via raw replay_json upload reproduces bit-exact hash & frame count
    let upload_body = serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
        replay_json: String::from_utf8(dl_bytes.to_vec()).unwrap(),
    })
    .unwrap();
    let up_resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(upload_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(up_resp.status(), StatusCode::OK);
    let up_body = up_resp.into_body().collect().await.unwrap().to_bytes();
    let uploaded: ReplayLoadResponse = serde_json::from_slice(&up_body).unwrap();
    assert!(uploaded.hash_verified);
    assert_eq!(uploaded.final_state_hash, expected_hash_hex);
    assert_eq!(uploaded.total_frames, loaded.total_frames);
    assert_eq!(uploaded.summary.match_id, None);
    assert_eq!(uploaded.summary.draft_picks, replay.draft_picks);
}

fn is_hidden_zone(zone: Zone) -> bool {
    match zone {
        Zone::DrawPile | Zone::Hand(_) => true,
        Zone::SpecialPile(_, SpecialPileKind::Qianxun) => true,
        Zone::DiscardPile
        | Zone::ProcessingZone
        | Zone::EquipmentZone(_, _)
        | Zone::JudgeZone(_)
        | Zone::SpecialPile(_, SpecialPileKind::PublicPile) => false,
    }
}

fn touches_viewer_private_zone(zone: Zone, viewer: Seat) -> bool {
    matches!(
        zone,
        Zone::Hand(s) | Zone::SpecialPile(s, SpecialPileKind::Qianxun) if s == viewer
    )
}

#[tokio::test]
async fn god_view_and_all_eight_single_seat_frames_enforce_zero_leakage() {
    let dir = TempDir::new().unwrap();
    let replay = generate_valid_replay(2026_0502);
    let raw_json = replay.to_json().unwrap();
    let expected_final_hash = format!("0x{:016x}", replay.final_state_hash);

    // Independently replay in sgs-core to collect ground-truth states & events per frame.
    let mut ref_state = GameState::new_match(replay.match_config, replay.initial_seed);
    let mut ref_frames = Vec::with_capacity(replay.actions.len() + 1);
    let mut init_sink = RecordingSink::new();
    let _ = step_until_decision(&mut ref_state, &mut init_sink);
    ref_frames.push((ref_state, init_sink.take_events()));
    for rec in &replay.actions {
        let mut step_sink = RecordingSink::new();
        apply_action(&mut ref_state, rec.action.clone(), &mut step_sink).unwrap();
        let _ = step_until_decision(&mut ref_state, &mut step_sink);
        let evs = step_sink.take_events();
        verify_zero_leakage_with_events(&ref_state, &evs).expect("core zero leakage");
        ref_frames.push((ref_state, evs));
    }

    let app = build_router(ServerConfig {
        replays_dir: dir.path().to_path_buf(),
        ..Default::default()
    });

    let load_body = serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
        replay_json: raw_json,
    })
    .unwrap();
    let load_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(load_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(load_resp.status(), StatusCode::OK);
    let loaded: ReplayLoadResponse =
        serde_json::from_slice(&load_resp.into_body().collect().await.unwrap().to_bytes()).unwrap();

    // Pick representative frames: initial (0), first Playing (8), mid-game, a dead-seat pre-finish frame if any, and final.
    let mut sample_indices = vec![0usize, 8.min(ref_frames.len() - 1), ref_frames.len() / 2];
    if let Some(dead_idx) = ref_frames.iter().position(|(st, _)| {
        st.status == MatchStatus::Playing && st.players.iter().any(|p| !p.alive)
    }) {
        sample_indices.push(dead_idx);
    }
    sample_indices.push(ref_frames.len() - 1);
    sample_indices.sort_unstable();
    sample_indices.dedup();

    for &idx in &sample_indices {
        let (expected_state, expected_raw_events) = &ref_frames[idx];
        let expected_hash_hex = format!("0x{:016x}", expected_state.state_hash());

        // God view frame check
        let god_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/replay/{}/frame/{idx}?view=god",
                        loaded.replay_id
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(god_resp.status(), StatusCode::OK);
        let god_frame: ReplayFrameResponse =
            serde_json::from_slice(&god_resp.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(god_frame.frame_idx as usize, idx);
        assert_eq!(god_frame.state_hash, expected_hash_hex);
        match &god_frame.view {
            ReplayFrameView::God { god_view } => {
                assert_eq!(god_view.state_hash, expected_hash_hex);
                for s in 0..usize::from(SEAT_COUNT) {
                    assert_eq!(god_view.seats[s].role, expected_state.players[s].role);
                    assert_eq!(
                        god_view.seats[s].hand.len(),
                        expected_state.zones.hand(Seat(s as u8)).len()
                    );
                }
            }
            ReplayFrameView::Seat { .. } => panic!("expected God view"),
        }

        if idx == ref_frames.len() - 1 {
            assert_eq!(god_frame.state_hash, expected_final_hash);
        }

        // All 8 single-seat views with strict zero-leakage & exact projection checks
        for s in 0..SEAT_COUNT {
            let seat = Seat(s);
            let seat_resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!(
                            "/api/replay/{}/frame/{idx}?view=seat:{s}",
                            loaded.replay_id
                        ))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(seat_resp.status(), StatusCode::OK);
            let seat_frame: ReplayFrameResponse =
                serde_json::from_slice(&seat_resp.into_body().collect().await.unwrap().to_bytes())
                    .unwrap();
            assert_eq!(seat_frame.state_hash, expected_hash_hex);

            let expected_pv = project_view(expected_state, ViewerScope::Seat(seat));
            let expected_evs =
                project_events(expected_state, ViewerScope::Seat(seat), expected_raw_events);
            assert_eq!(seat_frame.events, expected_evs);

            match &seat_frame.view {
                ReplayFrameView::Seat {
                    seat: resp_seat,
                    player_view,
                } => {
                    assert_eq!(*resp_seat, seat);
                    assert_eq!(player_view.as_ref(), &expected_pv);

                    // Independent zero-leakage assertions on wire DTO
                    let viewer_alive = expected_state.players[seat.index()].alive;
                    if player_view.status != MatchStatus::Finished {
                        if !viewer_alive {
                            assert!(player_view.my_hand.is_empty());
                            assert!(player_view.my_prompt.is_none());
                        }
                        for other in 0..SEAT_COUNT {
                            let other_seat = Seat(other);
                            if other_seat != seat
                                && other_seat != Seat::LORD
                                && expected_state.players[other_seat.index()].alive
                            {
                                assert_eq!(
                                    player_view.seats[other_seat.index()].role,
                                    None,
                                    "leaked hidden role of seat {other} to seat {s} at frame {idx}"
                                );
                            }
                        }
                        for ev in &seat_frame.events {
                            if let ViewEvent::CardsMoved {
                                cards, from, to, ..
                            } = ev
                            {
                                let both_hidden = is_hidden_zone(*from) && is_hidden_zone(*to);
                                let may_see = viewer_alive
                                    && (touches_viewer_private_zone(*from, seat)
                                        || touches_viewer_private_zone(*to, seat));
                                if both_hidden && !may_see {
                                    assert!(
                                        cards.is_none(),
                                        "leaked hidden CardsMoved cards to seat {s} at frame {idx}"
                                    );
                                }
                            }
                        }
                    }
                }
                ReplayFrameView::God { .. } => panic!("expected Seat view"),
            }
        }
    }
}

#[tokio::test]
async fn rejects_tampered_hash_version_ruleset_mismatch_and_invalid_json_with_4xx() {
    let dir = TempDir::new().unwrap();
    let base_replay = generate_valid_replay(2026_0503);
    let app = build_router(ServerConfig {
        replays_dir: dir.path().to_path_buf(),
        ..Default::default()
    });

    // 1. Tampered final_state_hash
    let mut bad_hash = base_replay.clone();
    bad_hash.final_state_hash ^= 0xDEAD_BEEF_CAFE_BABE;
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
                        replay_json: bad_hash.to_json().unwrap(),
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(resp.status().is_client_error(), "status={}", resp.status());
    let err: ApiErrorResponse =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(err.code, ReplayErrorCode::VerificationFailed);

    // 2. Tampered checkpoint hash (if checkpoints exist)
    if !base_replay.checkpoint_hashes.is_empty() {
        let mut bad_cp = base_replay.clone();
        bad_cp.checkpoint_hashes[0].state_hash ^= 1;
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/replay/load")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
                            replay_json: bad_cp.to_json().unwrap(),
                        })
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.status().is_client_error());
        let err: ApiErrorResponse =
            serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(err.code, ReplayErrorCode::VerificationFailed);
    }

    // 3. Engine version mismatch
    let mut bad_ver = base_replay.clone();
    bad_ver.engine_version = "99.99.99-tampered".to_owned();
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
                        replay_json: bad_ver.to_json().unwrap(),
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(resp.status().is_client_error());
    let err: ApiErrorResponse =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(err.code, ReplayErrorCode::VersionMismatch);

    // 4. Ruleset mismatch
    let mut bad_rules = base_replay;
    bad_rules.ruleset_id = "custom-homebrew-v99".to_owned();
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
                        replay_json: bad_rules.to_json().unwrap(),
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(resp.status().is_client_error());
    let err: ApiErrorResponse =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(err.code, ReplayErrorCode::RulesetMismatch);

    // 5. Malformed Replay JSON string
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
                        replay_json: "{not valid replay json".to_owned(),
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let err: ApiErrorResponse =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(err.code, ReplayErrorCode::InvalidReplayJson);

    // 6. Empty / invalid request envelope
    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let err: ApiErrorResponse =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(err.code, ReplayErrorCode::InvalidRequest);
}

#[tokio::test]
async fn rejects_path_traversal_unknown_replay_oob_frame_and_bad_view_never_spa_fallback() {
    let parent = TempDir::new().unwrap();
    let replays_dir = parent.path().join("replays");
    let web_dir = parent.path().join("web");
    fs::create_dir_all(&replays_dir).unwrap();
    fs::create_dir_all(&web_dir).unwrap();
    fs::write(
        web_dir.join("index.html"),
        "<!doctype html><title>SPA</title>",
    )
    .unwrap();
    fs::write(parent.path().join("secret.json"), "{\"secret\":true}").unwrap();

    let replay = generate_valid_replay(2026_0504);
    let match_id = "match-safe-1";
    persist_replay(&replays_dir, match_id, &replay);

    let app = build_router(ServerConfig {
        web_dir: Some(web_dir),
        replays_dir,
        ..Default::default()
    });

    // Load a valid replay first so we can test frame OOB & bad view query against a live replay_id.
    let load_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&ReplayLoadRequest::ByMatchId {
                        match_id: match_id.to_owned(),
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(load_resp.status(), StatusCode::OK);
    let loaded: ReplayLoadResponse =
        serde_json::from_slice(&load_resp.into_body().collect().await.unwrap().to_bytes()).unwrap();

    // 1. Path traversal in POST /api/replay/load
    for bad_id in ["../secret", "..\\secret", "a/b", "secret.json", "bad\0id"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/replay/load")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&ReplayLoadRequest::ByMatchId {
                            match_id: bad_id.to_owned(),
                        })
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "bad_id={bad_id}");
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&body);
        assert!(!text.contains("SPA"), "must never fall back to SPA HTML");
        assert!(
            !text.contains("secret\":true"),
            "must never leak parent file"
        );
        let err: ApiErrorResponse = serde_json::from_slice(&body).unwrap();
        assert_eq!(err.code, ReplayErrorCode::InvalidMatchId);
    }

    // 2. Path traversal in GET /api/replay/{match_id}/download (including URL-encoded traversal)
    for bad_uri in [
        "/api/replay/..%2Fsecret/download",
        "/api/replay/secret.json/download",
        "/api/replay/../secret/download",
    ] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(bad_uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(resp.status().is_client_error(), "uri={bad_uri}");
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&body);
        assert!(!text.contains("SPA"), "uri={bad_uri} fell through to SPA");
        assert!(!text.contains("secret\":true"));
        let _: ApiErrorResponse = serde_json::from_slice(&body).unwrap_or_else(|e| {
            panic!("expected JSON ApiErrorResponse for {bad_uri}: {e} ({text})")
        });
    }

    // 3. Unknown replay_id -> 404 JSON
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/replay/nonexistent-id/frame/0?view=god")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let err: ApiErrorResponse =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(err.code, ReplayErrorCode::ReplayNotFound);

    // 4. Out-of-bounds idx & non-numeric idx -> 400 JSON
    for bad_idx in [
        loaded.total_frames.to_string(),
        "999999".to_owned(),
        "abc".to_owned(),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/replay/{}/frame/{bad_idx}?view=god",
                        loaded.replay_id
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let err: ApiErrorResponse =
            serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(err.code, ReplayErrorCode::FrameOutOfBounds);
    }

    // 5. Invalid view query -> 400 JSON
    for bad_view in ["seat:8", "seat:-1", "seat:abc", "spectator"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/replay/{}/frame/0?view={bad_view}",
                        loaded.replay_id
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let err: ApiErrorResponse =
            serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(err.code, ReplayErrorCode::InvalidViewQuery);
    }
}

#[tokio::test]
async fn lru_cache_evicts_least_recently_used_on_ninth_replay() {
    let dir = TempDir::new().unwrap();
    let replay = generate_valid_replay(2026_0505);
    let raw_json = replay.to_json().unwrap();

    // Default ServerConfig capacity is 8 replays.
    let app = build_router(ServerConfig {
        replays_dir: dir.path().to_path_buf(),
        ..Default::default()
    });

    let mut replay_ids = Vec::new();
    for _ in 0..8 {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/replay/load")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
                            replay_json: raw_json.clone(),
                        })
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let loaded: ReplayLoadResponse =
            serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
        replay_ids.push(loaded.replay_id);
    }

    // Touch replay_ids[0] so it becomes most recently used; replay_ids[1] becomes the LRU victim!
    let touch = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/replay/{}/frame/0?view=god", replay_ids[0]))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(touch.status(), StatusCode::OK);

    // Load 9th replay -> must evict replay_ids[1] (the LRU entry), NOT replay_ids[0].
    let resp9 = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&ReplayLoadRequest::ByReplayJson {
                        replay_json: raw_json,
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp9.status(), StatusCode::OK);
    let loaded9: ReplayLoadResponse =
        serde_json::from_slice(&resp9.into_body().collect().await.unwrap().to_bytes()).unwrap();
    replay_ids.push(loaded9.replay_id);

    // replay_ids[1] was evicted -> 404 ReplayNotFound
    let evicted = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/replay/{}/frame/0?view=god", replay_ids[1]))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(evicted.status(), StatusCode::NOT_FOUND);
    let err: ApiErrorResponse =
        serde_json::from_slice(&evicted.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(err.code, ReplayErrorCode::ReplayNotFound);

    // replay_ids[0] and replay_ids[2..=8] are all still cached -> 200 OK
    for (i, id) in replay_ids.iter().enumerate() {
        if i == 1 {
            continue;
        }
        let ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/replay/{id}/frame/0?view=god"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            ok.status(),
            StatusCode::OK,
            "replay index {i} ({id}) should still be cached"
        );
    }
}

#[tokio::test]
async fn load_accepts_direct_replay_json_object_and_rejects_invalid_replay_object() {
    let dir = TempDir::new().unwrap();
    let replay = generate_valid_replay(2026_0506);
    let raw_replay_obj = replay.to_json().unwrap();
    let expected_hash_hex = format!("0x{:016x}", replay.final_state_hash);

    let app = build_router(ServerConfig {
        replays_dir: dir.path().to_path_buf(),
        ..Default::default()
    });

    // 1. Valid `{ "replay": <raw command-sourced Replay JSON object> }`
    let payload = format!("{{\"replay\":{raw_replay_obj}}}");
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let loaded: ReplayLoadResponse =
        serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(loaded.hash_verified);
    assert_eq!(loaded.final_state_hash, expected_hash_hex);
    assert_eq!(loaded.total_frames as usize, replay.actions.len() + 1);
    assert_eq!(loaded.summary.match_id, None);
    assert_eq!(loaded.summary.draft_picks, replay.draft_picks);

    // Frame 0 is immediately queryable from the cached replay.
    let frame_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/replay/{}/frame/0?view=god", loaded.replay_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(frame_resp.status(), StatusCode::OK);

    // 2. Malformed `{ "replay": { "bad": true } }` -> 400 InvalidReplayJson
    let bad_resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/replay/load")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{\"replay\":{\"bad\":true}}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);
    let err: ApiErrorResponse =
        serde_json::from_slice(&bad_resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(err.code, ReplayErrorCode::InvalidReplayJson);
}
