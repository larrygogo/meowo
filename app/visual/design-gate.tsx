// 打样专用（不合并）：Lead 关卡的决策卡三版 + 逐项验收。数据取自真实关卡 Q-team-share-1（9 个问题）。
// ?theme=light|dark  ?v=all|1|2|3|C|M
import React from "react";
import ReactDOM from "react-dom/client";
import "../src/fonts";
import "../src/styles.css";
import "./design-lead.css";
import "./design-gate.css";
import { Icon } from "../src/icons/Icon";
import * as GC from "../src/icons/glyphs.chat";
import * as GB from "../src/icons/glyphs";

const G: Record<string, any> = { ...GB, ...GC };
const I = ({ g, s = 16, c }: { g: string; s?: number; c?: string }) => <Icon glyph={G[g]} size={s} className={c} />;
const q = new URLSearchParams(location.search);
document.documentElement.dataset.theme = q.get("theme") === "dark" ? "dark" : "light";
const only = q.get("v") ?? "all";

type Q = { title: string; options: string[]; rec: number; why: string };
const QS: Q[] = [
  { title: "分享给谁？", options: ["随 Meowo 公开发布（MIT）", "只给我加的人", "先不分享"], rec: 0, why: "内容一旦公开就收不回，所以第 2 题要先定。" },
  { title: "哪些内容不公开？", options: ["个人内容都不公开", "品味清单也公开"], rec: 0, why: "taste、lessons、范例库、规则库、标准条目、统计基线、公司目录名单。" },
  { title: "团队和现有 Lead 的关系？", options: ["作为 Lead 的可选扩展", "合成一套"], rec: 0, why: "完成标准只留 acceptance.json 一份；不装团队的用户不受影响。" },
  { title: "别人怎么自定义、升级不被覆盖？", options: ["托管 / 个人 / 项目三层", "全部放个人层"], rec: 0, why: "个人层 Meowo 永远不写；改过的托管文件覆盖前先备份。" },
  { title: "第一版只支持 Claude Code？", options: ["只支持 Claude Code", "五家一起做"], rec: 0, why: "另外四家还没验证子代理身份，没有守卫就没有权限边界。" },
  { title: "权限能放多宽？", options: ["五样永远先问，其余可调", "全部可调"], rec: 0, why: "上生产、花钱、改密钥、对外发消息、删数据。" },
  { title: "投入上限两周？", options: ["两周", "一周", "不设上限"], rec: 0, why: "超了先砍设置页展示。" },
  { title: "第一版只出中文？", options: ["只出中文", "中英一起"], rec: 0, why: "角色文件不强制回复语言。" },
  { title: "以后在哪维护？", options: ["通用部分搬进 Meowo 仓库", "留在 work-agents"], rec: 0, why: "切换本机配置那天先问你。" },
];

function Frame({ children, label, width = 460, foot }: { children: React.ReactNode; label?: string; width?: number; foot?: React.ReactNode }) {
  return (
    <figure className="d-fig">
      {label && <figcaption>{label}</figcaption>}
      <div className="d-frame" style={{ width }}>
        <div className="d-tabs">
          <span className="d-tab"><I g="icGitBranch" s={15} /></span>
          <span className="d-tab is-on"><I g="icFlag" s={15} /><span className="d-x">×</span></span>
          <span className="d-tab"><I g="icTerminal" s={15} /></span>
          <span className="d-sp" />
        </div>
        <div className="d-body">{children}</div>
        {foot && <div className="g-foot">{foot}</div>}
      </div>
    </figure>
  );
}

function Head({ sub }: { sub: string }) {
  return (
    <>
      <div className="g-kicker"><span className="d-dot is-warn" />需要你拍板</div>
      <h2 className="va-title g-title">团队插件并进 Meowo、分享给别人</h2>
      <p className="g-sub">{sub}<a href="#" className="g-link">完整方案</a></p>
    </>
  );
}

const Opt = ({ on, rec, children }: { on?: boolean; rec?: boolean; children: React.ReactNode }) => (
  <button type="button" className={"chat-form-option g-opt" + (on ? " is-on" : "")}>
    {children}{rec && <span className="g-rec">推荐</span>}
  </button>
);

/* ── 1 逐题作答，没动的按推荐（推荐） ── */
function V1() {
  // 演示状态：第 1 题改了，第 2 题点了「其他」在写，其余没动。
  const picked: Record<number, number> = { 0: 1 };
  return (
    <div className="g">
      <Head sub="9 个问题，每题都有推荐。只改你不同意的，没动的按推荐提交。" />
      <ol className="g-qs">
        {QS.map((x, i) => {
          const changed = i in picked || i === 1;
          return (
            <li key={i} className={"g-q" + (changed ? " is-changed" : "")}>
              <div className="g-q-title"><span className="g-q-n">{i + 1}</span>{x.title}</div>
              <div className="g-opts">
                {x.options.map((o, j) => <Opt key={j} on={i === 1 ? false : (picked[i] ?? -1) === j} rec={j === x.rec}>{o}</Opt>)}
                <Opt on={i === 1}>其他…</Opt>
              </div>
              {i === 1 && <input className="chat-form-input g-other" defaultValue="品味清单可以公开，去掉日期和原话就行" />}
              {i === 0 && <p className="g-why">{x.why}</p>}
            </li>
          );
        })}
      </ol>
    </div>
  );
}
const F1 = (
  <>
    <span className="g-foot-meta">改了 2 题，其余 7 题按推荐</span>
    <button type="button" className="va-btn">补一句…</button>
    <button type="button" className="btn-primary va-btn">提交</button>
  </>
);

