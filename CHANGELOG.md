# Changelog

Orrery is pre-1.0: a minor release may change the public API. Each such change is listed here.

## Unreleased

### Added

- **Lines for notes.** `Lines::of(note)` are lines one note value apart, `.triplets()` three in the time of two, and
  `.swing(per_mille)` moves every second line of a bar later (500 is none, at most 750). `TempoMap::nearest_line`
  gives the line nearest to a tick: counted from the bar line of its bar, in any meter and through meter changes, and
  half way goes to the later line. `toward(tick, line, per_mille)` moves a tick a part of the way to its line, to the
  nearest tick. Together they are the arithmetic for correcting the timing of played notes by an amount.

Nothing that was there has changed.

## 0.4.1 (2026-12-24)

### Added

- **Tempo ramps:** `TempoChange::ramp` (field `ramp`). A tempo is held until the next one, or ramps to it. The tempo moves
  evenly over time, so a ramp lasts as long as its mean tempo would, and its frames are as exact as a held tempo's.
  `milli_bpm_at` says where a ramp has come to. A ramp without a tempo after it, or longer than `MAX_RAMP_TICKS` (2³⁴
  ticks), is refused.
- **A place to show to a person:** `TempoMap::position_at` gives a `Position` (bar, beat and tick, counted from 0, written
  from 1: `3.2.0`) and `tick_of` goes back exactly, or says that there is no such place. Bars run on through meter
  changes; a change inside a bar cuts it short.

Nothing that was there has changed.

## 0.4.0

### Added

- **Integer musical time.**
  - `Ticks = i64` at `PPQ = 26_880` ticks per quarter note (2⁸ · 3 · 5 · 7), and `Frame = u64`.
  - `ticks_to_ppq` (correctly rounded; exact for multiples of 105 ticks).
  - `ppq_to_ticks` (nearest tick, ties to even, computed exactly from the float) and `ppq_to_ticks_exact`.
  - `milli_bpm` (a float tempo rounded to thousandths, ties to even).
- **`TempoMap`, a tempo and meter map.** It is built and validated once, then read-only. It has five contract
  functions:
  - `sample_rate`;
  - `frame_at`, which follows the reference rule `Fᵢ + ⌈(t − tᵢ) · fs · 60 000 / (mᵢ · PPQ)⌉`, anchored per piece;
  - `tick_at_or_after`, which forms a Galois connection with `frame_at`;
  - `next_tempo_change`;
  - `next_grid`, with `Grid::{Beat, Bar, Bars(n)}`.

  It also has the readers `tempos`, `meters`, `milli_bpm_at` and `meter_at`, and a `Default` of 48 kHz, 120 bpm, 4/4.
- **The map's inputs:** `TempoChange`, `MeterChange` and `Grid`, all `#[non_exhaustive]`.
- **The error type:** `TimeError`.
- **Constants:** `MAX_TICKS` (2⁵⁰), `MAX_SAMPLE_RATE` (768 000), `MIN_MILLI_BPM` / `MAX_MILLI_BPM` (1 and 999 bpm),
  and `MAX_DENOMINATOR` (1024).
- **Float musical time, unrounded:** `quarters_per_bar` (now public: `numerator × 4 / denominator`),
  `frames_per_quarter` (`60 × sample_rate / bpm`), `quarters_to_frames` (`quarters × 60 × sample_rate / bpm`, left to
  right) and `ppq_at` (a frame's position in quarter notes under one tempo section). Each documents its order of
  operations and leaves rounding and input checks to the caller. A test holds each equal bit for bit to its stated
  expression.

### Behaviour

- **Integer arithmetic.** Every map conversion is exact integer arithmetic (`u64` in `frame_at` and
  `tick_at_or_after`), so the frames are identical on every target.
- **Lookup cost.** Each lookup is a binary search, with no allocation.
- **The map always rounds up.** A piece's frames are ceilings from its anchor, never rounded to nearest.
- **Every tempo-piece start is a change.** That includes tick 0 and a start whose tempo equals the previous one.
  Pieces are never merged, because merging would move frames.
- **Past the horizon, results saturate.** `frame_at(t > MAX_TICKS) = u64::MAX`. Past `frame_at(MAX_TICKS)`,
  `tick_at_or_after` returns `MAX_TICKS + 1`, and `next_grid` is capped at `MAX_TICKS + 1`.
- **Tempos are held in thousandths of a bpm only.** A Standard MIDI File tempo in microseconds per quarter usually
  loses a little: 461 538 µs is 130.000 13 bpm, which is held as 130 000.

### Unchanged

- Every existing public item: `Tempo`, `bar_start`, `chase_frames`, `TimedMidi`, `Transport` and the `BF_*` bits.
  `Transport`'s `f64` arithmetic and the host's `jsRound` change frames are not touched.

### Note for hosts

- **Moving change frames to `TempoMap::frame_at` is a separate, visible change.** `frame_at` rounds a change frame
  up, while the host's plan rounds it to nearest (`jsRound`). Wherever the musical position's fraction of a frame is
  below ½, a change frame moves one frame later. Make that move in its own release and say so.

### Interface notes since the design review

- `TimeError::NoMeters` reports an empty meter list. The design folded it into `FirstMeterNotAtZero`, which had no
  meaningful payload for that case.
- `MAX_DENOMINATOR` names the denominator bound.

The version follows Runecraft and Summoner 0.4. CI now runs the tests on Windows too.

## 0.3.0

No change in the crate: the version follows Runecraft and Summoner 0.3.

## 0.2.0

### Added

- A public-API drift test (`orrery-time`'s `tests/public_api.rs`): the crate's surface must equal its `api/` snapshot.

### Changed

- Documentation explains the design in words instead of citing internal design labels. No public API change.

## 0.1.0

The first public release.
