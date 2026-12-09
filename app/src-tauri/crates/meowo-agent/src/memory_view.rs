//! 记忆视图（任务 20261209-memory-visibility）：把一个会话正在用的那份自动记忆读成列表和正文，
//! 给对话窗只读展示。哪个目录由宿主 `memory_scope::effective_dir` 判定，这里只管读。
//!
//! 记忆目录的样子（Claude 2.1.3xx 实拍）：`MEMORY.md` 是索引，每行 `- [标题](文件.md) — 一句话`；
//! 其余每个 `.md` 是一条记忆，frontmatter 里有 `name`、`description`、`metadata.type`。
//! 文件都是 Agent 自己写的，格式不保证：索引行指向丢失的文件、索引外的孤立文件、没有 frontmatter、
//! 非 UTF-8 都按「能显示多少显示多少」处理，一个坏文件不能让整个列表读不出来。

use serde::Serialize;
use std::path::Path;

/// 索引文件名。
const INDEX: &str = "MEMORY.md";
/// 列表上限：一个项目攒到几百条已经不正常，再多只会拖慢打开。
const MAX_ENTRIES: usize = 500;
/// 索引和单条正文最多读这么多字节。Claude 自己只把索引前 200 行左右放进上下文，正文也都很短。
const MAX_BYTES: u64 = 256 * 1024;
/// 列表上每条只需要 frontmatter，读开头一段就够。
const HEAD_BYTES: u64 = 4 * 1024;

/// 记忆的类别（Claude 的 `metadata.type`）。认不出的归到 Other，不丢条目。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub enum MemoryKind {
    User,
    Feedback,
    Project,
    Reference,
    Other,
}

/// 一条记忆。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct MemoryEntryDto {
    /// 记忆目录里的文件名（不含目录）。前端读正文、「在文件夹中显示」用。
    pub file: String,
    /// 索引里的标题；索引没写就取 frontmatter 的 name，再没有就用文件名。
    pub title: String,
    /// 索引里那一句；没有就取 frontmatter 的 description。
    pub description: Option<String>,
    pub kind: MemoryKind,
    /// 写在索引里。Agent 会话开始时读的是索引，不在索引里的文件它多半看不到。
    pub indexed: bool,
    /// 索引写了、文件却不在。
    pub missing: bool,
    /// 最后修改时间（毫秒）。文件不在时为 None。
    #[cfg_attr(test, ts(type = "number | null"))]
    pub modified_ms: Option<u64>,
}

/// 一个会话的记忆。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct MemoryListDto {
    /// 记忆目录的绝对路径。
    pub dir: String,
    /// 目录在不在。还没写过记忆的项目没有这个目录，前端显示空状态。
    pub exists: bool,
    /// 索引顺序在前，索引外的文件按名字排在后面。
    pub entries: Vec<MemoryEntryDto>,
    /// 超过上限被截断。
    pub truncated: bool,
}

/// 一条记忆的正文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[cfg_attr(test, ts(export, export_to = "../../../../src/generated/contracts/"))]
#[serde(rename_all = "camelCase")]
pub struct MemoryBodyDto {
    pub file: String,
    /// 去掉 frontmatter 后的 markdown 正文（非 UTF-8 按有损解码）。
    pub text: String,
    pub truncated: bool,
}

/// 读出记忆列表。目录不存在时 `exists: false`、列表为空；读不了的单个文件照样列出，只是信息少。
pub fn list(dir: &Path) -> MemoryListDto {
    let mut out = MemoryListDto {
        dir: dir.to_string_lossy().into_owned(),
        exists: dir.is_dir(),
        entries: Vec::new(),
        truncated: false,
    };
    if !out.exists {
        return out;
    }
    let (index_text, _) = read_capped(&dir.join(INDEX), MAX_BYTES);
    let mut seen = std::collections::HashSet::new();
    for line in index_text.lines() {
        let Some((title, file, desc)) = parse_index_line(line) else {
            continue;
        };
        if !is_plain_md_name(&file) || !seen.insert(file.to_ascii_lowercase()) {
            continue;
        }
        if out.entries.len() >= MAX_ENTRIES {
            out.truncated = true;
            return out;
        }
        out.entries.push(entry(dir, file, Some(title), desc, true));
    }
    let mut orphans: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| is_plain_md_name(name) && !name.eq_ignore_ascii_case(INDEX))
                .filter(|name| !seen.contains(&name.to_ascii_lowercase()))
                .collect()
        })
        .unwrap_or_default();
    orphans.sort_by_key(|name| name.to_lowercase());
    for file in orphans {
        if out.entries.len() >= MAX_ENTRIES {
            out.truncated = true;
            break;
        }
        out.entries.push(entry(dir, file, None, None, false));
    }
    out
}

