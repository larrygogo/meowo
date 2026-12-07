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
    if (!mine(cx, cy)) {
      // 中心落在别的控件的外扩热区上（点在对方可见框外）：整颗被抢，必须报（redteam-2 指出第二版在这里一律跳过）。
      // 中心被遮罩、标题栏这类叠层盖住：不是用户此刻能点的，跳过。
      const h = at(cx, cy), o = ownerOf(h);
      if (o && o !== el && !el.contains(o) && !o.contains(el)) {
        const q = o.getBoundingClientRect();
        // 对方所在的层（到公共祖先为止）有哪个盒子罩住中心，就是叠层盖住（停靠栏、顶栏压在滚动正文上），不算抢
        let covered = false;
        for (let a = o.parentElement; a && !a.contains(el); a = a.parentElement) {
          const ar = a.getBoundingClientRect();
          // 罩住中心，或者压住了自己的一部分（自己滚到停靠栏底下半截）：都是叠层，不是相邻控件抢点
          if (ar.left < r.right && ar.right > r.left && ar.top < r.bottom && ar.bottom > r.top) { covered = true; break; }
        }
        if (!covered && (cx < q.left || cx > q.right || cy < q.top || cy > q.bottom))
          out.push({ sel: desc(el), label: label(el), vis: [Math.round(r.width), Math.round(r.height)], hit: [0, 0], lost: "中心", stolen: desc(o), inline: false });
      }
      continue;
    }
    if (seen.has(el)) continue;
    // 被别的层部分盖住（滚到标题栏、底栏底下）的不量：那是滚动位置，不是控件小。
    // 判据：可见框四角往里 2px 的点落在了既不属于它、也不是它祖先的元素上（是祖先说明它在那里被裁掉了，照样算小）。
    if (r.left < 0 || r.top < 0 || r.right > vw || r.bottom > vh) continue;
    // 一部分滚出了滚动容器的可视区（菜单滚到一半的行）：同上，是滚动位置不是控件小
    let cut = false;
    for (let p = el.parentElement; p && !cut; p = p.parentElement) {
      const ps = getComputedStyle(p);
      if (!/(auto|scroll)/.test(ps.overflowX + ps.overflowY)) continue;
      const pr = p.getBoundingClientRect();
      if (r.top < pr.top + p.clientTop - 0.5 || r.bottom > pr.top + p.clientTop + p.clientHeight + 0.5) cut = true;
    }
    if (cut) continue;
    // 只有「盖住它的那层自己的可见框就在那里」才算叠层（标题栏、底栏、浮层）；落在别的控件的外扩热区上
    // （点在对方可见框外）是抢点，必须量，不能跳过——第一版在这里一律跳过，漏报了真实的点 A 触发 B（redteam-1）。
    const covered = [[r.left + 2, r.top + 2], [r.right - 2, r.top + 2], [r.left + 2, r.bottom - 2], [r.right - 2, r.bottom - 2]].some(([x, y]) => {
      const h = at(Math.round(x), Math.round(y));
      if (!h || el.contains(h) || h.contains(el)) return false;
      const o = ownerOf(h) ?? h;
      const q = o.getBoundingClientRect();
      return x >= q.left && x <= q.right && y >= q.top && y <= q.bottom;
    });
    if (covered) continue;
    seen.add(el);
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
    const hitW = L + R + 1;
    const hitH = U + D + 1;
    // 可见框里被别的控件抢走的点
    // 采样框按祖先的 overflow 裁过：被裁掉看不见的部分落到别人身上不算抢点
    let vl = r.left, vt = r.top, vr = r.right, vb = r.bottom;
    for (let p = el.parentElement; p; p = p.parentElement) {
      const ps = getComputedStyle(p);
      if (ps.overflowX === "visible" && ps.overflowY === "visible") continue;
      const pr = p.getBoundingClientRect();
      const nl = Math.max(vl, pr.left), nt = Math.max(vt, pr.top), nr = Math.min(vr, pr.right), nb = Math.min(vb, pr.bottom);
      // 裁完是空的：这个祖先不是它的裁剪容器（绝对定位跳出了它，比如新建页的智能体按钮），不按它裁
      if (nr > nl && nb > nt) { vl = nl; vt = nt; vr = nr; vb = nb; }
    }
    let stolen = null, lost = 0;
    for (let i = 0; i < 9; i++) for (let j = 0; j < 9; j++) {
      const x = Math.round(vl + ((vr - vl) * (i + 0.5)) / 9), y = Math.round(vt + ((vb - vt) * (j + 0.5)) / 9);
      const h = at(x, y);
      const o = ownerOf(h);
      // 只算「别的控件的外扩热区」压进来：点在对方可见框里属于叠层设计（图上的放大钮），不算抢点
      if (o && o !== el && !el.contains(o) && !o.contains(el)) {
        const q = o.getBoundingClientRect();
        // 对方整个可见框都在自己框里，是叠在自己上面的角标式小按钮（图卡右上角的放大钮），它的热区本来就该压在自己上面
        const overlay = q.left >= r.left && q.right <= r.right && q.top >= r.top && q.bottom <= r.bottom;
        if (!overlay && (x < q.left || x > q.right || y < q.top || y > q.bottom)) { stolen ??= desc(o); lost++; }
      }
    }
    if ((sizeless || (hitW >= target && hitH >= target)) && !stolen) continue;
    // 正文里的行内链接：按 WCAG 2.5.8 的「行内」例外单独标出
    const inline = el.tagName === "A" && cs.display === "inline" && !!el.closest("p, li, td, .chat-md, .chat-markdown");
    out.push({ sel: desc(el), label: label(el), vis: [Math.round(r.width), Math.round(r.height)], hit: sizeless ? [99, 99] : [hitW, hitH], lost: stolen ? `${lost}/81` : null, reach: [L, R, U, D], block: hitW < target || hitH < target ? block : null, stolen, inline });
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
