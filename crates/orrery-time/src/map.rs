//! Integer musical time and a tempo and meter map: [`Ticks`] at [`PPQ`] per quarter note, [`Frame`]s at a sample
//! rate, and [`TempoMap`], which converts between them exactly.
//!
//! Every conversion is integer arithmetic, so a map gives bit-identical frames on every target.

use core::fmt;
use core::num::NonZeroU32;

/// A musical position in ticks of `1 / PPQ` quarter note. A map holds positions in `0 ..= MAX_TICKS`.
pub type Ticks = i64;

/// The output sample counter.
pub type Frame = u64;

/// Ticks per quarter note: 960 × 28 = 2⁸ · 3 · 5 · 7.
///
/// Binary divisions down to a 1/1024 note (105 ticks) and their triplets, quintuplets and septuplets are whole
/// ticks. One tick of each MIDI resolution 96, 192, 240, 384, 480 and 960 is a whole number of these ticks.
pub const PPQ: Ticks = 26_880;

/// The largest position a map holds: 2⁵⁰ ticks (about 4.2 · 10¹⁰ quarter notes).
pub const MAX_TICKS: Ticks = 1 << 50;

/// The largest sample rate a map accepts, in hertz.
pub const MAX_SAMPLE_RATE: u32 = 768_000;

/// The slowest tempo a map accepts: 1 bpm, in thousandths of a bpm.
pub const MIN_MILLI_BPM: u32 = 1_000;

/// The fastest tempo a map accepts: 999 bpm, in thousandths of a bpm.
pub const MAX_MILLI_BPM: u32 = 999_000;

/// The largest meter denominator a map accepts. Every power of two up to it makes a beat a whole number of ticks.
pub const MAX_DENOMINATOR: u16 = 1_024;

/// The longest tempo ramp a map accepts: 2³⁴ ticks (639 132 quarter notes), so that its exact arithmetic fits `i128`.
pub const MAX_RAMP_TICKS: Ticks = 1 << 34;

/// `PPQ` as the scale factor of [`ppq_to_ticks`].
const PPQ_SCALE: u32 = PPQ as u32;

/// `60 000 / PPQ` in lowest terms is `RATE_FACTOR / TEMPO_FACTOR` (both sides divided by their gcd, 480).
const RATE_FACTOR: u64 = 125;
/// See [`RATE_FACTOR`].
const TEMPO_FACTOR: u64 = 56;

/// The largest magnitude [`scale_round`] reports; anything at or above it is out of range for every caller.
const SCALED_LIMIT: u64 = 1 << 60;

// ---- conversions ------------------------------------------------------------------------------------------------

/// `t / PPQ` quarter notes as an `f64`, correctly rounded (one exact cast and one IEEE 754 division for
/// `|t| ≤ 2⁵³`).
///
/// The result is exact when `t` is a multiple of 105, that is, when `t / PPQ` is a multiple of 1/256. Otherwise it
/// is the nearest `f64`. For `|t| ≤ MAX_TICKS`, `ppq_to_ticks(ticks_to_ppq(t)) == Ok(t)`.
#[inline]
pub fn ticks_to_ppq(t: Ticks) -> f64 {
    t as f64 / PPQ as f64
}

/// The tick nearest to `q` quarter notes, ties to even (as `chase_frames` rounds).
///
/// It is computed exactly from the float's bits, never as `(q * 26_880.0).round()`, whose product can round
/// first. It refuses a NaN or infinite `q` with [`TimeError::NotFinite`]. It refuses a result beyond
/// `±MAX_TICKS` with [`TimeError::PositionOutOfRange`], which carries the rounded tick saturated to the `i64` range.
#[inline]
pub fn ppq_to_ticks(q: f64) -> Result<Ticks, TimeError> {
    let scaled = scale_round(q, PPQ_SCALE).ok_or(TimeError::NotFinite)?;
    signed_ticks(scaled)
}

/// `Some(t)` only when `q · PPQ` is exactly the integer `t` and `|t| ≤ MAX_TICKS`.
#[inline]
pub fn ppq_to_ticks_exact(q: f64) -> Option<Ticks> {
    let scaled = scale_round(q, PPQ_SCALE)?;
    if scaled.exact {
        signed_ticks(scaled).ok()
    } else {
        None
    }
}

/// `bpm` in thousandths of a beat per minute, rounded to nearest with ties to even, computed exactly.
///
/// A NaN, zero or negative `bpm` gives 0, and a value too large for `u32` (or infinite) gives `u32::MAX`. A map
/// refuses both when it is built, so the map's constructor is the only place a bad tempo is reported.
///
/// A Standard MIDI File tempo, in microseconds per quarter note, usually loses a little here. For example,
/// 461 538 µs is 130.000 13 bpm and becomes 130 000. A map holds thousandths of a bpm only.
#[inline]
pub fn milli_bpm(bpm: f64) -> u32 {
    if bpm.is_nan() || bpm <= 0.0 {
        return 0;
    }
    match scale_round(bpm, 1_000) {
        Some(Scaled {
            magnitude: Some(v), ..
        }) => u32::try_from(v).unwrap_or(u32::MAX),
        _ => u32::MAX,
    }
}

/// `|x| × scale`, rounded to the nearest integer with ties to even, computed exactly.
#[derive(Clone, Copy)]
struct Scaled {
    /// The sign bit of `x`.
    negative: bool,
    /// The rounded magnitude, or `None` when it is at least [`SCALED_LIMIT`].
    magnitude: Option<u64>,
    /// No rounding took place.
    exact: bool,
}

