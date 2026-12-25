import test from 'node:test';
import assert from 'node:assert/strict';
import { completionBubble } from '../web/src/shared/presentation.js';

test('完成气泡显示本轮用量和缓存命中率', () => {
  const bubble = completionBubble({ input: 18200, output: 1400, cached: 14378 });
  assert.equal(bubble.text, '任务完成啦！ 本轮 · 输入 18.2K · 输出 1.4K · 缓存命中 79%');
  assert.equal(completionBubble({ input: 0, output: 0, cached: 0 }).completion.metrics[2].value, '—');
});
