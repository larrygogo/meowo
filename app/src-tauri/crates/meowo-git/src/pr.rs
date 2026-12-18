//! 「查当前分支 PR 的结论」的数据类型。worktree 的清理判定与 forge 的平台查询共用：
//! 类型放在本 crate，宿主 worktree.rs 以 `pub(crate) use meowo_git::pr::PrLookup` 再导出。

/// 查当前分支 PR 的结论。没账号、令牌失效、远端认不出平台都归到 Unavailable：
/// 判断不了有没有合并，就不能删。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrLookup {
    Unavailable,
    NoPr,
    Found {
        number: u32,
        /// `OPEN` / `MERGED` / `CLOSED`
        state: String,
        head_oid: String,
    },
    /// 查不了 PR，git 本地确认分支内容已经全部在远端主分支里（普通合并、快进或 squash）。
    LocalMerged,
    /// 查不了 PR，git 本地看分支还有内容不在远端主分支里。
    LocalNotMerged,
}
