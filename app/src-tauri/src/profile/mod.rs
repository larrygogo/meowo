//! 多账号（profile）的宿主侧：目录、存储、接线、环境变量注入。
//!
//! 隔离模型与「为什么不是轮换凭据」见 [`meowo_agent::profile`]。这里只管把它落地：
//!
//! - **目录**：`~/.meowo/profiles/<agent>/<id>/`。agent 的整个数据目录被搬到这里面。
//! - **默认账号是隐式的**：它不在 `settings.profiles` 里，指向 agent 自己的目录（`~/.claude`），
//!   且**不注入任何环境变量**。于是没建过 profile 的用户零感知——这是整个功能的安全底线。
//! - **接线**：新建 profile 时给它的数据目录挂一遍 hooks（复用 `wire_hooks`，只是换个 data_dir）。
//! - **注入**：拉起 agent（新建会话 / 恢复会话 / 登录）时，把该 profile 的环境变量塞进终端。

use std::path::PathBuf;

use meowo_agent::WiringContext;

mod share;
mod share_link;
mod share_sync;

/// 一个自定义 profile。默认账号**不在**这个列表里。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Profile {
    /// 目录名，同时也是 id。由 [`slug`] 从展示名派生，只含 `[a-z0-9-]`。
    pub(crate) id: String,
    /// 展示名（用户填的，可以是中文）。
    pub(crate) name: String,
}

/// API 账号的接入配置文件，放在账号私有根目录里（不在 settings.json）：旧版 Meowo 读 settings
/// 时会丢掉不认识的字段、下次落盘就没了，而账号目录只有我们自己会写。有这个文件 = API 账号：
/// 不登录，启动时注入这里的地址、模型和另存的密钥（见 [`env_of`]）。目录、共享和接线与登录账号一样。
const API_FILE: &str = "meowo-api.json";

fn api_path(agent: &str, id: &str) -> PathBuf {
    profile_root(agent, id).join(API_FILE)
}

fn write_api(agent: &str, id: &str, api: &crate::relay::ProfileApi) -> Result<(), String> {
    let path = api_path(agent, id);
    let body = serde_json::to_string_pretty(api).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).map_err(|e| coded("profile/api-write-failed", e))?;
    std::fs::rename(&tmp, &path).map_err(|e| coded("profile/api-write-failed", e))
}

/// 所有 profile 的根：`~/.meowo/profiles`。
fn profiles_root() -> PathBuf {
    crate::db_path().with_file_name("profiles")
}

/// 某个 profile 的私有根目录：`~/.meowo/profiles/<agent>/<id>`。
pub(crate) fn profile_root(agent: &str, id: &str) -> PathBuf {
    profiles_root().join(agent).join(id)
}

/// 某个账号实际使用的数据目录。`id = None` 明确表示 agent 的默认账号，不表示当前活跃账号。
pub(crate) fn data_dir(agent: &str, id: Option<&str>) -> Option<PathBuf> {
    let plugin = meowo_agent::by_id(agent)?;
    match id {
        Some(id) => plugin
            .installation_for_profile(&profile_root(agent, id))
            .map(|installation| installation.data_dir),
        None => plugin
            .default_installation()
            .map(|installation| installation.data_dir),
    }
}

/// 展示名 → 目录名。**这不是美化，是安全边界**：id 会被直接当成目录名拼进路径，若原样使用用户
/// 输入，一个 `../..` 就能让我们在用户的文件系统上乱建目录、甚至让接线写到别处去。
///
/// 只保留 ASCII 字母数字与 `-`/`_`，其余（含中文、斜杠、点）一律折成 `-`；全被折掉则回退 `profile`。
pub(crate) fn slug(name: &str) -> String {
    let s: String = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    // 折叠连续的 '-'，并去掉首尾的。
    let s = s
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() {
        "profile".to_string()
    } else {
        s
    }
}

/// 在已有 id 中取一个不冲突的：`work` → `work-2` → `work-3`…
fn unique_id(existing: &[Profile], base: &str) -> String {
    if !existing.iter().any(|p| p.id == base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|cand| !existing.iter().any(|p| &p.id == cand))
        .unwrap_or_else(|| base.to_string())
}

/// 当前活跃 profile 的 id（None = 默认账号）。
pub(crate) fn active_id(agent: &str) -> Option<String> {
    let s = crate::settings::load_settings();
    active_id_in(&s, agent)
}

/// profile 仍在设置列表中且私有根目录存在。会话恢复前用它拦住“账号已删除、DB 里的旧会话仍
/// 留着 profile id”的情况，避免 agent 在一个空目录里重建出设置页看不见的幽灵账号。
pub(crate) fn exists(agent: &str, id: &str) -> bool {
    let settings = crate::settings::load_settings();
    profile_is_registered_in(&settings, agent, id) && profile_root(agent, id).is_dir()
}

fn profile_is_registered_in(settings: &crate::settings::Settings, agent: &str, id: &str) -> bool {
    settings
        .profiles
        .get(agent)
        .is_some_and(|profiles| profiles.iter().any(|profile| profile.id == id))
}

/// 同上，但从给定的 settings 里取（避免重复读盘）。
fn active_id_in(s: &crate::settings::Settings, agent: &str) -> Option<String> {
    let id = s.active_profile.get(agent)?;
    // 活跃 id 指向一个已被删除的 profile → 视作默认账号，绝不拿着一个不存在的目录去拉起 agent。
    s.profiles
        .get(agent)?
        .iter()
        .any(|p| &p.id == id)
        .then(|| id.clone())
}

/// 当前活跃 profile 的**展示名**（None = 默认账号，前端什么都不显示——没建过 profile 的用户
/// 零感知）。从给定的 settings 里取；active_id_in 已保证 id 在列表中，故能直接取到 name。
pub(crate) fn active_display_name_in(s: &crate::settings::Settings, agent: &str) -> Option<String> {
    let id = active_id_in(s, agent)?;
    let name = s
        .profiles
        .get(agent)?
        .iter()
        .find(|p| p.id == id)?
        .name
        .clone();
    if !name.trim().is_empty() {
        return Some(name);
    }
    if let Some(api) = api_of(agent, &id) {
        return Some(api_label(&api));
    }
    // 照 Orca：账号名是可选的，没起名就显示登录邮箱（「添加账号」直接登录，不先问名字）。
    let email = meowo_agent::by_id(agent)
        .and_then(|p| installation_of(p.id(), &id).and_then(|inst| crate::account::account_in(p.id(), &inst)))
        .and_then(|a| a.email.or(a.display_name).or(a.login_label));
    Some(email.unwrap_or(id))
}

/// [`adopt_orphan_dirs`] 的判据（纯函数，便于测）：目录名是 [`slug`] 的产物、没登记、读得出登录态。
fn orphan_ids(dirs: impl Iterator<Item = String>, registered: &[Profile], logged_in: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = dirs
        .filter(|id| slug(id) == *id && !registered.iter().any(|p| &p.id == id))
        .filter(|id| logged_in(id))
        .collect();
    out.sort();
    out
}

/// 账号目录还在、也登录着，却不在设置的账号列表里：把它登记回来（名字留空 = 显示登录邮箱）。
///
/// 实拍 2026-11-27：本机 `profiles/claude/` 下 6 个账号目录，设置里只登记了 1 个，其中一个带着
/// 有效凭据——用户已经登录好的账号从设置页凭空消失，又没有任何入口找回。目录名必须是 [`slug`]
/// 的产物（防止把用户自己放进来的东西当成账号），且必须读得出登录态：没登录的空目录不登记，
/// 它可能是删到一半的残留。只增不删，不碰目录里的任何文件。返回登记回来的 id。
fn adopt_orphan_dirs(agent: &str) -> Vec<String> {
    let Some(plugin) = meowo_agent::by_id(agent) else { return Vec::new() };
    if plugin.profile().is_none() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(profiles_root().join(agent)) else { return Vec::new() };
    let settings = crate::settings::load_settings();
    let dirs = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned());
    let registered = settings.profiles.get(agent).map(Vec::as_slice).unwrap_or_default();
    let candidates = orphan_ids(dirs, registered, |id| {
        installation_of(plugin.id(), id).and_then(|inst| crate::account::account_in(plugin.id(), &inst)).is_some()
    });
    if candidates.is_empty() {
        return Vec::new();
    }
    let adopted = crate::settings::update_settings(|s| {
        let list = s.profiles.entry(agent.to_string()).or_default();
        let mut added = Vec::new();
        for id in &candidates {
            if !list.iter().any(|p| &p.id == id) {
                list.push(Profile { id: id.clone(), name: String::new() });
                added.push(id.clone());
            }
        }
        Ok::<_, String>(added)
    })
    .unwrap_or_default();
    for id in &adopted {
        eprintln!("Meowo profile[{agent}/{id}]: 账号目录在且已登录、设置里却没登记，已登记回来");
        if let Some(reason) = wire_profile(plugin.id(), id) {
            eprintln!("Meowo profile[{agent}/{id}]: 接线未完成（{reason:?}），可稍后手动修复");
        }
        sync_user_extensions(agent, id);
    }
    adopted
}

