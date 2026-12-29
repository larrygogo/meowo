//! 面板浏览器的通用 Chromium 扩展支持（仅 Windows WebView2）。
//!
//! 为什么不直接用 wry 的 `extensions_path`：
//! 1. wry 0.57.1 丢弃了 `AddBrowserExtension` 的错误回调（`|_, _| Ok(())`），坏目录或
//!    版本冲突时用户完全看不到原因；
//! 2. wry 会无差别加载目录下所有子目录，无法按用户勾选增删，也无法在浏览器升级扩展后
//!    按新版本目录刷新；
//! 3. 面板浏览器需要独立 `data_directory` 与 Meowo 自身窗口隔离（`AreBrowserExtensionsEnabled`
//!    是 WebView2 环境级选项，混用会报 `ERROR_INVALID_STATE`，也会把扩展内容脚本注入到
//!    拥有完整 Tauri IPC 权限的 Meowo 页面）。
//!
//! 安全边界：
//! - 扫描本机 Edge / Chrome 目录时只读扩展的 `manifest.json` 与 `_locales/*/messages.json`，
//!   不读 Cookie、历史、密码库或任何用户配置。
//! - 仅把 Meowo 自己安装过的扩展 ID 记入 `managed_versions`，同步移除时绝不碰 WebView2
//!   内置扩展（如 Clipboard / PDF Viewer）。
//! - 所有命令都列进 `remote.rs` 拒绝清单，不对手机端开放。

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{Emitter, Manager, Url};

use crate::settings;

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const MANAGED_FILE: &str = "browser-pane-managed-exts.json";
const EXT_PROFILE_DIR: &str = "browser-pane-webview";

fn default_true() -> bool {
    true
}

