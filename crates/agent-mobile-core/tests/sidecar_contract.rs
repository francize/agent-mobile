use std::path::PathBuf;

#[test]
fn rust_sidecar_no_longer_embeds_a_browser_player() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    assert!(!root.join("src/serve/player_assets.rs").exists());
    assert!(!root.join("build.rs").exists());
}
