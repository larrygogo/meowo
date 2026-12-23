//! 账号相关：跨账号恢复的会话资料同步、会话所属账号校验、按账号拼启动环境，
//! 以及切换账号后把托管会话重启到新账号（apply_active_profile_to_sessions）。
//! 从 terminal.rs 按职责拆出（只搬不改）。

use super::*;

/// 恢复、切号重启和前端询问共用插件声明，避免重启后又落回原账号。
pub(super) fn supports_cross_account_resume(provider: Option<&str>) -> bool {
    meowo_agent::resolve(provider).is_some_and(|agent| agent.supports_cross_account_resume())
}

/// 恢复会话的账号推导。唯一的生产调用方曾是 macOS 聚焦回退的 `launch_env_for_session`——
/// 它算出的 env 只喂给内联前缀，已随该前缀一并删除（密钥不得进可见命令行，见
/// `env_source_prefix_posix` 的起因注释）；本函数现仅单测在用。
#[cfg(test)]
fn resume_profile(
    provider: Option<&str>,
    stored: Option<String>,
    active: Option<String>,
) -> Option<String> {
    if supports_cross_account_resume(provider) {
        active
    } else {
        stored
    }
}

/// 该会话（按 agent 的 session id）跑在哪个账号上。查不到 → None（默认账号）。
pub(super) fn profile_of_session(session_id: &str) -> Option<String> {
    let store = meowo_store::Store::open(crate::db_path()).ok()?;
    let sid = store.find_session_id_pub(session_id).ok()??;
    store.session_profile(sid).ok().flatten()
}

/// 按会话行 id 核对：这条会话的所属账号还在，能在终端恢复。读不到会话行时放行，交给恢复本身报错。
pub(crate) fn ensure_resumable_profile(sid: i64) -> Result<(), String> {
    let Ok(store) = open_store(&db_path()) else {
        return Ok(());
    };
    let Ok(header) = store.session_header(sid) else {
        return Ok(());
    };
    ensure_session_profile_available(&header.provider, &header.cc_session_id)
}

pub(super) fn ensure_session_profile_available(provider: &str, session_id: &str) -> Result<(), String> {
    // 跨账号迁移的 agent 恢复时用当前活跃账号；旧账号即使已删除，也不该阻止一个仍能在
    // 其他目录找到 transcript 的会话被接管。目标账号由 active_id 保证一定是已注册且
    // 目录存在的 profile。
    if supports_cross_account_resume(Some(provider)) {
        return Ok(());
    }
    let Some(profile) = profile_of_session(session_id) else {
        return Ok(());
    };
    let agent = meowo_agent::resolve(Some(provider)).ok_or("未知 agent")?;
    validate_session_profile_reference(
        Some(&profile),
        crate::profile::exists(agent.id().as_str(), &profile),
    )
}

/// 目标已有同长同 mtime 的副本时跳过复制。跨账号 takeover/restart 会背靠背同步两次
/// （杀进程前先做一次可恢复副本 + 启动前补最终增量），无此判断第二遍会把整棵会话树
/// （transcript 可达数百 MB）原样重拷一遍。Windows 的 CopyFileEx 保留写入时间，macOS
/// 的 clonefile 亦然；平台不保留 mtime 时判定不成立，退化为照常复制，只是失去优化。
///
/// 目标比源更新时也不复制：那是目标账号上接着写过的内容，拿旧副本盖上去就把它丢了。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn target_up_to_date(source: &std::path::Path, target: &std::path::Path) -> bool {
    let Some((source_meta, target_meta)) = std::fs::metadata(source)
        .ok()
        .zip(std::fs::metadata(target).ok())
    else {
        return false;
    };
    let Some((source_mtime, target_mtime)) = source_meta.modified().ok().zip(target_meta.modified().ok()) else {
        return false;
    };
    target_mtime > source_mtime || (source_meta.len() == target_meta.len() && source_mtime == target_mtime)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn copy_dir_merge(source: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(target).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(source).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let destination = target.join(entry.file_name());
        if entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_dir()
        {
            copy_dir_merge(&entry.path(), &destination)?;
        } else if !target_up_to_date(&entry.path(), &destination) {
            std::fs::copy(entry.path(), destination).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// 按插件声明的规格，把一个会话的 session 级数据复制到目标账号目录。
/// 目录名与布局全部来自 `spec`——本函数不认识任何具体 agent。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn sync_session_files(
    spec: &meowo_agent::profile::CrossAccountSession,
    source: &std::path::Path,
    target_root: &std::path::Path,
    session_id: &str,
    prefix_bytes: Option<u64>,
) -> Result<(), String> {
    // 数据根按插件声明的层数上溯（claude 3 / codex 5 / kimi 6，各自的实测出处在插件里）。
    let source_root = source
        .ancestors()
        .nth(spec.transcript_depth)
        .ok_or("会话路径格式异常")?;
    // 会话历史已合成一份时（账号的 projects 等是指向默认目录的链接），两个根的路径不同、指的却是
    // 同一批文件：按路径比会把文件拷到它自己身上。
    let same_place = |a: &std::path::Path, b: &std::path::Path| {
        a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
    };
    if same_place(source_root, target_root) {
        return Ok(());
    }
    let relative_probe = source.strip_prefix(source_root).ok();
    if let Some(rel) = relative_probe {
        if same_place(source, &target_root.join(rel)) {
            return Ok(());
        }
    }
    // 一律**按原相对路径**落到目标账号下：日期分层（codex）、工作区哈希目录（kimi）、
    // 项目目录（claude）都原样保留——各家 resume 就是按自己那套路径找会话的，宿主不必
    // 认识其中任何一层，也就不会因为某家改了目录名而搬错地方。
    let relative = source
        .strip_prefix(source_root)
        .map_err(|_| "会话路径不在数据根之下".to_string())?;
    let target = target_root.join(relative);
    if spec.session_dir_up == 0 {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        if spec.append_only_history || prefix_bytes.is_some() {
            // 同一父线程被分叉引用后，目标可能只保留到分叉点。原线程本身切号也要做前缀核对。
            let end = match prefix_bytes {
                Some(end) => end,
                None => source.metadata().map_err(|_| "session/incomplete-history")?.len(),
            };
            sync_fork_prefix(source, &target, end).map_err(|_| "session/incomplete-history")?;
        } else if !target_up_to_date(source, &target) {
            std::fs::copy(source, &target).map_err(|error| format!("同步会话失败：{error}"))?;
        }
    } else {
        // 正文只是会话目录里的一个文件（kimi）：整棵搬，否则 blobs/侧车留在原账号，
        // 搬过去的是一份它自己读不全的副本。
        let session_dir = source
            .ancestors()
            .nth(spec.session_dir_up)
            .ok_or("会话目录路径格式异常")?;
        let session_rel = session_dir
            .strip_prefix(source_root)
            .map_err(|_| "会话目录不在数据根之下".to_string())?;
        copy_dir_merge(session_dir, &target_root.join(session_rel))?;
    }

    // 回滚历史、环境快照、任务等按 session id 分目录保存的数据桶。
    for bucket in spec.session_buckets {
        let from = source_root.join(bucket).join(session_id);
        if from.is_dir() {
            copy_dir_merge(&from, &target_root.join(bucket).join(session_id))?;
        }
    }
    if !spec.subagents_beside_transcript {
        return Ok(());
    }
    // 子 agent 数据位于 transcript 同级的 `<session-id>/` 目录。
    let subagents = source.with_extension("");
    if subagents.is_dir() {
        copy_dir_merge(
            &subagents,
            &target.parent().unwrap_or(target_root).join(session_id),
        )?;
    }
    Ok(())
}

/// 分叉时记录的边界在复制前后都有效。源文件可能仍在追加，不能先看长度再整份复制。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn sync_fork_prefix(source: &std::path::Path, target: &std::path::Path, end: u64) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Read, Seek};
    let mut input = std::fs::File::open(source)?;
    let meta = input.metadata()?;
    if end == 0 || meta.len() < end {
        return Err(Error::from(ErrorKind::UnexpectedEof));
    }
    // 已有的内容只能原样保留或补长。切回原账号时，短副本即使时间较新也绝不能截断原件。
    let previous = match std::fs::File::open(target) {
        Ok(mut existing) => {
            existing.try_lock()?;
            let len = existing.metadata()?.len();
            let mut remaining = len.min(end);
            let (mut a, mut b) = ([0u8; 8192], [0u8; 8192]);
            while remaining > 0 {
                let n = remaining.min(a.len() as u64) as usize;
                input.read_exact(&mut a[..n])?;
                existing.read_exact(&mut b[..n])?;
                if a[..n] != b[..n] {
                    return Err(Error::from(ErrorKind::InvalidData));
                }
                remaining -= n as u64;
            }
            if len >= end {
                return Ok(());
            }
            input.rewind()?;
            Some((existing, len))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let parent = target.parent().ok_or(ErrorKind::InvalidInput)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    if std::io::copy(&mut input.take(end), &mut tmp)? != end {
        return Err(Error::from(ErrorKind::UnexpectedEof));
    }
    // 不能让刚复制的前缀在跨账号扫描时因写入时间较新而压过完整记录。
    tmp.as_file().set_modified(meta.modified()?)?;
    if let Some((existing, len)) = previous {
        if existing.metadata()?.len() != len || target.metadata()?.len() != len {
            return Err(Error::from(ErrorKind::InvalidData));
        }
        // Windows 上打开的目标句柄会让替换返回 ERROR_ACCESS_DENIED。
        drop(existing);
        tmp.persist(target).map_err(|err| err.error)?;
    } else {
        tmp.persist_noclobber(target).map_err(|err| err.error)?;
    }
    Ok(())
}

/// 找不到单条本地 transcript 时决定恢复该用哪个账号：
/// - 目标账号已与默认账号共用会话历史目录（如 Claude 的 `projects/` 已链向 `~/.claude/projects`）时，
///   保留目标账号——切号后不应因为扫描不到某条 `.jsonl` 就静默退回旧账号；
/// - 否则（未共享或链接未建立）退回该会话原账号原样恢复。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn fallback_profile_when_transcript_missing(
    target_profile: Option<String>,
    stored_profile: Option<String>,
    shares_history: bool,
) -> Option<String> {
    if shares_history {
        target_profile
    } else {
        stored_profile
    }
}

/// 把一个会话的资料同步到当前活跃账号目录，返回恢复时该用的账号。
/// 只复制 session 级数据（按插件声明的规格），绝不复制 credentials/settings/plugins。
/// 源文件保留，因此之后切回任意账号仍可按最新副本继续。
///
/// 共用会话库时只换启动账号，未声明支持跨账号恢复时保留原账号。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn prepare_session_for_active_profile(
    provider: &str,
    session_id: &str,
) -> Result<Option<String>, String> {
    let Some(agent) = meowo_agent::resolve(Some(provider)) else {
        return Ok(profile_of_session(session_id));
    };
    // 会话里单独选过账号的，恢复、分叉、转终端都留在那个账号，不跟全局活跃账号走。
    if let Some(profile) = crate::model_sources::pinned_profile(agent, session_id)? {
        return Ok(profile);
    }
    if !agent.supports_cross_account_resume() {
        return Ok(profile_of_session(session_id));
    }
    prepare_session_for_profile(agent, session_id, crate::profile::active_id(provider))
}

