//! Lead 工作流的 hook：`meowo-reporter lead <session|claim|stop|guard>`。
//!
//! 为什么在 reporter 里而不是脚本：Lead 工作流随 Meowo 分发给所有用户，用户机器上不一定有
//! Python（初版是 ~/.claude/lead/hook.py）。行为与那版逐条对齐，场景测试也一一移植（见文末）。
//!
//! 与 reporter 主路径的边界：主路径「绝不阻塞 Agent」，lead 子命令是用户在设置里显式打开的
//! 独立 hook 条目，**只有它**会输出改变 CLI 行为的内容（注入上下文 / 拦住停下）。任何异常
//! 一律放行（不输出、退出码 0），宁可漏拦，不可误拦。
//!
//! 三种模式：
//! - session（SessionStart，含压缩后 source=compact）：注入当前任务的规格与进度。
//! - claim（PostToolUse）：哪个会话**写了**任务的 progress.md，任务就归哪个会话。
//! - stop（Stop）：任务归属会话在实施阶段、**本轮推进过任务**、验收没过完时拦住它。
//! - guard（PreToolUse，仅 Claude）：lead-redteam 只许写任务目录 agents/ 下的审查报告，见 [`guard`]。

pub mod command;
pub mod lint;
mod guard;
mod reply;
mod reviews;
pub mod migrate;
pub(crate) mod ownership;
pub mod publication;
pub mod publisher;

use crate::hook_http;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 一轮内最多连续拦截次数；用户每发一条新消息就清零。
const MAX_BLOCKS: u64 = 5;
/// 用户明确叫停的说法。只收明确说法："停车场""就这样做吧"这类不能误判成叫停（实测踩过）。
const STOP_WORDS: &[&str] = &[
    "停下",
    "停一下",
    "先停",
    "暂停",
    "停止",
    "停掉",
    "先别做",
    "别做了",
    "不用做了",
    "什么都不要做",
    "别的都不要做",
    "不要做别的",
    "到此为止",
    "结束吧",
];
const STOP_WORDS_EN: &[&str] = &["stop", "pause"];
const TRANSCRIPT_TAIL: u64 = 4 * 1024 * 1024;
const WAIT_POLL: std::time::Duration = std::time::Duration::from_secs(2);
/// 关卡最多等 7 天；hook 的 timeout 由安装时设得比这更长。
const WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

/// hook 的输出。只有 wait 模式会用到 stderr 与退出码 2（asyncRewake：退出码 2 唤醒模型，
/// stderr 作为唤醒消息）；其余模式恒为退出码 0。
#[derive(Debug, Default, PartialEq)]
pub struct Output {
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub exit: i32,
}

/// 入口。`registry` 是 session_id → 任务目录的登记表（默认在 Meowo 数据目录旁）。
pub fn run(mode: &str, raw: &str, registry: &Path) -> Output {
    // hook 绝不能因为我们的 bug 把错误抛给 agent：panic 一律当作放行。
    std::panic::catch_unwind(|| run_inner(mode, raw, registry)).unwrap_or_default()
}

fn run_inner(mode: &str, raw: &str, registry: &Path) -> Output {
    // 快速路径：绝大多数工具调用直接返回。发卡命令的 `--task` 可能是变量、命令里没有 `.lead`，
    // 也要进去看，没绑上时得提示（publisher::note）。
    if mode == "claim" && !raw.contains(".lead") && !raw.contains("publish") {
        return Output::default();
    }
    if mode == "guard" && !raw.contains(guard::REVIEWER) {
        return Output::default(); // 同上：不是 redteam 的写入不解析 JSON
    }
    let Ok(Value::Object(data)) = serde_json::from_str::<Value>(raw) else {
        return Output::default();
    };
    let data = Value::Object(data);
    let stdout = match mode {
        "session" => session(&data, registry),
        "claim" => {
            // 发卡命令跑完：把卡绑到发出它的会话（终端作答只认本会话的卡，见 publisher）。
            let unbound = publisher::note(&data, &publisher::path_beside(registry));
            claim(&data, registry).or_else(|| {
                unbound.map(|hint| json!({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": hint}}).to_string())
            })
        }
        "stop" => stop(&data, registry),
        "guard" => guard::check(&data),
        "wait" => return wait(&data, registry, WAIT_POLL, WAIT_MAX),
        "prompt" => prompt(&data, registry, &|req| hook_http::post_lead_reply(req, Path::new(&req.db))),
        _ => None,
    };
    Output {
        stdout,
        ..Output::default()
    }
}

// ---------------- 文件与解析 ----------------

const FILE_LIMIT: u64 = 4 * 1024 * 1024;
const TEXT_WINDOW: u64 = 64 * 1024;

fn read_checked(p: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(p)?.take(FILE_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "lead/file_too_large"));
    }
    let text = String::from_utf8(bytes).map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

fn read(p: &Path) -> String {
    read_checked(p).unwrap_or_default()
}

fn read_text(p: &Path, from_end: bool) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let load = || -> std::io::Result<String> {
        let mut file = std::fs::File::open(p)?;
        let start = if from_end { file.metadata()?.len().saturating_sub(TEXT_WINDOW) } else { 0 };
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.take(TEXT_WINDOW).read_to_end(&mut bytes)?;
        let skip = if start > 0 { bytes.iter().take_while(|b| **b & 0xc0 == 0x80).count() } else { 0 };
        let window = &bytes[skip..];
        let window = match std::str::from_utf8(window) {
            Err(error) if error.error_len().is_none() => &window[..error.valid_up_to()],
            _ => window,
        };
        Ok(String::from_utf8_lossy(window).trim_start_matches('\u{feff}').to_owned())
    };
    load().unwrap_or_default()
}

fn truncate(s: &str, limit: usize) -> String {
    if s.chars().count() <= limit {
        return s.to_owned();
    }
    let head: String = s.chars().take(limit).collect();
    format!("{head}\n…(已截断，完整内容见文件)")
}

fn tail(s: &str, limit: usize) -> String {
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(limit)).collect()
}

fn load_map(p: &Path) -> serde_json::Map<String, Value> {
    match serde_json::from_str::<Value>(&read(p)) {
        Ok(Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub(crate) fn slug_ok(slug: &str) -> bool {
    !slug.is_empty()
        && slug != "."
        && slug != ".."
        && slug.chars().all(|c| is_word(c) || c == '.' || c == '-')
}

/// 统一成 `/` 分隔的文本，方便匹配 Windows 路径（JSON 里的 `\\` 与裸 `\` 都换掉）。
fn norm(v: &Value) -> String {
    v.to_string().replace("\\\\", "/").replace('\\', "/")
}

/// git 根目录；不在 git 里就是 cwd 本身。实现在 meowo-agent，hook、宿主与各家启动参数共用一份。
pub fn project_root(cwd: &Path) -> PathBuf {
    meowo_agent::lead_paths::project_root(cwd)
}

/// 要找任务的 `.lead` 目录：Meowo 数据目录里本项目的那份在前（新任务都建在这里，见
/// `meowo_agent::lead_paths`）；项目里还没迁走的旧 `.lead` 跟在后面，迁移完成前照常能读到旧任务。
/// worktree 与主检出共用同一个项目键，worktree 会话的面板和手机关卡卡片也能看到主检出的任务
///（做空审查 2026-11-12 复现过只看 worktree 根时看不到）。
pub(crate) fn lead_dirs(cwd: &Path) -> Vec<PathBuf> {
    meowo_agent::lead_paths::lead_home(cwd)
        .into_iter()
        .chain(migrate::legacy_dirs(cwd))
        .collect()
}

/// Windows 上 canonicalize 会带 `\\?\` 前缀（真机实测登记表里出现过），登记表和界面里都不该出现它。
pub(crate) fn strip_verbatim(p: PathBuf) -> PathBuf {
    meowo_agent::lead_paths::strip_verbatim(p)
}

fn find_task(cwd: Option<&str>) -> Option<PathBuf> {
    lead_dirs(Path::new(cwd?)).into_iter().find_map(|lead| {
        let active = read(&lead.join("active"));
        let slug = active.trim();
        let task = lead.join(slug);
        (slug_ok(slug) && task.is_dir()).then_some(task)
    })
}

/// Git Bash 写法 `/c/Users/...` 换成 `C:/Users/...`（只在 Windows）：agent 在 Windows 上多半跑在 Git Bash 里，
/// 写进度时命令里是这种路径，原样当路径用解析不到，任务一直认领不上，Lead 面板就停在别的任务上
///（用户 2026-11-09：Lead 面板的内容更新有很大延迟）。
pub(crate) fn windows_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let drive = cfg!(windows)
        && bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b'/';
    if drive {
        format!(
            "{}:/{}",
            (bytes[1] as char).to_ascii_uppercase(),
            &path[3..]
        )
    } else {
        path.to_owned()
    }
}

/// 本会话认领的未完成任务，关卡优先，同档取最近更新的。`.lead/active` 全项目只有一个，同一项目几个会话
/// 各做各的任务时它指着别人的（或早就做完的）任务；面板只看它，就一直停在那个任务上，看着像更新
/// 很慢（用户 2026-11-09）。认领了的优先，没有再退回 active。
fn own_task(cwd: &str, sid: &str) -> Option<PathBuf> {
    own_tasks(cwd, sid).into_iter().max_by_key(|task| {
        // 恢复注入、等待器和面板都在这里挑任务。另一个任务写了进度，不能把已经作答
        // 还没接手的关卡挤掉。标成 consumed 后回到原来的时间顺序。
        let priority = match read_gate(task).as_ref().map(|g| g.status.as_str()) {
            Some("answered") => 2,
            Some("pending") => 1,
            _ => 0,
        };
        let modified = std::fs::metadata(task.join("progress.md"))
            .and_then(|m| m.modified())
            .ok();
        (priority, modified, task.clone())
    })
}

/// 本会话在 cwd 所在项目里认领的、还没做完的全部任务。
fn own_tasks(cwd: &str, sid: &str) -> Vec<PathBuf> {
    // 空会话 id 会匹配上所有没认领的任务（owner_of 返回空串）。
    if sid.is_empty() {
        return Vec::new();
    }
    lead_dirs(Path::new(cwd))
        .iter()
        .filter_map(|lead| std::fs::read_dir(lead).ok())
        .flat_map(|entries| entries.flatten())
        .map(|entry| entry.path())
        // 目录名过滤与 project_gates 一致（slug_ok 只挡非法字符，挡不住普通名字的子目录）。
        .filter(|task| {
            task.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(slug_ok)
        })
        .filter(|task| task.is_dir() && owner_of(task) == sid && phase_of(task) != "done")
        .collect()
}

/// 会话认领的任务：先在 cwd 所在项目里找（与面板 snapshot_for 同序），没有再查登记表——会话在
/// 主目录启动、在 worktree 里干活时 cwd 对不上项目。wait 用它：只等自己任务上的关卡。
fn claimed_task(cwd: Option<&str>, sid: &str, registry: &Path) -> Option<PathBuf> {
    cwd.and_then(|c| own_task(c, sid))
        .or_else(|| task_of_session(sid, registry))
}

/// 会话认领的任务（与 wait 同一口径）。宿主切模型前据此查 Lead 等待器（做空 N3）。
pub fn session_task(cwd: Option<&str>, sid: &str, registry: &Path) -> Option<PathBuf> {
    claimed_task(cwd, sid, registry)
}

pub(crate) fn task_of_session(sid: &str, registry: &Path) -> Option<PathBuf> {
    let t = load_map(registry).get(sid)?.as_str()?.to_owned();
    let task = PathBuf::from(t);
    (task.is_dir() && read(&task.join(".owner")).trim() == sid).then_some(task)
}

/// `phase: implement` 一行；容忍大小写、markdown 加粗等前缀。
pub fn phase_of(task: &Path) -> String {
    for line in read_text(&task.join("progress.md"), false).lines() {
        let rest = line.trim_start_matches(|c: char| !is_word(c));
        // 按字节取前 5 个，必须走 get：中文行（如「# 进度」）直接切会落在字符中间而 panic。
        if !rest
            .get(..5)
            .is_some_and(|w| w.eq_ignore_ascii_case("phase"))
        {
            continue;
        }
        let after = rest[5..].trim_start_matches(|c: char| !is_word(c) && c != ':');
        let Some(after) = after.strip_prefix(':') else {
            continue;
        };
        let word: String = after
            .trim_start()
            .chars()
            .take_while(|c| is_word(*c))
            .collect();
        if !word.is_empty() {
            return word.to_lowercase();
        }
    }
    "unknown".into()
}

fn acceptance(task: &Path) -> Option<Vec<Value>> {
    let text = read_checked(&task.join("acceptance.json")).ok()?;
    let text = if text.trim().is_empty() {
        "[]".to_owned()
    } else {
        text
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(items)) => {
            let mut items: Vec<Value> = items.into_iter().filter(Value::is_object).collect();
            if publication::exists(task) {
                let mut checks = review_checks_raw(&text).ok()?;
                publication::project_checks(task, &mut checks).ok()?;
                for (item, check) in items.iter_mut().zip(checks) {
                    item["passes"] = json!(check.passes);
                }
            }
            Some(items)
        }
        _ => None,
    }
}

/// 只有 `passes: true` 算通过；字符串 "false"、缺字段都算未通过。豁免项（`waived` 非空）不算：
/// 实测三个任务带着没通过的项收工（leader 说"就这样吧"/选了不做），skill 又不许删项，只能挂红。
fn failing(items: &[Value]) -> Vec<&Value> {
    items
        .iter()
        .filter(|i| i.get("passes") != Some(&Value::Bool(true)) && waived(i).is_none())
        .collect()
}

/// 豁免原因；空串、非字符串都不算豁免（豁免必须说清楚是谁、为什么定的）。
fn waived(i: &Value) -> Option<&str> {
    i.get("waived")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 这一条要 leader 亲自验收。agent 自己永远勾不上它，Stop hook 不该为它拦人；关卡 C 接受时由 Meowo 勾上
/// （answer_gate）。**只认结构化字段 `by: "leader"`**，不看 check 文字。做空审查两轮来回：只认固定连写
/// 「由 leader 验收」时旧措辞认不出；放宽成「同时含 leader 和验收」后，描述 lead 流程本身的条目
/// （本任务自己的验收 #3 就引用了这几个字）都被当成 leader 条目，Stop 放过、关卡 C 还会代勾。
/// 代勾等于替 leader 签字，宁可多拦几次也不能误判；只写了文字的旧条目回到原来的行为（会被拦）。
fn needs_leader(i: &Value) -> bool {
    i.get("by")
        .and_then(Value::as_str)
        .is_some_and(|by| by.trim().eq_ignore_ascii_case("leader"))
}

/// 只差环境实测或授权的原因；空串、非字符串不算。
fn blocked(i: &Value) -> Option<&str> {
    i.get("blocked").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn item_line(i: &Value) -> String {
    let id = i.get("id").map(|v| v.to_string()).unwrap_or_default();
    let check = i.get("check").and_then(Value::as_str).unwrap_or("");
    format!("#{id} {check}")
}

/// 命令文本里有没有写入特征：重定向（排除 `2>/dev/null`、`2>&1`、`>$null`）、`sed -i`、`tee`、
/// PowerShell 写文件、`mv`/`cp`。
pub fn shell_writes(cmd: &str) -> bool {
    let b: Vec<char> = cmd.chars().collect();
    for (i, &c) in b.iter().enumerate() {
        if c != '>' {
            continue;
        }
        let prev = if i > 0 { b[i - 1] } else { ' ' };
        if prev.is_ascii_digit() || prev == '&' || prev == '>' {
            continue;
        }
        let mut j = i + 1;
        if j < b.len() && b[j] == '>' {
            j += 1;
        }
        let rest: String = b[j..].iter().collect::<String>().trim_start().to_owned();
        if rest.starts_with("/dev/null") || rest.starts_with('&') || rest.starts_with("$null") {
            continue;
        }
        return true;
    }
    let words: Vec<&str> = cmd
        .split(|c: char| c.is_whitespace() || c == ';' || c == '|' || c == '&')
        .collect();
    let has_word = |w: &str| words.contains(&w);
    (cmd.contains("sed -i") || has_word("tee") || has_word("mv") || has_word("cp"))
        || ["Set-Content", "Add-Content", "Out-File"]
            .iter()
            .any(|k| cmd.contains(k))
}

fn is_write(name: &str, input: &Value) -> bool {
    match name {
        "Write" | "Edit" | "MultiEdit" => true,
        "Bash" | "PowerShell" => input
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|cmd| shell_writes(cmd) || lead_command_writes(cmd)),
        _ => false,
    }
}

/// 会改任务目录的 reporter 子命令（`lead initialize|publish|withdraw|consume --task <任务目录>`）：没有重定向，
/// shell_writes 认不出，但它们确实在写任务（冻结基线、发布关卡），发命令的会话就是任务的主人。`status` 只读，不算。
fn lead_command_writes(cmd: &str) -> bool {
    let words: Vec<&str> = cmd
        .split(|c: char| c.is_whitespace() || c == ';' || c == '|' || c == '&')
        .filter(|w| !w.is_empty())
        .collect();
    words.contains(&"--task")
        && words.windows(2).any(|w| {
            w[0] == "lead" && ["initialize", "publish", "withdraw", "consume"].contains(&w[1])
        })
}

/// 在规范化文本里找所有 `[<路径>/].lead/<slug>` 任务目录引用，按出现顺序返回整段路径。
/// 不再要求后面跟着 `/progress.md`：写进度的方式常常不带这串路径（先 `cd .../.lead/<slug>` 再
/// `cat >> progress.md`、用 Write 写 SPEC.md），只认 progress.md 时任务一直认领不上，`.owner` 全是空的，
/// 同项目每个会话都显示同一个 Lead（用户实拍 2026-11-09）。相对路径（`.lead/a/…`）也认：`.lead` 前是
/// `/` 或词元边界；slug 后面得是 `/`、词元边界或结尾，`.lead/active` 这类文件交给调用方按「是不是目录」筛掉。
pub(crate) fn find_task_refs(text: &str) -> Vec<String> {
    let needle = ".lead/";
    let boundary = |c: char| c.is_whitespace() || "\"'<>|=:;&()".contains(c);
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(off) = text[from..].find(needle) {
        let at = from + off;
        from = at + needle.len();
        let prev = text[..at].chars().next_back();
        if !prev.is_none_or(|c| c == '/' || boundary(c)) {
            continue;
        }
        let after = &text[at + needle.len()..];
        let slug: String = after
            .chars()
            .take_while(|c| is_word(*c) || *c == '.' || *c == '-')
            .collect();
        let next = after[slug.len()..].chars().next();
        if !slug_ok(&slug) || !next.is_none_or(|c| c == '/' || boundary(c)) {
            continue;
        }
        let before = &text[..at];
        // 在引号里（之前出现了奇数个同种引号）：路径从那个左引号之后开始，允许含空格。
        let quoted = ['"', '\''].iter().find_map(|q| {
            (before.matches(*q).count() % 2 == 1)
                .then(|| before.rfind(*q).map(|i| i + 1))
                .flatten()
        });
        let start = quoted.unwrap_or_else(|| {
            let s = before
                .char_indices()
                .rev()
                .find(|(_, c)| boundary(*c))
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0);
            // Windows 盘符 `C:/…` 的冒号不是边界
            let drive = s >= 2
                && before[..s].ends_with(':')
                && before[..s - 1]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphabetic());
            if drive {
                s - 2
            } else {
                s
            }
        });
        out.push(text[start..at + needle.len() + slug.len()].to_owned());
    }
    out
}