/// 读一条记忆的正文。`file` 必须是记忆目录里的一个 `.md` 文件名，不能带路径：前端传来的名字不可信，
/// 不能借它读到目录外的文件。
pub fn read(dir: &Path, file: &str) -> Result<MemoryBodyDto, String> {
    if !is_plain_md_name(file) {
        return Err("memory/bad_name".into());
    }
    let path = dir.join(file);
    if !path.is_file() {
        return Err("memory/not_found".into());
    }
    let (text, truncated) = read_capped(&path, MAX_BYTES);
    Ok(MemoryBodyDto {
        file: file.to_string(),
        text: strip_frontmatter(&text).trim_start_matches(['\r', '\n']).to_string(),
        truncated,
    })
}

fn entry(dir: &Path, file: String, title: Option<String>, desc: Option<String>, indexed: bool) -> MemoryEntryDto {
    let path = dir.join(&file);
    let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file());
    let head = if meta.is_some() { read_capped(&path, HEAD_BYTES).0 } else { String::new() };
    let fm_name = crate::extensions::frontmatter_field(&head, "name");
    let fm_desc = crate::extensions::frontmatter_field(&head, "description");
    let title = title
        .filter(|t| !t.trim().is_empty())
        .or(fm_name)
        .unwrap_or_else(|| file.trim_end_matches(".md").to_string());
    MemoryEntryDto {
        description: desc.filter(|d| !d.trim().is_empty()).or(fm_desc),
        kind: kind_of(&head),
        indexed,
        missing: meta.is_none(),
        modified_ms: meta
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64),
        title,
        file,
    }
}

/// 索引行 `- [标题](文件.md) — 一句话`。分隔符也认 `-`、`:`、`：`，没有一句话也行。
fn parse_index_line(line: &str) -> Option<(String, String, Option<String>)> {
    let rest = line.trim_start().strip_prefix(['-', '*'])?.trim_start();
    let rest = rest.strip_prefix('[')?;
    let close = rest.find("](")?;
    let title = rest[..close].trim().to_string();
    let after = &rest[close + 2..];
    let end = after.find(')')?;
    let file = after[..end].trim().trim_start_matches("./").to_string();
    let tail = after[end + 1..]
        .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '—' | '–' | '-' | ':' | '：'))
        .trim();
    let desc = (!tail.is_empty()).then(|| tail.to_string());
    Some((title, file, desc))
}

/// 只认目录里直接放着的 `.md` 文件名：不带分隔符、不是 `..`、不以点开头。
fn is_plain_md_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && name.to_ascii_lowercase().ends_with(".md")
}

/// `metadata:` 下缩进的 `type:`，或顶层 `type:`。只看 frontmatter 里。
fn kind_of(text: &str) -> MemoryKind {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return MemoryKind::Other;
    }
    let value = lines
        .take_while(|line| line.trim_end() != "---")
        .find_map(|line| line.trim_start().strip_prefix("type:").map(|v| v.trim().trim_matches(['"', '\''])))
        .unwrap_or("");
    match value.to_ascii_lowercase().as_str() {
        "user" => MemoryKind::User,
        "feedback" => MemoryKind::Feedback,
        "project" => MemoryKind::Project,
        "reference" => MemoryKind::Reference,
        _ => MemoryKind::Other,
    }
}

fn strip_frontmatter(text: &str) -> &str {
    let text = text.trim_start_matches('\u{feff}');
    let Some(rest) = text.strip_prefix("---") else {
        return text;
    };
    if !rest.starts_with(['\n', '\r']) {
        return text;
    }
    // 找结束的 `---` 行；没有结束行就当没有 frontmatter，原样显示。
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if offset > 0 && line.trim_end() == "---" {
            return &rest[offset + line.len()..];
        }
        offset += line.len();
    }
    text
}