/// 把会话资料同步到指定账号，返回恢复时该用的账号（找不到历史时可能仍是原账号）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn prepare_session_for_profile(
    agent: &'static dyn meowo_agent::AgentPlugin,
    session_id: &str,
    target_profile: Option<String>,
) -> Result<Option<String>, String> {
    prepare_from_profile(agent, session_id, profile_of_session(session_id), target_profile)
}

/// 切回已用过的引擎时，原生 id 还在 session_bindings 里，不能向当前会话行问它的账号。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn prepare_from_profile(
    agent: &'static dyn meowo_agent::AgentPlugin,
    session_id: &str,
    stored: Option<String>,
    target_profile: Option<String>,
) -> Result<Option<String>, String> {
    let provider = agent.id().as_str();
    let Some(spec) = agent.cross_account_session() else {
        // 共用会话库，无需查找或同步文件。None 就是切回默认登录，不能回退到原中转。
        return Ok(target_profile);
    };
    // 先对齐目标账号的共享目录（如把 `projects/` 链回 `~/.claude/projects`），再查/同步会话文件：
    // 否则新账号或未对齐账号下查不到历史、或 `sync_session_files` 跑在 `sync_shared` 之前。
    if let Some(id) = target_profile.as_deref() {
        crate::profile::sync_shared(agent.id().as_str(), id);
    }
    // 找不到本地 transcript 时不能硬报错：查找只覆盖默认数据目录与托管 profile 目录，
    // 用户自设该 agent 的 config-home（插件本就当一等配置支持）或 transcript 被清理策略
    // 删掉时都查不到，而 agent 自己的 resume 找得到会话。若目标账号已与默认共享历史目录，
    // 直接按目标账号恢复；未共享时退回该会话记录的账号原样恢复。
    let source_dir = crate::profile::data_dir(provider, stored.as_deref());
    let files = match agent.telemetry().and_then(|cap| cap.transcript()) {
        Some(transcript) => transcript.resume_files(source_dir.as_deref(), session_id)?,
        None => Vec::new(),
    };
    if files.is_empty() {
        let shares_history = crate::profile::shares_history_with_default(
            agent.id().as_str(),
            target_profile.as_deref(),
        );
        let fallback = fallback_profile_when_transcript_missing(target_profile, stored, shares_history);
        // 只有确实要回退时才校验原账号，不能阻止其他账号用已有的历史副本接管。
        if let Some(id) = fallback.as_deref().filter(|_| !shares_history) {
            validate_session_profile_reference(Some(id), crate::profile::exists(agent.id().as_str(), id))?;
        }
        return Ok(fallback);
    }
    let target_root = crate::profile::data_dir(provider, target_profile.as_deref())
        .ok_or("无法定位当前账号目录")?;
    for source in files {
        sync_session_files(spec, &source.path, &target_root, session_id, source.prefix_bytes)?;
    }
    Ok(target_profile)
}

