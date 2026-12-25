// 各动画共享一个超时检查。平时只用浏览器的绘制帧，静止后不轮询。
const STALL_MS = 360;
const pending = new Map();
let watchdog = null;

// 同一窗口的视线和发梢共用绘制时刻，避免错开一帧让合成器做两次工作。
const cadence = new Map();

// 自动档的跟随上限为 60 帧，只有慢呼吸时为 30 帧。原速档直接跟随屏幕。
export function dragonFrameDue(time, mode, breathing = false) {
  if (mode === 'native') return true;
  const fps = mode === 'eco' || breathing ? 30 : 60;
  const clock = cadence.get(fps);
  if (clock?.last === time) return true;
  // 容忍刷新时钟的小幅抖动，按上个目标时间推进，兼容 90 和 144 Hz 等非整倍刷新率。
  if (clock && time > clock.last && time + 1 < clock.next) return false;
  const step = 1000 / fps;
  const base = clock && time > clock.last && time - clock.next < step - 1 ? clock.next : time;
  cadence.set(fps, { last: time, next: base + step });
  return true;
}

// 根据最早到期的帧安排一次检查。
function armWatchdog() {
  if (watchdog !== null || !pending.size) return;
  const oldest = pending.values().next().value;
  watchdog = setTimeout(checkFrames, Math.max(1, Math.ceil(oldest.due - performance.now())));
}

// 只恢复到期的帧，新提交的任务留到下一轮。
function checkFrames() {
  watchdog = null;
  const now = performance.now();
  try {
    for (const [id, frame] of [...pending]) {
      if (frame.due > now) break;
      if (pending.get(id) !== frame) continue;
      // 原回调即便迟到也不能再次推进动作。用真实经过时间恢复，不补播旧帧。
      pending.delete(id);
      detach(frame);
      frame.paint(now);
    }
  } finally {
    armWatchdog();
  }
}

// 登记回调和截止时间，过滤已过时的绘制请求。
let scheduled = null;
let nextId = 0;
let dispatching = false;
const commits = new Set();

// 合并同一显示帧内的重复合成。输入事件、初次显示及超时恢复仍同步生效。
export function commitMotion(paint) {
  if (dispatching) commits.add(paint);
  else paint();
}

function drawBatch(batch, time) {
  if (scheduled !== batch) return;
  scheduled = null;
  dispatching = true;
  try {
    for (const id of batch.ids) {
      const frame = pending.get(id);
      if (!frame) continue;
      try {
        frame.paint(time);
        pending.delete(id);
      } catch (error) {
        // 保留原来的超时重试，单个异常不能打断同一帧的其他回调。
        reportError(error);
      }
    }
  } finally {
    dispatching = false;
    try {
      for (const paint of commits) paint();
    } finally {
      commits.clear();
    }
  }
}

function detach(frame) {
  if (scheduled !== frame.batch || --scheduled.active) return;
  cancelAnimationFrame(scheduled.raf);
  scheduled = null;
}

export function requestMotionFrame(paint) {
  if (!scheduled) {
    const batch = { ids: [], active: 0 };
    batch.raf = requestAnimationFrame(time => drawBatch(batch,time));
    scheduled = batch;
  }
  const id = ++nextId;
  scheduled.ids.push(id);
  scheduled.active++;
  pending.set(id, { paint, due: performance.now() + STALL_MS, batch: scheduled });
  armWatchdog();
  return id;
}

export function cancelMotionFrame(id) {
  const frame = pending.get(id);
  if (!frame) return;
  pending.delete(id);
  detach(frame);
  if (!pending.size) {
    clearTimeout(watchdog);
    watchdog = null;
  }
}
