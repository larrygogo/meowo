//! 虚拟工作区下「在新 worktree 里开」（任务 20261205-virtual-workspace 验收 7）。
//!
//! 工作区里每个 git 仓库各建一个同名分支的 worktree，集中放在一层目录里：
//! `~/.meowo/worktrees/<中枢目录名>/<用途>/<仓库名>/`。这一层写一份登记（带 hub 字段），会话 cwd 就是这一层：
//! 附加目录、更改面板、侧栏归组都按登记走，和在中枢目录里开会话一样，只是目录换成了新 worktree。
//! 不是 git 仓库的文件夹原样挂进登记（没法建 worktree，也不该让 agent 看不到它）。
//!
//! 要么全建成，要么全不留：哪个仓库失败，就把这次已经建好的 worktree 和分支撤掉，再删掉这一层。

use super::*;
use std::collections::HashSet;

struct Entry {
    path: PathBuf,
    /// git 仓库：仓库信息 + 它在 worktree 层里的子目录名（同名仓库加 -2/-3 区分）。
    repo: Option<(Repo, String)>,
}

pub(crate) struct Workspace {
    hub: PathBuf,
    name: String,
    entries: Vec<Entry>,
}

impl Workspace {
    /// `dir` 是虚拟工作区的中枢目录时返回它。worktree 层不算：不在 worktree 上再套一层。
    pub(crate) fn of(dir: &Path) -> Option<Self> {
        let manifest = crate::workspace::read_manifest(dir)?;
        if manifest.hub.is_some() {
            return None;
        }
        let mut used = HashSet::new();
        let entries = manifest
            .dirs
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .map(|path| {
                // 只认仓库根：挂进来的是仓库里的子目录时，整仓建 worktree 会让 agent 看到用户没挂的东西。
                let repo = path
                    .join(".git")
                    .exists()
                    .then(|| repo_of(&path).ok())
                    .flatten()
                    .map(|repo| {
                        let base = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| repo.name.clone());
                        let sub = (1..)
                            .map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") })
                            .find(|s| used.insert(s.to_lowercase()))
                            .unwrap_or(base);
                        (repo, sub)
                    });
                Entry { path, repo }
            })
            .collect();
        Some(Self {
            hub: dir.to_path_buf(),
            name: manifest.name,
            entries,
        })
    }

    fn repos(&self) -> impl Iterator<Item = &(Repo, String)> {
        self.entries.iter().filter_map(|e| e.repo.as_ref())
    }
}

/// `~/.meowo/worktrees/<中枢目录名>/<用途>`：与中枢目录的上级（`~/.meowo/workspaces`）同级，
/// 不看「建在哪」的设置——工作区本来就在 Meowo 里，各仓库旁边也没有一个合适的共同位置。
fn layer_dir(ws: &Workspace, slug: &str) -> PathBuf {
    let meowo = ws.hub.parent().and_then(Path::parent).unwrap_or(&ws.hub);
    let hub_name = ws
        .hub
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "workspace".into());
    meowo.join("worktrees").join(hub_name).join(slug)
}

fn candidate(ws: &Workspace, slug: &str, branch: &str, n: u32) -> Plan {
    let (slug, branch) = if n <= 1 {
        (slug.to_string(), branch.to_string())
    } else {
        (format!("{slug}-{n}"), format!("{branch}-{n}"))
    };
    let path = layer_dir(ws, &slug);
    Plan { slug, branch, path }
}

/// 每个仓库里已检出的分支。
fn busy_all(ws: &Workspace) -> Vec<HashMap<String, String>> {
    ws.repos().map(|(repo, _)| checked_out(repo)).collect()
}

fn branch_taken(ws: &Workspace, busy: &[HashMap<String, String>], branch: &str) -> bool {
    ws.repos()
        .zip(busy)
        .any(|((repo, _), b)| branch_exists(repo, branch) || b.contains_key(branch))
}

fn free(ws: &Workspace, busy: &[HashMap<String, String>], c: &Plan) -> bool {
    !c.path.exists() && !branch_taken(ws, busy, &c.branch)
}

