import test from 'node:test';
import assert from 'node:assert/strict';
import { CHARACTERS, characterById, characterByAsset } from '../web/src/shared/characters.js';
import { DRAGON_HAIRSTYLES, DRAGON_OUTFITS, dragonHairstyle, dragonOutfit } from '../web/src/shared/dragon-gear.js';

test('原装保留四款发型，旧发型配置安全回退到散发', () => {
  assert.deepEqual(DRAGON_HAIRSTYLES.map(hair => hair.id), ['loose','ponytail','twin-tails','double-buns']);
  for (const id of ['side-braid','straight-bangs']) assert.equal(dragonHairstyle(id).id,'loose');
});

test('只有内置发型的立绘可以使用龙娘表情', () => {
  assert.deepEqual(CHARACTERS.map(({ id }) => id), ['dragon']);
  for (const { image } of DRAGON_HAIRSTYLES) {
    assert.equal(characterByAsset(new URL('../web/' + image, import.meta.url).href)?.id, 'dragon');
  }
  for (const id of ['maro', 'kokkoro', 'kanna']) {
    assert.equal(characterById(id).id, 'dragon');
    assert.equal(characterByAsset(new URL('../web/assets/characters/' + id + '/idle.png', import.meta.url).href), null);
  }
  assert.equal(characterByAsset(new URL('../web/user-assets/123.png', import.meta.url).href), null);
});

test('星月礼服紧随白衣，未知服饰回退到白衣', () => {
  assert.deepEqual(DRAGON_OUTFITS.map(({ id }) => id),
    ['white', 'moonlit-gala', 'pumpkin-witch', 'crimson-count', 'mint-ghost']);
  assert.equal(dragonOutfit('plump-fish').id, 'white');
  assert.equal(dragonOutfit('moonlit-gala').name, '星月礼服');
  assert.equal(dragonOutfit('missing').id, 'white');
});
