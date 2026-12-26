//! `orrery-time`: the musical clock's pure arithmetic, shared by every crate that turns frames into musical time.
//!
//! - [`Tempo`]: the tempo and meter a clock runs at, and where its bar grid starts.
//! - [`bar_start`]: the last whole bar at or before a position.
//! - [`quarters_per_bar`], [`frames_per_quarter`], [`quarters_to_frames`] and [`ppq_at`]: a meter's bar in quarter
//!   notes, a tempo's quarter note in frames, quarter notes as frames, and a frame's position in quarter notes, each
//!   unrounded and in a stated order of operations, so callers that round their own way agree bit for bit.
//! - [`chase_frames`]: the chase's offset and end margin at a sample rate.
//! - [`TimedMidi`]: a short MIDI event at a frame relative to the loop start.
//! - [`Transport`]: the transport a block's request line carries, and its block-flag transport bits (`BF_*`).
//! - [`TempoMap`]: integer musical time ([`Ticks`] at [`PPQ`] per quarter note) and a tempo and meter map from
//!   ticks to output frames ([`Frame`]), exact on every target.
//!
//! Every function is pure and callback-safe (no allocation, lock or syscall), except [`TempoMap::new`], which
//! allocates and is called off the audio thread. Each one the callback reaches is `#[inline]`, so a caller in
//! another crate inlines it as it did when the code lived beside it.
#![deny(missing_docs)]
#![forbid(unsafe_code)]
#![deny(clippy::print_stderr, clippy::print_stdout)]

mod map;

pub use map::{
    Frame, Grid, Lines, MAX_DENOMINATOR, MAX_MILLI_BPM, MAX_RAMP_TICKS, MAX_SAMPLE_RATE, MAX_TICKS,
    MIN_MILLI_BPM, MeterChange, PPQ, Position, TempoChange, TempoMap, Ticks, TimeError, milli_bpm,
    ppq_to_ticks, ppq_to_ticks_exact, ticks_to_ppq, toward,
};

/// A timed MIDI event of a bridged instrument, at a frame relative to the loop start (or frame 0 without a loop).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TimedMidi {
    /// The event's frame.
    pub frame: u64,
    /// The three MIDI bytes (status, data 1, data 2).
    pub bytes: [u8; 3],
}

impl TimedMidi {
    /// A value of these fields. The struct is `#[non_exhaustive]`: a field added later is optional and starts
    /// at its default here.
    #[inline]
    pub fn new(frame: u64, bytes: [u8; 3]) -> TimedMidi {
        TimedMidi { frame, bytes }
    }
}

/// *(rules 1 and 3)* `(d, eps)` at `sample_rate`: the chase's offset `d = round(0.0001 × rate)` (integer
/// rounding, half to even: 4 frames at 44.1 kHz, 5 at 48 kHz) and the end margin,
/// `end - P > 0.0001 × rate` as an integer test (`end - P > floor(0.0001 × rate)`).
#[inline]
pub fn chase_frames(sample_rate: f64) -> (u64, u64) {
    let r = if finite_positive(sample_rate) {
        sample_rate
    } else {
        DEFAULT_RATE
    };
    let x = CHASE_LEAD_SECONDS * r;
    // Mutation `mutant_chase_offset_zero`: the chase at the piece's first frame.
    let d = if cfg!(mutant_chase_offset_zero) {
        0
    } else {
        x.round_ties_even() as u64
    };
    let eps = x.floor() as u64;
    (d, eps)
}

/// The chase's lead: 0.0001 s.
const CHASE_LEAD_SECONDS: f64 = 0.0001;
/// The tempo used when none is given, or when a tempo is unusable.
const DEFAULT_BPM: f64 = 120.0;
/// The sample rate used when the rate is unusable.
const DEFAULT_RATE: f64 = 48_000.0;

/// True for a finite value above zero.
#[inline]
fn finite_positive(x: f64) -> bool {
    x.is_finite() && x > 0.0
}

