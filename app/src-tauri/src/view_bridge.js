// HTML 视图卡页面里的桥（chat_views.rs include_str! 注入每个页面；演示页 visual/ 也读这一份）。改这里两边一起生效。
(function(){
var P=window.parent,q=new URLSearchParams(location.search);
function post(m,p){try{P.postMessage({jsonrpc:"2.0",method:m,params:p},"*")}catch(e){}}
function theme(t){if(t!=="dark"&&t!=="light")return;var d=document.documentElement;d.setAttribute("data-theme",t);d.style.colorScheme=t;window.meowo.theme=t}
function mem(){var s={};return{getItem:function(k){return Object.prototype.hasOwnProperty.call(s,k)?s[k]:null},setItem:function(k,v){s[k]=String(v)},removeItem:function(k){delete s[k]},clear:function(){s={}},key:function(i){return Object.keys(s)[i]||null},get length(){return Object.keys(s).length}}}
["localStorage","sessionStorage"].forEach(function(n){try{window[n].length}catch(e){try{Object.defineProperty(window,n,{value:mem(),configurable:true})}catch(_){}}});
// 往输入框塞字、开链接只在用户刚点过页面时才发（审查第 1 轮：页面加载就能反复塞字抢焦点、连开浏览器）。
// 宿主那边另有一道：焦点得在这块页面里，缩略图一律不收。
function active(){var u=navigator.userActivation;return !u||u.isActive}
window.meowo={theme:"light",send:function(t){if(typeof t==="string"&&t.trim()&&active())post("ui/message",{role:"user",content:{type:"text",text:t}})},openLink:function(u){if(active())post("ui/open-link",{url:String(u)})}};
theme(q.get("theme"));
// 放大态里焦点在页面里时，Esc 被 iframe 吞掉、宿主收不到（审查第 2 轮）：转告宿主，由宿主决定要不要收回。
addEventListener("keydown",function(e){if(e.key==="Escape")post("meowo/escape",{})},true);
addEventListener("message",function(e){if(e.source!==P)return;var d=e.data;if(d&&d.method==="ui/notifications/host-context-changed"&&d.params)theme(d.params.theme)});
addEventListener("click",function(e){var a=e.target&&e.target.closest&&e.target.closest("a[href]");if(!a)return;var h=a.getAttribute("href")||"";if(h.charAt(0)==="#")return;e.preventDefault();try{var u=new URL(h,"https://invalid.invalid/");if((u.protocol==="http:"||u.protocol==="https:")&&active())post("ui/open-link",{url:u.href})}catch(_){}},true);
// 高度量页面内容实际占到哪（body 内容的最低点 + body 下边距），不用 documentElement.scrollHeight：
// 它不会小于 iframe 当前高度，卡片只涨不缩（审查第 1 轮：小页面停在 200px 占位、内容变矮不收）。
// 内容按视口高度排（100vh）时，宿主把卡片调高、视口变高、内容跟着等量变高，会一路撑到上限。
// 判据：这次长高时视口也变了，而且内容长的正好等于视口长的——那是跟着视口走，不报；内容自己长高
// （视口没变）照常报。不做永久冻结：审查第 2 轮实测「连续三次等量长高就冻住」会误伤逐行加内容的页面。
var last=0,lastInner=window.innerHeight;
function measure(){var b=document.body;if(!b)return 0;var r=document.createRange();r.selectNodeContents(b);var bottom=r.getBoundingClientRect().bottom;var cs=getComputedStyle(b);return Math.ceil(Math.max(0,bottom+(parseFloat(cs.paddingBottom)||0)+(parseFloat(cs.marginBottom)||0)+(window.scrollY||0)))}
function size(){var h=measure(),inner=window.innerHeight,dv=inner-lastInner;lastInner=inner;if(!h||h===last)return;if(h>last&&dv>0&&Math.abs((h-last)-dv)<=1)return;last=h;post("ui/notifications/size-changed",{height:h})}
var queued=false;function soon(){if(queued)return;queued=true;requestAnimationFrame(function(){queued=false;size()})}
function watch(){size();if(window.ResizeObserver){var r=new ResizeObserver(soon);r.observe(document.documentElement);if(document.body)r.observe(document.body)}if(window.MutationObserver&&document.body)new MutationObserver(soon).observe(document.body,{subtree:true,childList:true,attributes:true,characterData:true});addEventListener("transitionend",soon,true);addEventListener("animationend",soon,true)}
if(document.readyState==="loading")addEventListener("DOMContentLoaded",watch);else watch();addEventListener("load",size);
// Chromium 触屏实测：从距底 40px 处上滑 180px，页面走完 40px 后对话仍然不动，直到重新起手。
// touch 事件不会跨 iframe。用单独的端口只传真实手势的剩余位移，页面自己的 postMessage 不能代发。
var channel = new MessageChannel();
var sendScroll = channel.port1.postMessage.bind(channel.port1);
var inline = false, drag = null;
channel.port1.onmessage = function(e) {
  inline = e.data === true;
  drag = null;
  // 内嵌页允许从边缘起手的滑动和滚轮自然传出，放大后不要带动背后的对话。
  document.documentElement.style.setProperty("overscroll-behavior-y", inline ? "auto" : "contain", "important");
};
function canScroll(path, dy) {
  // 页面可能还有自己的列表、表格或文本框。沿手指落点向上，只要有一层还能滚，就留给浏览器。
  for (var node of path) {
    var max = node.scrollHeight - node.clientHeight;
    if (max <= 1 || (dy > 0 ? node.scrollTop >= max - 1 : node.scrollTop <= 1)) continue;
    var overflow = getComputedStyle(node).overflowY;
    if (/auto|scroll/.test(overflow) || (node === document.scrollingElement && overflow === "visible")) return true;
  }
  return false;
}
function endDrag() {
  if (drag) sendScroll("end");
  drag = null;
}
addEventListener("touchstart", function(e) {
  if (!inline || !e.isTrusted) return;
  if (e.touches.length !== 1 || e.defaultPrevented) return endDrag();
  var t = e.touches[0];
  drag = { x: t.screenX, y: t.screenY, path: null };
  sendScroll("start");
}, { passive: true });
addEventListener("touchmove", function(e) {
  if (!drag || !e.isTrusted) return;
  if (e.touches.length !== 1 || e.defaultPrevented) return endDrag();
  // 对话一动，iframe 相对手指也会移动（clientY 跟着变），用屏幕坐标才不会反复补同一段。
  var t = e.touches[0], dy = drag.y - t.screenY;
  if (!drag.path) {
    var dx = t.screenX - drag.x;
    if (Math.max(Math.abs(dy), Math.abs(dx)) < 8) return;
    if (Math.abs(dx) > Math.abs(dy)) return endDrag();
    // 拖滑杆、画布等自管手势的区域时，浏览器不滚动，宿主也别补滚。
    drag.path = e.composedPath().filter(function(node) { return node instanceof Element });
    for (var node of drag.path) {
      var action = getComputedStyle(node).touchAction;
      if (node.matches('input[type="range"]') || (action && !/auto|manipulation|pan-y|pan-up|pan-down/.test(action))) return endDrag();
    }
    // 先留一次原生滚动，宿主据此判断浏览器有没有接手。
  } else if (dy && !canScroll(drag.path, dy)) sendScroll(dy);
  drag.y = t.screenY;
}, { passive: true });
addEventListener("touchend", endDrag, { passive: true });
addEventListener("touchcancel", endDrag, { passive: true });
P.postMessage({jsonrpc:"2.0",method:"ui/notifications/initialized",params:{}}, "*", [channel.port2]);
})();