/// 持久化在 `settings.json` 里的扩展引用（只存位置/引用，不复制扩展本体）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrowserExtensionEntry {
    /// 来源：`edge` / `chrome` / `custom`。
    pub(crate) source: String,
    /// 扩展 ID（Edge/Chrome 扫描项必有；custom 无 key 时在加载成功后回填）。
    #[serde(default)]
    pub(crate) id: Option<String>,
    /// 浏览器 Profile 目录名（如 `Default` / `Profile 1`），仅 `edge` / `chrome` 用。
    #[serde(default)]
    pub(crate) profile: Option<String>,
    /// 自定义解压目录路径，仅 `custom` 用。
    #[serde(default)]
    pub(crate) path: Option<String>,
    /// 是否勾选启用。
    #[serde(default = "default_true")]
    pub(crate) enabled: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrowserExtensionListDto {
    pub(crate) supported: bool,
    pub(crate) enabled: bool,
    pub(crate) extensions: Vec<BrowserExtensionDto>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrowserExtensionDto {
    pub(crate) key: String,
    pub(crate) source: String,
    pub(crate) id: Option<String>,
    pub(crate) profile: Option<String>,
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) enabled: bool,
    pub(crate) has_key: bool,
    pub(crate) has_open_page: bool,
    pub(crate) uses_side_panel: bool,
    /// `idle` / `pending` / `loaded` / `failed`。
    pub(crate) status: &'static str,
    pub(crate) error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ManifestInfo {
    name: String,
    version: String,
    has_key: bool,
    key_id: Option<String>,
    open_page: Option<String>,
    uses_side_panel: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiscoveredExtension {
    key: String,
    source: String,
    id: String,
    profile: String,
    path: PathBuf,
    manifest: ManifestInfo,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct ResolvedTarget {
    key: String,
    expected_id: Option<String>,
    path: PathBuf,
    version: String,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
enum RuntimeStatus {
    Pending,
    Loaded { id: String, version: String },
    Failed { error: String },
}

#[derive(Default)]
struct RuntimeState {
    initialized: bool,
    enabled: bool,
    allowed_ids: Vec<String>,
    statuses: HashMap<String, RuntimeStatus>,
    managed_versions: Option<HashMap<String, String>>,
}

fn state() -> &'static Mutex<RuntimeState> {
    static STATE: OnceLock<Mutex<RuntimeState>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

fn ensure_cache_loaded(guard: &mut RuntimeState) {
    if guard.initialized {
        return;
    }
    let s = settings::load_settings();
    guard.enabled = s.browser_extensions_enabled;
    guard.allowed_ids = collect_allowed_ids(s.browser_extensions_enabled, &s.browser_extensions, &guard.statuses);
    guard.initialized = true;
}

fn refresh_cache_from(s: &settings::Settings) {
    if let Ok(mut guard) = state().lock() {
        guard.enabled = s.browser_extensions_enabled;
        guard.allowed_ids = collect_allowed_ids(s.browser_extensions_enabled, &s.browser_extensions, &guard.statuses);
        guard.initialized = true;
    }
}

/// 面板浏览器创建页签时查询：当前是否应该走扩展隔离环境。
pub(crate) fn is_enabled() -> bool {
    if !cfg!(target_os = "windows") {
        return false;
    }
    let Ok(mut guard) = state().lock() else {
        return false;
    };
    ensure_cache_loaded(&mut guard);
    guard.enabled
}

/// 导航白名单用：当前允许放行 `chrome-extension://<id>/` 的扩展 ID 列表（全小写）。
pub(crate) fn allowed_ids() -> Vec<String> {
    if !cfg!(target_os = "windows") {
        return Vec::new();
    }
    let Ok(mut guard) = state().lock() else {
        return Vec::new();
    };
    ensure_cache_loaded(&mut guard);
    if !guard.enabled {
        return Vec::new();
    }
    guard.allowed_ids.clone()
}

/// 独立 WebView2 用户数据目录，与 `main` / `chat` / `bpbar-*` 彻底隔离。
pub(crate) fn ext_data_directory(app: &tauri::AppHandle) -> Option<PathBuf> {
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join(EXT_PROFILE_DIR))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn managed_file_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join(MANAGED_FILE))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn load_managed_versions(app: &tauri::AppHandle) -> HashMap<String, String> {
    if let Ok(mut guard) = state().lock() {
        if let Some(map) = guard.managed_versions.as_ref() {
            return map.clone();
        }
        let loaded = managed_file_path(app)
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<HashMap<String, String>>(&text).ok())
            .unwrap_or_default();
        guard.managed_versions = Some(loaded.clone());
        return loaded;
    }
    HashMap::new()
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn save_managed_versions(app: &tauri::AppHandle, map: &HashMap<String, String>) {
    if let Ok(mut guard) = state().lock() {
        guard.managed_versions = Some(map.clone());
    }
    let Some(path) = managed_file_path(app) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(body) = serde_json::to_string_pretty(map) {
        let _ = std::fs::write(path, body);
    }
}

fn collect_allowed_ids(
    enabled: bool,
    entries: &[BrowserExtensionEntry],
    statuses: &HashMap<String, RuntimeStatus>,
) -> Vec<String> {
    if !enabled {
        return Vec::new();
    }
    let mut set = HashSet::new();
    for entry in entries.iter().filter(|e| e.enabled) {
        if let Some(id) = entry.id.as_deref() {
            let lower = id.to_ascii_lowercase();
            if is_valid_ext_id(&lower) {
                set.insert(lower);
            }
        }
        let key = entry_key(entry);
        if let Some(RuntimeStatus::Loaded { id, .. }) = statuses.get(&key) {
            let lower = id.to_ascii_lowercase();
            if is_valid_ext_id(&lower) {
                set.insert(lower);
            }
        }
    }
    let mut out: Vec<String> = set.into_iter().collect();
    out.sort();
    out
}

pub(crate) fn is_valid_ext_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// 按 Chromium 规则把 `manifest.json` 里的 base64 公钥（DER SPKI）算成 32 位 `a..p` 扩展 ID。
pub(crate) fn extension_id_from_key(b64_key: &str) -> Option<String> {
    let cleaned: String = b64_key.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .ok()?;
    let digest = Sha256::digest(&bytes);
    let mut id = String::with_capacity(32);
    for byte in &digest[..16] {
        id.push((b'a' + (byte >> 4)) as char);
        id.push((b'a' + (byte & 0x0f)) as char);
    }
    Some(id)
}

fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Option<Vec<u64>> {
        let base = s.split('_').next().unwrap_or(s);
        let parts: Vec<u64> = base.split('.').map(|p| p.parse::<u64>().ok()).collect::<Option<_>>()?;
        (!parts.is_empty()).then_some(parts)
    };
    match (parse(a), parse(b)) {
        (Some(pa), Some(pb)) => {
            let len = pa.len().max(pb.len());
            for i in 0..len {
                let ord = pa.get(i).copied().unwrap_or(0).cmp(&pb.get(i).copied().unwrap_or(0));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            a.cmp(b)
        }
        _ => a.cmp(b),
    }
}

fn resolve_localized_name(dir: &Path, raw: &str, default_locale: Option<&str>) -> String {
    let Some(msg_key) = raw.strip_prefix("__MSG_").and_then(|s| s.strip_suffix("__")) else {
        return raw.to_string();
    };
    if msg_key.is_empty() {
        return raw.to_string();
    }
    let mut locales = vec!["zh_CN", "zh-CN", "zh", "en", "en_US"];
    if let Some(def) = default_locale.filter(|d| !d.is_empty()) {
        if !locales.iter().any(|l| l.eq_ignore_ascii_case(def)) {
            locales.push(def);
        }
    }
    let target_lower = msg_key.to_ascii_lowercase();
    for locale in locales {
        let file = dir.join("_locales").join(locale).join("messages.json");
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(obj) = value.as_object() else {
            continue;
        };
        let found = obj
            .get(msg_key)
            .or_else(|| obj.iter().find(|(k, _)| k.to_ascii_lowercase() == target_lower).map(|(_, v)| v));
        if let Some(msg) = found
            .and_then(|v| v.get("message"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return msg.to_string();
        }
    }
    raw.to_string()
}

/// 校验扩展内部相对页路径，挡掉协议头、`\` 和 `..` 目录穿越。
pub(crate) fn resolve_open_page(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains("://")
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    let stripped = trimmed.trim_start_matches("./").trim_start_matches('/');
    if stripped.is_empty() {
        return None;
    }
    let (path_part, rest) = match stripped.find(['?', '#']) {
        Some(idx) => (&stripped[..idx], &stripped[idx..]),
        None => (stripped, ""),
    };
    if path_part.is_empty() {
        return None;
    }
    for comp in Path::new(path_part).components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return None;
        }
    }
    Some(format!("{path_part}{rest}"))
}

fn inspect_extension_dir(dir: &Path) -> Result<ManifestInfo, String> {
    if !dir.is_dir() {
        return Err("browser_ext/bad_dir".into());
    }
    let manifest_path = dir.join("manifest.json");
    if !manifest_path.is_file() {
        return Err("browser_ext/bad_dir".into());
    }
    let text = std::fs::read_to_string(&manifest_path).map_err(|_| "browser_ext/bad_manifest".to_string())?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| "browser_ext/bad_manifest".to_string())?;
    let mv = json.get("manifest_version").and_then(serde_json::Value::as_u64);
    if !matches!(mv, Some(2 | 3)) {
        return Err("browser_ext/bad_manifest".into());
    }
    let default_locale = json.get("default_locale").and_then(serde_json::Value::as_str);
    let raw_name = json
        .get("name")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or("browser_ext/bad_manifest")?;
    let name = resolve_localized_name(dir, raw_name, default_locale);
    let version = json
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let key_str = json.get("key").and_then(serde_json::Value::as_str);
    let key_id = key_str.and_then(extension_id_from_key);
    let has_key = key_id.is_some();

    let options_page = json
        .get("options_ui")
        .and_then(|v| v.get("page"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| json.get("options_page").and_then(serde_json::Value::as_str))
        .and_then(resolve_open_page);
    let popup_page = json
        .get("action")
        .and_then(|v| v.get("default_popup"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            json.get("browser_action")
                .and_then(|v| v.get("default_popup"))
                .and_then(serde_json::Value::as_str)
        })
        .and_then(resolve_open_page);
    let uses_side_panel = json.get("side_panel").is_some()
        || json
            .get("permissions")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("sidePanel")));

    Ok(ManifestInfo {
        name,
        version,
        has_key,
        key_id,
        open_page: options_page.or(popup_page),
        uses_side_panel,
    })
}

