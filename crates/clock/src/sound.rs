//! Reproducción y síntesis ligera de tonos de alarma y temporizador.
//!
//! Genera en memoria un WAV PCM con armónicos suaves tipo campana/marimba para cada tono del
//! catálogo (sin dependencias externas de audio) y lo reproduce con `pw-play` o `paplay`.

use crate::model::{SOUNDS, SOUND_NONE_ID};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

static ACTIVE_PLAYER: Mutex<Option<ActiveSound>> = Mutex::new(None);

struct ActiveSound {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

/// Detiene cualquier tono de vista previa, alarma o temporizador en curso.
pub fn stop_all() {
    if let Ok(mut guard) = ACTIVE_PLAYER.lock() {
        if let Some(active) = guard.take() {
            active.stop.store(true, Ordering::SeqCst);
            if let Ok(mut ch) = active.child.lock() {
                if let Some(mut child) = ch.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }
}

/// Reproduce una vista previa única del tono elegido.
pub fn preview(sound_id: &str) {
    play_internal(sound_id, false);
}

/// Reproduce el tono en bucle suave (para alarma o temporizador que ha sonado) hasta `stop_all()`.
pub fn play_ringing(sound_id: &str) {
    play_internal(sound_id, true);
}

fn play_internal(sound_id: &str, repeat: bool) {
    stop_all();
    if sound_id == SOUND_NONE_ID {
        return;
    }
    let Some(path) = ensure_wav_file(sound_id) else {
        return;
    };

    let stop = Arc::new(AtomicBool::new(false));
    let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
    if let Ok(mut guard) = ACTIVE_PLAYER.lock() {
        *guard = Some(ActiveSound {
            stop: stop.clone(),
            child: child_slot.clone(),
        });
    }

    std::thread::spawn(move || {
        let max_loops = if repeat { 24 } else { 1 };
        for i in 0..max_loops {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            if i > 0 {
                for _ in 0..10 {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
            }
            let spawned = spawn_player(&path);
            let Some(child) = spawned else {
                break;
            };
            if let Ok(mut slot) = child_slot.lock() {
                *slot = Some(child);
            }
            loop {
                if stop.load(Ordering::SeqCst) {
                    if let Ok(mut slot) = child_slot.lock() {
                        if let Some(mut c) = slot.take() {
                            let _ = c.kill();
                            let _ = c.wait();
                        }
                    }
                    return;
                }
                let finished = if let Ok(mut slot) = child_slot.lock() {
                    if let Some(c) = slot.as_mut() {
                        matches!(c.try_wait(), Ok(Some(_)) | Err(_))
                    } else {
                        true
                    }
                } else {
                    true
                };
                if finished {
                    if let Ok(mut slot) = child_slot.lock() {
                        slot.take();
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
    });
}

fn spawn_player(path: &PathBuf) -> Option<Child> {
    let candidates: &[(&str, &[&str])] = &[
        ("pw-play", &[]),
        ("paplay", &[]),
        ("aplay", &["-q"]),
    ];
    for (bin, extra) in candidates {
        let mut cmd = Command::new(bin);
        cmd.args(*extra)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(child) = cmd.spawn() {
            return Some(child);
        }
    }
    None
}

fn ensure_wav_file(sound_id: &str) -> Option<PathBuf> {
    let def = SOUNDS.iter().find(|s| s.id == sound_id).unwrap_or(&SOUNDS[0]);
    if def.notes.is_empty() {
        return None;
    }
    let dir = std::env::temp_dir().join("malus-de-clock-sounds");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{}.wav", def.id));
    if path.is_file() {
        return Some(path);
    }
    let wav = synthesize_wav(def.notes, def.step_ms);
    let tmp = path.with_extension("wav.tmp");
    if std::fs::write(&tmp, &wav).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        Some(path)
    } else {
        None
    }
}

/// Sintetiza una frase musical cálida (seno fundamental + 2.º y 3.º armónicos con envolvente de campana).
fn synthesize_wav(notes: &[(f32, f32)], step_ms: u32) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    let step_samples = (SAMPLE_RATE * step_ms / 1000) as usize;
    let tail_samples = (SAMPLE_RATE * 450 / 1000) as usize;
    let total_samples = notes.len() * step_samples + tail_samples;
    let mut mix = vec![0.0f32; total_samples];

    for (idx, &(freq, amp)) in notes.iter().enumerate() {
        let start = idx * step_samples;
        let note_len = step_samples + tail_samples;
        for i in 0..note_len {
            let pos = start + i;
            if pos >= total_samples {
                break;
            }
            let t = i as f32 / SAMPLE_RATE as f32;
            let attack = (t / 0.008).min(1.0);
            let decay = (-t * 5.2).exp();
            let env = attack * decay * amp * 0.42;
            let tau = std::f32::consts::TAU * freq * t;
            let sample = 0.72 * tau.sin()
                + 0.20 * (2.0 * tau).sin() * (-t * 8.0).exp()
                + 0.08 * (3.0 * tau).sin() * (-t * 11.0).exp();
            mix[pos] += sample * env;
        }
    }

    let data_bytes = (total_samples * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for s in mix {
        let clamped = (s.clamp(-0.98, 0.98) * 32767.0) as i16;
        out.extend_from_slice(&clamped.to_le_bytes());
    }
    out
}