fn next_free(ws: &Workspace, slug: &str, branch: &str, busy: &[HashMap<String, String>]) -> Plan {
    (2..200)
        .map(|n| candidate(ws, slug, branch, n))
        .find(|c| free(ws, busy, c))
        .unwrap_or_else(|| candidate(ws, slug, branch, 200))
}

/// 和单仓的 [`super::plan`] 同一套规则：自动名撞了加 -2/-3；用户填的撞了报错给建议名。分支要在每个仓库里都空着。
fn plan(ws: &Workspace, req: &Request, opts: &Options) -> Result<Plan, String> {
    let (first, _) = ws.repos().next().ok_or("worktree/workspace_no_repo")?;
    let user_slug = req.slug.as_deref().map(kebab).filter(|s| !s.is_empty());
    let user_branch = req
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(b) = &user_branch {
        if git(&first.top, &["check-ref-format", "--branch", b]).is_err() {
            return Err("worktree/branch_invalid".into());
        }
    }
    let auto = user_slug.is_none() && user_branch.is_none();
    let slug = user_slug
        .or_else(|| req.fallback_slug.as_deref().map(kebab).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| utc_slug(crate::now_ms()));
    let branch = user_branch.unwrap_or_else(|| format!("{}{}", opts.branch_prefix, slug));
    let busy = busy_all(ws);
    if auto {
        return Ok((1..200)
            .map(|n| candidate(ws, &slug, &branch, n))
            .find(|c| free(ws, &busy, c))
            .unwrap_or_else(|| candidate(ws, &slug, &branch, 200)));
    }
    let first = candidate(ws, &slug, &branch, 1);
    if let Some(at) = busy.iter().find_map(|b| b.get(&first.branch)) {
        return Err(format!("worktree/branch_checked_out: {at}"));
    }
    if first.path.exists() {
        return Err(format!("worktree/dir_exists: {}", next_free(ws, &slug, &branch, &busy).slug));
    }
    if branch_taken(ws, &busy, &first.branch) {
        return Err(format!("worktree/branch_exists: {}", next_free(ws, &slug, &branch, &busy).branch));
    }
    Ok(first)
}

/// 各仓库基点的展示名，去重后用「, 」连起来（通常都是 origin/main）。
fn bases(ws: &Workspace) -> (Vec<(String, String)>, String) {
    let all: Vec<(String, String)> = ws.repos().map(|(repo, _)| base_of(repo)).collect();
    let mut shown: Vec<String> = Vec::new();
    for (_, s) in &all {
        if !shown.contains(s) {
            shown.push(s.clone());
        }
    }
    let joined = shown.join(", ");
    (all, joined)
}

pub(crate) fn preview(ws: &Workspace, req: &Request, opts: &Options) -> Result<WorktreePreviewDto, String> {
    if ws.repos().next().is_none() {
        return Err("worktree/workspace_no_repo".into());
    }
    let (_, base) = bases(ws);
    let has_setup = ws.repos().any(|(repo, _)| {
        let cfg = config::load(&repo.top);
        cfg.setup
            .as_ref()
            .and_then(|s| s.resolve(cfg!(target_os = "windows")))
            .is_some()
    });
    let mut suggestion: Option<Plan> = None;
    let (p, dir_exists, branch_exists_flag, branch_checked_out) = match plan(ws, req, opts) {
        Ok(p) => (p, false, false, false),
        Err(e) => {
            let slug = req.slug.as_deref().map(kebab).filter(|s| !s.is_empty()).unwrap_or_default();
            let branch = req
                .branch
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{}{}", opts.branch_prefix, slug));
            if !e.starts_with("worktree/branch_invalid") {
                suggestion = Some(next_free(ws, &slug, &branch, &busy_all(ws)));
            }
            (
                candidate(ws, &slug, &branch, 1),
                e.starts_with("worktree/dir_exists"),
                e.starts_with("worktree/branch_exists"),
                e.starts_with("worktree/branch_checked_out"),
            )
        }
    };
    let hub = ws.hub.to_string_lossy().into_owned();
    Ok(WorktreePreviewDto {
        repo_root: hub.clone(),
        origin_root: hub,
        repo_name: ws.name.clone(),
        slug: p.slug,
        branch: p.branch,
        path: p.path.to_string_lossy().into_owned(),
        base,
        dir_exists,
        branch_exists: branch_exists_flag,
        branch_checked_out,
        suggested_slug: suggestion.as_ref().map(|s| s.slug.clone()),
        suggested_branch: suggestion.map(|s| s.branch),
        has_setup,
        sub_dir: None,
        sub_dir_missing: false,
        repos: ws.repos().map(|(_, sub)| sub.clone()).collect(),
    })
}

