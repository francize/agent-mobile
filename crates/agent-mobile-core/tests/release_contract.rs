use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn release_workflow_builds_all_supported_native_targets() {
    let workflow = std::fs::read_to_string(repo_root().join(".github/workflows/release.yml"))
        .expect("release workflow");
    let script = std::fs::read_to_string(repo_root().join("scripts/build-release.sh"))
        .expect("release build script");
    for target in [
        "x86_64-pc-windows-msvc",
        "x86_64-apple-darwin",
        "aarch64-apple-darwin",
    ] {
        assert!(workflow.contains(target), "missing release target {target}");
    }
    assert!(workflow.contains("./scripts/build-release.sh"));
    assert!(workflow.contains("shell: bash"));
    assert!(script.contains("cargo build --locked --release"));
    assert!(workflow.contains("actions/upload-artifact@v7"));
    assert!(workflow.contains("tar -czf"));
    assert!(workflow.contains("chmod +x"));
    assert!(workflow.contains(".tar.gz"));
    assert!(workflow.contains("LICENSE"));
    assert!(
        !workflow
            .lines()
            .any(|line| line.trim_start().starts_with("python ")),
        "release workflow must use the Python 3 executable guaranteed by macOS runners"
    );
}

#[test]
fn release_artifact_no_longer_requires_plugin_mcp_or_browser_player() {
    let root = repo_root();
    for removed in [
        ".codex-plugin/plugin.json",
        ".mcp.json",
        "skills/agent-mobile-open-tab/SKILL.md",
        "skills/agent-mobile-automation/SKILL.md",
        // `crates/agent-mobile-core/src/mcp/` returned as the public MCP server (ADR 0009).
        "crates/agent-mobile-core/src/skills/mod.rs",
        "crates/agent-mobile-core/src/serve/player_assets.rs",
    ] {
        assert!(
            !root.join(removed).exists(),
            "legacy release surface must stay removed: {removed}"
        );
    }

    let workflow = std::fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
    let build = std::fs::read_to_string(root.join("scripts/build-release.sh")).unwrap();
    let release_inputs = format!("{workflow}\n{build}").to_ascii_lowercase();
    for legacy in [
        ".codex-plugin",
        ".mcp.json",
        "player_assets",
        "agent-mobile mcp",
    ] {
        assert!(
            !release_inputs.contains(legacy),
            "release workflow still requires legacy surface {legacy}"
        );
    }

    let core = std::fs::read_to_string(root.join("crates/agent-mobile-core/src/lib.rs")).unwrap();
    let cli = std::fs::read_to_string(root.join("crates/agent-mobile-cli/src/main.rs")).unwrap();
    // The MCP module and subcommand are the public server of ADR 0009, not the
    // removed plugin surface; skills stay removed.
    assert!(!core.contains("pub mod skills"));
    assert!(!cli.contains("Commands::Skills"));
}

#[test]
fn release_profile_has_required_hardening() {
    let cargo = std::fs::read_to_string(repo_root().join("Cargo.toml")).unwrap();
    for setting in [
        "lto = true",
        "codegen-units = 1",
        "panic = \"abort\"",
        "strip = true",
    ] {
        assert!(cargo.contains(setting), "missing release setting {setting}");
    }
}

#[test]
fn release_build_remaps_machine_specific_source_paths() {
    let script = std::fs::read_to_string(repo_root().join("scripts/build-release.sh")).unwrap();
    let workflow =
        std::fs::read_to_string(repo_root().join(".github/workflows/release.yml")).unwrap();

    assert!(script.contains("--remap-path-prefix"));
    assert!(workflow.contains("./scripts/build-release.sh"));
}
