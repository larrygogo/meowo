//! 屏幕状态规则的在线更新（照 Orca `agent-state-rules-live-update.ts`）。
//!
//! 规则本体与生效顺序见 `meowo_agent::rules`。这里只负责两件事：
//! - 每 4 小时从固定地址下载规则集，校验通过才落盘并切换；失败保留上次可用的版本。
//!   固定地址（不走 GitHub API、不走 latest 跳转）避开限流，与 Orca 相同。
//! - 用户改了覆盖文件 `~/.meowo/agent-state-rules/override.json` 后一分钟内生效，不用重启。
//!
//! dev 版不下载（Orca 同样只在打包版下载）：开发时要验证的是工作区里的 `rules/*.json`，
//! 下载来的版本会把它盖掉。设了 `MEOWO_AGENT_STATE_RULES_URL` 时例外：下载地址换成它，dev 版也下载，
//! 用来对本地服务器验证下载、404、断网与坏文件时保留上一份（redteam-1：固定地址没法测这些路径）。

use std::io::Read;
use std::time::{Duration, Instant, SystemTime};

use meowo_agent::rules;

/// 测试用的下载地址（见模块文档）。
const ENV_URL: &str = "MEOWO_AGENT_STATE_RULES_URL";

fn url_override() -> Option<String> {
    std::env::var(ENV_URL).ok().filter(|u| !u.trim().is_empty())
}

/// 规则集发布在 GitHub Release 的固定 tag 下；tag 带引擎版本，引擎升级后旧客户端不会拿到新原语的规则。
fn download_url() -> String {
    if let Some(url) = url_override() {
        return url;
    }
    format!(
        "https://github.com/larrygogo/meowo/releases/download/agent-state-rules-engine-{}/agent-state-rules.json",
        rules::ENGINE_VERSION
    )
}

const REFRESH_INTERVAL: Duration = Duration::from_secs(4 * 60 * 60);
const OVERRIDE_POLL: Duration = Duration::from_secs(60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
/// 与 Orca `AGENT_STATE_RULES_BUNDLE_MAX_BYTES` 相同。
const MAX_BYTES: u64 = 256 * 1024;

fn fetch() -> Result<String, String> {
    let proxy = crate::ports::resolve_proxy(None);
    let resp = crate::ports::agent_for(proxy.as_deref())
        .get(&download_url())
        .timeout(FETCH_TIMEOUT)
        .call()
        .map_err(|e| e.to_string())?;
    let mut text = String::new();
    resp.into_reader()
        .take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_BYTES {
        return Err(format!("规则集超过 {MAX_BYTES} 字节，拒收"));
    }
    Ok(text)
}

fn refresh() {
    match fetch().and_then(|t| rules::store_download(&t)) {
        Ok(true) => {
            let (v, src) = rules::reload();
            eprintln!("[agent-state-rules] 已切换到第 {v} 版（{}）", src.as_str());
        }
        Ok(false) => {}
        // 发布前（还没有这个 Release）是 404，属正常，不刷屏；指定了测试地址时照样打出来。
        Err(e) if e.contains("404") && url_override().is_none() => {}
        Err(e) => eprintln!("[agent-state-rules] 下载失败，沿用当前规则：{e}"),
    }
}

fn override_mtime() -> Option<SystemTime> {
    let path = rules::rules_dir()?.join("override.json");
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// 启动后台线程。只在应用启动时调用一次。
pub fn spawn() {
    std::thread::spawn(|| {
        let download = !cfg!(debug_assertions) || url_override().is_some();
        let mut last_override = override_mtime();
        let mut next_fetch = Instant::now();
        loop {
            if download && Instant::now() >= next_fetch {
                refresh();
                next_fetch = Instant::now() + REFRESH_INTERVAL;
            }
            let m = override_mtime();
            if m != last_override {
                last_override = m;
                let (v, src) = rules::reload();
                eprintln!("[agent-state-rules] 覆盖文件变化，现用第 {v} 版（{}）", src.as_str());
            }
            std::thread::sleep(OVERRIDE_POLL);
        }
    });
}
