// Injected into the test instance only after its overlay is visible.
(async () => {
  if (window.__testedWaits) return;
  window.__testedWaits = true;
  const $ = selector => document.querySelector(selector);
  const until = async (pred, message) => {
    for (let n = 0; n < 50; n++) {
      if (pred()) return;
      await new Promise(resolve => setTimeout(resolve, 40));
    }
    throw Error(message);
  };
  const report = result => window.__TAURI__.core.invoke('check_view',{report:result});
  const badge = $('#wait-badge'), panel = $('#inbox');
  const count = n => badge.textContent.trim() === String(n);
  const inside = element => {
    const b = element.getBoundingClientRect();
    return b.width > 0 && b.height > 0 && b.left >= -1 && b.top >= -1 &&
      b.right <= innerWidth+1 && b.bottom <= innerHeight+1;
  };
  try {
    await until(() => count(2) && panel.hidden && inside(badge), 'badge');
    badge.click();
    await until(() => !panel.hidden && inside(panel) && inside(badge) &&
      document.querySelectorAll('#items li').length === 2, 'expand');
    if ($('#items li[data-event=question] strong').textContent !== '<示例> 整理项目' ||
        !panel.textContent.includes('等你批准') || !panel.textContent.includes('等你回答')) throw Error('rows');
    $('#close').click();
    await until(() => panel.hidden && count(2), 'collapse preserves count');
    badge.click();
    await until(() => !panel.hidden && inside(panel), 'reopen');
    $('#items li[data-event=approval] .dismiss').click();
    await until(() => count(1) && !$('#items li[data-event=approval]') && inside(panel), 'one dismissal');
    await report({ok:true,step:'badge-list-dismiss'});
    $('#items li[data-event=question] .dismiss').click();
  } catch (e) {
    await report({ok:false,step:String(e).slice(0,120)});
  }
})();
