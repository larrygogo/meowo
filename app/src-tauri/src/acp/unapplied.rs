//! 发消息前写给 Agent 的设置没写进去时怎么办，各家适配器共用这一份规则。
//!
//! 模型、权限、计划没写进去就不发：照发的话，这句话会交给用户已经换掉的模型，或在用户刚收紧的权限
//! 之外执行（Claude Code 2.1.353、Kimi 2.10.1 实测：切换被拒后 CLI 仍用原模型接下一句）。
//! 思考档只影响快慢和深浅，老版本 CLI 又可能根本不认这个设置，拦下会让对话再也发不出话，所以照发并提示。

use super::failure::{self, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    Model,
    Mode,
    Effort,
}

impl Setting {
    /// 没写进去时要不要拦下这句话。
    pub(crate) fn holds_message(self) -> bool {
        self != Self::Effort
    }
}

/// 拦下时交给界面的错误（文案在 `i18n/errors.ts`）。原话里可能带密钥，先换掉。
pub(crate) fn refusal(setting: Setting, reason: &str) -> String {
    let code = match setting {
        Setting::Mode => "settings/mode_not_applied",
        _ => "settings/model_not_applied",
    };
    let reason = crate::redact::redact(reason.trim());
    if reason.is_empty() { code.into() } else { format!("{code}：{reason}") }
}

/// 思考档没写进去：这句照发，在输入框上方说明。
pub(crate) fn report_effort(session_id: i64, agent: &str, reason: &str) {
    failure::report(
        session_id,
        failure::classify(reason),
        format!("{agent} 没接受思考档的设置，这一句按原来的设置发出"),
        Some(reason.into()),
    );
}

/// 发送在后台线程里进行、没法把错误返回给调用方的适配器（通用 ACP）用：拦下的原因记成会话失败。
/// 除了要重新登录的，都照这里的说法显示，不套「没接受这条消息」：这条消息还没有交出去。
pub(crate) fn report_refusal(session_id: i64, setting: Setting, reason: &str) {
    let kind = if failure::classify(reason) == Kind::Auth { Kind::Auth } else { Kind::Other };
    failure::report(session_id, kind, refusal(setting, reason), Some(reason.into()));
}

/// 依次写入。思考档失败交给 `tolerate` 后接着写下一项；其余失败立刻停下，返回是哪一项、什么原因。
pub(crate) fn write_all<W, E>(
    writes: impl IntoIterator<Item = (Setting, W)>,
    mut write: impl FnMut(W) -> Result<(), E>,
    mut tolerate: impl FnMut(E),
) -> Result<(), (Setting, E)> {
    for (setting, item) in writes {
        match write(item) {
            Ok(()) => {}
            Err(e) if setting.holds_message() => return Err((setting, e)),
            Err(e) => tolerate(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_model_stops_before_anything_else_is_written() {
        let mut seen = Vec::new();
        let result = write_all(
            [(Setting::Model, "model"), (Setting::Effort, "effort")],
            |w| { seen.push(w); Err::<(), _>("被拒") },
            |_| panic!("模型被拒不能当成可忽略的失败"),
        );
        assert_eq!(result, Err((Setting::Model, "被拒")));
        assert_eq!(seen, ["model"]);
    }

    #[test]
    fn rejected_mode_holds_but_effort_does_not() {
        assert_eq!(write_all([(Setting::Mode, ())], |_| Err::<(), _>("x"), |_| {}), Err((Setting::Mode, "x")));
        let mut told = 0;
        assert_eq!(write_all([(Setting::Effort, ())], |_| Err::<(), _>("x"), |_| told += 1), Ok(()));
        assert_eq!(told, 1);
    }

    #[test]
    fn refusal_reaches_the_failure_bar_without_blaming_the_message() {
        let sid = -9_420_101;
        report_refusal(sid, Setting::Model, "model not found");
        let got = failure::current(sid).unwrap();
        assert_eq!((got.kind.as_str(), got.message.as_str()), ("other", "settings/model_not_applied：model not found"));
        report_refusal(sid, Setting::Model, "401 Unauthorized");
        assert_eq!(failure::current(sid).unwrap().kind, "auth");
        failure::clear(sid);
        assert_eq!(refusal(Setting::Mode, " "), "settings/mode_not_applied");
    }
}
