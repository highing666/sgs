use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let generated_dir = manifest_dir.join("../../web/src/generated");
    fs::create_dir_all(&generated_dir)?;

    let protocol_path = generated_dir.join("protocol.ts");
    let protocol_content = sgs_server::protocol::render_protocol_ts();
    assert!(
        !protocol_content.contains("Hook"),
        "gen_ts must not emit test-only Hook* variants into web/src/generated/protocol.ts"
    );
    fs::write(&protocol_path, protocol_content)?;
    println!("wrote {}", protocol_path.display());

    let generals_path = generated_dir.join("generals.ts");
    let generals_content = sgs_server::protocol::render_generals_ts();
    assert!(
        !generals_content.contains("Hook"),
        "gen_ts must not emit test-only Hook* variants into web/src/generated/generals.ts"
    );
    fs::write(&generals_path, generals_content)?;
    println!("wrote {}", generals_path.display());

    Ok(())
}