fn scan_key(source: &str, profile: &str, id: &str) -> String {
    format!("{source}:{profile}:{}", id.to_ascii_lowercase())
}

fn normalize_path_key(path: &Path) -> String {
    strip_verbatim_prefix(&path.to_string_lossy())
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn strip_verbatim_prefix(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    }
}

fn custom_key(path: &Path) -> String {
    format!("custom:{}", normalize_path_key(path))
}

fn entry_key(entry: &BrowserExtensionEntry) -> String {
    match entry.source.as_str() {
        "custom" => {
            let p = entry.path.as_deref().unwrap_or("");
            custom_key(Path::new(p))
        }
        source => scan_key(
            source,
            entry.profile.as_deref().unwrap_or("Default"),
            entry.id.as_deref().unwrap_or(""),
        ),
    }
}

fn is_browser_profile_dir(name: &str) -> bool {
    name == "Default" || name.starts_with("Profile ")
}

fn scan_browser_root(source: &str, root: &Path) -> Vec<DiscoveredExtension> {
    let Ok(profiles) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for profile_entry in profiles.flatten() {
        let profile_path = profile_entry.path();
        if !profile_path.is_dir() {
            continue;
        }
        let Some(profile_name) = profile_path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !is_browser_profile_dir(profile_name) {
            continue;
        }
        let ext_root = profile_path.join("Extensions");
        let Ok(ids) = std::fs::read_dir(ext_root) else {
            continue;
        };
        for id_entry in ids.flatten() {
            let id_path = id_entry.path();
            if !id_path.is_dir() {
                continue;
            }
            let Some(ext_id) = id_path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_ascii_lowercase)
            else {
                continue;
            };
            if !is_valid_ext_id(&ext_id) {
                continue;
            }
            let Ok(versions) = std::fs::read_dir(id_path) else {
                continue;
            };
            let mut best: Option<(String, PathBuf, ManifestInfo)> = None;
            for ver_entry in versions.flatten() {
                let ver_path = ver_entry.path();
                let Some(ver_name) = ver_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Ok(manifest) = inspect_extension_dir(&ver_path) else {
                    continue;
                };
                let ver_key = if manifest.version.is_empty() {
                    ver_name.to_string()
                } else {
                    manifest.version.clone()
                };
                let take = best
                    .as_ref()
                    .is_none_or(|(prev, _, _)| compare_versions(&ver_key, prev) == std::cmp::Ordering::Greater);
                if take {
                    best = Some((ver_key, ver_path, manifest));
                }
            }
            if let Some((_, path, manifest)) = best {
                found.push(DiscoveredExtension {
                    key: scan_key(source, profile_name, &ext_id),
                    source: source.to_string(),
                    id: ext_id,
                    profile: profile_name.to_string(),
                    path,
                    manifest,
                });
            }
        }
    }
    found
}

#[cfg(target_os = "windows")]
fn browser_roots() -> Vec<(&'static str, PathBuf)> {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let local = PathBuf::from(local);
    vec![
        ("edge", local.join("Microsoft").join("Edge").join("User Data")),
        ("chrome", local.join("Google").join("Chrome").join("User Data")),
    ]
}

#[cfg(not(target_os = "windows"))]
fn browser_roots() -> Vec<(&'static str, PathBuf)> {
    Vec::new()
}

fn discover_all() -> Vec<DiscoveredExtension> {
    let mut all = Vec::new();
    for (source, root) in browser_roots() {
        all.extend(scan_browser_root(source, &root));
    }
    all.sort_by(|a, b| {
        a.manifest
            .name
            .to_ascii_lowercase()
            .cmp(&b.manifest.name.to_ascii_lowercase())
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.profile.cmp(&b.profile))
    });
    all
}

