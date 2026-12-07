// 手机触控命中面量测：在页面里对每个可见的可点控件，从控件中心沿水平、竖直方向逐像素用 elementFromPoint 探，
// 量出「手指落下去还算点到它」的实际宽高（::after 外扩热区、父级 padding 都算进去，被 overflow 裁掉的不算）。
// 同时在控件可见框内取 9×9 个点，看有多少被别的控件的外扩热区抢走（点 A 触发 B）。文字输入框也算可能被抢的一方。
// 由 shoot.mjs 在 TOUCH_AUDIT=<输出 json> 时对手机场景调用；汇总见 touch-audit-report.mjs。
export const TOUCH_TARGET = 44;

export function auditInPage(target) {
  const SEL = 'button, a[href], [role="button"], [role="tab"], [role="menuitem"], [role="menuitemradio"], [role="option"], [role="switch"], [role="checkbox"], [role="radio"], summary, select, input[type="checkbox"], input[type="radio"], input[type="range"], label:has(> input[type="checkbox"], > input[type="radio"])';
  const vw = innerWidth, vh = innerHeight;
  // 文字输入框不量尺寸（挂不了 ::after，高度另有规矩），但算「可能被邻钮热区抢走」的一方
  const VICTIM = SEL + ', input:not([type="hidden"], [type="checkbox"], [type="radio"], [type="range"]), textarea, [contenteditable="true"]';
  const ownerOf = (n) => (n && n.closest ? n.closest(VICTIM) : null);
  const desc = (el) => {
    const c = (e) => e.tagName.toLowerCase() + [...e.classList].slice(0, 3).map((x) => "." + x).join("");
    const p = el.parentElement?.closest("[class]");
    return (p ? c(p) + " > " : "") + c(el);
  };
  const label = (el) => (el.getAttribute("aria-label") || el.getAttribute("title") || el.textContent || "").trim().replace(/\s+/g, " ").slice(0, 30);
  const out = [];
  const seen = new Set();
  for (const el of document.querySelectorAll(VICTIM)) {
    const sizeless = !el.matches(SEL);
    // 嵌套的可点元素（label 里的 checkbox 等）只量外层那个实际接手指的
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) continue;
    const cs = getComputedStyle(el);
    if (cs.visibility === "hidden" || cs.pointerEvents === "none") continue;
    const cx = Math.round(r.left + r.width / 2), cy = Math.round(r.top + r.height / 2);
    if (cx < 0 || cy < 0 || cx >= vw || cy >= vh) continue;
    const at = (x, y) => (x < 0 || y < 0 || x >= vw || y >= vh ? null : document.elementFromPoint(x, y));
    // 嵌在别的可点元素里的（整行 label 里的复选框、按钮里的链接）由外层接手指，不单独量
    if (el.parentElement?.closest(VICTIM)) continue;
    const mine = (x, y) => { const h = at(x, y); return !!h && (h === el || el.contains(h)); };
    // 可见框按祖先的 overflow 裁过（滚出面板、被滚动区裁掉的部分看不见，也点不到）
    let vl = r.left, vt = r.top, vr = r.right, vb = r.bottom;
    for (let p = el.parentElement; p; p = p.parentElement) {
      const ps = getComputedStyle(p);
      if (ps.overflowX === "visible" && ps.overflowY === "visible") continue;
      const pr = p.getBoundingClientRect();
      const nl = Math.max(vl, pr.left), nt = Math.max(vt, pr.top), nr = Math.min(vr, pr.right), nb = Math.min(vb, pr.bottom);
      // 裁完是空的：这个祖先不是它的裁剪容器（绝对定位跳出了它，比如新建页的智能体按钮），不按它裁
      if (nr > nl && nb > nt) { vl = nl; vt = nt; vr = nr; vb = nb; }
    }
    // 中心被祖先裁掉（一半滚出了滚动区）：不量尺寸，露出来的那一截照样查抢点；整个都被裁掉就跳过
    if (vr - vl < 1 || vb - vt < 1) continue;
    const clipped = cx < vl || cx > vr || cy < vt || cy > vb;
    // 点 (x,y) 落在控件 o 上，算不算「o 抢了 el 的点」：
    // - 点在 o 自己的可见框里：叠层设计（图上的放大钮、浮钮本体），不算；
    // - o 整个可见框都在 el 框里：角标式小按钮叠在 el 上，它的热区本来就压在 el 上，不算；
    // - 其余临时让 o 不接手指（pointer-events: none，连它的 ::after 一起）再测同一点：这时点到的是 el，
    //   说明是 o 的外扩热区压住了 el，算抢点；点到的是别的（停靠栏、顶栏、全屏浮层盖着），el 本来就点不到，不算。
    //   第二版按「叠层盒子」猜，el 一半在停靠栏下就整颗跳过，停靠栏胶囊热区越界这类回退漏报（redteam-3 变异测试）。
    const steals = (o, x, y) => {
      if (!o || o === el || el.contains(o) || o.contains(el)) return false;
      const q = o.getBoundingClientRect();
      if (x >= q.left && x <= q.right && y >= q.top && y <= q.bottom) return false;
      if (q.left >= r.left && q.right <= r.right && q.top >= r.top && q.bottom <= r.bottom) return false;
      const prev = o.style.getPropertyValue("pointer-events"), prio = o.style.getPropertyPriority("pointer-events");
      o.style.setProperty("pointer-events", "none", "important");
      const under = at(x, y);
      o.style.setProperty("pointer-events", prev, prio);
      return !!under && (under === el || el.contains(under));
    };
    if (seen.has(el)) continue;
    seen.add(el);
    const centerMine = !clipped && mine(cx, cy);
    if (!centerMine && !clipped) {
      // 中心落在别的控件的外扩热区上：整颗被抢，必须报
      const o = ownerOf(at(cx, cy));
      if (steals(o, cx, cy)) {
        out.push({ sel: desc(el), label: label(el), vis: [Math.round(r.width), Math.round(r.height)], hit: [0, 0], lost: "中心", stolen: desc(o), inline: false });
        continue;
      }
      // 中心被遮罩、停靠栏这类叠层盖住：不量尺寸，但露在叠层外的那一截照样查抢点（下面的采样）。
      // 第二版在这里整颗跳过，停靠栏胶囊热区越出停靠栏压住正文最后一截这类回退因此漏报（redteam-3 变异测试）。
    }
    // 一部分在屏幕外、滚出了滚动容器、或被别的层盖住（滚到标题栏、停靠栏底下）：命中尺寸是滚动位置决定的，
    // 不量尺寸；但露出来的部分照样查抢点。
    let partial = !centerMine || r.left < 0 || r.top < 0 || r.right > vw || r.bottom > vh;
    for (let p = el.parentElement; p && !partial; p = p.parentElement) {
      const ps = getComputedStyle(p);
      if (!/(auto|scroll)/.test(ps.overflowX + ps.overflowY)) continue;
      const pr = p.getBoundingClientRect();
      if (r.top < pr.top + p.clientTop - 0.5 || r.bottom > pr.top + p.clientTop + p.clientHeight + 0.5) partial = true;
    }
    // 只有「盖住它的那层自己的可见框就在那里」才算叠层；落在别的控件的外扩热区上是抢点，下面采样会报
    partial ||= [[r.left + 2, r.top + 2], [r.right - 2, r.top + 2], [r.left + 2, r.bottom - 2], [r.right - 2, r.bottom - 2]].some(([x, y]) => {
      const h = at(Math.round(x), Math.round(y));
      if (!h || el.contains(h) || h.contains(el)) return false;
      const q = (ownerOf(h) ?? h).getBoundingClientRect();
      return x >= q.left && x <= q.right && y >= q.top && y <= q.bottom;
    });
    const CAP = 40;
    // 每个方向探到头时记下挡住它的是谁（邻钮、父容器、视口边），方便定位该怎么修
    const block = {};
    const reach = (dx, dy, k) => {
      let n = 0;
      while (n < CAP && mine(cx + dx * (n + 1), cy + dy * (n + 1))) n++;
      if (n < CAP) {
        const x = cx + dx * (n + 1), y = cy + dy * (n + 1);
        // 探到屏幕边：手指按在屏幕边上照样算点到（边缘目标可以视为无限延伸），不算挡住
        if (x < 0 || y < 0 || x >= vw || y >= vh) return CAP;
        const h = at(x, y);
        block[k] = h ? desc(h).split(" > ").pop() : "?";
      }
      return n;
    };
    const L = reach(-1, 0, "左"), R = reach(1, 0, "右"), U = reach(0, -1, "上"), D = reach(0, 1, "下");
    const hitW = partial ? 99 : L + R + 1;
    const hitH = partial ? 99 : U + D + 1;
    let stolen = null, lost = 0;
    for (let i = 0; i < 9; i++) for (let j = 0; j < 9; j++) {
      const x = Math.round(vl + ((vr - vl) * (i + 0.5)) / 9), y = Math.round(vt + ((vb - vt) * (j + 0.5)) / 9);
      const o = ownerOf(at(x, y));
      if (steals(o, x, y)) { stolen ??= desc(o); lost++; }
    }
    if ((sizeless || (hitW >= target && hitH >= target)) && !stolen) continue;
    // 正文里的行内链接：按 WCAG 2.5.8 的「行内」例外单独标出
    const inline = el.tagName === "A" && cs.display === "inline" && !!el.closest("p, li, td, .chat-md, .chat-markdown");
    out.push({ sel: desc(el), label: label(el), vis: [Math.round(r.width), Math.round(r.height)], hit: sizeless ? [99, 99] : [hitW, hitH], lost: stolen ? `${lost}/81` : null, reach: [L, R, U, D], block: !partial && (hitW < target || hitH < target) ? block : null, stolen, inline });
  }
  // 热区越出自己那一层，压到别的滚动区的内容上（停靠栏胶囊的热区伸出停靠栏，点正文最后一截打开的是子任务面板，
  // redteam-2 真实点按）。上面按「受害控件」查的抢点在这里会漏：被压住的那一截正文不一定正好是控件。
  // 做法：在控件可见框外 16px 内取点，凡是手指落下会算到它、而让它不接手指后会落到「另一个滚动区」（既不包含它、也不在它所在的滚动区里）的，就是越界。
  const scrollerOf = (n) => { for (let p = n; p; p = p.parentElement) { const ps = getComputedStyle(p); if (/(auto|scroll)/.test(ps.overflowY)) return p; } return null; };
  for (const o of document.querySelectorAll(SEL)) {
    const q = o.getBoundingClientRect();
    if (q.width < 1 || q.height < 1 || getComputedStyle(o).visibility === "hidden") continue;
    if (o.parentElement?.closest(VICTIM)) continue;
    let n = 0, onto = null;
    const own = scrollerOf(o.parentElement);
    for (let i = 0; i <= 12; i++) for (let j = 0; j <= 12; j++) {
      const x = Math.round(q.left - 16 + ((q.width + 32) * i) / 12), y = Math.round(q.top - 16 + ((q.height + 32) * j) / 12);
      if (x >= q.left && x <= q.right && y >= q.top && y <= q.bottom) continue;
      if (x < 0 || y < 0 || x >= vw || y >= vh) continue;
      const h = document.elementFromPoint(x, y);
      if (!h || !(h === o || o.contains(h))) continue;
      const prev = o.style.getPropertyValue("pointer-events"), prio = o.style.getPropertyPriority("pointer-events");
      o.style.setProperty("pointer-events", "none", "important");
      const u = document.elementFromPoint(x, y);
      o.style.setProperty("pointer-events", prev, prio);
      const sc = u && scrollerOf(u);
      // 落到自己所在滚动区里面的横滑代码块之类不算（同一层里，热区压住旁边的正文是常规做法）
      if (sc && !sc.contains(o) && !(own && own.contains(sc))) { n++; onto ??= desc(sc); }
    }
    if (n) out.push({ sel: desc(o), label: label(o), vis: [Math.round(q.width), Math.round(q.height)], hit: [99, 99], lost: `越界 ${n} 点`, stolen: null, escape: onto, inline: false });
  }
  // 热区外扩越出滚动容器会撑出多余的横向滚动（手机上整页能被拖着左右晃）：把横向溢出的滚动容器也报出来。
  // 本来就横滑的条带（代码块、终端快捷键条、方案卡横排）除外。
  for (const box of document.querySelectorAll("*")) {
    const cs = getComputedStyle(box);
    if (!/(auto|scroll)/.test(cs.overflowX) || box.clientWidth < 1) continue;
    if (box.scrollWidth > box.clientWidth + 1 && !/(pre|code|table|xterm|diff|chat-md-table|scroll-x|tabs|strip|chips|suggest|keyscroll|choices-grid)/i.test(box.className + " " + box.tagName))
      out.push({ sel: "[横向溢出] " + desc(box), label: `${box.scrollWidth}>${box.clientWidth}`, vis: [box.clientWidth, box.clientHeight], hit: [0, 0], stolen: null, inline: false });
  }
  return out;
}
