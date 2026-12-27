import { localizedFields } from './i18n.js';
// 前九段来自原项目，更新提示使用单独收录的音频。
export const AUDIO_SOURCE = Object.freeze({
  repository: 'https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget',
  commit: '5247dd6813d6e4430728f39ccc63d43cda046022',
  provenanceUrl:
    'https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/blob/5247dd6813d6e4430728f39ccc63d43cda046022/PROVENANCE.md',
});
export const AUDIO_FILES = Object.freeze([
  {
    id: 'ya1',
    label: 'audio-library.rubber-duck-press',
    sourceFile: 'Ya1.mp3',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/Ya1.mp3',
    bytes: 6370,
    gitBlob: 'a4a566f788042c18b9372f77fcaaaac44377f5d5',
    sha256: '0ad8f934ae5fa3cbd42745e086a56aa6532766618c6a620b860a795bdc7689f9',
    localFile: '0ad8f934ae5fa3cbd42745e086a56aa6.mp3',
  },
  {
    id: 'ya2',
    label: 'audio-library.rubber-duck-release',
    sourceFile: 'Ya2.mp3',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/Ya2.mp3',
    bytes: 2976,
    gitBlob: '77e9397beb69837fec05ca1cb02c30eff3b34763',
    sha256: '1a8998077e5e306c3088bb442ce36617261dd58200754f457469a520801c565b',
    localFile: '1a8998077e5e306c3088bb442ce36617.mp3',
  },
  {
    id: 'd1',
    label: 'audio-library.sound-1-press',
    sourceFile: 'D1.mp3',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/D1.mp3',
    bytes: 3294,
    gitBlob: '0bf91192d11b4923ad7e270457bdd5b2bf974f81',
    sha256: '626c0fb5dbfb2529331b98b80fa29961efbcbef6a454b36328481b61d8a0c7be',
    localFile: '626c0fb5dbfb2529331b98b80fa29961.mp3',
  },
  {
    id: 'd2',
    label: 'audio-library.sound-1-release',
    sourceFile: 'D2.mp3',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/D2.mp3',
    bytes: 4232,
    gitBlob: '3efbd5ad630fb510bbb726e4cf5fd27b1c32d18d',
    sha256: '8327a07da3ec17f42ec6dddec8f6e2862055c7bfa5e15e3908442c517fd0f22d',
    localFile: '8327a07da3ec17f42ec6dddec8f6e286.mp3',
  },
  {
    id: 'exp_orb',
    label: 'audio-library.experience-orb',
    sourceFile: 'minecraft-exp-orb.wav',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/minecraft-exp-orb.wav',
    bytes: 59488,
    gitBlob: '2d88f342d776ed980451c544711840b9fe819db0',
    sha256: 'aa96e35a3101b46de496271858e87214e7821a0a85316f6be1a001113ddec619',
    localFile: 'aa96e35a3101b46de496271858e87214.wav',
  },
  {
    id: 'end_a',
    label: 'audio-library.task-finish-sound',
    sourceFile: 'task-end-a.wav',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/task-end-a.wav',
    bytes: 319288,
    gitBlob: '3c1f768de0c1b5b23be798e2582f9f5a0bab4295',
    sha256: '6228bbe410658a18f06e5cd42cc055570c54905dd371cb971c0a0df88c47c417',
    localFile: '6228bbe410658a18f06e5cd42cc05557.wav',
  },
  {
    id: 'cost_a',
    label: 'audio-library.usage-alert',
    sourceFile: 'cost-default.wav',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/cost-default.wav',
    bytes: 248876,
    gitBlob: '44019d32ba8da20417ea59f8f94b6b5ad13982f6',
    sha256: '6a012baa5a035a07de4cbb67c5c41aa34fdd8086bd15543610643680282e5ebb',
    localFile: '6a012baa5a035a07de4cbb67c5c41aa3.wav',
  },
  {
    id: 'ask_a',
    label: 'audio-library.question-alert',
    sourceFile: 'ask-default.wav',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/ask-default.wav',
    bytes: 276524,
    gitBlob: '0dbf483b88af50f00ee0497c9d97380b633649b6',
    sha256: 'bef94817b67de4af7bd2edf65c74258d1ead7d538477459755e9855523923b1f',
    localFile: 'bef94817b67de4af7bd2edf65c74258d.wav',
  },
  {
    id: 'approve_a',
    label: 'audio-library.approval-alert',
    sourceFile: 'approve-default.wav',
    sourceUrl:
      'https://raw.githubusercontent.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/5247dd6813d6e4430728f39ccc63d43cda046022/assets/approve-default.wav',
    bytes: 304172,
    gitBlob: '08480a14ac6b529159d967ef82562be1dd80be49',
    sha256: 'b46fbb0e63b0808755cf8cbeebd1a1dd56574fc0d8eca5df9c22003304800f36',
    localFile: 'b46fbb0e63b0808755cf8cbeebd1a1dd.wav',
  },
  {
    id: 'update-chime',
    label: 'audio-library.update-alert',
    sourceFile: 'Wind Chime Gentle.mp3',
    sourceUrl: 'https://freesound.org/people/_natiKatz/sounds/530603/',
    bytes: 158804,
    sha256: 'ccdd117507dde03053e84d0544afa35149d73b1e332491e7396ac9fa6ad050fa',
    localFile: 'update.wav',
  },
].map((file) => localizedFields(file, 'label')));
// 旧版本保存的是点击音效组，迁移旧偏好和衔接原版录音时仍需识别这两对文件。
export const AUDIO_GROUPS = Object.freeze([
  { id: 'duck', label: 'audio-library.rubber-duck', press: 'ya1', release: 'ya2' },
  { id: 'fx1', label: 'audio-library.sound-1', press: 'd1', release: 'd2' },
].map((file) => localizedFields(file, 'label')));
export const DEFAULT_EVENT_SOUNDS = Object.freeze({
  press: 'ya1',
  release: 'ya2',
  complete: 'cost_a',
  error: 'end_a',
  question: 'ask_a',
  approval: 'approve_a',
  update: 'update-chime',
  quota: 'exp_orb',
});
export const RELEASE_LEAD_SECONDS = 0.04;

// 只允许音效清单中的标识，禁止将任意路径作为音频地址。
export function audioFile(id) {
  return AUDIO_FILES.find((file) => file.id === id) || null;
}

// 自定义编号由主进程分配，设置中始终只保存编号，文件名与用户输入的名称无关。
export function isCustomAudioId(id) {
  return typeof id === 'string' && /^clip-[a-f0-9]{32}$/.test(id);
}

// 播放器只接受清单内的原声或固定格式的本机片段。
export function audioUrl(id) {
  if (id === 'update-chime') return '/assets/chimes/update.wav';
  if (isCustomAudioId(id)) return `/assets/sound-library/${id}.wav`;
  const file = audioFile(id);
  return file ? `/assets/audio/${file.localFile}` : null;
}

// 独立选择优先；缺少选择的旧设置逐个事件继承原来的点击组或提醒音。
export function eventAudioId(event, settings) {
  if (!Object.hasOwn(DEFAULT_EVENT_SOUNDS, event)) return null;
  const selected = settings.eventSounds?.[event];
  if (isCustomAudioId(selected) || audioFile(selected)) return selected;
  if (event === 'press' || event === 'release') {
    const group = AUDIO_GROUPS.find((item) => item.id === settings.soundTheme);
    if (group) return group[event];
  }
  return DEFAULT_EVENT_SOUNDS[event];
}
