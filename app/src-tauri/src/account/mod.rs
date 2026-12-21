//! 账号/用量的**编排层**：缓存、限频、注入端口。
//!
//! 各 agent 的凭据格式、用量 API schema 全部住在 `meowo_agent::plugins::<id>::account`，
//! 由 `AgentPlugin::account()` 能力槽取用；本模块不认识任何具体 agent。
//!
//! 缓存与 60s 限频**刻意留在这里**：它们是「meowo 怎么管用量」的策略，不是「某个 agent 怎么查用量」
//! 的知识。此前三家各自在 `usage()` 里重复了同一套读缓存/判鲜/写回逻辑。

use meowo_agent::{AccountCap, AgentId, ProviderUsage, UsageKind};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
pub use meowo_agent::{Account, USAGE_UNSUPPORTED};

mod idle;
pub mod tokens;

/// 用量缓存的新鲜期：期内的 force 刷新直接吃缓存，不打 API。插件可以声明得更长（见 [`fresh_ms`]）。
const USAGE_FRESH_MS: i64 = 60_000;

/// 这家两次联网取用量的最短间隔：插件声明的（agy 起一次 CLI 要 5 秒，声明 10 分钟），没声明用默认。
fn fresh_ms(id: AgentId) -> i64 {
    account_cap(id).map_or(USAGE_FRESH_MS, |cap| cap.usage_refetch_ms())
}

/// 同一账号同时只取一次：灵动岛和几个对话窗常在同一时刻到点，原先各自起一次 agy（日志里成对出现）。
/// 后到的等先到的取完，再按新鲜期读它写回的结果。
fn fetch_lock(id: AgentId, profile: &Option<String>) -> std::sync::Arc<std::sync::Mutex<()>> {
    type Locks = std::collections::HashMap<ProfileUsageKey, std::sync::Arc<std::sync::Mutex<()>>>;
    static LOCKS: std::sync::LazyLock<std::sync::Mutex<Locks>> = std::sync::LazyLock::new(Default::default);
    LOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry((id.as_str().to_owned(), profile.clone()))
        .or_default()
        .clone()
}

// ═══ 共享 I/O 工具 ═══

fn home_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .map(PathBuf::from)
}

fn usage_cache_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("MEOWO_DB") {
        return Some(PathBuf::from(p).with_file_name("usage-cache.json"));
    }
    home_dir().map(|h| h.join(".meowo").join("usage-cache.json"))
}

fn read_json(path: &std::path::Path) -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// 当前时刻（毫秒），给命令层用。
pub fn now_ms_pub() -> i64 {
    now_ms()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ═══ get_accounts 的返回载荷 ═══

/// get_accounts 命令返回的单条 agent 载荷。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ProviderAccountPayload {
    pub provider: String,
    pub account: Option<Account>,
    pub usage: Option<ProviderUsage>,
    pub usage_supported: bool,
    /// 任一账号（默认或已建）能查用量。设置页「用量轮询」开关看它：当前账号要重新登录时
    /// usage_supported 为 false，但状态条还在轮询其余账号，开关不能跟着消失（真实账号实拍 2026-11-28）。
    pub usage_supported_any: bool,
    pub relay_enabled: bool,
    /// 当前账号是 API 账号时为 true：没有登录态和官方用量，但能用（前端不能当成「未登录」）。
    pub active_is_api: bool,
    /// 当前启动会被钉死的模型：旧的全局中转（启用时），或「模型必填」的家的当前 API 账号。
    /// 新建会话窗据此把模型菜单置灰并显示这个模型；None = 模型菜单照常可选。
    pub pinned_model: Option<String>,
    /// 钉死的是当前 API 账号的模型时，中转上可换的全部模型（钉死的排第一）。多于一个时，
    /// 新建会话窗的模型菜单不置灰，选了就改账号的模型（`set_api_profile_model`）。
    pub api_models: Vec<String>,
    /// 当前 API 账号的 id（只在 `api_models` 非空时有），给 `set_api_profile_model` 用。
    pub api_profile_id: Option<String>,
    /// 当前活跃 profile 的展示名；None = 默认账号（前端不显示任何账号提示——
    /// 没建过 profile 的用户零感知，与 profile 功能的安全底线一致）。
    pub active_profile_name: Option<String>,
    /// 当前活跃 profile 的 id；None = 默认账号。API 账号的 token 用量按它查。
    pub active_profile_id: Option<String>,
}

// ═══ 能力取用 ═══

/// 该 agent 的账号能力（未注册 / 无账号概念 → None）。
pub fn account_cap(id: AgentId) -> Option<&'static dyn AccountCap> {
    meowo_agent::by_id(id.as_str())?.account()
}

/// 该 agent **当前活跃 profile** 的安装实况；没建 profile / 该 agent 不支持多账号 → 默认账号
/// （agent 自己的目录）。
///
/// active 快照、贴纸与轮询按活跃 profile 读；设置页查看其他账号走 `usage_of_profile`，不写这里。
pub fn active_installation(id: AgentId) -> Option<meowo_agent::Installation> {
    let profile = crate::profile::active_id(id.as_str());
    installation_for_profile(id, profile.as_deref())
}