/// 撤掉这次建好的 worktree 和分支，再删掉这一层（plan 已确认这一层原来不存在，里面只有这次建的东西）。
fn rollback(done: &[(&Repo, PathBuf)], branch: &str, layer: &Path) {
    for (repo, path) in done {
        let _ = git(&repo.top, &["worktree", "remove", "--force", &path.to_string_lossy()]);
        let _ = git(&repo.top, &["branch", "-D", branch]);
        let _ = git(&repo.top, &["worktree", "prune"]);
    }
    let _ = std::fs::remove_dir_all(layer);
}

pub(crate) fn create(
    ws: &Workspace,
    req: &Request,
    opts: &Options,
    trusted: &dyn Fn(&str, &str) -> bool,
    on_change: Arc<dyn Fn(&str) + Send + Sync>,
) -> Result<WorktreeCreateDto, String> {
    for (repo, _) in ws.repos() {
        let _ = git(&repo.top, &["worktree", "prune"]);
    }
    let plan = plan(ws, req, opts)?;
    let (base_refs, base) = bases(ws);
    let layer = plan.path.clone();
    std::fs::create_dir_all(&layer).map_err(|e| format!("worktree/add_failed: {e}"))?;

    let mut done: Vec<(&Repo, PathBuf)> = Vec::new();
    for ((repo, sub), (base_ref, _)) in ws.repos().zip(&base_refs) {
        let path = layer.join(sub);
        if let Err(e) = add_worktree(repo, &plan.branch, &path.to_string_lossy(), base_ref) {
            rollback(&done, &plan.branch, &layer);
            return Err(format!("{e} ({sub})"));
        }
        done.push((repo, path));
    }
    let dirs = ws
        .entries
        .iter()
        .map(|e| match &e.repo {
            Some((_, sub)) => layer.join(sub),
            None => e.path.clone(),
        })
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if let Err(e) = crate::workspace::write_layer(&layer, &ws.hub, &ws.name, dirs, crate::now_ms()) {
        rollback(&done, &plan.branch, &layer);
        return Err(format!("worktree/add_failed: {e}"));
    }

    let mut copied = 0u32;
    let mut copy_skipped = 0u32;
    let mut tasks = Vec::new();
    for ((repo, path), (_, repo_base)) in done.iter().zip(&base_refs) {
        let (task, report) = populate(repo, path, &plan.branch, repo_base, opts, trusted, on_change.clone());
        copied += report.copied.len() as u32;
        copy_skipped += report.skipped.len() as u32;
        tasks.push(task);
    }
    // 会话页只有一条 setup 进度：给第一个真的有 setup 的仓库，都没有就给第一个。
    let shown = tasks
        .iter()
        .find(|t| setup::dto(t).state != "skipped")
        .or_else(|| tasks.first())
        .cloned()
        .ok_or("worktree/workspace_no_repo")?;
    let layer_s = layer.to_string_lossy().into_owned();
    let hub_s = ws.hub.to_string_lossy().into_owned();
    origin::remember(&layer_s, &hub_s);
    Ok(WorktreeCreateDto {
        task_id: shown.id.clone(),
        session_cwd: layer_s.clone(),
        path: layer_s,
        branch: plan.branch,
        base,
        origin_root: hub_s,
        copied,
        copy_skipped,
        setup: setup::dto(&shown),
    })
}
