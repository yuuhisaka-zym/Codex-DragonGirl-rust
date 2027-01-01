import { t } from '../shared/i18n.js';
import { CHARACTERS, characterById } from '../shared/characters.js';
import { DRAGON_GEAR, dragonEyeTone, dragonHairstyle, dragonOutfit } from '../shared/dragon-gear.js';
import { DOULONG, DRAGON_COS, dragonCos, equippedDragonCos, roleHornsVisible } from '../../src/shared/dragon-cos.js';
import { loadDragonPortrait, paintDragonPortrait } from './dragon-portrait.js';
import { EYE_ARTWORK } from '../shared/gaze.js';

const ASSET_ORIGIN = new URL('../../', import.meta.url).href;
const SVG_NS = 'http://www.w3.org/2000/svg';

// 连线落在各款发型都露出的部件上，发型连线指向刘海。
const GEAR_TARGETS = {
  horns: [385, 235],
  cos: [244, 568],
  eyes: [420, 746],
  hair: [1001, 444],
  clothes: [780, 1130],
};
const ORIGINAL_ROLE = DRAGON_GEAR.find(slot => slot.id === 'cos').choices[0];
const ORIGINAL_PARTS = new Set(['hair', 'eyes']);

// 分类卡和下方选项共用缩略图布局。
function gearView(className, tagName, item, label = item.name) {
  const tile = document.createElement(tagName);
  if (tagName === 'button') tile.type = 'button';
  tile.className = 'dragon-gear-item ' + className;
  const visual = document.createElement('span');
  visual.className = 'dragon-gear-visual';
  const image = document.createElement('img');
  image.alt = '';
  image.decoding = 'async';
  if (item.icon) image.src = ASSET_ORIGIN + item.icon;
  const name = document.createElement('span');
  name.textContent = label;
  visual.append(image);
  tile.append(visual, name);
  return { tile, visual, image, name };
}

// 连线作为卡片的装饰，延伸到立绘且不会拦截点击或键盘操作。
function addGearLink(tile) {
  const link = document.createElementNS(SVG_NS, 'svg');
  link.classList.add('dragon-slot-link');
  link.setAttribute('aria-hidden', 'true');
  link.setAttribute('focusable', 'false');
  const line = document.createElementNS(SVG_NS, 'polyline');
  const dot = document.createElementNS(SVG_NS, 'circle');
  dot.setAttribute('r', '3');
  link.append(line, dot);
  tile.append(link);
  return { link, line, dot };
}

// 共用两侧部件布局，选择内置角色后同步桌宠和对应的立绘。
export class CompanionConfigView {
  // 先创建角色按钮，打开配置页时才载入头像、立绘和部件缩略图。
  constructor(root, { selectCharacter, saveGear, toast }) {
    this.root = root;
    this.selectCharacter = selectCharacter;
    this.saveGear = saveGear;
    this.toast = toast;
    this.chooser = root.querySelector('#companion-chooser');
    this.wardrobe = root.querySelector('.dragon-wardrobe');
    this.columns = [root.querySelector('#dragon-equipment-left'), root.querySelector('#dragon-equipment-right')];
    this.picker = root.querySelector('.dragon-gear-picker');
    this.options = root.querySelector('#dragon-gear-options');
    this.previousPage = this.picker.querySelector('[data-page="previous"]');
    this.nextPage = this.picker.querySelector('[data-page="next"]');
    // 翻页和触控板滚动只浏览卡片，服饰选择继续由卡片本身提交。
    this.previousPage.addEventListener('click', () => this.pageOutfits(-1));
    this.nextPage.addEventListener('click', () => this.pageOutfits(1));
    this.options.addEventListener('scroll', () => this.updateOutfitPages(), { passive: true });
    this.options.addEventListener('keydown', (event) => this.focusChoice(event));
    new ResizeObserver(() => this.updateOutfitPages()).observe(this.picker);
    this.portrait = root.querySelector('#dragon-config-portrait');
    this.slots = new Map();
    this.characterButtons = new Map();
    for (const { id, name, avatar } of CHARACTERS) {
      const button = document.createElement('button');
      button.type = 'button';
      // 头像使用专用的小图，按钮直接用角色名字作为可访问名称。
      const image = document.createElement('img');
      image.alt = '';
      image.width = image.height = 28;
      image.decoding = 'async';
      image.loading = 'lazy';
      image.src = ASSET_ORIGIN + avatar;
      const label = document.createElement('span');
      label.textContent = name;
      button.append(image, label);
      // 选中状态由已保存的角色决定，点击时清除自定义原画覆盖。
      button.addEventListener('click', () => {
        if (button.getAttribute('aria-pressed') !== 'true') void this.commit(() => this.selectCharacter(id));
      });
      this.characterButtons.set(id, button);
      this.chooser.append(button);
    }
    new ResizeObserver(() => this.updateGearLinks()).observe(this.wardrobe);
  }