/// 会话属于哪个账号——由 meowo 拉起 agent 时注入，reporter 作为 agent 的 hook 子进程会继承它，
/// 据此把会话绑到该 profile 上（`sessions.profile`）。恢复会话时才能回到**同一个**账号。
///
/// 用户自己在终端里敲 `claude`（不经 meowo）时没有这个变量 → 会话记成默认账号，正确。
pub(crate) const PROFILE_ENV: &str = "MEOWO_PROFILE";

/// 拉起该 agent 时要注入的 profile 环境变量。**默认账号 → 空**（什么都不注入）。
///
/// 这是 profile 生效的**唯一**途径：新建会话、恢复会话、拉起登录，三条路径都必须带上它，
/// 漏一条就会静默用错账号——而且不会有任何报错，用户只会发现自己莫名其妙在用另一个身份。
pub(crate) fn env_of(agent: meowo_agent::AgentId, id: Option<&str>) -> Vec<(String, String)> {
    let Some(id) = id else { return Vec::new() };
    let Some(plugin) = meowo_agent::by_id(agent.as_str()) else {
        return Vec::new();
    };
    let Some(inst) = plugin.installation_for_profile(&profile_root(agent.as_str(), id)) else {
        // 该 agent 不支持多账号（antigravity）→ 一个变量都不注入。绝不注入半套：
        // 只给 MEOWO_PROFILE 而不给隔离变量，会把一个跑在**默认账号**上的会话记成 profile 的。
        return Vec::new();
    };
    let mut env = inst.profile_env();
    env.push((PROFILE_ENV.to_string(), id.to_string()));
    if let Some(api) = api_of(agent.as_str(), id) {
        env.extend(crate::relay::profile_api_env(agent.as_str(), id, &api));
    }
    env
}

/// 该账号的 API 接入配置（登录账号 → None）。id 先过 [`slug`] 口径：它会被拼进路径。
pub(crate) fn api_of(agent: &str, id: &str) -> Option<crate::relay::ProfileApi> {
    if slug(id) != id {
        return None;
    }
    let raw = std::fs::read_to_string(api_path(agent, id)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// 当前活跃账号是不是 API 账号（用量、登录态显示据此改口径）。
pub(crate) fn active_is_api(agent: &str) -> bool {
    active_id(agent).is_some_and(|id| api_of(agent, &id).is_some())
}

/// 指定账号是不是 API 账号。`None`（默认账号）永远不是。
pub(crate) fn is_api(agent: &str, id: Option<&str>) -> bool {
    id.is_some_and(|id| api_of(agent, id).is_some())
}

/// API 账号没起名时显示的名字：地址的主机名。
fn api_label(api: &crate::relay::ProfileApi) -> String {
    url::Url::parse(api.base_url.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| api.base_url.clone())
}

/// 某 profile 的安装实况（读它的登录态、给它接线都用它）。`None` = 默认账号或该 agent 不支持多账号。
pub(crate) fn installation_of(
    agent: meowo_agent::AgentId,
    id: &str,
) -> Option<meowo_agent::Installation> {
    meowo_agent::by_id(agent.as_str())?.installation_for_profile(&profile_root(agent.as_str(), id))
}

/// 某 agent 所有**已建且目录还在**的账号的数据目录（不含默认账号）。
pub(crate) fn existing_data_dirs(agent: &str) -> Vec<PathBuf> {
    let s = crate::settings::load_settings();
    s.profiles
        .get(agent)
        .into_iter()
        .flatten()
        .filter_map(|p| data_dir(agent, Some(&p.id)))
        .filter(|d| d.is_dir())
        .collect()
}

/// 把默认账号里用户自己装的东西带进这个账号：[`sync_shared`] 的全部内容，外加 Lead 工作流。
///
/// 建号时与每次启动（[`crate::setup`] 的 profile 接线）各调一次——后者负责补上老账号，
/// 以及用户在默认目录里新装的东西。best-effort：失败只留日志，不影响建号与接线。
pub(crate) fn sync_user_extensions(agent: &str, id: &str) {
    sync_shared(agent, id);
    if agent == meowo_agent::id::CLAUDE.as_str() {
        if let Some(dir) = data_dir(agent, Some(id)) {
            crate::lead::install_into_profile_if_enabled(&dir);
        }
    }
}

/// 把默认账号里用户配置的东西同步进这个账号：该 agent 在 [`meowo_agent::ProfileSpec::share`] 里
/// 声明的条目（Claude 照 Orca 共享整个默认目录与会话历史，见 [`share_sync`]）；没有整目录共享的
/// agent 另外逐个链接 skill（见 [`share`]）。
///
/// 除建号和启动外，**每次在该账号里拉起 agent 之前**也调一次（见
/// [`crate::terminal::prepare_launch_profile`]）：用户在默认目录里改了设置，下一个会话就能用上。
/// 无变化时只读不写。best-effort：失败只留日志，绝不挡住会话启动。
pub(crate) fn sync_shared(agent: &str, id: &str) {
    let Some(plugin) = meowo_agent::by_id(agent) else { return };
    let (Some(default_data), Some(profile_data)) = (data_dir(agent, None), data_dir(agent, Some(id))) else {
        return;
    };
    // 账号目录不在（用户手删了？）：不凭空建出一个空账号。
    if !profile_data.is_dir() {
        return;
    }
    let started = std::time::Instant::now();
    let surfaces = plugin.profile().map(|spec| spec.share).unwrap_or_default();
    // 整个默认目录都共享的 agent（Claude），skills/ 本身就是链接：再逐个建 skill 链接会建进
    // 默认目录里、指向它自己。
    let shares_all = surfaces
        .iter()
        .any(|s| matches!(s, meowo_agent::profile::ShareSurface::AllEntries { .. }));
    if !shares_all {
        if let Err(e) = share::share_skills(&default_data, &profile_data) {
            eprintln!("Meowo profile[{agent}/{id}]: 共享 skill 未完成：{e}");
        }
    }
    let Some(home) = meowo_agent::home_dir() else { return };
    let record = profile_root(agent, id).join(share_sync::RECORD_FILE);
    let report = share_sync::sync(
        surfaces,
        &share_sync::SyncDirs {
            home: &home,
            default_data: &default_data,
            profile_data: &profile_data,
            record: &record,
        },
    );
    for line in &report.changed {
        eprintln!("Meowo profile[{agent}/{id}]: {line}");
    }
    for line in &report.errors {
        eprintln!("Meowo profile[{agent}/{id}]: 同步未完成：{line}");
    }
    let elapsed = started.elapsed();
    if !report.changed.is_empty() || elapsed > std::time::Duration::from_millis(50) {
        eprintln!("Meowo profile[{agent}/{id}]: 同步默认账号配置用时 {} ms", elapsed.as_millis());
    }
    // settings.json 改写过：默认改了 hooks/statusLine 时账号里的会被整份替换（Orca 的规则），
    // Meowo 接的线可能随之没了或指向默认账号的写法，重新接一次。只在改写时做（接线可能要探 CLI 版本）。
    if report.rewritten.contains(&"settings.json") {
        if let Some(agent_id) = meowo_agent::by_id(agent).map(|p| p.id()) {
            if let Some(reason) = wire_profile(agent_id, id) {
                eprintln!("Meowo profile[{agent}/{id}]: 同步后重新接线未生效（{reason:?}）");
            }
        }
        if agent == meowo_agent::id::CLAUDE.as_str() {
            crate::lead::install_into_profile_if_enabled(&profile_data);
        }
    }
}

/// 给某个 profile 的数据目录挂上 hooks。
///
/// 与默认账号的接线走的是同一条 `wire_hooks`——只是 `data_dir` 换成了 profile 的。这也是为什么
/// profile 的会话能和默认账号的会话一样上板：reporter 那一侧根本不知道 profile 的存在。
pub(crate) fn wire_profile(
    agent: meowo_agent::AgentId,
    id: &str,
) -> Option<meowo_agent::RepairReason> {
    let plugin = meowo_agent::by_id(agent.as_str())?;
    let inst = installation_of(agent, id)?;
    let dir = crate::setup::meowo_dir();
    let reporter = crate::setup::sibling_reporter();
    let version = plugin
        .wiring()
        .filter(|cap| cap.needs_cli_version())
        .and_then(|_| crate::probe_cli_version(plugin));
    let ctx = WiringContext {
        cli_version: version.as_deref(),
        fallback_reporter: reporter.as_deref(),
        meowo_dir: &dir,
    };
    meowo_agent::wire_hooks(&inst, agent.as_str(), plugin.wiring(), &ctx)
}

/// leader 2026-12-10 定：声明了账号级 API 接入的 agent，旧的全局「API 中转」并入账号列表。
///
/// 旧配置（地址、模型、凭据类型、附加变量、密钥）原样搬成一个 API 账号，名字留空（卡片显示
/// 地址的主机名）；原来启用着就把它设为当前账号——之前新会话走中转，搬完仍然走同一个中转。
/// 幂等：搬完从 `relay.per_agent` 删掉这一家；什么都没填过的空规则直接删。中途失败就原样
/// 留着旧配置，下次启动再试（已建出的同配置账号会被认出来复用，不重复建）。
pub(crate) fn migrate_global_relay() {
    for plugin in meowo_agent::all() {
        let agent = plugin.id().as_str();
        if crate::relay::api_profile_cap(agent).is_none() {
            continue;
        }
        if let Err(e) = migrate_global_relay_for(agent) {
            eprintln!("Meowo profile[{agent}]: 旧 API 中转并入账号未完成，下次启动重试：{e}");
        }
    }
}

fn migrate_global_relay_for(agent: &str) -> Result<(), String> {
    let settings = crate::settings::load_settings();
    let Some(rule) = settings.relay.per_agent.get(agent).cloned() else {
        return Ok(());
    };
    let secret = crate::relay::named_secret(agent);
    let filled = !rule.base_url.trim().is_empty() || secret.is_some();
    let mut migrated: Option<String> = None;
    if filled {
        let api = crate::relay::ProfileApi {
            base_url: rule.base_url.clone(),
            model: rule.model.clone(),
            auth: rule.auth.clone(),
            env_options: rule.env_options.clone(),
        };
        // 上次搬到一半（账号建了、旧配置没删）：认出同配置的 API 账号就复用。
        let existing = settings
            .profiles
            .get(agent)
            .into_iter()
            .flatten()
            .find(|p| api_of(agent, &p.id).as_ref() == Some(&api))
            .map(|p| p.id.clone());
        let id = match existing {
            Some(id) => id,
            None => create_profile_sync(agent, "", Some(api))?,
        };
        if let Some(secret) = &secret {
            crate::relay::set_named_secret(&crate::relay::profile_secret_key(agent, &id), secret)?;
        }
        migrated = Some(id);
    }
    crate::settings::update_settings(|s| {
        s.relay.per_agent.remove(agent);
        if let (true, Some(id)) = (rule.enabled, &migrated) {
            s.active_profile.insert(agent.to_string(), id.clone());
        }
        Ok::<_, String>(())
    })?;
    if secret.is_some() {
        crate::relay::set_named_secret(agent, "")?;
    }
    if rule.enabled && migrated.is_some() {
        crate::account::clear_cached_usage(meowo_agent::by_id(agent).map(|p| p.id()).ok_or("未知 agent")?);
        if agent == meowo_agent::id::CLAUDE.as_str() {
            crate::shell_claude::write_pointer();
        }
    }
    eprintln!("Meowo profile[{agent}]: 旧 API 中转已并入账号列表（{}）", migrated.as_deref().unwrap_or("空配置，直接删除"));
    Ok(())
}

// ═══ Tauri 命令 ═══

/// 前端看到的一个账号。
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct ProfileView {
    /// `None` = **默认账号**（agent 自己的目录）。它永远排在第一个，且不可删除。
    pub(crate) id: Option<String>,
    pub(crate) name: String,
    pub(crate) active: bool,
    /// 该账号的登录态（读它自己的凭据）。None = 未登录。
    pub(crate) account: Option<meowo_agent::Account>,
    /// 首次对齐时和默认账号冲突、留在账号目录里待用户处理的条目。默认账号恒为空。
    /// 之前只写日志（红队 1 问题 4）：用户不知道账号里有东西没合进来。
    pub(crate) set_aside: Vec<SetAside>,
    /// 有值 = API 账号（此时 `account` 恒为 None，前端不按「未登录」处理）。
    pub(crate) api: Option<ProfileApiView>,
}

/// API 账号给前端的样子：配置原样，密钥只说有没有（明文另走 [`get_profile_api_secret`]）。
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct ProfileApiView {
    pub(crate) base_url: String,
    pub(crate) model: String,
    pub(crate) auth: String,
    pub(crate) env_options: Vec<String>,
    /// 地址的主机名（卡片上显示用）。
    pub(crate) host: String,
    pub(crate) has_secret: bool,
}

fn api_view(agent: &str, id: &str, api: &crate::relay::ProfileApi) -> ProfileApiView {
    ProfileApiView {
        base_url: api.base_url.clone(),
        model: api.model.clone(),
        auth: api.auth.clone(),
        env_options: api.env_options.clone(),
        host: api_label(api),
        has_secret: crate::relay::named_secret(&crate::relay::profile_secret_key(agent, id)).is_some(),
    }
}

/// 一项留存的冲突。
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct SetAside {
    /// 绝对路径（「在文件夹中显示」用）。
    pub(crate) path: String,
    /// 相对账号数据目录的名字（界面上列出来的）。
    pub(crate) name: String,
    /// 是目录时里面的文件数；是文件时为 1。
    pub(crate) files: u32,
}

fn count_files(path: &std::path::Path, budget: &mut u32) -> u32 {
    let Ok(entries) = std::fs::read_dir(path) else { return 0 };
    let mut n = 0;
    for entry in entries.flatten() {
        // 很大的目录（插件缓存）不必数完：数到上限就停，界面显示「N+ 个文件」量级足够。
        if *budget == 0 {
            break;
        }
        let p = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            n += count_files(&p, budget);
        } else {
            *budget -= 1;
            n += 1;
        }
    }
    n
}

fn history_dir_names(surfaces: &[meowo_agent::profile::ShareSurface]) -> Vec<&'static str> {
    surfaces
        .iter()
        .flat_map(|s| match *s {
            meowo_agent::profile::ShareSurface::HistoryDirs { dirs } => dirs.iter().copied(),
            _ => [].iter().copied(),
        })
        .collect()
}

