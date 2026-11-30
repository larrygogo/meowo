//! 屏幕状态检测的**规则声明**：agent 在自己的 TUI 上长什么样，由 agent 插件自己说。
//!
//! 规则是**数据**而不是代码，理由与 `canonical_event` 同源——守住「加 agent 只动
//! `plugins/`」。写成函数的话，宿主侧迟早长出一排 `match provider`，而每加一个 agent
//! 都要改引擎；写成数据则新 agent 只在自己的插件里声明一张表。
//!
//! 求值引擎在宿主侧（`meowo-app` 的 `detect`），它只认这里的类型，不认识任何具体 agent。
//!
//! **失准方向的纪律**：规则匹配的是各家 TUI 的界面文案，必然随对方改版腐坏。一条都没
//! 命中时引擎回退 `Idle`，因此弱证据规则务必不要带 `visible`——宁可漏报一次「agent 在
//! 等你」，也不能把正在跑的会话谎报成阻塞。

/// 屏幕判定出的 agent 状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenState {
    Working,
    Idle,
    Blocked,
}

impl ScreenState {
    pub fn as_str(self) -> &'static str {
        match self {
            ScreenState::Working => "working",
            ScreenState::Idle => "idle",
            ScreenState::Blocked => "blocked",
        }
    }
}

/// 规则在屏幕的哪一部分求值。锚定区域是「别匹配到整屏偶发文本」的主要手段——
/// 历史输出里出现过的审批文案不该让当前状态判成阻塞。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Region {
    /// 整屏（末屏文本，非滚动历史）。
    WholeScreen,
    /// 底部 N 个非空行（状态行、快捷键提示常驻此处）。
    BottomNonEmpty(usize),
    /// 最后一条水平分隔线（`─`）之后——TUI 通常用它分隔输出与交互区。
    AfterLastRule,
    /// 提示框体：自底向上第 2 条分隔线与其后第一条之间（claude 的输入框）。
    PromptBoxBody,
    /// 本回合的尾巴连同提示框体：从框顶之上最后一条 `❯ ` 回显（上一句用户输入）之后，
    /// 一直到提示框体结束；框顶分隔线本身也在内。上一回合留在滚动区里的文字被回显行
    /// 挡在外面。屏幕上没有提示框时为空。
    PromptBoxWithTurnTail,
    /// 从屏幕顶一直到提示框体结束（框下方的状态栏、子代理列表不在内）。屏幕上没有提示框时为空。
    ThroughPromptBox,
    /// 最后一个提示符标记行（codex 的 `›`）之后。
    AfterLastPromptMarker,
    /// 终端标题（OSC 0/2），不是屏幕内容。spinner 帧与状态字常写在这儿。
    Title,
    /// OSC 9 进度序列的 payload（形如 `4;0`、`4;1;-1`、`4;3;42`），不是屏幕内容。
    ///
    /// ConEmu 系的进度协议：`4;0` 清除、`4;1;<pct>` 进行中、`4;3` 不确定进度。agent
    /// 用它汇报忙闲，是标题之外的第二个非屏幕信号——屏幕全是历史输出、标题也没变时，
    /// 它可能是唯一能说明「这一轮结束了」的证据。
    Progress,
}

