
// WebView2 的新窗口回调只有网址。等到那时用 navigate 重开支付页会变成 GET，
// 必须在浏览器提交之前把新窗口 POST 指向当前页，让浏览器自己编码和提交一次。
(() => {
  const { getAttribute, setAttribute, removeAttribute } = Element.prototype;
  function retarget(form, button) {
    if (!(form instanceof HTMLFormElement)) return;
    const method = button?.getAttribute("formmethod") ?? getAttribute.call(form, "method");
    if (method?.toLowerCase() !== "post") return;

    const override = button?.hasAttribute("formtarget");
    const element = override ? button : form;
    const attr = override ? "formtarget" : "target";
    const original = getAttribute.call(element, attr);
    const target = original ?? document.querySelector("base[target]")?.getAttribute("target");
    if (!target || /^_(self|top|parent|unfencedtop)$/i.test(target)) return;
    if (target.toLowerCase() !== "_blank") {
      if (target === window.name) return;
      for (const frame of document.querySelectorAll("iframe[name], frame[name]")) {
        if (frame.name === target) return;
      }
    }
    setAttribute.call(element, attr, "_self");
    return () => {
      if (getAttribute.call(element, attr) !== "_self") return;
      if (original === null) removeAttribute.call(element, attr);
      else setAttribute.call(element, attr, original);
    };
  }

  // form.submit() 跳过 submit 事件，腾讯云充值页走这条路径。
  const submit = HTMLFormElement.prototype.submit;
  HTMLFormElement.prototype.submit = function submitForm() {
    const restore = retarget(this);
    try {
      return submit.call(this);
    } finally {
      restore?.();
    }
  };
  // 点击、回车与 requestSubmit 共用默认动作，等浏览器取完目标再恢复，兼顾取消提交。
  window.addEventListener("submit", (event) => {
    const restore = retarget(event.target, event.submitter);
    if (restore) setTimeout(restore, 0);
  }, true);
})();
