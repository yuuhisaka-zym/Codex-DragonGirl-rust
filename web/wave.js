// This page lives only for one wave. The renderer and its clock are upstream's.
import { PRAYER_PALM } from './src/shared/prayer-wave.js';

const { invoke } = window.__TAURI__.core;
let draw;
let pet;
function updateOrigin() {
  if (!pet) return;
  // Physical coordinates have already been normalized to the host rectangle.
  // Convert to the current CSS viewport, including after a monitor/DPI change.
  const clamp = x => Math.min(1, Math.max(0, x));
  draw({
    title:'祈祷波纹',
    x:clamp(pet.left + pet.width * PRAYER_PALM.x) * innerWidth,
    y:clamp(pet.top + pet.height * PRAYER_PALM.y) * innerHeight
  });
}

window.dragonGirl = Object.freeze({
  onPrayerWave(callback) { draw = callback; },
  prayerWaveFinished() { pet = null; void invoke('wave_finished'); }
});
await import('./src/renderer/prayer-wave.js');
await window.__TAURI__.event.listen('wave-origin', ({payload}) => {
  pet = payload;
  updateOrigin();
});
window.addEventListener('resize',updateOrigin);
await invoke('wave_ready');
