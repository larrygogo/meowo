//! API 账号的 token 用量：中转拿不到官方额度，就按会话日志统计这个账号用了多少。
//!
//! 每家的解析器在累计 token 时按 15 分钟分桶记时间线（`TranscriptInfo::token_timeline`），
//! 这里只把同一账号名下各会话的桶加起来，不认识任何具体 agent。按本地日期、小时切分交给前端：
//! 它知道用户的时区和夏令时。

use std::collections::BTreeMap;

/// 统计多久以内的调用：界面最长看 30 天，多留一天给时区差。
pub const WINDOW_MS: i64 = 31 * 86_400_000;

/// 一个 15 分钟桶里的用量。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenBucket {
    pub start_ms: i64,
    /// 未缓存输入。
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// 输出（含思考）。
    pub output: u64,
}

/// 某个账号近 31 天的 token 用量。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileTokenUsage {
    /// 这家的会话日志里读得到拆分用量；false 时界面说「暂不支持统计」。
    pub supported: bool,
    /// 桶长（毫秒）。
    pub bucket_ms: i64,
    /// 有用量的桶，按起点升序；没有用量的时段不发。
    pub buckets: Vec<TokenBucket>,
}

/// 把各会话的时间线加在一起，只留 `since_ms` 之后的桶。
pub fn merge<'a>(timelines: impl IntoIterator<Item = &'a meowo_agent::TokenTimeline>, since_ms: i64) -> Vec<TokenBucket> {
    let mut sum: BTreeMap<i64, [u64; 4]> = BTreeMap::new();
    for timeline in timelines {
        for (start, call) in timeline.buckets() {
            if *start < since_ms {
                continue;
            }
            let slot = sum.entry(*start).or_default();
            for (acc, n) in slot.iter_mut().zip(call) {
                *acc += n;
            }
        }
    }
    sum.into_iter()
        .filter(|(_, v)| v.iter().any(|n| *n > 0))
        .map(|(start_ms, [input, cache_read, cache_write, output])| TokenBucket { start_ms, input, cache_read, cache_write, output })
        .collect()
}

/// 统计 `provider` 的账号 `profile` 近 31 天的 token 用量。
pub fn profile_token_usage(
    store: &meowo_store::Store,
    tx_cache: &std::sync::Mutex<meowo_agent::TranscriptCache>,
    provider: &str,
    profile: &str,
    now_ms: i64,
) -> Result<ProfileTokenUsage, String> {
    let supported = meowo_agent::by_id(provider).is_some_and(|p| p.reports_token_usage());
    let bucket_ms = meowo_agent::TokenTimeline::BUCKET_MS;
    if !supported {
        return Ok(ProfileTokenUsage { supported, bucket_ms, buckets: Vec::new() });
    }
    let since = now_ms - WINDOW_MS;
    let sessions = store.profile_sessions_since(provider, profile, since).map_err(|e| e.to_string())?;
    let timelines: Vec<meowo_agent::TokenTimeline> = sessions
        .iter()
        .filter_map(|(native_id, cwd)| crate::session_query::analyze_transcript(tx_cache, provider, cwd.as_deref(), native_id))
        .map(|info| info.token_timeline)
        .collect();
    Ok(ProfileTokenUsage { supported, bucket_ms, buckets: merge(&timelines, since) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_adds_sessions_bucket_by_bucket_and_drops_old_ones() {
        let b = meowo_agent::TokenTimeline::BUCKET_MS;
        let mut a = meowo_agent::TokenTimeline::default();
        a.add(0, [1, 2, 3, 4]);
        a.add(b, [10, 0, 0, 1]);
        a.add(5 * b + 1, [5, 5, 5, 5]);
        let mut c = meowo_agent::TokenTimeline::default();
        c.add(b + 7, [1, 1, 1, 1]);
        c.add(5 * b, [0, 0, 0, 1]);
        let got = merge([&a, &c], b);
        assert_eq!(
            got,
            vec![
                TokenBucket { start_ms: b, input: 11, cache_read: 1, cache_write: 1, output: 2 },
                TokenBucket { start_ms: 5 * b, input: 5, cache_read: 5, cache_write: 5, output: 6 },
            ],
            "早于窗口的桶不算，同一时段两个会话相加"
        );
        assert!(merge(std::iter::empty(), 0).is_empty());
    }
}
