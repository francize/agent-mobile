//! `agent-mobile mcp`, the same in both programs of this crate.

/// Serves until stdin closes. Which phone it is and what an agent may do is decided in the app,
/// so an option is refused instead of ignored. Stdout belongs to the protocol, also for errors.
pub fn run() -> i32 {
    if std::env::args_os().count() > 2 {
        eprintln!("error: agent-mobile mcp takes no arguments. The phone and what an agent may do are chosen in the AgentMobile app");
        return 2;
    }
    match serve() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("error: {error}");
            1
        }
    }
}

#[cfg(target_os = "macos")]
fn serve() -> anyhow::Result<()> {
    agent_mobile_core::mcp::run_stdio()
}

#[cfg(not(target_os = "macos"))]
fn serve() -> anyhow::Result<()> {
    anyhow::bail!("agent-mobile mcp needs the AgentMobile app, which runs on macOS only")
}