pub fn contains_stop_word(text: &str) -> bool {
    if STOP_WORDS.iter().any(|w| text.contains(w)) {
        return true;
    }
    let lower = text.to_lowercase();
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| STOP_WORDS_EN.contains(&w))
}

// ---------------- session ----------------

fn session(data: &Value, registry: &Path) -> Option<String> {
    let sid = data.get("session_id").and_then(Value::as_str).unwrap_or("");
    let cwd = data.get("cwd").and_then(Value::as_str);
    // 选哪个任务与面板 snapshot_for 同序：本项目里本会话认领的、没做完的任务 → `.lead/active`
    // → 登记表。恢复会话时 session_id 不变（2.1.319 实测），但 active 全项目只有一个：同项目
    // 别的会话开了新任务，它就指着别人的。此前 active 优先，恢复后注入的是别人的任务（安装版
    // reporter 实测复现，2026-11-09）。登记表放最后：它不分项目，放前面会把别的项目的任务带进来。
    // `.lead/active` 那一档要看归属（与面板 visible_to 同一规则）：此前不看，同项目里无关的新会话
    // （只想问个小问题）也被注入别的会话正在实施的任务，一次两万多字（leader 2026-11-22：
    // 「每次会话是不是都会把整个面板的东西都发给这个新的会话」）。
    let task = cwd
        .and_then(|c| own_task(c, sid))
        .or_else(|| find_task(cwd).filter(|task| visible_to(task, Some(sid))))
        .or_else(|| task_of_session(sid, registry));
    match task {
        Some(task) => session_context(&task, sid),
        None => clear_hint(data, cwd),
    }
}

