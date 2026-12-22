//! 选择账号只作用于这条会话。浏览清单只读本地记录，不拿各家的密钥轮询中转。

use meowo_agent::{AgentPlugin, ModelCatalogEntry};
use std::collections::HashMap;
use std::path::Path;

pub(crate) const PIN: &str = "__meowo_model_source";
pub(crate) const USED: &str = "__meowo_used_sources";
const UNAVAILABLE: &str = "settings/model_source_unavailable";
const UNKNOWN: &str = "settings/model_unknown";

pub(crate) use meowo_protocol::bridge::ModelSource;

#[derive(serde::Serialize)]
pub(crate) struct SourceView {
    id: Option<String>,
    name: String,
    relay: bool,
    current: bool,
    models: Vec<ModelCatalogEntry>,
}

fn saved_models(
    agent: &'static dyn AgentPlugin,
    mut api: crate::relay::ProfileApi,
) -> Vec<ModelCatalogEntry> {
    crate::relay::catalog::prefer(&mut api.models, &api.model);
    let native = if agent.launch_reasoning_levels().is_empty() {
        Vec::new()
    } else {
        agent.model_catalog(&[])
    };
    let mut models = crate::relay::catalog::entries(agent.id().as_str(), api.models, &native);
    for model in &mut models {
        model.is_default = model.id == api.model.trim();
    }
    models
}

fn official_models(
    agent: &'static dyn AgentPlugin,
    id: Option<&str>,
    cwd: Option<&Path>,
) -> Vec<ModelCatalogEntry> {
    let env = crate::profile::env_of(agent.id(), id);
    let mut models = agent.model_catalog(&env);
    if models.is_empty() && agent.model_catalog_command().is_some() {
        models = crate::session_settings::catalog_for(agent, &env, cwd);
    }
    if let Some(option) = agent
        .launch_options()
        .iter()
        .find(|o| o.id == "model" && !o.in_session_only)
    {
        for choice in option.choices {
            if !choice.args.is_empty() && !models.iter().any(|m| m.id == choice.id) {
                models.push(ModelCatalogEntry::new(choice.id, choice.label));
            }
        }
    }
    models
}

