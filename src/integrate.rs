use anyhow::{anyhow, Context, Result};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

use crate::env_loader::config_dir;

pub fn run(target: &str, headed: bool, http_port: Option<u16>, write: bool) -> Result<()> {
    let t = target.trim().to_lowercase();
    let bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(|s| s.to_string()))
        .unwrap_or_else(|| "molipanda".to_string());
    let mut mcp_args: Vec<String> = vec!["mcp".to_string(), "--no-llm".to_string()];
    if headed {
        mcp_args.push("--headed".to_string());
    }

    match t.as_str() {
        "opencode" => {
            print_opencode(&bin, &mcp_args, http_port);
            if write {
                write_opencode_config(&bin, &mcp_args, http_port)?;
            }
        }
        "rakazo" => {
            print_rakazo(&bin, &mcp_args, http_port.unwrap_or(8765), headed);
        }
        "claude" | "claude-code" | "claude-desktop" => {
            print_claude(&bin, &mcp_args);
        }
        "cursor" => {
            print_cursor(&bin, &mcp_args);
        }
        "all" => {
            print_opencode(&bin, &mcp_args, http_port);
            println!();
            print_rakazo(&bin, &mcp_args, http_port.unwrap_or(8765), headed);
            println!();
            print_claude(&bin, &mcp_args);
            println!();
            print_cursor(&bin, &mcp_args);
            if write {
                println!();
                write_opencode_config(&bin, &mcp_args, http_port)?;
            }
        }
        other => {
            return Err(anyhow!(
                "Unknown integration target '{}'. Choose: opencode, rakazo, claude, cursor, or all",
                other
            ));
        }
    }
    Ok(())
}

fn opencode_mcp_entry(bin: &str, mcp_args: &[String], http_port: Option<u16>) -> Value {
    if let Some(port) = http_port {
        json!({
            "type": "remote",
            "url": format!("http://127.0.0.1:{}/mcp", port),
            "enabled": true
        })
    } else {
        let mut cmd = vec![bin.to_string()];
        cmd.extend(mcp_args.iter().cloned());
        json!({
            "type": "local",
            "command": cmd,
            "enabled": true
        })
    }
}

fn print_opencode(bin: &str, mcp_args: &[String], http_port: Option<u16>) {
    let snippet = json!({
        "mcp": {
            "molipanda": opencode_mcp_entry(bin, mcp_args, http_port)
        }
    });
    println!("=== OpenCode (~/.config/opencode/opencode.json) — Zero-Key Direct MCP ===");
    println!("# No model API key is needed inside MoliPanda: OpenCode's own model");
    println!("# (including any Drex, Jev, DeepSeek, Claude, or Gemini provider in OpenCode)");
    println!("# drives MoliPanda's browser tools directly over Rust MCP.");
    println!("{}", serde_json::to_string_pretty(&snippet).unwrap_or_default());
    println!("# Tip: Run `molipanda integrate opencode --write` to merge automatically.");
}

fn write_opencode_config(bin: &str, mcp_args: &[String], http_port: Option<u16>) -> Result<()> {
    let base = config_dir().ok_or_else(|| anyhow!("Could not determine config directory"))?;
    let path: PathBuf = base.join("opencode").join("opencode.json");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create {}", parent.display()))?;
    }
    let mut root = if path.is_file() {
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        serde_json::from_str::<Value>(&raw).unwrap_or_else(|_| json!({}))
    } else {
        json!({})
    };
    if !root.is_object() {
        root = json!({});
    }
    let obj = root.as_object_mut().unwrap();
    let mcp = obj
        .entry("mcp")
        .or_insert_with(|| Value::Object(Map::new()));
    if !mcp.is_object() {
        *mcp = Value::Object(Map::new());
    }
    mcp.as_object_mut().unwrap().insert(
        "molipanda".to_string(),
        opencode_mcp_entry(bin, mcp_args, http_port),
    );
    std::fs::write(&path, serde_json::to_string_pretty(&root)? + "\n")
        .with_context(|| format!("Failed to write {}", path.display()))?;
    println!("Updated OpenCode config: {}", path.display());
    Ok(())
}

fn print_rakazo(bin: &str, mcp_args: &[String], http_port: u16, headed: bool) {
    println!("=== Rakazo (Drop-in Pure-Rust Browser MCP Server — Zero-Key JEV/DREX Compatible) ===");
    println!("# Add your JEV/DREX key once in Rakazo Settings -> Service Credentials.");
    println!("# MoliPanda runs with --no-llm and emits [eN] refs so Rakazo JEV/DREX drives action selection & context pruning directly.");
    println!("# Option A — Local stdio MCP (Settings -> MCP Servers -> Add Server -> stdio):");
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "name": "MoliPanda Browser",
            "transport": "stdio",
            "command": bin,
            "args": mcp_args
        }))
        .unwrap_or_default()
    );
    let headed_flag = if headed { " --headed" } else { "" };
    println!("# Option B — Multi-Session Streamable HTTP MCP (recommended for Docker/VPS/InstaBox):");
    println!("#   Start sidecar: molipanda mcp --no-llm --host 127.0.0.1 --port {}{}", http_port, headed_flag);
    println!("#   Health check:  GET http://127.0.0.1:{}/health", http_port);
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "name": "MoliPanda Browser",
            "transport": "http",
            "endpoint": format!("http://127.0.0.1:{}/mcp", http_port)
        }))
        .unwrap_or_default()
    );
}

fn print_claude(bin: &str, mcp_args: &[String]) {
    println!("=== Claude Code / Claude Desktop (Zero-Key Direct MCP) ===");
    println!("# Claude Code CLI:");
    println!("claude mcp add molipanda -- {} {}", bin, mcp_args.join(" "));
    println!("# Claude Desktop (claude_desktop_config.json):");
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "molipanda": {
                    "command": bin,
                    "args": mcp_args
                }
            }
        }))
        .unwrap_or_default()
    );
}

fn print_cursor(bin: &str, mcp_args: &[String]) {
    println!("=== Cursor (.cursor/mcp.json — Zero-Key Direct MCP) ===");
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "molipanda": {
                    "command": bin,
                    "args": mcp_args
                }
            }
        }))
        .unwrap_or_default()
    );
}
