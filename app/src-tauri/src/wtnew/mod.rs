//! worktree 会话归到原项目（[`origin`]）。
//!
//! 原来这里还有新建会话时「在新 worktree 里开」的建立、复制被忽略文件、setup 脚本，那个功能已删除；
//! 只留原项目推算：agent 自己开的、用户手动开的 worktree 会话仍要归到原项目下。

pub(crate) mod origin;

#[cfg(test)]
mod tests;