/* ── 2 一题一屏 ── */
function V2() {
  const x = QS[1];
  return (
    <div className="g">
      <Head sub="一次看一题，← → 切换。" />
      <div className="g-steps">
        {QS.map((_, i) => <span key={i} className={"g-step" + (i === 0 ? " is-done" : i === 1 ? " is-on" : "")}>{i + 1}</span>)}
      </div>
      <div className="g-one">
        <div className="g-one-n">第 2 题 / 共 9 题</div>
        <h3 className="g-one-title">{x.title}</h3>
        <p className="g-one-why">taste、各角色 lessons、范例库、规则库、你的标准条目、统计基线、守卫里的公司目录名单都不公开。功底清单里「用户某日同意」这类出处，改写成这条规则在防什么。</p>
        <div className="g-blocks">
          <button type="button" className="g-block is-on"><span className="g-radio" /><span><b>个人内容都不公开</b><span className="g-rec">推荐</span><br /><small>别人拿到的是去掉你个人内容的通用版</small></span></button>
          <button type="button" className="g-block"><span className="g-radio" /><span><b>品味清单也公开</b><br /><small>去掉日期、场景和原话后公开 taste.md</small></span></button>
          <button type="button" className="g-block"><span className="g-radio" /><span><b>其他</b><br /><small>自己写</small></span></button>
        </div>
      </div>
    </div>
  );
}
const F2 = (
  <>
    <button type="button" className="va-btn g-ghost">剩下的按推荐提交</button>
    <span className="g-foot-meta" />
    <button type="button" className="va-btn"><I g="icChevronLeft" s={14} /></button>
    <button type="button" className="btn-primary va-btn">下一题</button>
  </>
);

/* ── 3 大胆：读一份「打算这样做」，用一句话改 ── */
function V3() {
  return (
    <div className="g">
      <Head sub="下面是按推荐整理的做法。哪条不对，点它改，或者直接用一句话说。" />
      <ol className="g-plan">
        {QS.map((x, i) => (
          <li key={i} className={"g-plan-row" + (i === 1 ? " is-edited" : "")}>
            <span className="g-q-n">{i + 1}</span>
            <span className="g-plan-q">{x.title.replace("？", "")}</span>
            <span className="g-plan-a">{i === 1 ? <><s>个人内容都不公开</s> 品味清单可以公开</> : x.options[x.rec]}</span>
            <I g="icPencil" s={13} c="g-plan-edit" />
          </li>
        ))}
      </ol>
      <div className="g-say">
        <textarea className="chat-form-input is-long" rows={3} defaultValue="2 品味清单可以公开，去掉日期和原话就行；7 一周够了" />
        <div className="g-say-hint"><I g="icSparkles" s={12} />会改第 2、7 条</div>
      </div>
    </div>
  );
}
const F3 = (
  <>
    <span className="g-foot-meta">改了 2 条</span>
    <button type="button" className="btn-primary va-btn">按这个做</button>
  </>
);

/* ── 验收逐项（配合 1 号方案） ── */
function VC() {
  const items = [
    ["外部会话默认收起，开关和会话不再混排", "pass"],
    ["手机上开关可点范围 ≥ 44px", "pass"],
    ["切换后列表顺序不跳", "bad"],
    ["深色主题对比度", "pass"],
  ];
  return (
    <div className="g">
      <div className="g-kicker"><span className="d-dot is-warn" />等你验收</div>
      <h2 className="va-title g-title">外部会话默认隐藏（PR #273）</h2>
      <p className="g-sub">在 0.9.4-beta.2 上试。每项默认通过，有问题的点 ✕ 写一句。</p>
      <ul className="g-checks">
        {items.map(([t, s], i) => (
          <li key={i} className={"g-check is-" + s}>
            <div className="g-check-row">
              <span className="g-check-t">{t}</span>
              <span className="g-seg">
                <button type="button" className={s === "pass" ? "is-on" : ""} aria-label="通过"><I g="icCheck" s={14} /></button>
                <button type="button" className={s === "bad" ? "is-on is-bad" : ""} aria-label="不通过"><I g="icClose" s={14} /></button>
              </span>
            </div>
            {s === "bad" && <input className="chat-form-input g-other" defaultValue="切到「已完成」再切回来，第一项跳到了最后" />}
          </li>
        ))}
      </ul>
    </div>
  );
}
const FC = (
  <>
    <span className="g-foot-meta">3 项通过，1 项要改</span>
    <button type="button" className="btn-primary va-btn">退回修改</button>
  </>
);

function App() {
  const one = (el: React.ReactNode, foot: React.ReactNode, w = 460) => <div className="d-page is-one"><Frame width={w} foot={foot}>{el}</Frame></div>;
  if (only === "1") return one(<V1 />, F1);
  if (only === "2") return one(<V2 />, F2);
  if (only === "3") return one(<V3 />, F3);
  if (only === "C") return one(<VC />, FC);
  if (only === "M") return one(<V1 />, F1, 390);
  return (
    <div className="d-page">
      <Frame label="1 逐题改，没动的按推荐（推荐）" foot={F1}><V1 /></Frame>
      <Frame label="2 一题一屏" foot={F2}><V2 /></Frame>
      <Frame label="3 读做法，用一句话改（大胆）" foot={F3}><V3 /></Frame>
      <Frame label="配套：验收逐项给结论" foot={FC}><VC /></Frame>
    </div>
  );
}
ReactDOM.createRoot(document.getElementById("root")!).render(<App />);
