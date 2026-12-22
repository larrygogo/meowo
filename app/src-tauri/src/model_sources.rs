//! 选择账号只作用于这条会话。浏览清单只读本地记录，不拿各家的密钥轮询中转。

use meowo_agent::{AgentPlugin, ModelCatalogEntry};
use std::collections::HashMap;
use std::path::Path;

const PIN: &str = "__meowo_model_source";
const UNAVAILABLE: &str = "settings/model_source_unavailable";
const UNKNOWN: &str = "settings/model_unknown";

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelSource {
    pub(crate) id: Option<String>,
    pub(crate) relay: bool,
}

// 切换成功前只在本次恢复调用里传递，避免另一个窗口读到尚未启动的账号。
pub(crate) struct ResumeSource {
    pub(crate) profile: Option<String>,
    pub(crate) selections: HashMap<String, String>,
}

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
        let current = if let Some(sid) = session_id {
            let row = crate::open_store(&crate::db_path())?
                .session_header(sid)
                .map_err(|_| UNAVAILABLE)?;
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
                    agent.account().is_none()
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

pub(crate) fn checked_api(
    agent: &'static dyn AgentPlugin,
    source: &ModelSource,
) -> Result<Option<crate::relay::ProfileApi>, String> {
    let provider = agent.id().as_str();
    if crate::settings::load_settings()
        .relay
        .rule(agent.id())
        .is_some()
    {
        return Err(UNAVAILABLE.into());
    }
    let api = if let Some(id) = source.id.as_deref() {
        if crate::profile::slug(id) != id || !crate::profile::exists(provider, id) {
            return Err(UNAVAILABLE.into());
        }
        let api = crate::profile::api_of(provider, id);
        if api
            .as_ref()
            .is_some_and(|api| crate::relay::profile_api_env(provider, id, api).is_empty())
        {
            return Err(UNAVAILABLE.into());
        }
        api
    } else {
        None
    };
    if api.is_some() != source.relay {
        return Err(UNAVAILABLE.into());
    }
    if api.is_none() && agent.account().is_some() {
        let signed_in = crate::account::installation_for_profile(agent.id(), source.id.as_deref())
            .and_then(|inst| crate::account::account_in(agent.id(), &inst))
            .is_some_and(|account| !account.login_expired);
        if !signed_in {
            return Err(UNAVAILABLE.into());
        }
    }
    Ok(api)
}

pub(crate) fn select(
    agent: &'static dyn AgentPlugin,
    source: ModelSource,
    selections: &mut HashMap<String, String>,
    cwd: &Path,
) -> Result<Option<String>, String> {
    let api = checked_api(agent, &source)?;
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
}

pub(crate) fn read_pin(args: &HashMap<String, String>) -> Result<Option<ModelSource>, String> {
    args.get(PIN)
        .map(|json| serde_json::from_str(json).map_err(|_| UNAVAILABLE.to_owned()))
        .transpose()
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

pub(crate) fn pending_profile(
    agent: &'static dyn AgentPlugin,
    args: &HashMap<String, String>,
) -> Result<Option<String>, String> {
    if let Some(source) = read_pin(args)? {
        checked_api(agent, &source)?;
        Ok(source.id)
    } else {
        Ok(crate::profile::active_id(agent.id().as_str()))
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
    let Some(source) = stored_source(&store, sid)? else {
        return Ok(None);
    };
    let id = store.session_profile(sid).map_err(|e| e.to_string())?;
    if source.id != id {
        return Err(UNAVAILABLE.into());
    }
    checked_api(agent, &source)?;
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
    let Some(source) = read_pin(selections)? else {
        return Ok(crate::profile::argv_of(agent.id(), profile, argv));
    };
    if source.id.as_deref() != profile {
        return Err(UNAVAILABLE.into());
    }
    if !source.relay {
        return Ok(argv);
    }
    let id = profile.ok_or(UNAVAILABLE)?;
    let mut api = checked_api(agent, &source)?.ok_or(UNAVAILABLE)?;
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
