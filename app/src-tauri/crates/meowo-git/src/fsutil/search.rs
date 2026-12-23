//! 项目搜索与输入框共用遍历边界。名字补全不打开文件，内容搜索用完行数配额后仍继续找名字。

use super::{decode_text_bytes, read_text_prefix, resolve_inside};
use meowo_protocol::ipc::{SearchFileHitDto, SearchLineHitDto, SearchResultDto};
use std::path::{Path, PathBuf};

/// 搜索命中总数上限：面向「边打边搜」的交互，宁可截断快回，不做全量索引。
pub(super) const SEARCH_MAX_HITS: usize = 300;
/// 单次搜索最多访问的条目数（文件+目录），防超大工作区把 blocking 池占死。
const SEARCH_MAX_ENTRIES: usize = 20_000;
/// 参与内容搜索的单文件上限：超过按「太大」跳过（比预览的 200KB 放宽一档）。
const SEARCH_MAX_CONTENT_BYTES: usize = 512 * 1024;
/// 单文件最多报告的内容命中行数：防一个日志文件刷满整个结果窗。
pub(super) const SEARCH_MAX_HITS_PER_FILE: usize = 5;
/// 内容命中预览的最大字符数（前端单行展示，超长无意义）。
const SEARCH_PREVIEW_CHARS: usize = 200;
/// 搜索跳过的目录名：依赖/构建产物量大且几乎不是用户要找的东西。
/// 目录树浏览不受此限制——树里仍能点进去看。
pub(super) const SEARCH_SKIP_DIRS: [&str; 10] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".nuxt",
    ".cache",
];

/// 在 cwd 下同时按「文件/目录名」与「文本内容」搜索 query（大小写不敏感的子串匹配）。
pub async fn search_project_files(cwd: String, query: String) -> Result<SearchResultDto, String> {
    tauri::async_runtime::spawn_blocking(move || search_project_files_blocking(&cwd, &query))
        .await
        .map_err(|e| e.to_string())?
}

/// 在读取目录时就限制条目数，否则单个大目录在进入循环之前已经全部装进了内存。
/// 返回是否还有条目没看。显式栈只存路径，不持有上级目录的句柄。
fn walk_project(
    root: PathBuf,
    mut visit: impl FnMut(&std::fs::DirEntry, &str, &str, bool) -> bool,
) -> bool {
    let mut remaining = SEARCH_MAX_ENTRIES;
    let mut stack = vec![(root, String::new())];
    while let Some((dir, base)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut entries: Vec<_> = read.take(remaining + 1).flatten().collect();
        entries.sort_by_cached_key(|entry| entry.file_name());
        for entry in entries {
            if remaining == 0 {
                return true;
            }
            remaining -= 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // 不跟随链接，也不读命名管道等特殊文件。
            if !kind.is_dir() && !kind.is_file() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == ".git" || (kind.is_dir() && SEARCH_SKIP_DIRS.contains(&name.as_ref())) {
                continue;
            }
            let rel = if base.is_empty() {
                name.to_string()
            } else {
                format!("{base}/{name}")
            };
            if !visit(&entry, &name, &rel, kind.is_dir()) {
                return true;
            }
            if kind.is_dir() {
                stack.push((entry.path(), rel));
            }
        }
    }
    false
}

pub(super) fn search_project_files_blocking(
    cwd: &str,
    query: &str,
) -> Result<SearchResultDto, String> {
    let root = resolve_inside(cwd, "")?;
    let needle = query.trim().to_lowercase();
    if needle.len() < 2 {
        return Ok(SearchResultDto {
            files: Vec::new(),
            truncated: false,
        });
    }
    let path_query = needle.replace('\\', "/");
    let match_path = path_query.contains('/');
    let mut names = Vec::new();
    let mut contents = Vec::new();
    let mut lines_left = SEARCH_MAX_HITS;
    let mut truncated = false;
    // 逐个字节滑窗匹配在长行上开销大。只编译一次字面量，整文件没命中就跳过逐行处理。
    let pattern = regex::RegexBuilder::new(&regex::escape(query.trim()))
        .case_insensitive(true)
        .unicode(!needle.is_ascii())
        .build()
        .ok();
    let mut bytes = Vec::new();
    let incomplete = walk_project(root, |entry, name, rel, is_dir| {
        if names.len() == SEARCH_MAX_HITS {
            return false;
        }
        let name_match = if match_path {
            rel.to_lowercase().contains(&path_query)
        } else {
            name.to_lowercase().contains(&needle)
        };
        let (mut lines, total) = if is_dir {
            (Vec::new(), 0)
        } else if lines_left == 0 || names.len() + contents.len() >= SEARCH_MAX_HITS {
            truncated = true;
            (Vec::new(), 0)
        } else {
            search_file_content(&entry.path(), &needle, pattern.as_ref(), &mut bytes)
        };
        if name_match || total > 0 {
            if lines.len() > lines_left {
                lines.truncate(lines_left);
                truncated = true;
            }
            lines_left -= lines.len();
            let group = if name_match {
                &mut names
            } else {
                &mut contents
            };
            group.push(SearchFileHitDto {
                rel_path: rel.to_string(),
                is_dir,
                name_match,
                lines,
                total_line_matches: total,
            });
        }
        true
    });
    names.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.rel_path.cmp(&b.rel_path)));
    contents.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    names.extend(contents.into_iter().take(SEARCH_MAX_HITS - names.len()));
    Ok(SearchResultDto {
        files: names,
        truncated: truncated || incomplete,
    })
}