/// Quarter notes per bar for a meter: `numerator × 4 / denominator`, in that order (4/4 is 4, 3/4 is 3, 7/8 is 3.5).
///
/// Returns `0.0` if `numerator` is non-finite or `denominator` is zero, negative or non-finite.
#[inline]
#[must_use]
pub fn quarters_per_bar(numerator: f64, denominator: f64) -> f64 {
    if !numerator.is_finite() || !finite_positive(denominator) {
        return 0.0;
    }
    numerator * 4.0 / denominator
}

/// Frames per quarter note at `bpm` quarter notes per minute: `60 × sample_rate / bpm`, in that order
/// (24,000 at 120 bpm and 48 kHz).
///
/// Unrounded: the caller rounds as it needs. Returns `0.0` if `bpm` or `sample_rate` is zero, negative or non-finite.
#[inline]
#[must_use]
pub fn frames_per_quarter(bpm: f64, sample_rate: f64) -> f64 {
    if !finite_positive(bpm) || !finite_positive(sample_rate) {
        return 0.0;
    }
    60.0 * sample_rate / bpm
}

/// `quarters` quarter notes as frames at `bpm` and `sample_rate`: `quarters × 60 × sample_rate / bpm`, evaluated left
/// to right. This is not `quarters × frames_per_quarter(bpm, sample_rate)`, which rounds once more and can differ in
/// the last bit.
///
/// Unrounded: the caller rounds as it needs. Returns `0.0` if `quarters` is non-finite or `bpm` / `sample_rate` is
/// zero, negative or non-finite.
#[inline]
#[must_use]
pub fn quarters_to_frames(quarters: f64, bpm: f64, sample_rate: f64) -> f64 {
    if !quarters.is_finite() || !finite_positive(bpm) || !finite_positive(sample_rate) {
        return 0.0;
    }
    quarters * 60.0 * sample_rate / bpm
}

/// The position in quarter notes of frame `frames` under one tempo section from frame 0, whose beat is the meter's
/// `denominator` note: with `t = frames / sample_rate` seconds and `beats per second = 1 / (240 / (bpm × denominator))`,
/// it is `0 + 4 × ((t − 0) × beats per second) / denominator`, in that order. A frame before 0 gives a negative position;
/// a position of zero is `+0.0`. A `denominator` of 0 is taken as 1.
///
/// Returns `0.0` if `sample_rate` or `bpm` is zero, negative or non-finite.
#[inline]
#[must_use]
pub fn ppq_at(frames: i64, sample_rate: f64, bpm: f64, denominator: u16) -> f64 {
    if !finite_positive(sample_rate) || !finite_positive(bpm) {
        return 0.0;
    }
    let den = f64::from(denominator.max(1));
    let t = frames as f64 / sample_rate;
    let beats_per_second = 1.0 / (240.0 / (bpm * den));
    let beats = (t - 0.0) * beats_per_second;
    0.0 + 4.0 * beats / den
}

/// What the request line's transport needs from the graph beyond frames (the bridge layout's request line).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Tempo {
    /// Beats (quarter notes) per minute.
    pub bpm: f64,
    /// The time signature's numerator.
    pub numerator: u16,
    /// The time signature's denominator.
    pub denominator: u16,
    /// The quarter note where this meter's bar grid starts: 0 for a constant meter; for a clock with a meter map
    /// (an arrangement's clock) the musical position of the meter change in force (the whole bars of the
    /// meters before it), so the bar start counts whole bars of this meter from where it began, not from 0, and not
    /// from the rounded change frame. In-process only: it is never written to the region.
    pub bar_origin_ppq: f64,
}

impl Tempo {
    /// A value of these fields. The struct is `#[non_exhaustive]`: a field added later is optional and starts
    /// at its default here.
    #[inline]
    pub fn new(bpm: f64, numerator: u16, denominator: u16, bar_origin_ppq: f64) -> Tempo {
        Tempo {
            bpm,
            numerator,
            denominator,
            bar_origin_ppq,
        }
    }
}

