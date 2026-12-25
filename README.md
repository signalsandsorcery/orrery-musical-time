![Orrery](docs/images/musical-time.png)

# Orrery

**Musical time: tempo and meter, transports, bar, beat and sample maths, timed MIDI.**

Part of [Signals & Sorcery](https://signalsandsorcery.com/), a platform for creating and playing interactive music. Orrery is one of
the open-source audio components its apps are built from, and it works on its own in your application.

**Status: [Ready to use](https://signalsandsorcery.com/components/#what-the-status-means).** Version 0.4.1, tested automatically on macOS, Windows and Linux; ten of our [example apps](https://signalsandsorcery.com/examples/) keep time with it. `orrery-time` contains transport arithmetic, timed MIDI and an integer tempo map.

[Orrery docs](https://signalsandsorcery.com/components/orrery-musical-time/) · [Grimoire](https://github.com/signalsandsorcery/grimoire-daw-engine) · [Lab](https://github.com/signalsandsorcery/studio) · [All components](https://signalsandsorcery.com/components/) · [For agents](https://signalsandsorcery.com/#for-agents) · [llms.txt](https://signalsandsorcery.com/llms.txt)

The [crate guide](crates/orrery-time/README.md) describes the current API. The roadmap below lists planned work.

## What it does

An audio callback counts samples. Musicians count bars and beats. Almost every audio application has to translate
between the two, and almost every one writes its own version of it: what quarter note is this frame, where did the
current bar start, what should a plugin be told about the loop, when does this MIDI event land inside this block.
Orrery is that arithmetic as a small, dependency-free crate that a sequencer, a plugin host, a game's music system
and a full DAW engine can all share.

### What exists today

This is the main branch. "From 0.4.1" marks what version 0.4.0 does not have.

- **`Tempo`**: the tempo and meter a clock runs at (beats per minute, time signature), plus the musical position
  where the current meter's bar grid starts. That origin lets a clock with a meter change count bars from where the
  new meter began, not from zero.
- **`Transport`**: everything a block needs to know about musical time. That is: whether the clock is playing or
  looping, the position in quarter notes, seconds and samples, the tempo and time signature, the loop points, and the
  start of the current bar. It is built for a block from the clock's frame position, the loop range, the sample rate
  and the tempo. A looping clock wraps the position the way a DAW's play head jumps back at the loop end. Its flag
  bits say whether it is playing, looping or recording and which fields are valid, so a plugin host can fill a
  plugin's transport information from it.
- **`bar_start`**: the last whole bar at or before a position, counted from a meter's origin.
- **Bars, quarter notes and frames**: `quarters_per_bar`, `frames_per_quarter`, `quarters_to_frames` and `ppq_at`,
  unrounded and in a stated order of operations, so programs that round their own way still agree bit for bit.
- **Note chasing offsets**: when playback starts (or loops) in the middle of a note, an instrument has to be sent
  that note again so it sounds. Orrery gives the small offset and end margin at a sample rate that make the chased
  note start cleanly and skip notes about to end.
- **`TimedMidi`**: a short MIDI message at a frame relative to the loop start.
- **Integer ticks and `TempoMap`**: musical positions as whole ticks at 26 880 per quarter note, and a tempo and meter
  map built once and then read-only. It converts ticks to frames and back exactly, with integer arithmetic that gives
  the same frames on every target, and finds the next tempo change and the next beat, bar or `n`-bar boundary.
  A tempo can be held or, from 0.4.1, ramp to the next one (a ritardando, an accelerando), just as exactly.
- **`Position`** (from 0.4.1): bar, beat and tick for a ruler or a position display (`3.2.0`), and exactly back to the tick. Bars run
  on through meter changes, also when a change cuts a bar short.
- **Lines for notes** (from 0.4.1; `Lines`, `nearest_line`, `toward`): the line nearest to a tick, a note value apart, plain or in
  triplets, with swing; and a tick moved a part of the way to its line. This is the arithmetic for correcting the
  timing of played notes. The lines of each bar count from its bar line, in whole ticks.

Every function is pure and safe to call from the audio callback: no allocation, no lock, no system call (building a
`TempoMap` allocates, so do that off the audio thread). The hot
functions are `#[inline]` so callers in other crates pay nothing for the crate boundary. The crate has no
dependencies and no unsafe code. Inputs are defended: a non-finite or zero sample rate or tempo falls back to a sane
default instead of producing NaN.

### What is planned

- **Many named transports** on one timeline, each with its own play state, position and loop range, for apps that run
  several clocks at once (two decks, a clip launcher beside an arrangement, a looper).
- **A clock trait** with a real host clock and a fake clock for tests.
- **More quantisation helpers**, beyond the map's next beat, bar and `n`-bar boundary.
- **Richer events**: longer MIDI messages and MIDI 2.0 style per-note data, without forcing every user to pay for them.

## The crate

| Crate | What it holds |
|---|---|
| [`orrery-time`](crates/orrery-time/README.md) | `Tempo`, `Transport` (with its `BF_*` flag bits), `bar_start`, the bar, quarter-note and frame conversions, `chase_frames`, `TimedMidi`, and integer `Ticks` with `TempoMap`: pure functions and plain data, no dependencies, no unsafe code |

## Quick start

You need [Rust](https://rustup.rs) 1.99.1 or later. On Windows, its installer also offers the C++ build tools that it needs. On a new Linux
machine, also install a C linker (`sudo apt install build-essential` on Ubuntu). Then, in your project's folder (`cargo new my-app` makes one):

```sh
cargo add orrery-time
```

It is on [crates.io](https://crates.io/crates/orrery-time) and has no features to choose. To follow the main branch instead:
`cargo add orrery-time --git https://github.com/signalsandsorcery/orrery-musical-time`.

`frame_at` rounds up: it gives the first frame that is not before the tick.

The crate's running example, where a looping 7/8 clock at 120 bpm stands at the start of a few 512-frame blocks:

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

A plugin host passes the same `Transport` to a plugin. A sequencer uses it to decide which events fall in the block.
A metronome uses `bar_start` to find the downbeat. The structs are `#[non_exhaustive]`: build them with
`Tempo::new`, `Transport::at` (or `Transport::at_ranged`, for a loop that starts after frame 0) and `TimedMidi::new`.

## Design principles

- **Pure and callback-safe.** Plain data and pure functions. No threads, no I/O, no allocation on any path the audio
  thread reaches. A tempo map is built on a control thread and read without allocating.
- **Exact and predictable.** A constant meter gives the plain `floor(ppq / bar) * bar` bit for bit, and the tempo
  map's round trips between ticks and frames are tested. Edge cases (positions before an origin, loop wraps,
  invalid inputs) are defined and tested, not left to chance.
- **No global state.** Every clock is a value you own.
- **No dependencies.** It should be cheap to add to anything, including a plugin or a game.
- **Headless.** It knows nothing about displays; the bar, beat and tick output is data for one.
- **Portable.** Pure Rust, so it builds anywhere Rust does: macOS, Windows and Linux. It's a natural fit for
  WebAssembly and Web Audio players, and a `no_std` build is a later exploration.

## Platform support

Pure Rust with no dependencies, so it builds wherever Rust does. It is exercised daily on macOS (Apple silicon), and
its tests pass on Linux (x86_64) and Windows (x86_64), where CI runs them on every push.

## How it fits

Orrery is in the bottom row of Signals & Sorcery, beside [Runecraft](https://github.com/signalsandsorcery/runecraft-audio-core).
It depends on nothing.

- [Summoner](https://github.com/signalsandsorcery/summoner-plugin-host) uses `Tempo`, `Transport` and the chase offsets to give
  hosted plugins the transport and to chase notes. It uses them today.
- [Procession](https://github.com/signalsandsorcery/procession-timeline-engine) uses the tempo and meter map to decide what
  falls in each block. It uses it today.
- [Tapestry](https://github.com/signalsandsorcery/tapestry-session-model) will store a project's tempo and meter maps in Orrery's
  types.
- [Grimoire](https://github.com/signalsandsorcery/grimoire-daw-engine) builds its tempo map with it today.

What Orrery deliberately doesn't do:

- **No scheduling.** Deciding which clip or note plays in a block is Procession's job. Orrery answers "what time is
  it", not "what happens now".
- **No clocks of its own.** It doesn't read the system clock or own a thread. A host clock will come in through a
  trait.
- **No MIDI I/O.** Talking to MIDI hardware is for crates such as midir.
- **No project data.** It doesn't know about tracks, clips or songs.

## The Signals & Sorcery components

Signals & Sorcery is a platform for creating and playing interactive music
([signalsandsorcery.com](https://signalsandsorcery.com)). An artist writes a song in the desktop app and exports one
`.sasplay` file, and a listener chooses a path through it in the Minstrel player. The desktop app ships on the web at [Web Lab](https://signalsandsorceryapi.com/lab/) and on desktop as Lab
(Lab is its planned name) and exports linear audio. Interactive export and the player are in development.

The apps are built from the open-source components below. Each one is useful on its own, and together they make a
complete engine for audio applications and DAWs. Components meet at small published interfaces (traits, plain data
types, a wire protocol and documented file formats), never at each other's internals, so any one of them can be
replaced by another crate or by your own code.

| Component | Repository | Role |
|---|---|---|
| [Runecraft](https://signalsandsorcery.com/components/runecraft-audio-core/) | [runecraft-audio-core](https://github.com/signalsandsorcery/runecraft-audio-core) | Shared contracts, realtime safety, process isolation and realtime-safe logging: the floor every other component stands on |
| [Orrery](https://signalsandsorcery.com/components/orrery-musical-time/) | [orrery-musical-time](https://github.com/signalsandsorcery/orrery-musical-time) | Tempo and meter, transports, bar, beat and sample maths, timed MIDI |
| [Summoner](https://signalsandsorcery.com/components/summoner-plugin-host/) | [summoner-plugin-host](https://github.com/signalsandsorcery/summoner-plugin-host) | Out-of-process VST3 and Audio Unit plugin hosting with crash isolation |
| [Aethergate](https://signalsandsorcery.com/components/aethergate-audio-platform/) | [aethergate-audio-platform](https://github.com/signalsandsorcery/aethergate-audio-platform) | Audio devices: CoreAudio, cpal, WASAPI and simulated devices (shared-memory meters planned) |
| [Leyline](https://signalsandsorcery.com/components/leyline-audio-graph/) | [leyline-audio-graph](https://github.com/signalsandsorcery/leyline-audio-graph) | A realtime audio graph with delay compensation and frame-timed events |
| [Cantrips](https://signalsandsorcery.com/components/cantrips-audio-dsp/) | [cantrips-audio-dsp](https://github.com/signalsandsorcery/cantrips-audio-dsp) | Effects, a sampler, time-stretch, meters and a synth kit, on plain audio buffers |
| [Scriptorium](https://signalsandsorcery.com/components/scriptorium-audio-media/) | [scriptorium-audio-media](https://github.com/signalsandsorcery/scriptorium-audio-media) | WAV, AIFF, FLAC and MIDI files, crash-safe recording, streaming from disk and a sample store |
| [Tapestry](https://signalsandsorcery.com/components/tapestry-session-model/) | [tapestry-session-model](https://github.com/signalsandsorcery/tapestry-session-model) | A crash-safe project store (tracks, clips, scenes and undo planned) |
| [Procession](https://signalsandsorcery.com/components/procession-timeline-engine/) | [procession-timeline-engine](https://github.com/signalsandsorcery/procession-timeline-engine) | What plays in each block: regions, notes, automation, launches |
| [Grimoire](https://signalsandsorcery.com/components/grimoire-daw-engine/) | [grimoire-daw-engine](https://github.com/signalsandsorcery/grimoire-daw-engine) | The assembled engine and its headless JSON-RPC protocol |
| [Familiar](https://signalsandsorcery.com/components/familiar-plugin-sdk/) | [familiar-plugin-sdk](https://github.com/signalsandsorcery/familiar-plugin-sdk) | Extension SDK: processors, instruments and panel permission checks (next: a panel API) |
| [Glyphwork](https://signalsandsorcery.com/components/glyphwork-audio-ui/) | [glyphwork-audio-ui](https://github.com/signalsandsorcery/glyphwork-audio-ui) | Audio widgets for web pages: knobs, faders, meters, piano keys, a piano roll, waveforms |

The interactive side has its own repositories.
[Wayfinder](https://github.com/signalsandsorcery/wayfinder-interactive-music) chooses and times the change from one
part of a song to the next, [Minstrel](https://github.com/signalsandsorcery/minstrel-audio-player) is the player,
a developer preview, and the [`.sasplay` contract](https://github.com/signalsandsorcery/runepact-contract) defines the file
between them.

Dependencies point down, never up. A component may depend on components in the rows below it, never on one above
it, and most need far less than everything below them.

```text
Extend and display   Familiar, Glyphwork
The engine           Grimoire
Musical structure    Tapestry, Procession
Signal flow          Leyline
Sound and devices    Cantrips, Scriptorium, Aethergate, Summoner
The floor            Runecraft, Orrery
```

## Licence

MIT. See [LICENSE](LICENSE).