#[tauri::command]
pub(crate) async fn model_sources(
    provider: String,
    session_id: Option<i64>,
    cwd: Option<String>,
) -> Result<Vec<SourceView>, String> {
    let agent = meowo_agent::by_id(&provider).ok_or(UNAVAILABLE)?;
    let profiles = crate::profile::list_profiles(provider.clone()).await;
    tauri::async_runtime::spawn_blocking(move || {
        if crate::settings::load_settings()
            .relay
            .rule(agent.id())
            .is_some()
        {
            return Ok(Vec::new());
        }
        let cwd = cwd
            .as_deref()
            .and_then(|dir| crate::terminal::validate_new_session_cwd(dir).ok());
        let mut before = Vec::new();
        let current = if let Some(sid) = session_id {
            let store = crate::open_store(&crate::db_path())?;
            let row = store.session_header(sid).map_err(|_| UNAVAILABLE)?;
            before = used(&crate::session_settings::stored_selections(&store, sid));
            if row.provider != provider {
                return Err(UNAVAILABLE.to_owned());
            }
            row.profile
        } else {
            crate::profile::active_id(&provider)
        };
        let mut sources = Vec::new();
        for profile in profiles {
            let selected = profile.id == current;
            let relay = profile.api.is_some();
            let signed_in = match &profile.api {
                Some(api) => api.has_secret,
                None => {
                    before.contains(&profile.id)
                        || agent.account().is_none()
                        || profile.account.as_ref().is_some_and(|a| !a.login_expired)
                }
            };
            if !signed_in && !selected {
                continue;
            }
            let name = if profile.name.trim().is_empty() {
                profile
                    .api
                    .map(|a| a.host)
                    .or_else(|| {
                        profile
                            .account
                            .and_then(|a| a.email.or(a.display_name).or(a.login_label))
                    })
                    .unwrap_or_default()
            } else {
                profile.name
            };
            let mut models = if !signed_in || (selected && session_id.is_some()) {
                Vec::new()
            } else if relay {
                profile
                    .id
                    .as_deref()
                    .and_then(|id| crate::profile::api_of(&provider, id))
                    .map(|api| saved_models(agent, api))
                    .unwrap_or_default()
            } else {
                official_models(agent, profile.id.as_deref(), cwd.as_deref().map(Path::new))
            };
            models.retain(|model| {
                agent.model_launch_flag().is_some() || meowo_agent::declared_model(agent, &model.id)
            });
            sources.push(SourceView {
                id: profile.id,
                name,
                relay,
                current: selected,
                models,
            });
        }
        Ok(sources)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn validate_model(
    agent: &dyn AgentPlugin,
    model: &str,
    relay: bool,
    models: &[ModelCatalogEntry],
) -> Result<(), String> {
    if !relay && meowo_agent::declared_model(agent, model)
        || agent.model_launch_flag().is_some() && meowo_agent::model_id_allowed(model, models)
    {
        Ok(())
    } else {
        Err(UNKNOWN.into())
    }
}

/// 账号还在、类型没变、API 账号的密钥也在。登录有没有过期不在这里查：重开时交给 CLI 判断，
/// 对话里会给「去登录」。
fn matching_api(
    agent: &'static dyn AgentPlugin,
    source: &ModelSource,
) -> Result<Option<crate::relay::ProfileApi>, String> {
    let provider = agent.id().as_str();
    if crate::settings::load_settings().relay.rule(agent.id()).is_some() {
        return Err(UNAVAILABLE.into());
    }
    let api = match source.id.as_deref() {
        Some(id) if crate::profile::slug(id) != id || !crate::profile::exists(provider, id) => {
            return Err(UNAVAILABLE.into());
        }
        Some(id) => crate::profile::api_of(provider, id).map(|api| (id, api)),
        None => None,
    };
    if api.as_ref().is_some_and(|(id, api)| crate::relay::profile_api_env(provider, id, api).is_empty())
        || api.is_some() != source.relay
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(api.map(|(_, api)| api))
}

fn signed_in(agent: &'static dyn AgentPlugin, id: Option<&str>) -> bool {
    agent.account().is_none()
        || crate::account::installation_for_profile(agent.id(), id)
            .and_then(|inst| crate::account::account_in(agent.id(), &inst))
            .is_some_and(|account| !account.login_expired)
}

/// 新建时只接受经过校验的账号和模型。内部的会话标记、历史账号都不能用启动选项伪造。
pub(crate) fn new_session_profile(
    agent: &'static dyn AgentPlugin,
    source: Option<ModelSource>,
    selections: &mut HashMap<String, String>,
    cwd: &Path,
) -> Result<Option<String>, String> {
    clear_pin(selections);
    let relay_profile = selections.remove("relay_profile");
    if let Some(source) = source {
        return select(agent, source, selections, cwd);
    }

    // 旧手机端只能为活跃 API 账号临时选模型。未选账号时仍按原来的固定模型规则启动。
    let active = crate::profile::active_id(agent.id().as_str());
    if let Some(profile) = relay_profile {
        let model = selections.get_mut("model").ok_or(UNKNOWN)?;
        if active.as_ref() != Some(&profile) || !crate::profile::active_api_models(agent.id()).contains(model) {
            return Err(UNKNOWN.into());
        }
        *model = agent.profile_model_id(model);
    } else if crate::profile::pinned_model(agent.id()).is_some() {
        selections.remove("model");
    } else {
        let env = crate::profile::env_of(agent.id(), active.as_deref());
        crate::session_settings::check_model_selection(agent, selections, &env, Some(cwd))?;
    }
    Ok(active)
}

pub(crate) fn select(
    agent: &'static dyn AgentPlugin,
    source: ModelSource,
    selections: &mut HashMap<String, String>,
    cwd: &Path,
) -> Result<Option<String>, String> {
    let api = matching_api(agent, &source)?;
    if api.is_none() && !used(selections).contains(&source.id) && !signed_in(agent, source.id.as_deref()) {
        return Err(UNAVAILABLE.into());
    }
    let model = selections.get_mut("model").ok_or(UNKNOWN)?;
    let mut models = match api {
        Some(api) => saved_models(agent, api),
        None => official_models(agent, source.id.as_deref(), Some(cwd)),
    };
    if !source.relay
        && !models.iter().any(|m| m.id == *model)
        && !meowo_agent::declared_model(agent, model)
    {
        let env = crate::profile::env_of(agent.id(), source.id.as_deref());
        models = crate::session_settings::catalog_for(agent, &env, Some(cwd));
    }
    validate_model(agent, model, source.relay, &models)?;
    if source.relay {
        *model = agent.profile_model_id(model);
    }
    pin_source(selections, &source)?;
    Ok(source.id)
}

pub(crate) fn pin_source(
    selections: &mut HashMap<String, String>,
    source: &ModelSource,
) -> Result<(), String> {
    selections.insert(
        PIN.into(),
        serde_json::to_string(source).map_err(|_| UNAVAILABLE)?,
    );
    Ok(())
}

pub(crate) fn clear_pin(selections: &mut HashMap<String, String>) {
    selections.remove(PIN);
    selections.remove(USED);
}

pub(crate) fn read_pin(args: &HashMap<String, String>) -> Result<Option<ModelSource>, String> {
    args.get(PIN)
        .map(|json| serde_json::from_str(json).map_err(|_| UNAVAILABLE.to_owned()))
        .transpose()
}

/// 这条会话用过的账号。靠配置文件里的密钥工作的账号读不出登录身份，只按「已登录」筛的话，
/// 从它换走以后清单里就没有它了，再也换不回来。
fn used(args: &HashMap<String, String>) -> Vec<Option<String>> {
    args.get(USED).and_then(|json| serde_json::from_str(json).ok()).unwrap_or_default()
}

pub(crate) fn remember_used(args: &mut HashMap<String, String>, id: Option<&str>) {
    let mut ids = used(args);
    if !ids.iter().any(|known| known.as_deref() == id) {
        ids.push(id.map(str::to_owned));
    }
    args.insert(USED.into(), serde_json::json!(ids).to_string());
}

pub(crate) fn stored_source(
    store: &meowo_store::Store,
    sid: i64,
) -> Result<Option<ModelSource>, String> {
    let Some(json) = store.session_launch_args(sid).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let args: HashMap<String, String> = serde_json::from_str(&json).unwrap_or_default();
    read_pin(&args)
}

/// 仍然有效的标记。那个账号已经删掉时不再算数，会话跟全局账号走：否则它从此打不开，而换账号
/// 又要求会话开着，用户没有出路。
fn live_pin(agent: &'static dyn AgentPlugin, args: &HashMap<String, String>) -> Result<Option<ModelSource>, String> {
    Ok(read_pin(args)?.filter(|source| {
        source.id.as_deref().is_none_or(|id| crate::profile::exists(agent.id().as_str(), id))
    }))
}

pub(crate) fn pending_profile(
    agent: &'static dyn AgentPlugin,
    args: &HashMap<String, String>,
) -> Result<Option<String>, String> {
    match live_pin(agent, args)? {
        Some(source) => {
            matching_api(agent, &source)?;
            Ok(source.id)
        }
        None => Ok(crate::profile::active_id(agent.id().as_str())),
    }
}

pub(crate) fn pinned_profile(
    agent: &'static dyn AgentPlugin,
    session_id: &str,
) -> Result<Option<Option<String>>, String> {
    let store = crate::open_store(&crate::db_path())?;
    let Some(sid) = store
        .find_session_id_pub(session_id)
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    let args = crate::session_settings::stored_selections(&store, sid);
    let id = store.session_profile(sid).map_err(|e| e.to_string())?;
    // 标记和账号在同一笔事务里写。对不上说明标记的账号删掉后会话已经跟着全局走了。
    let Some(source) = live_pin(agent, &args)?.filter(|source| source.id == id) else {
        return Ok(None);
    };
    matching_api(agent, &source)?;
    Ok(Some(id))
}

pub(crate) fn launch_catalog(
    agent: &'static dyn AgentPlugin,
    selections: &HashMap<String, String>,
    env: &[(String, String)],
) -> Option<Vec<ModelCatalogEntry>> {
    if !read_pin(selections).ok()??.relay {
        return None;
    }
    let (_, id) = env
        .iter()
        .find(|(name, _)| name == crate::profile::PROFILE_ENV)?;
    let api = crate::profile::api_of(agent.id().as_str(), id)?;
    let mut models = saved_models(agent, api);
    for entry in &mut models {
        entry.id = agent.profile_model_id(&entry.id);
    }
    let selected = selections.get("model")?;
    models
        .iter()
        .any(|model| &model.id == selected)
        .then_some(models)
}

// 有些插件把中转默认模型写在命令行最后。只为本次启动替换它，不修改账号文件。
pub(crate) fn launch_argv(
    agent: &'static dyn AgentPlugin,
    profile: Option<&str>,
    selections: &HashMap<String, String>,
    argv: Vec<String>,
) -> Result<Vec<String>, String> {
    // 参数必须和注入的环境变量是同一个账号，标记对不上时以实际启动的账号为准。
    let Some(source) = read_pin(selections)?.filter(|source| source.id.as_deref() == profile) else {
        return Ok(crate::profile::argv_of(agent.id(), profile, argv));
    };
    if !source.relay {
        return Ok(argv);
    }
    let id = profile.ok_or(UNAVAILABLE)?;
    let mut api = matching_api(agent, &source)?.ok_or(UNAVAILABLE)?;
    if let Some(model) = selections.get("model") {
        if let Some(entry) = api
            .models
            .iter()
            .find(|m| agent.profile_model_id(&m.id) == *model)
        {
            api.model.clone_from(&entry.id);
        }
    }
    Ok(crate::relay::profile_api_argv(
        agent.id().as_str(),
        id,
        &api,
        argv,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_official_default_is_distinct_from_no_selection() {
        let mut args = HashMap::new();
        assert!(read_pin(&args).unwrap().is_none());
        let official = ModelSource {
            id: None,
            relay: false,
        };
        args.insert(PIN.into(), serde_json::to_string(&official).unwrap());
        let pinned = read_pin(&args).unwrap().unwrap();
        assert!(!pinned.relay && pinned.id.is_none());
        args.insert(PIN.into(), "invalid".to_owned());
        assert!(read_pin(&args).is_err());
        clear_pin(&mut args);
        assert!(read_pin(&args).unwrap().is_none());
    }

    #[test]
    fn accounts_used_before_are_remembered_once() {
        let mut args = HashMap::new();
        for id in [None, Some("work"), None] {
            remember_used(&mut args, id);
        }
        assert_eq!(used(&args), vec![None, Some("work".to_owned())]);
        clear_pin(&mut args);
        assert!(used(&args).is_empty());
    }

    #[test]
    fn relay_arguments_follow_the_session_even_when_the_account_default_differs() {
        let plugin = meowo_agent::by_id("codex").unwrap();
        let api = crate::relay::ProfileApi {
            model: "first".to_owned(),
            models: vec![meowo_agent::RelayModel::new("other", "Other")],
            ..Default::default()
        };
        let catalog = saved_models(plugin, api);
        assert_eq!(catalog.len(), 2);
        assert!(catalog[0].is_default);
        let args = HashMap::from([("model".to_owned(), "other".to_owned())]);
        let flags = meowo_agent::resolve_session_args(plugin, &args, &catalog, &[], false);
        assert!(flags.windows(2).any(|args| args == ["-m", "other"]));
    }

    #[test]
    fn relay_selection_must_belong_to_that_account() {
        let agent = meowo_agent::by_id("codex").unwrap();
        let models = [meowo_agent::ModelCatalogEntry::new("shared", "Shared")];
        assert!(validate_model(agent, "shared", true, &models).is_ok());
        assert!(validate_model(agent, "another", true, &models).is_err());
        assert!(validate_model(
            agent,
            "--config",
            true,
            &[meowo_agent::ModelCatalogEntry::new("--config", "Unsafe")]
        )
        .is_err());
    }
}
