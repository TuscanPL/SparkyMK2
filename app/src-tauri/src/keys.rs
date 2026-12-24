//! Plays a pad's sample at other pitches on this computer, for the pattern editor's Keys
//! view.
//!
//! The unit cannot be asked for a pitch live: MIDI channel 16 only plays chromatically
//! once the unit is switched to chromatic mode by hand, and a pad has one Pitch setting.
//! But a chromatic note in a pattern is just the sample at 2^(semitones/12) speed with
//! linear interpolation: for a pad with Vinyl on, a pattern rendered by the unit matches
//! this sample for sample (correlation 0.9999 and gain 1.0 from -12 to +3, fw 5.52).

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use serde::Deserialize;
use tauri::State;

use crate::audio::{Sound, SoundCache, pick_output, small_buffers};
use crate::commands::CmdResult;
use crate::files::sound_key;

/// Fade when a note is cut off, against a click.
const FADE: f64 = 0.004;
/// The output is closed after this long without a note.
const IDLE: Duration = Duration::from_secs(60);
/// Largest gap between the audio clock and the real one before it is set right.
const DRIFT: Duration = Duration::from_millis(40);
const MAX_VOICES: usize = 64;
/// On a Legato pad, a note that comes while the pad sounds does not start the sample again:
/// the pitch changes this long after the note, and in 2 ms at most, so it is heard as a
/// step (a pattern rendered by the unit, fw 5.52: 58-62 ms, for +3 and +12 semitones).
const LEGATO_DELAY: Duration = Duration::from_millis(60);

/// A note from the editor, with the pad settings that shape it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyNote {
    pad: u16,
    /// The sample on the internal storage, as given to `sound_fetch`.
    path: String,
    size: Option<u32>,
    semitones: i32,
    /// The pad's own speed, 1 = normal.
    speed: f64,
    gain: f32,
    start: u32,
    end: u32,
    loop_top: u32,
    looped: bool,
    reverse: bool,
    /// Stop at the note's end; otherwise the sample plays out.
    gate: bool,
    /// Several notes of this pad may sound together.
    poly: bool,
    /// A note of this pad carries on the one still sounding, at its own pitch.
    legato: bool,
    delay_ms: f64,
    length_ms: f64,
}

struct Voice {
    sound: Arc<Sound>,
    pad: u16,
    poly: bool,
    legato: bool,
    /// Already sounding, or ended, before the current buffer.
    started: bool,
    /// Speeds to change to, and when: the Legato notes that carried this one on.
    bends: Vec<(Instant, f64)>,
    gate: bool,
    at: Instant,
    /// When to fade out: the note's end with Gate on, or the pad's next note.
    cut: Option<Instant>,
    /// Frames played from `start`.
    played: f64,
    /// Source frames per second.
    speed: f64,
    gain: f32,
    start: usize,
    end: usize,
    loop_top: usize,
    looped: bool,
    reverse: bool,
    level: f64,
}

impl Voice {
    /// Frames from start to end, less the one needed to interpolate.
    fn len(&self) -> f64 {
        (self.end - self.start) as f64 - 1.0
    }

    /// Frames played by the time `at`, with `played` as of `clock`.
    fn position_at(&self, clock: Instant, at: Instant) -> f64 {
        let (mut t, mut played, mut speed) = (clock.max(self.at), self.played, self.speed);
        for &(when, next) in self.bends.iter().filter(|b| b.0 < at) {
            played += when.saturating_duration_since(t).as_secs_f64() * speed;
            (t, speed) = (t.max(when), next);
        }
        played + at.saturating_duration_since(t).as_secs_f64() * speed
    }