  // 打开页面时呈现已选角色，并收起上次展开的部件。
  open(settings) {
    this.showSlot(null);
    this.update(settings);
  }

  // 角色改变时重建部件卡，立绘和连线都以该角色的原生画幅定位。
  renderCharacter(character) {
    this.character = character;
    // 以当前预览角色为准，为头像小卡、部件卡和连线提供同一套配色。
    this.root.dataset.character = character.id;
    this.showSlot(null);
    this.slots.clear();
    for (const column of this.columns) column.replaceChildren();
    const { width, height } = EYE_ARTWORK;
    this.portrait.width = width;
    this.portrait.height = height;
    this.portrait.parentElement.style.aspectRatio = width + ' / ' + height;
    this.portrait.setAttribute('aria-label', t('companion-config.preview-for', { name: character.name }));
    delete this.portrait.dataset.asset;
    delete this.portrait.dataset.hairstyle;
    delete this.portrait.dataset.outfit;
    delete this.portrait.dataset.tone;
    delete this.portrait.dataset.cos;
    delete this.portrait.dataset.horns;
    this.eyeTone = undefined;
    this.preview = null;

    const gear = DRAGON_GEAR;
    for (const [index, slot] of gear.entries()) {
      const { tile, visual, image, name } = gearView('dragon-slot', 'button', slot.icon ? slot : slot.choices[0], slot.label);
      tile.dataset.slot = slot.id;
      tile.setAttribute('aria-controls', this.options.id);
      tile.setAttribute('aria-expanded', 'false');
      tile.addEventListener('click', () => {
        this.showSlot(this.activeSlot === slot ? null : slot);
        this.updateGear();
      });
      // 龙娘的瞳孔附加自选色标记，各款发型和服饰直接显示对应缩略图。
      if (slot.setting === 'dragonEyeId') {
        this.eyeSwatch = document.createElement('span');
        this.eyeSwatch.className = 'dragon-gear-swatch';
        this.eyeSwatch.hidden = true;
        this.eyeSwatch.setAttribute('aria-hidden', 'true');
        visual.append(this.eyeSwatch);
      }
      // 左列从上到下为龙角、角色、瞳孔，右列保留发型和服饰。
      const left = index < Math.ceil(gear.length / 2);
      this.columns[left ? 0 : 1].append(tile);
      this.slots.set(slot.id, { tile, image, name, ...addGearLink(tile), left, target: slot.target ?? GEAR_TARGETS[slot.id] });
    }
    this.updateGearLinks();
  }

  // 以卡片的内侧中点为起点，先水平引出，再折向对应部件。
  updateGearLinks() {
    const portrait = this.portrait.getBoundingClientRect();
    if (!portrait.width) return;
    const scale = portrait.width / this.portrait.width;
    for (const { tile, link, line, dot, left, target: [targetX, targetY] } of this.slots.values()) {
      if (tile.hidden) continue;
      const origin = link.getBoundingClientRect();
      const elbow = 0.75 * ((left ? portrait.left : portrait.right) - origin.left);
      const x = portrait.left - origin.left + targetX * scale;
      const y = portrait.top - origin.top + targetY * scale;
      line.setAttribute('points', `0,0 ${elbow},0 ${x},${y}`);
      dot.setAttribute('cx', x);
      dot.setAttribute('cy', y);
    }
  }

