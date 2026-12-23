//! 协调线程的只读工具。Codex 的隔离线程没有自带的读文件工具，读文件原本要经命令行，
//! 而协调期间不放开命令，所以由宿主直接读，只给当前项目和它的 worktree。
//! 边界、链接和大小限制都在 `fsutil::confined`，这里只管参数和输出格式。

use super::*;
#[cfg(windows)]
use meowo_git::fsutil::confined;

const INVALID: &str = "delegation/invalid";
#[cfg(windows)]
const LINES: usize = 2000;
#[cfg(windows)]
const OUTPUT: usize = 60_000;

pub(super) const NAMES: [&str; 3] = ["read", "list", "search"];

pub(super) fn tools() -> [Value; 3] {
    let tool = |name: &str, about: &str, fields: Value, required: Value| {
        json!({"name":name,"description":about,"inputSchema":{"type":"object","properties":fields,"required":required,"additionalProperties":false}})
    };
    [
        tool(
            NAMES[0],
            "查看一个文件，用来核对成果。只能读当前项目和它的 worktree，worktree 里的文件用绝对路径。",
            json!({"path":{"type":"string"},"offset":{"type":"integer","description":"从第几行开始，默认 1"},
                "limit":{"type":"integer","description":"最多读几行，默认 2000"}}),
            json!(["path"]),
        ),
        tool(
            NAMES[1],
            "列出一个目录的内容。不填 path 时列当前项目。末尾是 / 的是目录，是 @ 的是链接，链接不能打开。",
            json!({"path":{"type":"string"}}),
            json!([]),
        ),
        tool(
            NAMES[2],
            "按文件名和内容搜索。不填 path 时搜当前项目，搜 worktree 时填它的绝对路径。",
            json!({"query":{"type":"string"},"path":{"type":"string"}}),
            json!(["query"]),
        ),
    ]
}

/// 组织下发的要求可以单独禁止读某些路径，Codex 只报有没有要求，不报这一项。
/// 所以有任何要求，或者读不到，都不提供查看。
pub(super) fn unmanaged(reply: Option<&Value>) -> bool {
    reply.and_then(|r| r.get("requirements")).is_some_and(Value::is_null)
}

#[cfg(windows)]
fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    match &args[key] {
        Value::Null => Ok(""),
        value => value.as_str().ok_or_else(|| INVALID.into()),
    }
}

#[cfg(windows)]
fn count(args: &Value, key: &str, default: usize) -> Result<usize, String> {
    match &args[key] {
        Value::Null => Ok(default),
        value => value
            .as_u64()
            .filter(|n| *n > 0)
            .map(|n| n as usize)
            .ok_or_else(|| INVALID.into()),
    }
}

#[cfg(windows)]
pub(super) fn run(cwd: &str, name: &str, args: &Value) -> Result<Value, String> {
    let path = text(args, "path")?;
    let known: &[&str] = match name {
        "read" => &["path", "offset", "limit"],
        "list" => &["path"],
        _ => &["path", "query"],
    };
    if !args.as_object().is_some_and(|f| f.keys().all(|k| known.contains(&k.as_str()))) {
        return Err(INVALID.into());
    }
    match name {
        "read" => {
            let (offset, limit) = (count(args, "offset", 1)?, count(args, "limit", LINES)?.min(LINES));
            let (text, mut cut) = confined::read(cwd, path)?;
            let mut out = String::new();
            for (i, line) in text.lines().enumerate().skip(offset - 1) {
                if i - (offset - 1) >= limit || out.len() + line.len() > OUTPUT {
                    cut = true;
                    break;
                }
                out.push_str(&format!("{}\t{line}\n", i + 1));
            }
            Ok(json!({"path":path,"text":out,"truncated":cut}))
        }
        "list" => {
            let (entries, cut) = confined::list(cwd, path)?;
            Ok(json!({"entries":entries,"truncated":cut}))
        }
        "search" => {
            let found = confined::search(cwd, path, text(args, "query")?)?;
            let lines: Vec<_> = found.lines.iter().map(|(path, line, text)| json!({"path":path,"line":line,"text":text})).collect();
            Ok(json!({"names":found.names,"lines":lines,"truncated":found.truncated}))
        }
        _ => Err(INVALID.into()),
    }
}

/// 协调线程只在 Windows 上提供。
#[cfg(not(windows))]
pub(super) fn run(_cwd: &str, _name: &str, _args: &Value) -> Result<Value, String> {
    Err(INVALID.into())
}

#[cfg(windows)]
#[test]
fn delegation_view_reads_the_project_and_its_worktrees_only() {
    let base = tempfile::tempdir().unwrap();
    let (main, tree) = (base.path().join("main"), base.path().join("tree"));
    let outside = base.path().join("secret.txt");
    std::fs::create_dir(&main).unwrap();
    std::fs::write(&outside, "secret").unwrap();
    std::fs::write(main.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git").current_dir(&main).args(args).output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "x"]);
    git(&["worktree", "add", "-q", tree.to_str().unwrap()]);
    std::fs::write(tree.join("b.txt"), "from worktree").unwrap();
    let cwd = main.to_str().unwrap();
    let page = run(cwd, "read", &json!({"path":"a.txt","offset":2,"limit":1})).unwrap();
    assert_eq!((page["text"].as_str(), page["truncated"].as_bool()), (Some("2\ttwo\n"), Some(true)));
    assert_eq!(run(cwd, "list", &json!({})).unwrap(), json!({"entries":[".git/","a.txt"],"truncated":false}));
    let other = tree.join("b.txt");
    assert!(run(cwd, "read", &json!({"path":other})).unwrap()["text"].as_str().unwrap().contains("worktree"));
    let hits = run(cwd, "search", &json!({"query":"from worktree","path":tree})).unwrap();
    assert!(hits.to_string().contains("b.txt"));
    for path in ["../secret.txt", outside.to_str().unwrap(), "\\\\host\\share\\x", "//host/share/x", "/\\host/share/x"] {
        assert!(run(cwd, "read", &json!({"path":path})).is_err(), "{path}");
        assert!(run(cwd, "search", &json!({"query":"secret","path":path})).is_err(), "{path}");
    }
    assert!(run(cwd, "read", &json!({"path":"a.txt","write":"x"})).is_err());
    assert!(run(cwd, "read", &json!({"path":"a.txt","offset":0})).is_err());
}

#[test]
fn delegation_view_stays_closed_on_managed_or_unknown_machines() {
    assert!(unmanaged(Some(&json!({"requirements":null}))));
    for reply in [json!({}), json!({"requirements":{}}), json!({"requirements":{"allowedSandboxModes":null}}), Value::Null] {
        assert!(!unmanaged(Some(&reply)), "{reply}");
    }
    assert!(!unmanaged(None));
}