fn shares_history_dirs_in(
    surfaces: &[meowo_agent::profile::ShareSurface],
    default_data: &std::path::Path,
    profile_data: &std::path::Path,
) -> bool {
    let dirs = history_dir_names(surfaces);
    let Some(primary) = dirs.first() else {
        return false;
    };
    share_link::is_linked_to(&profile_data.join(primary), &default_data.join(primary))
}

/// 该账号是否与默认账号共用会话历史目录（如 Claude 的 `projects/` 已链向 `~/.claude/projects`）。
///
/// `profile = None`（默认账号）本身就是共享根，声明了 `History` 主题与 `HistoryDirs` 时返回 `true`。
/// 供恢复路径判断：共享历史已经接通时，即便扫描不到单条 transcript 文件，也不该静默回退到旧账号。
pub(crate) fn shares_history_with_default(agent: &str, profile: Option<&str>) -> bool {
    let Some(plugin) = meowo_agent::by_id(agent) else {
        return false;
    };
    let Some(spec) = plugin.profile() else {
        return false;
    };
    if !spec.topics.contains(&meowo_agent::profile::ShareTopic::History) {
        return false;
    }
    let dirs = history_dir_names(spec.share);
    if dirs.is_empty() {
        return false;
    }
    let Some(id) = profile else {
        return true;
    };
    let (Some(default_data), Some(profile_data)) = (data_dir(agent, None), data_dir(agent, Some(id))) else {
        return false;
    };
    shares_history_dirs_in(spec.share, &default_data, &profile_data)
}

/// 声明了共享会话历史（`HistoryDirs`）但尚未成功链向默认目录的条目（如 Windows 改名被占用、
/// 跨盘或指向别处的链接）。此前 `sync_shared` 失败只写 stderr，切号恢复就会撞 `No conversation found`；
/// 纳入 `set_aside` 后设置页账号区会直接浮现提醒并提供一键定位/归档。
fn unlinked_history_dirs_in(
    surfaces: &[meowo_agent::profile::ShareSurface],
    default_data: &std::path::Path,
    profile_data: &std::path::Path,
) -> Vec<SetAside> {
    let mut out = Vec::new();
    for name in history_dir_names(surfaces) {
        let src = profile_data.join(name);
        let dst = default_data.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&src) else {
            continue;
        };
        if share_link::is_linked_to(&src, &dst) {
            continue;
        }
        let files = if meta.is_dir() && !meta.file_type().is_symlink() {
            count_files(&src, &mut 10_000).max(1)
        } else {
            1
        };
        out.push(SetAside {
            path: src.to_string_lossy().into_owned(),
            name: name.to_string(),
            files,
        });
    }
    out
}