pub(crate) fn installation_for_profile(
    id: AgentId,
    profile: Option<&str>,
) -> Option<meowo_agent::Installation> {
    match profile {
        Some(profile) => crate::profile::installation_of(id, profile),
        None => meowo_agent::by_id(id.as_str())?.resolve(),
    }
}

/// 读**指定实况**的账号信息（只读本地，不联网）。profile 列表逐个读登录态时用它。
pub fn account_in(id: AgentId, inst: &meowo_agent::Installation) -> Option<Account> {
    let p = crate::ports::HostPorts::for_agent(id);
    account_cap(id)?.account(inst, &p.as_ports())
}

/// 读当前活跃账号的信息（只读本地，不联网）。
pub fn account_of(id: AgentId) -> Option<Account> {
    // API 账号目录里即便残留着旧登录凭据，启动时也是注入的 Key 说了算：不报出那个旧身份。
    if crate::profile::active_is_api(id.as_str()) {
        return None;
    }
    account_in(id, &active_installation(id)?)
}

/// 把用量缓存里捎回来的套餐名合并进账号（[`ProviderUsage::plan`]）。
///
/// kimi 的会员等级只出现在 `/usages` 的响应里——凭据、JWT、本地文件里一概没有（实测）。而
/// [`AccountCap::account`] 是纯本地、登录轮询会 2s 跑一次的，不能为它联网。于是让用量刷新把等级
/// 顺带捎回来，落进缓存，展示时在这里合并。
///
/// **只对活跃账号成立**：缓存按 agent 分键、不按 profile（切账号时 `clear_cached_usage` 会丢弃它），
/// 所以那份套餐名讲的必然是当前活跃的那个账号。把它贴到别的 profile 上，就是把甲的会员等级挂到
/// 乙头上。
///
/// 账号侧自己读得出套餐的（claude 的 `userRateLimitTier`、codex 的 `chatgpt_plan_type`）不覆盖——
/// 那些更直接也更新鲜。
pub fn with_cached_plan(id: AgentId, account: Option<Account>) -> Option<Account> {
    let mut a = account?;
    if a.plan.is_none() {
        a.plan = read_cached_usage(id).and_then(|u| u.plan);
    }
    Some(a)
}

/// 活跃账号 + 缓存里的套餐名。展示用（`get_accounts` / 账号列表的活跃行）。
pub fn account_of_display(id: AgentId) -> Option<Account> {
    with_cached_plan(id, account_of(id))
}

/// 该 agent 当前是否支持用量查询。
pub fn usage_supported(id: AgentId) -> bool {
    usage_supported_for_profile(id, crate::profile::active_id(id.as_str()).as_deref())
}

/// 指定 profile 是否支持用量查询。查看非活跃账号时不能拿 active 账号的能力代替判断。
pub fn usage_supported_for_profile(id: AgentId, profile: Option<&str>) -> bool {
    // 走中转时用量无从谈起（额度归中转的密钥所有者）；API 账号同理。
    if crate::settings::load_settings().relay.enabled(id) || crate::profile::is_api(id.as_str(), profile) {
        return false;
    }
    let Some(inst) = installation_for_profile(id, profile) else {
        return false;
    };
    let p = crate::ports::HostPorts::for_agent(id);
    account_cap(id).is_some_and(|c| c.usage_supported(&inst, &p.as_ports()))
}

/// 默认账号或任一已建账号支持用量查询。
pub fn usage_supported_any(id: AgentId) -> bool {
    if usage_supported_for_profile(id, None) {
        return true;
    }
    let s = crate::settings::load_settings();
    s.profiles
        .get(id.as_str())
        .into_iter()
        .flatten()
        .any(|p| usage_supported_for_profile(id, Some(&p.id)))
}

/// 取用量，失败带分类码（`USAGE_*`，见 meowo-agent `account.rs`）。
///
/// - `force == false`：只读缓存，绝不联网；没有缓存时报 `UNAVAILABLE`。
/// - `force == true`：缓存仍新鲜（< 60s）则复用，否则走 [`fetch_with_policy`] 拿一次并写回。
///
/// 这段策略此前被三个 agent 各抄了一份；现在它只存在于这里，插件只负责「去 API 拿」。
pub fn usage_of(id: AgentId, force: bool) -> Result<ProviderUsage, String> {
    if crate::settings::load_settings().relay.enabled(id) || crate::profile::active_is_api(id.as_str()) {
        return Err(USAGE_UNSUPPORTED.into());
    }
    if !force {
        return read_cached_usage(id).ok_or_else(|| UNAVAILABLE.into());
    }
    // 固定本次请求对应的 profile。不能在取实况和完成请求时分别读“当前账号”：用户可能在
    // 网络请求途中切换账号，旧请求随后回写就会让新账号顶着旧账号的额度。
    let requested_profile = crate::profile::active_id(id.as_str());
    let lock = fetch_lock(id, &requested_profile);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if cache_is_fresh(id, fresh_ms(id)) {
        if let Some(cached) = read_cached_usage(id) {
            return Ok(cached);
        }
    }
    let inst = installation_for_profile(id, requested_profile.as_deref()).ok_or(UNAVAILABLE)?;
    let u = fetch_with_policy(id, &requested_profile, &inst, read_cached_usage(id).as_ref())?;
    if !write_cached_usage_for_profile(id, &requested_profile, &u) {
        eprintln!("Meowo usage[{id}]: 刷新期间账号已切换，丢弃旧账号结果");
        return Err(UNAVAILABLE.into());
    }
    remember_profile_usage(id, &requested_profile, &u);
    Ok(u)
}

