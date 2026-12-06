use std::path::{Component, Path, PathBuf};

use axum::Json;
use axum::body::Body;
use axum::http::{Response, StatusCode, Uri, header};
use axum::response::IntoResponse;

use crate::protocol::{ApiErrorResponse, ReplayErrorCode};

#[derive(rust_embed::Embed)]
#[folder = "$SGS_EMBED_WEB_DIR"]
struct EmbeddedAssets;

pub async fn serve_spa(uri: Uri, web_dir: Option<PathBuf>) -> impl IntoResponse {
    let raw_path = uri.path();
    if raw_path == "/api" || raw_path.starts_with("/api/") {
        return (
            StatusCode::NOT_FOUND,
            Json(ApiErrorResponse {
                code: ReplayErrorCode::NotFound,
                reason: format!("API endpoint not found: {raw_path}"),
            }),
        )
            .into_response();
    }

    let Some(rel_path) = sanitize_rel_path(raw_path) else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    if let Some(root) = web_dir {
        serve_from_disk(root, rel_path).await
    } else {
        serve_from_embed(&rel_path)
    }
}

fn sanitize_rel_path(raw_path: &str) -> Option<PathBuf> {
    let trimmed = raw_path.trim_start_matches('/');
    if trimmed.contains('\\') || trimmed.contains('\0') {
        return None;
    }

    let mut clean = PathBuf::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(clean)
}

async fn serve_from_disk(root: PathBuf, rel_path: PathBuf) -> Response<Body> {
    let result = tokio::task::spawn_blocking(move || {
        let candidate = if rel_path.as_os_str().is_empty() {
            root.join("index.html")
        } else {
            root.join(&rel_path)
        };

        if candidate.is_file() {
            let bytes = std::fs::read(&candidate).ok()?;
            return Some((candidate, bytes));
        }

        let fallback = root.join("index.html");
        let bytes = std::fs::read(&fallback).ok()?;
        Some((fallback, bytes))
    })
    .await
    .ok()
    .flatten();

    match result {
        Some((path, bytes)) => bytes_response(&path, bytes),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn serve_from_embed(rel_path: &Path) -> Response<Body> {
    let key = rel_path.to_string_lossy();
    let asset = if !key.is_empty() {
        EmbeddedAssets::get(&key).map(|file| (rel_path.to_path_buf(), file.data.into_owned()))
    } else {
        None
    };

    let chosen = asset.or_else(|| {
        EmbeddedAssets::get("index.html")
            .map(|file| (PathBuf::from("index.html"), file.data.into_owned()))
    });

    match chosen {
        Some((path, bytes)) => bytes_response(&path, bytes),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn bytes_response(path: &Path, bytes: Vec<u8>) -> Response<Body> {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime.as_ref())
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
