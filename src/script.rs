use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ScriptStep {
    Goto { url: String },
    NewTab { url: Option<String> },
    SwitchTab { target: String },
    CloseTab { target: Option<String> },
    Back,
    Forward,
    Reload,
    Click { target: String },
    Fill { target: String, value: String },
    Type { text: String },
    PressKey { key: String },
    Scroll { dx: f64, dy: f64 },
    Wait { ms: u64 },
    WaitSelector { selector: String, timeout_ms: Option<u64> },
    Eval { script: String },
    ExtractMarkdown,
    ExtractTree,
    Screenshot { path: String },
    SetCookie {
        name: String,
        value: String,
        domain: Option<String>,
        path: Option<String>,
        url: Option<String>,
        secure: Option<bool>,
        http_only: Option<bool>,
    },
    SaveCookies { path: String },
    LoadCookies { path: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MoliScript {
    pub version: u32,
    pub description: Option<String>,
    pub steps: Vec<ScriptStep>,
}

impl MoliScript {
    pub fn new(description: Option<String>) -> Self {
        Self {
            version: 1,
            description,
            steps: Vec::new(),
        }
    }

    pub fn push(&mut self, step: ScriptStep) {
        self.steps.push(step);
    }

    pub fn save_to_file(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)
            .with_context(|| format!("Failed to save script to {}", path.display()))?;
        Ok(())
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read script from {}", path.display()))?;
        let script: MoliScript = serde_json::from_str(&raw)
            .with_context(|| format!("Failed to parse MoliScript JSON from {}", path.display()))?;
        Ok(script)
    }
}