/// 取不到、也说不出具体原因（没装、读不到实况、缓存为空）。
pub const UNAVAILABLE: &str = "UNAVAILABLE";

/// statusline 额度多久内算新（Orca 的自动轮询默认 15 分钟一次，这之内的 statusline 不比轮询旧）。
const STATUSLINE_FRESH_MS: i64 = 15 * 60_000;
/// 失败退避的起点与上限（照 Orca：30 秒起翻倍，封顶 15 分钟）。
const BACKOFF_START_MS: i64 = 30_000;
const BACKOFF_MAX_MS: i64 = 15 * 60_000;

/// 某账号上次失败后的退避：（连续失败次数，到这个时刻前不再联网，上次的分类码）。
type BackoffMap = std::collections::HashMap<ProfileUsageKey, (u32, i64, String)>;
static BACKOFF: std::sync::LazyLock<std::sync::Mutex<BackoffMap>> = std::sync::LazyLock::new(Default::default);

/// 第 n 次连续失败后的等待时长。
fn backoff_delay(fails: u32) -> i64 {
    (BACKOFF_START_MS << fails.saturating_sub(1).min(10)).min(BACKOFF_MAX_MS)
}

/// 失败后下次联网的最早时刻；429 带了 Retry-After 就至少等那么久。
fn next_attempt_at(now: i64, fails: u32, code: &str) -> i64 {
    let retry = code
        .strip_prefix(meowo_agent::USAGE_RATE_LIMITED)
        .and_then(|r| r.strip_prefix(':'))
        .and_then(|secs| secs.parse::<i64>().ok())
        .map_or(0, |secs| secs.saturating_mul(1000));
    now + backoff_delay(fails).max(retry)
}

/// 某账号上次从官方接口成功拿到完整用量的时刻。statusline 只有 5 小时 / 7 天两条，按模型的周额度
/// （Fable）只有接口给；只要 statusline 一直新，原先就永远不问接口，Fable 那条永远出不来
/// （主人实拍 2026-11-30：Orca 有 Fable 23%，Meowo 没有）。
static LAST_API_OK: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<ProfileUsageKey, i64>>> =
    std::sync::LazyLock::new(Default::default);

/// statusline 新、且接口 15 分钟内成功过，才只用 statusline（照 Orca：live 只保显示，不算接口的新鲜度，
/// 接口照 MIN_REFETCH_MS 节奏继续问）。
fn statusline_suffices(last_api_ok: Option<i64>, now: i64) -> bool {
    last_api_ok.is_some_and(|t| now - t < STATUSLINE_FRESH_MS)
}

/// 拿一次用量（照 Orca 的取数顺序）：
/// 1. Claude 的 statusline 额度（CLI 自己 API 响应里的 `rate_limits`）新、且接口 15 分钟内成功过：直接用；
/// 2. 否则在退避期外去问官方接口；退避期内或接口失败时，有新的 statusline 就拿它顶上（照 Orca
///    「失败的接口结果不盖掉更新的 live 显示」），没有就回分类码，前端保留旧数字。
///
/// `base` 是这个账号上一份完整用量：statusline 只有 5 小时 / 7 天两条，按模型的周额度等泳道从它补。
fn fetch_with_policy(
    id: AgentId,
    profile: &Option<String>,
    inst: &meowo_agent::Installation,
    base: Option<&ProviderUsage>,
) -> Result<ProviderUsage, String> {
    let key = (id.as_str().to_owned(), profile.clone());
    let now = now_ms();
    let live = if id == meowo_agent::id::CLAUDE { statusline_usage(profile, base) } else { None };
    if let Some(u) = &live {
        let last_ok = LAST_API_OK.lock().unwrap_or_else(|e| e.into_inner()).get(&key).copied();
        if statusline_suffices(last_ok, now) {
            return Ok(u.clone());
        }
    }
    let prev_fails = {
        let map = BACKOFF.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(&key) {
            Some((_, until, code)) if now < *until => return live.ok_or_else(|| code.clone()),
            Some((fails, _, _)) => *fails,
            None => 0,
        }
    };
    let p = crate::ports::HostPorts::for_agent(id);
    let cap = account_cap(id).ok_or(UNAVAILABLE)?;
    let mut result = cap.fetch_usage(inst, &p.as_ports());
    // 登录过期（切到久没用的账号最常见）：账号上没进程在跑时替它刷新一次再取。有进程在跑就不动，
    // 刷新会把它手里的 refresh token 作废；它自己会刷新。
    let refresh_blocked = REFRESH_FAILED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .is_some_and(|until| now < *until);
    if result.as_ref().is_err_and(|code| code == meowo_agent::USAGE_EXPIRED) && !refresh_blocked && account_idle(id, inst) {
        match cap.refresh_login(inst, &p.as_ports()) {
            Ok(()) => {
                REFRESH_FAILED.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                result = cap.fetch_usage(inst, &p.as_ports());
            }
            Err(code) if code == USAGE_UNSUPPORTED => {}
            Err(code) => {
                if code == meowo_agent::USAGE_EXPIRED {
                    REFRESH_FAILED
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key.clone(), now + REFRESH_FAILED_BACKOFF_MS);
                }
                result = Err(code);
            }
        }
    }
    let mut map = BACKOFF.lock().unwrap_or_else(|e| e.into_inner());
    match &result {
        Ok(_) => {
            map.remove(&key);
            LAST_API_OK.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), now);
        }
        // 不支持、过期都不是「问得太勤」：过期本来就不联网，不支持的问多少次都一样。
        Err(code) if code == USAGE_UNSUPPORTED || code == meowo_agent::USAGE_EXPIRED => {
            map.remove(&key);
        }
        Err(code) => {
            eprintln!("Meowo usage[{id}/{profile:?}]: {code}");
            let fails = prev_fails + 1;
            map.insert(key, (fails, next_attempt_at(now, fails, code), code.clone()));
        }
    }
    match (result, live) {
        (Err(_), Some(u)) => Ok(u),
        (r, _) => r,
    }
}