    /// The stereo frame at the current position, or `None` past the end.
    fn frame(&mut self) -> Option<[f32; 2]> {
        let len = (self.end - self.start) as f64;
        if self.played + 1.0 >= len {
            let back = (self.end - self.loop_top) as f64;
            if !self.looped || back < 2.0 {
                return None;
            }
            while self.played + 1.0 >= len {
                self.played -= back;
            }
            self.played = self.played.max(0.0);
        }
        let pos = if self.reverse {
            self.end as f64 - 2.0 - self.played
        } else {
            self.start as f64 + self.played
        }
        .max(0.0);
        let i = pos as usize;
        let t = (pos - i as f64) as f32;
        let ch = usize::from(self.sound.channels.max(1));
        let s = &self.sound.samples;
        let at = |f: usize, c: usize| f32::from(s[f * ch + c.min(ch - 1)]) / 32768.0;
        Some([0, 1].map(|c| (at(i, c) + (at(i + 1, c) - at(i, c)) * t) * self.gain))
    }
}

struct Synth {
    voices: Vec<Voice>,
    rate: f64,
    /// Time of the next frame handed to the output.
    clock: Option<Instant>,
    mix: Vec<[f32; 2]>,
}

impl Synth {
    fn new(rate: f64) -> Self {
        Self { voices: Vec::new(), rate, clock: None, mix: Vec::new() }
    }

    /// Add a note. On a pad that is not Poly, each note ends the one before it.
    fn add(&mut self, mut voice: Voice) {
        if !voice.poly {
            let earlier = |a: Option<Instant>, b: Instant| Some(a.map_or(b, |a| a.min(b)));
            self.voices.retain(|v| v.pad != voice.pad || v.at != voice.at);
            let pad = voice.pad;
            // Legato notes are joined when they start, in `join_legato`.
            let others = self.voices.iter_mut().filter(|v| v.pad == pad && !voice.legato);
            for v in others {
                if v.at < voice.at {
                    v.cut = earlier(v.cut, voice.at);
                } else {
                    voice.cut = earlier(voice.cut, v.at);
                }
            }
        }
        if self.voices.len() >= MAX_VOICES {
            self.voices.remove(0);
        }
        self.voices.push(voice);
    }

    /// Drop notes still to come and end those held by Gate; `all` ends every note.
    fn off(&mut self, all: bool) {
        let now = Instant::now();
        self.voices.retain(|v| v.at <= now);
        for v in self.voices.iter_mut().filter(|v| all || v.gate) {
            v.cut = Some(v.cut.map_or(now, |c| c.min(now)));
        }
    }

    /// Hand each Legato note starting before `until` to the one its pad is still sounding.
    fn join_legato(&mut self, clock: Instant, until: Instant) {
        self.voices.sort_by_key(|v| v.at);
        let mut i = 0;
        while i < self.voices.len() {
            let v = &self.voices[i];
            if v.started || v.at >= until {
                i += 1;
                continue;
            }
            let (at, cut, speed, pad) = (v.at, v.cut, v.speed, v.pad);
            let sounding = |u: &Voice| {
                u.pad == pad && u.cut.is_none_or(|c| c > at) && (u.looped || u.position_at(clock, at) < u.len())
            };
            let carried = v.legato.then(|| self.voices[..i].iter().rposition(sounding)).flatten();
            if let Some(u) = carried {
                self.voices[u].bends.push((at + LEGATO_DELAY, speed));
                self.voices[u].cut = cut;
                self.voices.remove(i);
            } else {
                self.voices[i].started = true;
                i += 1;
            }
        }
    }

