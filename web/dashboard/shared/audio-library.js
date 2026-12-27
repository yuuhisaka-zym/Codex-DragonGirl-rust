// 管理页和挂件共用内置音效清单。管理页只允许试听打包的音效。
import { audioUrl as assetUrl, isCustomAudioId } from '../../src/shared/audio-library.js';
export * from '../../src/shared/audio-library.js';

export function audioUrl(id) {
  return isCustomAudioId(id) ? null : assetUrl(id);
}