fn validate_custom_dir(raw: &str) -> Result<(PathBuf, ManifestInfo), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("browser_ext/bad_dir".into());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_dir() {
        return Err("browser_ext/bad_dir".into());
    }
    let canonical = std::fs::canonicalize(&path).unwrap_or(path);
    let clean = PathBuf::from(strip_verbatim_prefix(&canonical.to_string_lossy()));
    if clean.parent().is_none() {
        return Err("browser_ext/bad_dir".into());
    }
    let manifest = inspect_extension_dir(&clean)?;
    Ok((clean, manifest))
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn resolve_enabled_targets(s: &settings::Settings) -> Vec<ResolvedTarget> {
    if !s.browser_extensions_enabled {
        return Vec::new();
    }
    let discovered: HashMap<String, DiscoveredExtension> = discover_all()
        .into_iter()
        .map(|ext| (ext.key.clone(), ext))
        .collect();
    let mut out = Vec::new();
    for entry in s.browser_extensions.iter().filter(|e| e.enabled) {
        let key = entry_key(entry);
        if entry.source == "custom" {
            let Some(raw) = entry.path.as_deref() else {
                continue;
            };
            let Ok((path, manifest)) = validate_custom_dir(raw) else {
                continue;
            };
            let expected_id = entry
                .id
                .as_deref()
                .map(str::to_ascii_lowercase)
                .filter(|id| is_valid_ext_id(id))
                .or(manifest.key_id);
            out.push(ResolvedTarget {
                key,
                expected_id,
                path,
                version: manifest.version,
            });
        } else if let Some(ext) = discovered.get(&key) {
            out.push(ResolvedTarget {
                key,
                expected_id: Some(ext.id.clone()),
                path: ext.path.clone(),
                version: ext.manifest.version.clone(),
            });
        }
    }
    out
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
struct ProfileDiff {
    to_add: Vec<ResolvedTarget>,
    to_enable: Vec<(String, String, String)>, // (entry_key, id, version)
    to_remove: Vec<String>,
    already_loaded: Vec<(String, String, String)>,
}

/// 纯函数：比对 Profile 当前已装扩展与目标集合。只移除 `managed` 里登记过的 ID，
/// 确保永远不会碰 WebView2 自带的 Clipboard / PDF Viewer 等内置扩展。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn compute_profile_diff(
    installed: &[(String, bool)],
    targets: &[ResolvedTarget],
    managed: &HashMap<String, String>,
) -> ProfileDiff {
    let installed_map: HashMap<String, bool> = installed
        .iter()
        .map(|(id, en)| (id.to_ascii_lowercase(), *en))
        .collect();
    let mut target_ids = HashSet::new();
    let mut to_add = Vec::new();
    let mut to_enable = Vec::new();
    let mut already_loaded = Vec::new();

    for target in targets {
        let Some(id) = target.expected_id.as_deref().map(str::to_ascii_lowercase) else {
            to_add.push(target.clone());
            continue;
        };
        target_ids.insert(id.clone());
        match installed_map.get(&id).copied() {
            None => to_add.push(target.clone()),
            Some(is_enabled) => {
                let ver_matches = managed.get(&id).is_some_and(|v| v == &target.version);
                if !ver_matches {
                    to_add.push(target.clone());
                } else if !is_enabled {
                    to_enable.push((target.key.clone(), id, target.version.clone()));
                } else {
                    already_loaded.push((target.key.clone(), id, target.version.clone()));
                }
            }
        }
    }

    let mut to_remove: Vec<String> = installed_map
        .keys()
        .filter(|id| managed.contains_key(*id) && !target_ids.contains(*id))
        .cloned()
        .collect();
    to_remove.sort();

    ProfileDiff {
        to_add,
        to_enable,
        to_remove,
        already_loaded,
    }
}

fn status_fields(status: Option<&RuntimeStatus>) -> (&'static str, Option<String>) {
    match status {
        Some(RuntimeStatus::Pending) => ("pending", None),
        Some(RuntimeStatus::Loaded { .. }) => ("loaded", None),
        Some(RuntimeStatus::Failed { error }) => ("failed", Some(error.clone())),
        None => ("idle", None),
    }
}

fn build_list_dto() -> BrowserExtensionListDto {
    let supported = cfg!(target_os = "windows");
    let s = settings::load_settings();
    refresh_cache_from(&s);
    if !supported {
        return BrowserExtensionListDto {
            supported: false,
            enabled: false,
            extensions: Vec::new(),
        };
    }

    let discovered = discover_all();
    let saved_map: HashMap<String, &BrowserExtensionEntry> = s
        .browser_extensions
        .iter()
        .map(|entry| (entry_key(entry), entry))
        .collect();
    let statuses = state()
        .lock()
        .ok()
        .map(|g| g.statuses.clone())
        .unwrap_or_default();

    let mut extensions = Vec::new();
    for ext in discovered {
        let enabled = saved_map.get(&ext.key).is_some_and(|e| e.enabled);
        let (status, error) = status_fields(enabled.then(|| statuses.get(&ext.key)).flatten());
        extensions.push(BrowserExtensionDto {
            key: ext.key,
            source: ext.source,
            id: Some(ext.id),
            profile: Some(ext.profile),
            path: strip_verbatim_prefix(&ext.path.to_string_lossy()),
            name: ext.manifest.name,
            version: ext.manifest.version,
            enabled,
            has_key: ext.manifest.has_key,
            has_open_page: ext.manifest.open_page.is_some(),
            uses_side_panel: ext.manifest.uses_side_panel,
            status,
            error,
        });
    }

    for entry in s.browser_extensions.iter().filter(|e| e.source == "custom") {
        let raw_path = entry.path.clone().unwrap_or_default();
        let key = entry_key(entry);
        match validate_custom_dir(&raw_path) {
            Ok((path, manifest)) => {
                let loaded_id = match statuses.get(&key) {
                    Some(RuntimeStatus::Loaded { id, .. }) => Some(id.clone()),
                    _ => None,
                };
                let id = loaded_id.or_else(|| entry.id.clone()).or(manifest.key_id);
                let (status, error) =
                    status_fields(entry.enabled.then(|| statuses.get(&key)).flatten());
                extensions.push(BrowserExtensionDto {
                    key,
                    source: "custom".into(),
                    id,
                    profile: None,
                    path: strip_verbatim_prefix(&path.to_string_lossy()),
                    name: manifest.name,
                    version: manifest.version,
                    enabled: entry.enabled,
                    has_key: manifest.has_key,
                    has_open_page: manifest.open_page.is_some(),
                    uses_side_panel: manifest.uses_side_panel,
                    status,
                    error,
                });
            }
            Err(err) => {
                let fallback_name = Path::new(&raw_path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| raw_path.clone());
                extensions.push(BrowserExtensionDto {
                    key,
                    source: "custom".into(),
                    id: entry.id.clone(),
                    profile: None,
                    path: raw_path,
                    name: fallback_name,
                    version: String::new(),
                    enabled: entry.enabled,
                    has_key: false,
                    has_open_page: false,
                    uses_side_panel: false,
                    status: "failed",
                    error: Some(err),
                });
            }
        }
    }

    BrowserExtensionListDto {
        supported: true,
        enabled: s.browser_extensions_enabled,
        extensions,
    }
}

