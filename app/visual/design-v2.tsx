// 打样专用（不合并）：按 Orca 调研修正后的第二版。?theme=light|dark ?v=all|wait|work|gate|gate-m|check
import React from "react";
import ReactDOM from "react-dom/client";
import "../src/fonts";
import "../src/styles.css";
import "./design-lead.css";
import "./design-gate.css";
import "./design-v2.css";
import { Icon } from "../src/icons/Icon";
import * as GC from "../src/icons/glyphs.chat";
import * as GB from "../src/icons/glyphs";
import * as GS from "../src/icons/glyphs.settings";
import * as GSC from "../src/icons/glyphs.scm";

const G: Record<string, any> = { ...GB, ...GS, ...GSC, ...GC };
const I = ({ g, s = 16, c }: { g: string; s?: number; c?: string }) => <Icon glyph={G[g]} size={s} className={c} />;
const q = new URLSearchParams(location.search);
document.documentElement.dataset.theme = q.get("theme") === "dark" ? "dark" : "light";
const only = q.get("v") ?? "all";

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

const Chip = ({ icon, text, state, tone }: { icon: string; text: string; state?: string; tone?: "ok" | "merged" | "run" }) => (
  <a href="#" className="v2-chip"><I g={icon} s={14} c={tone ? "is-" + tone : undefined} />{text}{state && <span className={"v2-chip-state is-" + tone}>{state}</span>}</a>
);

const Rows = ({ log }: { log: string }) => (
  <section className="d-sec">
    <div className="d-list">
      <button type="button" className="d-row is-link"><I g="icCircleCheck" s={16} c="d-row-ic" /><span className="d-row-title">验收</span><span className="d-row-meta">5 项已验证 · 1 项等账号 · 1 项不做</span><I g="icChevronRight" s={14} c="d-row-caret" /></button>
      <button type="button" className="d-row is-link"><I g="icFileText" s={16} c="d-row-ic" /><span className="d-row-title">需求与方案</span><I g="icChevronRight" s={14} c="d-row-caret" /></button>
      <button type="button" className="d-row is-link"><I g="icList" s={16} c="d-row-ic" /><span className="d-row-title">工作记录</span><span className="d-row-meta">{log}</span><I g="icChevronRight" s={14} c="d-row-caret" /></button>
    </div>
  </section>
);

/* ── 面板：等你 ── */
function PanelWait() {
  return (
    <div className="va">
      <header className="va-head"><h2 className="va-title">代码托管：多平台 PR</h2><button type="button" className="d-icon-btn"><I g="icMore" s={16} /></button></header>
      <p className="va-status"><span className="d-dot is-warn" />等你处理 2 件事<span className="va-status-sub">Agent 停在这里，14:32</span></p>
      <p className="va-summary">GitLab、Gitea、Bitbucket、Gitee 的 PR 都能在 Meowo 里看、评论和合并了。</p>
      <div className="v2-chips">
        <Chip icon="icGitPr" text="#197 多平台 PR 接口" state="CI 通过" tone="ok" />
        <Chip icon="icGitPr" text="#198 代码托管设置" state="CI 通过" tone="ok" />
        <Chip icon="icPackage" text="本地安装包" />
        <Chip icon="icImage" text="截图 3" />
      </div>
      <section className="d-sec">
        <h3 className="d-sec-title">需要你</h3>
        <div className="va-asks">
          <div className="va-ask">
            <I g="icPackage" s={18} c="va-ask-ic" />
            <div className="va-ask-body">
              <div className="va-ask-title">用安装包添加一个非 GitHub 账号试试</div>
              <ol className="va-steps"><li>安装本地安装包</li><li>设置 › 代码托管 › 添加账号，选 Gitee</li><li>打开任一 PR，能看到检查结果和合并按钮</li></ol>
              <span className="va-btns is-below"><button type="button" className="btn-primary va-btn">试过了，没问题</button><button type="button" className="va-btn">有问题…</button></span>
            </div>
          </div>
          <div className="va-ask">
            <I g="icGitPr" s={18} c="va-ask-ic" />
            <div className="va-ask-body"><div className="va-ask-title">现在合并这两个 PR 吗？</div><div className="va-ask-sub">CI 和独立审查都通过了</div></div>
            <button type="button" className="va-btn">回答</button>
          </div>
        </div>
        <div className="v2-receipt"><I g="icCheck" s={14} c="is-ok" /><span className="v2-receipt-q">gitlab.com 测试账号</span><span className="v2-receipt-a">不给，记为没测</span><span className="v2-receipt-t">13:50</span></div>
      </section>
      <Rows log="今天 6 条更新" />
    </div>
  );
}

/* ── 面板：在做 ── */
function PanelWork() {
  return (
    <div className="va">
      <header className="va-head"><h2 className="va-title">终端拆成独立模块</h2><button type="button" className="d-icon-btn"><I g="icMore" s={16} /></button></header>
      <p className="va-status"><span className="v2-spin" />在做：跑全量测试<span className="va-status-sub">14:41 · 第 3 步，共 4 步</span></p>
      <p className="va-summary">终端相关代码从主程序搬进单独的模块，行为不变。</p>
      <div className="v2-chips"><Chip icon="icGitPr" text="#301 拆出终端模块" state="CI 进行中" tone="run" /></div>
      <section className="d-sec">
        <h3 className="d-sec-title">接下来</h3>
        <ol className="v2-next">
          <li className="is-done"><I g="icCheck" s={14} c="is-ok" />搬代码，编译通过</li>
          <li className="is-done"><I g="icCheck" s={14} c="is-ok" />独立审查</li>
          <li className="is-now"><span className="v2-spin is-sm" />全量测试</li>
          <li><I g="icCircle" s={14} />请你验收</li>
        </ol>
      </section>
      <Rows log="今天 11 条更新" />
    </div>
  );
}

