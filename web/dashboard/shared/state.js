import { clamp, MIN_CHARACTER_SCALE, MAX_CHARACTER_SCALE } from './geometry.js';

// 配置只包含这个挂件自己的外观与位置，不读取或修改 Codex 的配置。
export const DEFAULT_STATE = Object.freeze({
  version: 1,
  scale: 1,
  snapEnabled: true,
  speechEnabled: true,
  placement: null,
});

// 系统设置中单独保存到桌宠偏好文件的开关。
export const COMPANION_SWITCHES = Object.freeze(['snapEnabled', 'speechEnabled']);

// 首次升级保留旧开关。主角色只记录用户明确统一过的项目，离线实例下次加载也能同步。
export function normalizeState(input, primary) {
  if (input?.version !== 1) input = {};
  const state = {
    version: 1,
    scale: Number.isFinite(input.scale)
      ? clamp(input.scale, MIN_CHARACTER_SCALE, MAX_CHARACTER_SCALE)
      : DEFAULT_STATE.scale,
    placement: normalizePlacement(input.placement),
  };
  for (const key of COMPANION_SWITCHES) {
    const fallback = typeof primary?.[key] === 'boolean' ? primary[key] : DEFAULT_STATE[key];
    state[key] = typeof input[key] === 'boolean' && !primary?.sharedSwitches?.includes(key) ? input[key] : fallback;
  }
  // 只保留有明确布尔值的合法项目，附属角色不复制主角色的同步标记。
  if (!primary && Array.isArray(input.sharedSwitches)) {
    const keys = COMPANION_SWITCHES.filter(key => input.sharedSwitches.includes(key) && typeof input[key] === 'boolean');
    if (keys.length) state.sharedSwitches = keys;
  }
  return state;
}

// 分别校验两个轴，缺少任意一项时回退到默认位置。
function normalizePlacement(input) {
  if (!input || typeof input.displayId !== 'string' || !input.horizontal || !input.vertical) return null;
  const horizontal = normalizeAxis(input.horizontal);
  const vertical = normalizeAxis(input.vertical);
  return horizontal && vertical
    ? { displayId: input.displayId.slice(0, 80), horizontal, vertical }
    : null;
}

// 自由位置使用有限比例；边缘锚点只接受三个已知值。
function normalizeAxis(input) {
  if (!['start', 'end', null].includes(input.edge) || !Number.isFinite(input.ratio)) return null;
  return { edge: input.edge, ratio: clamp(input.ratio, 0, 1) };
}
