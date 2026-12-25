// Test the shipped scheduling module with a deterministic display clock.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import vm from 'node:vm';
import { readFileSync } from 'node:fs';
const source = readFileSync(new URL('../web/src/renderer/motion-frame.js',import.meta.url), 'utf8');
function clock() {
  const raf = new Map(), timers = new Map(), errors = [];
  let next = 0, now = 0;
  function register(callbacks, fn) {
    callbacks.set(++next,fn);
    return next;
  }
  const api = vm.runInNewContext(source.replaceAll('export function ','function ') +
    '\n({requestMotionFrame,cancelMotionFrame,commitMotion,dragonFrameDue})', {
    performance:{now:()=>now},
    requestAnimationFrame:fn=>register(raf,fn), cancelAnimationFrame:id=>raf.delete(id),
    setTimeout:fn=>register(timers,fn), clearTimeout:id=>timers.delete(id),
    reportError:err=>errors.push(err.message)
  });
  const tick = (time,map=raf) => {
    now = time;
    for (const [id,fn] of [...map]) if (map.delete(id)) fn(now);
  };
  return {...api, raf, timers, errors, tick};
}

test('submit once after gaze and hair finish, leave next steps for the next frame', () => {
  const c = clock(), log = [];
  const commit = () => log.push('composite');
  c.commitMotion(commit);
  assert.deepEqual(log,['composite']);
  c.requestMotionFrame(t => {
    log.push('gaze'+t);
    c.commitMotion(commit);
    c.requestMotionFrame(next=>log.push('next'+next));
  });
  c.requestMotionFrame(t=>{ log.push('hair'+t); c.commitMotion(commit); });
  assert.equal(c.raf.size,1);
  c.tick(16);
  assert.deepEqual(log,['composite','gaze16','hair16','composite']);
  c.tick(33);
  assert.equal(log.at(-1),'next33');
  assert.equal(c.raf.size,0);
  c.tick(400,c.timers);
  assert.equal(c.timers.size,0);
});

test('cancel individual callbacks before and during dispatch, drop empty batch', () => {
  const c=clock(), log=[];
  const a=c.requestMotionFrame(()=>log.push('a'));
  c.requestMotionFrame(()=>{log.push('b');c.cancelMotionFrame(d);});
  const d=c.requestMotionFrame(()=>log.push('d'));
  c.cancelMotionFrame(a);
  c.tick(16);
  assert.deepEqual(log,['b']);
  c.cancelMotionFrame(c.requestMotionFrame(()=>log.push('late')));
  assert.equal(c.raf.size+c.timers.size,0);
});

test('a stalled display and a late callback advance each motion once', () => {
  const c=clock(), log=[];
  c.requestMotionFrame(t=>{log.push(t);c.requestMotionFrame(v=>log.push(v));});
  const late=[...c.raf.values()][0];
  c.tick(370,c.timers);
  late(371);
  c.tick(386);
  assert.deepEqual(log,[370,386]);
});

test('a failed callback does not starve other motions and retries once', () => {
  const c=clock(), log=[];
  c.requestMotionFrame(t=>{log.push(t);if (t<360) throw Error('paint');});
  c.requestMotionFrame(()=>log.push('other'));
  c.tick(12);
  c.tick(360,c.timers);
  c.tick(721,c.timers);
  assert.deepEqual(log,[12,'other',360]);
  assert.deepEqual(c.errors,['paint']);
  assert.equal(c.timers.size,0);
});

test('auto, native and eco retain the original display cadence', () => {
  for (const [mode,breath,expected] of [['auto',false,60],['auto',true,30],['native',false,144],['eco',false,30]]) {
    const c=clock();
    let count=0;
    for (let i=0;i<144;i++) {
      const t=i*1000/144;
      if (c.dragonFrameDue(t,mode,breath)) {
        assert.equal(c.dragonFrameDue(t,mode,breath),true);
        count++;
      }
    }
    assert.equal(count,expected);
  }
});
