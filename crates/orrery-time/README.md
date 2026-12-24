![Orrery](../../docs/images/musical-time.png)

# orrery-time

**Pure musical-time arithmetic: tempo and meter, a block's transport, the bar start, note-chase offsets, timed MIDI.**

`orrery-time` is the crate that turns sample frames into musical time in
[Orrery](https://signalsandsorcery.com/components/orrery-musical-time/). It is part of
[Signals & Sorcery](https://signalsandsorcery.com/), a platform for creating and playing interactive music, and one of
the open-source audio components its apps are built from.

## What it is

An audio callback counts frames; a plugin, a sequencer or a metronome needs quarter notes, bars and loop points.
`orrery-time` is that translation as plain data and pure functions, with no dependencies and no unsafe code. It is
the whole of Orrery today: the block arithmetic below, and [integer time and the tempo map](#integer-time-and-the-tempo-map).
Tempo ramps, `Position` and `Lines` are there from version 0.4.1.

- `Tempo`: the tempo (beats per minute) and time signature a clock runs at, plus `bar_origin_ppq`, the quarter
  note where the current meter's bar grid starts, so a clock whose meter changed counts bars from the change, not
  from zero. Built with `Tempo::new`; `Tempo::default()` is 120 bpm in 4/4.
- `Transport`: everything a block needs to know about musical time, the shape a plugin host fills a plugin's
  transport information from: the position in quarter notes (`ppq`), seconds and samples, the tempo and the packed
  time signature, the loop points, the start of the current bar, and the `flags` bits (`BF_PLAYING`, `BF_LOOPING`,
  `BF_RECORDING`, `BF_LOOP_POINTS_VALID`, `BF_BAR_START_VALID`). `Transport::at` builds it for a block from the
  clock's frame position, the loop length, the sample rate and the tempo; `Transport::at_ranged` takes a loop that
  starts after frame 0. A looping clock wraps the position the way a DAW's play head jumps back at the loop end.
- `bar_start`: the last whole bar at or before a position, counted from a meter's origin. With origin 0 it is
  `floor(ppq / bar) * bar`, bit for bit.
- `quarters_per_bar`, `frames_per_quarter`, `quarters_to_frames` and `ppq_at`: a meter's bar in quarter notes
  (`numerator * 4 / denominator`), a quarter note in frames (`60 * rate / bpm`), quarter notes as frames
  (`quarters * 60 * rate / bpm`), and a frame's position in quarter notes. Each is unrounded and states its order of
  operations, so programs that round their own way (to nearest, ties away; or half up) agree with each other bit for bit.
- `chase_frames`: when playback starts or loops in the middle of a note, an instrument is sent that note again.
  This gives the small start offset and the end margin, in frames at a sample rate (5 and 4 frames at 48 kHz), that
  make the chased note start cleanly and skip notes about to end.
- `TimedMidi`: a three-byte MIDI message at a frame relative to the loop start.

The structs are `#[non_exhaustive]`: build them with their constructors, so a field added later does not break you.

## How it fits

Orrery is in the bottom row of Signals & Sorcery, beside Runecraft, and depends on nothing.

- [Summoner](https://signalsandsorcery.com/components/summoner-plugin-host/) uses `Tempo`, `Transport` and the
  chase offsets to give hosted plugins their transport and to chase held notes. It uses them today.
- [Procession](https://signalsandsorcery.com/components/procession-timeline-engine/) places the events of a timeline with `TempoMap`.

What it deliberately does not do: no scheduling (which note plays in a block is a sequencer's decision), no clock of
its own (it never reads the system clock or owns a thread), no MIDI input or output, no project data.

## Quick start

The crate's running example: where a looping 7/8 clock at 120 bpm stands at the start of a few 512-frame blocks.

```rust
//! A block's transport: where a looping 7/8 clock at 120 bpm stands at the start of each 512-frame block, as a plugin
//! host writes it for the plugin (quarter notes, seconds, the bar start and the transport bits), and the chase offsets
//! at 48 kHz. Run it with `cargo run -p orrery-time --example transport`.
use orrery_time::{
    BF_BAR_START_VALID, BF_LOOPING, BF_PLAYING, Tempo, Transport, bar_start, chase_frames,
};

const SAMPLE_RATE: f64 = 48_000.0;
const BLOCK: u64 = 512;

fn main() {
    let tempo = Tempo::new(120.0, 7, 8, 0.0);
    // Two bars of 7/8 (3.5 quarter notes each) at 120 bpm: 7 quarter notes, 3.5 s, 168,000 frames.
    let loop_frames = (7.0 * 60.0 / tempo.bpm * SAMPLE_RATE) as u64;
    let mut out = Vec::new();
    for block in [0, 1, 100, 328, 329] {
        let pos = block * BLOCK;
        let t = Transport::at(pos, loop_frames, SAMPLE_RATE, tempo, true);
        assert_eq!(
            t.flags & (BF_PLAYING | BF_LOOPING | BF_BAR_START_VALID),
            BF_PLAYING | BF_LOOPING | BF_BAR_START_VALID
        );
        // The bar start is the last whole 3.5-quarter-note bar at or before the position.
        assert_eq!(t.bar_start_ppq, bar_start(t.ppq, 0.0, 3.5));
        out.push(format!(
            "block {block:>3}: frame {:>6}  ppq {:>8.4}  {:>7.4} s  bar starts at ppq {}",
            t.time_samples, t.ppq, t.time_seconds, t.bar_start_ppq
        ));
    }
    let (offset, margin) = chase_frames(SAMPLE_RATE);
    out.push(format!(
        "chase at {SAMPLE_RATE} Hz: offset {offset} frames, end margin {margin} frames"
    ));
    for l in out {
        println!("{l}");
    }
}

#[test]
fn the_example_runs() {
    main();
}
```

```sh
cargo run -p orrery-time --example transport
```

`cargo test` runs the same example as a test.

## Integer time and the tempo map

Musical positions are integer `Ticks` at `PPQ = 26_880` per quarter note. That makes these whole ticks:
- binary note values down to a 1/1024 note;
- their triplets, quintuplets and septuplets;
- one tick of each MIDI resolution 96, 192, 240, 384, 480 and 960.

A `TempoMap` holds tempo pieces and meter changes. Each tempo is a whole number of thousandths of a bpm, so every
conversion is an exact rational. You build the map once, off the audio thread; after that it is read-only and
`Send + Sync`.

**The five contract functions:**
- **`sample_rate()`** is never zero.
- **`frame_at(t)`** follows the reference rule: `Fᵢ + ⌈(t − tᵢ) · fs · 60 000 / (mᵢ · PPQ)⌉` within piece i. Each
  piece is anchored at the rounded frame of its first tick. Frames always round up, never to nearest.
- **`tick_at_or_after(f)`** is the least tick whose frame is at least `f`. So `frame_at(t) ≥ f` exactly when
  `t ≥ tick_at_or_after(f)`.
- **`next_tempo_change(after)`** is the next piece start strictly after `after`, counting tick 0 and equal tempos.
- **`next_grid(after, grid)`** is the next beat, bar or `n`-bar boundary strictly after `after`. Each meter's grid is
  counted from its own change, and every change is a boundary.
- **`milli_bpm_at(tick)`** is the tempo there. A piece made with **`TempoChange::ramp()`** moves to the next piece's tempo
  evenly over time: four quarter notes from 60 to 120 bpm take as long as four at 90.
- **`position_at(tick)`** is the bar, beat and tick to show a person (`Position`; it prints as `3.2.0`), and
  **`tick_of(position)`** the tick of such a place, or `None` when the song has no such place.
- **`nearest_line(tick, lines)`** is the line nearest to a tick, for correcting the timing of a played note. `Lines`
  are a note value apart (`Lines::of(16)` for sixteenths), plain or `.triplets()`, with `.swing(per_mille)` if every
  second line of a bar is to come later. The lines of each bar count from its bar line, and half way goes to the
  later line. **`toward(tick, line, per_mille)`** moves a tick a part of the way to its line, in whole ticks: 0 leaves
  it, 1000 puts it on the line.

**Cost.** Each lookup is a binary search plus at most two 64-bit divisions, and allocates nothing. Within a ramp it is a
few 128-bit products or one 128-bit division instead: several times the cost, still well under a microsecond.

**Range.** Positions run up to `MAX_TICKS = 2⁵⁰`, sample rates from 1 to 768 000 Hz, and tempos from 1 to 999 bpm.
Past the horizon, results saturate.

```rust
//! A tempo map: 120 bpm in 4/4, then 90 bpm in 7/8 from bar 3, at 48 kHz, and where its ticks, frames, tempo
//! changes and bars fall. Run it with `cargo run -p orrery-time --example tempo_map`.
use orrery_time::{Grid, MeterChange, PPQ, TempoChange, TempoMap};
use std::num::NonZeroU32;

fn main() {
    // 120 bpm in 4/4, then 90 bpm in 7/8 from bar 3.
    let bar = 4 * PPQ;
    let map = TempoMap::new(
        48_000,
        &[
            TempoChange::new(0, 120_000),
            TempoChange::from_bpm(2 * bar, 90.0),
        ],
        &[MeterChange::new(0, 4, 4), MeterChange::new(2 * bar, 7, 8)],
    )
    .expect("a valid map");

    assert_eq!(map.frame_at(PPQ), 24_000); // one quarter note at 120 bpm, 48 kHz
    assert_eq!(map.frame_at(2 * bar), 192_000); // two bars
    assert_eq!(map.tick_at_or_after(24_000), PPQ - 1); // ⌈26 879 × 25/28⌉ is already 24 000
    assert_eq!(map.next_tempo_change(0), Some(2 * bar));
    assert_eq!(map.next_grid(2 * bar, Grid::Bar), 2 * bar + 7 * PPQ / 2); // one 7/8 bar
    assert_eq!(
        map.next_grid(-1, Grid::Bars(NonZeroU32::new(2).unwrap())),
        0
    );
}
```


**Converting a float position.** `ppq_to_ticks` converts an `f64` quarter-note position to the nearest tick, ties to
even, and `ticks_to_ppq` converts back. Within the range, the round trip is exact.

## Realtime and safety

- Every function is pure and safe to call from the audio callback: no allocation, no lock, no system call. The
  functions a callback reaches are `#[inline]`, so a caller in another crate pays nothing for the crate boundary.
  The one exception is building a `TempoMap`, which allocates its two lists: build it off the audio thread. Its
  lookups allocate nothing.
- Inputs are defended: a non-finite or non-positive sample rate falls back to 48 kHz, a bad tempo to 120 bpm, a zero
  numerator or denominator to 1, and a non-finite bar origin to 0, instead of producing NaN.
- `#![forbid(unsafe_code)]`, and no dependencies.

## Platform support

Pure Rust with no dependencies, so it builds wherever Rust does. It is tested automatically on macOS,
Windows and Linux.

## Planned

Many named transports on one timeline, a clock trait with a fake clock for tests, and richer MIDI events. None of these exist yet.

## Licence

MIT. See [LICENSE](../../LICENSE).

## Related

- [The repository's README](../../README.md)
- [Orrery](https://signalsandsorcery.com/components/orrery-musical-time/) ·
  [Runecraft](https://signalsandsorcery.com/components/runecraft-audio-core/) ·
  [Summoner](https://signalsandsorcery.com/components/summoner-plugin-host/) ·
  [all components](https://signalsandsorcery.com/components/)
