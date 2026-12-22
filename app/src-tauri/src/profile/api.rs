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
            models: Vec::new(),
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

/// 账号的模型列表落到 CLI 自己的配置里（只有环境变量认不了多个模型的家要，如 Kimi 的 config.toml）。
/// 没有账号目录的家（antigravity）不写：它的模型列表随启动环境变量带上。
fn write_model_files(agent: &str, id: &str) {
    let (Some(api), Some(cap)) = (api_of(agent, id), crate::relay::api_profile_cap(agent)) else { return };
    let Some(agent_id) = crate::agent_id(agent) else { return };
    let Some(inst) = super::installation_of(agent_id, id) else { return };
    if let Err(e) = crate::relay::write_profile_models(cap, &api, &inst.data_dir) {
        eprintln!("Meowo profile[{agent}/{id}]: 模型列表写不进 CLI 配置：{e}");
    }
}

/// 向中转拉一次模型列表，存进账号配置并同步到 CLI 配置。拉不到就保留旧列表（中转临时不通
/// 不该让会话里能换的模型变少）。保存账号后、Meowo 启动时在后台跑，不挡界面。
pub(crate) async fn refresh_profile_models(agent: String, id: String) -> Result<(), String> {
    let api = api_of(&agent, &id).ok_or("不是 API 账号")?;
    let key = crate::relay::named_secret(&crate::relay::profile_secret_key(&agent, &id)).ok_or("没有密钥")?;
    let models = crate::relay::list_profile_api_model_catalog(
        agent.clone(),
        Some(id.clone()),
        api.base_url.clone(),
        api.auth.clone(),
        Some(api.protocol.clone()),
        Some(key.clone()),
    )
    .await?;
    tauri::async_runtime::spawn_blocking(move || {
        let current = crate::relay::named_secret(&crate::relay::profile_secret_key(&agent, &id));
        if current.as_ref() != Some(&key) {
            return Ok(());
        }
        store_models(&agent, &id, &api, models)
    })
        .await
        .map_err(|e| e.to_string())?
}

/// 存模型列表：重新读一遍账号配置再改（拉列表期间用户可能改过账号），只动 `models`。
fn store_models(agent: &str, id: &str, fetched_from: &crate::relay::ProfileApi, models: Vec<meowo_agent::RelayModel>) -> Result<(), String> {
    let Some(mut api) = api_of(agent, id) else { return Ok(()) };
    // 拉的途中用户把账号改到了别的中转：这份是旧中转的列表，丢掉（改账号时已另起一次刷新）。
    if !api.same_catalog_source(fetched_from) {
        return Ok(());
    }
    if api.models != models {
        api.models = models;
        write_api(agent, id, &api)?;
    }
    write_model_files(agent, id);
    Ok(())
}

/// 后台刷新一个账号的模型列表，失败只记日志。
pub(crate) fn spawn_refresh_models(agent: &str, id: &str) {
    let (agent, id) = (agent.to_string(), id.to_string());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = refresh_profile_models(agent.clone(), id.clone()).await {
            eprintln!("Meowo profile[{agent}/{id}]: 刷新模型列表失败：{e}");
        }
    });
}

/// Meowo 启动时刷新所有 API 账号的模型列表（中转上新加的模型，下次开会话就能选）。
pub(crate) fn refresh_all_models() {
    let settings = crate::settings::load_settings();
    for (agent, profiles) in &settings.profiles {
        for profile in profiles {
            if api_of(agent, &profile.id).is_some() {
                spawn_refresh_models(agent, &profile.id);
            }
        }
    }
}

/// 新建会话窗里改 API 账号的模型：改的是账号选定的模型（之后新开的会话都用它），不改别的。
/// 只认中转报过的模型或原来的模型，防止把账号改成中转上没有的名字。
#[tauri::command]
pub(crate) async fn set_api_profile_model(provider: String, id: String, model: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || set_model_sync(&provider, &id, &model))
        .await
        .map_err(|e| e.to_string())?
}

