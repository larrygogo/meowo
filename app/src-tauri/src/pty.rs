//! 托管终端的 PTY broker（含审批）：实现在 meowo-pty（2026-12-08 终端解耦第 2b 步拆出），这里再导出，宿主调用路径不变。

pub(crate) use meowo_pty::pty::*;