pub(super) const MENTION_MAX: usize = 8;

/// 桌面和手机都只取名字。带斜杠时按目录下钻，否则跨目录搜文件。
pub async fn file_mention_candidates(cwd: String, query: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || file_mention_candidates_blocking(&cwd, &query))
        .await
        .map_err(|e| e.to_string())?
}

pub(super) fn file_mention_candidates_blocking(
    cwd: &str,
    query: &str,
) -> Result<Vec<String>, String> {
    let (dir_part, leaf) = match query.rfind('/') {
        Some(i) => (&query[..i], &query[i + 1..]),
        None => ("", query),
    };
    let leaf_lower = leaf.to_lowercase();
    let usable = |rel: &str| !rel.chars().any(char::is_whitespace);
    if query.contains('/') || leaf.chars().count() < 2 {
        // 目录浏览：resolve_inside 拦住 `..` / 绝对路径 / 指向外面的链接。
        let dir = resolve_inside(cwd, dir_part)?;
        // 根目录可能有上万个条目。目录排在文件前，只保留最终要展示的几个候选。
        let mut best = std::collections::BinaryHeap::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".git" || !usable(&name) || !name.to_lowercase().starts_with(&leaf_lower) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            best.push((!kind.is_dir(), name));
            if best.len() > MENTION_MAX {
                best.pop();
            }
        }
        return Ok(best
            .into_sorted_vec()
            .into_iter()
            .map(|(file, name)| {
                let mut rel = if dir_part.is_empty() {
                    name
                } else {
                    format!("{dir_part}/{name}")
                };
                if !file {
                    rel.push('/');
                }
                rel
            })
            .filter(|rel| usable(rel))
            .collect());
    }
    // 只保留排名最靠前的八条。按遍历顺序提前返回会漏掉深层的同名文件。
    let mut best = std::collections::BinaryHeap::new();
    walk_project(resolve_inside(cwd, "")?, |_, name, rel, is_dir| {
        if !is_dir && usable(rel) {
            let name = name.to_lowercase();
            if let Some(pos) = name.find(&leaf_lower) {
                let rank = (name != leaf_lower, pos != 0, rel.matches('/').count());
                best.push((rank, rel.to_owned()));
                if best.len() > MENTION_MAX {
                    best.pop();
                }
            }
        }
        true
    });
    Ok(best
        .into_sorted_vec()
        .into_iter()
        .map(|(_, rel)| rel)
        .collect())
}

fn search_file_content(
    path: &Path,
    needle: &str,
    pattern: Option<&regex::Regex>,
    bytes: &mut Vec<u8>,
) -> (Vec<SearchLineHitDto>, u32) {
    const NONE: (Vec<SearchLineHitDto>, u32) = (Vec::new(), 0);
    if !matches!(
        read_text_prefix(path, SEARCH_MAX_CONTENT_BYTES, true, bytes),
        Ok(Some(false))
    ) {
        return NONE;
    }
    let decoded;
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            decoded = decode_text_bytes(bytes);
            &decoded
        }
    };
    let matches =
        |s: &str| pattern.map_or_else(|| s.to_lowercase().contains(needle), |re| re.is_match(s));
    if !matches(text) {
        return NONE;
    }
    let mut lines = Vec::new();
    let mut total = 0;
    for (index, line) in text.lines().enumerate() {
        if !matches(line) {
            continue;
        }
        total += 1;
        if lines.len() < SEARCH_MAX_HITS_PER_FILE {
            lines.push(SearchLineHitDto {
                line: (index + 1) as u32,
                preview: build_preview(line, needle),
            });
        }
    }
    (lines, total)
}

/// 命中行预览：窗口对准首个命中处——命中在行首附近就从头截，否则从命中前
/// 一小段起截并加 … 前缀（否则长行里命中词会被右侧省略号吞掉，前端无从高亮）。
pub(super) fn build_preview(line: &str, needle: &str) -> String {
    /// 命中距行首超过此字节数才左移窗口。
    const KEEP_HEAD: usize = 40;
    /// 左移后在命中前保留的字节数（上下文）。
    const CONTEXT_BEFORE: usize = 24;
    let trimmed = line.trim();
    let lower = trimmed.to_lowercase();
    // to_lowercase 对个别字符会变长（如 İ），字节偏移就对不上原文——长度一致才用。
    let pos = if lower.len() == trimmed.len() {
        lower.find(needle).unwrap_or(0)
    } else {
        0
    };
    let (window, prefixed) = if pos > KEEP_HEAD {
        let mut start = pos - CONTEXT_BEFORE;
        while !trimmed.is_char_boundary(start) {
            start -= 1;
        }
        (&trimmed[start..], true)
    } else {
        (trimmed, false)
    };
    let body: String = window.chars().take(SEARCH_PREVIEW_CHARS).collect();
    if prefixed {
        format!("…{body}")
    } else {
        body
    }
}