fn set_model_sync(provider: &str, id: &str, model: &str) -> Result<(), String> {
    let mut api = api_of(provider, id).ok_or("没有这个账号")?;
    let model = model.trim().to_string();
    if model.is_empty() || (model != api.model && !api.models.iter().any(|entry| entry.id == model)) {
        return Err(format!("中转没有这个模型：{model}"));
    }
    if api.model != model {
        api.model = model;
        write_api(provider, id, &api)?;
        write_model_files(provider, id);
    }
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
    let agent = provider.clone();
    let id = tauri::async_runtime::spawn_blocking(move || {
        create_api_profile_sync(&provider, &name, api, &secret)
    })
    .await
    .map_err(|e| e.to_string())??;
    spawn_refresh_models(&agent, &id);
    Ok(id)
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
    pub fn logged_in_as(provider: &str, id: Option<&str>) -> bool {
        let agent = meowo_agent::by_id(provider).expect("已注册的 agent").id();
        crate::install::logged_in_as(agent, id)
    }
    /// 和对话、终端恢复共用账号选择，直接检查下次启动要注入的变量，不起真实进程。
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub fn resume_env(native_id: &str) -> Result<Vec<(String, String)>, String> {
        let store = crate::open_store(&crate::db_path())?;
        let sid = store.find_session_id_pub(native_id).unwrap().expect("已有会话");
        crate::terminal::ensure_resumable_profile(sid)?;
        let provider = store.session_provider(sid).unwrap();
        let target = crate::terminal::prepare_session_for_active_profile(&provider, native_id)?;
        let agent = meowo_agent::by_id(&provider).expect("已注册的 agent");
        Ok(crate::terminal::launch_env_for_exact_profile(agent, target.as_deref()))
    }
    /// 对话里给这条会话单独选了账号（只写标记和账号，不起进程）。
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub fn pin(native_id: &str, id: &str) {
        let store = crate::open_store(&crate::db_path()).unwrap();
        let sid = store.find_session_id_pub(native_id).unwrap().expect("已有会话");
        let mut args = crate::session_settings::stored_selections(&store, sid);
        let source = crate::model_sources::ModelSource { id: Some(id.into()), relay: true };
        crate::model_sources::pin_source(&mut args, &source).unwrap();
        store.set_session_source(sid, Some(id), &serde_json::to_string(&args).unwrap(), crate::now_ms()).unwrap();
    }
    /// 用该账号启动时的参数（base 是不带中转参数的原始 argv）。
    pub fn launch_argv(provider: &str, id: Option<&str>, base: &[&str]) -> Vec<String> {
        let agent = meowo_agent::by_id(provider).expect("已注册的 agent").id();
        super::super::argv_of(agent, id, base.iter().map(|s| s.to_string()).collect())
    }
    /// 走新建会话实际的账号校验、标记和参数拼装，不启动 CLI。
    pub fn new_session_argv(provider: &str, id: &str, model: &str) -> Result<Vec<String>, String> {
        let agent = meowo_agent::by_id(provider).unwrap();
        let source = crate::model_sources::ModelSource { id: Some(id.into()), relay: true };
        let mut args = std::collections::HashMap::from([("model".into(), model.into())]);
        let profile = crate::model_sources::new_session_profile(agent, Some(source), &mut args, std::path::Path::new("."))?;
        assert_eq!(profile.as_deref(), Some(id));
        assert_eq!(crate::model_sources::read_pin(&args)?.unwrap().id, profile);
        crate::model_sources::launch_argv(agent, profile.as_deref(), &args, vec![provider.into()])
    }
    /// 后台刷新拉到模型列表后的那一步（不联网）。
    pub fn store_models(provider: &str, id: &str, models: &[&str]) -> Result<(), String> {
        let api = super::api_of(provider, id).unwrap_or_default();
        super::store_models(provider, id, &api, models.iter().map(|m| meowo_agent::RelayModel::new(*m, *m)).collect())
    }
    /// 新建会话窗里换 API 账号的模型。
    pub fn set_model(provider: &str, id: &str, model: &str) -> Result<(), String> {
        super::set_model_sync(provider, id, model)
    }
    /// 新建会话窗能换的模型（少于两个为空）。
    pub fn switchable_models(provider: &str) -> Vec<String> {
        super::super::active_api_models(meowo_agent::by_id(provider).expect("已注册的 agent").id())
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
        let Some(old) = api_of(&provider, &id).filter(|_| exists(&provider, &id)) else {
            return Err("没有这个账号".to_string());
        };
        let secret = secret
            .map(|s| crate::relay::strip_invisible(&s).trim().to_string())
            .unwrap_or_default();
        let same_key = secret.is_empty()
            || crate::relay::named_secret(&crate::relay::profile_secret_key(&provider, &id)).as_ref() == Some(&secret);
        if same_key && api.same_catalog_source(&old) {
            api.models = old.models;
        }
        write_api(&provider, &id, &api)?;
        write_model_files(&provider, &id);
        if !secret.is_empty() {
            crate::relay::set_named_secret(
                &crate::relay::profile_secret_key(&provider, &id),
                &secret,
            )?;
        }
        spawn_refresh_models(&provider, &id);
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