/// [`Scaled`] for a finite `x`; `None` for NaN or ±∞.
///
/// The method writes `x = ±m · 2ᵉ` with `m < 2⁵³`, so `|x| · scale = (m · scale) · 2ᵉ`. Then `m · scale < 2⁶⁸` (as
/// `scale < 2¹⁵`). The function shifts it left, or shifts it right with half-to-even rounding, in `u128`.
fn scale_round(x: f64, scale: u32) -> Option<Scaled> {
    if !x.is_finite() {
        return None;
    }
    let bits = x.to_bits();
    let negative = bits >> 63 == 1;
    let exponent_bits = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    let (m, e) = if exponent_bits == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1u64 << 52), exponent_bits - 1075)
    };
    let n = u128::from(m) * u128::from(scale);
    let (value, exact) = if n == 0 {
        (0u128, true)
    } else if e >= 0 {
        if e >= 60 {
            // n ≥ 1, so the value is at least 2⁶⁰.
            return Some(Scaled {
                negative,
                magnitude: None,
                exact: true,
            });
        }
        // n < 2⁶⁸ and e ≤ 59: below 2¹²⁷.
        (n << e, true)
    } else {
        let s = e.unsigned_abs();
        if s >= 100 {
            // n / 2ˢ < 2⁻³², which rounds to 0.
            (0, false)
        } else {
            let q = n >> s;
            let rem = n & ((1u128 << s) - 1);
            let half = 1u128 << (s - 1);
            let up = rem > half || (rem == half && q & 1 == 1);
            (q + u128::from(up), rem == 0)
        }
    };
    let magnitude = u64::try_from(value).ok().filter(|v| *v < SCALED_LIMIT);
    Some(Scaled {
        negative,
        magnitude,
        exact,
    })
}

/// A signed tick within `±MAX_TICKS`, or the out-of-range error with the value saturated to `i64`.
fn signed_ticks(s: Scaled) -> Result<Ticks, TimeError> {
    let signed = |v: i64| if s.negative { -v } else { v };
    match s.magnitude {
        // v ≤ MAX_TICKS < 2⁶³.
        Some(v) if v <= MAX_TICKS as u64 => Ok(signed(v as i64)),
        // v < 2⁶⁰ < 2⁶³.
        Some(v) => Err(TimeError::PositionOutOfRange(signed(v as i64))),
        None => Err(TimeError::PositionOutOfRange(if s.negative {
            i64::MIN
        } else {
            i64::MAX
        })),
    }
}

// ---- map input --------------------------------------------------------------------------------------------------

/// A tempo piece: from `at` until the next piece, the tempo is held at `milli_bpm`, or moves from it to the next piece's
/// ([`TempoChange::ramp`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TempoChange {
    /// The piece's first tick.
    pub at: Ticks,
    /// The tempo in thousandths of a quarter-note beat per minute (`MIN_MILLI_BPM ..= MAX_MILLI_BPM`).
    pub milli_bpm: u32,
    /// The tempo moves from this change's to the next one's ([`TempoChange::ramp`]) instead of jumping there.
    pub ramp: bool,
}

impl TempoChange {
    /// A value of these fields. The struct is `#[non_exhaustive]`: a field added later is optional and starts
    /// at its default here. The tempo is held: [`TempoChange::ramp`] makes it move.
    #[inline]
    pub fn new(at: Ticks, milli_bpm: u32) -> TempoChange {
        TempoChange {
            at,
            milli_bpm,
            ramp: false,
        }
    }

    /// A piece at `at` with a float tempo, rounded to thousandths by [`milli_bpm`].
    #[inline]
    pub fn from_bpm(at: Ticks, bpm: f64) -> TempoChange {
        TempoChange::new(at, milli_bpm(bpm))
    }

    /// The same change as the start of a ramp: a ritardando or an accelerando up to the next change.
    ///
    /// The tempo moves evenly **over time**: halfway through the ramp's seconds it is halfway between the two tempos.
    /// So a ramp of `n` quarter notes lasts as long as `n` quarter notes at the mean of its two tempos. A map refuses a
    /// ramp with no change after it, and one longer than [`MAX_RAMP_TICKS`].
    #[inline]
    #[must_use]
    pub fn ramp(self) -> TempoChange {
        TempoChange { ramp: true, ..self }
    }
}

/// A meter change: from `at`, bars of `numerator` notes of `1 / denominator`, counted from `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MeterChange {
    /// The change's tick: bar 0 of its own grid.
    pub at: Ticks,
    /// Beats per bar, at least 1.
    pub numerator: u16,
    /// The note value of a beat: a power of two, `1 ..= MAX_DENOMINATOR`.
    pub denominator: u16,
}

impl MeterChange {
    /// A value of these fields. The struct is `#[non_exhaustive]`: a field added later is optional and starts
    /// at its default here.
    #[inline]
    pub fn new(at: Ticks, numerator: u16, denominator: u16) -> MeterChange {
        MeterChange {
            at,
            numerator,
            denominator,
        }
    }
}

/// A grid for [`TempoMap::next_grid`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Grid {
    /// One note of the meter's denominator.
    Beat,
    /// One bar of the meter.
    Bar,
    /// `n` bars of the meter, counted from the meter change in effect.
    Bars(NonZeroU32),
}

