//! 屏幕状态规则的数据文件：照 Orca 的 `src/main/runtime/agent-state-rules/`。
//!
//! 规则不再写死在各插件的 Rust 常量里，而是每家一份 JSON（`rules/<id>.json`，随包内置）。为什么：
//! CLI 改一次界面文案，认屏幕的规则就可能失准（记忆「CC 屏幕证据漂移」：2.1.233 把标题 spinner 换成
//! 月相帧，运行中被判成空闲），以前只能发版修。数据化之后可以在线更新规则，不用重新编译。
//!
//! 生效顺序（照 Orca `agent-state-rules-live-update.ts`「Prefer override, then newer download, then
//! bundled rules; failures retain the last good copy」）：
//!
//! 1. **用户覆盖**：`~/.meowo/agent-state-rules/override.json`，存在且能通过校验就用它；
//! 2. **下载缓存**：`~/.meowo/agent-state-rules/cache.json`，版本号高于内置才用（应用升级可能带来
//!    比缓存更新的内置规则）；
//! 3. **内置**：编进二进制的 `rules/*.json`。
//!
//! 一份规则集里任何一条不合法（JSON 结构不对、正则编译不过、引擎版本不认识）就整份拒收，
//! 沿用当前生效的那份。按 agent 合并：覆盖/下载只带了某几家时，其余几家照用内置。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use crate::screen::{RuleDef, ScreenRule};

/// 规则引擎版本。规则文件的 `engineVersion` 必须等于它：引擎加了新的匹配原语时升版本，
/// 旧客户端不会去读用了新原语的规则（照 Orca `AGENT_STATE_RULES_ENGINE_VERSION`）。
pub const ENGINE_VERSION: u32 = 1;

/// 一家 agent 的规则文件。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentRulesFile {
    pub id: String,
    pub engine_version: u32,
    /// 整份规则的背景说明（取证来源、跨规则共用的常量为什么这样写）。
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub rules: Vec<RuleDef>,
    /// 见 `AgentPlugin::reported_working_idle_rules`。
    #[serde(default)]
    pub reported_working_idle: Vec<RuleDef>,
}

/// 规则集（在线更新与用户覆盖的文件形状）：版本号 + 若干家的规则。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RulesBundle {
    pub version: u64,
    pub engine_version: u32,
    pub agents: Vec<AgentRulesFile>,
}

/// 已生效的一家规则。
#[derive(Debug, Clone, Copy)]
pub struct AgentRules {
    pub screen: &'static [ScreenRule],
    pub reported_working_idle: &'static [ScreenRule],
}

/// 规则从哪来，诊断用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RulesSource {
    Bundled,
    Downloaded,
    Override,
}

impl RulesSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::Downloaded => "downloaded",
            Self::Override => "override",
        }
    }
}

#[derive(Debug)]
struct Active {
    version: u64,
    source: RulesSource,
    by_agent: HashMap<String, AgentRules>,
}

/// 内置规则：每家一个文件，编进二进制。新增深度档插件时在这里加一行。
const BUNDLED: &[&str] = &[
    include_str!("../rules/claude.json"),
    include_str!("../rules/codex.json"),
    include_str!("../rules/kimi.json"),
    include_str!("../rules/opencode.json"),
    include_str!("../rules/antigravity.json"),
    // 基础档（移植自 Orca 的同名规则，只搬屏幕上有明确证据的几家，见各文件 notes）。
    include_str!("../rules/cursor.json"),
    include_str!("../rules/pi.json"),
    include_str!("../rules/omp.json"),
    include_str!("../rules/prime-agent.json"),
    include_str!("../rules/hermes.json"),
];

/// 内置规则集的版本号。改了 `rules/*.json` 就把它加一（发布的在线规则集版本号也从这里往上排）。
pub const BUNDLED_VERSION: u64 = 2;

static ACTIVE: RwLock<Option<Arc<Active>>> = RwLock::new(None);

