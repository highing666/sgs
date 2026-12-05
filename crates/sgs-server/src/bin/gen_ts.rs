use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let out_path = manifest_dir.join("../../web/src/generated/protocol.ts");
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let content = sgs_server::protocol::render_protocol_ts();
    assert!(
        !content.contains("Hook"),
        "gen_ts must not emit test-only Hook* variants into web/src/generated/protocol.ts"
    );
    fs::write(&out_path, content)?;
    println!("wrote {}", out_path.display());
    Ok(())
}