/// Lines to put notes on, for [`TempoMap::nearest_line`]: one note value apart, plain or in triplets, with or without
/// swing.
///
/// The lines of a bar count from its bar line: line 0 is the bar line, and every bar begins anew. So a bar that the
/// lines do not divide (triplets of quarter notes in 7/8, or a bar that a meter change cuts short) ends with a shorter
/// gap, and the next bar line is a line again.
///
/// With swing, every second line of a bar comes later: lines 1, 3, 5 and so on. Line 0 never moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Lines {
    /// From one line to the next, without swing. At least 70 ticks.
    step: Ticks,
    /// Where the second line of each pair lies, in thousandths of the pair: 500 is no swing.
    swing: u16,
}

impl Lines {
    /// Lines one `1/note` note apart: 4 gives quarter notes, 16 sixteenths. `note` is a power of two from 1 to
    /// [`MAX_DENOMINATOR`], as a meter's denominator is; anything else gives `None`.
    #[inline]
    pub fn of(note: u16) -> Option<Lines> {
        let whole = note.is_power_of_two() && note <= MAX_DENOMINATOR;
        whole.then(|| Lines {
            step: 4 * PPQ / Ticks::from(note),
            swing: 500,
        })
    }

    /// The same note value in triplets: three lines in the time of two. Sixteenths become sixteenth triplets, two
    /// thirds as far apart. Exact for every note value, because [`PPQ`] holds the 3. Asked twice, it is done once.
    #[inline]
    pub fn triplets(self) -> Lines {
        let whole_note = 4 * PPQ;
        // A plain step divides the whole note by a power of two. One in triplets does not.
        let plain =
            whole_note % self.step == 0 && ((whole_note / self.step) as u64).is_power_of_two();
        Lines {
            step: if plain { self.step / 3 * 2 } else { self.step },
            ..self
        }
    }

    /// Swing: the second line of each pair lies at `per_mille` thousandths of the pair, to the nearest tick (half a
    /// tick goes later). 500 is no swing, 667 is nearly a triplet, 750 a dotted note. Below 500 counts as 500 and above
    /// 750 as 750.
    #[inline]
    pub fn swing(self, per_mille: u16) -> Lines {
        Lines {
            swing: per_mille.clamp(500, 750),
            ..self
        }
    }

    /// From one line to the next, in ticks, without swing.
    #[inline]
    pub fn step(self) -> Ticks {
        self.step
    }

    /// How far line `k` of a bar is from its bar line.
    #[inline]
    fn line(self, k: i128) -> i128 {
        let step = i128::from(self.step);
        if k % 2 == 0 {
            k * step
        } else {
            // The pair begins at (k − 1) · step and is 2 · step long. Rounded to the nearest tick, half a tick later.
            (k - 1) * step + (2 * step * i128::from(self.swing) + 500) / 1_000
        }
    }
}

/// `tick` moved towards `line`: `per_mille` thousandths of the way, to the nearest tick. Half a tick goes to the
/// line's side.
///
/// 0 gives `tick` and 1000 gives `line`, exactly. More than 1000 counts as 1000. This is how a played note is
/// tightened by an amount: at 500, a note 7 ticks late stays 3 ticks late.
#[inline]
pub fn toward(tick: Ticks, line: Ticks, per_mille: u16) -> Ticks {
    let part = i128::from(per_mille.min(1_000));
    let way = i128::from(line) - i128::from(tick);
    // Rounded away from 0: towards the line. |way| is below 2⁶⁴, so the product is well inside i128.
    let moved = (way.abs() * part + 500) / 1_000 * way.signum();
    // Between `tick` and `line`, so it fits.
    (i128::from(tick) + moved) as Ticks
}

/// A place as a person reads it: bar, beat in the bar, and ticks into the beat. All three count from 0; its `Display`
/// writes the bar and the beat from 1, as a ruler does (`3.2.0`).
///
/// Bars run on through every meter change. A change always starts a bar, so the bar it falls into may be short.
/// Positions order as the places do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub struct Position {
    /// Bars before this one.
    pub bar: u64,
    /// Beats of the meter's denominator before this one, in the bar.
    pub beat: u16,
    /// Ticks into the beat, below `4 * PPQ / denominator`.
    pub tick: u32,
}

impl Position {
    /// A value of these fields, each counted from 0.
    #[inline]
    pub fn new(bar: u64, beat: u16, tick: u32) -> Position {
        Position { bar, beat, tick }
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}.{}.{}",
            u128::from(self.bar) + 1,
            u32::from(self.beat) + 1,
            self.tick
        )
    }
}

// ---- the map ----------------------------------------------------------------------------------------------------

/// One tempo piece, precomputed: frames per tick is `p / q` in lowest terms, anchored at `frame`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Piece {
    /// The piece's first tick, `tᵢ`.
    start: Ticks,
    /// `Fᵢ`, the rounded frame of `tᵢ`.
    frame: Frame,
    /// `fs · 125 / g`, below 2²⁷.
    p: u64,
    /// `mᵢ · 56 / g`, below 2²⁶.
    q: u64,
    /// Set when the tempo moves; `p` and `q` are then not used.
    ramp: Option<Ramp>,
}