/// 这个账号上没有这家的进程在跑。
fn account_idle(id: AgentId, inst: &meowo_agent::Installation) -> bool {
    let Some(plugin) = meowo_agent::by_id(id.as_str()) else {
        return false;
    };
    // 区分账号用的变量名：随便拿一个账号目录问插件，取变量名。
    let keys: Vec<String> = plugin
        .installation_for_profile(&std::env::temp_dir())
        .map(|i| i.profile_env().into_iter().map(|(k, _)| k).collect())
        .unwrap_or_default();
    let profiles_dir = crate::profile::profile_root(id.as_str(), "_");
    let profiles_dir = profiles_dir.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    idle::account_idle(&idle::AccountProbe {
        process_names: plugin.process_names(),
        identity: &inst.profile_env(),
        keys: &keys,
        profiles_dir: &profiles_dir,
    })
}

/// 刷新登录失败（refresh token 也作废了）后多久不再试：要用户重新登录，反复扫进程、问刷新端点都白费。
const REFRESH_FAILED_BACKOFF_MS: i64 = 30 * 60 * 1000;
static REFRESH_FAILED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<ProfileUsageKey, i64>>> =
    std::sync::LazyLock::new(Default::default);

/// 某个 Claude 账号最近的 statusline 额度，合上 `base` 里 statusline 没有的泳道。
fn statusline_usage(profile: &Option<String>, base: Option<&ProviderUsage>) -> Option<ProviderUsage> {
    use meowo_agent::plugins::claude::statusline_usage as sl;
    let path = usage_cache_path()?.with_file_name(sl::FILE);
    // 账号会话的 CLAUDE_CONFIG_DIR 就是它的数据目录；默认账号不设。
    let config_dir = match profile {
        Some(pid) => Some(crate::profile::data_dir(meowo_agent::id::CLAUDE.as_str(), Some(pid))?.to_string_lossy().into_owned()),
        None => None,
    };
    let (lanes, _) = sl::read(&path, config_dir.as_deref(), STATUSLINE_FRESH_MS, now_ms())?;
    let kinds: Vec<UsageKind> = lanes.iter().map(|l| l.kind).collect();
    let mut merged = lanes;
    if let Some(base) = base {
        merged.extend(base.lanes.iter().filter(|l| !kinds.contains(&l.kind)).cloned());
    }
    Some(ProviderUsage { lanes: merged, note: base.and_then(|b| b.note.clone()), plan: base.and_then(|b| b.plan.clone()) })
}

/// 查看指定 profile 的用量。active 仍走现有缓存与限频；非 active 只查询并返回，不写缓存，
/// 避免「只是看看另一个账号」把当前账号的额度覆盖掉。
pub fn usage_of_profile(id: AgentId, profile: Option<&str>) -> Result<ProviderUsage, String> {
    let requested = profile.map(str::to_owned);
    if same_profile(&requested, &crate::profile::active_id(id.as_str())) {
        return usage_of(id, true);
    }
    if crate::settings::load_settings().relay.enabled(id) || crate::profile::is_api(id.as_str(), profile) {
        return Err(USAGE_UNSUPPORTED.into());
    }
    let key = (id.as_str().to_owned(), requested.clone());
    let lock = fetch_lock(id, &requested);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_ms();
    if let Some(hit) = profile_usage_cache_hit(
        &PROFILE_USAGE_CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
        &key,
        now,
        fresh_ms(id),
    ) {
        return hit;
    }
    let inst = installation_for_profile(id, profile).ok_or(UNAVAILABLE)?;
    let base = PROFILE_USAGE_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .and_then(|(_, r)| r.as_ref().ok().cloned());
    let result = fetch_with_policy(id, &requested, &inst, base.as_ref());
    if let Ok(u) = &result {
        remember_profile_usage(id, &requested, u);
    }
    PROFILE_USAGE_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, (now, result.clone()));
    result
}