fn emit_changed(app: &tauri::AppHandle) {
    let _ = app.emit("browser-extensions-changed", ());
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2BrowserExtension, ICoreWebView2BrowserExtensionEnableCompletedHandler,
        ICoreWebView2BrowserExtensionRemoveCompletedHandler, ICoreWebView2Profile7,
        ICoreWebView2_13,
    };
    use webview2_com::{
        take_pwstr, ProfileAddBrowserExtensionCompletedHandler,
        ProfileGetBrowserExtensionsCompletedHandler,
    };
    use windows::core::{BOOL, HSTRING, Interface, PWSTR};

    thread_local! {
        static SYNC_IN_FLIGHT: Cell<bool> = const { Cell::new(false) };
        static QUEUED_NAV: RefCell<Vec<(tauri::Webview, Url)>> = const { RefCell::new(Vec::new()) };
    }

    fn flush_queued_nav() {
        let items: Vec<(tauri::Webview, Url)> =
            QUEUED_NAV.with(|q| std::mem::take(&mut *q.borrow_mut()));
        for (wv, url) in items {
            let _ = wv.navigate(url);
        }
    }

    fn record_loaded(app: &tauri::AppHandle, key: String, id: String, version: String, persist_id: bool) {
        let id = id.to_ascii_lowercase();
        let mut managed = load_managed_versions(app);
        managed.insert(id.clone(), version.clone());
        save_managed_versions(app, &managed);

        if persist_id {
            let updated = settings::update_settings(|s| {
                if let Some(entry) = s
                    .browser_extensions
                    .iter_mut()
                    .find(|e| entry_key(e) == key)
                {
                    if entry.id.as_deref() != Some(id.as_str()) {
                        entry.id = Some(id.clone());
                    }
                }
                Ok(s.clone())
            });
            if let Ok(s) = updated {
                refresh_cache_from(&s);
            }
        }
        if let Ok(mut guard) = state().lock() {
            guard.statuses.insert(
                key,
                RuntimeStatus::Loaded {
                    id: id.clone(),
                    version,
                },
            );
            if guard.enabled && is_valid_ext_id(&id) && !guard.allowed_ids.contains(&id) {
                guard.allowed_ids.push(id);
                guard.allowed_ids.sort();
            }
        }
        emit_changed(app);
    }

    fn record_failed(app: &tauri::AppHandle, key: String, error: String) {
        if let Ok(mut guard) = state().lock() {
            guard.statuses.insert(key, RuntimeStatus::Failed { error });
        }
        emit_changed(app);
    }

    /// 按当前设置同步扩展环境 Profile；若 `navigate_after` 有值，等新增扩展完成后再导航
    /// （首次点击「打开设置」时直接 Navigate `chrome-extension://` 会先于安装完成而失败）。
    pub(super) fn sync_profile(
        app: &tauri::AppHandle,
        webview: &tauri::Webview,
        navigate_after: Option<Url>,
    ) {
        let targets = resolve_enabled_targets(&settings::load_settings());
        let app = app.clone();
        let wv = webview.clone();
        let nav_wv = webview.clone();
        let _ = webview.with_webview(move |platform| {
            if SYNC_IN_FLIGHT.with(|f| f.get()) {
                if let Some(url) = navigate_after {
                    QUEUED_NAV.with(|q| q.borrow_mut().push((nav_wv, url)));
                }
                return;
            }
            let started = (|| -> windows::core::Result<()> {
                // SAFETY: with_webview 保证闭包在主线程执行，controller 是活的 COM 指针。
                let core = unsafe { platform.controller().CoreWebView2()? };
                let profile: ICoreWebView2Profile7 =
                    unsafe { core.cast::<ICoreWebView2_13>()?.Profile()?.cast()? };
                SYNC_IN_FLIGHT.with(|f| f.set(true));
                let app_cb = app.clone();
                let profile_cb = profile.clone();
                let nav_opt = Rc::new(RefCell::new(navigate_after));
                let nav_for_get = nav_opt.clone();
                let wv_for_get = wv.clone();
                let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
                    move |hr, list_opt| {
                        let finish_now = || {
                            SYNC_IN_FLIGHT.with(|f| f.set(false));
                            if let Some(url) = nav_for_get.borrow_mut().take() {
                                let _ = wv_for_get.navigate(url);
                            }
                            flush_queued_nav();
                        };
                        if hr.is_err() {
                            finish_now();
                            return Ok(());
                        }
                        let Some(list) = list_opt else {
                            finish_now();
                            return Ok(());
                        };
                        let mut installed_meta: Vec<(String, bool)> = Vec::new();
                        let mut installed_objs: HashMap<String, ICoreWebView2BrowserExtension> =
                            HashMap::new();
                        let mut count = 0u32;
                        unsafe {
                            let _ = list.Count(&mut count);
                            for i in 0..count {
                                if let Ok(item) = list.GetValueAtIndex(i) {
                                    let mut id = PWSTR::null();
                                    let mut enabled = BOOL::default();
                                    let _ = item.Id(&mut id);
                                    let _ = item.IsEnabled(&mut enabled);
                                    let id = take_pwstr(id).to_ascii_lowercase();
                                    installed_meta.push((id.clone(), enabled.as_bool()));
                                    installed_objs.insert(id, item);
                                }
                            }
                        }

                        let mut managed = load_managed_versions(&app_cb);
                        let diff = compute_profile_diff(&installed_meta, &targets, &managed);

                        for (key, id, version) in diff.already_loaded {
                            if let Ok(mut guard) = state().lock() {
                                guard
                                    .statuses
                                    .insert(key, RuntimeStatus::Loaded { id, version });
                            }
                        }
                        for (key, id, version) in diff.to_enable {
                            if let Some(obj) = installed_objs.get(&id) {
                                let no_cb: Option<&ICoreWebView2BrowserExtensionEnableCompletedHandler> = None;
                                let _ = unsafe { obj.Enable(true, no_cb) };
                                record_loaded(&app_cb, key, id, version, false);
                            }
                        }
                        let mut managed_changed = false;
                        for id in diff.to_remove {
                            if let Some(obj) = installed_objs.get(&id) {
                                let no_cb: Option<&ICoreWebView2BrowserExtensionRemoveCompletedHandler> = None;
                                let _ = unsafe { obj.Remove(no_cb) };
                                managed.remove(&id);
                                managed_changed = true;
                            }
                        }
                        if managed_changed {
                            save_managed_versions(&app_cb, &managed);
                        }

                        if diff.to_add.is_empty() {
                            emit_changed(&app_cb);
                            finish_now();
                            return Ok(());
                        }

                        let pending = Rc::new(Cell::new(diff.to_add.len()));
                        for target in diff.to_add {
                            if let Ok(mut guard) = state().lock() {
                                guard
                                    .statuses
                                    .insert(target.key.clone(), RuntimeStatus::Pending);
                            }
                            let key = target.key.clone();
                            let ver = target.version.clone();
                            let persist_id = target.expected_id.is_none();
                            let app_add = app_cb.clone();
                            let pending_cb = pending.clone();
                            let nav_cb = nav_for_get.clone();
                            let wv_cb = wv_for_get.clone();
                            let path_hs = HSTRING::from(target.path.as_os_str());
                            let add_handler = ProfileAddBrowserExtensionCompletedHandler::create(
                                Box::new(move |hr, ext_opt| {
                                    match (hr, ext_opt) {
                                        (Ok(()), Some(ext)) => {
                                            let mut id = PWSTR::null();
                                            let _ = unsafe { ext.Id(&mut id) };
                                            let id = take_pwstr(id);
                                            record_loaded(&app_add, key, id, ver, persist_id);
                                        }
                                        (Err(e), _) => {
                                            let reason = format!(
                                                "0x{:08x}: {}",
                                                e.code().0 as u32,
                                                e.message()
                                            );
                                            record_failed(&app_add, key, reason);
                                        }
                                        (Ok(()), None) => {
                                            record_failed(
                                                &app_add,
                                                key,
                                                "browser_ext/load_failed".into(),
                                            );
                                        }
                                    }
                                    let left = pending_cb.get().saturating_sub(1);
                                    pending_cb.set(left);
                                    if left == 0 {
                                        SYNC_IN_FLIGHT.with(|f| f.set(false));
                                        if let Some(url) = nav_cb.borrow_mut().take() {
                                            let _ = wv_cb.navigate(url);
                                        }
                                        flush_queued_nav();
                                    }
                                    Ok(())
                                }),
                            );
                            if let Err(e) =
                                unsafe { profile_cb.AddBrowserExtension(&path_hs, &add_handler) }
                            {
                                record_failed(
                                    &app_cb,
                                    target.key,
                                    format!("0x{:08x}: {}", e.code().0 as u32, e.message()),
                                );
                                let left = pending.get().saturating_sub(1);
                                pending.set(left);
                                if left == 0 {
                                    finish_now();
                                }
                            }
                        }
                        emit_changed(&app_cb);
                        Ok(())
                    },
                ));
                unsafe { profile.GetBrowserExtensions(&handler) }
            })();
            if let Err(error) = started {
                SYNC_IN_FLIGHT.with(|f| f.set(false));
                eprintln!("[browser_ext] 同步扩展失败：{error}");
                flush_queued_nav();
            }
        });
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn sync_profile(
    app: &tauri::AppHandle,
    webview: &tauri::Webview,
    navigate_after: Option<Url>,
) {
    imp::sync_profile(app, webview, navigate_after);
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn sync_profile(
    _app: &tauri::AppHandle,
    _webview: &tauri::Webview,
    _navigate_after: Option<Url>,
) {
}

#[tauri::command]
pub(crate) async fn browser_ext_list() -> Result<BrowserExtensionListDto, String> {
    tauri::async_runtime::spawn_blocking(build_list_dto)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn browser_ext_set_enabled(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<BrowserExtensionListDto, String> {
    if enabled && !cfg!(target_os = "windows") {
        return Err("browser_ext/not_supported".into());
    }
    let dto = tauri::async_runtime::spawn_blocking(move || -> Result<BrowserExtensionListDto, String> {
        let updated = settings::update_settings(|s| {
            s.browser_extensions_enabled = enabled;
            Ok(s.clone())
        })?;
        refresh_cache_from(&updated);
        Ok(build_list_dto())
    })
    .await
    .map_err(|e| e.to_string())??;
    emit_changed(&app);
    Ok(dto)
}

#[tauri::command]
pub(crate) async fn browser_ext_toggle(
    app: tauri::AppHandle,
    key: String,
    enabled: bool,
) -> Result<BrowserExtensionListDto, String> {
    if !cfg!(target_os = "windows") {
        return Err("browser_ext/not_supported".into());
    }
    let dto = tauri::async_runtime::spawn_blocking(move || -> Result<BrowserExtensionListDto, String> {
        let discovered = discover_all();
        let updated = settings::update_settings(|s| {
            if let Some(existing) = s.browser_extensions.iter_mut().find(|e| entry_key(e) == key) {
                existing.enabled = enabled;
            } else if let Some(ext) = discovered.into_iter().find(|e| e.key == key) {
                s.browser_extensions.push(BrowserExtensionEntry {
                    source: ext.source,
                    id: Some(ext.id),
                    profile: Some(ext.profile),
                    path: None,
                    enabled,
                });
            } else {
                return Err("browser_ext/not_found".into());
            }
            Ok(s.clone())
        })?;
        refresh_cache_from(&updated);
        if !enabled {
            if let Ok(mut guard) = state().lock() {
                guard.statuses.remove(&key);
            }
        }
        Ok(build_list_dto())
    })
    .await
    .map_err(|e| e.to_string())??;
    emit_changed(&app);
    Ok(dto)
}

#[tauri::command]
pub(crate) async fn browser_ext_add_custom(
    app: tauri::AppHandle,
    path: String,
) -> Result<BrowserExtensionListDto, String> {
    if !cfg!(target_os = "windows") {
        return Err("browser_ext/not_supported".into());
    }
    let dto = tauri::async_runtime::spawn_blocking(move || -> Result<BrowserExtensionListDto, String> {
        let (clean_path, manifest) = validate_custom_dir(&path)?;
        let key = custom_key(&clean_path);
        let updated = settings::update_settings(|s| {
            if let Some(existing) = s.browser_extensions.iter_mut().find(|e| entry_key(e) == key) {
                existing.enabled = true;
                if existing.id.is_none() {
                    existing.id = manifest.key_id.clone();
                }
            } else {
                s.browser_extensions.push(BrowserExtensionEntry {
                    source: "custom".into(),
                    id: manifest.key_id.clone(),
                    profile: None,
                    path: Some(strip_verbatim_prefix(&clean_path.to_string_lossy())),
                    enabled: true,
                });
            }
            Ok(s.clone())
        })?;
        refresh_cache_from(&updated);
        Ok(build_list_dto())
    })
    .await
    .map_err(|e| e.to_string())??;
    emit_changed(&app);
    Ok(dto)
}

#[tauri::command]
pub(crate) async fn browser_ext_remove_custom(
    app: tauri::AppHandle,
    key: String,
) -> Result<BrowserExtensionListDto, String> {
    if !cfg!(target_os = "windows") {
        return Err("browser_ext/not_supported".into());
    }
    let dto = tauri::async_runtime::spawn_blocking(move || -> Result<BrowserExtensionListDto, String> {
        let updated = settings::update_settings(|s| {
            let before = s.browser_extensions.len();
            s.browser_extensions
                .retain(|e| !(e.source == "custom" && entry_key(e) == key));
            if s.browser_extensions.len() == before {
                return Err("browser_ext/not_found".into());
            }
            Ok(s.clone())
        })?;
        refresh_cache_from(&updated);
        if let Ok(mut guard) = state().lock() {
            guard.statuses.remove(&key);
        }
        Ok(build_list_dto())
    })
    .await
    .map_err(|e| e.to_string())??;
    emit_changed(&app);
    Ok(dto)
}

#[tauri::command]
pub(crate) async fn browser_ext_open_page(
    app: tauri::AppHandle,
    key: String,
) -> Result<(), String> {
    if !cfg!(target_os = "windows") {
        return Err("browser_ext/not_supported".into());
    }
    let url = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let s = settings::load_settings();
        if !s.browser_extensions_enabled {
            return Err("browser_ext/disabled".into());
        }
        let Some(entry) = s
            .browser_extensions
            .iter()
            .find(|e| entry_key(e) == key && e.enabled)
        else {
            return Err("browser_ext/not_enabled".into());
        };
        let (ext_id, open_page) = if entry.source == "custom" {
            let raw = entry.path.as_deref().ok_or("browser_ext/bad_dir")?;
            let (_, manifest) = validate_custom_dir(raw)?;
            let loaded_id = state()
                .lock()
                .ok()
                .and_then(|g| match g.statuses.get(&key) {
                    Some(RuntimeStatus::Loaded { id, .. }) => Some(id.clone()),
                    _ => None,
                });
            let id = loaded_id
                .or_else(|| entry.id.clone())
                .or(manifest.key_id)
                .ok_or("browser_ext/not_loaded")?;
            (id, manifest.open_page)
        } else {
            let ext = discover_all()
                .into_iter()
                .find(|e| e.key == key)
                .ok_or("browser_ext/not_found")?;
            (ext.id, ext.manifest.open_page)
        };
        let id = ext_id.to_ascii_lowercase();
        if !is_valid_ext_id(&id) {
            return Err("browser_ext/not_loaded".into());
        }
        let page = open_page.ok_or("browser_ext/no_page")?;
        Ok(format!("chrome-extension://{id}/{page}"))
    })
    .await
    .map_err(|e| e.to_string())??;

    if app.get_window("chat").is_none() {
        return Err("browser_ext/no_chat_window".into());
    }
    crate::window::bring_chat_to_front(&app);
    let _ = app.emit_to(
        tauri::EventTarget::webview("chat"),
        "browser-ext-open-page",
        serde_json::json!({ "url": url }),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "meowo-bext-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn compare_versions_uses_numeric_segments() {
        assert_eq!(
            compare_versions("8.12.51.2", "8.12.9.0"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_versions("1.2", "1.2.0"),
            std::cmp::Ordering::Less
        ); // tie-break string when numerically equal
        assert_eq!(
            compare_versions("8.12.51.2_0", "8.12.50.20_0"),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn extension_id_from_key_maps_sha256_prefix_to_a_through_p() {
        let raw_key = b"meowo-synthetic-extension-public-key";
        let b64 = base64::engine::general_purpose::STANDARD.encode(raw_key);
        let id = extension_id_from_key(&b64).unwrap();
        assert!(is_valid_ext_id(&id));
        assert_eq!(id.len(), 32);
        // 同一份公钥稳定产出同一 ID，空白字符不影响。
        let spaced = format!("  {}\n", b64);
        assert_eq!(extension_id_from_key(&spaced).as_deref(), Some(id.as_str()));
        assert!(!is_valid_ext_id("not-an-id"));
        assert!(!is_valid_ext_id("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"));
    }

    #[test]
    fn resolve_open_page_blocks_traversal_and_schemes() {
        assert_eq!(
            resolve_open_page("./options/index.html?tab=1").as_deref(),
            Some("options/index.html?tab=1")
        );
        assert_eq!(
            resolve_open_page("/popup.html#main").as_deref(),
            Some("popup.html#main")
        );
        assert!(resolve_open_page("../secret.html").is_none());
        assert!(resolve_open_page("https://evil.test/x").is_none());
        assert!(resolve_open_page(r"a\b.html").is_none());
        assert!(resolve_open_page("").is_none());
    }

    #[test]
    fn inspect_and_localize_extension_manifest() {
        let dir = temp_dir("manifest");
        let loc = dir.join("_locales").join("zh_CN");
        std::fs::create_dir_all(&loc).unwrap();
        std::fs::write(
            loc.join("messages.json"),
            r#"{"extName": {"message": "示例扩展"}}"#,
        )
        .unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(b"sample-spki");
        std::fs::write(
            dir.join("manifest.json"),
            format!(
                r#"{{
                    "manifest_version": 3,
                    "name": "__MSG_extname__",
                    "version": "1.2.3",
                    "key": "{b64}",
                    "options_ui": {{ "page": "./options.html" }},
                    "permissions": ["sidePanel", "storage"]
                }}"#
            ),
        )
        .unwrap();
        let info = inspect_extension_dir(&dir).unwrap();
        assert_eq!(info.name, "示例扩展");
        assert_eq!(info.version, "1.2.3");
        assert!(info.has_key);
        assert_eq!(info.open_page.as_deref(), Some("options.html"));
        assert!(info.uses_side_panel);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_custom_dir_rejects_missing_or_invalid_manifest() {
        let empty = temp_dir("empty");
        assert_eq!(
            validate_custom_dir(empty.to_str().unwrap()).err().as_deref(),
            Some("browser_ext/bad_dir")
        );
        std::fs::write(empty.join("manifest.json"), "not json").unwrap();
        assert_eq!(
            validate_custom_dir(empty.to_str().unwrap()).err().as_deref(),
            Some("browser_ext/bad_manifest")
        );
        std::fs::write(
            empty.join("manifest.json"),
            r#"{"manifest_version": 1, "name": "Old"}"#,
        )
        .unwrap();
        assert_eq!(
            validate_custom_dir(empty.to_str().unwrap()).err().as_deref(),
            Some("browser_ext/bad_manifest")
        );
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn scan_browser_root_picks_highest_numeric_version_per_profile() {
        let root = temp_dir("scan");
        let ext_id = "dppgmdbiimibapkepcbdbmkaabgiofem";
        for ver in ["8.12.9.0_0", "8.12.51.2_0", "8.12.50.20_0"] {
            let dir = root
                .join("Default")
                .join("Extensions")
                .join(ext_id)
                .join(ver);
            std::fs::create_dir_all(&dir).unwrap();
            let v = ver.trim_end_matches("_0");
            std::fs::write(
                dir.join("manifest.json"),
                format!(r#"{{"manifest_version":3,"name":"TestExt","version":"{v}"}}"#),
            )
            .unwrap();
        }
        // 非法 ID 目录和无关目录应跳过。
        let junk = root.join("Default").join("Extensions").join("bad-id").join("1.0");
        std::fs::create_dir_all(&junk).unwrap();
        let found = scan_browser_root("edge", &root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, ext_id);
        assert_eq!(found[0].manifest.version, "8.12.51.2");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn compute_profile_diff_never_removes_unmanaged_builtin_extensions() {
        let builtin = "dgiklkfkllikcanfonkcabmbdfmgleag".to_string();
        let kept_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string();
        let old_id = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string();
        let upgrade_id = "cccccccccccccccccccccccccccccccc".to_string();
        let installed = vec![
            (builtin.clone(), true),
            (kept_id.clone(), true),
            (old_id.clone(), true),
            (upgrade_id.clone(), true),
        ];
        let mut managed = HashMap::new();
        managed.insert(kept_id.clone(), "1.0.0".into());
        managed.insert(old_id.clone(), "1.0.0".into());
        managed.insert(upgrade_id.clone(), "2.0.0".into());
        let targets = vec![
            ResolvedTarget {
                key: "k1".into(),
                expected_id: Some(kept_id.clone()),
                path: PathBuf::from("C:/kept"),
                version: "1.0.0".into(),
            },
            ResolvedTarget {
                key: "k2".into(),
                expected_id: Some(upgrade_id.clone()),
                path: PathBuf::from("C:/upgrade"),
                version: "2.1.0".into(),
            },
        ];
        let diff = compute_profile_diff(&installed, &targets, &managed);
        assert_eq!(diff.to_remove, vec![old_id]);
        assert!(!diff.to_remove.contains(&builtin));
        assert_eq!(diff.already_loaded.len(), 1);
        assert_eq!(diff.already_loaded[0].1, kept_id);
        assert_eq!(diff.to_add.len(), 1);
        assert_eq!(diff.to_add[0].key, "k2");
    }

    #[test]
    fn collect_allowed_ids_respects_master_switch_and_valid_ids() {
        let valid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string();
        let entries = vec![
            BrowserExtensionEntry {
                source: "edge".into(),
                id: Some(valid.clone()),
                profile: Some("Default".into()),
                path: None,
                enabled: true,
            },
            BrowserExtensionEntry {
                source: "edge".into(),
                id: Some("bad-id".into()),
                profile: Some("Default".into()),
                path: None,
                enabled: true,
            },
        ];
        let statuses = HashMap::new();
        assert!(collect_allowed_ids(false, &entries, &statuses).is_empty());
        assert_eq!(collect_allowed_ids(true, &entries, &statuses), vec![valid]);
    }
}
