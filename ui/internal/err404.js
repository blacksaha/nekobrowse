// 404 page: back to the home page.
(() => {
  const back = document.getElementById("back");
  if (!back) return;
  back.addEventListener("click", (e) => {
    e.preventDefault();
    const post = (m) => window.chrome && window.chrome.webview && window.chrome.webview.postMessage(JSON.stringify(m));
    post({ type: "nav:go", url: "neko://home" });
  });
})();