/// 账号数据目录顶层里我们留存的条目：`*.meowo-profile-merge*`（共享目录合并剩下的冲突、首次对齐
/// 改名留存的文件）、`*.meowo-profile-conflict*`（输入历史被换掉时留存的旧份）。
fn set_aside_in(data: &std::path::Path) -> Vec<SetAside> {
    let Ok(entries) = std::fs::read_dir(data) else { return Vec::new() };
    let mut out: Vec<SetAside> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if !(name.contains(share_link::MERGE_PENDING_SUFFIX) || name.contains(share_link::CONFLICT_SUFFIX)) {
                return None;
            }
            // 输入历史改名出来待并的旧文件（`history.jsonl.meowo-profile-merge`）和它的游标是合并
            // 过程的中间状态，下次同步就并完删掉，不是冲突。
            if name.ends_with(".offset") || name.contains(&format!(".jsonl{}", share_link::MERGE_PENDING_SUFFIX)) {
                return None;
            }
            let path = e.path();
            let files = if e.file_type().is_ok_and(|t| t.is_dir()) { count_files(&path, &mut 10_000) } else { 1 };
            // 合并做完、冲突都处理掉之后剩下的空目录不算。
            (files > 0).then(|| SetAside { path: path.to_string_lossy().into_owned(), name, files })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn set_aside_for_dirs(
    surfaces: &[meowo_agent::profile::ShareSurface],
    default_data: Option<&std::path::Path>,
    profile_data: &std::path::Path,
) -> Vec<SetAside> {
    let mut out = set_aside_in(profile_data);
    if let Some(default_data) = default_data {
        out.extend(unlinked_history_dirs_in(surfaces, default_data, profile_data));
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn set_aside_for(provider: &str, id: &str) -> Vec<SetAside> {
    let Some(profile_data) = data_dir(provider, Some(id)) else {
        return Vec::new();
    };
    let surfaces = meowo_agent::by_id(provider)
        .and_then(|p| p.profile())
        .map(|s| s.share)
        .unwrap_or_default();
    let default_data = data_dir(provider, None);
    set_aside_for_dirs(surfaces, default_data.as_deref(), &profile_data)
}

/// 某 agent 的账号列表：默认账号 + 自定义 profile，每个都带自己的登录态。
///
/// 「这家当前用的是哪个账号」变了（切换、删除、并回默认）时发给各窗口的事件名，payload 是 provider id。
/// 用量缓存此刻已清：灵动岛常驻，不通知它就一直显示上一个账号的额度，要等五分钟的定时刷新
/// 才换过来（用户实拍 2026-11-15：「切换账号之后灵动岛上的用量没有刷新成新的账号的」）。
pub(crate) const ACTIVE_PROFILE_CHANGED: &str = "active-profile-changed";

fn notify_active_profile_changed(app: &tauri::AppHandle, provider: &str) {
    use tauri::Emitter;
    if provider == meowo_agent::id::CLAUDE.as_str() {
        crate::shell_claude::write_pointer();
    }
    crate::account::forget_profile_usage(provider);
    let _ = app.emit(ACTIVE_PROFILE_CHANGED, provider);
}

/// 该 agent 不支持多账号（antigravity）→ **只返回默认账号一条**，前端据此不给「添加账号」入口。
#[tauri::command]
pub(crate) async fn list_profiles(provider: String) -> Vec<ProfileView> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(plugin) = meowo_agent::by_id(&provider) else {
            return Vec::new();
        };
        let id = plugin.id();
        adopt_orphan_dirs(&provider);
        let s = crate::settings::load_settings();
        let active = active_id_in(&s, &provider);

        // 默认账号：读 agent 自己目录下的登录态。
        // 套餐名只合并给**活跃**的那一行——用量缓存不按 profile 分键，它讲的是活跃账号的事。
        let default_active = active.is_none();
        let mut out = vec![ProfileView {
            id: None,
            // 用户起过名就用它；没起过留空，由前端本地化成「默认账号」——后端不塞译文。
            name: s
                .default_profile_names
                .get(&provider)
                .cloned()
                .unwrap_or_default(),
            active: default_active,
            set_aside: Vec::new(),
            api: None,
            account: {
                let a = plugin
                    .resolve()
                    .and_then(|inst| crate::account::account_in(id, &inst));
                if default_active {
                    crate::account::with_cached_plan(id, a)
                } else {
                    a
                }
            },
        }];

        // 不支持多账号的 agent 到此为止——绝不列出无从生效的 profile。
        if plugin.profile().is_none() {
            return out;
        }

        for p in s.profiles.get(&provider).into_iter().flatten() {
            let is_active = active.as_deref() == Some(p.id.as_str());
            // API 账号不读登录态：目录里即便残留着旧凭据，启动时也是注入的 Key 说了算。
            let api = api_of(&provider, &p.id);
            let account = if api.is_some() {
                None
            } else {
                installation_of(id, &p.id).and_then(|inst| crate::account::account_in(id, &inst))
            };
            out.push(ProfileView {
                id: Some(p.id.clone()),
                name: p.name.clone(),
                active: is_active,
                set_aside: set_aside_for(&provider, &p.id),
                api: api.as_ref().map(|api| api_view(&provider, &p.id, api)),
                account: if is_active {
                    crate::account::with_cached_plan(id, account)
                } else {
                    account
                },
            });
        }
        out
    })
    .await
    .unwrap_or_default()
}

/// 结构化错误（S-9）：`profile/<code>: <detail>`。invoke 的错误通道只有 String，reason 码
/// 与前端 `i18n/errors.ts` 的映射表一一对应（改这里必须同步那边），英文界面按当前语言出文案。
/// 旧前端不认识这些码时会原样显示——英文短语，不会像硬编码中文那样在英文界面漏中文。
/// 已被旧映射覆盖的用户向 sentinel（「没有这个账号」「账号名不能为空」等）保持原样不动：
/// 换成码反而让旧前端的中文界面退化。
fn coded(code: &str, detail: impl std::fmt::Display) -> String {
    format!("{code}: {detail}")
}

/// 新建一个账号：建目录 → 接线 hooks → 存进 settings。返回它的 id。
///
/// **不自动切过去**。名字可以留空（照 Orca：「添加账号」直接拉起登录，账号以登录邮箱显示）：
/// 目录名取 `account`、`account-2`…，展示名存空串。登录没完成时由前端把这个空账号撤掉。
#[tauri::command]
pub(crate) async fn create_profile(provider: String, name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || create_profile_sync(&provider, &name, None))
        .await
        .map_err(|e| e.to_string())?
}

fn create_profile_sync(provider: &str, name: &str, api: Option<crate::relay::ProfileApi>) -> Result<String, String> {
    let provider = provider.to_string();
    let name = name.to_string();
    {
        let plugin = meowo_agent::by_id(&provider).ok_or("未知 agent")?;
        let agent = plugin.id();
        let spec = plugin.profile().ok_or("该 agent 不支持多账号")?;

        let created = crate::settings::update_settings(|s| {
            let existing = s.profiles.entry(provider.clone()).or_default();
            let base = if name.trim().is_empty() { "account".to_string() } else { slug(&name) };
            let id = unique_id(existing, &base);
            let root = profile_root(&provider, &id);
            for dir in spec.dirs(&root) {
                std::fs::create_dir_all(&dir).map_err(|e| coded("profile/create-dir-failed", e))?;
            }
            if let Some(reason) = wire_profile(agent, &id) {
                eprintln!(
                    "Meowo profile[{provider}/{id}]: 接线未完成（{reason:?}），可稍后手动修复"
                );
            }
            if let Some(api) = &api {
                write_api(&provider, &id, api)?;
            }
            sync_user_extensions(&provider, &id);
            existing.push(Profile { id: id.clone(), name: name.trim().to_string() });
            Ok(id)
        });
        // 新 kimi 账号的数据目录也登记面板浏览器的 MCP 服务器（同 hooks 接线，见 wire_profile）。
        // 放在 update_settings 之外：登记要读设置，锁里读会自锁。
        // 同启动和改设置时一样受 auto_wire_enabled 管：开发版不能把自己 target/ 下的
        // reporter 路径写进全局的 mcp.json，不然安装版的 kimi 会话也会去调开发版。
        if created.is_ok()
            && crate::setup::auto_wire_enabled()
            && matches!(plugin.mcp_attach(), Some(meowo_agent::McpAttach::DataDirJson { .. }))
        {
            crate::browser_agent::sync_mcp_files();
        }
        created
    }
}

/// 新建一个 **API 账号**：和登录账号一样建目录、接线、共享默认配置，只是不拉起登录，
/// 凭据是这里给的 API Key（存进加密存储，不进 settings、不进账号目录）。
///
/// 密钥写失败就把刚建的账号撤掉：留下一个没有密钥的 API 账号，切过去会静默走登录。
#[tauri::command]
pub(crate) async fn create_api_profile(
    provider: String,
    name: String,
    api: crate::relay::ProfileApi,
    secret: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || create_api_profile_sync(&provider, &name, api, &secret))
        .await
        .map_err(|e| e.to_string())?
}

fn create_api_profile_sync(
    provider: &str,
    name: &str,
    mut api: crate::relay::ProfileApi,
    secret: &str,
) -> Result<String, String> {
    crate::relay::normalize_profile_api(provider, &mut api)?;
    let secret = crate::relay::strip_invisible(secret).trim().to_string();
    if secret.is_empty() {
        return Err("relay/secret-required: ".to_string());
    }
    let id = create_profile_sync(provider, name, Some(api))?;
    if let Err(e) = crate::relay::set_named_secret(&crate::relay::profile_secret_key(provider, &id), &secret) {
        let _ = remove_profile_sync(provider, &id);
        return Err(e);
    }
    Ok(id)
}

/// 集成测试用的入口（`tests/api_profile.rs`）：那边要设 `MEOWO_DB` 这类进程级环境变量，
/// 只能跑在独立的测试二进制里，够不着 `pub(crate)`。不给产品代码用。
#[doc(hidden)]
pub mod test_api {
    /// 新建 API 账号，返回 id。
    pub fn create(provider: &str, name: &str, base_url: &str, model: &str, auth: &str, secret: &str) -> Result<String, String> {
        let api = crate::relay::ProfileApi {
            base_url: base_url.into(),
            model: model.into(),
            auth: auth.into(),
            env_options: Vec::new(),
        };
        super::create_api_profile_sync(provider, name, api, secret)
    }
    /// 拉起该账号会话时注入的环境变量。
    pub fn launch_env(provider: &str, id: Option<&str>) -> Vec<(String, String)> {
        let agent = meowo_agent::by_id(provider).expect("已注册的 agent").id();
        super::env_of(agent, id)
    }
    pub fn remove(provider: &str, id: &str) -> Result<(), String> {
        super::remove_profile_sync(provider, id)
    }
    pub fn migrate() {
        super::migrate_global_relay();
    }
    pub fn secret(key: &str) -> Option<String> {
        crate::relay::named_secret(key)
    }
    pub fn set_secret(key: &str, value: &str) -> Result<(), String> {
        crate::relay::set_named_secret(key, value)
    }
    pub fn secret_key(provider: &str, id: &str) -> String {
        crate::relay::profile_secret_key(provider, id)
    }
    pub fn is_api(provider: &str, id: &str) -> bool {
        super::is_api(provider, Some(id))
    }
}