/* ── 决策卡：≤5 题，一次展开一题 ── */
const QS = [
  { t: "分享给谁？", a: "只给我加的人", changed: true },
  { t: "哪些内容不公开？", a: "品味清单可以公开，去掉日期和原话", changed: true },
  { t: "团队和现有 Lead 的关系？", opts: ["作为 Lead 的可选扩展", "合成一套"] },
  { t: "第一版只支持 Claude Code？", opts: ["只支持 Claude Code", "五家一起做"] },
  { t: "投入上限两周？", opts: ["两周", "一周", "不设上限"] },
];
function Gate({ phone = false }: { phone?: boolean }) {
  return (
    <div className={"g" + (phone ? " is-phone" : "")}>
      <div className="g-kicker"><span className="d-dot is-warn" />需要你拍板</div>
      <h2 className="va-title g-title">团队插件并进 Meowo</h2>
      <p className="g-sub">产品经理理清了边界，这 5 件要你定。<a href="#" className="g-link">完整方案</a></p>
      <ol className="v2-qs">
        {QS.map((x, i) => x.a ? (
          <li key={i} className="v2-q is-answered">
            <I g="icCheck" s={14} c="is-ok" /><span className="v2-q-t">{x.t}</span><span className="v2-q-a">{x.a}</span><button type="button" className="v2-q-edit">改</button>
          </li>
        ) : i === 2 ? (
          <li key={i} className="v2-q is-open">
            <div className="v2-q-head"><span className="g-q-n">{i + 1}</span>{x.t}</div>
            <p className="g-why">完成标准只留一份；不装团队的用户不受影响。</p>
            <div className="v2-replies">
              {x.opts!.map((o, j) => (
                <button key={j} type="button" className={"v2-reply" + (j === 0 ? " is-rec" : "")}>
                  <span className="v2-key">{j + 1}</span><span className="v2-reply-l">{o}</span>{j === 0 && <span className="g-rec">推荐</span>}
                </button>
              ))}
              <div className="v2-reply is-other"><span className="v2-key"><I g="icPencil" s={12} /></span><span className="v2-reply-ph">自己写…</span></div>
            </div>
          </li>
        ) : (
          <li key={i} className="v2-q is-todo"><span className="g-q-n">{i + 1}</span><span className="v2-q-t">{x.t}</span></li>
        ))}
      </ol>
      <p className="v2-more">还有 4 件小事在下一张卡里，这张答完再问。</p>
    </div>
  );
}
const GateFoot = (
  <>
    <span className="g-foot-meta">已答 2/5</span>
    <button type="button" className="va-btn g-ghost">剩下的按推荐</button>
    <button type="button" className="btn-primary va-btn">提交</button>
  </>
);

/* ── 验收逐项 ── */
function Check() {
  const items: [string, "pass" | "bad"][] = [["外部会话默认收起，开关和会话不再混排", "pass"], ["手机上开关好点中", "pass"], ["切换后列表顺序不跳", "bad"], ["深色主题看得清", "pass"]];
  return (
    <div className="g">
      <div className="g-kicker"><span className="d-dot is-warn" />等你验收</div>
      <h2 className="va-title g-title">外部会话默认隐藏</h2>
      <div className="v2-chips"><Chip icon="icGitPr" text="#273" state="CI 通过" tone="ok" /><Chip icon="icPackage" text="0.9.4 试用版" /></div>
      <ul className="g-checks">
        {items.map(([t, s], i) => (
          <li key={i} className={"g-check is-" + s}>
            <div className="g-check-row"><span className="g-check-t">{t}</span>
              <span className="g-seg"><button type="button" className={s === "pass" ? "is-on" : ""}><I g="icCheck" s={14} /></button><button type="button" className={s === "bad" ? "is-on is-bad" : ""}><I g="icClose" s={14} /></button></span>
            </div>
            {s === "bad" && <textarea className="chat-form-input g-other v2-note" rows={2} defaultValue={"切到「已完成」再切回来，第一项跳到了最后。\n窗口窄的时候更明显。"} />}
          </li>
        ))}
      </ul>
    </div>
  );
}
const CheckFoot = (<><span className="g-foot-meta">3 项通过，1 项要改</span><button type="button" className="btn-primary va-btn">退回修改</button></>);

function App() {
  const one = (el: React.ReactNode, foot?: React.ReactNode, w = 460) => <div className="d-page is-one"><Frame width={w} foot={foot}>{el}</Frame></div>;
  if (only === "wait") return one(<PanelWait />);
  if (only === "work") return one(<PanelWork />);
  if (only === "gate") return one(<Gate />, GateFoot);
  if (only === "gate-m") return one(<Gate phone />, GateFoot, 390);
  if (only === "check") return one(<Check />, CheckFoot);
  return (
    <div className="d-page">
      <Frame label="面板 · 等你"><PanelWait /></Frame>
      <Frame label="面板 · 在做"><PanelWork /></Frame>
      <Frame label="决策卡（≤5 题，一次一题）" foot={GateFoot}><Gate /></Frame>
      <Frame label="验收逐项" foot={CheckFoot}><Check /></Frame>
    </div>
  );
}
ReactDOM.createRoot(document.getElementById("root")!).render(<App />);
