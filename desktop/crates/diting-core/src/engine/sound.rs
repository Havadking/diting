//! 7 种零文件现场波形合成提示音 + 关注等级分级音色解析（基于 `rodio`）。
//!
//! 完整复刻原前端 `web/app.js` / `desktop/src/utils/sound.ts` 的 7 种音色：
//! `ding`（清脆）、`double`（双响）、`chime`（三连音）、`bell`（铜铃）、
//! `coin`（金币）、`drop`（水滴）、`alert`（警报）。

use std::f32::consts::PI;

use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, Sink};

use crate::models::{DesktopSettings, MessageEntry, UserConfig, WatchPriority};

const SAMPLE_RATE: u32 = 44_100;

#[derive(Debug, Clone, Copy)]
enum WaveKind {
    Sine,
    Triangle,
    Square,
}

#[derive(Debug, Clone, Copy)]
struct NoteSpec {
    wave: WaveKind,
    f0: f32,
    f1: f32,
    start_sec: f32,
    duration_sec: f32,
    peak: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct SoundDefinition {
    pub id: &'static str,
    pub label: &'static str,
    notes: &'static [NoteSpec],
}

const NOTE_DING: &[NoteSpec] = &[NoteSpec {
    wave: WaveKind::Sine,
    f0: 880.0,
    f1: 1760.0,
    start_sec: 0.0,
    duration_sec: 0.30,
    peak: 0.9,
}];

const NOTE_DOUBLE: &[NoteSpec] = &[
    NoteSpec {
        wave: WaveKind::Sine,
        f0: 1047.0,
        f1: 1047.0,
        start_sec: 0.0,
        duration_sec: 0.18,
        peak: 0.8,
    },
    NoteSpec {
        wave: WaveKind::Sine,
        f0: 1319.0,
        f1: 1319.0,
        start_sec: 0.15,
        duration_sec: 0.30,
        peak: 0.8,
    },
];

const NOTE_CHIME: &[NoteSpec] = &[
    NoteSpec {
        wave: WaveKind::Triangle,
        f0: 1047.0,
        f1: 1047.0,
        start_sec: 0.0,
        duration_sec: 0.35,
        peak: 0.9,
    },
    NoteSpec {
        wave: WaveKind::Triangle,
        f0: 1319.0,
        f1: 1319.0,
        start_sec: 0.10,
        duration_sec: 0.35,
        peak: 0.9,
    },
    NoteSpec {
        wave: WaveKind::Triangle,
        f0: 1568.0,
        f1: 1568.0,
        start_sec: 0.20,
        duration_sec: 0.50,
        peak: 0.9,
    },
];

const NOTE_BELL: &[NoteSpec] = &[
    NoteSpec {
        wave: WaveKind::Sine,
        f0: 660.0,
        f1: 660.0,
        start_sec: 0.0,
        duration_sec: 1.40,
        peak: 0.7,
    },
    NoteSpec {
        wave: WaveKind::Sine,
        f0: 1822.0,
        f1: 1822.0,
        start_sec: 0.0,
        duration_sec: 0.80,
        peak: 0.3,
    },
    NoteSpec {
        wave: WaveKind::Sine,
        f0: 3300.0,
        f1: 3300.0,
        start_sec: 0.0,
        duration_sec: 0.40,
        peak: 0.15,
    },
];

const NOTE_COIN: &[NoteSpec] = &[
    NoteSpec {
        wave: WaveKind::Square,
        f0: 988.0,
        f1: 988.0,
        start_sec: 0.0,
        duration_sec: 0.09,
        peak: 0.35,
    },
    NoteSpec {
        wave: WaveKind::Square,
        f0: 1319.0,
        f1: 1319.0,
        start_sec: 0.08,
        duration_sec: 0.40,
        peak: 0.35,
    },
];

const NOTE_DROP: &[NoteSpec] = &[NoteSpec {
    wave: WaveKind::Sine,
    f0: 1400.0,
    f1: 320.0,
    start_sec: 0.0,
    duration_sec: 0.18,
    peak: 1.0,
}];

const NOTE_ALERT: &[NoteSpec] = &[
    NoteSpec {
        wave: WaveKind::Square,
        f0: 880.0,
        f1: 880.0,
        start_sec: 0.0,
        duration_sec: 0.14,
        peak: 0.35,
    },
    NoteSpec {
        wave: WaveKind::Square,
        f0: 660.0,
        f1: 660.0,
        start_sec: 0.15,
        duration_sec: 0.14,
        peak: 0.35,
    },
    NoteSpec {
        wave: WaveKind::Square,
        f0: 880.0,
        f1: 880.0,
        start_sec: 0.30,
        duration_sec: 0.14,
        peak: 0.35,
    },
    NoteSpec {
        wave: WaveKind::Square,
        f0: 660.0,
        f1: 660.0,
        start_sec: 0.45,
        duration_sec: 0.20,
        peak: 0.35,
    },
];

pub const SOUNDS: &[SoundDefinition] = &[
    SoundDefinition {
        id: "ding",
        label: "清脆",
        notes: NOTE_DING,
    },
    SoundDefinition {
        id: "double",
        label: "双响",
        notes: NOTE_DOUBLE,
    },
    SoundDefinition {
        id: "chime",
        label: "三连音",
        notes: NOTE_CHIME,
    },
    SoundDefinition {
        id: "bell",
        label: "铜铃",
        notes: NOTE_BELL,
    },
    SoundDefinition {
        id: "coin",
        label: "金币",
        notes: NOTE_COIN,
    },
    SoundDefinition {
        id: "drop",
        label: "水滴",
        notes: NOTE_DROP,
    },
    SoundDefinition {
        id: "alert",
        label: "警报",
        notes: NOTE_ALERT,
    },
];

/// 按音色 id 与音量（0..=100）合成单声道 PCM 采样。
pub fn synthesize_sound(sound_id: &str, volume_percent: u8) -> Vec<f32> {
    let vol = (f32::from(volume_percent.min(100)) / 100.0).clamp(0.0, 1.0);
    if vol <= 0.0 {
        return Vec::new();
    }

    let spec = SOUNDS
        .iter()
        .find(|s| s.id == sound_id)
        .unwrap_or(&SOUNDS[0]);

    let total_sec = spec
        .notes
        .iter()
        .map(|n| n.start_sec + n.duration_sec)
        .fold(0.0_f32, f32::max);
    let total_samples = ((total_sec + 0.02) * SAMPLE_RATE as f32).ceil() as usize;
    let mut buf = vec![0.0_f32; total_samples];

    for note in spec.notes {
        let start_idx = (note.start_sec * SAMPLE_RATE as f32).round() as usize;
        let len = (note.duration_sec * SAMPLE_RATE as f32).round() as usize;
        let ramp_sec = (note.duration_sec * 0.6).min(0.12).max(0.001);
        let attack_sec = 0.005_f32;
        let mut phase = 0.0_f32;

        for i in 0..len {
            let idx = start_idx + i;
            if idx >= buf.len() {
                break;
            }
            let t = i as f32 / SAMPLE_RATE as f32;
            let freq = if (note.f1 - note.f0).abs() > 0.01 {
                let ratio = (t / ramp_sec).clamp(0.0, 1.0);
                note.f0 * (note.f1 / note.f0).powf(ratio)
            } else {
                note.f0
            };

            phase += 2.0 * PI * freq / SAMPLE_RATE as f32;
            if phase > 2.0 * PI {
                phase -= 2.0 * PI;
            }

            let raw_wave = match note.wave {
                WaveKind::Sine => phase.sin(),
                WaveKind::Triangle => {
                    let norm = phase / (2.0 * PI);
                    4.0 * (norm - 0.5).abs() - 1.0
                }
                WaveKind::Square => {
                    if phase < PI {
                        1.0
                    } else {
                        -1.0
                    }
                }
            };

            let env = if t < attack_sec {
                t / attack_sec
            } else {
                let decay_t = (t - attack_sec) / (note.duration_sec - attack_sec).max(0.001);
                (1.0_f32 - decay_t).clamp(0.0, 1.0).powf(2.2)
            };

            buf[idx] += raw_wave * note.peak * vol * env * 0.65;
        }
    }

    // 软限幅，避免多音符叠加爆音
    for s in &mut buf {
        *s = s.tanh();
    }
    buf
}

/// 在后台线程异步播放提示音，绝不阻塞调用线程。
pub fn play_sound_async(sound_id: &str, volume_percent: u8) {
    let samples = synthesize_sound(sound_id, volume_percent);
    if samples.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("diting-sound".to_string())
        .spawn(move || {
            if let Ok((_stream, handle)) = OutputStream::try_default() {
                if let Ok(sink) = Sink::try_new(&handle) {
                    let source = SamplesBuffer::new(1, SAMPLE_RATE, samples);
                    sink.append(source);
                    sink.sleep_until_end();
                }
            }
        });
}

/// 按本批新增动态中所有未静音用户的最高关注等级解析最终应播提示音。
///
/// 若全部用户都已静音/隐藏或全局关闭提示音，返回 `None`。
pub fn resolve_batch_sound(
    items: &[MessageEntry],
    users: &[UserConfig],
    desktop: &DesktopSettings,
) -> Option<String> {
    if !desktop.sound_enabled || items.is_empty() {
        return None;
    }

    let mut best: Option<(WatchPriority, String)> = None;

    for item in items {
        let user = users.iter().find(|u| u.name == item.name);
        if let Some(u) = user {
            if u.mute || u.hidden {
                continue;
            }
            let prio = u.priority;
            let chosen = u.sound.clone().unwrap_or_else(|| match prio {
                WatchPriority::High => desktop.priority_sounds.high.clone(),
                WatchPriority::Normal => desktop.priority_sounds.normal.clone(),
                WatchPriority::Low => desktop.priority_sounds.low.clone(),
            });
            match &best {
                Some((best_p, _)) if prio <= *best_p => {}
                _ => best = Some((prio, chosen)),
            }
        } else {
            let prio = WatchPriority::Normal;
            if best.is_none() {
                best = Some((prio, desktop.default_sound.clone()));
            }
        }
    }

    best.map(|(_, id)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_synthesize_all_sounds_non_empty_and_bounded() {
        for def in SOUNDS {
            let pcm = synthesize_sound(def.id, 80);
            assert!(!pcm.is_empty(), "sound {} should produce samples", def.id);
            assert!(
                pcm.iter().all(|s| s.is_finite() && *s >= -1.0 && *s <= 1.0),
                "sound {} samples out of bounds",
                def.id
            );
        }
        assert!(synthesize_sound("ding", 0).is_empty());
    }
}