/// 非活跃账号的用量结果，只住内存（不写磁盘缓存：那份按 agent 分键，讲的是活跃账号）。
///
/// 为什么要限频：活跃账号走 `usage_of` 有 60s 新鲜度复用，非活跃账号原来每点一次就打一次官方
/// 用量接口。手机远程放开「按账号看用量」后（2026-11-15），连点刷新或令牌外泄都能把官方接口
/// 打到 429，连带活跃账号也查不了（独立审查 2026-11-15 指出）。失败也记一下、窗口更短：
/// 被限流时正是最不该接着打的时候。
type ProfileUsageKey = (String, Option<String>);
/// （记下的时刻 ms，结果；Err = 那次失败的分类码）。
type ProfileUsageCache = std::collections::HashMap<ProfileUsageKey, (i64, Result<ProviderUsage, String>)>;
static PROFILE_USAGE_CACHE: std::sync::LazyLock<std::sync::Mutex<ProfileUsageCache>> =
    std::sync::LazyLock::new(Default::default);
const PROFILE_USAGE_FAIL_FRESH_MS: i64 = 10_000;

/// 这家的活跃账号变了（切换、删除、并回默认）：丢掉它所有账号的内存用量。刚被切成活跃
/// 的账号此后走活跃路径；切走的那个下次查看要拿新数，不能把切换前的值当「刚刚更新」再给一遍。
pub fn forget_profile_usage(provider: &str) {
    PROFILE_USAGE_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(p, _), _| p != provider);
}

/// 命中则返回 `Some(结果)`（结果本身可能是「上次失败」的 Err）；过期或没有返回 None。
fn profile_usage_cache_hit(
    cache: &ProfileUsageCache,
    key: &ProfileUsageKey,
    now: i64,
    fresh_ms: i64,
) -> Option<Result<ProviderUsage, String>> {
    let (at, result) = cache.get(key)?;
    let window = if result.is_ok() {
        fresh_ms
    } else {
        PROFILE_USAGE_FAIL_FRESH_MS
    };
    (now - at < window).then(|| result.clone())
}

/// 所有注册了账号能力的 agent（供 get_accounts 遍历）。
pub fn all_with_account() -> impl Iterator<Item = &'static dyn meowo_agent::AgentPlugin> {
    meowo_agent::all()
        .iter()
        .copied()
        .filter(|p| p.account().is_some())
}

// ═══ 用量缓存（按 agent 分键） ═══
//
// 当前格式：
//   {"providers": {"claude": ProviderUsage, ...}, "fetched_at_map": {"claude": ms, ...}, ...}
// 旧扁平格式（仅容错读取，仅 claude；写入方已全部移除，保留一个版本周期后可删）：
//   {"usage": Usage, "fetched_at": ms}

/// 读某 agent 的缓存用量。先试新格式 `providers.<id>`，再对 claude 兼容旧扁平 usage 字段。
pub fn read_cached_usage(id: AgentId) -> Option<ProviderUsage> {
    let v = read_json(&usage_cache_path()?)?;
    if let Some(providers) = v.get("providers") {
        if let Some(raw) = providers.get(id.as_str()) {
            if let Ok(pu) = serde_json::from_value::<ProviderUsage>(raw.clone()) {
                return Some(pu);
            }
        }
    }
    // 旧扁平格式容错（仅 claude）。
    if id == meowo_agent::id::CLAUDE {
        if let Some(old_raw) = v.get("usage") {
            let old: meowo_agent::plugins::claude::account::Usage =
                serde_json::from_value(old_raw.clone()).ok()?;
            return Some(meowo_agent::plugins::claude::account::map_to_provider_usage(&old));
        }
    }
    None
}

/// write_cached_usage 的「读-合并-写」临界区锁：贴纸挂载/定时刷新会对多个 agent 同 tick 并发
/// 刷新（各自 spawn_blocking），不串行化时后写者会用旧快照覆盖先写者刚落盘的条目（丢失更新）。
static USAGE_CACHE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 丢弃某 agent 的用量缓存。
///
/// **切换账号时必须调**：缓存是按 agent 分键的，不按 profile——换了账号，那份额度就属于别人了，
/// 留着会让新账号顶着旧账号的用量条，直到下一次刷新才纠正。
pub fn clear_cached_usage(id: AgentId) {
    let Some(p) = usage_cache_path() else { return };
    let _guard = USAGE_CACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut root) = read_json(&p) else {
        return;
    };
    let Some(obj) = root.as_object_mut() else {
        return;
    };
    for key in ["providers", "fetched_at_map"] {
        if let Some(m) = obj.get_mut(key).and_then(|v| v.as_object_mut()) {
            m.remove(id.as_str());
        }
    }
    if let Ok(body) = serde_json::to_string_pretty(&root) {
        let _ = crate::fsutil::write_atomic(&p, &body);
    }
}

