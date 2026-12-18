//! 实现已迁到 meowo-git（crates/meowo-git/src/github.rs 与 github/），这里原样再导出。
//! 系统凭据库、设备码登录、进程内令牌缓存都在库里；宿主 run() 仍调 github::init 登记 AppHandle。

pub(crate) use meowo_git::github::*;