/// 切到另一套 API 或切回登录账号时，旧模型会覆盖目标账号的默认值。
/// 先只调整本次启动参数，接上后再清理存档，免得恢复失败时丢掉旧账号的选择。
pub(super) fn prepare_resume_model(
    agent: &'static dyn meowo_agent::AgentPlugin,
    source: Option<&str>,
    target: Option<&str>,
    cwd: Option<&std::path::Path>,
    selections: &mut std::collections::HashMap<String, String>,
) -> Option<String> {
    if source == target || !selections.contains_key("model") {
        return None;
    }
    let api = |id: &str| crate::profile::api_of(agent.id().as_str(), id);
    let target_api = target.and_then(api);
    // 已删除的账号也读不到 API 配置，不能据此认为它是登录账号、直接沿用旧型号。
    let verify_official = target_api.is_none() && source.is_some_and(|id| {
        api(id).is_some() || !crate::profile::exists(agent.id().as_str(), id)
    });
    filter_resume_model(agent, selections, verify_official, target_api.as_ref(), |model| {
        if meowo_agent::declared_model(agent, model) {
            return true;
        }
        let env = crate::profile::env_of(agent.id(), target);
        let catalog = crate::session_settings::catalog_for(agent, &env, cwd);
        meowo_agent::model_id_allowed(model, &catalog)
    })
}

