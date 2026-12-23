//! 协调线程的只读工具。Codex 的隔离线程没有自带的读文件工具，读文件原本要经命令行，
//! 而协调期间不放开命令，所以由宿主直接读，只给当前项目和它的 worktree。

use super::*;
use meowo_git::fsutil;
use tauri::async_runtime::block_on;

const INVALID: &str = "delegation/invalid";
const LINES: usize = 2000;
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
            "列出一个目录的内容。不填 path 时列当前项目。",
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

/// 找到包含这个路径的根目录。边界和符号链接由文件页同一套检查负责。
fn root(cwd: &str, path: &str) -> Result<String, String> {
    // 网络路径一解析就会向对方主机发起登录，不能由模型决定连哪台。
    if path.trim_start().replace('/', "\\").starts_with("\\\\") {
        return Err("只能查看当前项目和它的 worktree".into());
    }
    if fsutil::resolve_inside(cwd, path).is_ok() {
        return Ok(cwd.into());
    }
    if !std::path::Path::new(path).is_absolute() {
        return Err("路径不存在，或不在当前项目里".into());
    }
    meowo_git::git::related_roots(cwd)
        .into_iter()
        .find(|root| fsutil::resolve_inside(root, path).is_ok())
        .ok_or_else(|| "路径不存在，或不在当前项目和它的 worktree 里".into())
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    match &args[key] {
        Value::Null => Ok(""),
        value => value.as_str().ok_or_else(|| INVALID.into()),
    }
}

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
    let root = root(cwd, path)?;
    match name {
        "read" => {
            let (offset, limit) = (count(args, "offset", 1)?, count(args, "limit", LINES)?.min(LINES));
            let file = block_on(fsutil::read_file_text(root, path.into()))?;
            if file.binary {
                return Err("这是二进制文件，无法查看".into());
            }
            let mut out = String::new();
            let mut cut = file.truncated;
            for (i, line) in file.text.lines().enumerate().skip(offset - 1) {
                if i + 1 >= offset + limit || out.len() + line.len() > OUTPUT {
                    cut = true;
                    break;
                }
                out.push_str(&format!("{}\t{line}\n", i + 1));
            }
            Ok(json!({"path":path,"text":out,"truncated":cut}))
        }
        "list" => block_on(fsutil::list_dir_entries(root, path.into()))
            .map(|rows| json!(rows.iter().map(|r| if r.is_dir { format!("{}/", r.name) } else { r.name.clone() }).collect::<Vec<_>>())),
        "search" => {
            let query = text(args, "query")?;
            let dir = fsutil::resolve_inside(&root, path)?;
            let found = block_on(fsutil::search_project_files(fsutil::display_path(&dir), query.into()))?;
            Ok(json!(found))
        }
        _ => Err(INVALID.into()),
    }
}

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
    assert_eq!(run(cwd, "list", &json!({})).unwrap(), json!(["a.txt"]));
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
