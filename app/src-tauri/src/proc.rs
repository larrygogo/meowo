//! 进程存活探测与进程树操作：实现在 meowo-pty（2026-12-08 终端解耦第 2b 步拆出），这里再导出，宿主调用路径不变。

pub(crate) use meowo_pty::proc::*;
