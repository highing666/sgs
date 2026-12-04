use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn emit_rerun_recursive(dir: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                emit_rerun_recursive(&path);
            } else {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=SGS_REQUIRE_WEB_DIST");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let web_dist = manifest_dir.join("../../web/dist");
    let require_dist = env::var("SGS_REQUIRE_WEB_DIST").is_ok_and(|v| v == "1" || v == "true");

    emit_rerun_recursive(&web_dist);

    if web_dist.join("index.html").is_file() {
        let canonical = fs::canonicalize(&web_dist).unwrap_or(web_dist);
        println!("cargo:rustc-env=SGS_EMBED_WEB_DIR={}", canonical.display());
        return;
    }

    if require_dist {
        panic!(
            "SGS_REQUIRE_WEB_DIST=1 is set, but {} does not exist. Run `cd web && npm run build` first.",
            web_dist.join("index.html").display()
        );
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let empty_dir = out_dir.join("empty_web_dist");
    fs::create_dir_all(&empty_dir).expect("create fallback empty_web_dist in OUT_DIR");
    println!("cargo:rustc-env=SGS_EMBED_WEB_DIR={}", empty_dir.display());
}
