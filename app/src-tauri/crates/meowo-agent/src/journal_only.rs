//! 只有对话日志、没有可读会话文件的遥测桩：给「对话界面走通用 ACP、CLI 自己的会话存储还没解析」的家用。
//!
//! 对话页要求插件声明 `telemetry().transcript()` 且 `supports_chat() == true`，否则整页显示「不支持」
//! （meowo-app `chat.rs` 读历史的入口）。对话会话的内容本来就由宿主写进 Meowo 自己的对话日志
//! （`chat-journal.db`，新会话 `mark_native` 后不再从 CLI 存储导入），重开走 ACP 的
//! `session/resume` / `session/load`，都不读 CLI 的会话文件。所以只要声明「支持对话」、定位一律
//! 找不到：新对话、续接、重启后看历史都成立；缺的只是「把终端里开的旧会话导进对话页」、标题解析
//! 和看板上的上下文占用，等哪家的存储格式取证齐了，换成真解析即可。
//!
//! 放在 crate 级：桩本身与哪一家无关，插件之间不互相 `use`（plugins/mod.rs 惯例 9）。

use crate::caps::TelemetryCap;
use crate::transcript::{TranscriptInfo, TranscriptParser, TranscriptSpec};

pub static TELEMETRY: JournalOnlyTelemetry = JournalOnlyTelemetry;
static TRANSCRIPT: JournalOnlyTranscript = JournalOnlyTranscript;

pub struct JournalOnlyTelemetry;

impl TelemetryCap for JournalOnlyTelemetry {
    fn transcript(&self) -> Option<&'static dyn TranscriptSpec> {
        Some(&TRANSCRIPT)
    }
}

pub struct JournalOnlyTranscript;

/// 没有会话文件可读，解析器什么也不攒。
struct NoParser;

impl TranscriptParser for NoParser {
    fn fold_line(&mut self, _line: &str) {}
    fn to_info(&self) -> TranscriptInfo {
        TranscriptInfo::default()
    }
}

impl TranscriptSpec for JournalOnlyTranscript {
    fn new_parser(&self) -> Box<dyn TranscriptParser> {
        Box::new(NoParser)
    }

    fn resolve_transcript_path(
        &self,
        _transcript_path: Option<&str>,
        _cwd: Option<&str>,
        _session_id: &str,
    ) -> Option<std::path::PathBuf> {
        None
    }

    fn resolve_title(&self, _: Option<&str>, _: Option<&str>, _: &str) -> Option<String> {
        None
    }

    fn supports_chat(&self) -> bool {
        true
    }

    /// 没有文件可分析，看板不必为它热读。
    fn supports_analysis(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_only_supports_chat_but_never_locates_a_file() {
        let spec = TELEMETRY.transcript().unwrap();
        assert!(spec.supports_chat());
        assert!(!spec.supports_analysis());
        assert!(spec
            .resolve_transcript_path(None, Some("C:/x"), "id")
            .is_none());
        assert!(spec.resolve_title(None, Some("C:/x"), "id").is_none());
    }
}