  // 同一时刻只展开一张卡，收起或换部件时丢弃未应用的瞳色预览。
  showSlot(slot) {
    this.slots.get(this.activeSlot?.id)?.tile.setAttribute('aria-expanded', 'false');
    this.activeSlot = slot;
    this.roleStep = 0;
    this.draftColor = null;
    this.picker.hidden = !slot;
    this.restoreRequired = ORIGINAL_PARTS.has(slot?.id) && !!equippedDragonCos(this.settings);
    this.canPage = slot?.id === 'cos' || slot?.id === 'clothes';
    this.picker.toggleAttribute('data-outfits', this.canPage);
    this.picker.toggleAttribute('data-roles', slot?.id === 'cos');
    this.picker.removeAttribute('data-paged');
    this.options.replaceChildren();
    this.color = null;
    this.choiceOptions = null;
    if (!slot) return;
    this.slots.get(slot.id).tile.setAttribute('aria-expanded', 'true');
    this.options.setAttribute('aria-label', t('companion-config.choose-part', { part: slot.label }));
    if (this.restoreRequired) {
      const hint = document.createElement('span');
      hint.textContent = t('companion-config.original-only', { part: slot.label });
      const restore = document.createElement('button');
      restore.type = 'button';
      restore.className = 'dragon-restore';
      restore.textContent = t('companion-config.restore-original');
      restore.addEventListener('click', () => void this.commit(() =>
        this.saveGear({ characterId: this.character.id, slotId: 'cos', itemId: ORIGINAL_ROLE.id })));
      this.options.append(hint, restore);
    } else if (slot.setting === 'dragonEyeId') {
      this.showEyeOptions(slot);
    } else {
      this.choiceOptions = new Map();
      for (const item of slot.choices) this.addGearOption(slot, item);
    }
    if (this.pending) this.setOptionsDisabled(true);
    if (this.canPage) {
      this.options.scrollTo({ left: 0, behavior: 'instant' });
      this.updateOutfitPages();
    }
  }

  // 按整行可用宽度判断是否需要箭头，按钮出现后再用实际视口计算两个端点。
  updateOutfitPages() {
    if (!this.canPage || !this.picker.clientWidth) return;
    const row = this.options;
    const paged = row.scrollWidth > this.picker.clientWidth + 1;
    const wasPaged = this.picker.hasAttribute('data-paged');
    this.picker.toggleAttribute('data-paged', paged);
    if (!paged) return;
    // 宽窗口原本能展示全部服饰，缩窄后让正在穿的那套继续可见。
    if (!wasPaged) {
      const selected = row.querySelector('[aria-pressed="true"]');
      if (selected) this.revealOutfit(selected);
    }
    const atStart = String(row.scrollLeft <= 1);
    const atEnd = String(row.scrollLeft + row.clientWidth >= row.scrollWidth - 1);
    if (this.previousPage.ariaDisabled !== atStart) this.previousPage.ariaDisabled = atStart;
    if (this.nextPage.ariaDisabled !== atEnd) this.nextPage.ariaDisabled = atEnd;
  }

  // 翻到相邻的一屏，最后一屏未排满时向左仍回到上一屏的起点。
  pageOutfits(direction) {
    const button = direction < 0 ? this.previousPage : this.nextPage;
    if (button.ariaDisabled === 'true') return;
    const row = this.options;
    const page = direction < 0
      ? Math.ceil((row.scrollLeft - 1) / row.clientWidth) - 1
      : Math.floor((row.scrollLeft + 1) / row.clientWidth) + 1;
    row.scrollTo({ left: page * row.clientWidth, behavior: 'instant' });
    this.updateOutfitPages();
  }

  // 仅在卡片越过可见边缘时横向滚动，保持预览在页面上的位置。
  revealOutfit(tile) {
    const box = tile.getBoundingClientRect(), viewport = this.options.getBoundingClientRect();
    if (box.left < viewport.left || box.right > viewport.right)
      tile.scrollIntoView({ block: 'nearest', inline: 'nearest', container: 'nearest', behavior: 'instant' });
  }