fn filter_resume_model(
    agent: &dyn meowo_agent::AgentPlugin,
    selections: &mut std::collections::HashMap<String, String>,
    verify_official: bool,
    target_api: Option<&crate::relay::ProfileApi>,
    official_supports: impl FnOnce(&str) -> bool,
) -> Option<String> {
    let model = selections.get("model")?;
    let compatible = match target_api {
        Some(api) => {
            // 存档里是会话选项，账号里是中转的原始型号。用启动时同一套映射校验。
            let offered: Vec<_> = std::iter::once(api.model.trim())
                .chain(api.models.iter().map(|item| item.id.as_str()))
                .filter(|id| !id.is_empty())
                .collect();
            offered.is_empty()
                || offered.iter().any(|id| agent.profile_model_id(id) == *model)
                || agent.relay().is_some_and(|cap| {
                    cap.profile_variant(model, selections.get("effort").map(String::as_str), &offered).is_some()
                })
        }
        None => !verify_official || official_supports(model),
    };
    if compatible { None } else { selections.remove("model") }
}

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod cross_account_resume_tests {
    use super::{sync_fork_prefix, sync_session_files};

    #[test]
    fn relay_review_switch_account_accepts_qualified_and_grouped_models() {
        for (provider, selected, offered) in [
            ("antigravity", "gemini-4-neon", vec!["gemini-4-neon-high", "gemini-4-neon-low"]),
            ("opencode", "meowo-relay/openai/gpt-5.5", vec!["openai/gpt-5.5"]),
        ] {
            let api = crate::relay::ProfileApi {
                models: offered.into_iter().map(|id| meowo_agent::RelayModel::new(id, id)).collect(),
                ..Default::default()
            };
            let mut picks = std::collections::HashMap::from([
                ("model".into(), selected.to_owned()),
                ("effort".into(), "low".into()),
            ]);
            let agent = meowo_agent::by_id(provider).unwrap();
            let dropped = super::filter_resume_model(agent, &mut picks, false, Some(&api), |_| false);
            assert_eq!(dropped, None, "{provider}");
        }
    }

    #[test]
    fn switching_api_accounts_replays_only_compatible_models() {
        let api = crate::relay::ProfileApi {
            model: "api-default".into(),
            models: vec![meowo_agent::RelayModel::new("shared", "shared")],
            ..Default::default()
        };
        let check = |verify_official, to, model: &str| {
            let mut selections = std::collections::HashMap::from([
                ("model".into(), model.to_string()),
                ("permission".into(), "ask".into()),
            ]);
            let agent = meowo_agent::by_id("codex").unwrap();
            let removed = super::filter_resume_model(agent, &mut selections, verify_official, to, |id| id == "shared");
            assert_eq!(selections["permission"], "ask");
            assert_eq!(removed.is_some(), !selections.contains_key("model"));
            removed
        };
        assert_eq!(check(false, Some(&api), "official").as_deref(), Some("official"));
        assert_eq!(check(true, None, "api-default").as_deref(), Some("api-default"));
        assert_eq!(check(false, Some(&api), "shared"), None);
        assert_eq!(check(true, None, "shared"), None);
        assert_eq!(check(false, None, "official"), None);
        assert_eq!(check(false, Some(&api), "api-default"), None);
    }

    #[test]
    fn clearing_a_stale_model_keeps_concurrent_edits() {
        let store = meowo_store::Store::open_in_memory().unwrap();
        let pid = store.upsert_project_by_root("C:/root", "root", 100).unwrap();
        let (sid, _) = store.start_session(pid, "test", 100).unwrap();
        let args = r#"{"model":"new","permission":"ask"}"#;
        store.set_session_launch_args(sid, args).unwrap();
        store.clear_launch_model_if(sid, "old").unwrap();
        assert_eq!(store.session_launch_args(sid).unwrap().as_deref(), Some(args));
        store.clear_launch_model_if(sid, "new").unwrap();
        assert_eq!(store.session_launch_args(sid).unwrap().as_deref(), Some(r#"{"permission":"ask"}"#));
    }

    /// 目标账号上接着写过的副本比源新：再从旧副本同步过去不能盖掉它（否则那段对话就丢了）。
    /// 源比目标新时照常复制。
    #[test]
    fn copy_never_overwrites_a_newer_target() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dst) = (dir.path().join("src"), dir.path().join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        std::fs::write(src.join("wire.jsonl"), "old\n").unwrap();
        std::fs::File::options().write(true).open(src.join("wire.jsonl")).unwrap().set_modified(old).unwrap();
        std::fs::write(dst.join("wire.jsonl"), "old\nnew on target\n").unwrap();
        super::copy_dir_merge(&src, &dst).unwrap();
        assert_eq!(std::fs::read_to_string(dst.join("wire.jsonl")).unwrap(), "old\nnew on target\n");

        std::fs::write(src.join("wire.jsonl"), "old\nnew on target\nnewer on source\n").unwrap();
        super::copy_dir_merge(&src, &dst).unwrap();
        assert_eq!(std::fs::read_to_string(dst.join("wire.jsonl")).unwrap(), "old\nnew on target\nnewer on source\n");
    }

    /// 用**插件声明的真实规格**跑同步：目录名不再写死在宿主里，这些测试因此同时验证了
    /// 「规格取自插件」与「按规格搬对了东西」。
    fn spec_of(provider: &str) -> &'static meowo_agent::profile::CrossAccountSession {
        meowo_agent::resolve(Some(provider))
            .and_then(|agent| agent.cross_account_session())
            .unwrap_or_else(|| panic!("{provider} 声明了跨账号会话迁移"))
    }

    fn claude_spec() -> &'static meowo_agent::profile::CrossAccountSession {
        spec_of("claude")
    }

    fn temp_root(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("meowo-cross-account-{tag}-{}", std::process::id()))
    }

    #[test]
    fn copies_only_session_scoped_claude_data() {
        let root = temp_root("claude");
        let source_root = root.join("source");
        let target_root = root.join("target");
        let session = "session-1";
        let transcript = source_root
            .join("projects/project")
            .join(format!("{session}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "conversation").unwrap();
        for bucket in ["file-history", "session-env", "tasks"] {
            let dir = source_root.join(bucket).join(session);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("item"), bucket).unwrap();
        }
        let subagent = transcript.with_extension("").join("subagents");
        std::fs::create_dir_all(&subagent).unwrap();
        std::fs::write(subagent.join("agent.jsonl"), "child").unwrap();
        std::fs::write(source_root.join(".credentials.json"), "secret").unwrap();

        sync_session_files(claude_spec(), &transcript, &target_root, session, None).unwrap();

        assert_eq!(
            std::fs::read_to_string(
                target_root
                    .join("projects/project")
                    .join(format!("{session}.jsonl"))
            )
            .unwrap(),
            "conversation"
        );
        for bucket in ["file-history", "session-env", "tasks"] {
            assert!(target_root
                .join(bucket)
                .join(session)
                .join("item")
                .is_file());
        }
        assert!(target_root
            .join("projects/project")
            .join(session)
            .join("subagents/agent.jsonl")
            .is_file());
        assert!(!target_root.join(".credentials.json").exists());
        assert_eq!(
            std::fs::read_to_string(&transcript).unwrap(),
            "conversation"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// 会话历史合成一份后，账号的 projects 是指向默认目录的链接：从账号路径找到的 transcript
    /// 「同步」回默认账号时，两条路径是同一个文件，不能拷到自己身上（会截断或报错）。
    #[cfg(windows)]
    #[test]
    fn linked_history_is_not_copied_onto_itself() {
        let root = temp_root("linked");
        let default_root = root.join("default");
        let profile_root = root.join("profile");
        let session = "session-linked";
        let transcript = default_root.join("projects").join("p").join(format!("{session}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "conversation").unwrap();
        std::fs::create_dir_all(&profile_root).unwrap();
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(profile_root.join("projects"))
            .arg(default_root.join("projects"))
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok);
        let via_profile = profile_root.join("projects").join("p").join(format!("{session}.jsonl"));

        sync_session_files(claude_spec(), &via_profile, &default_root, session, None).unwrap();
        assert_eq!(std::fs::read_to_string(&transcript).unwrap(), "conversation");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn codex_handoff_does_not_copy_messages_after_a_fork() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("source");
        let target = temp.path().join("target");
        let day = "sessions/2026/12/22";
        let prior = "rollout-2026-12-22T01-23-45-original.jsonl";
        let child = "rollout-2026-12-22T01-25-45-relay.jsonl";
        let parent_path = home.join(day).join(prior);
        let target_parent = target.join(day).join(prior);
        std::fs::create_dir_all(home.join(day)).unwrap();
        let shared = "{\"type\":\"session_meta\",\"payload\":{\"id\":\"original\"}}\n";
        let meta = serde_json::json!({"type":"session_meta","payload":{
            "id":"relay", "forked_from_id":"original",
            "history_base":{"thread_id":"original","end_byte_offset":shared.len()}
        }});
        std::fs::write(&parent_path, format!("{shared}private\n")).unwrap();
        std::fs::write(home.join(day).join(child), format!("{meta}\n")).unwrap();
        let transcript = meowo_agent::by_id("codex").unwrap().telemetry().unwrap().transcript().unwrap();
        let files = transcript.resume_files(Some(&home), "relay").unwrap();
        assert_eq!(files.len(), 2);
        let transfer = || {
            for source in &files {
                sync_session_files(spec_of("codex"), &source.path, &target, "relay", source.prefix_bytes)?;
            }
            Ok::<_, String>(())
        };
        transfer().unwrap();
        assert_eq!(std::fs::read_to_string(&target_parent).unwrap(), shared);
        assert_eq!(std::fs::read_to_string(target.join(day).join(child)).unwrap(), format!("{meta}\n"));
        // 选好文件后原会话仍可能追加；目标账号也可能已经有自己的续写。
        std::fs::write(&parent_path, format!("{shared}private\nlater\n")).unwrap();
        std::fs::write(&target_parent, format!("{shared}local\n")).unwrap();
        transfer().unwrap();
        assert_eq!(std::fs::read_to_string(&target_parent).unwrap(), format!("{shared}local\n"));
        std::fs::write(&target_parent, "different\n").unwrap();
        assert_eq!(transfer().unwrap_err(), "session/incomplete-history");
        assert_eq!(std::fs::read_to_string(&target_parent).unwrap(), "different\n");
        let missing = temp.path().join("missing.jsonl");
        std::fs::write(&parent_path, "short\n").unwrap();
        assert!(sync_fork_prefix(&parent_path, &missing, shared.len() as u64).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn codex_short_fork_never_truncates_the_original_on_return() {
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        let file = "sessions/2026/12/22/rollout-2026-12-22T01-23-45-original.jsonl";
        let (original, copy) = (a.join(file), b.join(file));
        fs::create_dir_all(original.parent().unwrap()).unwrap();
        let full = "one\ntwo\nprivate\n";
        fs::write(&original, full).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(90);
        fs::File::options().write(true).open(&original).unwrap().set_modified(old).unwrap();
        let send = |end| sync_session_files(spec_of("codex"), &original, &b, "original", end);
        send(Some(4)).unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), "one\n");
        // 即便短副本因文件同步工具而获得了更新的时间戳，也不能拿它覆盖原件。
        fs::write(&copy, "one\n").unwrap();
        sync_session_files(spec_of("codex"), &copy, &a, "original", None).unwrap();
        assert_eq!(fs::read_to_string(&original).unwrap(), full);
        send(None).unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), full);
        fs::write(&copy, "one\nlocal\n").unwrap();
        assert_eq!(send(None).unwrap_err(), "session/incomplete-history");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "one\nlocal\n");
    }

    #[test]
    fn codex_later_fork_extends_only_a_matching_prefix() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("source");
        let dst = tmp.path().join("target");
        std::fs::write(&src, "one\ntwo\nprivate\n").unwrap();
        sync_fork_prefix(&src, &dst, 4).unwrap();
        sync_fork_prefix(&src, &dst, 8).unwrap();
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "one\ntwo\n");
        sync_fork_prefix(&src, &dst, 4).unwrap();
        assert!(sync_fork_prefix(&src, &dst, 99).is_err());
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "one\ntwo\n");
        std::fs::write(&dst, "one\nNEW\n").unwrap();
        assert!(sync_fork_prefix(&src, &dst, 8).is_err());
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "one\nNEW\n");
    }

    /// codex 的会话正文埋在**日期分层**下、文件名还带 `rollout-<时刻>-` 前缀：证明搬运
    /// 只认「相对数据根的原路径」，不再假定 claude 那套 `<项目>/<id>.jsonl`。
    /// 账号级的聚合文件（history.jsonl / thread_history_1.sqlite）必须留在原地。
    #[test]
    fn copies_codex_rollout_at_its_dated_path() {
        let root = temp_root("codex");
        let source_root = root.join("source");
        let target_root = root.join("target");
        let session = "01a01e42-7e1e-77f0-aa48-f0fe3353457a";
        let relative = format!("sessions/2026/08/20/rollout-2026-08-20T16-21-09-{session}.jsonl");
        let transcript = source_root.join(&relative);
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "rollout").unwrap();
        std::fs::write(source_root.join("auth.json"), "secret").unwrap();
        std::fs::write(source_root.join("history.jsonl"), "别家的历史").unwrap();
        std::fs::write(source_root.join("thread_history_1.sqlite"), "投影").unwrap();

        sync_session_files(spec_of("codex"), &transcript, &target_root, session, None).unwrap();

        assert_eq!(
            std::fs::read_to_string(target_root.join(&relative)).unwrap(),
            "rollout",
            "rollout 必须按原相对路径落到目标账号下——codex 就是按这个路径找会话的"
        );
        assert!(!target_root.join("auth.json").exists(), "凭据不得搬运");
        assert!(
            !target_root.join("history.jsonl").exists()
                && !target_root.join("thread_history_1.sqlite").exists(),
            "账号级聚合文件不得搬运——那会把两个账号的历史混在一起"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// kimi 的正文只是会话目录里的一个文件：整棵 `<session-id>/` 都得跟过去，否则
    /// blobs（用户贴的图）与各 agent 侧车留在原账号，搬过去的是读不全的半份副本。
    #[test]
    fn copies_the_whole_kimi_session_directory() {
        let root = temp_root("kimi");
        let source_root = root.join("source");
        let target_root = root.join("target");
        let session = "session_2aa50466-fd8f-40de-822f-5bfdd252f860";
        let session_rel = format!("sessions/wd_meowo_ec7a1f97c4e4/{session}");
        let session_dir = source_root.join(&session_rel);
        let transcript = session_dir.join("agents/main/wire.jsonl");
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "wire").unwrap();
        std::fs::create_dir_all(session_dir.join("blobs")).unwrap();
        std::fs::write(session_dir.join("blobs/img.png"), "图").unwrap();
        std::fs::create_dir_all(source_root.join("credentials")).unwrap();
        std::fs::write(source_root.join("credentials/kimi-code.json"), "secret").unwrap();
        std::fs::write(source_root.join("session_index.jsonl"), "别家的账本").unwrap();

        sync_session_files(spec_of("kimi"), &transcript, &target_root, session, None).unwrap();

        let moved = target_root.join(&session_rel);
        assert_eq!(
            std::fs::read_to_string(moved.join("agents/main/wire.jsonl")).unwrap(),
            "wire"
        );
        assert_eq!(
            std::fs::read_to_string(moved.join("blobs/img.png")).unwrap(),
            "图",
            "正文旁边的 blobs 必须一起搬"
        );
        assert!(
            !target_root.join("credentials").exists(),
            "凭据不得搬运——那是账号本身"
        );
        assert!(
            !target_root.join("session_index.jsonl").exists(),
            "索引是 kimi 自己维护的账本（sessionDir 是绝对路径），不得替它编一条进去"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

fn validate_session_profile_reference(profile: Option<&str>, exists: bool) -> Result<(), String> {
    match profile {
        None => Ok(()),
        Some(_) if exists => Ok(()),
        Some(profile) => Err(format!("该会话所属账号“{profile}”已被删除，无法恢复")),
    }
}

#[cfg(test)]
mod session_profile_tests {
    use super::{resume_profile, validate_session_profile_reference};

    #[test]
    fn deleted_profile_blocks_resume_but_default_profile_does_not() {
        assert!(validate_session_profile_reference(None, false).is_ok());
        assert!(validate_session_profile_reference(Some("work"), true).is_ok());
        let error = validate_session_profile_reference(Some("deleted"), false).unwrap_err();
        assert!(error.contains("deleted"));
        assert!(error.contains("无法恢复"));
    }

    /// 共享会话库和可同步会话文件的插件均按当前账号恢复，独立且不能迁移的保留原账号。
    #[test]
    fn agents_that_can_move_sessions_resume_on_the_active_account() {
        for provider in ["claude", "codex", "kimi", "antigravity"] {
            assert_eq!(
                resume_profile(Some(provider), None, Some("work".into())).as_deref(),
                Some("work"),
                "{provider} 支持跨账号恢复，该按活跃账号恢复"
            );
            // 切回默认账号必须得到明确的 None，不能又回落到会话之前所属的 profile。
            assert_eq!(
                resume_profile(Some(provider), Some("work".into()), None),
                None,
                "{provider} 切回默认账号时不该回落到原 profile"
            );
        }
        assert_eq!(
            resume_profile(
                Some("opencode"),
                Some("original".into()),
                Some("active".into())
            )
            .as_deref(),
            Some("original"),
            "没声明迁移的 agent 必须沿用会话原账号——它的会话资料并不在活跃账号目录里"
        );
    }
}

/// 同上，但指定账号（profile）。`profile = None` → 用该 agent **当前活跃**的账号。
pub(crate) fn launch_env_for_profile(
    provider: Option<&str>,
    profile: Option<&str>,
) -> Vec<(String, String)> {
    let Some(a) = meowo_agent::resolve(provider) else {
        return Vec::new();
    };
    let id = match profile {
        Some(profile) => Some(profile.to_string()),
        None => crate::profile::active_id(a.id().as_str()),
    };
    launch_env_for_exact_profile(a, id.as_deref())
}

/// 起进程前把工作目录预写进该 agent 的工作区信任名册，免掉「是否信任此目录」确认屏——对话页
/// 看不到也答不了那道 TUI 提示，且信任屏期间 agent 不触发 hook，新会话不落库（跨 agent 切换的
/// 直接痛点）。能力槽 [`meowo_agent::Installation::pretrust_workspace`]，未声明的 agent no-op。
///
/// **按本次实际生效的账号解析数据目录**：profile 的数据目录整个被环境变量搬走，信任名册跟着搬，
/// 写进默认目录等于没写。`profile = None` 明确表示默认账号（不是「当前活跃」——调用方已经把
/// 活跃账号解析出来了，与它随后注入的 env 同源，两边不能各推一次）。
///
/// 用的是 profile 时，同一步里还把默认账号的配置同步进该账号（[`crate::profile::sync_shared`]）。
///
/// 只做文件 IO，须在 blocking 闭包内调用。失败只打日志：最坏退化成用户手动信任一次。
pub(crate) fn prepare_launch_profile(provider: &str, profile: Option<&str>, cwd: &str) {
    let Some(agent) = meowo_agent::resolve(Some(provider)) else {
        return;
    };
    match profile {
        Some(id) => {
            // 先把默认账号里的规则、设置、MCP、插件清单同步进这个账号：用户在默认目录里刚改的
            // 设置，这个会话就能用上（不必重启 Meowo）。无变化时只读不写。
            crate::profile::sync_shared(agent.id().as_str(), id);
            if let Some(inst) = crate::profile::installation_of(agent.id(), id) {
                inst.pretrust_workspace(cwd);
            }
        }
        None => {
            agent.pretrust_workspace(cwd);
        }
    }
    // 虚拟工作区（cwd 是 Meowo 建的中枢目录或其 worktree 层）：中枢目录和挂进来的文件夹一并交给插件预写信任
    // （claude 2.1.337 交互模式对中枢目录、每个 --add-dir 目录各问一次，默认选项是退出/不加，dev 实例实拍
    // 12-05）；这些文件夹是用户在工作区编辑器里亲手加的，同一个授权。哪家要写、怎么写由插件决定。
    if crate::workspace::owner(cwd).is_some() {
        let inst = profile.and_then(|id| crate::profile::installation_of(agent.id(), id));
        let dirs: Vec<String> = std::iter::once(cwd.to_string())
            .chain(crate::workspace::grant_dirs(Some(cwd)).into_iter().map(|p| p.to_string_lossy().into_owned()))
            .collect();
        agent.pretrust_meowo_workspace(inst.as_ref(), &dirs);
    }
}

/// 这次启动要加的压缩时机变量。用户在设置里给这家填了、或系统环境里本来就有同名变量时不加，以用户为准。
fn compaction_env(
    agent: &'static dyn meowo_agent::AgentPlugin,
    prefs: meowo_agent::CompactionPrefs,
    user: &[(String, String)],
    inherited: impl Fn(&str) -> bool,
) -> Vec<(String, String)> {
    agent
        .compaction_knobs()
        .env(prefs)
        .into_iter()
        .filter(|(key, _)| !inherited(key) && !user.iter().any(|(k, _)| k == key))
        .collect()
}

pub(crate) fn launch_env_for_exact_profile(
    agent: &'static dyn meowo_agent::AgentPlugin,
    profile: Option<&str>,
) -> Vec<(String, String)> {
    // 压缩时机放最前：用户自己填的、或系统环境里本来就有的同名变量以用户为准。
    let user = crate::agent_launch::user_env(agent.id());
    let prefs = crate::settings::compaction_prefs(&crate::settings::load_settings());
    let mut env = compaction_env(agent, prefs, &user, |key| std::env::var_os(key).is_some());
    // 用户在设置里给这家填的环境变量放在 Meowo 自己的变量前面：同名时 Meowo 的覆盖它（代理、中转、账号隔离）。
    env.extend(user);
    env.extend(base_launch_env(agent, profile));
    env
}

/// 不含用户自填环境变量的那部分（worktree 的 setup 脚本用：那不是会话，见 decisions D2）。
pub(crate) fn base_launch_env(
    agent: &'static dyn meowo_agent::AgentPlugin,
    profile: Option<&str>,
) -> Vec<(String, String)> {
    let mut env = crate::proxy::launch_env(agent.id());
    // 中转接入（relay）的环境变量：API base / key。与账号隔离变量正交，两者都要。
    env.extend(crate::relay::launch_env(agent.id()));
    env.extend(crate::profile::env_of(agent.id(), profile));
    env
}

pub(super) fn launch_env_for_resume_target(provider: &str, profile: Option<&str>) -> Vec<(String, String)> {
    meowo_agent::resolve(Some(provider))
        .map(|agent| launch_env_for_exact_profile(agent, profile))
        .unwrap_or_default()
}

/// 切换账号后，把该 agent **正在托管运行**的会话就地重启到新账号上。
///
/// 起因（用户报障）：切换账号只改设置，已经在跑的进程仍带着启动时注入的账号环境变量——
/// 用户切完看不出任何变化，得手动「结束会话 → 恢复」才换得过去。这里把那两步替他做掉，
/// 走的正是同一条路：停 PTY → 等 broker 收掉记录 → `start_managed_resume_sized`
/// （跨账号资料迁移、启动选项/附加目录回放、预信任工作区、账号写回 DB 都在它里面）。
///
/// 该动哪些会话由 [`sessions_off_active_profile`] 判（前端弹确认框前问的那个数出自同一条
/// 判据，两边因此不会各说各话）。
///
/// 中途失败不中断其余会话——账号已经切了，能救几个救几个；有失败就把首个错误抛给前端，
/// 否则用户会以为全切过去了，实际有会话还挂在旧账号上（这正是本次要修的那种静默）。
#[tauri::command]
pub(crate) async fn apply_active_profile_to_sessions(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    provider: String,
) -> Result<ProfileMove, String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let broker = state.ptys.clone();
        let db = state.db_path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let store = open_store(&db)?;
            let mut moved = ProfileMove::default();
            let mut first_error: Option<String> = None;
            let pending = sessions_off_active_profile(&broker, &store, &provider)?;
            // 上下文大的空闲会话先在旧账号上压缩（那边缓存还热），压缩期间会话忙，
            // 下面照常按「忙」交给 spare_busy，压完空下来再换账号。
            let compacting = compact_before_move(&app, &broker, &pending, &provider);
            for sid in pending {
                if compacting.contains(&sid) {
                    spare_busy(&app, sid, &provider);
                    moved.deferred += 1;
                    continue;
                }
                // 还在干活的会话（回合在跑、子任务没结束、等审批、终端输入框里有没发的字）先不动，
                // 等它空下来再换（spare_busy）。不这样的话，切账号会打断正在跑的子任务，对话里只剩「已中断」。
                if !ready_to_move(&app, sid) {
                    spare_busy(&app, sid, &provider);
                    moved.deferred += 1;
                    continue;
                }
                match restart_when_ready(&app, &broker, &store, sid, &provider) {
                    Ok(true) => moved.restarted += 1,
                    Ok(false) => {}
                    Err(error) if error == BUSY_NOW => {
                        spare_busy(&app, sid, &provider);
                        moved.deferred += 1;
                    }
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                }
            }
            match first_error {
                Some(error) => Err(error),
                None => Ok(moved),
            }
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, state, provider);
        Ok(ProfileMove::default())
    }
}