fn validate(file: &AgentRulesFile) -> Result<(), String> {
    if file.engine_version != ENGINE_VERSION {
        return Err(format!(
            "{} 的规则引擎版本 {} 不受支持（本机 {}）",
            file.id, file.engine_version, ENGINE_VERSION
        ));
    }
    for r in file.rules.iter().chain(&file.reported_working_idle) {
        r.when
            .check()
            .map_err(|e| format!("{} 的规则 {} 正则无效：{e}", file.id, r.id))?;
    }
    Ok(())
}

fn compile(file: AgentRulesFile) -> AgentRules {
    fn leak(v: Vec<RuleDef>) -> &'static [ScreenRule] {
        Box::leak(
            v.into_iter()
                .map(RuleDef::into_static)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        )
    }
    AgentRules {
        screen: leak(file.rules),
        reported_working_idle: leak(file.reported_working_idle),
    }
}

fn bundled_files() -> Vec<AgentRulesFile> {
    BUNDLED
        .iter()
        .map(|text| serde_json::from_str(text).expect("内置规则文件必须合法（有单测把关）"))
        .collect()
}

/// 解析并校验一份规则集文本。任何一处不合法都整份拒收。
pub fn parse_bundle(text: &str) -> Result<RulesBundle, String> {
    let bundle: RulesBundle = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if bundle.engine_version != ENGINE_VERSION {
        return Err(format!(
            "规则集引擎版本 {} 不受支持（本机 {ENGINE_VERSION}）",
            bundle.engine_version
        ));
    }
    bundle.agents.iter().try_for_each(validate)?;
    Ok(bundle)
}

/// 规则目录：`~/.meowo/agent-state-rules/`。
pub fn rules_dir() -> Option<PathBuf> {
    crate::home_dir().map(|h| h.join(".meowo").join("agent-state-rules"))
}

fn read_bundle(path: &Path) -> Option<Result<RulesBundle, String>> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(parse_bundle(&text))
}

/// 上一份能用的下载/覆盖规则集。文件写坏了用它顶上（照 Orca「failures retain the last good copy」，
/// redteam-1 D4：此前写坏覆盖文件会静默退回内置）；文件被删掉则清空（用户撤掉了覆盖）。
#[derive(Default)]
struct LastGood {
    cache: Option<RulesBundle>,
    overrides: Option<RulesBundle>,
}

static LAST_GOOD: std::sync::Mutex<LastGood> = std::sync::Mutex::new(LastGood {
    cache: None,
    overrides: None,
});

/// 读一份规则集文件：合法就记为「上一份能用的」，不合法沿用上一份，不存在就清掉记忆。
fn read_or_last_good(path: &Path, slot: &mut Option<RulesBundle>, what: &str) -> Option<RulesBundle> {
    match read_bundle(path) {
        Some(Ok(b)) => {
            *slot = Some(b.clone());
            Some(b)
        }
        Some(Err(e)) => {
            let kept = slot.as_ref().map(|b| b.version);
            eprintln!("[agent-state-rules] {what}不可用（{e}），沿用上一份能用的：{kept:?}");
            slot.clone()
        }
        None => {
            *slot = None;
            None
        }
    }
}

/// 按优先级算出要生效的规则集：内置打底，下载版（更新时）与用户覆盖按 agent 合并在上面。
fn resolve(dir: Option<&Path>, last: &mut LastGood) -> Active {
    let mut files: HashMap<String, AgentRulesFile> = bundled_files()
        .into_iter()
        .map(|f| (f.id.clone(), f))
        .collect();
    let mut version = BUNDLED_VERSION;
    let mut source = RulesSource::Bundled;
    if let Some(dir) = dir {
        if let Some(b) = read_or_last_good(&dir.join("cache.json"), &mut last.cache, "下载缓存") {
            if b.version > BUNDLED_VERSION {
                version = b.version;
                source = RulesSource::Downloaded;
                files.extend(b.agents.into_iter().map(|f| (f.id.clone(), f)));
            }
        }
        if let Some(b) = read_or_last_good(&dir.join("override.json"), &mut last.overrides, "覆盖文件") {
            version = b.version;
            source = RulesSource::Override;
            files.extend(b.agents.into_iter().map(|f| (f.id.clone(), f)));
        }
    }
    Active {
        version,
        source,
        by_agent: files.into_iter().map(|(id, f)| (id, compile(f))).collect(),
    }
}

