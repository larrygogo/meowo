//! 真机走查：对话页「压缩上下文」按钮发出的命令在 claude 里真的执行了压缩。
//!
//! 走的是对话页那条通路：插件声明的 `compact_command` 写进终端、回车。判据看会话记录（transcript）：
//! 压缩完成后 CLI 会写一条 `compact_boundary`，带压缩前的 token 数。
//!
//! 启动时用 `--model haiku`（只管本次启动，不写配置），先答一句算术让会话有内容，再压缩。
//!
//! ```text
//! cargo test -p meowo-app --test probe_claude_compact -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};

mod common;
#[path = "common/tui.rs"]
mod tui;
use tui::{pause, Tui};

const AGENT: &str = "claude";

fn config_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap())
                .join(".claude")
        })
}

/// 这次会话记录里的 compact_boundary 行（原文）。
fn compact_boundary(config: &Path, cwd: &Path) -> Option<String> {
    let tag = cwd.file_name()?.to_string_lossy().to_string();
    for project in std::fs::read_dir(config.join("projects")).ok()?.flatten() {
        if !project.file_name().to_string_lossy().contains(&tag) {
            continue;
        }
        for file in std::fs::read_dir(project.path()).ok()?.flatten() {
            if file.path().extension().is_some_and(|ext| ext == "jsonl") {
                let text = std::fs::read_to_string(file.path()).unwrap_or_default();
                if let Some(line) = text.lines().find(|line| line.contains("\"compact_boundary\"")) {
                    return Some(line.to_string());
                }
            }
        }
    }
    None
}

#[test]
#[ignore = "启动真实 claude 并调用模型（haiku，一问一答加一次压缩）；真机走查用"]
fn compact_button_command_compacts_the_conversation() {
    tui::use_bundled_conpty();
    let plugin = meowo_agent::by_id(AGENT).unwrap();
    let command = plugin.compact_command().expect("claude 声明了压缩命令");
    let version = tui::cli_version(AGENT);
    let spec = plugin.composer(Some(&version)).expect("claude 的输入框规格");
    let config = config_dir();
    println!("===== claude {version}，压缩命令 {command} =====");

    let cwd = tui::temp_cwd("claude-compact-probe");
    let mut argv = plugin.launch_argv();
    argv.extend(["--model", "haiku"].map(String::from));
    let mut tui = Tui::spawn(&argv, &cwd, &[]);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        tui::wait_ready(&tui, &spec);
        tui.submit("What is 17+25? Reply with just the number.");
        assert!(tui.wait("回合得到回答", 120, |tui| tui.text().contains("42")));
        assert!(tui.wait("回到空闲", 60, |tui| {
            !tui.text().contains("esc to interrupt") && tui.composer(&spec).is_some_and(|read| read.empty)
        }));
        pause(1000);
        tui.submit(command);
        let mut line = None;
        assert!(tui.wait("会话记录里出现 compact_boundary", 180, |_| {
            line = compact_boundary(&config, &cwd);
            line.is_some()
        }));
        let line = line.unwrap();
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        println!("    compactMetadata：{}", value["compactMetadata"]);
        assert_eq!(value["compactMetadata"]["trigger"], "manual", "应是手动触发的压缩");
    }));
    if outcome.is_err() {
        tui.dump();
    }
    tui.kill();
    for _ in 0..20 {
        if std::fs::remove_dir_all(&cwd).is_ok() || !cwd.exists() {
            break;
        }
        pause(250);
    }
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
    println!("===== claude：通过 =====");
}