    /// Mix the next `frames` frames into `self.mix`.
    fn render(&mut self, frames: usize, now: Instant) {
        let clock = match self.clock {
            Some(c) if c.max(now) - c.min(now) < DRIFT => c,
            _ => now,
        };
        let rate = self.rate;
        let next = clock + Duration::from_secs_f64(frames as f64 / rate);
        self.join_legato(clock, next);
        let offset = |t: Instant| (t.saturating_duration_since(clock).as_secs_f64() * rate) as usize;
        self.mix.clear();
        self.mix.resize(frames, [0.0; 2]);
        let mix = &mut self.mix;
        self.voices.retain_mut(|v| {
            let from = offset(v.at);
            let cut = v.cut.map_or(usize::MAX, offset);
            let mut bend = v.bends.first().map(|b| offset(b.0));
            for (n, out) in mix.iter_mut().enumerate().skip(from) {
                while bend.is_some_and(|b| n >= b) {
                    v.speed = v.bends.remove(0).1;
                    bend = v.bends.first().map(|b| offset(b.0));
                }
                if n >= cut {
                    v.level -= 1.0 / (FADE * rate);
                    if v.level <= 0.0 {
                        return false;
                    }
                }
                let Some(f) = v.frame() else { return false };
                out[0] += f[0] * v.level as f32;
                out[1] += f[1] * v.level as f32;
                v.played += v.speed / rate;
            }
            true
        });
        self.clock = Some(next);
    }
}

enum Cmd {
    /// Open the output if needed, then play.
    Play { output: Option<String>, voices: Vec<Voice>, reply: Sender<CmdResult<()>> },
    Off { all: bool },
}

/// The engine, on its own thread, which owns the output stream.
#[derive(Clone)]
pub struct Keys {
    commands: Arc<Mutex<Sender<Cmd>>>,
}

