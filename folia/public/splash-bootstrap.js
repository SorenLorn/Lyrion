// Extracted from Folia upstream index.html inline splash bootstrap (F1-A CSP-safe external script).
(function () {
  try {
    // 需要透明背景的入口不能盖遮罩：OBS 浏览器源会被直接推流捕获，
    // Electron 的透明播放背景 / 壁纸窗口（main.cjs 传 splash=0）会在桌面上闪一个黑块。
    var params = new URLSearchParams(window.location.search);
    if (params.get('obs') === '1' || window.location.pathname === '/obs' || params.get('splash') === '0') {
      var splash = document.getElementById('app-splash');
      if (splash) {
        splash.remove();
      }
      return;
    }
  } catch (error) {
    // 探测失败时保留遮罩，React 挂载后仍会移除它。
  }
})();