/// 切换账号后会话的去向：立刻换过去的，和等当前任务完成后再换的。
#[derive(Debug, Default, Clone, Copy, serde::Serialize)]
pub(crate) struct ProfileMove {
    pub restarted: u32,
    pub deferred: u32,
}

/// 杀进程前一刻复核没过：会话恰在此时又忙起来了。
#[cfg(any(target_os = "windows", target_os = "macos"))]
const BUSY_NOW: &str = "settings/busy_now";

/// 会话此刻能不能换账号：没连着的（下次打开时按新账号起）算能；连着的要空闲（与改设置重启同一判据
/// `session_settings::host_idle`：回合不在跑、没有在跑的子任务、没在等审批），终端输入框认得出且有字也不行。
/// 认不出输入框不拦，与改动前一致。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn ready_to_move(app: &tauri::AppHandle, sid: i64) -> bool {
    use tauri::Manager as _;
    let Some(state) = app.try_state::<crate::AppState>() else { return true };
    let Some(history) = crate::chat::session_snapshot(&state, sid) else { return true };
    if !history.connected {
        return true;
    }
    if !crate::session_settings::host_idle(&state, &history) {
        return false;
    }
    let draft = meowo_agent::resolve(Some(&history.provider))
        .and_then(|plugin| plugin.composer(crate::probe_cli_version(plugin).as_deref()))
        .and_then(|guard| crate::session_settings::composer_state(&state.ptys, sid, &guard));
    draft != Some(false)
}

