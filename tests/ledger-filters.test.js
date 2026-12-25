import test from 'node:test';
import assert from 'node:assert/strict';
import { ledgerQuery, projectName, projectOptions, rangeDays } from '../web/dashboard/shared/ledger-filter.js';

// 快捷范围在查询时计算，手选日期在切换时区后重新换算。
test('相对日期随自然日滚动，手选日期按新的时区换算，结束日包含夏令时的整天', () => {
  const rolling = { range: 'today', fromDay: '2026-12-31', toDay: '2026-12-31', home: 'a' };
  assert.deepEqual(ledgerQuery(rolling, 'UTC', '2027-01-01'), {
    home: 'a', from: Date.parse('2027-01-01T00:00Z'), to: Date.parse('2027-01-02T00:00Z'),
  });
  assert.deepEqual(rangeDays('7', '2027-01-01'), { fromDay: '2026-12-26', toDay: '2027-01-01' });
  assert.deepEqual(rangeDays('30', '2026-03-01'), { fromDay: '2026-01-31', toDay: '2026-03-01' });
  assert.deepEqual(rangeDays('month', '2028-02-29'), { fromDay: '2028-02-01', toDay: '2028-02-29' });
  assert.deepEqual(ledgerQuery({ range: 'all' }, 'UTC', '2027-01-01'), {});
  const fixed = { fromDay: '2026-03-08', toDay: '2026-03-08' };
  assert.deepEqual(ledgerQuery(fixed, 'Asia/Shanghai'), {
    from: Date.parse('2026-03-07T16:00Z'), to: Date.parse('2026-03-08T16:00Z'),
  });
  const spring = ledgerQuery(fixed, 'America/Los_Angeles');
  assert.equal(spring.to - spring.from, 23 * 3600000);
  const fall = ledgerQuery({ fromDay: '2026-11-01', toDay: '2026-11-01' }, 'America/Los_Angeles');
  assert.equal(fall.to - fall.from, 25 * 3600000);
});

// 模拟跨平台混合账本。
test('项目名兼容两种路径分隔符，同名目录保留完整路径以供区分', () => {
  const projects = ['C:\\work\\demo\\', '/example/demo', 'D:\\test\\单独项目'];
  assert.deepEqual(projects.map(projectName), ['demo', 'demo', '单独项目']);
  assert.deepEqual(projectOptions(projects), [
    [projects[0], projects[0]], [projects[1], projects[1]], [projects[2], '单独项目'],
  ]);
  assert.equal(projectName('/'), '/');
  assert.equal(projectName('D:\\'), 'D:\\');
  assert.deepEqual(projectOptions(['']), []);
  assert.equal(projectName(''), '');
});