/// 把某 agent 的用量写入缓存（providers 分键合并写入，唯一写入方）。
/// 仅当当前活跃 profile 仍等于请求发起时的快照才写缓存。检查与写入共用缓存锁：切换账号
/// 会在更新 settings 后调用 `clear_cached_usage` 并取得同一把锁，因此不存在“检查通过、切换清空、
/// 随后旧请求又写回”的窗口。
fn write_cached_usage_for_profile(
    id: AgentId,
    requested_profile: &Option<String>,
    usage: &ProviderUsage,
) -> bool {
    let _guard = USAGE_CACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !same_profile(requested_profile, &crate::profile::active_id(id.as_str())) {
        return false;
    }
    write_cached_usage_unlocked(id, usage);
    true
}

/// 每个账号最近一次成功取到的用量与时刻，按「agent → 账号 id（默认账号为空串）」落盘。
///
/// 账号上有进程在跑时不替它刷新登录，刷新失败要用户重新登录；这两种情况查看它只能拿到一个错误码。
/// 有这份记录，界面就能接着显示上次的数字，标上是几点的。只存额度展示字段，没有凭据。
fn saved_usage_path() -> Option<PathBuf> {
    usage_cache_path().map(|p| p.with_file_name("profile-usage.json"))
}

static SAVED_USAGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn remember_profile_usage(id: AgentId, profile: &Option<String>, usage: &ProviderUsage) {
    if let Some(p) = saved_usage_path() {
        remember_usage_at(&p, id, profile, usage, now_ms());
    }
}

fn remember_usage_at(p: &std::path::Path, id: AgentId, profile: &Option<String>, usage: &ProviderUsage, at: i64) {
    let Ok(usage) = serde_json::to_value(usage) else { return };
    let _guard = SAVED_USAGE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut root = read_json(p).filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    let Some(agents) = root.as_object_mut() else { return };
    let slot = agents.entry(id.as_str()).or_insert_with(|| serde_json::json!({}));
    if !slot.is_object() {
        *slot = serde_json::json!({});
    }
    if let Some(m) = slot.as_object_mut() {
        m.insert(profile.clone().unwrap_or_default(), serde_json::json!({ "at": at, "usage": usage }));
    }
    if let Ok(body) = serde_json::to_string(&root) {
        let _ = meowo_agent::fsutil::write_atomic(p, &body);
    }
}

/// 某账号上次成功取到的用量。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedUsage {
    pub usage: ProviderUsage,
    /// 取到的时刻（毫秒时间戳）。
    pub fetched_at: i64,
}

/// 读某账号上次成功取到的用量；API 账号没有官方额度，不给。
pub fn saved_profile_usage(id: AgentId, profile: Option<&str>) -> Option<SavedUsage> {
    if crate::profile::is_api(id.as_str(), profile) {
        return None;
    }
    saved_usage_at(&saved_usage_path()?, id, profile)
}

fn saved_usage_at(p: &std::path::Path, id: AgentId, profile: Option<&str>) -> Option<SavedUsage> {
    let root = read_json(p)?;
    let entry = root.get(id.as_str())?.get(profile.unwrap_or_default())?;
    Some(SavedUsage {
        usage: serde_json::from_value(entry.get("usage")?.clone()).ok()?,
        fetched_at: entry.get("at")?.as_i64()?,
    })
}

fn same_profile(requested: &Option<String>, current: &Option<String>) -> bool {
    requested == current
}

fn write_cached_usage_unlocked(id: AgentId, usage: &ProviderUsage) {
    let Some(p) = usage_cache_path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // 读现有文件合并：只更新本 agent 条目，其它 agent 的缓存原样保留。
    let mut root = read_json(&p).unwrap_or_else(|| serde_json::json!({}));
    let Some(obj) = root.as_object_mut() else {
        return;
    };

    let providers = obj
        .entry("providers")
        .or_insert_with(|| serde_json::json!({}));
    if let Some(pm) = providers.as_object_mut() {
        if let Ok(val) = serde_json::to_value(usage) {
            pm.insert(id.as_str().to_string(), val);
        }
    }
    // fetched_at_map（每个 agent 独立时间戳）
    let fat = obj
        .entry("fetched_at_map")
        .or_insert_with(|| serde_json::json!({}));
    if let Some(fm) = fat.as_object_mut() {
        fm.insert(id.as_str().to_string(), serde_json::json!(now_ms()));
    }
    // 原子写：读端（get_accounts/cache_is_fresh）裸读本文件，直写可能被读到半截而解析失败、
    // 整份缓存瞬时作废。
    if let Ok(s) = serde_json::to_string(&root) {
        let _ = meowo_agent::fsutil::write_atomic(&p, &s);
    }
}