/// 换账号前值得先压缩的上下文下限（token）。缓存按组织隔离，换到新账号整段上下文都要重新写缓存；
/// 先压缩，新账号只写摘要。与闲置压缩的默认门槛一致。
#[cfg(any(target_os = "windows", target_os = "macos"))]
const COMPACT_BEFORE_MOVE_MIN: u64 = 100_000;

/// reporter 在 PreCompact 时写进 current_activity 的哨兵（见 meowo-reporter dispatch）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
const COMPACTING_ACTIVITY: &str = "__meowo_compacting__";

/// 这个会话换账号前要不要先压缩：这家有压缩命令、读得到用量，且上一轮的上下文够大。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn compact_before_move_command(
    plugin: &dyn meowo_agent::AgentPlugin,
    last_prompt: Option<u64>,
) -> Option<&'static str> {
    if !plugin.reports_token_usage() {
        return None;
    }
    let command = plugin.compact_command()?;
    (last_prompt? >= COMPACT_BEFORE_MOVE_MIN).then_some(command)
}

/// 给要换账号的空闲大会话发压缩命令，返回确实开始压缩的会话（压缩开始时 PreCompact hook
/// 把会话置为运行中，见 reporter dispatch）。没动起来的会话（命令没被接收、CLI 不报压缩）
/// 不在返回里，照常直接重启：压缩是锦上添花，不能拦住切换。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn compact_before_move(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    sids: &[i64],
    provider: &str,
) -> Vec<i64> {
    use tauri::Manager as _;
    const START_WAIT: std::time::Duration = std::time::Duration::from_secs(15);
    let Some(plugin) = meowo_agent::resolve(Some(provider)) else { return Vec::new() };
    let Some(state) = app.try_state::<crate::AppState>() else { return Vec::new() };
    let mut sent = Vec::new();
    for &sid in sids {
        if !ready_to_move(app, sid) {
            continue;
        }
        let Some(history) = crate::chat::session_snapshot(&state, sid) else { continue };
        let last_prompt = history.token_usage.as_ref().map(|usage| usage.last_prompt);
        let Some(command) = compact_before_move_command(plugin, last_prompt) else { continue };
        let result = if crate::acp::owns_session(sid) {
            crate::acp::send_prompt_blocking(app.clone(), sid, command.to_string())
        } else {
            // 同对话页发单行命令：先写正文，隔一下再回车（TUI 要先把斜杠菜单渲染出来）。
            broker.write(sid, command.as_bytes()).and_then(|()| {
                std::thread::sleep(std::time::Duration::from_millis(300));
                broker.write(sid, b"\r")
            })
        };
        match result {
            Ok(()) => sent.push(sid),
            Err(error) => eprintln!("[account] 会话 {sid} 换账号前压缩失败：{error}"),
        }
    }
    // 认「开始压缩」只看 hook 落库的状态（运行中 / 压缩哨兵），不看 ready_to_move：
    // 回车没被接住时输入框里留着命令，那也算「不空闲」，会被误当成已开始、永远等下去。
    let compacting = |sid: i64| {
        crate::chat::session_snapshot(&state, sid).is_some_and(|history| {
            history.status == "running"
                || history.current_activity.as_deref() == Some(COMPACTING_ACTIVITY)
        })
    };
    let deadline = std::time::Instant::now() + START_WAIT;
    let mut started = Vec::new();
    while !sent.is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(500));
        sent.retain(|&sid| {
            let busy = compacting(sid);
            if busy {
                started.push(sid);
            }
            !busy
        });
    }
    // 没开始的：清掉可能残留在输入框里的命令，照常直接换账号。
    for sid in sent {
        if !crate::acp::owns_session(sid) {
            let _ = broker.write(sid, b"\x15");
        }
    }
    started
}

