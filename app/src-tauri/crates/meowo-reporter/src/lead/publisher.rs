//! 关卡卡片绑在发出它的那个会话上：leader 在某个会话的终端里回复，只能答这个会话自己发出的卡。
//!
//! 为什么不看任务目录里的 `.owner`：那是 agent 能直接改的文件。同项目另一个 agent 把自己任务的 `.owner`
//! 改成 leader 的会话，leader 在终端里的「确认」就会落到它的卡上（redteam-6 P1）。leader 2026-12-05 定：
//! 一个会话的卡只盯着这个会话，不能共享。
//!
//! 绑定的来源是 Claude Code 的 PostToolUse hook：发卡命令（`lead publish --task <任务>`）跑完时，hook
//! 载荷里的 session_id 由 Claude Code 填，agent 改不了。hook 再核对这次调用期间任务的发布记录确实刚写过、
//! 当前卡还挂着，才把「任务 + 关卡 id + 版本 → 会话」记进 Meowo 数据目录的 [`FILE`]。
//! 不信命令输出：agent 可以 `echo` 一段假的发布结果。
//!
//! 认不出（命令里 `--task` 是变量、用脚本间接发卡）就不绑：终端回复不记，leader 在卡片上照常能答。

use super::{load_map, lock_registry, read_gate, strip_verbatim};
use meowo_protocol::ipc::LeadGateDto;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// 与 `lead-sessions.json`（会话 → 任务登记表）放在同一个目录。
pub const FILE: &str = "lead-publishers.json";
/// 工具耗时之外再放宽的余量：hook 进程启动、文件系统时间戳精度。真实载荷 duration_ms 只有一两百毫秒，
/// Windows 上 hook 进程起得慢（杀毒扫描、负载高）就会超出 2 秒而绑不上（redteam-7 P3）；改绑已由
/// 「先绑先得」挡住，时间窗放宽不再给抢卡留口子。
const SLACK: Duration = Duration::from_secs(15);
/// 载荷没带 `duration_ms` 时的时间窗。
const DEFAULT_WINDOW: Duration = Duration::from_secs(5);
/// 发布记录文件（publication.rs 的 STATE_FILE）。
const STATE_FILE: &str = ".gate-publications.json";

/// Meowo 数据目录里的绑定表；参数是同目录下任一文件（board.db、lead-sessions.json）。
pub fn path_beside(file: &Path) -> PathBuf {
    file.with_file_name(FILE)
}

/// 发卡命令没能绑上时告诉 agent 的话：leader 在终端里回了不会被记下，得让他去卡片上答（redteam-7 P2）。
const UNBOUND: &str = "[lead] 刚才这张关卡没能和本会话绑定（发卡命令里 `--task` 不是字面路径，或这张卡已绑在别的会话上），leader 在终端里回复不会被记下。告诉 leader 这张卡请在 Meowo 的关卡卡片上作答；下次发卡在本会话里直接运行 publish，`--task` 写字面的绝对路径。";

/// PostToolUse：这次调用若是发卡命令且确实发出了新卡，把卡绑到这个会话上。
/// 认出是发卡命令却一张都没绑上时返回给 agent 的提示。
pub(super) fn note(data: &Value, store: &Path) -> Option<&'static str> {
    let sid = data.get("session_id").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    if !matches!(data.get("tool_name").and_then(Value::as_str), Some("Bash" | "PowerShell")) {
        return None;
    }
    let command = data.pointer("/tool_input/command").and_then(Value::as_str)?;
    if !command.contains("lead") || !command.contains("publish") || !command.contains("--task") {
        return None;
    }
    // 命令没成功（publish 报错时 stdout 里没有挂起的卡）就不提示：agent 看得到错误，会重发。
    let succeeded = data
        .pointer("/tool_response/stdout")
        .and_then(Value::as_str)
        .is_some_and(|out| out.contains("\"snapshotAvailable\":true") && out.contains("\"pending\""));
    let mut bound_any = false;
    let cwd = data.get("cwd").and_then(Value::as_str);
    let took = data.get("duration_ms").and_then(Value::as_u64).map(Duration::from_millis);
    let since = SystemTime::now()
        .checked_sub(took.unwrap_or(DEFAULT_WINDOW) + SLACK)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    for raw in task_args(command) {
        let mut path = PathBuf::from(raw);
        if path.is_relative() {
            let Some(cwd) = cwd else { continue };
            path = Path::new(cwd).join(path);
        }
        let Ok(task) = path.canonicalize().map(strip_verbatim) else {
            continue;
        };
        // 发布记录在这次调用期间写过：重放同一张卡（publish 幂等、不写文件）或发布失败都不算。
        let fresh = std::fs::metadata(task.join(STATE_FILE))
            .and_then(|m| m.modified())
            .is_ok_and(|t| t >= since);
        let Some(gate) = read_gate(&task).filter(|g| g.status == "pending") else {
            continue;
        };
        let Some(version) = gate.version.clone().filter(|_| fresh) else {
            continue;
        };
        bound_any |= record(store, &task, &gate.id, &version, sid);
    }
    (!bound_any && succeeded).then_some(UNBOUND)
}

