//! 文件安装机制已迁到 meowo-git（crates/meowo-git/src/team.rs）；这里再导出。
//! 两个命令是宿主组装：Claude 目录清单在 lead/profile、reporter 路径在 setup，留在宿主。

pub(crate) use meowo_git::team::*;

#[tauri::command]
pub(crate) async fn team_workflow_state() -> Result<meowo_protocol::ipc::TeamWorkflowStateDto, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let home = crate::lead::default_claude_dir();
        let installed = home.as_deref().is_some_and(installed_in);
        // 账号目录装失败只进日志（同 Lead，见 apply_to_dirs），所以设置页要从磁盘现状里把没装上的文件找出来，
        // 不然账号里有同名文件时开关显示装好、却没人知道哪个账号缺了角色（做空 redteam-1 I1）。
        let blocked = if installed {
            crate::lead::all_claude_dirs()
                .iter()
                .flat_map(|d| {
                    // 整个账号目录没装上（settings.json 坏了、没权限）：列出目录本身。
                    let mut files = blocked_files(d);
                    if files.is_empty() && !installed_in(d) {
                        files.push(d.clone());
                    }
                    files
                })
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        } else {
            Vec::new()
        };
        let personal = personal_dir().ok();
        Ok(meowo_protocol::ipc::TeamWorkflowStateDto {
            installed,
            lead_installed: home.as_deref().is_some_and(crate::lead::installed_in),
            conflict: conflicting_plugin().map(|p| p.to_string_lossy().into_owned()),
            personal_config_error: personal.as_deref().and_then(meowo_reporter::team_guard::Config::problem),
            personal_dir: personal.map(|p| p.to_string_lossy().into_owned()),
            blocked_files: blocked,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn set_team_workflow(enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dirs = crate::lead::all_claude_dirs();
        let home = dirs.first().ok_or("lead/claude_missing")?;
        if !enabled {
            return apply_to_dirs(&dirs, None);
        }
        if !crate::lead::installed_in(home) {
            return Err("team/lead_required".into());
        }
        if let Some(dir) = conflicting_plugin() {
            return Err(format!("team/plugin_conflict：{}", dir.display()));
        }
        let reporter = crate::setup::sibling_reporter().ok_or("lead/reporter_missing")?;
        apply_to_dirs(&dirs, Some(&reporter))
    })
    .await
    .map_err(|e| e.to_string())?
}