  // 方向键在卡片之间移动焦点，回车或空格沿用按钮原有的试穿操作。
  focusChoice(event) {
    if (!this.choiceOptions || event.altKey || event.ctrlKey || event.metaKey) return;
    const tile = event.target.closest('.dragon-gear-option');
    if (!tile) return;
    const neighbors = { ArrowLeft: tile.previousElementSibling, ArrowRight: tile.nextElementSibling,
      Home: this.options.firstElementChild, End: this.options.lastElementChild };
    if (!Object.hasOwn(neighbors, event.key)) return;
    event.preventDefault();
    const next = neighbors[event.key];
    if (next) {
      next.focus({ preventScroll: this.canPage });
      if (this.canPage) this.revealOutfit(next);
    }
  }

  // 发型和服饰共用键盘可操作的款式按钮，保存时只提交当前部件。
  addGearOption(slot, item) {
    const characterId = this.character.id;
    const { tile } = gearView('dragon-gear-option', 'button', item);
    tile.dataset.item = item.id;
    tile.addEventListener('click', () => {
      if (this.choiceOptions?.get(item.id) !== tile) return;
      if (slot.id === 'cos') this.chooseRole(item.id);
      else if (tile.getAttribute('aria-pressed') !== 'true')
        void this.commit(() => this.saveGear({ characterId, slotId: slot.id, itemId: item.id }));
    });
    this.choiceOptions.set(item.id, tile);
    this.options.append(tile);
  }

  // 按按钮触发顺序计数，重复点当前角色或上一笔仍在保存时也算一次。
  chooseRole(itemId) {
    if (this.settings.dragonDoulongUnlocked !== true && !this.unlockPending) {
      this.roleStep = itemId === DRAGON_COS[this.roleStep].id ? this.roleStep + 1
        : itemId === DRAGON_COS[0].id ? 1 : 0;
      if (this.roleStep === DRAGON_COS.length) {
        this.unlockPending = true;
        this.roleStep = 0;
      }
    }
    this.nextRole = itemId;
    if (!this.pending) void this.saveNextRole();
  }

  // 快速试穿只排队最后一次选择。解锁必须随 MiniMax 提交，不能被后续点击覆盖。
  async saveNextRole() {
    const unlock = this.unlockPending && this.settings.dragonDoulongUnlocked !== true;
    this.unlockPending = false;
    const itemId = unlock ? DRAGON_COS.at(-1).id : this.nextRole;
    if (this.nextRole === itemId) this.nextRole = null;
    if (!unlock && itemId === (equippedDragonCos(this.settings) ?? ORIGINAL_ROLE).id) return;
    const selection = { characterId: this.character.id, slotId: 'cos', itemId };
    if (unlock) selection.unlockDoulong = true;
    const saved = await this.commit(() => this.saveGear(selection));
    if (unlock && saved?.dragonDoulongUnlocked === true) {
      this.toast(t('companion-config.role-unlocked', { name: DOULONG.name }));
      const tile = this.choiceOptions?.get(DOULONG.id);
      if (tile) this.revealOutfit(tile);
    }
  }

  // 原色卡可一键恢复紫瞳，自选色卡单独打开原生调色板。
  showEyeOptions(slot) {
    const [original, custom] = slot.choices;
    const { tile: preset } = gearView('dragon-gear-option', 'button', original);
    preset.addEventListener('click', () => {
      if (preset.getAttribute('aria-pressed') !== 'true')
        void this.commit(() => this.saveGear({ slotId: slot.id, itemId: original.id }));
    });

    const picker = document.createElement('label');
    picker.className = 'dragon-gear-item dragon-gear-option dragon-color-picker';
    const chip = document.createElement('span');
    chip.className = 'dragon-color-chip';
    chip.setAttribute('aria-hidden', 'true');
    const name = document.createElement('span');
    name.textContent = custom.name;
    const input = document.createElement('input');
    input.id = 'dragon-eye-color';
    input.type = 'color';
    // 拖动时更新立绘，选定颜色时直接应用到桌宠。
    input.addEventListener('input', () => {
      if (this.color?.input !== input) return;
      this.draftColor = input.value;
      this.updateGear();
    });
    input.addEventListener('change', () => {
      if (this.color?.input === input)
        void this.commit(() => this.saveGear({ slotId: slot.id, itemId: custom.id, color: input.value }));
    });
    picker.append(chip, name, input);
    this.options.append(preset, picker);
    this.color = { preset, picker, chip, input };
  }