/// 命令里所有 `--task <值>` 的值（去掉一层引号）。
fn task_args(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = command;
    while let Some(at) = rest.find("--task") {
        rest = &rest[at + "--task".len()..];
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let value = rest.trim_start();
        let (text, used) = match value.chars().next() {
            Some(q @ ('\'' | '"')) => match value[1..].find(q) {
                Some(end) => (&value[1..1 + end], end + 2),
                None => continue,
            },
            Some(_) => {
                let end = value.find(char::is_whitespace).unwrap_or(value.len());
                (&value[..end], end)
            }
            None => break,
        };
        // 变量（`$T`、`${T}`）展开后的值 hook 看不到，不猜。
        if !text.is_empty() && !text.contains('$') {
            out.push(text.to_owned());
        }
        rest = &value[used..];
    }
    out
}

/// 记下绑定；同一张卡（id 和版本相同）已绑在别的会话上就不改绑（先绑先得）：发卡会话自己的 hook
/// 在发卡后几百毫秒内就绑上了，别的会话事后 touch 发布记录再 echo 一条 publish 抢不走（redteam-7 P1c）。
fn record(store: &Path, task: &Path, gate: &str, version: &str, sid: &str) -> bool {
    let Some(_lock) = lock_registry(store) else {
        return false;
    };
    let mut map = load_map(store);
    let key = task.to_string_lossy().into_owned();
    if let Some(old) = map.get(&key) {
        let same_card = old.get("gate").and_then(Value::as_str) == Some(gate)
            && old.get("version").and_then(Value::as_str) == Some(version);
        if same_card {
            return old.get("session").and_then(Value::as_str) == Some(sid);
        }
    }
    map.retain(|k, _| Path::new(k).is_dir());
    map.insert(key, json!({"gate": gate, "version": version, "session": sid}));
    let tmp = store.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, Value::Object(map).to_string()).is_ok() && std::fs::rename(&tmp, store).is_ok()
}

/// 这个会话发出、且现在仍是任务当前卡（id 和版本都对得上）的卡，不论是否已答复。
pub(super) fn bound(sid: &str, store: &Path) -> Vec<(PathBuf, LeadGateDto)> {
    if sid.is_empty() {
        return Vec::new();
    }
    load_map(store)
        .into_iter()
        .filter(|(_, v)| v.get("session").and_then(Value::as_str) == Some(sid))
        .filter_map(|(task, v)| {
            let task = PathBuf::from(task);
            let gate = read_gate(&task)?;
            let same = Some(gate.id.as_str()) == v.get("gate").and_then(Value::as_str)
                && gate.version.as_deref() == v.get("version").and_then(Value::as_str);
            same.then_some((task, gate))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_args_reads_quoted_and_bare_paths_but_not_variables() {
        assert_eq!(task_args("'C:/x/meowo-reporter.exe' lead publish --task 'C:/a b/.lead/t' --version none"), ["C:/a b/.lead/t"]);
        assert_eq!(task_args("& 'r.exe' lead publish --task \"C:\\p\\.lead\\t\" --version none"), ["C:\\p\\.lead\\t"]);
        assert_eq!(task_args("r lead publish --task /p/.lead/t --version none"), ["/p/.lead/t"]);
        assert!(task_args("r lead publish --task \"$T\" --version none").is_empty());
        assert!(task_args("r lead publish --tasks x").is_empty());
    }
}