/// A piece whose tempo moves evenly over time from `a` to `b`, in thousandths of a bpm, over `ticks`.
///
/// With `k = 56 / rate` ticks per frame and unit of tempo, the ramp lasts `2 · ticks / (k · (a + b))` frames, and after
/// `f` of them it is at tick `k · a · f + k² · (b² − a²) · f² / (4 · ticks)`. Times `4 · ticks · rate²` that is a whole
/// number, so which frame is the first at or after a tick is settled exactly. `ticks ≤ 2³⁴` and `rate < 2²⁷` keep every
/// term below 2¹²⁶ up to the ramp's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ramp {
    ticks: u64,
    a: u32,
    b: u32,
    /// `fs · 125`.
    rate: u64,
    /// The whole ramp in frames, rounded up.
    frames: u64,
}

impl Ramp {
    fn new(ticks: u64, a: u32, b: u32, rate: u64) -> Ramp {
        let mean = u128::from(TEMPO_FACTOR / 2) * (u128::from(a) + u128::from(b));
        // Below 2³⁴ · 2²⁷ / (28 · 2 000), so it fits.
        let frames = (u128::from(ticks) * u128::from(rate)).div_ceil(mean) as u64;
        Ramp {
            ticks,
            a,
            b,
            rate,
            frames,
        }
    }

    /// `4 · ticks · rate²`: what one tick is in [`Ramp::reached`].
    #[inline]
    fn tick(&self) -> i128 {
        4 * i128::from(self.ticks) * i128::from(self.rate) * i128::from(self.rate)
    }

    /// Where the ramp is after `f` frames, in `1 / tick()` ticks. Only before its end.
    #[inline]
    fn reached(&self, f: u64) -> i128 {
        let (a, b, f) = (i128::from(self.a), i128::from(self.b), i128::from(f));
        let step = i128::from(TEMPO_FACTOR) * f;
        4 * i128::from(self.ticks) * a * i128::from(self.rate) * step
            + (b * b - a * a) * step * step
    }

    /// The first frame at or after `d` ticks into the ramp, `d ≤ ticks`.
    #[inline]
    fn frame(&self, d: u64) -> u64 {
        let target = i128::from(d) * self.tick();
        let there = |f: u64| f >= self.frames || self.reached(f) >= target;
        // The float is only a first guess, cut down to a whole frame. A ramp has fewer than 2⁴⁶ frames, so it is never a
        // frame too far; the whole numbers decide.
        let (a, b) = (f64::from(self.a), f64::from(self.b));
        let now = (a * a + (b * b - a * a) * (d as f64 / self.ticks as f64)).sqrt();
        let guess = 2.0 * d as f64 * self.rate as f64 / (TEMPO_FACTOR as f64 * (a + now));
        let mut f = (guess as u64).min(self.frames);
        while !there(f) {
            f += 1;
        }
        f
    }

    /// The whole ticks reached after `f` frames, before the ramp's end.
    #[inline]
    fn ticks_after(&self, f: u64) -> u64 {
        // Not negative, and below `ticks`.
        (self.reached(f) / self.tick()) as u64
    }

    /// The tempo `d` ticks in, rounded to the nearest thousandth of a bpm.
    #[inline]
    fn milli_bpm(&self, d: u64) -> u32 {
        let (a, b) = (u128::from(self.a), u128::from(self.b));
        let (d, n) = (u128::from(d), u128::from(self.ticks));
        // The square of the tempo moves evenly over the ticks; four times it, for the half that rounds. Below 2⁴².
        let square = 4 * (a * a * (n - d) + b * b * d) / n;
        (square as u64).isqrt().div_ceil(2) as u32
    }
}

/// A tempo and meter map: built (and validated) off the audio thread, then read-only.
///
/// # Method
///
/// Frames per tick in piece i is `fs · 60 000 / (mᵢ · PPQ) = fs · 125 / (mᵢ · 56)`, stored in lowest terms as
/// `pᵢ / qᵢ`. [`TempoMap::frame_at`] is `Fᵢ + ⌈(t − tᵢ) · pᵢ / qᵢ⌉`, with each `Fᵢ` precomputed. That is one
/// ceiling from the piece's anchor, so rounding never accumulates within a piece. Every adjacent piece re-anchors,
/// including one with an equal tempo, and pieces are never merged.
///
/// A ramp ([`TempoChange::ramp`]) is a piece of its own kind. Its tempo moves evenly over time, which makes the tick
/// reached after a number of frames a quadratic with whole coefficients. The first frame at or after a tick is found by
/// comparing whole numbers, rounded up from the same anchor, so it too is the same on every target.
///
/// # Overflow
///
/// Within the validated ranges (1 to 768 000 Hz, 1 to 999 bpm, positions up to 2⁵⁰), `p < 2²⁷`, `q < 2²⁶`, and
/// every frame is below `2⁵⁰ · 12 000 / 7 + 2⁵⁰ < 2⁶¹`. The ceiling is computed as `a · p + ⌈b · p / q⌉` with
/// `d = a · q + b`. Both terms then fit `u64`, and two native 64-bit divisions suffice on every target, wasm32
/// included.
///
/// # Cost
///
/// | Lookup | Cost |
/// |---|---|
/// | `frame_at`, `tick_at_or_after` | a binary search over pieces, then two `u64` divisions |
/// | the same two within a ramp | the search, then a few `i128` products (`frame_at`) or one `i128` division |
/// | `next_tempo_change` | a binary search |
/// | `next_grid` | a binary search over meter changes, then one `i128` division |
/// | `position_at` | a binary search over meter changes, then two `u64` divisions |
/// | `tick_of` | a binary search over meter changes |
///
/// None of them allocate, lock or make a syscall.
///
/// The map is `Clone + Send + Sync`. To share it, wrap it in an `Arc`; replace it whole when it changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TempoMap {
    /// Hertz, `1 ..= MAX_SAMPLE_RATE`.
    sample_rate: u32,
    /// The validated tempo pieces, as given.
    tempos: Vec<TempoChange>,
    /// The validated meter changes, as given.
    meters: Vec<MeterChange>,
    /// One per meter change: the bars before it.
    bars: Vec<u64>,
    /// One per tempo piece.
    pieces: Vec<Piece>,
    /// `frame_at(MAX_TICKS)`.
    horizon_frame: Frame,
}

