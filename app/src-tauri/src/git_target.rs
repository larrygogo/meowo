//! 实现已迁到 meowo-git（crates/meowo-git/src/git_target.rs），这里原样再导出。

#[allow(unused_imports)] // 再导出给宿主单测等使用；非 test 编译下可能没人引用。
pub(crate) use meowo_git::git_target::*;