/// `/clear` 或压缩后，`.lead/active` 指的任务对本会话不可见时，只给一行指引，不给摘要（做空审查）：
/// `/clear` 会换 session_id，而任务的 .owner 还是旧 id，按归属规则这个会话拿不到注入，
/// 「/clear 后说一句继续」就接不上了。一行指引只说任务在哪、到了哪个阶段，内容不串到别的会话；
/// 新开的会话（startup、resume）不给，免得无关会话也收到。
fn clear_hint(data: &Value, cwd: Option<&str>) -> Option<String> {
    let source = data.get("source").and_then(Value::as_str)?;
    if !matches!(source, "clear" | "compact") {
        return None;
    }
    let task = find_task(cwd)?;
    let phase = phase_of(&task);
    if phase == "done" {
        return None;
    }
    let hint = format!(
        "[lead] 项目里有一个进行中的任务：{}（phase: {phase}），不归这个会话。如果它是你在 /clear 或压缩前做的、用户又说要继续，先读它的 progress.md 和 acceptance.json 再接着推进；否则不用管它。",
        task.display()
    );
    Some(json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": hint}}).to_string())
}

fn session_context(task: &Path, sid: &str) -> Option<String> {
    use meowo_protocol::quoted::fence_material;
    let phase = phase_of(task);
    if phase == "done" {
        return None;
    }
    let lead = task.parent()?;
    let loaded_items = acceptance(task);
    let acceptance_unavailable = loaded_items.is_none();
    let items = loaded_items.unwrap_or_default();
    // 与 Stop、面板同口径：豁免项不进分母，leader 条目单独说「不用你勾」，免得恢复会话的 agent 去推进
    // 自己勾不上的条目（做空审查第 2 轮）。
    let open = failing(&items);
    let agent_n = open.iter().filter(|item| !needs_leader(item)).count();
    let fail: Vec<String> = open
        .iter()
        .filter(|i| !needs_leader(i))
        .take(16)
        .map(|i| format!("  {}", truncate(&item_line(i), 180)))
        .collect();
    let leader_n = open.len() - agent_n;
    let live = items.iter().filter(|i| waived(i).is_none()).count();
    // 只放恢复工作必须的摘要，其余给路径按需读（任务 20261122-lead-hook-slim）：此前把规格、进度、
    // 决定、证据、product、standards 原文都塞进来，上限 2.4 万字，多数时候用不上。
    let mut parts = vec![
        format!(
            "[lead] 这个项目有进行中的任务：{}（phase: {phase}）。如果用户这次说的事与它有关，就按 lead skill 的流程继续推进，不要等用户说“继续”；无关就正常处理用户的请求。",
            task.display()
        ),
        // 任务文件的摘录包成参考资料（meowo_protocol::quoted）：它们是 Agent 自己或子代理写的，可能抄进了网页、
        // 日志里的话；要求以用户这次说的和 lead skill 为准。
        format!("## SPEC.md（开头）\n{}", fence_material("the task's SPEC.md (start)", &truncate(&read_text(&task.join("SPEC.md"), false), 600))),
        format!(
            "## 未通过的验收项（{}/{}）\n{}{}",
            agent_n,
            live,
            // 验收项的文字也是 Agent 写进任务文件的，同样包成资料；条数和 leader 那行是 Meowo 自己算的，放外面。
            if fail.is_empty() {
                "  无".to_owned()
            } else {
                let more = if agent_n > fail.len() { format!("\n  …另有 {} 条，完整清单见 acceptance.json", agent_n - fail.len()) } else { String::new() };
                format!("{}{more}", fence_material("the task's unfinished acceptance items", &fail.join("\n")))
            },
            if leader_n > 0 { format!("\n  另有 {leader_n} 条待 leader 验收（by: leader），不用你勾，关卡 C 接受时会勾上") } else { String::new() }
        ),
        format!("## progress.md（最近几行）\n{}", fence_material("the task's progress.md (end)", &tail(&read_text(&task.join("progress.md"), true), 500))),
        format!("## decisions.md（最近部分）\n{}", fence_material("the task's decisions.md (end)", &tail(&read_text(&task.join("decisions.md"), true), 400))),
    ];
    if acceptance_unavailable {
        parts[2] = "## 验收清单不可读\nacceptance.json 缺失、损坏或超过 4MiB 读取上限；无法判断未完成项，不代表验收通过。请核对文件，精简内嵌内容并保留证据引用。".into();
    }
    // 只有关卡的归属会话才拿到「按答复继续」：同项目新开的无关会话不能去执行别人的单向门决定
    // （做空审查第二轮 M1；第一轮只修了 wait）。
    // 归属看任务目录自己的 .owner：登记表一个会话只记最后认领的那个，会话认领过两个任务时会误判。
    let owner = !sid.is_empty() && owner_of(task) == sid;
    if let Some(g) = read_gate(task).filter(|g| g.status == "answered" && owner) {
        parts.push(truncate(&answer_message(task, &g), 2000));
    }
    // 任务目录开头已经给过，这里只列文件名：每条都写全路径时，光这一段就八百多字。
    let conventions: Vec<&str> = ["product.md", "standards.md"]
        .into_iter()
        .filter(|extra| lead.join(extra).is_file())
        .collect();
    parts.push(format!(
        "## 按需读（恢复任务时先核对未完成项、最新决定和证据，摘要不能替代原文）\n  任务目录里：SPEC.md（完整规格）、acceptance.json（全部验收项与证据）、progress.md、decisions.md{}",
        if conventions.is_empty() { String::new() } else { format!("\n  项目约定（在 {}）：{}", lead.display(), conventions.join("、")) }
    ));
    Some(
        json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": truncate(&parts.join("\n\n"), 8000)}})
            .to_string(),
    )
}

// ---------------- claim ----------------

/// 写入任务目录里任意文件的会话认领该任务；从被写的路径反推任务目录，不看工作目录
/// （会话在主目录启动、在 worktree 里工作时都能认领）。怎么认出「写的是哪个任务」见 ownership 模块。
/// 子代理的调用（载荷带 agent_id）同样认领：session_id 是主会话的，任务归主会话。
///
/// 返回值是给 agent 的提示（Claude 的 PostToolUse additionalContext）：任务建在面板读不到的地方时，
/// 当场告诉它挪到哪。此前任务建在 git 仓库外的上级目录，认领照样成功，面板却只看仓库根下的
/// `.lead`，用户问「为什么看不到 lead 面板」时 agent 也看不到面板，只能猜（用户诊断包 2026-11-24）。
fn claim(data: &Value, registry: &Path) -> Option<String> {
    let sid = data.get("session_id").and_then(Value::as_str)?;
    let task = ownership::claim_target(data)?;
    let hook_cwd = data.get("cwd").and_then(Value::as_str);
    let cwd = panel_cwd(sid, crate::db_path().as_deref()).or_else(|| hook_cwd.map(str::to_owned));
    // 任务已被搬进数据目录，agent 还按记住的旧路径写：认领新位置那份，登记表不被拉回旧路径，
    // 面板照常显示完整任务（redteam-1 问题 2：认领旧路径时面板变成只有 progress.md 的坏任务）。
    if let Some(moved) = cwd.as_deref().and_then(|c| moved_copy(&task, c)) {
        record_owner(&moved, sid, registry);
        let hint = format!(
            "[lead] 任务 {slug} 已由 Meowo 搬到 {moved}，项目里的 {old} 是刚才这次写入新长出来的。请把刚写的内容合并进 {moved} 下的同名文件（那里才是完整版本，不要整个目录覆盖过去），然后删掉 {old}；之后只写 {moved}。",
            slug = task.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            moved = moved.display(),
            old = task.display(),
        );
        return Some(json!({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": hint}}).to_string());
    }
    record_owner(&task, sid, registry);
    let hints: Vec<String> = [cwd.as_deref().and_then(|c| misplaced_hint(&task, c)), acceptance_hint(&task)].into_iter().flatten().collect();
    if hints.is_empty() {
        return None;
    }
    Some(json!({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": hints.join("\n\n")}}).to_string())
}

/// 面板拿来找任务的工作目录：Meowo 库里这个会话的 cwd（对话窗把它传给 lead_task_snapshot）。
/// 不用 hook 带的 cwd：Claude 的 hook cwd 跟着 Bash 的 cd 走。实拍 2026-11-24：会话在 Desktop 启动，
/// AI 先 `cd workspace/work-log/.lead` 再写任务文件，hook cwd 成了 work-log 仓库，任务就在它的 `.lead` 里，
/// 「位置不对」的提醒没发出去；面板按 Desktop 找，一直显示不出来。库读不到（没有库、会话还没登记）时返回 None，
/// 调用方退回 hook cwd。只读打开（sessions 的 cc_session_id、cwd 两列从 v1 就有，不必核对库版本）。
fn panel_cwd(sid: &str, db: Option<&Path>) -> Option<String> {
    let db = db.filter(|p| p.is_file())?;
    let store = meowo_store::Store::open_readonly(db).ok()?;
    let id = store.find_session_id_pub(sid).ok()??;
    store.session_cwd(id).ok()?.filter(|cwd| !cwd.is_empty())
}

/// 任务不在本项目的 Lead 目录（Meowo 数据目录里，见 `meowo_agent::lead_paths`）时，返回一句挪动指引。
/// 项目里还没迁走的旧 `.lead` 面板照常能读，但写进去的任务也提示挪走：迁移只搬没人在动的任务，
/// 正在推进的那个靠这句话让 agent 自己搬（关卡 B-20261124-lead-migrate）。
/// 任务不在本项目 Lead 目录里、而 Lead 目录已有同名任务（迁移搬过去的）时，返回那份的路径。
fn moved_copy(task: &Path, cwd: &str) -> Option<PathBuf> {
    let canon = |p: &Path| p.canonicalize().map(strip_verbatim).unwrap_or_else(|_| p.to_path_buf());
    let home = meowo_agent::lead_paths::lead_home(Path::new(cwd))?;
    let target = home.join(task.file_name()?);
    (canon(task.parent()?) != canon(&home) && target.is_dir()).then_some(target)
}

fn misplaced_hint(task: &Path, cwd: &str) -> Option<String> {
    let canon = |p: &Path| p.canonicalize().map(strip_verbatim).unwrap_or_else(|_| p.to_path_buf());
    let lead = canon(task.parent()?);
    let home = meowo_agent::lead_paths::lead_home(Path::new(cwd))?;
    if canon(&home) == lead {
        return None;
    }
    let target = home.join(task.file_name()?);
    Some(format!(
        "[lead] 任务 {} 不在本项目的 Lead 目录。Meowo 把 Lead 任务统一放在数据目录里、不放项目里，会话工作目录 {cwd} 对应的位置是 {}。请把整个任务目录移到 {}（不要另留一份副本），再用 Write 或 Edit 改一次那里的 progress.md，让 Meowo 重新认领。",
        task.display(),
        home.display(),
        target.display()
    ))
}

/// 面板在这个 cwd、这个会话下为什么没有任务可显示（宿主写诊断日志用）：找了哪些 `.lead`、里面各任务的
/// 阶段和归属。只描述事实，不下结论——同一份信息对「位置不对」「没认领上」「已结束」都够判断。
/// 读取位置下一个任务都没有时返回 None：多数会话根本不用 Lead，每个都记一行会淹没日志。
pub fn hidden_reason(cwd: &str, session: Option<&str>) -> Option<String> {
    let dirs = lead_dirs(Path::new(cwd));
    let looked: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    let looked = looked.join("、");
    let tasks: Vec<PathBuf> = dirs.iter().flat_map(|d| ownership::tasks_in(d)).collect();
    if tasks.is_empty() {
        return None;
    }
    let active = dirs
        .iter()
        .map(|d| read(&d.join("active")).trim().to_owned())
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| "无".into());
    const SHOWN: usize = 6;
    let mut list: Vec<String> = tasks
        .iter()
        .take(SHOWN)
        .map(|t| {
            let owner = owner_of(t);
            let who = if owner.is_empty() {
                "无主"
            } else if session == Some(owner.as_str()) {
                "本会话"
            } else {
                "别的会话"
            };
            let phase = phase_of(t);
            let name = t.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("{name}（phase={}，{who}）", if phase.is_empty() { "未写" } else { &phase })
        })
        .collect();
    if tasks.len() > SHOWN {
        list.push(format!("另有 {} 个", tasks.len() - SHOWN));
    }
    Some(format!("找的位置 {looked}；active={active}；任务：{}", list.join("；")))
}

/// 登记表的进程间锁，返回的文件句柄活着就持有锁（drop 时释放）。认领与迁移改路径都要拿它。
pub(crate) fn lock_registry(registry: &Path) -> Option<std::fs::File> {
    // 协议worker都在同一宿主PID，原先tmp<PID>在并发read-modify-rename时会丢其他会话映射。
    // std::fs::File::try_lock（Rust 1.89）也约束其他reporter进程，退出后内核自动释放锁。
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(registry.with_extension("lock"))
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    loop {
        match lock.try_lock() {
            Ok(()) => return Some(lock),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(2))
            }
            Err(_) => return None,
        }
    }
}

/// 把任务记到会话名下：写 `.owner` 并更新登记表（一个任务只归一个会话）。
fn record_owner(task: &Path, sid: &str, registry: &Path) {
    let Some(_lock) = lock_registry(registry) else {
        return;
    };
    let registry_map = match read_checked(registry) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(map)) => map,
            // 内容坏了（断电留下的整片 NUL、半截 JSON）：原样挪开留作取证，从空表重建，其他会话下次认领时补回自己那条。
            // 不能像读不出那样直接返回：实拍 2026-12-09 意外断电后登记表成了整片 NUL，此后每次认领都在这里返回、
            // `.owner` 也不写，新建的任务全部无主，所有会话的 Lead 面板都看不到。
            _ => {
                let _ = std::fs::rename(registry, registry.with_extension("json.corrupt"));
                serde_json::Map::new()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(_) => return,
    };
    let _ = std::fs::write(task.join(".owner"), sid);
    let key = task.to_string_lossy().into_owned();
    let mut reg: BTreeMap<String, Value> = registry_map
        .into_iter()
        .filter(|(_, v)| {
            v.as_str()
                .is_some_and(|s| s != key && Path::new(s).is_dir())
        })
        .collect();
    reg.insert(sid.to_owned(), Value::String(key)); // 一个任务只归一个会话
                                                    // 先写临时文件再 rename：直接 write 会先截断，并发认领时别的会话可能读到空表再写回，
                                                    // 把其他会话的映射冲掉（做空审查第二轮 L1）。
    let tmp = registry.with_extension(format!("tmp{}", std::process::id()));
    // 改名前先落盘：只 write 不 sync 时，断电可能留下「改名生效、内容还没写进去」的整片 NUL。
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(serde_json::to_string(&reg).unwrap_or_default().as_bytes())?;
        f.sync_all()
    });
    if written.is_ok() {
        let _ = std::fs::rename(&tmp, registry);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

// ---------------- stop ----------------

/// transcript 末尾一段（最多 TRANSCRIPT_TAIL 字节）；读不到为空串。
fn transcript_tail(transcript: Option<&str>) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Some(path) = transcript else { return String::new() };
    let Ok(mut f) = std::fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(TRANSCRIPT_TAIL)));
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// 启动后超过这么久还没回报的后台任务不再算「在等」：会话被杀或恢复后，旧任务永远不会再发通知，
/// 不设上限的话这个会话的 Stop hook 就永久失效。子代理、Workflow 实测在一小时内回报。
const BACKGROUND_STALE_SECS: i64 = 3 * 3600;
/// 后台 Bash 的上限短得多：它常是 dev server、`http.server` 这类常驻服务，永远不回报（做空审查回放：历史
/// 429 次后台启动里有跑了 149~1037 分钟的服务）。按 3 小时算，起一个预览服务就让 hook 失效 3 小时。
/// 构建、测试这类后台命令实测在 45 分钟内结束。
const BACKGROUND_BASH_STALE_SECS: i64 = 45 * 60;

/// 有没有已启动、还没回报的后台任务（后台子代理、Workflow、后台 Bash）。
///
/// 为什么要看：子代理在后台干活时，主 agent 多半没事可做，只能结束本轮等通知；Stop hook 照拦，agent 就
/// 回一句「等子代理完成」再停，被拦满 5 次。25 个任务里 lead 拦截约 394 次，有 300 次是这种空转（2026-11-12
/// 统计，任务 20261112-lead-optimize）。
///
/// 只按 JSON 结构认，不搜字串：Read/Grep 的输出里常引用这些协议文本，按 contains 判会被喂出幽灵任务
///（见 memory transcript-quote-poisoning）。
/// - 启动：user 行的 `toolUseResult`（子代理 `status: "async_launched"` + `agentId`，后台 Bash
///   `backgroundTaskId`）；Workflow 本机没有真实样例，不猜返回结构，只记它的 tool_use id。
/// - 回报：通知正文里的 `<task-id>` 或 `<tool-use-id>`，两个都认。通知有三种落盘形态：空闲时是
///   `origin.kind == "task-notification"` 的 user 行；会话正忙时是 queued_command 附件，外加一条入队记录
///   （2f8ca755 实测：只认 user 行时 25 个后台任务全都「从未回报」）。
/// - 主动收尾：TaskOutput/TaskStop 调用（取过结果就不再发通知，见 memory cc-taskoutput-eats-notification）。
///
/// 常驻服务（is_service）不算。要求了后台、返回结构认不出时按 tool_use id 等通知，偏向放行。
fn background_pending(tail: &str, now: i64) -> bool {
    struct Launch {
        task: Option<String>,
        tool_use: Option<String>,
        at: Option<i64>,
        ttl: i64,
    }
    let mut launched: Vec<Launch> = Vec::new();
    let mut resolved = std::collections::BTreeSet::new();
    let mut workflow_calls = std::collections::BTreeSet::new();
    // 要求后台跑的 Agent / Bash 调用：tool_use id → 是不是常驻服务
    let mut bg_calls: BTreeMap<String, bool> = BTreeMap::new();
    let resolve = |content: Option<&str>, resolved: &mut std::collections::BTreeSet<String>| {
        if let Some((task, tool_use)) = content.and_then(notified_ids) {
            resolved.extend(task.into_iter().chain(tool_use).map(str::to_owned));
        }
    };
    for line in tail.lines() {
        let Ok(o) = serde_json::from_str::<Value>(line) else { continue };
        match o.get("type").and_then(Value::as_str) {
            Some("queue-operation") if o.get("operation").and_then(Value::as_str) == Some("enqueue") => {
                resolve(o.get("content").and_then(Value::as_str), &mut resolved);
            }
            Some("attachment") if o.pointer("/attachment/type").and_then(Value::as_str) == Some("queued_command") => {
                resolve(o.pointer("/attachment/prompt").and_then(Value::as_str), &mut resolved);
            }
            Some("user") => {
                if o.pointer("/origin/kind").and_then(Value::as_str) == Some("task-notification") {
                    resolve(o.pointer("/message/content").and_then(Value::as_str), &mut resolved);
                    continue;
                }
                let at = o.get("timestamp").and_then(Value::as_str).and_then(parse_ts);
                let str_of = |v: Option<&Value>| v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
                let res = match o.pointer("/message/content") {
                    Some(Value::Array(arr)) => arr.iter().find(|x| x.get("type").and_then(Value::as_str) == Some("tool_result")),
                    _ => None,
                };
                let tool_use = str_of(res.and_then(|r| r.get("tool_use_id")));
                if res.and_then(|r| r.get("is_error")).and_then(Value::as_bool) == Some(true) {
                    continue; // 调用失败，什么也没启动
                }
                let r = o.get("toolUseResult");
                let service = tool_use.as_ref().and_then(|id| bg_calls.get(id)).copied().unwrap_or(false);
                if let Some(id) = r.filter(|r| r.get("status").and_then(Value::as_str) == Some("async_launched")).and_then(|r| str_of(r.get("agentId"))) {
                    launched.push(Launch { task: Some(id), tool_use, at, ttl: BACKGROUND_STALE_SECS });
                } else if let Some(id) = r.and_then(|r| str_of(r.get("resumedAgentId"))) {
                    // SendMessage 把已经回报过的子代理叫回来继续干（复验常这样起）：它之后的通知沿用同一个
                    // task-id，所以先把旧的回报记录去掉，重新算「在等」，下一条通知到了再清。只按行的先后
                    // 处理就对得上。漏了这一种时，等复验的那几轮被连拦 9 次（任务 20261122-lead-hook-slim）。
                    resolved.remove(&id);
                    launched.push(Launch { task: Some(id), tool_use, at, ttl: BACKGROUND_STALE_SECS });
                } else if let Some(id) = r.and_then(|r| str_of(r.get("backgroundTaskId"))) {
                    if !service {
                        launched.push(Launch { task: Some(id), tool_use, at, ttl: BACKGROUND_BASH_STALE_SECS });
                    }
                } else if let Some(id) = tool_use.filter(|id| workflow_calls.contains(id) || bg_calls.contains_key(id)) {
                    // Workflow，或者要求了后台、返回结构却认不出（CC 改版）：按 tool_use id 等通知。认不出时
                    // 算「在等」，与 SPEC「认不出就放行」一致（做空第 2 轮）。
                    if !service {
                        launched.push(Launch { task: None, tool_use: Some(id), at, ttl: BACKGROUND_STALE_SECS });
                    }
                }
            }
            Some("assistant") => {
                let Some(Value::Array(arr)) = o.pointer("/message/content") else { continue };
                for c in arr.iter().filter(|c| c.get("type").and_then(Value::as_str) == Some("tool_use")) {
                    match c.get("name").and_then(Value::as_str) {
                        Some("Workflow") => {
                            if let Some(id) = c.get("id").and_then(Value::as_str) {
                                workflow_calls.insert(id.to_owned());
                            }
                        }
                        Some(name @ ("Agent" | "Task" | "Bash" | "PowerShell"))
                            if c.pointer("/input/run_in_background").and_then(Value::as_bool) == Some(true) =>
                        {
                            if let Some(id) = c.get("id").and_then(Value::as_str) {
                                let cmd = c.pointer("/input/command").and_then(Value::as_str).unwrap_or("");
                                bg_calls.insert(id.to_owned(), name != "Agent" && name != "Task" && is_service(cmd));
                            }
                        }
                        Some("TaskOutput" | "TaskStop") => {
                            let input = c.get("input");
                            for key in ["task_id", "shell_id", "agentId", "id"] {
                                if let Some(id) = input.and_then(|i| i.get(key)).and_then(Value::as_str) {
                                    resolved.insert(id.to_owned());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    launched.iter().any(|l| {
        let done = [&l.task, &l.tool_use].into_iter().flatten().any(|id| resolved.contains(id));
        !done && l.at.is_none_or(|t| now - t < l.ttl)
    })
}

/// 后台命令是不是常驻服务（dev server、静态服务、watch）。服务永远不回报，agent 也不是在等它：算进
/// 「在等」的话，起一个预览服务 hook 就失效 45 分钟，而且没有通知会来唤醒 agent（做空第 2 轮：历史 412 次
/// 后台 Bash 里有 72 次是服务）。按词元判，`vitest` 不能被 `vite` 误伤。
fn is_service(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    let words: Vec<&str> = lower.split(|c: char| c.is_whitespace() || ";&|()".contains(c)).filter(|w| !w.is_empty()).collect();
    let pair = |a: &str, b: &str| words.windows(2).any(|w| w[0] == a && w[1] == b);
    words.iter().any(|w| matches!(*w, "serve" | "http.server" | "vite" | "preview" | "--watch" | "watch" | "live-server"))
        || ["tauri", "run", "pnpm", "yarn", "next", "astro", "bun"].iter().any(|a| pair(a, "dev"))
}

/// 通知正文 `<task-notification>\n<task-id>X</task-id>\n<tool-use-id>Y</tool-use-id>…` 里的 (X, Y)；
/// 必须以通知标签开头（行首锚定），两个都没有返回 None。
fn notified_ids(content: &str) -> Option<(Option<&str>, Option<&str>)> {
    let rest = content.trim_start().strip_prefix("<task-notification>")?;
    let tag = |name: &str| {
        let (open, close) = (format!("<{name}>"), format!("</{name}>"));
        let start = rest.find(&open)? + open.len();
        let len = rest[start..].find(&close)?;
        Some(rest[start..start + len].trim()).filter(|s| !s.is_empty())
    };
    // 中途通知不算回报：子代理自己又起了后台活、先停下时，CC 照发一条 <status>completed</status>，
    // 但 <note> 写明它还有后台工作在跑、之后同一个 task-id 会再通知。当成回报的话主 agent 只能空等，
    // Stop hook 却以为不用等了，连拦 5 次（2026-11-25 会话 2c223974：第三轮做空审查等它起的 PM 回放时
    // 出现，CC 2.1.331 实拍）。真正跑完那条的 note 是「…with no live background children…」，不受影响。
    if tag("note").is_some_and(|n| n.contains(INTERIM_NOTE)) {
        return None;
    }
    let ids = (tag("task-id"), tag("tool-use-id"));
    (ids.0.is_some() || ids.1.is_some()).then_some(ids)
}

/// 子代理中途通知 <note> 里的原文（CC 2.1.331）。
const INTERIM_NOTE: &str = "with background work of its own still running";

/// transcript 时间戳（`2026-11-12T04:58:10.006Z`）→ Unix 秒。只认 UTC 的 Z 结尾，别的格式返回 None
///（None 当作「刚启动」，偏向放行）。为一个字段不值得引 chrono。
fn parse_ts(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || !s.ends_with('Z') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    // Howard Hinnant 的 days_from_civil。
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + sec)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 返回（用户最近一条真正的输入，这之后 agent 发起的工具调用）。
fn this_turn(text: &str) -> (String, Vec<Value>) {
    let mut calls = Vec::new();
    for line in text.lines().rev() {
        let Ok(o) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let content = o.pointer("/message/content");
        let kind = o.get("type").and_then(Value::as_str);
        if kind == Some("assistant") {
            if let Some(Value::Array(arr)) = content {
                calls.extend(
                    arr.iter()
                        .filter(|x| x.get("type").and_then(Value::as_str) == Some("tool_use"))
                        .cloned(),
                );
            }
            continue;
        }
        if kind != Some("user") || o.get("isMeta").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let text = match content {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(arr)) => {
                if arr
                    .iter()
                    .any(|x| x.get("type").and_then(Value::as_str) == Some("tool_result"))
                {
                    continue;
                }
                arr.iter()
                    .filter(|x| x.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|x| x.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            _ => continue,
        };
        if !text.trim().is_empty() && !text.starts_with('<') {
            return (text, calls);
        }
    }
    (String::new(), calls)
}

fn wrote_task(calls: &[Value], task: &Path, cwd: Option<&str>) -> bool {
    // 不带前导 `/`：Bash 里常用相对路径 `.lead/<slug>/…`（真机实测漏拦过一次）。slug 带日期前缀，
    // 误撞别的目录的概率可以忽略。
    let key = format!(
        ".lead/{}/",
        task.file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default()
    );
    calls.iter().any(|c| {
        let input = c.get("input").cloned().unwrap_or(Value::Null);
        let Some(name) = c.get("name").and_then(Value::as_str) else {
            return false;
        };
        is_write(name, &input)
            // 任务名只在变量里的写法（`cd .lead && D=<slug> && cat > $D/…`）同认领一样认得出
            && (norm(&input).contains(&key)
                || ownership::touches(name, &input, cwd).iter().any(|t| t == task))
    })
}

/// 无主却已进入实施的任务（「孤儿」）：PostToolUse 时没认领上（老版本 reporter、hook 当时没装、
/// 认不出的命令形状）。面板对它们谁都不显示（见 visible_to），所以 Stop 时再按本轮 transcript 补一次认领：
/// 本轮的写入能证明是本会话写的，且恰好一个，才认领。
fn adopt_orphan(data: &Value, sid: &str, registry: &Path, evidence: Option<&TurnEvidence>) {
    let cwd = data.get("cwd").and_then(Value::as_str);
    let Some(dir) = cwd else { return };
    let orphans: Vec<PathBuf> = lead_dirs(Path::new(dir))
        .iter()
        .flat_map(|lead| ownership::tasks_in(lead))
        // 做完的不补：认领它没有用处，历史上没认领上的旧任务又多，每次 Stop 都去读 transcript 不划算
        .filter(|t| {
            let phase = phase_of(t);
            owner_of(t).is_empty() && phase != "done" && !early_phase(&phase)
        })
        .collect();
    if orphans.is_empty() {
        return; // 绝大多数 Stop 走这里：不读 transcript
    }
    let calls = match evidence {
        Some(evidence) => evidence.calls.clone(),
        None => this_turn(&transcript_tail(data.get("transcript_path").and_then(Value::as_str))).1,
    };
    let mut hit: Vec<PathBuf> = Vec::new();
    for c in &calls {
        let input = c.get("input").cloned().unwrap_or(Value::Null);
        let Some(name) = c.get("name").and_then(Value::as_str) else {
            continue;
        };
        for t in ownership::touches(name, &input, cwd) {
            if orphans.contains(&t) && !hit.contains(&t) {
                hit.push(t);
            }
        }
    }
    if let [task] = hit.as_slice() {
        record_owner(task, sid, registry);
    }
}

fn stop(data: &Value, registry: &Path) -> Option<String> {
    stop_inner(data, registry, None)
}

pub(crate) struct TurnEvidence {
    pub user_text: String,
    pub calls: Vec<Value>,
}

// 其他 CLI 的日志不是 Claude JSONL；适配器只能把原生 hook 已核实的事实交给共用规则。
pub(crate) fn stop_with_evidence(data: &Value, registry: &Path, evidence: &TurnEvidence) -> Output {
    std::panic::catch_unwind(|| Output {
        stdout: stop_inner(data, registry, Some(evidence)),
        ..Output::default()
    })
    .unwrap_or_default()
}

fn stop_inner(data: &Value, registry: &Path, evidence: Option<&TurnEvidence>) -> Option<String> {
    let sid = data.get("session_id").and_then(Value::as_str)?;
    if !sid.is_empty() {
        adopt_orphan(data, sid, registry, evidence);
    }
    let task = task_of_session(sid, registry)?; // 按会话找任务：不依赖工作目录
                                                // verify 也拦：做空之后修问题就在这个阶段，此前只拦 implement，修到一半停下没人管（审查 2026-11-09）。
    let phase = phase_of(&task);
    if !["implement", "verify"].contains(&phase.as_str()) {
        return None;
    }
    if read_gate(&task).is_some_and(|g| g.status != "consumed") {
        return None; // 在等 leader 拍板，停下是对的
    }
    let items = acceptance(&task)?;
    let fail: Vec<&Value> = failing(&items)
        .into_iter()
        .filter(|i| !needs_leader(i))
        .collect();
    let state_f = task.join(".stop-state.json");
    let mut state = load_map(&state_f);
    if fail.is_empty() {
        if state.remove(sid).is_some() {
            let _ = std::fs::write(&state_f, Value::Object(state).to_string());
        }
        return None;
    }
    // 回合证据：四家 Provider 由各自的 hook 载荷正规化后传入；claude 从 transcript 尾部解析。
    // tail 同时给后台任务判定用（claude 机制）；四家没有 claude 格式的 transcript，tail 为空、判为无后台任务。
    let tail = transcript_tail(data.get("transcript_path").and_then(Value::as_str));
    let (user_text, calls) = match evidence {
        Some(evidence) => (evidence.user_text.clone(), evidence.calls.clone()),
        None => this_turn(&tail),
    };
    if contains_stop_word(&user_text) {
        return None; // 用户明确叫停
    }
    if !wrote_task(&calls, &task, data.get("cwd").and_then(Value::as_str)) {
        return None; // 这一轮没在推进任务（用户插话、提问），不拦
    }
    if background_pending(&tail, now_secs()) {
        return None; // 在等后台子代理或后台命令回报，通知到了会自动唤醒，拦了只会空转
    }
    // stop_hook_active=true：同一轮被拦后再次停下；否则是新的一轮，重新计数。
    let same_turn = data.get("stop_hook_active").and_then(Value::as_bool) == Some(true);
    let prev = if same_turn {
        state
            .get(sid)
            .and_then(|s| s.get("blocks"))
            .and_then(Value::as_u64)
    } else {
        None
    };
    let blocks = prev.unwrap_or(0);
    if blocks >= MAX_BLOCKS {
        return None;
    }
    let blocks = blocks + 1;
    state.insert(sid.to_owned(), json!({"blocks": blocks}));
    let _ = std::fs::write(&state_f, Value::Object(state).to_string());
    let slug = task
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let list: Vec<String> = fail.iter().take(8).map(|i| item_line(i)).collect();
    // 只差实测的条目（blocked）：没向 leader 要过授权就催发关卡 D。不只在「剩下的全是 blocked」时催：
    // 起因那次正是混着几条没做完的，agent 打算等其余做完再攒批要授权，结果一直没发（某项目第三期
    // 面板停在 5/18；做空审查指出只在全是 blocked 时才催等于把攒批固化成默认节奏）。
    // 关卡 D 已经答过了（consumed）就不再叫它重发：按答复去实测，leader 没允许的走豁免。
    let waiting: Vec<String> = fail.iter().filter(|i| blocked(i).is_some()).map(|i| item_line(i)).collect();
    let d_answered = read_gate(&task).is_some_and(|g| g.kind == "D" && g.status == "consumed");
    let env_note = match (waiting.is_empty(), d_answered) {
        (true, _) => String::new(),
        (false, false) => format!(
            "\n其中 {} 条只差环境实测或授权（blocked）：{}。现在就按 lead skill 完成关卡 D 的初始化、草稿与发布，把这几条要的部署、真机或账号一次说清，确认关卡已发布后再结束本轮；不要等其余条目做完或做空回来再攒批发。",
            waiting.len(),
            waiting.join("；")
        ),
        (false, true) => format!(
            "\n其中 {} 条只差实测（blocked），关卡 D 已经答复：照答复去实测，通过后去掉 blocked 并勾上；leader 没允许的，发关卡 Q 问是否豁免，不要重发关卡 D。",
            waiting.len()
        ),
    };
    // 剩下的全是只差实测的：不用再说「继续推进下一条」，直接说该做什么。
    if waiting.len() == fail.len() {
        let reason = format!("[lead] 任务 {slug} 剩下 {} 条都只差环境实测或授权：\n{}{env_note}", fail.len(), list.join("\n"));
        return Some(json!({"decision": "block", "reason": reason}).to_string());
    }
    let reason = format!(
        "[lead] 任务 {slug} 还在{}阶段，有 {} 条验收未通过（本轮第 {blocks}/{MAX_BLOCKS} 次拦截）：\n{}\n继续推进下一条，并实际验证。在等后台子代理或后台命令回报：直接结束本轮，通知到了会唤醒你。某条做不到、要 leader 决定豁免，或者需要 leader 拍板、授权、亲手操作：现在就按 lead skill 完成关卡的初始化、草稿与发布（B 拍板单向门，D 授权或操作，Q 问豁免），确认关卡已发布后再结束本轮；不要用 AskUserQuestion，也不要自己加 waived 或 by:leader 来绕开拦截。确实卡住了：在 progress.md 写明原因，把 phase 改为 blocked。{env_note}",
        if phase == "verify" { "验证" } else { "实施" },
        fail.len(),
        list.join("\n")
    );
    Some(json!({"decision": "block", "reason": reason}).to_string())
}

// ---------------- 关卡（gate.json）与快照 ----------------

use meowo_protocol::ipc::{
    LeadCheckDto, LeadGateAnswerDto, LeadGateDto, LeadGateOptionDto, LeadGateQuestionDto, LeadOutputDto, LeadTaskDto,
};

/// A 确认规格 / B 拍板单向门 / C 看证据验收 / D 需要授权或亲手操作 / Q 访谈提问。
/// D、Q 是 2026-11-09 审查补的：「要不要开云主机」「请在面板里登录」只能 blocked 干等，手机上收不到卡片；
/// 访谈问题也只能在终端答。
const GATE_KINDS: [&str; 5] = ["A", "B", "C", "D", "Q"];

/// 固定选项的关卡（A、C、D）；B、Q 的选项由 agent 写。
fn fixed_choices(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        "A" => Some(&["confirm", "revise"]),
        "C" => Some(&["accept", "reject"]),
        "D" => Some(&["approve", "done", "deny"]),
        _ => None,
    }
}

pub fn read_gate(task: &Path) -> Option<LeadGateDto> {
    read_gate_checked(task).ok().flatten()
}

pub fn read_gate_checked(task: &Path) -> Result<Option<LeadGateDto>, String> {
    if publication::exists(task) {
        return publication::read(task);
    }
    match read_checked(&task.join("gate.json")) {
        Ok(raw) => {
            let gate = parse_gate(raw.trim_start_matches('\u{feff}')).ok_or("lead/gate_invalid")?;
            // 没有发布记录时，没有签收回执的 pending C 只可能是还没发布的草稿：旧路径永远不能接受它
            // （要回执），展示出来用户点「通过」只会被拒（2026-12-08 用户截图：草稿被当成「旧版验收卡」）。
            // 面板、终端回复、等待器、防休眠都经这里读，一处挡住。
            if is_unpublished_review(task, &gate)? { return Ok(None); }
            Ok(Some(gate))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) if error.to_string() == "lead/file_too_large" => Err("lead/file_too_large".into()),
        Err(_) => Err("lead/gate_unreadable".into()),
    }
}

/// 未初始化任务里、没有签收回执的 pending C：草稿，不是能作答的卡。
fn is_unpublished_review(task: &Path, gate: &LeadGateDto) -> Result<bool, String> {
    Ok(gate.kind == "C" && gate.status == "pending" && read_receipt(task, &gate.id)?.is_none())
}

/// 未初始化任务里那张还没发布的 C 草稿的 id（没有就 None）。按 id 找卡找不到时用它区分「草稿」与「卡没了」。
fn unpublished_review_id(task: &Path) -> Option<String> {
    if publication::exists(task) { return None; }
    let raw = read_checked(&task.join("gate.json")).ok()?;
    let gate = parse_gate(&raw)?;
    is_unpublished_review(task, &gate).ok()?.then_some(gate.id)
}

pub(crate) fn parse_gate(raw: &str) -> Option<LeadGateDto> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let (id, kind, status) = (s("id"), s("type"), s("status"));
    if id.is_empty()
        || !GATE_KINDS.contains(&kind.as_str())
        || !["pending", "answered", "consumed"].contains(&status.as_str())
    {
        return None;
    }
    let options = v
        .get("options")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|o| serde_json::from_value::<LeadGateOptionDto>(o.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let answer = v
        .get("answer")
        .and_then(|a| serde_json::from_value::<LeadGateAnswerDto>(a.clone()).ok());
    Some(LeadGateDto {
        id,
        kind,
        title: s("title"),
        summary: s("summary"),
        options,
        status,
        answer,
        review: v.get("review").and_then(|value| serde_json::from_value(value.clone()).ok()),
        version: Some(gate_version(&v)),
        questions: v
            .get("questions")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|q| serde_json::from_value::<LeadGateQuestionDto>(q.clone()).ok()).collect())
            .unwrap_or_default(),
    })
}

/// 多题关卡答复里固定的 choice。
pub const ANSWERS_CHOICE: &str = "answers";
/// 一道题自己写的答复上限（字符）。
const ANSWER_TEXT_LIMIT: usize = 2000;

/// 答复是否属于这张卡。卡片、终端回复、发布记录三条作答路径共用这一处（原先两处各写一遍）。
/// - A、C、D：固定选项；只有 C 驳回能带逐项意见，且只认冻结范围里的验收项。
/// - B、Q 有多道题：choice 为 `answers`，逐题的选项必须是那道题的，没写到的题即跳过，但至少答一题。
/// - B、Q 单题（旧卡）：选项 id；Q 另可选 other 只写意见。
pub(crate) fn answer_valid(gate: &LeadGateDto, answer: &LeadGateAnswerDto) -> bool {
    if !answer.check_notes.is_empty() {
        let Some(review) = gate.review.as_ref().filter(|_| gate.kind == "C" && answer.choice == "reject") else { return false };
        let mut seen = std::collections::HashSet::new();
        if !answer.check_notes.iter().all(|n| !n.note.trim().is_empty() && seen.insert(n.id.as_str()) && review.checks.iter().any(|c| c.id == n.id)) {
            return false;
        }
    }
    if !gate.questions.is_empty() {
        if answer.choice != ANSWERS_CHOICE || answer.answers.is_empty() { return false; }
        let mut seen = std::collections::HashSet::new();
        return answer.answers.iter().all(|a| {
            let Some(q) = gate.questions.iter().find(|q| q.id == a.question) else { return false };
            seen.insert(a.question.as_str())
                && (a.choice.is_empty() || q.options.iter().any(|o| o.id == a.choice))
                && (!a.choice.is_empty() || !a.text.trim().is_empty())
                && a.text.chars().count() <= ANSWER_TEXT_LIMIT
        });
    }
    if !answer.answers.is_empty() { return false; }
    match fixed_choices(&gate.kind) {
        Some(fixed) => fixed.contains(&answer.choice.as_str()),
        // Q 是访谈：开放式问题常常没有合适的选项，允许选 other 只写意见（意见必填）。agent 自己写了 id 为
        // other 的选项时，它就是普通选项（前端也不再追加「其他」）。
        None if gate.kind == "Q" && answer.choice == "other" && !gate.options.iter().any(|o| o.id == "other") => {
            !answer.note.trim().is_empty()
        }
        None => gate.options.iter().any(|o| o.id == answer.choice),
    }
}

/// 写给 agent 的答复正文：多题逐题列出（题目 → 答案），没答的写「跳过」；验收逐项意见逐条列出。
pub fn describe_answer(gate: &LeadGateDto, answer: &LeadGateAnswerDto) -> String {
    let mut out = if gate.questions.is_empty() {
        format!("选择 {}", answer.choice)
    } else {
        let lines: Vec<String> = gate.questions.iter().enumerate().map(|(i, q)| {
            let reply = answer.answers.iter().find(|a| a.question == q.id);
            let picked = reply.and_then(|a| q.options.iter().find(|o| o.id == a.choice));
            let text = reply.map(|a| a.text.trim()).filter(|t| !t.is_empty());
            let said = match (picked, text) {
                (Some(o), Some(t)) => format!("选 {}（{}），补充：{t}", o.id, o.label),
                (Some(o), None) => format!("选 {}（{}）", o.id, o.label),
                (None, Some(t)) => format!("自己写：{t}"),
                (None, None) => "跳过".to_owned(),
            };
            format!("第 {} 题「{}」（{}）→ {said}", i + 1, q.prompt, q.id)
        }).collect();
        format!("逐题作答：{}", lines.join("；"))
    };
    if !answer.check_notes.is_empty() {
        let notes: Vec<String> = answer.check_notes.iter().map(|n| format!("{}：{}", n.id, n.note.trim())).collect();
        out.push_str(&format!("；逐项意见：{}", notes.join("；")));
    }
    out
}

/// 带上任务目录与已发布版本，避免多个任务或重复投递时消费另一份决定。
pub fn answer_message(task: &Path, g: &LeadGateDto) -> String {
    let empty = LeadGateAnswerDto::default();
    let answer = g.answer.as_ref().unwrap_or(&empty);
    let choice = describe_answer(g, answer);
    let note = if answer.note.trim().is_empty() {
        String::new()
    } else {
        format!("，意见：{}", answer.note)
    };
    if publication::exists(task) {
        return format!(
            "[lead] leader 已在 Meowo 里回答关卡 {}（{}）：{choice}{note}。任务目录：{}。关卡 id：{}，版本：{}。按 Lead 技能的 reporter 命令先查询 status 核对这份已发布答复，把答复记进 decisions.md，再用 consume 指定同一任务、id 和版本确认接手，随后按答复继续。不要修改 gate.json 或发布状态文件来消费答复。",
            g.kind, g.title, task.display(), g.id, g.version.as_deref().unwrap_or("")
        );
    }
    format!(
        "[lead] leader 已在 Meowo 里回答关卡 {}（{}）：{choice}{note}。任务目录：{}。读这个目录里的 gate.json 确认，把答复记进 decisions.md，把 gate.json 的 status 改成 consumed，然后按答复继续。",
        g.kind,
        g.title,
        task.display()
    )
}

/// leader 作答：核对 gate id 与状态后原子写入 answered。同一答案重复提交视为成功
/// （手机断线重发）；关卡已换、已被消费或已用别的答案作答则报错（`模块/代码` 结构化 reason）。
fn lock_gate(task: &Path) -> Result<std::fs::File, String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(task.join(".gate-answer.lock"))
        .map_err(|e| e.to_string())?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err("lead/publication_busy".into()),
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn gate_version(value: &Value) -> String {
    let mut value = value.clone();
    if let Some(map) = value.as_object_mut() {
        map.remove("status");
        map.remove("answer");
    }
    value.to_string()
}

pub fn answer_gate(task: &Path, gate_id: &str, answer: &LeadGateAnswerDto) -> Result<(), String> {
    let version = read_gate(task).and_then(|gate| gate.version);
    answer_gate_checked(task, gate_id, answer, version.as_deref())
}

pub fn answer_gate_checked(task: &Path, gate_id: &str, answer: &LeadGateAnswerDto, version: Option<&str>) -> Result<(), String> {
    let _lock = lock_gate(task)?;
    if publication::exists(task) {
        return publication::answer(task, gate_id, version.ok_or("lead/review_reload")?, answer);
    }
    let path = task.join("gate.json");
    let raw = read(&path);
    let mut v: Value =
        serde_json::from_str(&raw).map_err(|_| "lead/gate_missing".to_owned())?;
    let g = parse_gate(&raw).ok_or("lead/gate_invalid")?;
    if g.id != gate_id {
        return Err("lead/gate_changed".into());
    }
    if version.is_some_and(|version| Some(version) != g.version.as_deref()) {
        return Err("lead/gate_changed".into());
    }
    let accepts_c = g.kind == "C" && answer.choice == "accept";
    let receipt = read_receipt(task, gate_id)?;
    if let Some(receipt) = &receipt {
        if gate_version(receipt) != gate_version(&v) {
            return Err("lead/gate_changed".into());
        }
        if receipt.get("answer") != Some(&serde_json::to_value(answer).map_err(|error| error.to_string())?) {
            return Err("lead/gate_closed".into());
        }
    }
    match g.status.as_str() {
        "pending" => {}
        "answered" if g.answer.as_ref() == Some(answer) => {
            if accepts_c && g.review.is_some() {
                mark_review_checks(task, &g)?;
            }
            return Ok(());
        }
        _ => return Err("lead/gate_closed".into()),
    }
    // 选项必须是这个关卡的：A 只有 confirm/revise，C 只有 accept/reject，B 是 agent 写的方案 id
    // （做空审查第二轮 L5）。
    if !answer_valid(&g, answer) {
        return Err("lead/gate_bad_choice".into());
    }
    // 没有回执的 pending C 是还没发布的草稿（读关卡时已藏起来），不是旧卡：通过、驳回都不收，
    // 单独报，卡片据此重读（做空审查第 2 轮 L2：原先只拦通过，驳回会写进用户看不见的草稿）。
    if g.kind == "C" && receipt.is_none() { return Err("lead/gate_unpublished".into()); }
    if accepts_c {
        if version.is_none() {
            return Err("lead/review_reload".into());
        }
        let review = g.review.as_ref().ok_or("lead/review_reissue")?;
        if review.revision.trim().is_empty() {
            return Err("lead/review_changed".into());
        }
    }
    v["status"] = json!("answered");
    v["answer"] = serde_json::to_value(answer).map_err(|e| e.to_string())?;
    if read(&path) != raw {
        return Err("lead/gate_changed".into());
    }
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    if accepts_c && read_receipt(task, gate_id)?.is_none() {
        meowo_agent::fsutil::write_atomic(&receipt_path(task, gate_id), &text).map_err(|error| error.to_string())?;
    }
    if accepts_c {
        mark_review_checks(task, &g)?;
    }
    if read(&path) != raw { return Err("lead/gate_changed".into()); }
    meowo_agent::fsutil::write_atomic(&path, &text).map_err(|e| e.to_string())?;
    Ok(())
}

fn receipt_path(task: &Path, id: &str) -> PathBuf {
    let hash = id.bytes().fold(0xcbf29ce484222325u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3));
    task.join("receipts").join(format!("{hash:016x}.json"))
}

fn read_receipt(task: &Path, id: &str) -> Result<Option<Value>, String> {
    let path = receipt_path(task, id);
    match read_checked(&path) {
        Ok(raw) => {
            let value: Value = serde_json::from_str(&raw).map_err(|_| "lead/receipt_invalid")?;
            if value.get("id").and_then(Value::as_str) != Some(id) {
                return Err("lead/receipt_invalid".into());
            }
            Ok(Some(value))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

pub fn recover_review(task: &Path) -> Result<(), String> {
    let _lock = lock_gate(task)?;
    if publication::exists(task) {
        return publication::read(task).map(|_| ());
    }
    recover_legacy_review_locked(task)
}

fn recover_legacy_review_locked(task: &Path) -> Result<(), String> {
    let path = task.join("gate.json");
    let raw = read(&path);
    let gate = parse_gate(&raw).ok_or("lead/gate_invalid")?;
    let Some(receipt) = read_receipt(task, &gate.id)? else { return Ok(()); };
    if gate.version.as_deref() != Some(gate_version(&receipt).as_str()) {
        return Err("lead/gate_changed".into());
    }
    let signed = parse_gate(&receipt.to_string()).ok_or("lead/receipt_invalid")?;
    if signed.kind != "C" || signed.answer.as_ref().is_none_or(|answer| answer.choice != "accept") || signed.review.is_none() {
        return Err("lead/receipt_invalid".into());
    }
    if gate.status != "pending" && gate.answer != signed.answer {
        return Err("lead/gate_closed".into());
    }
    mark_review_checks(task, &signed)?;
    if gate.status == "pending" {
        if read(&path) != raw { return Err("lead/gate_changed".into()); }
        meowo_agent::fsutil::write_atomic(&path, &receipt.to_string()).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn review_checks(task: &Path) -> Result<Vec<LeadCheckDto>, String> {
    let raw = read_checked(&task.join("acceptance.json")).map_err(|error| {
        if error.to_string() == "lead/file_too_large" { "lead/file_too_large" } else { "lead/acceptance_invalid" }
    })?;
    review_checks_raw(&raw)
}

fn review_checks_raw(raw: &str) -> Result<Vec<LeadCheckDto>, String> {
    let items: Vec<Value> = serde_json::from_str(raw).map_err(|_| "lead/acceptance_invalid")?;
    let mut ids = std::collections::HashSet::new();
    items.iter().map(|item| {
        let id = item.get("id").map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).unwrap_or_default();
        let check = item.get("check").and_then(Value::as_str).unwrap_or("").to_owned();
        if id.trim().is_empty() || check.trim().is_empty() || !ids.insert(id.clone()) {
            return Err("lead/acceptance_invalid".into());
        }
        Ok(LeadCheckDto { id, check, passes: item.get("passes") == Some(&Value::Bool(true)), waived: waived(item).map(str::to_owned), leader: needs_leader(item), blocked: blocked(item).map(str::to_owned), evidence: item.get("evidence").filter(|value| !value.is_null()).map(|value| serde_json::from_value(value.clone()).map_err(|_| "lead/acceptance_invalid")).transpose()? })
    }).collect()
}

/// 验收清单哪里不合格式，写成给 agent 看的一句话（指到第几条、哪个字段、解析器原话）；合格返回 None。
/// 面板对坏清单只能整份拒绝，用户看到的是「格式有误」，还得自己去找 agent 转述（2026-12-10 用户截图：
/// 一条 evidence 写成了字符串，整份清单作废、关卡发不出去）。写入当下就把具体问题告诉 agent，让它自己改。
fn acceptance_problem(raw: &str) -> Option<String> {
    let items: Vec<Value> = match serde_json::from_str::<Value>(raw) {
        Err(error) => return Some(format!("不是合法的 JSON（{error}）")),
        Ok(Value::Array(items)) => items,
        Ok(_) => return Some("顶层必须是数组".into()),
    };
    let mut ids = std::collections::HashSet::new();
    for (index, item) in items.iter().enumerate() {
        let n = index + 1;
        let id = item.get("id").map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).unwrap_or_default();
        if id.trim().is_empty() {
            return Some(format!("第 {n} 条缺少 id"));
        }
        if !ids.insert(id.clone()) {
            return Some(format!("第 {n} 条的 id {id} 和前面重复"));
        }
        if item.get("check").and_then(Value::as_str).is_none_or(|check| check.trim().is_empty()) {
            return Some(format!("第 {n} 条（id {id}）缺少 check 文字"));
        }
        if let Some(evidence) = item.get("evidence").filter(|value| !value.is_null()) {
            if let Err(error) = serde_json::from_value::<Vec<meowo_protocol::ipc::LeadEvidenceDto>>(evidence.clone()) {
                return Some(format!(
                    "第 {n} 条（id {id}）的 evidence 必须是对象数组，每个对象只含 command、result、revision、reference、limitations 五个字符串字段（解析器：{error}）"
                ));
            }
        }
    }
    None
}

/// 任务里的验收清单坏了时给 agent 的提示；清单还没建（刚开任务）或合格时返回 None。
fn acceptance_hint(task: &Path) -> Option<String> {
    let path = task.join("acceptance.json");
    let raw = match read_checked(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) if error.to_string() == "lead/file_too_large" => {
            return Some(format!("[lead] {} 超过 4MiB 读取上限，Lead 面板读不了，也发不出验收。请精简内嵌内容，长输出改放文件、在 evidence 的 reference 里写路径。", path.display()));
        }
        Err(error) => return Some(format!("[lead] {} 读不出来（{error}），Lead 面板显示不了验收清单。请检查文件编码（要 UTF-8）。", path.display())),
    };
    let problem = acceptance_problem(&raw)?;
    Some(format!("[lead] {} 格式不对：{problem}。Lead 面板只能整份拒绝，用户看到「验收清单格式有误」、验收发不出去。请现在改好这一处，别的条目不要动。", path.display()))
}

/// 先保存答复，再按冻结范围签署；重试只补原条目，不能把新条目算进旧决定。
fn mark_review_checks(task: &Path, gate: &LeadGateDto) -> Result<(), String> {
    let review = gate.review.as_ref().ok_or("lead/review_reissue")?;
    let path = task.join("acceptance.json");
    let raw = read(&path);
    let current = review_checks_raw(&raw)?;
    let mut items: Vec<Value> = serde_json::from_str(&raw).map_err(|_| "lead/acceptance_invalid")?;
    let mut changed = false;
    for bound in review.checks.iter().filter(|check| check.leader && check.waived.is_none() && !check.passes) {
        let at = current.iter().position(|check| check.id == bound.id).ok_or("lead/review_changed")?;
        let check = &current[at];
        if check.check != bound.check || check.leader != bound.leader || check.waived != bound.waived || check.evidence != bound.evidence || check.blocked != bound.blocked {
            return Err("lead/review_changed".into());
        }
        if !check.passes {
            items[at]["passes"] = json!(true);
            items[at]["verified_by"] = json!("leader");
            items[at]["verified_gate"] = json!(gate.id);
            items[at]["verified_revision"] = json!(review.revision);
            changed = true;
        }
    }
    if changed {
        if read(&path) != raw {
            return Err("lead/review_changed".into());
        }
        meowo_agent::fsutil::write_atomic(&path, &serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 会话 cwd 所在项目的任务快照；没有任务返回 None。只读 `.lead` 下约定的文件。
pub fn snapshot(cwd: &str) -> Option<LeadTaskDto> {
    snapshot_inner(cwd, None, true)
}

/// 任务归属的会话（`.owner` 里的 cc_session_id）；还没认领为空串。
pub(crate) fn owner_of(task: &Path) -> String {
    read(&task.join(".owner")).trim().to_owned()
}

/// 还在访谈、写规格、出设计（或还没写 phase）：任务刚起头，主人可能还没写到能被认领的文件。
pub(crate) fn early_phase(phase: &str) -> bool {
    matches!(phase, "" | "interview" | "spec" | "design")
}

/// 这个任务给 session 看吗：认领了只给认领它的会话；没认领的，只在起头阶段（early_phase）给项目里所有会话看。
/// 面板缺少历史会话 id 时也只能看未认领任务，不能把 None 当成全量授权。
///
/// 无主任务进入实施及之后（implement / verify / blocked / done）就谁都不给看（用户实拍 2026-11-18：worktree
/// 会话的面板显示了另一个会话已在实施的任务）。到这一步还没主，说明认领漏了——这时给所有人看，必然串到
/// 无关会话；而真正的主人一写任务文件就会认领（PostToolUse），最迟本轮结束时由 Stop 按 transcript 补认领
/// （adopt_orphan），所以它看不到的窗口最多一轮。没选「只给同一工作目录 / 非 worktree 的会话看」：skill 规定
/// 任务目录放主检出，worktree 会话恰恰是常见的主人，而同目录的两个会话照样会串（2026-11-09 第一次反馈就是）。
fn visible_to(task: &Path, session: Option<&str>) -> bool {
    let owner = owner_of(task);
    if owner.is_empty() {
        return early_phase(&phase_of(task));
    }
    session == Some(owner.as_str())
}

/// 「接续摘要」节标题与字数上限；前端 leadNotesParse.ts 的 LEAD_RESUME_HEADING / LEAD_RESUME_LIMIT 要一起改。
const RESUME_HEADING: &str = "接续摘要";
const RESUME_LIMIT: usize = 1500;

/// progress.md 开头读到的文本里，标题以「接续摘要」开头的那一节：从标题下一行截到下一个同级或更高级的
/// 标题为止（摘要里自己的小标题不截断），代码块里的 `#` 不算标题。没有这一节或正文为空时 None。
fn resume_summary(head: &str) -> Option<String> {
    // `## 标题` → (级数, 标题文字)；`#` 后面必须跟空白，`#tag` 不算。
    fn heading(line: &str) -> Option<(usize, &str)> {
        let level = line.bytes().take_while(|b| *b == b'#').count();
        let rest = &line[level..];
        ((1..=6).contains(&level) && rest.starts_with([' ', '\t'])).then(|| (level, rest.trim()))
    }
    let mut fenced = false;
    let mut found: Option<usize> = None;
    let mut body = Vec::new();
    for line in head.lines() {
        let trimmed = line.trim_start();
        let fence = trimmed.starts_with("```") || trimmed.starts_with("~~~");
        let title = if fenced || fence { None } else { heading(line) };
        if fence {
            fenced = !fenced;
        }
        match (found, title) {
            (None, Some((level, text))) if text.starts_with(RESUME_HEADING) => found = Some(level),
            (Some(own), Some((level, _))) if level <= own => break,
            (Some(_), _) => body.push(line),
            (None, _) => {}
        }
    }
    found?;
    let text = body.join("\n").trim().to_owned();
    (!text.is_empty()).then(|| truncate(&text, RESUME_LIMIT))
}

/// 同 snapshot，但只给任务归属的会话看（用户反馈 2026-11-09：同一项目的另一个会话里也冒出了别的会话的
/// Lead 入口和关卡卡片）。没认领的任务（还在访谈、写规格）照旧给项目里所有会话看。
pub fn snapshot_for(cwd: &str, session: Option<&str>) -> Option<LeadTaskDto> {
    snapshot_inner(cwd, session, false)
}

fn snapshot_inner(cwd: &str, session: Option<&str>, unfiltered: bool) -> Option<LeadTaskDto> {
    let primary = session
        .and_then(|sid| own_task(cwd, sid))
        .or_else(|| find_task(Some(cwd)).filter(|task| unfiltered || visible_to(task, session)))?;
    let mut snapshot = task_snapshot(cwd, &primary)?;
    if snapshot.gate.is_some() {
        return Some(snapshot);
    }
    // 未认领的早期任务也可能有挂起关卡。会话面板必须连同关卡自己的标题、清单、进度一起展示。
    for (task, gate) in project_gates(cwd) {
        if task == primary || gate.status != "pending" {
            continue;
        }
        if unfiltered {
            // 无会话过滤的项目概览仍以 active 为主，沿用跨任务提示。
            snapshot.gate = Some(gate);
            break;
        }
        if visible_to(&task, session) {
            return task_snapshot(cwd, &task);
        }
    }
    Some(snapshot)
}

fn task_snapshot(cwd: &str, task: &Path) -> Option<LeadTaskDto> {
    let mut issues = Vec::new();
    let mut checks = review_checks(task).unwrap_or_else(|reason| {
        issues.push(reason);
        Vec::new()
    });
    let gate = match publication::view(task, checks.clone()) {
        Ok(Some(view)) => {
            checks = view.checks;
            view.gate
        }
        Ok(None) => read_gate_checked(task).unwrap_or_else(|reason| {
            issues.push(reason);
            None
        }),
        Err(reason) => {
            for check in checks.iter_mut().filter(|check| check.leader) { check.passes = false; }
            issues.push(reason);
            None
        }
    };
    let outputs = read_outputs(task).unwrap_or_else(|reason| {
        issues.push(reason);
        Vec::new()
    });
    issues.extend(reviews::inspect(task, false).issues);
    if let Some(conflict) = status_conflict(task) { issues.push(conflict.into()); }
    Some(LeadTaskDto {
        outputs,
        delivery: None,
        issues: (!issues.is_empty()).then_some(issues),
        legacy_kept: migrate::kept_dirs(Path::new(cwd)).first().map(|d| d.display().to_string()),
        slug: task.file_name()?.to_string_lossy().into_owned(),
        phase: phase_of(task),
        spec: truncate(&read_text(&task.join("SPEC.md"), false), 12000),
        checks,
        decisions: tail(&read_text(&task.join("decisions.md"), true), 6000),
        progress: tail(&read_text(&task.join("progress.md"), true), 6000),
        resume_summary: resume_summary(&read_text(&task.join("progress.md"), false)),
        gate: gate.filter(|g| g.status != "consumed"),
    })
}

/// phase 写成 done，但还有没走完的关卡（待答、已答未接手）或未通过且未豁免的验收项：状态互相矛盾。
/// 面板据此不把任务显示成完成，status 也把它报给 agent（照 Orca 的「有未完成的工作就不能关」，stablyai/orca#56254）。
pub(crate) fn status_conflict(task: &Path) -> Option<&'static str> {
    if phase_of(task) != "done" { return None; }
    let open_gate = match publication::view(task, Vec::new()) {
        Ok(Some(view)) => view.gate.is_some_and(|gate| gate.status != "consumed"),
        Ok(None) => read_gate(task).is_some_and(|gate| gate.status != "consumed"),
        Err(_) => false,
    };
    let failing = review_checks(task).is_ok_and(|checks| checks.iter().any(|check| !check.passes && check.waived.is_none()));
    (open_gate || failing).then_some("lead/status_conflict")
}

const OUTPUT_KINDS: [&str; 4] = ["pr", "url", "file", "image"];
const MAX_OUTPUTS: usize = 20;

/// 任务目录的 outputs.json：agent 写的成果清单（PR、链接、文件、截图），面板做成可点的胶囊。
/// 没有文件为空；写坏了报 `lead/outputs_invalid`，其余内容照常显示。
fn read_outputs(task: &Path) -> Result<Vec<LeadOutputDto>, String> {
    let raw = match read_checked(&task.join("outputs.json")) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("lead/outputs_invalid".into()),
    };
    let outputs: Vec<LeadOutputDto> = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| "lead/outputs_invalid")?;
    if outputs.len() > MAX_OUTPUTS
        || outputs.iter().any(|o| !OUTPUT_KINDS.contains(&o.kind.as_str()) || o.label.trim().is_empty() || o.target.trim().is_empty()) {
        return Err("lead/outputs_invalid".into());
    }
    Ok(outputs)
}

/// 会话 cwd 所在项目的当前任务目录（`.lead/active` 指向的那个）。
pub fn task_dir(cwd: &str) -> Option<PathBuf> {
    find_task(Some(cwd))
}

/// 项目里**所有**任务目录下的关卡（不只 active）：新开一个任务会改写 active，但旧任务挂着的
/// 关卡还在等 leader，不能因此从卡片、看板、防休眠里消失（做空审查 M4）。
pub fn project_gates(cwd: &str) -> Vec<(PathBuf, LeadGateDto)> {
    let mut out: Vec<(PathBuf, LeadGateDto)> = lead_dirs(Path::new(cwd))
        .iter()
        .filter_map(|lead| std::fs::read_dir(lead).ok())
        .flat_map(|entries| entries.flatten())
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| slug_ok(&n.to_string_lossy())))
        .filter_map(|t| read_gate(&t).map(|g| (t, g)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// 只有坏文件里能明确读出另一个 id 才与本次作答隔离。缺 id、同 id 或 JSON 截断时仍失败，
/// 不把可能属于旧卡的答复写进另一个任务（旧收据防重放约定）。
fn invalid_gate_has_different_id(task: &Path, gate_id: &str) -> bool {
    read_checked(&task.join("gate.json")).ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| value.get("id").and_then(Value::as_str).map(str::to_owned))
        .is_some_and(|id| id != gate_id)
}

pub fn task_of_gate_checked(cwd: &str, gate_id: &str) -> Result<PathBuf, String> {
    let mut found = None;
    let mut visited = std::collections::HashSet::new();
    let mut skipped_invalid = false;
    // 对着还没发布的 C 草稿作答（卡片来自旧快照）：报未发布，不报「卡没了」（做空审查 P3）。
    let mut unpublished = false;
    for lead in lead_dirs(Path::new(cwd)) {
        let entries = match std::fs::read_dir(lead) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("lead/gate_unreadable".into()),
        };
        for entry in entries {
            let path = entry.map_err(|_| "lead/gate_unreadable")?.path();
            if !path.is_dir() || !path.file_name().is_some_and(|name| slug_ok(&name.to_string_lossy())) { continue; }
            let path = path.canonicalize().map_err(|_| "lead/gate_unreadable")?;
            if !visited.insert(path.clone()) { continue; }
            let matches = if publication::exists(&path) {
                publication::contains_gate_id(&path, gate_id)?
            } else {
                match read_gate_checked(&path) {
                    Ok(None) if unpublished_review_id(&path).as_deref() == Some(gate_id) => {
                        unpublished = true;
                        false
                    }
                    Ok(gate) => gate.is_some_and(|gate| gate.id == gate_id),
                    Err(reason) if reason == "lead/gate_invalid" && invalid_gate_has_different_id(&path, gate_id) => {
                        skipped_invalid = true;
                        false
                    }
                    Err(reason) => return Err(reason),
                }
            };
            if matches {
                if found.is_some() { return Err("lead/gate_ambiguous".into()); }
                found = Some(path);
            }
        }
    }
    found.ok_or_else(|| if unpublished { "lead/gate_unpublished".into() } else if skipped_invalid { "lead/gate_invalid".into() } else { "lead/gate_missing".into() })
}

/// 按关卡 id 找它所在的任务目录（只读展示）。
pub fn task_of_gate(cwd: &str, gate_id: &str) -> Option<PathBuf> {
    project_gates(cwd)
        .into_iter()
        .find(|(_, g)| g.id == gate_id)
        .map(|(t, _)| t)
}

// ---------------- wait（asyncRewake 后台 hook） ----------------

/// 关卡文件连续读不到 / 读不出时，至少要持续这么久才认定它真没了（见 [`wait`] 的轮询段）。
const GATE_READ_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// 后台等待关卡答复（Stop / SessionStart 上的 asyncRewake hook）。
/// - 关卡已作答：立刻以退出码 2 结束，stderr 是答复 → 模型被唤醒（会话恢复后也走这里）。
/// - 关卡挂起：每 `poll` 看一次，直到作答（退出码 2）、被消费/撤掉/换了关卡（0）、
///   claude 进程没了（0）或超过 `max`（0）。
/// - 只唤醒关卡的归属会话：做空审查复现过，按工作目录兜底时，同项目里任何会话停下都会被唤醒，
///   无关会话会去执行别人任务的单向门决定。
/// - 等待者「后来者接管」：`.waiter` 记最新等待者的 `pid:关卡id`，旧等待者看到被换掉就自己退出。
///   不能靠「父进程还活着」判断：Windows 上 hook 的父进程是 bash 存根而不是 claude，claude 退出后
///   旧等待者会一直活着，挡住恢复后的新会话（做空审查复现过）。
pub fn wait(
    data: &Value,
    registry: &Path,
    poll: std::time::Duration,
    max: std::time::Duration,
) -> Output {
    let sid = data.get("session_id").and_then(Value::as_str).unwrap_or("");
    // 与 SessionStart 注入的同一个任务（登记表可能指着已做完的另一个任务，只看它就等错关卡）。
    let cwd = data.get("cwd").and_then(Value::as_str);
    let Some(task) = claimed_task(cwd, sid, registry) else {
        return Output::default();
    };
    let read_error = |reason: String| Output { stderr: Some(format!("[lead] 无法读取关卡，等待器已退出：{reason}")), ..Output::default() };
    let first = match read_gate_checked(&task) {
        Ok(Some(gate)) => gate,
        Ok(None) => return Output::default(),
        Err(reason) => return read_error(reason),
    };
    // 每个关卡的答复只唤醒一次（`.delivered` 记关卡 id）。真机实测踩过：agent 醒来后没把关卡标成
    // consumed，下一次 Stop 的 wait 又看到 answered，再唤醒一次——agent 若一直不消费就成了死循环。
    // 例外是 SessionStart：那是新起的进程（例如崩溃后恢复），之前的唤醒可能没被处理完，再送一次。
    let delivered = task.join(".delivered");
    let on_start = data.get("hook_event_name").and_then(Value::as_str) == Some("SessionStart");
    let wake = |g: &LeadGateDto| {
        let _ = std::fs::write(&delivered, &g.id);
        Output {
            stderr: Some(answer_message(&task, g)),
            exit: 2,
            ..Output::default()
        }
    };
    match first.status.as_str() {
        // 终端答的、hook 还没送达：leader 在 agent 忙时打的字会排队，回合结束后才触发 hook。进下面的循环
        // 给它留 TERMINAL_GRACE，不抢着唤醒第二次。
        "answered" if !on_start && read(&delivered).trim() != first.id && read(&task.join(TERMINAL_MARK)).trim() == first.id => {}
        "answered" if on_start || read(&delivered).trim() != first.id => return wake(&first),
        "pending" => {}
        _ => return Output::default(),
    }
    let me = std::process::id();
    let waiter = task.join(".waiter");
    let mine = format!("{me}:{}", first.id);
    let _ = std::fs::write(&waiter, &mine); // 接管：之前的等待者下一轮看到不是自己就退出
    let start = std::time::Instant::now();
    // 关卡文件读不到（被删后重写、rename 的空窗）或读出半截（写工具先截断再写入）都算「暂时」：
    // 连续 5 次且持续 ≥ GATE_READ_GRACE 才放弃。只数次数不看时长不行——轮询很短时 5 次只有
    // 几十毫秒，CI 机器一卡就越界（Windows / macOS CI 实测）；读出半截就立刻退出更会让 leader 的
    // 答复没人接（lead_waiter 同类问题，2026-11-20 一并修）。
    let mut misses = 0;
    let mut first_miss: Option<std::time::Instant> = None;
    let mut terminal_seen: Option<std::time::Instant> = None;
    let out = loop {
        std::thread::sleep(poll);
        if read(&waiter).trim() != mine || start.elapsed() > max {
            break Output::default(); // 被新等待者接管，或超时
        }
        let missing = match read_gate_checked(&task) {
            Err(reason) => Some(read_error(reason)),
            // leader 在终端里回复的（typed_input → answer_typed_line）：hook 已把答复随那句话交给 agent、
            // 记了 `.delivered`，不再唤醒第二次。hook 还没来得及（或这个会话没装上 prompt hook）时，
            // 等 TERMINAL_GRACE 再唤醒，保证答复总有人送到。
            Ok(Some(g)) if g.id == first.id && g.version == first.version && g.status == "answered" && read(&delivered).trim() == g.id => {
                break Output::default()
            }
            Ok(Some(g)) if g.id == first.id && g.version == first.version && g.status == "answered"
                && read(&task.join(TERMINAL_MARK)).trim() == g.id
                && terminal_seen.get_or_insert_with(std::time::Instant::now).elapsed() < TERMINAL_GRACE => None,
            Ok(Some(g)) if g.id == first.id && g.version == first.version && g.status == "answered" => break wake(&g),
            Ok(Some(g)) if g.id == first.id && g.version == first.version && g.status == "pending" => None,
            Ok(Some(_)) => break Output::default(),
            Ok(None) => Some(Output::default()),
        };
        match missing {
            None => {
                misses = 0;
                first_miss = None;
            }
            Some(give_up) => {
                misses += 1;
                let since = *first_miss.get_or_insert_with(std::time::Instant::now);
                if misses >= 5 && since.elapsed() >= GATE_READ_GRACE {
                    break give_up;
                }
            }
        }
    };
    if read(&waiter).trim() == mine {
        let _ = std::fs::remove_file(&waiter);
    }
    out
}

/// leader 在终端里的一句话对当前关卡意味着什么（reporter 判一遍决定要不要找 App；App 核对过输入后
/// 再从头判一遍才写，不信请求里带来的任何判定）。
enum Judged {
    Ignore,
    /// 不写答复，只把这句话告诉 agent。
    Say(String),
    Answer { task: PathBuf, gate: Box<LeadGateDto>, answer: LeadGateAnswerDto },
}

/// 只看这个会话自己发出的卡（[`publisher`] 的绑定表 `store`），不看任务目录里 agent 能改的 `.owner`
/// 和登记表：同项目另一个 agent 改 `.owner`、改登记表，都曾让 leader 的终端答复落到别人的卡上
/// （redteam-3 P2b、redteam-6 P1）。leader 2026-12-05 定：一个会话的卡只盯着这个会话。
fn judge_terminal_reply(sid: &str, text: &str, store: &Path) -> Judged {
    if sid.is_empty() || text.trim().is_empty() {
        return Judged::Ignore;
    }
    let cards = publisher::bound(sid, store);
    let only = |status: &str| -> Option<(PathBuf, LeadGateDto)> {
        match cards.iter().filter(|(_, g)| g.status == status).collect::<Vec<_>>().as_slice() {
            [one] => Some((*one).clone()),
            _ => None,
        }
    };
    // 本会话同时挂着两张以上（在两个任务上各发了一张）：分不清在答哪张，不记，leader 去卡片上答。
    let pending = cards.iter().filter(|(_, g)| g.status == "pending").count();
    let picked = match pending {
        0 => only("answered"),
        1 => only("pending"),
        _ => None,
    };
    let Some((task, gate)) = picked else {
        return Judged::Ignore;
    };
    let reply = reply::parse(&gate, text);
    if gate.status != "pending" {
        // 卡片上已答过、agent 还没 consume 时，leader 又在终端回一句像答复的话：不覆盖，但要说清，
        // 免得 agent 把这句当成新决定（SPEC T5）。consumed 之后就是普通聊天，不再提。
        let Some(earlier) = gate.answer.as_ref().filter(|_| gate.status == "answered") else {
            return Judged::Ignore;
        };
        return match reply {
            reply::Reply::None => Judged::Ignore,
            _ => Judged::Say(format!(
                "[lead] 关卡 {}（{}）已经答过（选 {}），leader 这句终端回复没有再记成答复，以已记下的为准。若 leader 想改主意，请他明说，由你发新卡；不要自己替 leader 作答。",
                gate.id, gate.title, earlier.choice
            )),
        };
    }
    match reply {
        reply::Reply::None => Judged::Ignore,
        reply::Reply::Unsure { label } => Judged::Say(format!(
            "[lead] leader 这句话开头像是在答关卡 {}（{}）的「{label}」，但后面的话让意思拿不准，所以没有记成答复，关卡仍在等。先按普通对话回应；如果 leader 是要「{label}」，请他单独回一句「{label}」（带意见写成「{label}：意见」），或在 Meowo 的关卡卡片上作答。不要自己替 leader 作答。",
            gate.id, gate.title
        )),
        reply::Reply::NeedsNote { label } => Judged::Say(format!(
            "[lead] leader 这句话像是要「{label}」关卡 {}（{}），但没写理由，所以没有记下答复，关卡仍在等。请提醒 leader 按「{label}：理由」再回复一次（例：{label}：第二张截图不对），或在 Meowo 的关卡卡片上作答。不要自己替 leader 作答。",
            gate.id, gate.title
        )),
        reply::Reply::Answer(answer) => Judged::Answer { task, gate: Box::new(gate), answer },
    }
}

/// App 在 leader 按回车时写下的答复，标记文件里是关卡 id（answer_typed_line）。
const TERMINAL_MARK: &str = ".terminal-answer";
/// 终端答复写入后，wait 等 hook 送达的时长。hook 在回车后几十到几百毫秒内到；超时就由 wait 照常送。
const TERMINAL_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// 选项在卡片上的说法：B、Q 给「第 N 项「名称」（id）」，A/C/D 的固定选项就是 id 本身。
/// 只回 id 时 agent 会和 leader 的原话「选 2」对不上而起疑（redteam-1 P3）。
fn choice_words(gate: &LeadGateDto, choice: &str) -> String {
    match gate.options.iter().position(|o| o.id == choice) {
        Some(i) => format!("第 {} 项「{}」（id {choice}）", i + 1, gate.options[i].label),
        None => choice.to_owned(),
    }
}

/// App 在 leader 经 Meowo 按下回车的那一刻调用（typed_input.rs）：这一行是对当时挂着的关卡的答复，
/// 就写答复，返回要告诉 agent 的话（随后由 UserPromptSubmit hook 取走）。不是答复返回 None。
///
/// 只在这里写：入口是 App 的按键流，agent 碰不到。hook 拿原话来核对的做法挡不住重放——
/// leader 早先说过的「允许」，agent 发卡后自己调 `lead prompt` 就能拿去用（redteam-2 P1）。
/// 按回车时判，也就答的是 leader 当时看到的那张卡，卡后来换了不会套到新卡上（redteam-2 P3）。
/// `store` 是发卡会话绑定表（[`publisher::path_beside`]），只答这个会话自己发出的卡。
pub fn answer_typed_line(sid: &str, line: &str, store: &Path) -> Option<String> {
    let Judged::Answer { task, gate, answer } = judge_terminal_reply(sid, line, store) else {
        return None;
    };
    let text = line;
    // 先标「终端答的」再写：wait 看到它会给 hook 留几秒送达（TERMINAL_GRACE），不抢着唤醒第二次。
    // `.delivered` 由 hook 真把话交给 agent 时才写——hook 没装上（会话在升级前开的）就由 wait 照常送。
    let marker = task.join(TERMINAL_MARK);
    let _ = std::fs::write(&marker, &gate.id);
    match answer_gate_checked(&task, &gate.id, &answer, gate.version.as_deref()) {
        Ok(()) => {
            let answered = read_gate(&task).unwrap_or(*gate);
            let words = choice_words(&answered, &answer.choice);
            // 终端里没有卡片，leader 只看得到 agent 转述的选项：让 agent 先原样复述记下了什么，记错了
            // leader 当场能发现（redteam-6 P2）。
            Some(format!(
                "{} 选的是{words}；leader 在终端里的原话：「{}」。回复 leader 的第一句先原样告诉他：「已记下关卡 {} 的答复：{words}」，再继续。",
                answer_message(&task, &answered).replacen("已在 Meowo 里回答", "刚在终端里回答", 1),
                text.trim(),
                answered.id
            ))
        }
        Err(reason) => {
            // 没写成：撤回标记，之后卡片作答时 wait 照常立刻唤醒。
            if read(&marker).trim() == gate.id {
                let _ = std::fs::remove_file(&marker);
            }
            Some(format!(
                "[lead] leader 在终端里回复了关卡 {}（{}），但没能记下：{reason}。关卡可能已在卡片上答过或已换成新卡。按 Lead 技能先用 reporter 的 status 查当前关卡再告诉 leader；不要自己改 gate.json 或替 leader 作答。",
                gate.id, choice_words(&gate, &answer.choice)
            ))
        }
    }
}

/// UserPromptSubmit：把 leader 在终端里答关卡的结果告诉 agent（lead/reply.rs）。
///
/// 这里**不写答复**：`lead prompt` 是普通命令，agent 在自己的 Bash 里也能喂一段 JSON 调它
/// （redteam-1 P2 实测伪造成功）。答复由 App 在 leader 按回车时写（[`answer_typed_line`]），
/// 这里只向 App 取回那句「已记下」；App 没记（不在、或是在 Meowo 外的终端里输入的），就本地判一遍，
/// 像答复的告诉 agent 没记下、请 leader 去卡片或在 Meowo 的终端里再答。
fn prompt(data: &Value, registry: &Path, submit: &dyn Fn(&hook_http::LeadReplyRequest) -> hook_http::LeadReplyOutcome) -> Option<String> {
    let text = data.get("prompt").and_then(Value::as_str)?;
    let sid = data.get("session_id").and_then(Value::as_str).unwrap_or("");
    let cwd = data.get("cwd").and_then(Value::as_str);
    let context = |text: String| json!({"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": text}}).to_string();
    if sid.is_empty() || text.trim().is_empty() {
        return None;
    }
    let store = publisher::path_beside(registry);
    let cards = publisher::bound(sid, &store);
    if cards.is_empty() {
        return unbound_reply(cwd, sid, text, registry).map(context);
    }
    // 先问 App：按回车那一刻 App 已经替 leader 记了答复的话，关卡此时已是 answered，本地再判会误报「已经答过」。
    {
        let db = crate::db_path().unwrap_or_else(|| registry.with_file_name("board.db"));
        let req = hook_http::LeadReplyRequest {
            session: sid.to_owned(),
            cwd: cwd.map(str::to_owned),
            prompt: text.to_owned(),
            db: db.to_string_lossy().into_owned(),
        };
        if let hook_http::LeadReplyOutcome::Done(hook_http::LeadReplyResponse { verified: true, context: Some(say) }) = submit(&req) {
            let Some((task, g)) = cards.into_iter().find(|(t, g)| read(&t.join(TERMINAL_MARK)).trim() == g.id) else {
                return Some(context(say));
            };
            // wait 已经等过宽限、先送到了（agent 正忙、这句排队太久）：不再说一遍「刚记下」，免得重复执行
            // （redteam-3 P3）。
            if read(&task.join(".delivered")).trim() == g.id {
                return Some(context(format!(
                    "[lead] leader 这句「{}」是对关卡 {} 的答复，已经记下并送达过你了，别重复执行；照之前收到的答复继续。",
                    text.trim(), g.id
                )));
            }
            // 话这就交给 agent 了：标已送达，挂着的 wait 看到后静默退出。
            let _ = std::fs::write(task.join(".delivered"), &g.id);
            return Some(context(say));
        }
    }
    match judge_terminal_reply(sid, text, &store) {
        Judged::Ignore => None,
        Judged::Say(say) => Some(context(say)),
        Judged::Answer { gate, answer, .. } => Some(context(format!(
            "[lead] leader 这句话像是在答关卡 {}（{}），但没有记下，关卡仍在等：终端答复只在 leader 于 Meowo 的终端、对话框或手机里按回车时由 Meowo 当场记下（Meowo 要开着）。这句不是这样来的，或输入时混进了别的按键。请 leader 在 Meowo 的关卡卡片上作答，或在 Meowo 的终端里单独再回一次。不要自己替 leader 作答。",
            gate.id, choice_words(&gate, &answer.choice)
        ))),
    }
}

/// 本会话名下没有绑上的卡，但它认领的任务上挂着一张、leader 这句话又像在答它（卡发卡时没绑上、
/// /clear 后会话 id 变了）：不记，只告诉 agent 没记下、请 leader 去卡片上答。此前什么都不说，
/// leader 回了等于白回，agent 也不知道（redteam-7 P2）。这里只出提示、不写答复，所以可以按登记表找任务。
fn unbound_reply(cwd: Option<&str>, sid: &str, text: &str, registry: &Path) -> Option<String> {
    let task = claimed_task(cwd, sid, registry)?;
    let gate = read_gate(&task).filter(|g| g.status == "pending")?;
    if matches!(reply::parse(&gate, text), reply::Reply::None) {
        return None;
    }
    Some(format!(
        "[lead] leader 这句话像是在答关卡 {}（{}），但没有记下，关卡仍在等：终端答复只认本会话自己发出、并已和本会话绑定的卡，这张没绑上（发卡时 `--task` 不是字面路径、卡是别的会话发的，或会话 id 变过）。请 leader 在 Meowo 的关卡卡片上作答；不要自己替 leader 作答。",
        gate.id, gate.title
    ))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod claim_tests;

/// 测试进程统一用一个临时数据根：任务的新位置按 `MEOWO_DB` 推，不隔离的话测试会往真实的
/// `~/.meowo/projects` 里建目录，还会读到本机正在用的 board.db。
#[cfg(test)]
pub(crate) fn test_data_root() -> &'static Path {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = strip_verbatim(tempfile::tempdir().unwrap().keep().canonicalize().unwrap());
        std::env::set_var("MEOWO_DB", dir.join("board.db"));
        dir
    })
}