impl Piece {
    /// The frames from the piece's start to `d` ticks into it, rounded up.
    #[inline]
    fn frames_in(&self, d: u64) -> u64 {
        match &self.ramp {
            None => ceil_mul_div(d, self.p, self.q),
            Some(ramp) => ramp.frame(d),
        }
    }
}

/// Euclid's gcd.
const fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// `⌈d · p / q⌉`, computed as `a · p + ⌈b · p / q⌉` with `d = a · q + b`.
///
/// With a piece's `p < 2²⁷` and `q < 2²⁶`, `a · p` is at most the result (below 2⁶¹) and `b · p < q · p < 2⁵³`.
#[inline]
fn ceil_mul_div(d: u64, p: u64, q: u64) -> u64 {
    let (a, b) = (d / q, d % q);
    a * p + (b * p).div_ceil(q)
}

/// `⌊x · q / p⌋`, computed with the same split. The caller guarantees the result is below 2⁵⁰, so `a · q` fits,
/// and `b · q < p · q < 2⁵³`.
#[inline]
fn floor_mul_div(x: u64, q: u64, p: u64) -> u64 {
    let (a, b) = (x / p, x % p);
    a * q + b * q / p
}

impl TempoMap {
    /// Validates the tempos and meters and precomputes the pieces. It allocates, so build the map off the audio
    /// thread.
    ///
    /// The rules:
    /// - The sample rate is in `1 ..= MAX_SAMPLE_RATE`.
    /// - The tempos are non-empty and the first is at tick 0.
    /// - Tempo starts are strictly increasing and at most `MAX_TICKS`.
    /// - Each tempo is in `MIN_MILLI_BPM ..= MAX_MILLI_BPM`.
    /// - The meters follow the same order and range rules.
    /// - Each numerator is at least 1, and each denominator is a power of two in `1 ..= MAX_DENOMINATOR`.
    ///
    /// - A ramp ([`TempoChange::ramp`]) has a tempo after it, at most `MAX_RAMP_TICKS` away.
    ///
    /// The first rule broken is reported.
    pub fn new(
        sample_rate: u32,
        tempos: &[TempoChange],
        meters: &[MeterChange],
    ) -> Result<TempoMap, TimeError> {
        if sample_rate == 0 || sample_rate > MAX_SAMPLE_RATE {
            return Err(TimeError::SampleRateOutOfRange(sample_rate));
        }
        check_tempos(tempos)?;
        check_meters(meters)?;

        let rate_term = u64::from(sample_rate) * RATE_FACTOR;
        let mut pieces: Vec<Piece> = Vec::with_capacity(tempos.len());
        for (i, change) in tempos.iter().enumerate() {
            let frame = match pieces.last() {
                None => 0,
                // Fᵢ₊₁ = frame_at(tᵢ₊₁) evaluated with piece i; the starts increase, so the difference is positive.
                Some(prev) => prev.frames_in((change.at - prev.start) as u64) + prev.frame,
            };
            let tempo_term = u64::from(change.milli_bpm) * TEMPO_FACTOR;
            let g = gcd(rate_term, tempo_term);
            pieces.push(Piece {
                start: change.at,
                frame,
                p: rate_term / g,
                q: tempo_term / g,
                ramp: tempos.get(i + 1).filter(|_| change.ramp).map(|next| {
                    let ticks = (next.at - change.at) as u64;
                    Ramp::new(ticks, change.milli_bpm, next.milli_bpm, rate_term)
                }),
            });
        }

        let mut bars: Vec<u64> = Vec::with_capacity(meters.len());
        for (i, change) in meters.iter().enumerate() {
            bars.push(match i.checked_sub(1) {
                None => 0,
                // A change inside a bar cuts it short: it still counts.
                Some(prev) => {
                    let ticks = (change.at - meters[prev].at) as u64;
                    bars[prev] + ticks.div_ceil(lengths(meters[prev]).1)
                }
            });
        }

        let mut map = TempoMap {
            sample_rate,
            tempos: tempos.to_vec(),
            meters: meters.to_vec(),
            bars,
            pieces,
            horizon_frame: 0,
        };
        map.horizon_frame = map.eval(MAX_TICKS);
        Ok(map)
    }

    /// The tempo pieces the map was built from.
    #[inline]
    pub fn tempos(&self) -> &[TempoChange] {
        &self.tempos
    }

    /// The meter changes the map was built from.
    #[inline]
    pub fn meters(&self) -> &[MeterChange] {
        &self.meters
    }

    /// The sample rate in hertz. It is never zero.
    #[inline]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The first frame at or after tick `tick` sounds: the reference rule.
    ///
    /// The rule is `Fᵢ + ⌈(t − tᵢ) · fs · 60 000 / (mᵢ · PPQ)⌉` for `tᵢ ≤ t < tᵢ₊₁`, with `F₀ = 0` and each `Fᵢ₊₁`
    /// evaluated with piece i.
    ///
    /// Tick 0 (and any negative tick) is frame 0. A tick past `MAX_TICKS` saturates to `u64::MAX`. The result never
    /// decreases. It always rounds up, never to nearest.
    #[inline]
    pub fn frame_at(&self, tick: Ticks) -> Frame {
        if tick <= 0 {
            return 0;
        }
        if tick > MAX_TICKS {
            return Frame::MAX;
        }
        self.eval(tick)
    }

