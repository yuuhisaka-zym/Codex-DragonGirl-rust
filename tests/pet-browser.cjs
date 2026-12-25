// Exercise the same WebView flags as the desktop. --stock is the old
// browser control in the pacing benchmark, with the same animation mode.
module.exports = function petBrowser(stock = false) {
  const { windows } = require('../tauri.conf.json').app;
  const args = windows.find(w => w.label === 'main').additionalBrowserArgs;
  if (windows.find(w => w.label === 'bubble').additionalBrowserArgs !== args)
    throw Error('Main and bubble WebView2 settings must agree');
  return {
    executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
    args: stock ? [] : args.split(/\s+/)
  };
};