/// 某 agent 的缓存是否在 fresh_ms 内。支持新 fetched_at_map 与旧 fetched_at（仅 claude）。
pub fn cache_is_fresh(id: AgentId, fresh_ms: i64) -> bool {
    let Some(v) = usage_cache_path().and_then(|p| read_json(&p)) else {
        return false;
    };
    if let Some(t) = v
        .get("fetched_at_map")
        .and_then(|m| m.get(id.as_str()))
        .and_then(|x| x.as_i64())
    {
        return now_ms() - t < fresh_ms;
    }
    // 旧扁平格式（仅 claude）
    if id == meowo_agent::id::CLAUDE {
        if let Some(t) = v.get("fetched_at").and_then(|x| x.as_i64()) {
            return now_ms() - t < fresh_ms;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_usage_is_kept_per_account_with_its_time() {
        let dir = std::env::temp_dir().join(format!("meowo-saved-usage-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("profile-usage.json");
        let _ = std::fs::remove_file(&p);
        let claude = meowo_agent::id::CLAUDE;
        let usage = |note: &str| ProviderUsage { lanes: vec![], note: Some(note.into()), plan: None };
        assert!(saved_usage_at(&p, claude, Some("a")).is_none(), "没有记录时为空");
        remember_usage_at(&p, claude, &Some("a".into()), &usage("a1"), 100);
        remember_usage_at(&p, claude, &None, &usage("default"), 200);
        remember_usage_at(&p, meowo_agent::id::CODEX, &Some("a".into()), &usage("codex-a"), 300);
        remember_usage_at(&p, claude, &Some("a".into()), &usage("a2"), 400);
        let a = saved_usage_at(&p, claude, Some("a")).expect("a 有记录");
        assert_eq!((a.usage.note.as_deref(), a.fetched_at), (Some("a2"), 400), "同一账号只留最新一次");
        let d = saved_usage_at(&p, claude, None).expect("默认账号有记录");
        assert_eq!((d.usage.note.as_deref(), d.fetched_at), (Some("default"), 200));
        let c = saved_usage_at(&p, meowo_agent::id::CODEX, Some("a")).expect("别家同名账号互不覆盖");
        assert_eq!(c.usage.note.as_deref(), Some("codex-a"));
        // 文件坏了不报错、也不影响之后写入。
        std::fs::write(&p, "not json").unwrap();
        assert!(saved_usage_at(&p, claude, Some("a")).is_none());
        remember_usage_at(&p, claude, &Some("b".into()), &usage("b"), 500);
        assert_eq!(saved_usage_at(&p, claude, Some("b")).map(|u| u.fetched_at), Some(500));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn statusline_only_counts_while_api_succeeded_recently() {
        // 从没问过接口：statusline 再新也要问一次，Fable 这类按模型的周额度只有接口给。
        assert!(!statusline_suffices(None, 1_000_000));
        assert!(statusline_suffices(Some(1_000_000), 1_000_000 + STATUSLINE_FRESH_MS - 1));
        assert!(!statusline_suffices(Some(1_000_000), 1_000_000 + STATUSLINE_FRESH_MS));
    }

    #[test]
    fn profile_usage_cache_reuses_success_for_60s_and_failure_for_10s() {
        let mut cache = std::collections::HashMap::new();
        let work: ProfileUsageKey = ("claude".into(), Some("work".into()));
        let spare: ProfileUsageKey = ("claude".into(), Some("spare".into()));
        assert_eq!(profile_usage_cache_hit(&cache, &work, 1_000, USAGE_FRESH_MS), None);
        cache.insert(work.clone(), (1_000, Ok(ProviderUsage::default())));
        cache.insert(spare.clone(), (1_000, Err("USAGE_SERVER".to_string())));
        // 成功结果 60s 内复用，不再打上游
        assert_eq!(
            profile_usage_cache_hit(&cache, &work, 60_999, USAGE_FRESH_MS),
            Some(Ok(ProviderUsage::default()))
        );
        assert_eq!(profile_usage_cache_hit(&cache, &work, 61_000, USAGE_FRESH_MS), None);
        // 失败 10s 内也不重打，之后放行重试
        assert_eq!(profile_usage_cache_hit(&cache, &spare, 10_999, USAGE_FRESH_MS), Some(Err("USAGE_SERVER".to_string())));
        assert_eq!(profile_usage_cache_hit(&cache, &spare, 11_000, USAGE_FRESH_MS), None);
        // 按 (家, 账号) 分键：别的账号不命中
        // 声明了更长间隔的家（agy）：成功结果按它的间隔复用，失败仍是 10 秒。
        assert!(profile_usage_cache_hit(&cache, &work, 599_999, 600_000).is_some());
        assert_eq!(profile_usage_cache_hit(&cache, &work, 601_000, 600_000), None);
        assert_eq!(profile_usage_cache_hit(&cache, &spare, 11_000, 600_000), None);
        assert_eq!(
            profile_usage_cache_hit(&cache, &("codex".into(), Some("work".into())), 2_000, USAGE_FRESH_MS),
            None
        );
    }

    /// 联网取用量的间隔按插件声明：agy 每次要起整个 CLI，10 分钟；其余家默认 60 秒。
    #[test]
    fn refetch_interval_follows_the_plugin_declaration() {
        if let Some(agy) = meowo_agent::by_id("antigravity").and_then(|p| p.account()) {
            assert_eq!(agy.usage_refetch_ms(), 10 * 60_000);
        }
        assert_eq!(fresh_ms(meowo_agent::id::CLAUDE), USAGE_FRESH_MS);
    }

    /// 照 Orca：失败从 30 秒起翻倍退避、封顶 15 分钟；429 带 Retry-After 时至少等那么久。
    #[test]
    fn failures_back_off_exponentially_and_honor_retry_after() {
        assert_eq!(backoff_delay(1), 30_000);
        assert_eq!(backoff_delay(2), 60_000);
        assert_eq!(backoff_delay(5), 480_000);
        assert_eq!(backoff_delay(6), 900_000);
        assert_eq!(backoff_delay(40), 900_000);
        assert_eq!(next_attempt_at(0, 1, "USAGE_SERVER"), 30_000);
        assert_eq!(next_attempt_at(0, 1, "USAGE_RATE_LIMITED:600"), 600_000);
        assert_eq!(next_attempt_at(0, 6, "USAGE_RATE_LIMITED:60"), 900_000);
    }

    #[test]
    fn usage_kind_as_str_roundtrip() {
        // as_str→from_str 全量 roundtrip：确保每个 variant 序列化后能正确还原。
        for &k in UsageKind::ALL {
            assert_eq!(
                UsageKind::from_str(k.as_str()),
                k,
                "UsageKind::{k:?} roundtrip 失败"
            );
        }
    }

    #[test]
    fn usage_kind_unknown_maps_to_other() {
        assert_eq!(UsageKind::from_str("nonexistent_kind"), UsageKind::Other);
        assert_eq!(UsageKind::from_str(""), UsageKind::Other);
        assert_eq!(UsageKind::from_str("FIVE_HOUR"), UsageKind::Other); // 大小写不同 → Other
    }

    #[test]
    fn usage_result_only_belongs_to_the_profile_that_started_the_request() {
        assert!(same_profile(&Some("work".into()), &Some("work".into())));
        assert!(same_profile(&None, &None));
        assert!(!same_profile(
            &Some("work".into()),
            &Some("personal".into())
        ));
        assert!(!same_profile(&Some("work".into()), &None));
    }

    /// 账号是**可选**能力槽（不声明它的 agent，卡片不显示登录态、也不给登录入口），但当前五家
    /// 恰好都声明了——所以这里钉的是**矩阵**，不是「全员必须有」。
    ///
    /// 这条曾经写成「每个插件都必须声明 account」。那不是规矩，只是当时三家碰巧都有；
    /// 而更糟的是，前端一直靠「账号查不出来」反推「未登录」，于是一个没有账号能力的 agent 会被
    /// 亮出一个必然失败的登录按钮。契约现在由 `AgentDescriptor::supports_account` 显式承载。
    #[test]
    fn account_capability_matches_the_declared_matrix() {
        let with: std::collections::BTreeSet<&str> =
            all_with_account().map(|p| p.id().as_str()).collect();
        // antigravity 的账号能力只在 Windows 声明：它的 token 在系统凭据库，Windows 凭据管理器能静默读；
        // macOS 读别家 Keychain 条目会弹授权框，不接。
        let mut expected = vec!["claude", "codex", "grok", "kimi", "opencode"];
        if cfg!(target_os = "windows") {
            expected.push("antigravity");
        }
        assert_eq!(
            with,
            expected
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>(),
            "账号能力的覆盖面变了——加/减了 agent，还是漏声明了能力槽？"
        );
        // all_with_account 必须恰好是「声明了 account 的那些」，不多不少。
        for p in meowo_agent::all() {
            assert_eq!(
                p.account().is_some(),
                with.contains(p.id().as_str()),
                "{} 的账号能力与 all_with_account 不一致",
                p.id()
            );
        }
    }

    /// **有账号能力但没登录入口的，必须是登记过的「只读账号」，且描述符告诉前端别给登录按钮。**
    /// 两者一旦脱节，前端就会亮出一个点了必失败的登录按钮：已移除的 gemini 插件当年正是这么翻车的
    /// （它没有登录子命令，`login_args: &[]` 被当成「无入口」）。antigravity 能读账号和用量，
    /// 但 agy 没有登录登出子命令，所以靠 `supports_login: false` 让卡片不出登录按钮。
    #[test]
    fn every_agent_with_account_can_actually_be_logged_in() {
        const READ_ONLY_ACCOUNT: &[&str] = &["antigravity"];
        for p in all_with_account() {
            let inst = p
                .resolve()
                .unwrap_or_else(|| panic!("{} 解析不出安装实况", p.id()));
            let desc = meowo_agent::descriptor::AgentDescriptor::of(p);
            if inst.login_argv().is_some() {
                assert!(desc.supports_login, "{} 有登录入口，描述符却没下发", p.id());
                continue;
            }
            assert!(
                READ_ONLY_ACCOUNT.contains(&p.id().as_str()),
                "{} 有账号能力却没有登录入口——登录按钮会亮出来，点下去必然失败",
                p.id()
            );
            assert!(
                !desc.supports_login,
                "{} 没有登录入口，描述符却让前端显示登录按钮",
                p.id()
            );
        }
    }
}