    /// The reference rule for `0 ≤ tick ≤ MAX_TICKS`.
    #[inline]
    fn eval(&self, tick: Ticks) -> Frame {
        // pieces[0].start == 0 ≤ tick, so the partition point is at least 1.
        let i = self
            .pieces
            .partition_point(|p| p.start <= tick)
            .saturating_sub(1);
        let piece = &self.pieces[i];
        piece.frame + piece.frames_in((tick - piece.start) as u64)
    }

    /// The least tick `t ≥ 0` with `frame_at(t) ≥ frame`.
    ///
    /// With [`TempoMap::frame_at`] it forms a Galois connection: `frame_at(t) ≥ f` exactly when
    /// `t ≥ tick_at_or_after(f)`, for `t ≥ 0`. Past `frame_at(MAX_TICKS)` it returns `MAX_TICKS + 1`, the tick
    /// where `frame_at` saturates. At slow sample rates, several frames can share one tick.
    #[inline]
    pub fn tick_at_or_after(&self, frame: Frame) -> Ticks {
        if frame == 0 {
            return 0;
        }
        if frame > self.horizon_frame {
            return MAX_TICKS + 1;
        }
        // The last piece anchored below `frame`; F₀ = 0 < frame, so one exists.
        let i = self
            .pieces
            .partition_point(|p| p.frame < frame)
            .saturating_sub(1);
        let piece = &self.pieces[i];
        // ⌈d · p / q⌉ ≥ g ⇔ d · p / q > g − 1 ⇔ d ≥ ⌊(g − 1) · q / p⌋ + 1. The answer lies in this piece, at
        // most at the next piece's start (whose frame is at least `frame`), or at most `MAX_TICKS` in the last
        // piece (frame ≤ frame_at(MAX_TICKS)). So it is below 2⁵⁰.
        let g = frame - piece.frame;
        let d = match &piece.ramp {
            None => floor_mul_div(g - 1, piece.q, piece.p),
            Some(ramp) => ramp.ticks_after(g - 1),
        } + 1;
        piece.start + d as i64
    }

    /// The least tempo-piece start strictly after `after`.
    ///
    /// Every piece start counts, including tick 0 (`next_tempo_change(-1) == Some(0)`) and a start whose tempo
    /// equals the previous piece's. Within a ramp the tempo also moves between two starts.
    #[inline]
    pub fn next_tempo_change(&self, after: Ticks) -> Option<Ticks> {
        let i = self.pieces.partition_point(|p| p.start <= after);
        self.pieces.get(i).map(|p| p.start)
    }

    /// The least boundary of `grid` strictly after `after`.
    ///
    /// For a meter change at `c` with step `s` (one beat, one bar, or `n` bars of that meter), the boundaries are
    /// `c + k · s` for `k ≥ 0`, up to the next meter change. Every meter change is itself a boundary. A negative
    /// `after` gives 0.
    ///
    /// The result is capped at `MAX_TICKS + 1`, matching [`TempoMap::frame_at`]. So `after ≥ MAX_TICKS`, or a step
    /// beyond the horizon after the last meter change, gives `MAX_TICKS + 1`.
    #[inline]
    pub fn next_grid(&self, after: Ticks, grid: Grid) -> Ticks {
        if after < 0 {
            return 0;
        }
        let j = self
            .meters
            .partition_point(|m| m.at <= after)
            .saturating_sub(1);
        let meter = self.meters[j];
        let step = grid_step(meter, grid);
        let c = i128::from(meter.at);
        let a = i128::from(after);
        // after ≥ c; the candidate is at most after + step, well inside i128.
        let mut next = c + ((a - c) / step + 1) * step;
        if let Some(change) = self.meters.get(j + 1) {
            next = next.min(i128::from(change.at));
        }
        // At most MAX_TICKS + 1, so it fits i64.
        next.min(i128::from(MAX_TICKS) + 1) as i64
    }

    /// The tempo at `tick`, in thousandths of a bpm (the first piece's for a negative tick). Within a ramp it is where the
    /// ramp has come to, to the nearest thousandth.
    #[inline]
    pub fn milli_bpm_at(&self, tick: Ticks) -> u32 {
        let i = self
            .pieces
            .partition_point(|p| p.start <= tick)
            .saturating_sub(1);
        match &self.pieces[i].ramp {
            Some(ramp) if tick > self.pieces[i].start => {
                ramp.milli_bpm((tick - self.pieces[i].start) as u64)
            }
            _ => self.tempos[i].milli_bpm,
        }
    }

    /// The meter change in effect at `tick`: the last at or before it (the first for a negative tick).
    #[inline]
    pub fn meter_at(&self, tick: Ticks) -> MeterChange {
        let j = self
            .meters
            .partition_point(|m| m.at <= tick)
            .saturating_sub(1);
        self.meters[j]
    }

