// Web Audio API 7 种零文件现场合成提示音 + §8.5 关注等级分级音色解析

import type {
  DesktopSettings,
  MessageEntry,
  SoundId,
  UserConfig,
  WatchPriority,
} from "../types/domain";

type NoteSpec = readonly [
  type: OscillatorType,
  f0: number,
  f1: number,
  startSec: number,
  durationSec: number,
  peak: number,
];

export interface SoundDefinition {
  id: SoundId;
  label: string;
  notes: readonly NoteSpec[];
}

export const SOUNDS: readonly SoundDefinition[] = [
  {
    id: "ding",
    label: "清脆",
    notes: [["sine", 880, 1760, 0, 0.3, 0.9]],
  },
  {
    id: "double",
    label: "双响",
    notes: [
      ["sine", 1047, 1047, 0, 0.18, 0.8],
      ["sine", 1319, 1319, 0.15, 0.3, 0.8],
    ],
  },
  {
    id: "chime",
    label: "三连音",
    notes: [
      ["triangle", 1047, 1047, 0, 0.35, 0.9],
      ["triangle", 1319, 1319, 0.1, 0.35, 0.9],
      ["triangle", 1568, 1568, 0.2, 0.5, 0.9],
    ],
  },
  {
    id: "bell",
    label: "铜铃",
    notes: [
      ["sine", 660, 660, 0, 1.4, 0.7],
      ["sine", 1822, 1822, 0, 0.8, 0.3],
      ["sine", 3300, 3300, 0, 0.4, 0.15],
    ],
  },
  {
    id: "coin",
    label: "金币",
    notes: [
      ["square", 988, 988, 0, 0.09, 0.35],
      ["square", 1319, 1319, 0.08, 0.4, 0.35],
    ],
  },
  {
    id: "drop",
    label: "水滴",
    notes: [["sine", 1400, 320, 0, 0.18, 1.0]],
  },
  {
    id: "alert",
    label: "警报",
    notes: [
      ["square", 880, 880, 0, 0.14, 0.35],
      ["square", 660, 660, 0.15, 0.14, 0.35],
      ["square", 880, 880, 0.3, 0.14, 0.35],
      ["square", 660, 660, 0.45, 0.2, 0.35],
    ],
  },
];

let audioCtx: AudioContext | null = null;
let audioOut: DynamicsCompressorNode | null = null;

/** 播放合成提示音（volume 支持 0..100 百分比） */
export function playSound(soundId: string = "ding", volumePercent: number = 80): void {
  try {
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return;

    if (!audioCtx) {
      audioCtx = new AudioCtx();
      // 压缩器兜底：多音符叠加且音量拉满时不爆音
      audioOut = audioCtx.createDynamicsCompressor();
      audioOut.connect(audioCtx.destination);
    }

    if (audioCtx.state === "suspended") {
      void audioCtx.resume();
    }

    const vol = Math.max(0, Math.min(1, volumePercent / 100));
    if (vol <= 0 || !audioOut) return;

    const spec = SOUNDS.find((s) => s.id === soundId) ?? SOUNDS[0];
    const now = audioCtx.currentTime;

    for (const [type, f0, f1, t, dur, peak] of spec.notes) {
      const osc = audioCtx.createOscillator();
      const gain = audioCtx.createGain();
      osc.type = type;
      osc.frequency.setValueAtTime(f0, now + t);
      if (f1 !== f0) {
        osc.frequency.exponentialRampToValueAtTime(f1, now + t + Math.min(0.12, dur * 0.6));
      }
      gain.gain.setValueAtTime(0.0001, now + t);
      gain.gain.linearRampToValueAtTime(peak * vol, now + t + 0.005);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + t + dur);
      osc.connect(gain);
      gain.connect(audioOut);
      osc.start(now + t);
      osc.stop(now + t + dur + 0.02);
    }
  } catch {
    // 忽略浏览器音频上下文限制异常
  }
}

const PRIORITY_RANK: Record<WatchPriority, number> = {
  low: 0,
  normal: 1,
  high: 2,
};

/**
 * §8.5 分级提示音解析：
 * - 关闭声音或全批静音/隐藏时返回 null
 * - 同一批新动态按最高关注等级仅响 1 声
 * - 音色优先级：user.sound > desktop.priority_sounds[priority] > desktop.default_sound
 */
export function resolveBatchSound(
  entries: readonly MessageEntry[],
  users: readonly UserConfig[],
  desktop: DesktopSettings,
): string | null {
  if (!desktop.sound_enabled || desktop.sound_volume <= 0) return null;

  const userByName = new Map<string, UserConfig>();
  for (const u of users) {
    userByName.set(u.name, u);
  }

  let bestRank = -1;
  let bestSound: string | null = null;

  for (const entry of entries) {
    const u = userByName.get(entry.name);
    if (u && (u.mute || u.hidden)) continue;

    const priority: WatchPriority = u?.priority ?? "normal";
    const rank = PRIORITY_RANK[priority] ?? 1;
    if (rank > bestRank) {
      bestRank = rank;
      bestSound =
        (u?.sound && u.sound.trim()) ||
        desktop.priority_sounds?.[priority] ||
        desktop.default_sound ||
        "ding";
      if (bestRank === 2) break; // 已经是最高优先级，可提前结束
    }
  }

  return bestSound;
}
