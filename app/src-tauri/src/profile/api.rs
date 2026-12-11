use super::{api_of, create_profile_sync, exists, remove_profile_sync, write_api};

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
            protocol: rule.protocol.clone(),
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
        crate::account::clear_cached_usage(
            meowo_agent::by_id(agent)
                .map(|p| p.id())
                .ok_or("未知 agent")?,
        );
        super::after_active_profile_changed(agent);
    }
    eprintln!(
        "Meowo profile[{agent}]: 旧 API 中转已并入账号列表（{}）",
        migrated.as_deref().unwrap_or("空配置，直接删除")
    );
    Ok(())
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
    tauri::async_runtime::spawn_blocking(move || {
        create_api_profile_sync(&provider, &name, api, &secret)
    })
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
    if let Err(e) =
        crate::relay::set_named_secret(&crate::relay::profile_secret_key(provider, &id), &secret)
    {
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
    pub fn create(
        provider: &str,
        name: &str,
        base_url: &str,
        model: &str,
        auth: &str,
        secret: &str,
    ) -> Result<String, String> {
        let api = crate::relay::ProfileApi {
            base_url: base_url.into(),
            model: model.into(),
            auth: auth.into(),
            ..Default::default()
        };
        super::create_api_profile_sync(provider, name, api, secret)
    }
    /// 拉起该账号会话时注入的环境变量。
    pub fn launch_env(provider: &str, id: Option<&str>) -> Vec<(String, String)> {
        let agent = meowo_agent::by_id(provider).expect("已注册的 agent").id();
        super::super::env_of(agent, id)
    }
    /// 用该账号启动时的参数（base 是不带中转参数的原始 argv）。
    pub fn launch_argv(provider: &str, id: Option<&str>, base: &[&str]) -> Vec<String> {
        let agent = meowo_agent::by_id(provider).expect("已注册的 agent").id();
        super::super::argv_of(agent, id, base.iter().map(|s| s.to_string()).collect())
    }
    /// 新建会话窗会钉死的模型。
    pub fn pinned_model(provider: &str) -> Option<String> {
        super::super::pinned_model(meowo_agent::by_id(provider).expect("已注册的 agent").id())
    }
    pub fn set_active(provider: &str, id: &str) -> Result<(), String> {
        crate::settings::update_settings(|s| {
            s.active_profile.insert(provider.to_string(), id.to_string());
            Ok::<_, String>(())
        })
    }
    pub fn remove(provider: &str, id: &str) -> Result<(), String> {
        super::super::remove_profile_sync(provider, id)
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
    /// 对话界面建会话行（不起进程），返回这一行记下的账号。
    pub fn chat_row_profile(provider: &str, cwd: &str, native_id: &str, env: &[(String, String)]) -> Option<String> {
        let sid = crate::acp::session::create_row(provider, cwd, native_id, 1, env).ok()?;
        crate::open_store(&crate::db_path()).ok()?.session_profile(sid).ok().flatten()
    }
    pub fn is_api(provider: &str, id: &str) -> bool {
        super::super::is_api(provider, Some(id))
    }
    /// 与设置弹窗同一个模型列表入口。
    pub async fn list_models(provider: &str, id: Option<&str>, base_url: &str, auth: &str, secret: Option<String>) -> Result<Vec<String>, String> {
        crate::relay::list_profile_api_models(
            provider.to_string(),
            id.map(str::to_string),
            base_url.to_string(),
            auth.to_string(),
            None,
            secret,
        )
        .await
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
        let secret = secret
            .map(|s| crate::relay::strip_invisible(&s).trim().to_string())
            .unwrap_or_default();
        if !secret.is_empty() {
            crate::relay::set_named_secret(
                &crate::relay::profile_secret_key(&provider, &id),
                &secret,
            )?;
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
        Ok(
            crate::relay::named_secret(&crate::relay::profile_secret_key(&provider, &id))
                .unwrap_or_default(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