    /// The line of `lines` nearest to `tick`. Half way between two lines gives the later one.
    ///
    /// The lines count from the bar line of the bar that `tick` is in, and the next bar line is a line too (see
    /// [`Lines`]). So is every meter change, which begins a bar. A negative tick gives 0, and nothing is past
    /// `MAX_TICKS + 1`, as for [`TempoMap::next_grid`].
    #[inline]
    pub fn nearest_line(&self, tick: Ticks, lines: Lines) -> Ticks {
        let tick = tick.clamp(0, MAX_TICKS);
        let j = self
            .meters
            .partition_point(|m| m.at <= tick)
            .saturating_sub(1);
        let (_, bar) = lengths(self.meters[j]);
        let start = self.meters[j].at + ((tick - self.meters[j].at) as u64 / bar * bar) as i64;
        // The bar ends at the next bar line or at the next meter change, whichever comes first.
        let end = self
            .meters
            .get(j + 1)
            .map_or(MAX_TICKS + 1, |m| m.at)
            .min(start.saturating_add(bar as i64))
            .min(MAX_TICKS + 1);
        let (at, length) = (i128::from(tick - start), i128::from(end - start));
        // Line k is the one that `at` would be on or after without swing. Line k + 1 is always after `at`. With swing
        // an odd line k can be after `at` too, by less than half a step; then it is the nearest, because the line
        // before it is a whole step or more away. So one of these two is the nearest.
        let k = at / i128::from(lines.step);
        let (one, next) = (lines.line(k).min(length), lines.line(k + 1).min(length));
        let nearest = if (next - at).abs() <= (one - at).abs() {
            next
        } else {
            one
        };
        start + nearest as i64
    }

    /// The bar, beat and tick at `tick`, for a ruler or a position display. A negative tick gives the first place, a
    /// tick past `MAX_TICKS` the one at `MAX_TICKS`.
    #[inline]
    pub fn position_at(&self, tick: Ticks) -> Position {
        let tick = tick.clamp(0, MAX_TICKS);
        let j = self
            .meters
            .partition_point(|m| m.at <= tick)
            .saturating_sub(1);
        let (beat, bar) = lengths(self.meters[j]);
        let into = (tick - self.meters[j].at) as u64;
        let in_bar = into % bar;
        Position {
            bar: self.bars[j] + into / bar,
            // Below the numerator, and below a beat of at most 4 · PPQ ticks.
            beat: (in_bar / beat) as u16,
            tick: (in_bar % beat) as u32,
        }
    }

    /// The tick of a bar, beat and tick: the exact inverse of [`TempoMap::position_at`].
    ///
    /// `None` when there is no such place: a beat the bar's meter does not have, a tick past the end of the beat, a
    /// place in the part of a bar that a meter change cuts off, or one past `MAX_TICKS`.
    #[inline]
    pub fn tick_of(&self, position: Position) -> Option<Ticks> {
        let j = self
            .bars
            .partition_point(|&b| b <= position.bar)
            .saturating_sub(1);
        let meter = self.meters[j];
        let (beat, bar) = lengths(meter);
        if position.beat >= meter.numerator || u64::from(position.tick) >= beat {
            return None;
        }
        let into = (position.bar - self.bars[j])
            .checked_mul(bar)?
            .checked_add(u64::from(position.beat) * beat + u64::from(position.tick))?;
        let tick = i64::try_from(into).ok()?.checked_add(meter.at)?;
        let end = self.meters.get(j + 1).map_or(MAX_TICKS + 1, |m| m.at);
        (tick < end).then_some(tick)
    }
}

impl Default for TempoMap {
    /// 48 kHz, 120 bpm, 4/4: [`crate::Tempo::default`] at the default rate.
    fn default() -> TempoMap {
        TempoMap::new(
            48_000,
            &[TempoChange::new(0, 120_000)],
            &[MeterChange::new(0, 4, 4)],
        )
        .expect("the default map is valid")
    }
}

/// The ticks in a beat and in a bar of `meter`, a validated meter (so both are whole and nonzero, and a bar is below
/// 2³³).
#[inline]
fn lengths(meter: MeterChange) -> (u64, u64) {
    let beat = 4 * PPQ as u64 / u64::from(meter.denominator);
    (beat, beat * u64::from(meter.numerator))
}

/// The step of `grid` in ticks for `meter`, a validated meter (so the beat is whole and nonzero).
#[inline]
fn grid_step(meter: MeterChange, grid: Grid) -> i128 {
    let beat = i128::from(4 * PPQ / i64::from(meter.denominator));
    let bar = beat * i128::from(meter.numerator);
    match grid {
        Grid::Beat => beat,
        Grid::Bar => bar,
        Grid::Bars(n) => bar * i128::from(n.get()),
    }
}