fn resolve_from_disk() -> Active {
    let mut last = LAST_GOOD.lock().unwrap_or_else(|p| p.into_inner());
    resolve(rules_dir().as_deref(), &mut last)
}

fn active() -> Arc<Active> {
    if let Some(a) = ACTIVE.read().ok().and_then(|g| g.clone()) {
        return a;
    }
    let fresh = Arc::new(resolve_from_disk());
    if let Ok(mut g) = ACTIVE.write() {
        // 两个线程同时首次加载时以先写入者为准，后到的结果丢弃（内容相同）。
        return g.get_or_insert_with(|| fresh.clone()).clone();
    }
    fresh
}

/// 某家 agent 当前生效的规则。没有规则文件的（基础档）返回空表：不做屏幕检测，状态靠 OSC 7501。
pub fn for_agent(id: &str) -> AgentRules {
    active().by_agent.get(id).copied().unwrap_or(AgentRules {
        screen: &[],
        reported_working_idle: &[],
    })
}

/// 当前生效规则集的版本与来源（诊断、设置页显示用）。
pub fn active_version() -> (u64, RulesSource) {
    let a = active();
    (a.version, a.source)
}

/// 重新从磁盘读取（下载完成、用户改了覆盖文件之后调用）。返回新生效的版本与来源。
pub fn reload() -> (u64, RulesSource) {
    let fresh = Arc::new(resolve_from_disk());
    let out = (fresh.version, fresh.source);
    if let Ok(mut g) = ACTIVE.write() {
        *g = Some(fresh);
    }
    out
}

