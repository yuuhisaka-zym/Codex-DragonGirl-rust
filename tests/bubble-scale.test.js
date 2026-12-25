import assert from 'node:assert/strict';
import test from 'node:test';
import { bubbleDimensions, characterSize, placeBubble } from '../web/src/shared/geometry.js';

const desktop = { x: -1920, y: -160, width: 1920, height: 1040 };

test('跟随保留小字号保护，固定气泡档位不随龙娘大小改变', () => {
  for (const mode of [undefined, 'auto', 0, 99]) {
    assert.equal(bubbleDimensions(130, desktop, mode).scale, 0.8);
    assert.equal(bubbleDimensions(390, desktop, mode).scale, 1.5);
  }
  for (const [scale, width, height] of [[1, 242, 204], [1.25, 303, 255], [1.5, 363, 306]]) {
    for (const petWidth of [130, 156, 260, 390]) {
      assert.deepEqual(bubbleDimensions(petWidth, desktop, scale), { width, height, scale });
    }
  }
});

test('固定气泡在负坐标屏幕的四角自动翻转，窄屏临时限幅', () => {
  const narrow = { x: -240, y: -130, width: 210, height: 144 };
  for (const area of [desktop, narrow]) {
    for (const scale of [0.5, 1, 1.5]) {
      const pet = characterSize(scale, area);
      const size = bubbleDimensions(pet.width, area, 1.5);
      for (const x of [area.x, area.x + area.width - pet.width]) {
        for (const y of [area.y, area.y + area.height - pet.height]) {
          const { bounds, side, horizontal, tailX } = placeBubble({ ...pet, x, y }, area, size);
          assert.ok(bounds.x >= area.x + 4 && bounds.x + bounds.width <= area.x + area.width - 4);
          assert.ok(bounds.y >= area.y + 4 && bounds.y + bounds.height <= area.y + area.height - 4);
          assert.ok(tailX > 0 && tailX < bounds.width);
          if (area === desktop) {
            assert.equal(horizontal, x === area.x ? 'right' : 'left');
            assert.equal(side, y === area.y ? 'below' : 'above');
          }
        }
      }
    }
  }
  assert.equal(bubbleDimensions(130, narrow, 1.5).height, 136);
  assert.equal(bubbleDimensions(130, desktop, 1.5).height, 306);
});