/// The tempo rules of [`TempoMap::new`].
fn check_tempos(tempos: &[TempoChange]) -> Result<(), TimeError> {
    let Some(first) = tempos.first() else {
        return Err(TimeError::NoTempos);
    };
    if first.at != 0 {
        return Err(TimeError::FirstTempoNotAtZero(first.at));
    }
    for (index, change) in tempos.iter().enumerate() {
        if change.at > MAX_TICKS {
            return Err(TimeError::PositionOutOfRange(change.at));
        }
        if index > 0 && change.at <= tempos[index - 1].at {
            return Err(TimeError::TemposOutOfOrder { index });
        }
        if !(MIN_MILLI_BPM..=MAX_MILLI_BPM).contains(&change.milli_bpm) {
            return Err(TimeError::TempoOutOfRange {
                index,
                milli_bpm: change.milli_bpm,
            });
        }
        if change.ramp {
            match tempos.get(index + 1) {
                None => return Err(TimeError::RampWithoutEnd { index }),
                Some(next) if next.at.saturating_sub(change.at) > MAX_RAMP_TICKS => {
                    return Err(TimeError::RampTooLong { index });
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

/// The meter rules of [`TempoMap::new`].
fn check_meters(meters: &[MeterChange]) -> Result<(), TimeError> {
    let Some(first) = meters.first() else {
        return Err(TimeError::NoMeters);
    };
    if first.at != 0 {
        return Err(TimeError::FirstMeterNotAtZero(first.at));
    }
    for (index, change) in meters.iter().enumerate() {
        if change.at > MAX_TICKS {
            return Err(TimeError::PositionOutOfRange(change.at));
        }
        if index > 0 && change.at <= meters[index - 1].at {
            return Err(TimeError::MetersOutOfOrder { index });
        }
        if change.numerator == 0
            || !change.denominator.is_power_of_two()
            || change.denominator > MAX_DENOMINATOR
        {
            return Err(TimeError::BadMeter {
                index,
                numerator: change.numerator,
                denominator: change.denominator,
            });
        }
    }
    Ok(())
}

// ---- errors -----------------------------------------------------------------------------------------------------

/// Why a map, or a conversion, was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TimeError {
    /// The sample rate is 0 or above `MAX_SAMPLE_RATE`.
    SampleRateOutOfRange(u32),
    /// There are no tempo pieces.
    NoTempos,
    /// The first tempo piece does not start at tick 0; this is its start.
    FirstTempoNotAtZero(Ticks),
    /// A tempo piece does not start after the one before it.
    TemposOutOfOrder {
        /// The piece's index.
        index: usize,
    },
    /// A tempo is outside `MIN_MILLI_BPM ..= MAX_MILLI_BPM`.
    TempoOutOfRange {
        /// The piece's index.
        index: usize,
        /// Its tempo, in thousandths of a bpm.
        milli_bpm: u32,
    },
    /// A tempo ramp has no tempo after it to go to.
    RampWithoutEnd {
        /// The piece's index.
        index: usize,
    },
    /// A tempo ramp is longer than `MAX_RAMP_TICKS`.
    RampTooLong {
        /// The piece's index.
        index: usize,
    },
    /// There are no meter changes.
    NoMeters,
    /// The first meter change is not at tick 0; this is its tick.
    FirstMeterNotAtZero(Ticks),
    /// A meter change is not after the one before it.
    MetersOutOfOrder {
        /// The change's index.
        index: usize,
    },
    /// A meter's numerator is 0, or its denominator is not a power of two up to `MAX_DENOMINATOR`.
    BadMeter {
        /// The change's index.
        index: usize,
        /// Its numerator.
        numerator: u16,
        /// Its denominator.
        denominator: u16,
    },
    /// A position beyond `MAX_TICKS` (or, from [`ppq_to_ticks`], beyond `±MAX_TICKS`, saturated to `i64`).
    PositionOutOfRange(Ticks),
    /// A quarter-note position is NaN or infinite.
    NotFinite,
}

impl fmt::Display for TimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            TimeError::SampleRateOutOfRange(rate) => {
                write!(
                    f,
                    "sample rate {rate} Hz is outside 1 to {MAX_SAMPLE_RATE} Hz"
                )
            }
            TimeError::NoTempos => write!(f, "a tempo map needs at least one tempo"),
            TimeError::FirstTempoNotAtZero(at) => {
                write!(f, "the first tempo starts at tick {at}, not 0")
            }
            TimeError::TemposOutOfOrder { index } => {
                write!(f, "tempo {index} does not start after the tempo before it")
            }
            TimeError::TempoOutOfRange { index, milli_bpm } => write!(
                f,
                "tempo {index} is {milli_bpm} thousandths of a bpm, outside {MIN_MILLI_BPM} to {MAX_MILLI_BPM}"
            ),
            TimeError::RampWithoutEnd { index } => {
                write!(f, "tempo {index} is a ramp with no tempo after it")
            }
            TimeError::RampTooLong { index } => {
                write!(
                    f,
                    "tempo {index} is a ramp longer than {MAX_RAMP_TICKS} ticks"
                )
            }
            TimeError::NoMeters => write!(f, "a tempo map needs at least one meter"),
            TimeError::FirstMeterNotAtZero(at) => {
                write!(f, "the first meter starts at tick {at}, not 0")
            }
            TimeError::MetersOutOfOrder { index } => {
                write!(f, "meter {index} does not start after the meter before it")
            }
            TimeError::BadMeter {
                index,
                numerator,
                denominator,
            } => write!(
                f,
                "meter {index} is {numerator}/{denominator}: the numerator must be at least 1 and the \
                 denominator a power of two up to {MAX_DENOMINATOR}"
            ),
            TimeError::PositionOutOfRange(at) => {
                write!(f, "position {at} is beyond {MAX_TICKS} ticks")
            }
            TimeError::NotFinite => write!(f, "a quarter-note position is not finite"),
        }
    }
}

impl std::error::Error for TimeError {}

#[cfg(test)]
mod tests {
    //! The private constants.
    use super::*;

    #[test]
    fn the_reduced_factors_are_60_000_over_ppq() {
        assert_eq!(RATE_FACTOR * PPQ as u64, TEMPO_FACTOR * 60_000);
        assert_eq!(gcd(RATE_FACTOR, TEMPO_FACTOR), 1);
        assert_eq!(i64::from(PPQ_SCALE), PPQ);
    }
}
