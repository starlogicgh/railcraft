//! Headless RailCraft MCP server.
//!
//!   railcraft-mcp                 serve over stdio (for `claude mcp add`)
//!   railcraft-mcp --http [PORT]   serve Streamable HTTP on 127.0.0.1
//!   railcraft-mcp --open FILE     start with a layout loaded

use railcraft_mcp::{DEFAULT_PORT, RailCraftServer, railcraft_document::Document, serve_http, serve_stdio};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut args = std::env::args().skip(1);
    let mut http_port = None;
    let mut open = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--http" => {
                http_port = Some(match args.next() {
                    Some(p) => p.parse()?,
                    None => DEFAULT_PORT,
                })
            }
            "--open" => open = Some(PathBuf::from(args.next().ok_or("--open needs a file")?)),
            "-h" | "--help" => {
                eprintln!("usage: railcraft-mcp [--http [PORT]] [--open FILE]");
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}'").into()),
        }
    }

    let mut doc = Document::new();
    if let Some(path) = open {
        doc.open(&path)?;
    }
    let server = RailCraftServer::new(doc.shared(), None);

    match http_port {
        // Logs go to stderr: in stdio mode stdout carries the protocol.
        Some(port) => {
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            serve_http(server, addr, |a| {
                eprintln!("RailCraft MCP server on http://{a}/mcp")
            })
            .await?;
        }
        None => serve_stdio(server).await?,
    }
    Ok(())
}