impl Keys {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        std::thread::Builder::new()
            .name("keys".into())
            .spawn(move || {
                let mut open: Option<(cpal::Stream, Arc<Mutex<Synth>>, Option<String>)> = None;
                let mut used = Instant::now();
                loop {
                    match rx.recv_timeout(Duration::from_secs(5)) {
                        Ok(Cmd::Play { output, voices, reply }) => {
                            used = Instant::now();
                            if open.as_ref().is_none_or(|(_, _, o)| *o != output) {
                                drop(open.take());
                                match start(output.as_deref()) {
                                    Ok((stream, synth)) => open = Some((stream, synth, output)),
                                    Err(e) => {
                                        log::warn!("keys: {e}");
                                        let _ = reply.send(Err(e));
                                        continue;
                                    }
                                }
                            }
                            if let Some((_, synth, _)) = &open {
                                let mut synth = synth.lock().unwrap();
                                voices.into_iter().for_each(|v| synth.add(v));
                            }
                            let _ = reply.send(Ok(()));
                        }
                        Ok(Cmd::Off { all }) => {
                            if let Some((_, synth, _)) = &open {
                                synth.lock().unwrap().off(all);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            let idle = |s: &Arc<Mutex<Synth>>| s.lock().unwrap().voices.is_empty();
                            if used.elapsed() > IDLE && open.as_ref().is_some_and(|(_, s, _)| idle(s)) {
                                open = None;
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .expect("start the keys thread");
        Self { commands: Arc::new(Mutex::new(tx)) }
    }

    fn send(&self, cmd: Cmd) -> CmdResult<()> {
        let sent = self.commands.lock().unwrap().send(cmd);
        sent.map_err(|_| "the keys output stopped".into())
    }
}

fn start(output: Option<&str>) -> Result<(cpal::Stream, Arc<Mutex<Synth>>), String> {
    let device = pick_output(output).ok_or("no audio output found")?;
    let supported = device.default_output_config().map_err(|e| format!("{device}: {e}"))?;
    let synth = Arc::new(Mutex::new(Synth::new(f64::from(supported.sample_rate()))));
    let open = |config: cpal::StreamConfig| match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, synth.clone()),
        SampleFormat::F64 => build::<f64>(&device, config, synth.clone()),
        SampleFormat::I16 => build::<i16>(&device, config, synth.clone()),
        SampleFormat::I32 => build::<i32>(&device, config, synth.clone()),
        SampleFormat::U16 => build::<u16>(&device, config, synth.clone()),
        _ => Err(cpal::Error::from(cpal::ErrorKind::UnsupportedConfig)),
    };
    let stream = open(small_buffers(supported.config()))
        .or_else(|_| open(supported.config()))
        .map_err(|e| format!("{device}: {e}"))?;
    stream.play().map_err(|e| format!("{device}: {e}"))?;
    log::info!("keys: output open on {device}");
    Ok((stream, synth))
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    synth: Arc<Mutex<Synth>>,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = usize::from(config.channels.max(1));
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let mut synth = synth.lock().unwrap();
            synth.render(data.len() / channels, Instant::now());
            for (out, f) in data.chunks_mut(channels).zip(&synth.mix) {
                for (c, slot) in out.iter_mut().enumerate() {
                    let v = match (channels, c) {
                        (1, _) => (f[0] + f[1]) * 0.5,
                        (_, c) if c < 2 => f[c],
                        _ => 0.0,
                    };
                    *slot = T::from_sample(v.clamp(-1.0, 1.0));
                }
            }
        },
        |e| log::warn!("keys: stream error: {e}"),
        None,
    )
}

/// Play notes on this computer, each after its own delay. Their samples must have been
/// read with `sound_fetch`. With no notes it only opens the output, so that the first
/// note is not late.
#[tauri::command]
pub async fn keys_notes(
    keys: State<'_, Keys>,
    sounds: State<'_, Mutex<SoundCache>>,
    notes: Vec<KeyNote>,
    output: Option<String>,
) -> CmdResult<()> {
    let now = Instant::now();
    let mut voices = Vec::with_capacity(notes.len());
    for n in notes {
        let key = sound_key("internal", &n.path, n.size);
        let sound = sounds.lock().unwrap().get(&key).ok_or("the pad's sample is not loaded")?;
        let end = (n.end as usize).min(sound.frames());
        let start = n.start as usize;
        if start + 2 > end {
            continue;
        }
        let ms = |v: f64| Duration::from_secs_f64(v.clamp(0.0, 600_000.0) / 1000.0);
        let at = now + ms(n.delay_ms);
        voices.push(Voice {
            sound,
            pad: n.pad,
            poly: n.poly,
            legato: n.legato,
            started: false,
            bends: Vec::new(),
            gate: n.gate,
            at,
            cut: n.gate.then(|| at + ms(n.length_ms)),
            played: 0.0,
            speed: 48_000.0 * n.speed.clamp(0.05, 20.0) * 2f64.powf(f64::from(n.semitones) / 12.0),
            gain: n.gain.clamp(0.0, 1.0),
            start,
            end,
            loop_top: (n.loop_top as usize).clamp(start, end),
            looped: n.looped,
            reverse: n.reverse,
            level: 1.0,
        });
    }
    let keys = keys.inner().clone();
    // Opening the output can take a moment; keep it off the main thread.
    tauri::async_runtime::spawn_blocking(move || {
        let (reply, answer) = mpsc::channel();
        keys.send(Cmd::Play { output, voices, reply })?;
        answer.recv().map_err(|_| "the keys output stopped".to_string())?
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Drop notes still to come and release Gate-on ones; `all` also cuts those ringing on.
#[tauri::command]
pub fn keys_off(keys: State<'_, Keys>, all: bool) -> CmdResult<()> {
    keys.send(Cmd::Off { all })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn ramp(frames: usize) -> Arc<Sound> {
        Arc::new(Sound { channels: 1, samples: (0..frames).map(|i| i as i16).collect() })
    }

    fn voice(at: Instant, semitones: i32) -> Voice {
        Voice {
            sound: ramp(10_000),
            pad: 1,
            poly: false,
            legato: false,
            started: false,
            bends: Vec::new(),
            gate: false,
            at,
            cut: None,
            played: 0.0,
            speed: RATE * 2f64.powf(f64::from(semitones) / 12.0),
            gain: 1.0,
            start: 0,
            end: 10_000,
            loop_top: 0,
            looped: false,
            reverse: false,
            level: 1.0,
        }
    }

    fn value(s: &Synth, n: usize) -> f32 {
        s.mix[n][0] * 32768.0
    }

    #[test]
    fn an_octave_is_double_speed_and_starts_on_time() {
        let now = Instant::now();
        let mut s = Synth::new(RATE);
        s.add(voice(now + Duration::from_millis(1), 12));
        s.render(148, now);
        assert_eq!(value(&s, 47), 0.0);
        assert!((value(&s, 147) - 2.0 * 99.0).abs() < 2.1, "{}", value(&s, 147));
        // The next buffer carries on without a jump.
        let before = value(&s, 147);
        s.render(10, now + Duration::from_millis(3));
        assert!((value(&s, 0) - before - 2.0).abs() < 0.01);
    }

    #[test]
    fn mono_notes_cut_each_other_and_poly_ones_do_not() {
        let now = Instant::now();
        for (poly, left) in [(false, 1), (true, 2)] {
            let mut s = Synth::new(RATE);
            for ms in [0, 10] {
                s.add(Voice { poly, ..voice(now + Duration::from_millis(ms), 0) });
            }
            s.render(1_000, now);
            assert_eq!(s.voices.len(), left);
        }
    }

    #[test]
    fn legato_notes_carry_on_at_the_new_pitch() {
        let now = Instant::now();
        let ms = |n| now + Duration::from_millis(n);
        let mut s = Synth::new(RATE);
        // Both handed over early, as the editor does; the second comes 50 ms after the first.
        s.add(Voice { legato: true, ..voice(now, 0) });
        s.add(Voice { legato: true, ..voice(ms(50), 12) });
        s.render(6_000, now);
        assert_eq!(s.voices.len(), 1);
        // Normal speed until 60 ms after the second note, then double.
        assert!((value(&s, 5_000) - 5_000.0).abs() < 1.0);
        assert!((value(&s, 5_900) - (5_280.0 + 2.0 * 620.0)).abs() < 3.0, "{}", value(&s, 5_900));

        // Once the sample has run out, the next note starts it again.
        let mut s = Synth::new(RATE);
        s.add(Voice { legato: true, ..voice(now, 0) });
        s.add(Voice { legato: true, ..voice(ms(300), 0) });
        s.render(14_500, now);
        assert!((value(&s, 14_499) - 99.0).abs() < 1.5, "{}", value(&s, 14_499));

        // So does one after a Gate-on note has ended.
        let mut s = Synth::new(RATE);
        s.add(Voice { legato: true, gate: true, cut: Some(ms(50)), ..voice(now, 0) });
        s.add(Voice { legato: true, gate: true, cut: Some(ms(150)), ..voice(ms(100), 0) });
        s.render(4_900, now);
        assert!((value(&s, 4_899) - 99.0).abs() < 1.5, "{}", value(&s, 4_899));
    }

    #[test]
    fn voices_end_loop_and_release() {
        let now = Instant::now();
        let mut s = Synth::new(RATE);
        s.add(voice(now, 0));
        s.render(10_100, now);
        assert!(s.voices.is_empty());

        let mut s = Synth::new(RATE);
        s.add(Voice { looped: true, loop_top: 5_000, ..voice(now, 0) });
        s.render(30_000, now);
        assert_eq!(s.voices.len(), 1);
        assert!(value(&s, 29_999) >= 4_990.0);

        // Gate-off notes ring on after a plain release, not after a full stop.
        let mut s = Synth::new(RATE);
        s.add(voice(now, 0));
        s.add(Voice { pad: 2, ..voice(now + Duration::from_secs(9), 0) });
        s.off(false);
        assert_eq!((s.voices.len(), s.voices[0].cut), (1, None));
        s.off(true);
        s.render(1_000, Instant::now());
        assert!(s.voices.is_empty());
    }

    #[test]
    fn reverse_starts_at_the_end() {
        let now = Instant::now();
        let mut s = Synth::new(RATE);
        s.add(Voice { reverse: true, ..voice(now, 0) });
        s.render(100, now);
        assert!((value(&s, 0) - 9_998.0).abs() < 1.0);
        assert!((value(&s, 99) - 9_899.0).abs() < 1.0);
    }
}
