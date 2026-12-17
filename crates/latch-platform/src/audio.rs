use latch_core::experience::SoundProfile;
use latch_core::live::default_cache_dir;
use std::f32::consts::TAU;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;

const SAMPLE_RATE: u32 = 22_050;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundCue {
    KeyClick,
    DialTick,
    Error,
    Unlock,
    PianoNote(u8),
}

static PLAYER: OnceLock<Option<&'static str>> = OnceLock::new();

fn detect_audio_player() -> Option<&'static str> {
    *PLAYER.get_or_init(|| {
        for candidate in ["pw-play", "paplay", "aplay"] {
            let ok = Command::new("sh")
                .args(["-c", &format!("command -v {candidate} >/dev/null 2>&1")])
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                return Some(candidate);
            }
        }
        None
    })
}

/// G5: Saf Rust sentezli hafif isitsel geri bildirimi arka planda (non-blocking) calar.
pub fn play_cue(profile: SoundProfile, volume: f32, cue: SoundCue) {
    if profile == SoundProfile::Off && !matches!(cue, SoundCue::PianoNote(_)) {
        return;
    }
    let effective_profile = if profile == SoundProfile::Off {
        SoundProfile::Subtle
    } else {
        profile
    };
    let vol = volume.clamp(0.05, 1.0);
    let Some(player) = detect_audio_player() else {
        return;
    };

    thread::spawn(move || {
        let Some(wav_path) = ensure_cached_wav(effective_profile, vol, cue) else {
            return;
        };
        let mut cmd = Command::new(player);
        if player == "aplay" {
            cmd.arg("-q");
        }
        let _ = cmd
            .arg(&wav_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

fn ensure_cached_wav(profile: SoundProfile, volume: f32, cue: SoundCue) -> Option<PathBuf> {
    let dir = default_cache_dir().join("sounds");
    fs::create_dir_all(&dir).ok()?;
    let vol_bucket = (volume * 100.0).round() as u32;
    let cue_name = match cue {
        SoundCue::KeyClick => "key".to_owned(),
        SoundCue::DialTick => "dial".to_owned(),
        SoundCue::Error => "error".to_owned(),
        SoundCue::Unlock => "unlock".to_owned(),
        SoundCue::PianoNote(n) => format!("piano_{n}"),
    };
    let path = dir.join(format!(
        "{}_{}_{vol_bucket}.wav",
        profile.as_str(),
        cue_name
    ));
    if !path.is_file() {
        let wav = synthesize_wav(profile, volume, cue);
        fs::write(&path, wav).ok()?;
    }
    Some(path)
}

pub fn synthesize_wav(profile: SoundProfile, volume: f32, cue: SoundCue) -> Vec<u8> {
    let (dur_ms, freq_start, freq_end, square_mix): (u32, f32, f32, f32) = match (profile, cue) {
        (_, SoundCue::PianoNote(semitone)) => {
            // C4 = 261.63 Hz
            let f = 261.63 * 2.0_f32.powf(f32::from(semitone.min(24)) / 12.0);
            (190, f, f, 0.15)
        }
        (SoundProfile::Mechanical, SoundCue::KeyClick) => (22, 1350.0, 420.0, 0.35),
        (SoundProfile::Mechanical, SoundCue::DialTick) => (18, 1850.0, 920.0, 0.45),
        (SoundProfile::Mechanical, SoundCue::Error) => (180, 210.0, 130.0, 0.55),
        (SoundProfile::Mechanical, SoundCue::Unlock) => (160, 520.0, 780.0, 0.15),
        (SoundProfile::Retro, SoundCue::KeyClick) => (28, 920.0, 920.0, 0.90),
        (SoundProfile::Retro, SoundCue::DialTick) => (24, 1280.0, 1280.0, 0.90),
        (SoundProfile::Retro, SoundCue::Error) => (220, 240.0, 110.0, 0.95),
        (SoundProfile::Retro, SoundCue::Unlock) => (190, 440.0, 880.0, 0.85),
        (_, SoundCue::KeyClick) => (20, 680.0, 520.0, 0.0),
        (_, SoundCue::DialTick) => (16, 1100.0, 880.0, 0.0),
        (_, SoundCue::Error) => (150, 220.0, 160.0, 0.1),
        (_, SoundCue::Unlock) => (150, 480.0, 660.0, 0.0),
    };

    let sample_count = (SAMPLE_RATE * dur_ms / 1000).max(64) as usize;
    let data_bytes = (sample_count * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);

    // 44 baytlik standart RIFF/WAVE PCM basligi (16-bit mono)
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    let mut phase = 0.0_f32;
    let amp = volume.clamp(0.0, 1.0) * 14_000.0;
    for i in 0..sample_count {
        let progress = i as f32 / sample_count as f32;
        let freq = freq_start + (freq_end - freq_start) * progress;
        phase += TAU * freq / SAMPLE_RATE as f32;
        let sine = phase.sin();
        let square = if sine >= 0.0 { 1.0 } else { -1.0 };
        let wave = sine * (1.0 - square_mix) + square * square_mix;
        let attack = (progress * 18.0).min(1.0);
        let decay = (1.0 - progress).powf(1.6);
        let sample = (wave * attack * decay * amp)
            .round()
            .clamp(-32767.0, 32767.0) as i16;
        out.extend_from_slice(&sample.to_le_bytes());
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g5_synthesizer_produces_valid_wav_header() {
        let wav = synthesize_wav(SoundProfile::Mechanical, 0.7, SoundCue::KeyClick);
        assert!(wav.len() > 44);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
    }
}
