//! `agent-mobile` as the app ships it: `mcp` and nothing else. The other commands use a phone
//! directly, so an agent that found them here would get past the person who watches in the app.

use clap::{Parser, Subcommand};

mod mcp;

#[derive(Parser)]
#[command(
    name = "agent-mobile",
    version,
    about = "Lets an agent use the phone in the AgentMobile app"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// MCP server on stdio, for agents that use the phone in the AgentMobile app
    Mcp,
}

fn main() {
    let Commands::Mcp = Cli::parse().command;
    std::process::exit(mcp::run());
}