/// 改 API 账号的配置。`secret` 为 None 或空 = 密钥不变（清空密钥不走这里：那等于把账号废掉，
/// 要删就删账号）。
#[tauri::command]
pub(crate) async fn update_api_profile(
    provider: String,
    id: String,
    api: crate::relay::ProfileApi,
    secret: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut api = api;
        crate::relay::normalize_profile_api(&provider, &mut api)?;
        if !exists(&provider, &id) || api_of(&provider, &id).is_none() {
            return Err("没有这个账号".to_string());
        }
        write_api(&provider, &id, &api)?;
        let secret = secret.map(|s| crate::relay::strip_invisible(&s).trim().to_string()).unwrap_or_default();
        if !secret.is_empty() {
            crate::relay::set_named_secret(&crate::relay::profile_secret_key(&provider, &id), &secret)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 编辑框回填用的明文密钥（同 `get_relay_secrets` 的取舍：用户要肉眼核对令牌排查 401）。
/// 只走本机 IPC，remote.rs 的远端命令桥已把它列入黑名单。
#[tauri::command]
pub(crate) async fn get_profile_api_secret(provider: String, id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(crate::relay::named_secret(&crate::relay::profile_secret_key(&provider, &id)).unwrap_or_default())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 给账号改名。`id = None` → **默认账号**（它的名字单独存在 `default_profile_names` 里）。
///
/// 名字留空 = 恢复默认显示（照 Orca 的改名框「留空则显示登录邮箱」）：自定义账号存空串，
/// 默认账号删掉自定义名。
///
/// **只动展示名，不动 id** —— id 是目录名，改了就等于换了个账号（凭据、会话历史全在那个目录里），
/// 而用户以为自己只是改了个称呼。
#[tauri::command]
pub(crate) async fn rename_profile(
    provider: String,
    id: Option<String>,
    name: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let name = name.trim();
        crate::settings::update_settings(|s| {
            match id {
                // 默认账号：它不在 profiles 里（是隐式的），名字单独存。
                None if name.is_empty() => {
                    s.default_profile_names.remove(&provider);
                }
                None => {
                    s.default_profile_names
                        .insert(provider.clone(), name.to_string());
                }
                Some(id) => {
                    let p = s
                        .profiles
                        .get_mut(&provider)
                        .and_then(|list| list.iter_mut().find(|p| p.id == id))
                        .ok_or("没有这个账号")?;
                    p.name = name.to_string();
                }
            }
            Ok(())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 切换活跃账号。`id = None` → 切回默认账号。
///
/// 本命令只改设置：已经在跑的会话早已继承了它启动时的环境变量，进程中途换不了账号。
/// 让运行中的会话也跟过去，得由前端在用户确认后接着调
/// [`crate::terminal::apply_active_profile_to_sessions`]——它把这些会话就地停掉再按新账号
/// 恢复（＝用户此前只能手动做的「结束会话 → 恢复」）。两步分开是因为**杀进程要用户点头**，
/// 而设置该不该写与他点不点头无关。
#[tauri::command]
pub(crate) async fn set_active_profile(
    app: tauri::AppHandle,
    provider: String,
    id: Option<String>,
) -> Result<(), String> {
    let changed = provider.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        crate::settings::update_settings(|s| {
            match id {
                None => {
                    s.active_profile.remove(&provider);
                }
                Some(id) => {
                    let known = s
                        .profiles
                        .get(&provider)
                        .is_some_and(|v| v.iter().any(|p| p.id == id));
                    if !known {
                        return Err("没有这个账号".to_string());
                    }
                    s.active_profile.insert(provider.clone(), id);
                }
            }
            Ok(())
        })?;
        // 用量缓存是按 agent 存的，换了账号它就过期了——留着会让新账号顶着旧账号的额度。
        if let Some(agent) = meowo_agent::by_id(&provider) {
            crate::account::clear_cached_usage(agent.id());
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?;
    if result.is_ok() {
        notify_active_profile_changed(&app, &changed);
    }
    result
}

/// 删除一个账号：**连同它的整个目录一起删**（凭据、配置、该账号的会话历史）。
///
/// 这是不可逆的，前端必须先确认。删的是 `~/.meowo/profiles/<agent>/<id>`——**只可能**是我们
/// 自己建的目录，绝不会碰到 agent 本体的 `~/.claude`：默认账号没有 id，压根走不到这里。
#[tauri::command]
pub(crate) async fn delete_profile(
    app: tauri::AppHandle,
    provider: String,
    id: String,
) -> Result<(), String> {
    let changed = provider.clone();
    let result = tauri::async_runtime::spawn_blocking(move || remove_profile_sync(&provider, &id))
        .await
        .map_err(|e| e.to_string())?;
    if result.is_ok() {
        notify_active_profile_changed(&app, &changed);
    }
    result
}

/// 删除账号的同步实现（[`delete_profile`] 与新建 API 账号失败时的回滚共用）。
fn remove_profile_sync(provider: &str, id: &str) -> Result<(), String> {
    let provider = provider.to_string();
    let id = id.to_string();
    {
        // 目录删掉之前先看它是不是 API 账号（配置文件就在目录里）。
        let was_api = api_of(&provider, &id).is_some();
        let (removed, was_active) = crate::settings::update_settings(|s| {
            let list = s.profiles.get_mut(&provider).ok_or("没有这个账号")?;
            let pos = list.iter().position(|p| p.id == id).ok_or("没有这个账号")?;
            let removed = list.remove(pos);
            let was_active = s.active_profile.get(&provider).is_some_and(|a| a == &id);
            if was_active {
                s.active_profile.remove(&provider);
            }
            Ok((removed, was_active))
        })?;

        let root = profile_root(&provider, &id);
        if root.is_dir() {
            if let Err(e) = std::fs::remove_dir_all(&root) {
                // Settings 已保存但目录没删掉时恢复入口，让用户能够关闭占用进程后重试。
                let restore = crate::settings::update_settings(|s| {
                    let list = s.profiles.entry(provider.clone()).or_default();
                    if !list.iter().any(|p| p.id == removed.id) {
                        list.push(removed.clone());
                    }
                    if was_active {
                        s.active_profile.insert(provider.clone(), id.clone());
                    }
                    Ok(())
                });
                return Err(match restore {
                    Ok(()) => coded("profile/delete-dir-failed", e),
                    Err(r) => coded("profile/delete-dir-failed-unrestored", format!("{e}; {r}")),
                });
            }
        }
        // 删掉的正是当前在用的账号：那份用量缓存属于它，留着会被岛当成默认账号的额度预填回去
        // （与 set_active_profile 清缓存同理由；独立审查 2026-11-15 指出删除路径漏了这一步）。
        if was_active {
            if let Some(agent) = meowo_agent::by_id(&provider) {
                crate::account::clear_cached_usage(agent.id());
            }
        }
        // API 账号的密钥跟着账号走：账号没了，留在加密存储里的 Key 再也没有入口能看到或删掉。
        if was_api {
            if let Err(e) = crate::relay::set_named_secret(&crate::relay::profile_secret_key(&provider, &id), "") {
                eprintln!("Meowo profile[{provider}/{id}]: 删除 API 密钥未完成：{e}");
            }
        }
        Ok(())
    }
}

/// 「改用系统默认」：把这个账号留存的冲突项（[`set_aside_in`] 列出的那些）整个**移走**到
/// `~/.meowo/profile-merge-archive/<agent>/<id>/<时间>/`，账号界面上就不再提示。
///
/// 只移动不删除：里面可能有这个账号自己写过的 memory、子任务元数据（本机实测），用户日后还能翻出来。
/// 账号里对应的条目早已是指向默认目录的链接，CLI 用的本来就是系统默认的那份，移走不影响任何会话。
/// 返回归档目录（前端「打开文件夹」用）。
#[tauri::command]
pub(crate) async fn archive_profile_set_aside(provider: String, id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let known = crate::settings::load_settings()
            .profiles
            .get(&provider)
            .is_some_and(|v| v.iter().any(|p| p.id == id));
        if !known {
            return Err("没有这个账号".to_string());
        }
        let _data = data_dir(&provider, Some(&id)).ok_or("没有这个账号")?;
        // 若此前只是因为临时文件锁导致 HistoryDirs 未链接，先再尝试无损并入一次，
        // 避免把本来能直接并入默认目录的会话记录搬进归档；仍有冲突或挡路条目再归档，
        // 归档后补一次同步立即建立共享链接。
        sync_shared(&provider, &id);
        let items = set_aside_for(&provider, &id);
        // 毫秒时间戳做子目录：同一账号归档多次互不覆盖。
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis().to_string())
            .unwrap_or_default();
        let dest = profiles_root().with_file_name("profile-merge-archive").join(&provider).join(&id).join(stamp);
        let moved = archive_items(&items, &dest)?;
        if moved > 0 {
            sync_shared(&provider, &id);
        }
        Ok(dest.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 归档的同步实现。逐项改名移动；某项失败就停下报错，已移走的留在归档目录（不回滚，也不丢）。
#[cfg_attr(not(test), allow(dead_code))]
fn archive_set_aside(data: &std::path::Path, dest: &std::path::Path) -> Result<usize, String> {
    archive_items(&set_aside_in(data), dest)
}

fn archive_items(items: &[SetAside], dest: &std::path::Path) -> Result<usize, String> {
    if items.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(dest).map_err(|e| coded("profile/archive-failed", e))?;
    for item in items {
        std::fs::rename(&item.path, dest.join(&item.name))
            .map_err(|e| coded("profile/archive-failed", format!("{}: {e}", item.name)))?;
    }
    Ok(items.len())
}

/// 把一个账号**合并进默认账号**：数据目录递归并入、会话改挂默认账号、账号从设置移除。
///
/// 与删除账号的根本区别是**数据全留下**。安全约束（顺序不能换）：
/// 1. 文件合并用**不覆盖**语义——目标已存在的一律跳过，默认账号的凭据/配置天然不会被碰；
///    `history.jsonl` 特判为按行追加去重。任何一步失败整体中止，settings/DB 都不动。
/// 2. 文件并入完成后才把会话改挂默认账号、从 settings 移除 profile。
/// 3. 最后 best-effort 删 profile 目录——数据在默认目录已有副本，删不掉只是残留，无害。
#[tauri::command]
pub(crate) async fn merge_profile_into_default(
    app: tauri::AppHandle,
    provider: String,
    id: String,
) -> Result<(), String> {
    let changed = provider.clone();
    let result = tauri::async_runtime::spawn_blocking(move || merge_into_default(&provider, &id))
        .await
        .map_err(|e| e.to_string())?;
    if result.is_ok() {
        notify_active_profile_changed(&app, &changed);
    }
    result
}

/// 合并的同步实现（命令只是它的 spawn_blocking 包装；集成测试直接调它）。
pub fn merge_into_default(provider: &str, id: &str) -> Result<(), String> {
    let plugin = meowo_agent::by_id(provider).ok_or("未知 agent")?;
    // profile 必须在册且目录还在（同 exists 的口径：防「设置里有、目录没了」的半态）。
    if !exists(provider, id) {
        return Err("没有这个账号".to_string());
    }
    // 进行中的会话 reporter 仍会把 profile id 写回 sessions.profile——此刻合并会让它们
    // 变成设置里查不到的幽灵账号，先请用户结束这些会话。
    let store = crate::open_store(&crate::db_path())?;
    let live = store
        .profile_live_session_count(id)
        .map_err(|e| e.to_string())?;
    if live > 0 {
        return Err(coded("profile/has-live-sessions", live));
    }

    let src = data_dir(provider, Some(id)).ok_or("找不到该账号的数据目录")?;
    let dst = data_dir(provider, None).ok_or("找不到默认账号的数据目录")?;
    // 文件合并失败 → 整体中止：settings/DB 尚未动，重试不会有半态。
    merge_dir_no_overwrite(&src, &dst)?;

    // 数据已并入，再把会话归属并过去。
    store
        .rehome_profile_sessions(id)
        .map_err(|e| e.to_string())?;
    crate::settings::update_settings(|s| {
        let list = s.profiles.get_mut(provider).ok_or("没有这个账号")?;
        let pos = list.iter().position(|p| p.id == id).ok_or("没有这个账号")?;
        list.remove(pos);
        if s.active_profile.get(provider).is_some_and(|a| a == id) {
            s.active_profile.remove(provider);
        }
        Ok(())
    })?;
    // 用量缓存按 agent 分键、不按 profile：账号集合变了，那份额度的归属就说不清了
    // （与 set_active_profile 清缓存同理由）。
    crate::account::clear_cached_usage(plugin.id());

    // best-effort 删 profile 目录：merge_dir_no_overwrite 已保证会话日志无损并入
    // （前缀取超集、真分叉存 .bak 侧车），此刻删源目录不会销毁任何唯一副本。
    let root = profile_root(provider, id);
    if root.is_dir() {
        if let Err(e) = std::fs::remove_dir_all(&root) {
            eprintln!(
                "Meowo profile[{provider}/{id}]: 合并后删除账号目录失败（数据已并入默认账号，残留目录无害）：{e}"
            );
        }
    }
    Ok(())
}

/// 递归把 `src` 并入 `dst`，**不覆盖**：目标已存在的文件一律跳过。
/// 两类例外（都是追加式日志，跳过等于丢数据）：
/// - `history.jsonl`：目标已存在时按行追加去重（两边的会话历史都保住）；
/// - 其余 `*.jsonl`（transcript 等会话日志）：走 [`merge_jsonl_no_loss`] 的无损消解。
///   跨 profile 恢复会在默认目录留下同名**陈旧**副本（`sync_claude_session_files` 的
///   拷贝产物），若按「已存在即跳过」处理，唯一含有后续消息的新副本就永远并不过来，
///   随后的删目录把它销毁——对话历史被不可逆地截断到陈旧副本。
fn merge_dir_no_overwrite(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    // 目标根目录可能压根不存在：`data_dir(provider, None)` 只算路径、不建目录，一个从没在
    // 默认账号下跑过该 agent 的用户点「合并进默认账号」时，~/.claude 就是不存在的。
    // 下面只为**子**目录建目录，成不成于是取决于 read_dir 先吐出目录还是文件——先目录就
    // 顺带建出来了，先文件就 fs::copy 报「系统找不到指定的路径」。这一行把它定死。
    std::fs::create_dir_all(dst).map_err(|e| coded("profile/create-dir-failed", e))?;
    for entry in std::fs::read_dir(src).map_err(|e| coded("profile/read-dir-failed", e))? {
        let entry = entry.map_err(|e| coded("profile/read-dir-failed", e))?;
        let name = entry.file_name();
        let from = entry.path();
        let to = dst.join(&name);
        // 链接（junction / 符号链接）不合并：账号里的链接是共享 skill 时建的（见 [`share`]），
        // 指向默认目录本身。活链接跟进去等于拿默认目录跟自己合并；死链接会走到下面的
        // fs::copy，报「拒绝访问」，整个合并中止（做空审查问题 1）。
        if entry.file_type().is_ok_and(|t| t.is_symlink()) {
            continue;
        }
        if from.is_dir() {
            if !to.exists() {
                std::fs::create_dir_all(&to).map_err(|e| coded("profile/create-dir-failed", e))?;
            }
            merge_dir_no_overwrite(&from, &to)?;
        } else if name == "history.jsonl" && to.is_file() {
            merge_history_jsonl(&from, &to)?;
        } else if to.is_file() && name.to_string_lossy().ends_with(".jsonl") {
            merge_jsonl_no_loss(&from, &to)?;
        } else if !to.exists() {
            // 目标没有才复制——默认账号的凭据/配置绝不会被覆盖。
            std::fs::copy(&from, &to)
                .map_err(|e| coded("profile/copy-failed", format!("{}: {e}", from.display())))?;
        }
    }
    Ok(())
}

/// 追加式日志（`*.jsonl`）同名冲突的**无损**消解：
/// - 一方是另一方的前缀（同一会话的不同进度快照）→ 目标保留/换成超集，零丢失；
/// - 真分叉（两边各自长出了内容）→ 目标不动，源侧完整存为 `.merge-conflict.bak`
///   侧车。合并后删除 profile 目录不再可能销毁唯一副本；`.bak` 不以 `.jsonl` 结尾，
///   不会被 claude 的 transcript 扫描（按 `<sid>.jsonl` 命名）误认。
pub(super) fn merge_jsonl_no_loss(from: &std::path::Path, to: &std::path::Path) -> Result<(), String> {
    let read = |p: &std::path::Path| {
        std::fs::read(p)
            .map_err(|e| coded("profile/read-file-failed", format!("{}: {e}", p.display())))
    };
    let src = read(from)?;
    let dst = read(to)?;
    if dst.len() >= src.len() && dst.starts_with(&src) {
        return Ok(()); // 目标已是超集（或相同），源无新内容。
    }
    if src.starts_with(&dst) {
        // 源是目标的续写（目标停在陈旧副本）：用超集覆盖——旧内容一字节不少。
        std::fs::copy(from, to)
            .map_err(|e| coded("profile/copy-failed", format!("{}: {e}", from.display())))?;
        return Ok(());
    }
    // 真分叉：哪边都不能丢。默认侧优先保位，源侧存侧车（重名时递增序号，不覆盖旧侧车）。
    let name = to
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut bak = to.with_file_name(format!("{name}.merge-conflict.bak"));
    let mut n = 1;
    while bak.exists() {
        n += 1;
        bak = to.with_file_name(format!("{name}.merge-conflict-{n}.bak"));
    }
    std::fs::copy(from, &bak)
        .map_err(|e| coded("profile/copy-failed", format!("{}: {e}", from.display())))?;
    Ok(())
}

/// history.jsonl 特判：把源文件里**目标还没有的行**追加到目标末尾（按整行去重，保住两边历史）。
fn merge_history_jsonl(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    let existing = std::fs::read_to_string(dst)
        .map_err(|e| coded("profile/read-file-failed", format!("history.jsonl: {e}")))?;
    // mut + insert 判重：源文件**自己**也可能有重复行（两个 profile 从同一份历史分叉出来，
    // 各自又追加过同样的命令）。只对着目标查的话，那些行会被原样追加两遍。
    let mut known: std::collections::HashSet<&str> = existing.lines().collect();
    let incoming = std::fs::read_to_string(src)
        .map_err(|e| coded("profile/read-file-failed", format!("history.jsonl: {e}")))?;
    let mut append = String::new();
    // 目标末尾没有换行时先补一个，否则追加的第一行会黏在既有末行上。
    if !existing.is_empty() && !existing.ends_with('\n') {
        append.push('\n');
    }
    for line in incoming.lines() {
        // insert 返回 false = 这行已经见过（目标里有，或本次已追加过一次）。
        if line.is_empty() || !known.insert(line) {
            continue;
        }
        append.push_str(line);
        append.push('\n');
    }
    if append.is_empty() {
        return Ok(());
    }
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(dst)
        .map_err(|e| coded("profile/write-file-failed", format!("history.jsonl: {e}")))?;
    file.write_all(append.as_bytes())
        .map_err(|e| coded("profile/write-file-failed", format!("history.jsonl: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// id 会被拼进文件系统路径——`../` 这类输入必须在这里就被折平，否则接线会写到用户目录之外。
    /// 会让「这家当前用的是哪个账号」变掉的三条路径，都要清用量缓存再通知窗口：缓存按 agent 存，
    /// 不清就是上一个账号的数字（删除路径漏过一次，独立审查 2026-11-15）。命令要 AppHandle，
    /// 这里按源码核对三处都在。
    #[test]
    fn every_path_that_changes_the_active_profile_clears_cached_usage() {
        let source = include_str!("mod.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        for name in ["async fn set_active_profile(", "async fn delete_profile(", "pub fn merge_into_default("] {
            let start = production.find(name).unwrap_or_else(|| panic!("找不到 {name}"));
            let body = &production[start..];
            let end = body[1..].find("
}
").map(|at| at + 1).unwrap_or(body.len());
            assert!(body[..end].contains("clear_cached_usage"), "{name} 没清用量缓存");
        }
    }

    #[test]
    fn slug_never_escapes_the_profile_root() {
        assert_eq!(slug("work"), "work");
        assert_eq!(slug("Work Account"), "work-account");
        assert_eq!(slug("  My  Account "), "my-account");
        assert_eq!(slug("keep_underscore"), "keep_underscore");

        // 路径穿越必须被折平。
        assert_eq!(slug("../../etc"), "etc");
        assert_eq!(slug("a/../b"), "a-b");
        assert_eq!(slug("..\\..\\x"), "x");
        assert_eq!(slug("."), "profile");
        assert_eq!(slug("../.."), "profile");

        // 全是非 ASCII（中文名很常见）→ 折没了，回退到一个安全的常量名。
        assert_eq!(slug("工作账号"), "profile");
        assert_eq!(slug(""), "profile");

        // 兜底断言：任何输入产出的 id 都不含路径分隔符与 '.'。
        for bad in ["../x", "a/b", "a\\b", "..", "a.b", "  ", "🙂"] {
            let s = slug(bad);
            assert!(
                !s.contains('/') && !s.contains('\\') && !s.contains('.'),
                "{bad} → {s}"
            );
            assert!(!s.is_empty());
        }
    }

    #[test]
    fn orphan_dirs_need_a_slug_name_a_login_and_no_registration() {
        let registered = vec![Profile { id: "work".into(), name: "工作".into() }];
        let dirs = ["work", "qh", "empty", "Bad Name", "x.meowo-profile-merge", "account-2"].map(String::from);
        let logged_in = |id: &str| id != "empty";
        assert_eq!(orphan_ids(dirs.into_iter(), &registered, logged_in), vec!["account-2".to_string(), "qh".to_string()]);
    }

    #[test]
    fn unique_id_avoids_collisions() {
        let existing = vec![
            Profile {
                id: "work".into(),
                name: "工作".into(),
            },
            Profile {
                id: "work-2".into(),
                name: "工作2".into(),
            },
        ];
        assert_eq!(unique_id(&existing, "personal"), "personal");
        assert_eq!(unique_id(&existing, "work"), "work-3");
        assert_eq!(unique_id(&[], "work"), "work");
    }

    /// 活跃 id 指向一个**已被删除**的 profile → 必须退回默认账号。
    /// 否则我们会拿着一个不存在的目录去拉起 agent：它会在那儿凭空建一个空目录，
    /// 用户莫名其妙地进入一个未登录的账号，而 meowo 还以为一切正常。
    #[test]
    fn stale_active_id_falls_back_to_default() {
        let mut s = crate::settings::Settings::default();
        s.profiles.insert(
            "claude".into(),
            vec![Profile {
                id: "work".into(),
                name: "工作".into(),
            }],
        );

        s.active_profile.insert("claude".into(), "work".into());
        assert_eq!(active_id_in(&s, "claude").as_deref(), Some("work"));

        // 指向已删除的 profile。
        s.active_profile.insert("claude".into(), "gone".into());
        assert_eq!(active_id_in(&s, "claude"), None);

        // 压根没有 profile 的 agent。
        assert_eq!(active_id_in(&s, "codex"), None);
    }

    #[test]
    fn profile_registration_rejects_deleted_and_cross_agent_ids() {
        let mut settings = crate::settings::Settings::default();
        settings.profiles.insert(
            "claude".into(),
            vec![Profile {
                id: "work".into(),
                name: "Work".into(),
            }],
        );
        assert!(profile_is_registered_in(&settings, "claude", "work"));
        assert!(!profile_is_registered_in(&settings, "claude", "deleted"));
        assert!(!profile_is_registered_in(&settings, "codex", "work"));
    }

    /// 默认账号**不注入任何环境变量**——这是「没建 profile 的用户零感知」的全部依据。
    #[test]
    fn default_profile_injects_nothing() {
        assert!(env_of(meowo_agent::id::CLAUDE, None).is_empty());
    }

    /// profile 的环境变量指向它自己的根目录，外加 `MEOWO_PROFILE`（reporter 继承它，会话据此
    /// 绑定到该账号）。opencode 必须拿到**两个**目录变量，只隔离配置目录的话，凭据仍然共用——
    /// 账号看起来切了、其实没切。
    #[test]
    fn profile_env_points_into_its_own_root() {
        let env = env_of(meowo_agent::id::CLAUDE, Some("work"));
        assert_eq!(env[0].0, "CLAUDE_CONFIG_DIR");
        assert_eq!(PathBuf::from(&env[0].1), profile_root("claude", "work"));
        assert_eq!(
            env.iter()
                .find(|(k, _)| k == PROFILE_ENV)
                .map(|(_, v)| v.as_str()),
            Some("work")
        );
        assert_eq!(env.len(), 2, "多注入了变量？实得 {env:?}");

        let env = env_of(meowo_agent::id::OPENCODE, Some("work"));
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert!(keys.contains(&"OPENCODE_CONFIG_DIR"));
        assert!(
            keys.contains(&"XDG_DATA_HOME"),
            "凭据所在的数据目录也必须隔离"
        );

        // antigravity 不支持多账号（数据目录不可覆盖、凭据在系统钥匙串）→ 无论传什么 id 都不注入。
        assert!(env_of(meowo_agent::id::ANTIGRAVITY, Some("work")).is_empty());
    }

    /// 活跃 profile 的展示名：命中给展示名；默认账号（无活跃 id）→ None，前端什么都不显示。
    #[test]
    fn active_display_name_only_for_custom_profiles() {
        let mut s = crate::settings::Settings::default();
        assert_eq!(active_display_name_in(&s, "claude"), None);

        s.profiles.insert(
            "claude".into(),
            vec![Profile {
                id: "work".into(),
                name: "工作".into(),
            }],
        );
        s.active_profile.insert("claude".into(), "work".into());
        assert_eq!(
            active_display_name_in(&s, "claude").as_deref(),
            Some("工作")
        );

        // 活跃 id 指向已删除的 profile → 视作默认账号 → None（与 active_id_in 同口径）。
        s.active_profile.insert("claude".into(), "gone".into());
        assert_eq!(active_display_name_in(&s, "claude"), None);
    }

    fn merge_tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-merge-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 合并的铁律：**目标已存在的文件绝不覆盖**——默认账号的凭据（.credentials.json）、
    /// 配置天然安全；只有目标没有的文件才从 profile 并过来（含子目录递归）。
    #[test]
    fn merge_never_overwrites_existing_files() {
        let root = merge_tmp("no-overwrite");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(src.join("projects/p1")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join(".credentials.json"), "profile-creds").unwrap();
        std::fs::write(src.join("projects/p1/a.jsonl"), "profile-session").unwrap();
        std::fs::write(dst.join(".credentials.json"), "default-creds").unwrap();
        std::fs::write(dst.join("settings.json"), "default-settings").unwrap();

        merge_dir_no_overwrite(&src, &dst).unwrap();

        // 默认账号的凭据原封不动。
        assert_eq!(
            std::fs::read_to_string(dst.join(".credentials.json")).unwrap(),
            "default-creds"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("settings.json")).unwrap(),
            "default-settings"
        );
        // 目标没有的文件（含子目录里的）并过来了。
        assert_eq!(
            std::fs::read_to_string(dst.join("projects/p1/a.jsonl")).unwrap(),
            "profile-session"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// history.jsonl 是两边的会话历史，不能按「不覆盖」丢掉 profile 那边：按行追加去重。
    #[test]
    fn merge_appends_history_lines_deduped() {
        let root = merge_tmp("history");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        // 目标末尾故意不留换行：追加时必须先补，否则会黏到既有末行上。
        std::fs::write(dst.join("history.jsonl"), "{\"a\":1}\n{\"b\":2}").unwrap();
        std::fs::write(src.join("history.jsonl"), "{\"b\":2}\n{\"c\":3}\n").unwrap();

        merge_dir_no_overwrite(&src, &dst).unwrap();

        let merged = std::fs::read_to_string(dst.join("history.jsonl")).unwrap();
        assert_eq!(merged, "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n");

        // 目标没有 history.jsonl 时按普通文件复制。
        std::fs::remove_file(dst.join("history.jsonl")).unwrap();
        merge_dir_no_overwrite(&src, &dst).unwrap();
        assert_eq!(
            std::fs::read_to_string(dst.join("history.jsonl")).unwrap(),
            "{\"b\":2}\n{\"c\":3}\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 跨 profile 恢复的典型现场：默认目录里躺着**陈旧**的同名 transcript（sync 的拷贝产物），
    /// profile 侧才是含后续消息的续写。「已存在即跳过」会让删目录销毁唯一新副本——
    /// 前缀关系必须取超集覆盖。
    #[test]
    fn merge_overwrites_stale_transcript_with_its_continuation() {
        let root = merge_tmp("jsonl-prefix");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(src.join("projects/p1")).unwrap();
        std::fs::create_dir_all(dst.join("projects/p1")).unwrap();
        std::fs::write(dst.join("projects/p1/sid.jsonl"), "{\"m\":1}\n").unwrap();
        std::fs::write(src.join("projects/p1/sid.jsonl"), "{\"m\":1}\n{\"m\":2}\n").unwrap();
        // 反向前缀（目标已是超集）：目标不动，也不产生侧车。
        std::fs::write(dst.join("projects/p1/done.jsonl"), "{\"m\":1}\n{\"m\":2}\n").unwrap();
        std::fs::write(src.join("projects/p1/done.jsonl"), "{\"m\":1}\n").unwrap();

        merge_dir_no_overwrite(&src, &dst).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.join("projects/p1/sid.jsonl")).unwrap(),
            "{\"m\":1}\n{\"m\":2}\n",
            "陈旧副本应被续写超集覆盖"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("projects/p1/done.jsonl")).unwrap(),
            "{\"m\":1}\n{\"m\":2}\n",
            "目标已是超集时不得回退"
        );
        assert!(
            !dst.join("projects/p1/done.jsonl.merge-conflict.bak")
                .exists(),
            "无损消解不应产生侧车"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 真分叉（两边各自长出内容）：默认侧保位，源侧完整存 .bak 侧车——删 profile 目录
    /// 后两份内容都还在,且 .bak 不以 .jsonl 结尾,不会被 transcript 扫描误认。
    #[test]
    fn merge_preserves_divergent_transcript_as_sidecar() {
        let root = merge_tmp("jsonl-divergent");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(dst.join("sid.jsonl"), "{\"m\":1}\n{\"d\":1}\n").unwrap();
        std::fs::write(src.join("sid.jsonl"), "{\"m\":1}\n{\"s\":1}\n").unwrap();

        merge_dir_no_overwrite(&src, &dst).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.join("sid.jsonl")).unwrap(),
            "{\"m\":1}\n{\"d\":1}\n",
            "分叉时默认侧不动"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("sid.jsonl.merge-conflict.bak")).unwrap(),
            "{\"m\":1}\n{\"s\":1}\n",
            "源侧必须完整保为侧车"
        );

        // 再并一次（侧车已占位）：不覆盖旧侧车,递增序号。
        merge_dir_no_overwrite(&src, &dst).unwrap();
        assert!(dst.join("sid.jsonl.merge-conflict-2.bak").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 从没在默认账号下跑过该 agent 时，目标目录压根不存在。此前只为**子**目录建目录，
    /// 于是能不能合并取决于 read_dir 先吐出目录还是文件——先文件就 fs::copy 报
    /// 「系统找不到指定的路径」。非确定性地坏掉比稳定坏掉更难查。
    #[test]
    fn merging_into_a_default_account_that_was_never_used_creates_it() {
        let root = std::env::temp_dir().join(format!("meowo-merge-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("src");
        std::fs::create_dir_all(&src).unwrap();
        // 只放文件、不放子目录：正是「先吐出文件」那条分支。
        std::fs::write(src.join(".credentials.json"), "{}").unwrap();
        let dst = root.join("never-ran");
        assert!(!dst.exists());

        merge_dir_no_overwrite(&src, &dst).expect("目标目录不存在也该能合并");
        assert_eq!(
            std::fs::read_to_string(dst.join(".credentials.json")).unwrap(),
            "{}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 设置页账号区的冲突提醒读这份清单：留存的文件和目录都列出、目录数里面的文件；
    /// 输入历史合并的中间文件、合并完剩下的空目录不列。
    #[test]
    fn set_aside_lists_conflicts_but_not_merge_internals() {
        let root = std::env::temp_dir().join(format!("meowo-set-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let w = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        w("keybindings.json.meowo-profile-merge");
        w("plugins.meowo-profile-merge/a.json");
        w("plugins.meowo-profile-merge/cache/b.txt");
        w("history.jsonl.meowo-profile-conflict");
        w("history.jsonl.meowo-profile-merge");
        w("history.jsonl.meowo-profile-merge.offset");
        w("settings.json");
        std::fs::create_dir_all(root.join("projects.meowo-profile-merge/empty")).unwrap();
        let got: Vec<(String, u32)> = set_aside_in(&root).into_iter().map(|a| (a.name, a.files)).collect();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            got,
            vec![
                ("history.jsonl.meowo-profile-conflict".to_string(), 1),
                ("keybindings.json.meowo-profile-merge".to_string(), 1),
                ("plugins.meowo-profile-merge".to_string(), 2),
            ]
        );
    }

    #[test]
    fn archive_moves_set_asides_without_touching_the_rest() {
        let root = std::env::temp_dir().join(format!("meowo-archive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let dest = root.join("archive/1");
        let w = |rel: &str, body: &str| {
            let p = data.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        w("skills.meowo-profile-merge/team/SKILL.md", "old");
        w("projects.meowo-profile-merge/p/memory/MEMORY.md", "mine");
        w("history.jsonl.meowo-profile-merge", "pending");
        w("settings.json", "{}");
        assert_eq!(archive_set_aside(&data, &dest), Ok(2));
        let moved = std::fs::read_to_string(dest.join("projects.meowo-profile-merge/p/memory/MEMORY.md"));
        let left = set_aside_in(&data);
        let pending = data.join("history.jsonl.meowo-profile-merge").exists();
        let settings = data.join("settings.json").exists();
        // 第二次没东西可移：不建空目录。
        let again = archive_set_aside(&data, &root.join("archive/2"));
        let second_dir = root.join("archive/2").exists();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(moved.as_deref().ok(), Some("mine"), "内容原样搬走，不删");
        assert!(left.is_empty());
        assert!(pending, "合并过程的中间文件不动");
        assert!(settings);
        assert_eq!(again, Ok(0));
        assert!(!second_dir);
    }

    /// 共享会话历史目录（如 Claude 的 `projects/`）未成功建链接时必须出现在 set_aside，
    /// 避免静默退化成各账号私有目录、切号恢复撞 `No conversation found`；建好链接后消失且
    /// `shares_history_dirs_in` 返回 true。
    #[test]
    fn unlinked_history_dir_surfaces_in_set_aside_and_clears_once_linked() {
        let root = std::env::temp_dir().join(format!("meowo-unlinked-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let default_data = root.join("default");
        let profile_data = root.join("profile");
        std::fs::create_dir_all(default_data.join("projects")).unwrap();
        std::fs::create_dir_all(profile_data.join("projects/p1")).unwrap();
        std::fs::write(profile_data.join("projects/p1/s1.jsonl"), "{}\n").unwrap();

        let surfaces = &[meowo_agent::profile::ShareSurface::HistoryDirs {
            dirs: &["projects", "tasks"],
        }];

        assert!(
            !shares_history_dirs_in(surfaces, &default_data, &profile_data),
            "普通本地 projects/ 目录不算共享"
        );
        let before: Vec<(String, u32)> = set_aside_for_dirs(surfaces, Some(&default_data), &profile_data)
            .into_iter()
            .map(|a| (a.name, a.files))
            .collect();
        assert_eq!(before, vec![("projects".to_string(), 1)]);

        // 把本地 projects/ 换成指向默认目录的链接（同 sync_shared 的结果）。
        let mut warnings = Vec::new();
        share_link::merge_dir_into_link(
            &profile_data.join("projects"),
            &default_data.join("projects"),
            true,
            &mut warnings,
        )
        .expect("应成功合并并建链");
        assert!(warnings.is_empty(), "warnings={warnings:?}");

        assert!(
            shares_history_dirs_in(surfaces, &default_data, &profile_data),
            "建链后应识别为与默认账号共享历史"
        );
        let after = set_aside_for_dirs(surfaces, Some(&default_data), &profile_data);
        assert!(after.is_empty(), "建链后不再报未共享冲突：{after:?}");

        let _ = std::fs::remove_dir_all(&root);
    }
}
