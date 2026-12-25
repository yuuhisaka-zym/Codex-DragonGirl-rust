// Injected only into the offline integration-test WebView.
(async () => {
  const el = document.getElementById('character');
  const stage = document.getElementById('stage');
  const report = data => window.__TAURI__.core.invoke('check_view',{report:data});
  const frame = () => new Promise(requestAnimationFrame);
  function scaleY() {
    const m = new DOMMatrixReadOnly(getComputedStyle(el).transform);
    return Math.round(Math.hypot(m.c,m.d)*10000)/10000;
  }
  async function sample(ms) {
    let min = 1;
    const start = performance.now();
    do {
      await frame();
      min = Math.min(min,scaleY());
    } while (performance.now() - start < ms);
    return min;
  }
  while (el.offsetWidth !== 156) await frame();
  await report({armed:true});
  const tap = await sample(750);
  await report({tap});
  while (stage.dataset.gesture !== 'pressed') await frame();
  await sample(800);
  await report({held:scaleY()});
  while (stage.dataset.gesture !== 'idle') await frame();
  await sample(750);
  await report({released:scaleY()});
})();