/// 读文件前 `cap` 字节（UTF-8 有损）。读不了返回空串。第二个值表示是否截断。
fn read_capped(path: &Path, cap: u64) -> (String, bool) {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return (String::new(), false);
    };
    let mut buf = Vec::new();
    let _ = file.take(cap + 1).read_to_end(&mut buf);
    let truncated = buf.len() as u64 > cap;
    buf.truncate(cap as usize);
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if truncated {
        // 截断点可能落在多字节字符中间，有损解码会在末尾留一个替换符，去掉。
        while text.ends_with('\u{fffd}') {
            text.pop();
        }
    }
    (text, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("meowo-memview-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn index_order_first_then_orphans_with_frontmatter_fallbacks() {
        let dir = tmp("list");
        std::fs::write(
            dir.join(INDEX),
            "# Memory\n\n- [不做审批收件箱](no-inbox.md) — 别另起待处理队列\n- [丢了的](gone.md) — 文件被删了\n\
             - [重复](no-inbox.md) — 第二次出现不重复列\n- [越界](../secret.md) — 不能读到目录外\n* [冒号写法](colon.md): 也认\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("no-inbox.md"),
            "---\nname: no-inbox\ndescription: 来自 frontmatter\nmetadata:\n  type: feedback\n---\n\n正文\n",
        )
        .unwrap();
        std::fs::write(dir.join("colon.md"), "没有 frontmatter 的正文").unwrap();
        std::fs::write(dir.join("b-orphan.md"), "---\nname: 孤立的\ntype: project\n---\nx").unwrap();
        std::fs::write(dir.join("a-orphan.md"), [0xff, 0xfe, b'x']).unwrap();
        std::fs::write(dir.join("notes.txt"), "不是 md").unwrap();

        let got = list(&dir);
        assert!(got.exists);
        let files: Vec<&str> = got.entries.iter().map(|e| e.file.as_str()).collect();
        assert_eq!(files, ["no-inbox.md", "gone.md", "colon.md", "a-orphan.md", "b-orphan.md"]);
        let first = &got.entries[0];
        assert_eq!((first.title.as_str(), first.kind, first.indexed, first.missing), ("不做审批收件箱", MemoryKind::Feedback, true, false));
        assert_eq!(first.description.as_deref(), Some("别另起待处理队列"), "索引里的一句优先");
        assert!(got.entries[1].missing && got.entries[1].modified_ms.is_none());
        assert_eq!(got.entries[2].description.as_deref(), Some("也认"));
        assert_eq!(got.entries[2].kind, MemoryKind::Other);
        let orphan = &got.entries[4];
        assert_eq!((orphan.title.as_str(), orphan.kind, orphan.indexed), ("孤立的", MemoryKind::Project, false));
        assert_eq!(got.entries[3].title, "a-orphan", "非 UTF-8、没有 frontmatter 时用文件名");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_dir_is_an_empty_list() {
        let dir = std::env::temp_dir().join(format!("meowo-memview-none-{}", std::process::id()));
        let got = list(&dir);
        assert!(!got.exists && got.entries.is_empty());
    }

    #[test]
    fn read_strips_frontmatter_and_refuses_paths() {
        let dir = tmp("read");
        std::fs::write(dir.join("a.md"), "---\nname: a\n---\n\n**Why:** 因为\n").unwrap();
        std::fs::write(dir.join("plain.md"), "--- 不是 frontmatter\n正文").unwrap();
        assert_eq!(read(&dir, "a.md").unwrap().text, "**Why:** 因为\n");
        assert_eq!(read(&dir, "plain.md").unwrap().text, "--- 不是 frontmatter\n正文");
        for bad in ["../a.md", "..\\a.md", "sub/a.md", "C:a.md", ".hidden.md", "a.txt"] {
            assert_eq!(read(&dir, bad).unwrap_err(), "memory/bad_name", "{bad}");
        }
        assert_eq!(read(&dir, "gone.md").unwrap_err(), "memory/not_found");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn big_files_are_capped_without_a_broken_char() {
        let dir = tmp("big");
        let body = "记".repeat((MAX_BYTES as usize) / 3 + 10);
        std::fs::write(dir.join("big.md"), &body).unwrap();
        let got = read(&dir, "big.md").unwrap();
        assert!(got.truncated);
        assert!(!got.text.ends_with('\u{fffd}'));
        assert!(got.text.len() as u64 <= MAX_BYTES);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