/// 重启到新账号，杀进程前一刻再复核一次空闲（从判断到动手之间会话可能开了新回合）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn restart_when_ready(
    app: &tauri::AppHandle,
    broker: &crate::pty::PtyBroker,
    store: &meowo_store::Store,
    sid: i64,
    provider: &str,
) -> Result<bool, String> {
    let recheck = || -> Result<(), String> {
        if ready_to_move(app, sid) {
            Ok(())
        } else {
            Err(BUSY_NOW.into())
        }
    };
    super::restart::restart_session_checked(app, broker, store, sid, provider, None, Some(&recheck))
}

/// 等着换账号的会话：会话 id → Agent。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn spared() -> &'static std::sync::Mutex<std::collections::BTreeMap<i64, String>> {
    static SPARED: std::sync::OnceLock<std::sync::Mutex<std::collections::BTreeMap<i64, String>>> = std::sync::OnceLock::new();
    SPARED.get_or_init(Default::default)
}

/// 每隔几秒看一次等着换账号的会话：空下来就换到**当时**的活跃账号；期间又切回了它原来的账号、
/// 会话结束了或不再由本进程托管，就不用换了。关掉 Meowo 等于放弃，下次打开会话时本来就按活跃账号起。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn spare_busy(app: &tauri::AppHandle, sid: i64, provider: &str) {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(5);
    let Ok(mut map) = spared().lock() else { return };
    let first = map.is_empty();
    map.insert(sid, provider.to_string());
    drop(map);
    if !first {
        return; // 已有一个在看的线程
    }
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(EVERY);
        let pending: Vec<(i64, String)> = match spared().lock() {
            Ok(map) => map.iter().map(|(k, v)| (*k, v.clone())).collect(),
            Err(_) => return,
        };
        for (sid, provider) in pending {
            if let Some(done) = try_move(&app, sid, &provider) {
                if let Ok(mut map) = spared().lock() {
                    map.remove(&sid);
                }
                if let Err(error) = done {
                    eprintln!("[account] 会话 {sid} 换到新账号失败：{error}");
                }
            }
        }
        let Ok(map) = spared().lock() else { return };
        if map.is_empty() {
            return; // 在锁里判空退出：spare_busy 见到空表会另起线程，不会漏
        }
    });
}

/// 试着把一个等着的会话换过去。None = 还在忙，下次再看；Some = 这个会话不用再等了（换了、不必换或出错）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn try_move(app: &tauri::AppHandle, sid: i64, provider: &str) -> Option<Result<(), String>> {
    use tauri::Manager as _;
    let state = app.try_state::<crate::AppState>()?;
    let store = match open_store(&state.db_path) {
        Ok(store) => store,
        Err(error) => return Some(Err(error)),
    };
    let still_off = sessions_off_active_profile(&state.ptys, &store, provider).map(|ids| ids.contains(&sid));
    match still_off {
        Ok(true) => {}
        Ok(false) => return Some(Ok(())),
        Err(error) => return Some(Err(error)),
    }
    if !ready_to_move(app, sid) {
        return None;
    }
    match restart_when_ready(app, &state.ptys, &store, sid, provider) {
        Err(error) if error == BUSY_NOW => None,
        other => Some(other.map(|_| ())),
    }
}

/// 切到当前活跃账号后，还有几个托管会话挂在别的账号上（＝
/// [`apply_active_profile_to_sessions`] 会动几个）。只读，不碰任何进程。
///
/// 前端弹「要不要把它们也重启过去」之前问这一句。**必须在 `set_active_profile` 之后调**：
/// 判据是「和**当前**活跃账号不同」，切之前问等于拿旧账号跟自己比，恒为 0。
#[tauri::command]
pub(crate) async fn sessions_off_active_profile_count(
    state: tauri::State<'_, crate::AppState>,
    provider: String,
) -> Result<u32, String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let broker = state.ptys.clone();
        let db = state.db_path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let store = open_store(&db)?;
            Ok(sessions_off_active_profile(&broker, &store, &provider)?.len() as u32)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (state, provider);
        Ok(0)
    }
}

/// 本进程托管着、且**还没在当前活跃账号上**的那些会话（＝切账号后需要重启的那批）。
///
/// 计数与重启共用这一条判据，两个数字因此由构造保证一致——前端此前是自己翻一页看板列表
/// 数的，会话一多就数不全（连着但久未活动的会话按 last_event_at 排到后面，翻页翻不到），
/// 于是「不弹确认、也不重启」，账号切了会话却还挂在旧账号上。
///
/// 三道收窄，每道都是为了不白杀用户的进程：
/// - **只对声明了跨账号恢复的 agent 生效**：其余 agent 恢复时仍回到会话原本的账号
///   （`prepare_resume_launch` 算出的 target_profile 恒等于原账号），重启只是白跑一趟，
///   还把正在生成的回答丢了；
/// - **只动本进程托管的会话**：外部终端里的进程不归我们管（用户得先接管）；
/// - **已经在目标账号上的会话不动**：切换对它是空操作。
///
/// 排序只为可复现：HashSet 的迭代序每次都不同，多个会话同时失败时报出来的「第一个错」
/// 会跟着飘，复现和对日志都无从下手。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn sessions_off_active_profile(
    broker: &crate::pty::PtyBroker,
    store: &meowo_store::Store,
    provider: &str,
) -> Result<Vec<i64>, String> {
    if !supports_cross_account_resume(Some(provider)) {
        return Ok(Vec::new());
    }
    let target = crate::profile::active_id(provider);
    // 对话通道的会话不在 PTY 托管表里，得一起数，否则它们切完账号还挂在旧账号上。
    let mut ids = broker.active_session_ids();
    ids.extend(crate::acp::active_session_ids());
    filter_sessions_off_profile(
        ids,
        store,
        provider,
        target.as_deref(),
    )
}

