// Role portraits, the horn toggle and the reduced set of hairstyles belong
// to this distribution. A legacy import must keep both views on the same set.
const localFiles = new Set([
  'shared/dragon-gear.js', 'shared/dragon-cos.js',
  'renderer/dragon-config.css', 'renderer/companion-config.js',
  'renderer/dragon-portrait.js', 'renderer/dragon-horns.js', 'renderer/role-eyelids.js',
  'renderer/role-eye-shapes.js', 'renderer/role-fringes.js',
  'renderer/character.js', 'renderer/white-art.js', 'renderer/white-blink.js',
  'renderer/white-eye-shapes.js', 'renderer/white-sad.js', 'renderer/eyes.js',
]);
export const localWardrobeFile = path => localFiles.has(path.replace(/^src\//, ''));

export function includeAsset(path) {
  if (!path.startsWith('assets/characters/')) return true;
  return !/side-braid|straight-bangs|-short\.webp$|\/previews\//.test(path)
    && !/pine-plaid|midnight-duffle|gingerbread-baker|milk-lamb|berry-lamb|plump-fish/.test(path);
}

export function keepWardrobeNames(messages, local) {
  const wardrobe = /^(dragon-gear\.|companion-config\.|dashboard\.dragon-appearance$|ui\.(previous|next)-outfits$)/;
  for (const key of Object.keys(messages)) if (wardrobe.test(key)) delete messages[key];
  for (const [key, value] of Object.entries(local)) if (wardrobe.test(key)) messages[key] = value;
}