/// 写入下载来的规则集：先整份校验，通过才落盘（临时文件 + 改名），不通过保留旧缓存。
/// 返回是否真的更新了（版本不比当前缓存新时不写）。
pub fn store_download(text: &str) -> Result<bool, String> {
    let bundle = parse_bundle(text)?;
    let dir = rules_dir().ok_or("找不到用户目录")?;
    let cache = dir.join("cache.json");
    if let Some(Ok(old)) = read_bundle(&cache) {
        if old.version >= bundle.version {
            return Ok(false);
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    crate::fsutil::write_atomic(&cache, text).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("meowo-rules-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn bundle_with(version: u64, id: &str, rule_id: &str, regex: &str) -> String {
        serde_json::json!({
            "version": version,
            "engineVersion": ENGINE_VERSION,
            "agents": [{
                "id": id,
                "engineVersion": ENGINE_VERSION,
                "rules": [{
                    "id": rule_id,
                    "state": "idle",
                    "priority": 1,
                    "region": "wholeScreen",
                    "when": {"lineRegex": regex}
                }]
            }]
        })
        .to_string()
    }

    #[test]
    fn bundled_rules_are_valid_and_cover_every_deep_plugin() {
        for f in bundled_files() {
            validate(&f).unwrap();
        }
        let ids: Vec<String> = bundled_files().into_iter().map(|f| f.id).collect();
        for p in crate::registry::deep() {
            // 只接了对话界面的两家没有屏幕规则取证，和基础档时一样靠 CLI 自报状态。
            if crate::registry::CHAT_ONLY_DEEP.contains(&p.id().as_str()) {
                assert!(!ids.contains(&p.id().as_str().to_string()), "{} 有规则了就从 CHAT_ONLY_DEEP 里拿掉", p.id());
                continue;
            }
            assert!(ids.contains(&p.id().as_str().to_string()), "{} 缺内置规则", p.id());
        }
    }

    /// scripts/bundle-agent-state-rules.mjs 产出的形状（内置文件原样装进 agents）客户端能解析。
    #[test]
    fn published_bundle_shape_parses() {
        let agents: Vec<serde_json::Value> =
            BUNDLED.iter().map(|t| serde_json::from_str(t).unwrap()).collect();
        let text = serde_json::json!({
            "version": BUNDLED_VERSION,
            "engineVersion": ENGINE_VERSION,
            "agents": agents,
        })
        .to_string();
        assert_eq!(parse_bundle(&text).unwrap().agents.len(), BUNDLED.len());
    }

    #[test]
    fn without_files_bundled_rules_apply() {
        let dir = tmp("none");
        let a = resolve(Some(&dir), &mut LastGood::default());
        assert_eq!(a.source, RulesSource::Bundled);
        assert!(!a.by_agent["claude"].screen.is_empty());
    }

    #[test]
    fn override_beats_download_and_merges_per_agent() {
        let dir = tmp("override");
        std::fs::write(dir.join("cache.json"), bundle_with(BUNDLED_VERSION + 5, "codex", "dl", "x")).unwrap();
        std::fs::write(dir.join("override.json"), bundle_with(0, "kimi", "mine", "y")).unwrap();
        let a = resolve(Some(&dir), &mut LastGood::default());
        assert_eq!(a.source, RulesSource::Override);
        assert_eq!(a.by_agent["kimi"].screen[0].id, "mine");
        assert_eq!(a.by_agent["codex"].screen[0].id, "dl");
        // 两份文件都没带的 claude 照用内置。
        assert!(a.by_agent["claude"].screen.len() > 1);
    }

    #[test]
    fn stale_download_loses_to_bundled() {
        let dir = tmp("stale");
        std::fs::write(dir.join("cache.json"), bundle_with(BUNDLED_VERSION, "codex", "old", "x")).unwrap();
        let a = resolve(Some(&dir), &mut LastGood::default());
        assert_eq!(a.source, RulesSource::Bundled);
        assert_ne!(a.by_agent["codex"].screen[0].id, "old");
    }

    /// redteam-1 D4：覆盖文件写坏了，沿用上一份能用的覆盖规则，而不是静默退回内置；删掉才退回。
    #[test]
    fn broken_override_keeps_last_good_copy() {
        let dir = tmp("lastgood");
        let mut last = LastGood::default();
        std::fs::write(dir.join("override.json"), bundle_with(7, "kimi", "good", "x")).unwrap();
        let a = resolve(Some(&dir), &mut last);
        assert_eq!((a.version, a.source), (7, RulesSource::Override));
        std::fs::write(dir.join("override.json"), bundle_with(8, "kimi", "bad", "(")).unwrap();
        let b = resolve(Some(&dir), &mut last);
        assert_eq!((b.version, b.source), (7, RulesSource::Override));
        assert_eq!(b.by_agent["kimi"].screen[0].id, "good");
        std::fs::remove_file(dir.join("override.json")).unwrap();
        let c = resolve(Some(&dir), &mut last);
        assert_eq!(c.source, RulesSource::Bundled);
    }

    #[test]
    fn invalid_files_are_rejected_whole() {
        let dir = tmp("invalid");
        std::fs::write(dir.join("override.json"), bundle_with(9, "kimi", "bad", "(")).unwrap();
        std::fs::write(dir.join("cache.json"), "{not json").unwrap();
        let a = resolve(Some(&dir), &mut LastGood::default());
        assert_eq!(a.source, RulesSource::Bundled);
        assert_ne!(a.by_agent["kimi"].screen[0].id, "bad");
        assert!(parse_bundle(&bundle_with(9, "kimi", "bad", "(")).is_err());
        let wrong_engine = bundle_with(9, "kimi", "r", "x").replace(
            &format!("\"engineVersion\":{ENGINE_VERSION}"),
            "\"engineVersion\":999",
        );
        assert!(parse_bundle(&wrong_engine).is_err());
    }
}