/// [`sessions_off_active_profile`] 的判据本体：从托管会话 id 里挑出「属于该 agent、且不在
/// `target` 账号上」的那些，升序返回。拆出来是为了不起 PtyBroker 也能单测。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn filter_sessions_off_profile(
    ids: impl IntoIterator<Item = i64>,
    store: &meowo_store::Store,
    provider: &str,
    target: Option<&str>,
) -> Result<Vec<i64>, String> {
    let mut ids: Vec<i64> = ids.into_iter().collect();
    ids.sort_unstable();
    let mut pending = Vec::new();
    for sid in ids {
        // 托管表里会有**还没写库**的会话：start_pending 的临时负 id（PTY 已起、CLI 尚未
        // SessionStart 落库）。它没有会话行，也就无从「恢复」到新账号，只能跳过——此前这里
        // 直接 `?`，一个正在启动的会话就让整次切换账号报「sqlite error: Query returned no rows」。
        let Some(session_provider) = store.session_provider_opt(sid).map_err(|e| e.to_string())?
        else {
            continue;
        };
        if session_provider != provider {
            continue;
        }
        if store.session_profile(sid).map_err(|e| e.to_string())?.as_deref() == target {
            continue;
        }
        // 对话里单独选过账号的，恢复时仍回那个账号，重启它没有意义。标记读不出来的也不动。
        if !matches!(crate::model_sources::stored_source(store, sid), Ok(None)) {
            continue;
        }
        pending.push(sid);
    }
    Ok(pending)
}

#[cfg(test)]
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod sessions_off_profile_tests {
    use super::filter_sessions_off_profile;
    use meowo_store::Store;

    /// 对话里单独选过账号的会话不跟全局走：切全局账号时算进来，只会白停一次进程、再开回原账号。
    #[test]
    fn skips_sessions_with_their_own_account() {
        let store = Store::open_in_memory().unwrap();
        let pid = store.upsert_project_by_root("C:/root", "root", 100).unwrap();
        let mut ids = Vec::new();
        for native in ["s-own", "s-follow"] {
            let (sid, _) = store.start_session(pid, native, 100).unwrap();
            store.set_session_provider(sid, "claude").unwrap();
            store.set_session_profile(sid, Some("work")).unwrap();
            ids.push(sid);
        }
        let mut args = std::collections::HashMap::new();
        let source = crate::model_sources::ModelSource { id: Some("work".into()), relay: true };
        crate::model_sources::pin_source(&mut args, &source).unwrap();
        store.set_session_launch_args(ids[0], &serde_json::to_string(&args).unwrap()).unwrap();
        assert_eq!(filter_sessions_off_profile(ids.clone(), &store, "claude", None).unwrap(), vec![ids[1]]);
    }

    /// 用户报障：有会话正在启动（托管表里是临时负 id、库里还没有行）时切换账号，
    /// 整次切换报「sqlite error: Query returned no rows」。没落库的会话应被跳过。
    #[test]
    fn skips_sessions_not_yet_in_db() {
        let store = Store::open_in_memory().unwrap();
        let pid = store.upsert_project_by_root("C:/root", "root", 100).unwrap();
        let (old, _) = store.start_session(pid, "s-old", 100).unwrap();
        store.set_session_provider(old, "claude").unwrap();
        store.set_session_profile(old, Some("work")).unwrap();
        let (on_target, _) = store.start_session(pid, "s-new", 200).unwrap();
        store.set_session_provider(on_target, "claude").unwrap();
        let (other_agent, _) = store.start_session(pid, "s-codex", 300).unwrap();
        store.set_session_provider(other_agent, "codex").unwrap();

        // -7：start_pending 的临时 id；999999：库里不存在的真实 id。
        let ids = [-7, old, on_target, other_agent, 999_999];
        let got = filter_sessions_off_profile(ids, &store, "claude", None).unwrap();
        assert_eq!(got, vec![old]);
    }
}

#[cfg(test)]
mod compaction_env_tests {
    use super::compaction_env;
    use meowo_agent::CompactionPrefs;

    const PREFS: CompactionPrefs = CompactionPrefs { idle_min: Some(100_000), auto_at: Some(200_000) };

    #[test]
    fn claude_gets_both_variables_by_default() {
        let claude = meowo_agent::by_id("claude").unwrap();
        let env = compaction_env(claude, PREFS, &[], |_| false);
        assert!(env.contains(&("CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS".into(), "100000".into())));
        assert!(env.contains(&("CLAUDE_CODE_AUTO_COMPACT_WINDOW".into(), "200000".into())));
    }

    #[test]
    fn user_or_inherited_variable_wins() {
        let claude = meowo_agent::by_id("claude").unwrap();
        let user = vec![("CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_string(), "500000".to_string())];
        let env = compaction_env(claude, PREFS, &user, |key| key == "CLAUDE_CODE_IDLE_COMPACT_MIN_TOKENS");
        assert!(env.is_empty(), "{env:?}");
    }

    #[test]
    fn follow_cli_adds_nothing_and_other_agents_get_no_env() {
        let claude = meowo_agent::by_id("claude").unwrap();
        assert!(compaction_env(claude, CompactionPrefs::default(), &[], |_| false).is_empty());
        for id in ["codex", "kimi", "opencode", "antigravity"] {
            let agent = meowo_agent::by_id(id).unwrap();
            assert!(compaction_env(agent, PREFS, &[], |_| false).is_empty(), "{id}");
        }
    }

    /// 走真实入口：读本机 ~/.meowo/settings.json 拼 claude 与 codex 的启动环境和参数（手动跑，看输出）。
    #[test]
    #[ignore]
    fn live_launch_env_and_args() {
        let env = super::launch_env_for_profile(Some("claude"), None);
        let keep: Vec<_> = env.iter().filter(|(k, _)| k.contains("COMPACT")).collect();
        println!("claude env: {keep:?}");
        let codex = meowo_agent::by_id("codex").unwrap();
        let args = crate::session_settings::args_for_selections(codex, &Default::default(), &[], None, true);
        println!("codex resume args: {args:?}");
    }
}

#[cfg(test)]
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod compact_before_move_tests {
    use super::compact_before_move_command;

    #[test]
    fn only_big_contexts_of_agents_that_report_usage_get_compacted() {
        let claude = meowo_agent::resolve(Some("claude")).unwrap();
        assert_eq!(compact_before_move_command(claude, Some(150_000)), Some("/compact"));
        assert_eq!(compact_before_move_command(claude, Some(100_000)), Some("/compact"));
        assert_eq!(compact_before_move_command(claude, Some(99_999)), None);
        assert_eq!(compact_before_move_command(claude, None), None);
        // 读不到用量的家：不知道上下文多大，不替用户压缩。
        let opencode = meowo_agent::resolve(Some("opencode")).unwrap();
        assert_eq!(compact_before_move_command(opencode, Some(500_000)), None);
    }
}