  // 原画和部件数据不随语言变化，头像标签和当前部件卡重新取用译文。
  translate() {
    for (const { id, name } of CHARACTERS) {
      const button = this.characterButtons.get(id);
      button.querySelector('span').textContent = name;
    }
    if (this.character) this.renderCharacter(this.character);
    if (this.settings) this.update(this.settings);
  }

  // 角色设置的推送同步选中状态，额度推送不重建部件控件。
  update(settings) {
    this.settings = settings;
    const character = characterById(settings.characterId);
    if (this.character !== character) this.renderCharacter(character);
    for (const [id, button] of this.characterButtons) {
      const pressed = String(id === character.id && !settings.characterAsset);
      if (button.getAttribute('aria-pressed') !== pressed) button.setAttribute('aria-pressed', pressed);
    }
    this.updateGear();
  }

  // 发型和服饰的分类卡跟随当前穿戴的部件。
  updateChoice(slotId, item) {
    const image = this.slots.get(slotId).image;
    const icon = ASSET_ORIGIN + item.icon;
    if (image.src !== icon) image.src = icon;
    this.updateSelection(slotId, item.id);
  }

  // 只有展开的那一组需要同步选中状态。
  updateSelection(slotId, selectedId) {
    if (this.activeSlot?.id !== slotId || !this.choiceOptions) return;
    for (const [id, tile] of this.choiceOptions) {
      const selected = id === selectedId;
      if (tile.getAttribute('aria-pressed') === String(selected)) continue;
      tile.toggleAttribute('data-selected', selected);
      tile.setAttribute('aria-pressed', String(selected));
      if (selected && this.canPage) this.revealOutfit(tile);
    }
  }

  // 独立读取发型、服饰和瞳色，让换装与调色共用同一张试穿预览。
  updateGear() {
    const settings = this.settings;
    const cos = equippedDragonCos(settings);
    const dragonHornsVisible = roleHornsVisible(cos, settings.dragonHornsVisible);
    // 即使角色切换来自其他窗口，也要收起当前造型不可用的选项。
    if (this.activeSlot?.id === (cos ? 'clothes' : 'horns')) this.showSlot(null);
    const horns = this.slots.get('horns');
    if (horns.tile.disabled !== !cos) {
      horns.tile.disabled = !cos;
      horns.tile.title = cos ? '' : t('companion-config.fixed-horns-hint');
    }
    const clothes = this.slots.get('clothes');
    if (clothes.tile.disabled !== !!cos) {
      clothes.tile.disabled = !!cos;
      clothes.name.textContent = t(cos ? 'companion-config.fixed-outfit' : 'companion-config.outfit');
      clothes.tile.title = cos ? t('companion-config.fixed-hint') : '';
    }
    if (ORIGINAL_PARTS.has(this.activeSlot?.id) && this.restoreRequired !== !!cos)
      this.showSlot(this.activeSlot);
    this.wardrobe.toggleAttribute('data-role-active', !!cos);
    horns.tile.toggleAttribute('data-hidden-horns', !dragonHornsVisible);
    this.updateSelection('horns', dragonHornsVisible ? 'show' : 'hide');
    // 只在已解锁且展开角色栏时创建新卡片，保留原有按钮和键盘焦点。
    if (this.activeSlot?.id === 'cos') {
      const shown = this.choiceOptions.has(DOULONG.id);
      if (!shown && settings.dragonDoulongUnlocked === true) {
        this.addGearOption(this.activeSlot, DOULONG);
        this.updateOutfitPages();
      } else if (shown && settings.dragonDoulongUnlocked !== true) {
        this.showSlot(this.activeSlot);
      }
    }
    this.updateChoice('cos', cos ?? ORIGINAL_ROLE);
    const role = this.slots.get('cos').tile;
    const roleName = (cos ?? ORIGINAL_ROLE).name;
    if (role.title !== roleName) role.title = roleName;
    const hairstyle = dragonHairstyle(settings.dragonHairstyleId);
    const outfit = dragonOutfit(settings.dragonOutfitId);
    this.updateChoice('hair', hairstyle);
    this.updateChoice('clothes', outfit);
    const savedTone = dragonEyeTone(settings);
    if (this.eyeTone !== savedTone) {
      this.eyeTone = savedTone;
      this.eyeSwatch.hidden = savedTone === null;
      if (savedTone !== null) this.eyeSwatch.style.backgroundColor = savedTone;
    }
    const tone = cos ? null : this.draftColor ?? savedTone;
    if (this.color) {
      const { preset, picker, chip, input } = this.color;
      const value = tone ?? settings.dragonEyeColor;
      if (this.color.value !== value) {
        this.color.value = value;
        if (input.value !== value) input.value = value;
        chip.style.backgroundColor = value;
      }
      if (this.color.tone !== tone) {
        this.color.tone = tone;
        preset.toggleAttribute('data-selected', tone === null);
        preset.setAttribute('aria-pressed', String(tone === null));
        picker.toggleAttribute('data-selected', tone !== null);
      }
    }
    this.queuePreview({ image: hairstyle.image, hairstyle, outfit, tone,
      dragonCosId: cos?.id ?? ORIGINAL_ROLE.id, dragonHornsVisible });
  }