/// 规则的匹配条件。组合子（All/Any/Not）可嵌套，叶子谓词都针对「区域内的若干行」。
///
/// 文本比较统一在**小写**上做（声明侧请直接写小写字面量）；标题类谓词用原文，
/// 因为它们判的是字符集而非词形。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Matcher {
    /// 区域内**全部**出现这些子串（AND）。
    Contains(&'static [&'static str]),
    /// 区域内出现其中**任一**子串（OR）。
    AnyContains(&'static [&'static str]),
    /// 存在某行（trim 前导空白后）以其中任一前缀开头。
    LineStartsWith(&'static [&'static str]),
    /// 存在某行既以该前缀开头、又包含其中任一子串。比拆成两个谓词强：那样会命中
    /// 「A 行有前缀、B 行有子串」的假阳性（选项指针 `❯` 与 "yes" 分处两行很常见）。
    LineStartsWithContaining(&'static str, &'static [&'static str]),
    /// 存在某行匹配该正则（Rust `regex` 语法，宿主按 `(?i)` 大小写不敏感编译）。
    ///
    /// 结构化谓词覆盖不了的形态用它。TUI 的行文本常见「可选前缀、不定空白、关键词、
    /// 必须的结尾符」这类组合，硬拆成前缀/包含谓词只能放宽或收窄：实测已因此漏判过
    /// codex 的多空格状态行，也漏掉过 kimi 审批行必须以 `?` 结尾的约束（后者会把
    /// 「approve this plan」这样的普通输出误报成等待审批）。
    ///
    /// 正则无法编译时该条规则**整条跳过**（不 panic）：规则是数据，坏一条不该让整个
    /// 检测停摆。宿主侧有测试确保内置规则全部可编译。
    LineRegex(&'static str),
    /// 存在某行含连续 ≥N 个属于该字符集的字符（进度条：`■■■■`）。
    CharRunAtLeast(&'static str, usize),
    /// 存在某行去掉前导空白与可选 `❯` 后，以 `<数字>. <词>` 开头（审批菜单的选项行）。
    NumberedOption(char, &'static str),
    /// 存在某行去掉前导空白与可选 `❯` 后直接是 `yes`（无编号的确认项）。
    BareYes,
    /// 存在某行整行只有一个字符，且它属于该字符集（月相 spinner）。
    SoleCharLineIn(&'static str),
    /// 存在某行以连续的盲文字符开头，其后紧跟任一关键词（盲文 spinner + 状态字）。
    BraillePrefixed(&'static [&'static str]),
    /// 文本以「该字符集中的一个字符 + 空格」开头。用于标题：claude 的 `✳ `。
    StartsWithCharIn(&'static str),
    /// 文本以「`lo..=hi` 区间内的一个字符 + 空格」开头。
    ///
    /// 用于 spinner：它们是**整块 Unicode 区间**（盲文 U+2800–U+28FF），而不是某个十帧
    /// 序列。手工枚举字符集必然漏帧——实测漏过 ⠹⠸⠼⠴⠦⠧ 六帧，表现是 spinner 转到那几
    /// 帧时状态闪回空闲。
    StartsWithCharInRange(char, char),
    /// 该字符集中的某个字符**独立成词**出现（两侧是空格或边界）。用于 codex 标题 spinner。
    WordCharIn(&'static str),
    /// 区域非空（去空白后有内容）。用于「有标题但既不转也不告警」这类兜底。
    NonEmpty,
    All(&'static [Matcher]),
    Any(&'static [Matcher]),
    /// 任一子条件成立即整条规则失败（否决门）。
    Not(&'static [Matcher]),
}

/// 一条屏幕规则。引擎按 `priority` 降序求值，首个命中者胜；平局时先声明者胜。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ScreenRule {
    /// 稳定标识，出现在 explain 输出里——排障时靠它定位是哪条规则判的。
    pub id: &'static str,
    pub state: ScreenState,
    pub priority: i32,
    pub region: Region,
    /// 该判定有**可见证据**（屏幕上确实画着审批 UI / 提示框 / spinner）。
    /// 影响防抖：可见证据直接发布，无证据的降级要等确认期。弱规则不要带它。
    pub visible: bool,
    /// 命中即**保持**当前状态不变（覆盖层：transcript 查看器、模型选单等）。
    /// 这类规则的 `state` 无意义，引擎不会发布它。
    pub hold: bool,
    #[serde(rename = "when")]
    pub matcher: Matcher,
}

impl ScreenRule {
    /// 声明一条常规规则（非 hold、无可见证据）。链式方法补充其余属性。
    pub const fn new(
        id: &'static str,
        state: ScreenState,
        priority: i32,
        region: Region,
        matcher: Matcher,
    ) -> Self {
        Self {
            id,
            state,
            priority,
            region,
            visible: false,
            hold: false,
            matcher,
        }
    }

    /// 标记该判定有可见证据（防抖直通）。
    pub const fn visible(mut self) -> Self {
        self.visible = true;
        self
    }

    /// 标记为覆盖层规则：命中则保持当前状态。
    pub const fn hold(mut self) -> Self {
        self.hold = true;
        self
    }
}

/// 规则文件里的匹配条件（[`Matcher`] 的拥有所有权的镜像，JSON 形状与 `Matcher` 的序列化一致）。
/// 规则从数据文件读进来后经 [`MatcherDef::into_static`] 换成 `'static` 引用：规则集一进程只装
/// 几次（启动、在线更新、用户改覆盖文件），每次几十 KB，泄漏的代价可以忽略，换来检测热路径
/// 上零拷贝、与原来的 `&'static [ScreenRule]` 接口完全一致。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum MatcherDef {
    Contains(Vec<String>),
    AnyContains(Vec<String>),
    LineStartsWith(Vec<String>),
    LineStartsWithContaining(String, Vec<String>),
    LineRegex(String),
    CharRunAtLeast(String, usize),
    NumberedOption(char, String),
    BareYes,
    SoleCharLineIn(String),
    BraillePrefixed(Vec<String>),
    StartsWithCharIn(String),
    StartsWithCharInRange(char, char),
    WordCharIn(String),
    NonEmpty,
    All(Vec<MatcherDef>),
    Any(Vec<MatcherDef>),
    Not(Vec<MatcherDef>),
}

fn leak_str(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn leak_strs(v: Vec<String>) -> &'static [&'static str] {
    Box::leak(v.into_iter().map(leak_str).collect::<Vec<_>>().into_boxed_slice())
}

impl MatcherDef {
    pub fn into_static(self) -> Matcher {
        fn many(v: Vec<MatcherDef>) -> &'static [Matcher] {
            Box::leak(
                v.into_iter()
                    .map(MatcherDef::into_static)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            )
        }
        match self {
            Self::Contains(v) => Matcher::Contains(leak_strs(v)),
            Self::AnyContains(v) => Matcher::AnyContains(leak_strs(v)),
            Self::LineStartsWith(v) => Matcher::LineStartsWith(leak_strs(v)),
            Self::LineStartsWithContaining(p, v) => {
                Matcher::LineStartsWithContaining(leak_str(p), leak_strs(v))
            }
            Self::LineRegex(r) => Matcher::LineRegex(leak_str(r)),
            Self::CharRunAtLeast(c, n) => Matcher::CharRunAtLeast(leak_str(c), n),
            Self::NumberedOption(c, t) => Matcher::NumberedOption(c, leak_str(t)),
            Self::BareYes => Matcher::BareYes,
            Self::SoleCharLineIn(c) => Matcher::SoleCharLineIn(leak_str(c)),
            Self::BraillePrefixed(v) => Matcher::BraillePrefixed(leak_strs(v)),
            Self::StartsWithCharIn(c) => Matcher::StartsWithCharIn(leak_str(c)),
            Self::StartsWithCharInRange(a, b) => Matcher::StartsWithCharInRange(a, b),
            Self::WordCharIn(c) => Matcher::WordCharIn(leak_str(c)),
            Self::NonEmpty => Matcher::NonEmpty,
            Self::All(v) => Matcher::All(many(v)),
            Self::Any(v) => Matcher::Any(many(v)),
            Self::Not(v) => Matcher::Not(many(v)),
        }
    }

    /// 规则里的正则都能编译。下载来的规则集任一条编译不过就整份拒收（保留上次可用的版本）。
    pub fn check(&self) -> Result<(), String> {
        match self {
            Self::LineRegex(r) => regex::Regex::new(r).map(|_| ()).map_err(|e| e.to_string()),
            Self::All(v) | Self::Any(v) | Self::Not(v) => v.iter().try_for_each(Self::check),
            _ => Ok(()),
        }
    }
}

/// 规则文件里的一条规则。字段与 [`ScreenRule`] 一一对应，外加照 Orca 的 `why`：这条规则
/// 为什么这么写、依据哪次取证。`when` 对应 Orca 规则文件里的同名字段。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuleDef {
    pub id: String,
    #[serde(default)]
    pub why: Vec<String>,
    pub state: ScreenState,
    pub priority: i32,
    pub region: Region,
    #[serde(default)]
    pub visible: bool,
    #[serde(default)]
    pub hold: bool,
    pub when: MatcherDef,
}

impl RuleDef {
    pub fn into_static(self) -> ScreenRule {
        ScreenRule {
            id: leak_str(self.id),
            state: self.state,
            priority: self.priority,
            region: self.region,
            visible: self.visible,
            hold: self.hold,
            matcher: self.when.into_static(),
        }
    }
}