impl Default for Tempo {
    /// 120 bpm, 4/4: the transport a host sees before any tempo is set.
    fn default() -> Tempo {
        Tempo {
            bpm: DEFAULT_BPM,
            numerator: 4,
            denominator: 4,
            bar_origin_ppq: 0.0,
        }
    }
}

/// The last whole bar at or before `ppq`, bars of `bar` quarter notes counted from `origin`. With `origin` 0 it is
/// `floor(ppq / bar) × bar` bit for bit (`0 + x` is `x` for every `x ≥ 0`).
///
/// Returns `0.0` if `origin` is non-finite, and `origin` if `ppq` is non-finite, `bar` is zero/negative/non-finite,
/// or `ppq <= origin`.
#[inline]
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(a > b)` is the NaN-aware test, as written.
pub fn bar_start(ppq: f64, origin: f64, bar: f64) -> f64 {
    if !origin.is_finite() {
        return 0.0;
    }
    if !ppq.is_finite() || !finite_positive(bar) || !(ppq > origin) {
        return origin;
    }
    origin + ((ppq - origin) / bar).floor() * bar
}

/// The block flags: transport bits (playing, looping, recording, the two validity bits), plus reset and discontinuity.
pub const BF_PLAYING: u32 = 1 << 0;
/// The transport loops.
pub const BF_LOOPING: u32 = 1 << 1;
/// The transport records (never set by the graph today).
pub const BF_RECORDING: u32 = 1 << 2;
/// The loop points (`loop_start_ppq`, `loop_end_ppq`) are valid.
pub const BF_LOOP_POINTS_VALID: u32 = 1 << 3;
/// The bar start (`bar_start_ppq`) is valid.
pub const BF_BAR_START_VALID: u32 = 1 << 4;

/// The request line's transport for a block whose first frame is at clock position `pos` (the
/// chain's clock). Pure; the callback calls it once per publish (no allocation, no syscall; `floor` is one
/// instruction on arm64).
///
/// - The position is the clock's: with a loop it is wrapped into `[0, loop_frames)` (the frame the graph's events
///   use), so `ppq`, `timeSeconds` and `timeSamples` jump back at the loop end as a looping DAW's play head does.
/// - `ppq` = seconds × bpm / 60 (quarter notes; a constant tempo per schedule).
/// - The loop points are [0, loop length) in quarter notes, valid only while looping (`BF_LOOP_POINTS_VALID`).
/// - The bar start is the last whole bar at or before `ppq`, a bar being `numerator × 4 / denominator` quarter notes,
///   counted from the meter's own origin (`tempo.bar_origin_ppq`; 0 for a constant meter, so `floor(ppq / bar) × bar`
///   exactly as before) (`BF_BAR_START_VALID`). A position before the origin takes the origin: the plan's change
///   frame is `jsRound` of the musical position, so the change can start up to half a frame before its quarter note
///   (that frame is already the new meter's downbeat), and a looped clock's wrap (no meter-mapped clock has one).
/// - Not provided by the graph (written 0 / clear): `recording` (the host application has no record path yet) and the output host
///   time (the IOProc's `inOutputTime` is not plumbed into the graph yet).
/// - Bit 0 *playing* follows the clock (`playing`).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Transport {
    /// The `BF_*` bits.
    pub flags: u32,
    /// The time signature: the numerator in the low 16 bits, the denominator in the high 16.
    pub time_sig: u32,
    /// The position in quarter notes.
    pub ppq: f64,
    /// Beats (quarter notes) per minute.
    pub bpm: f64,
    /// The position in seconds.
    pub time_seconds: f64,
    /// The position in frames.
    pub time_samples: u64,
    /// The loop start in quarter notes (valid with `BF_LOOP_POINTS_VALID`).
    pub loop_start_ppq: f64,
    /// The loop end in quarter notes (valid with `BF_LOOP_POINTS_VALID`).
    pub loop_end_ppq: f64,
    /// The start of the current bar in quarter notes (valid with `BF_BAR_START_VALID`).
    pub bar_start_ppq: f64,
    /// The output's host time (0: not provided by the graph yet).
    pub output_host_time: u64,
}

impl Transport {
    /// [`Transport::at_ranged`] with no loop start (a loop, if any, from 0).
    #[inline]
    pub fn at(
        pos: u64,
        loop_frames: u64,
        sample_rate: f64,
        tempo: Tempo,
        playing: bool,
    ) -> Transport {
        Transport::at_ranged(pos, 0, loop_frames, sample_rate, tempo, playing)
    }

    /// The transport of a clock looping `[loop_start, loop_frames)`: the position wrapped as the clock wraps
    /// (a position before the start stays, rolling in), the loop points `[loop_start, loop_frames)` in quarter notes
    /// (the request line's existing `loopStartPpq` / `loopEndPpq`: no ABI change). At a loop start of
    /// 0 it is today's, bit for bit.
    #[inline]
    pub fn at_ranged(
        pos: u64,
        loop_start: u64,
        loop_frames: u64,
        sample_rate: f64,
        tempo: Tempo,
        playing: bool,
    ) -> Transport {
        // Fallbacks for an unusable rate, tempo or meter.
        let rate = if finite_positive(sample_rate) {
            sample_rate
        } else {
            DEFAULT_RATE
        };
        let bpm = if finite_positive(tempo.bpm) {
            tempo.bpm
        } else {
            DEFAULT_BPM
        };
        let num = tempo.numerator.max(1);
        let den = tempo.denominator.max(1);

        // The loop range: [start, end), with end = loop_frames. An empty or inverted
        // range (loop_start >= loop_frames) disables looping instead of resetting start to 0.
        let has_loop = loop_frames > loop_start;
        let end = loop_frames;
        let start = loop_start;

        // Wrap a position at or past the end. A position before the start stays.
        let pos = if has_loop && pos >= end {
            start + (pos - start) % (end - start)
        } else {
            pos
        };

        // Quarter notes are (pos / rate) × bpm / 60, evaluated left to right.
        let time_seconds = pos as f64 / rate;
        let ppq = time_seconds * bpm / 60.0;

        let origin = if tempo.bar_origin_ppq.is_finite() {
            tempo.bar_origin_ppq
        } else {
            0.0
        };
        let bar = quarters_per_bar(f64::from(num), f64::from(den));
        let bar_start_ppq = bar_start(ppq, origin, bar);

        let (loop_start_ppq, loop_end_ppq) = if has_loop {
            (
                start as f64 / rate * bpm / 60.0,
                loop_frames as f64 / rate * bpm / 60.0,
            )
        } else {
            (0.0, 0.0)
        };

        let mut flags = BF_BAR_START_VALID;
        if playing {
            flags |= BF_PLAYING;
        }
        if has_loop {
            flags |= BF_LOOPING | BF_LOOP_POINTS_VALID;
        }

        Transport {
            flags,
            time_sig: u32::from(num) | (u32::from(den) << 16),
            ppq,
            bpm,
            time_seconds,
            time_samples: pos,
            loop_start_ppq,
            loop_end_ppq,
            bar_start_ppq,
            output_host_time: 0,
        }
    }

    /// The transport at output frame `pos` derived from a multi-tempo, multi-meter [`TempoMap`].
    ///
    /// Wraps `pos` into `[loop_start, loop_end)` only when `loop_end > loop_start`; empty or
    /// inverted ranges disable looping rather than silently looping from frame 0.
    #[inline]
    pub fn at_map(
        map: &TempoMap,
        pos: u64,
        loop_start: u64,
        loop_end: u64,
        playing: bool,
    ) -> Transport {
        let has_loop = loop_end > loop_start;
        let pos = if has_loop && pos >= loop_end {
            loop_start + (pos - loop_start) % (loop_end - loop_start)
        } else {
            pos
        };
        // Largest tick whose frame_at(t) <= pos (exact boundary ticks land on the new tempo/meter).
        let tick = map
            .tick_at_or_after(pos.saturating_add(1))
            .saturating_sub(1);
        let ppq = ticks_to_ppq(tick);
        let bpm = f64::from(map.milli_bpm_at(tick)) / 1_000.0;
        let meter = map.meter_at(tick);
        let position = map.position_at(tick);
        let bar_start_tick = map
            .tick_of(Position::new(position.bar, 0, 0))
            .unwrap_or(meter.at);
        let bar_start_ppq = ticks_to_ppq(bar_start_tick);
        let (loop_start_ppq, loop_end_ppq) = if has_loop {
            let ls = map
                .tick_at_or_after(loop_start.saturating_add(1))
                .saturating_sub(1);
            let le = map
                .tick_at_or_after(loop_end.saturating_add(1))
                .saturating_sub(1);
            (ticks_to_ppq(ls), ticks_to_ppq(le))
        } else {
            (0.0, 0.0)
        };
        let mut flags = BF_BAR_START_VALID;
        if playing {
            flags |= BF_PLAYING;
        }
        if has_loop {
            flags |= BF_LOOPING | BF_LOOP_POINTS_VALID;
        }
        Transport {
            flags,
            time_sig: u32::from(meter.numerator) | (u32::from(meter.denominator) << 16),
            ppq,
            bpm,
            time_seconds: pos as f64 / f64::from(map.sample_rate()),
            time_samples: pos,
            loop_start_ppq,
            loop_end_ppq,
            bar_start_ppq,
            output_host_time: 0,
        }
    }
}

#[cfg(test)]
mod clock_tests {
    //! The request line and the events from the chain's clock.
    use super::*;

    /// After a meter change off the new meter's bar grid (2 bars of 4/4 = 8 qn, then 7/8 bars of
    /// 3.5 qn), the bar start counts 7/8 bars from the change, not from 0; with no origin it is the old arithmetic.
    #[test]
    fn the_bar_start_counts_bars_from_the_meter_change() {
        let sr = 44_100.0;
        let t78 = Tempo {
            bpm: 120.0,
            numerator: 7,
            denominator: 8,
            bar_origin_ppq: 8.0,
        };
        let at = |frame: u64| Transport::at(frame, 0, sr, t78, true).bar_start_ppq;
        assert_eq!(at(176_400), 8.0, "the change is a downbeat");
        assert_eq!(at(176_400 + 1), 8.0);
        assert_eq!(
            at(176_400 + 77_175 - 1),
            8.0,
            "just before the next 7/8 bar (3.5 qn = 77,175 frames)"
        );
        assert_eq!(at(176_400 + 77_175), 11.5);
        assert_eq!(at(176_400 + 3 * 77_175 + 10), 18.5);
        // The old arithmetic (bars of 3.5 from 0) put the change mid-bar: floor(8 / 3.5) x 3.5 = 7.
        let mut from0 = t78;
        from0.bar_origin_ppq = 0.0;
        assert_eq!(
            Transport::at(176_400, 0, sr, from0, true).bar_start_ppq,
            7.0
        );
        // A constant meter: unchanged, bit for bit, at every frame tried.
        for f in [
            0u64, 1, 22_049, 22_050, 88_199, 88_200, 1_234_567, 99_999_999,
        ] {
            let t = Transport::at(f, 0, sr, Tempo::default(), true);
            assert_eq!(
                t.bar_start_ppq.to_bits(),
                ((t.ppq / 4.0).floor() * 4.0).to_bits()
            );
        }
        // Before the origin (not reachable on a mapped clock): the origin.
        assert_eq!(at(0), 8.0);
    }

    /// A regression check: `barStartPpq` across the meter-7-8 change (2 bars of 4/4, then
    /// 7/8 bars of 3.5 qn; the plan's change frame is the block start Fc = jsRound(8 qn × fpb)), at every 7/8 bar
    /// start for 8 bars, the frame before it and mid-bar, against a hand computation in integers. The tempo a Bridge
    /// reads is the schedule clock's: 4/4 with origin 0 before Fc, 7/8 with origin **8 qn** (the musical
    /// position, from the plan's bar numbers) from it. So the bar starts are the meter's own, `8 + 3.5 k`,
    /// bit for bit, and bar k begins at the musical grid's first frame `ceil((8 + 3.5 k) · 60 · sr / bpm)`:
    /// - 120 bpm at 44.1 kHz (the golden meter-7-8): every boundary a whole frame;
    /// - 93.5 bpm at 44.1 kHz: off-integer frames (8 qn = 226,395.72 frames, a 7/8 bar = 99,048.128). The earlier
    ///   frame origin (Fc's ppq, 8.0000098 qn) put 3 of these 9 boundaries one frame late; the quarter-note origin
    ///   puts none.
    /// - a change frame rounded DOWN (here 120 bpm at 44.1 kHz shifted by a constructed Fc − 1): the change frame's
    ///   ppq is under the origin, and the bar start is the origin (the downbeat the plan starts there).
    #[test]
    fn the_bar_start_across_meter_7_8_against_a_hand_computation() {
        fn case(bpm2: u64, sr: u64, f0: u64) {
            let (bpm, srf) = (bpm2 as f64 / 2.0, sr as f64);
            let tempo_at = |f: u64| {
                if f < f0 {
                    Tempo {
                        bpm,
                        numerator: 4,
                        denominator: 4,
                        bar_origin_ppq: 0.0,
                    }
                } else {
                    Tempo {
                        bpm,
                        numerator: 7,
                        denominator: 8,
                        bar_origin_ppq: 8.0,
                    }
                }
            };
            let at = |f: u64| Transport::at(f, 0, srf, tempo_at(f), true);
            // The musical grid's first frame of bar k: ceil((8 + 3.5 k) · 60 · sr / bpm), bpm = bpm2 / 2.
            let musical = |k: u64| ((16 + 7 * k) * 60 * sr).div_ceil(bpm2);
            for k in 0..=8u64 {
                let fk = musical(k).max(f0);
                let want = 8.0 + k as f64 * 3.5;
                let t = at(fk);
                assert_eq!(t.time_sig, 7 | 8 << 16, "bar {k}");
                assert_eq!(t.bar_start_ppq, want, "bar {k} at its first frame {fk}");
                assert_eq!(
                    at(fk + 1000).bar_start_ppq,
                    want,
                    "bar {k}, 1,000 frames in"
                );
                let before = at(fk - 1);
                if k == 0 {
                    // The last 4/4 bar (bar 2, from 4 qn).
                    assert_eq!(before.bar_start_ppq, 4.0);
                    assert_eq!(before.time_sig, 4 | 4 << 16);
                } else {
                    assert_eq!(before.bar_start_ppq, want - 3.5, "the frame before bar {k}");
                }
            }
        }
        // 120 bpm, 44.1 kHz: Fc = 176,400.
        case(240, 44_100, 176_400);
        // 93.5 bpm, 44.1 kHz: Fc = jsRound(226,395.72) = 226,396.
        assert_eq!((8.0f64 * 60.0 * 44_100.0 / 93.5).round(), 226_396.0);
        case(187, 44_100, 226_396);
        // A change frame rounded down (Fc one frame before the musical 8 qn): at Fc the bar start is the origin.
        let t = Transport::at(
            176_399,
            0,
            44_100.0,
            Tempo {
                bpm: 120.0,
                numerator: 7,
                denominator: 8,
                bar_origin_ppq: 8.0,
            },
            true,
        );
        assert!(t.ppq < 8.0);
        assert_eq!(t.bar_start_ppq, 8.0);
    }

    #[test]
    fn the_playing_bit_follows_the_clock() {
        let t = Transport::at(100, 0, 48_000.0, Tempo::default(), true);
        assert_ne!(t.flags & BF_PLAYING, 0);
        let s = Transport::at(100, 0, 48_000.0, Tempo::default(), false);
        assert_eq!(s.flags & BF_PLAYING, 0);
        assert_eq!((s.time_samples, s.ppq), (t.time_samples, t.ppq));
        // The position is the clock's, wrapped into its loop.
        assert_eq!(
            Transport::at(130, 100, 48_000.0, Tempo::default(), true).time_samples,
            30
        );
    }

    #[test]
    fn empty_and_inverted_loop_ranges_do_not_loop_from_zero() {
        let empty = Transport::at_ranged(1_500, 1_000, 1_000, 48_000.0, Tempo::default(), true);
        assert_eq!(empty.flags & BF_LOOPING, 0);
        assert_eq!(empty.flags & BF_LOOP_POINTS_VALID, 0);
        assert_eq!(empty.time_samples, 1_500);
        assert_eq!((empty.loop_start_ppq, empty.loop_end_ppq), (0.0, 0.0));

        let inverted = Transport::at_ranged(1_500, 2_000, 1_000, 48_000.0, Tempo::default(), true);
        assert_eq!(inverted.flags & BF_LOOPING, 0);
        assert_eq!(inverted.flags & BF_LOOP_POINTS_VALID, 0);
        assert_eq!(inverted.time_samples, 1_500);
    }

    #[test]
    fn transport_at_map_tracks_multi_tempo_and_meter_changes() {
        // 48 kHz: 4 quarter notes at 120 bpm = 96,000 frames; then 60 bpm (48,000 frames/qn) in 3/4.
        let map = TempoMap::new(
            48_000,
            &[
                TempoChange::new(0, 120_000),
                TempoChange::new(4 * PPQ, 60_000),
            ],
            &[MeterChange::new(0, 4, 4), MeterChange::new(4 * PPQ, 3, 4)],
        )
        .unwrap();

        let t_boundary = Transport::at_map(&map, 96_000, 0, 0, true);
        assert_eq!(t_boundary.ppq, 4.0);
        assert_eq!(t_boundary.bpm, 60.0);
        assert_eq!(t_boundary.time_sig, 3 | (4 << 16));
        assert_eq!(t_boundary.bar_start_ppq, 4.0);

        // 96,000 frames later at 60 bpm = +2 quarter notes -> ppq 6.0 (not 8.0!).
        let t_after = Transport::at_map(&map, 192_000, 0, 0, true);
        assert_eq!(t_after.ppq, 6.0);
        assert_eq!(t_after.bpm, 60.0);
        assert_eq!(t_after.bar_start_ppq, 4.0);

        // Empty loop [L, L) disables looping in at_map as well.
        let t_empty = Transport::at_map(&map, 192_000, 96_000, 96_000, true);
        assert_eq!(t_empty.flags & BF_LOOPING, 0);
        assert_eq!(t_empty.time_samples, 192_000);

        // Valid loop [96_000, 192_000) wraps 192_000 back to 96_000 (4.0..6.0 ppq).
        let t_loop = Transport::at_map(&map, 192_000, 96_000, 192_000, true);
        assert_ne!(t_loop.flags & BF_LOOPING, 0);
        assert_eq!(t_loop.time_samples, 96_000);
        assert_eq!((t_loop.loop_start_ppq, t_loop.loop_end_ppq), (4.0, 6.0));
    }

    #[test]
    fn float_helpers_guard_non_finite_and_non_positive_inputs() {
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(quarters_per_bar(4.0, bad), 0.0);
            assert_eq!(frames_per_quarter(bad, 48_000.0), 0.0);
            assert_eq!(frames_per_quarter(120.0, bad), 0.0);
            assert_eq!(quarters_to_frames(1.0, bad, 48_000.0), 0.0);
            assert_eq!(quarters_to_frames(1.0, 120.0, bad), 0.0);
            assert_eq!(ppq_at(48_000, bad, 120.0, 4), 0.0);
            assert_eq!(ppq_at(48_000, 48_000.0, bad, 4), 0.0);
            assert_eq!(bar_start(8.0, 2.0, bad), 2.0);
        }
        for nf in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(quarters_per_bar(nf, 4.0), 0.0);
            assert_eq!(quarters_to_frames(nf, 120.0, 48_000.0), 0.0);
            assert_eq!(bar_start(nf, 2.0, 4.0), 2.0);
            assert_eq!(bar_start(8.0, nf, 4.0), 0.0);
        }
    }
}