  // 同一帧多次调色时只排队最后一个立绘请求。
  queuePreview(preview) {
    if (this.preview?.image === preview.image && this.preview.outfit === preview.outfit &&
      this.preview.dragonCosId === preview.dragonCosId && this.preview.dragonHornsVisible === preview.dragonHornsVisible &&
      this.preview.tone === preview.tone) return;
    this.preview = preview;
    cancelAnimationFrame(this.previewFrame);
    this.previewFrame = requestAnimationFrame(() => void this.updatePortrait(preview));
  }

  // 切换角色或装备时只绘制最新的立绘请求，保留原画透明像素。
  async updatePortrait(preview) {
    const { image, hairstyle, outfit, tone, dragonCosId, dragonHornsVisible } = preview;
    const asset = ASSET_ORIGIN + image;
    try {
      const portrait = await loadDragonPortrait(asset, outfit, { preview: true, dragonCosId, dragonHornsVisible });
      if (this.preview !== preview) return;
      paintDragonPortrait(this.portrait, portrait, tone);
      this.portrait.dataset.hairstyle = hairstyle.id;
      this.portrait.dataset.outfit = outfit.id;
      this.portrait.dataset.tone = tone ?? 'original';
      this.portrait.dataset.cos = dragonCosId;
      this.portrait.dataset.horns = dragonHornsVisible ? 'show' : 'hide';
      this.portrait.dataset.asset = ASSET_ORIGIN + (dragonCos(dragonCosId)?.image ?? image);
    } catch {
      if (this.preview === preview) {
        this.preview = null;
        this.toast(t('companion-config.unavailable-preview', { name: this.character.name }));
      }
    }
  }

  // 角色栏可连续试穿，其他部件保存期间暂不可用，保留亮度和键盘焦点。
  setOptionsDisabled(disabled) {
    const buttons = this.activeSlot?.id === 'cos' ? [] : this.options.querySelectorAll('button');
    for (const button of [...this.characterButtons.values(), ...buttons]) {
      if (disabled) button.setAttribute('aria-disabled', 'true');
      else button.removeAttribute('aria-disabled');
    }
    // 原生调色板暂时禁止打开，避免保存期间编辑另一种颜色。
    if (this.color) this.color.input.disabled = disabled;
  }

  // 角色和部件共用保存顺序，避免快速点击后旧请求覆盖当前选择。
  async commit(save) {
    if (this.pending) return;
    this.pending = true;
    this.setOptionsDisabled(true);
    this.options.setAttribute('aria-busy', 'true');
    try {
      const settings = await save();
      this.draftColor = null;
      this.update(settings);
      return settings;
    } catch {
      // 保存失败时撤回预览，具体错误由命令入口显示。
      this.draftColor = null;
      this.update(this.settings);
    } finally {
      this.pending = false;
      this.setOptionsDisabled(false);
      this.options.removeAttribute('aria-busy');
      if (this.nextRole) void this.saveNextRole();
    }
  }
}
