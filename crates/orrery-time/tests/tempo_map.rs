//! The tempo map: the reference rule against hand-worked values and a `u128` oracle, the Galois connection over
//! random maps, grid boundaries across meter changes, the range edges, the tick conversions, and one test for each
//! reviewed answer that changes behaviour.

use core::num::NonZeroU32;

use orrery_time::{
    Frame, Grid, Lines, MAX_DENOMINATOR, MAX_MILLI_BPM, MAX_RAMP_TICKS, MAX_SAMPLE_RATE, MAX_TICKS,
    MIN_MILLI_BPM, MeterChange, PPQ, Position, TempoChange, TempoMap, Ticks, TimeError, milli_bpm,
    ppq_to_ticks, ppq_to_ticks_exact, ticks_to_ppq, toward,
};

// ---- helpers ----------------------------------------------------------------------------------------------------

const FOUR_FOUR: &[(Ticks, u16, u16)] = &[(0, 4, 4)];

/// A map that must be valid.
fn build(rate: u32, tempos: &[(Ticks, u32)], meters: &[(Ticks, u16, u16)]) -> TempoMap {
    let t: Vec<TempoChange> = tempos
        .iter()
        .map(|&(at, m)| TempoChange::new(at, m))
        .collect();
    let m: Vec<MeterChange> = meters
        .iter()
        .map(|&(at, n, d)| MeterChange::new(at, n, d))
        .collect();
    TempoMap::new(rate, &t, &m).expect("a valid map")
}

/// `Grid::Bars(n)`.
fn bars(n: u32) -> Grid {
    Grid::Bars(NonZeroU32::new(n).expect("nonzero"))
}

/// The reference rule, written out literally in `u128`:
/// `Fᵢ + ⌈(t − tᵢ) · fs · 60 000 / (mᵢ · PPQ)⌉`, with each `Fᵢ₊₁` evaluated with piece i.
fn oracle(rate: u32, tempos: &[TempoChange], t: Ticks) -> u128 {
    let fs = u128::from(rate);
    let mut anchor = 0u128;
    for (i, piece) in tempos.iter().enumerate() {
        let den = u128::from(piece.milli_bpm) * PPQ as u128;
        match tempos.get(i + 1) {
            Some(next) if t >= next.at => {
                anchor += ((next.at - piece.at) as u128 * fs * 60_000).div_ceil(den);
            }
            _ => return anchor + ((t - piece.at) as u128 * fs * 60_000).div_ceil(den),
        }
    }
    unreachable!("the last piece returns")
}

/// SplitMix64 (Steele, Lea and Flood, 2014), with fixed seeds, so every run sees the same cases.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Below `n` (the modulo bias is irrelevant here).
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// In `lo ..= hi`, for `hi − lo < u64::MAX`.
    fn inclusive(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }

    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize]
    }
}

const RATES: [u32; 13] = [
    1, 2, 3, 7, 1_000, 8_000, 22_050, 44_100, 48_000, 88_200, 96_000, 192_000, 768_000,
];

/// One to six pieces, with gaps of a few ticks up to a quarter of the range, and tempos at both extremes, random,
/// or equal to the previous piece's.
fn random_tempos(rng: &mut Rng) -> Vec<TempoChange> {
    let n = rng.inclusive(1, 6);
    let max_gap = rng.pick(&[3u64, 60, 200_000, MAX_TICKS as u64 / 4]);
    let mut at: Ticks = 0;
    let mut out: Vec<TempoChange> = Vec::new();
    for i in 0..n {
        if i > 0 {
            let gap = rng.inclusive(1, max_gap) as i64;
            if at + gap > MAX_TICKS {
                break;
            }
            at += gap;
        }
        let milli = match rng.below(4) {
            0 => MIN_MILLI_BPM,
            1 => MAX_MILLI_BPM,
            2 => out.last().map_or(120_000, |t| t.milli_bpm),
            _ => rng.inclusive(u64::from(MIN_MILLI_BPM), u64::from(MAX_MILLI_BPM)) as u32,
        };
        out.push(TempoChange::new(at, milli));
    }
    out
}

// ---- the reference rule -----------------------------------------------------------------------------------------

#[test]
fn the_reference_rule_matches_hand_worked_values() {
    // 48 kHz, 120 bpm: 25/28 frames per tick.
    let m = build(48_000, &[(0, 120_000)], FOUR_FOUR);
    assert_eq!(m.frame_at(0), 0);
    assert_eq!(m.frame_at(1), 1);
    assert_eq!(m.frame_at(28), 25);
    assert_eq!(m.frame_at(PPQ), 24_000);

    // 44.1 kHz, 120 bpm: 105/128.
    let m = build(44_100, &[(0, 120_000)], FOUR_FOUR);
    assert_eq!(m.frame_at(128), 105);
    assert_eq!(m.frame_at(129), 106, "⌈105.82⌉");
    assert_eq!(m.frame_at(PPQ), 22_050);

    // 96 kHz, 140 bpm: 75/49.
    let m = build(96_000, &[(0, 140_000)], FOUR_FOUR);
    assert_eq!(m.frame_at(PPQ), 41_143, "⌈41 142.857⌉");

    // A tempo change at one quarter note: 44.1 kHz, 120 then 93.5 bpm (1575/1496 frames per tick).
    let m = build(44_100, &[(0, 120_000), (PPQ, 93_500)], FOUR_FOUR);
    assert_eq!(m.frame_at(PPQ), 22_050);
    assert_eq!(
        m.frame_at(2 * PPQ),
        22_050 + 28_300,
        "22 050 + ⌈28 299.465⌉"
    );
}

#[test]
fn each_piece_is_anchored_at_the_rounded_frame_of_its_first_tick() {
    // 48 kHz: 120 bpm from tick 0 (25/28), 90 bpm from tick 1 (25/21).
    let m = build(48_000, &[(0, 120_000), (1, 90_000)], FOUR_FOUR);
    assert_eq!(m.frame_at(1), 1, "F₁ = ⌈25/28⌉");
    assert_eq!(m.frame_at(16), 19, "1 + ⌈17.857⌉");
    assert_eq!(m.frame_at(17), 21, "1 + ⌈19.048⌉");
    // One unanchored ceiling would give ⌈25/28 + 16 · 25/21⌉ = ⌈11 725 / 588⌉ = 20.
    assert_eq!((25u64 * 21 + 16 * 25 * 28).div_ceil(28 * 21), 20);
    // The inverse: frame 20 has no tick of its own.
    assert_eq!(m.tick_at_or_after(19), 16);
    assert_eq!(m.tick_at_or_after(20), 17);
    assert_eq!(m.tick_at_or_after(21), 17);
    assert_eq!(m.tick_at_or_after(1), 1);
    assert_eq!(m.tick_at_or_after(0), 0);
}

#[test]
fn the_range_edge_matches_the_hand_value_and_the_oracle() {
    // 1 bpm at 768 kHz: frame_at(2⁵⁰) = ⌈2⁵⁰ · 12 000 / 7⌉; 7 · 1 930 114 126 015 926 857 = 2⁵⁰ · 12 000 − 1.
    let tempos = [TempoChange::new(0, MIN_MILLI_BPM)];
    let m = TempoMap::new(MAX_SAMPLE_RATE, &tempos, &[MeterChange::new(0, 4, 4)]).expect("valid");
    assert_eq!(m.frame_at(MAX_TICKS), 1_930_114_126_015_926_858);
    assert_eq!(
        u128::from(m.frame_at(MAX_TICKS)),
        oracle(MAX_SAMPLE_RATE, &tempos, MAX_TICKS)
    );
    assert!(m.frame_at(MAX_TICKS) < 1 << 61);
}

// ---- the Galois connection, the oracle and monotonicity over random maps ----------------------------------------

#[test]
fn frame_at_and_tick_at_or_after_form_a_galois_connection_on_random_maps() {
    let mut rng = Rng(0x0DD5_EED5_0000_0001);
    for _ in 0..200 {
        let rate = if rng.below(3) == 0 {
            rng.inclusive(1, u64::from(MAX_SAMPLE_RATE)) as u32
        } else {
            rng.pick(&RATES)
        };
        let tempos = random_tempos(&mut rng);
        let map =
            TempoMap::new(rate, &tempos, &[MeterChange::new(0, 4, 4)]).expect("a valid random map");
        let horizon = map.frame_at(MAX_TICKS);
        let last = tempos.last().expect("one piece").at;

        let mut ticks: Vec<Ticks> = vec![0, 1, 2, MAX_TICKS - 1, MAX_TICKS, MAX_TICKS + 1];
        for change in &tempos {
            for off in -2..=2 {
                let t = change.at + off;
                if (0..=MAX_TICKS + 1).contains(&t) {
                    ticks.push(t);
                }
            }
        }
        for _ in 0..20 {
            let near = (last as u64 + 1_000_000).min(MAX_TICKS as u64);
            ticks.push(rng.inclusive(0, near) as i64);
            ticks.push(rng.inclusive(0, MAX_TICKS as u64) as i64);
        }
        ticks.sort_unstable();

        // The rule against the oracle, and monotonicity.
        let mut prev: Frame = 0;
        for &t in &ticks {
            let f = map.frame_at(t);
            if t <= MAX_TICKS {
                assert_eq!(
                    u128::from(f),
                    oracle(rate, &tempos, t),
                    "rate {rate}, {tempos:?}, tick {t}"
                );
            } else {
                assert_eq!(f, Frame::MAX);
            }
            assert!(f >= prev, "monotone at tick {t}");
            prev = f;
        }

        // The connection.
        let mut frames: Vec<Frame> = vec![0, 1, horizon, horizon + 1, Frame::MAX];
        for &t in &ticks {
            let f = map.frame_at(t);
            frames.extend([f.saturating_sub(1), f, f.saturating_add(1)]);
        }
        for _ in 0..40 {
            frames.push(rng.inclusive(0, horizon + 1));
        }
        for &f in &frames {
            let t = map.tick_at_or_after(f);
            assert!((0..=MAX_TICKS + 1).contains(&t));
            assert!(map.frame_at(t) >= f, "rate {rate}, {tempos:?}, frame {f}");
            if t > 0 {
                assert!(
                    map.frame_at(t - 1) < f,
                    "rate {rate}, {tempos:?}, frame {f}"
                );
            }
            for &u in &ticks {
                assert_eq!(map.frame_at(u) >= f, u >= t, "frame {f}, tick {u}");
            }
        }
    }
}

// ---- the range edges --------------------------------------------------------------------------------------------

#[test]
fn the_extreme_maps_are_monotone_and_do_not_overflow_at_the_edges() {
    for (rate, milli) in [
        (MAX_SAMPLE_RATE, MIN_MILLI_BPM),
        (MAX_SAMPLE_RATE, MAX_MILLI_BPM),
        (1, MIN_MILLI_BPM),
        (1, MAX_MILLI_BPM),
    ] {
        let tempos = [TempoChange::new(0, milli)];
        let m = TempoMap::new(rate, &tempos, &[MeterChange::new(0, 4, 4)]).expect("valid");
        let mut prev = 0;
        for t in (MAX_TICKS - 2_000..=MAX_TICKS).chain([MAX_TICKS + 1, i64::MAX]) {
            let f = m.frame_at(t);
            assert!(f >= prev);
            if t <= MAX_TICKS {
                assert_eq!(u128::from(f), oracle(rate, &tempos, t));
            }
            prev = f;
        }
        let top = m.frame_at(MAX_TICKS);
        assert!(m.tick_at_or_after(top) <= MAX_TICKS);
        assert_eq!(m.tick_at_or_after(top + 1), MAX_TICKS + 1);
        assert_eq!(m.tick_at_or_after(Frame::MAX), MAX_TICKS + 1);
        assert_eq!(m.frame_at(-1), 0);
        assert_eq!(m.frame_at(i64::MIN), 0);
    }

    // A piece starting at the horizon itself.
    let tempos = [
        TempoChange::new(0, 120_000),
        TempoChange::new(MAX_TICKS, 60_000),
    ];
    let m = TempoMap::new(48_000, &tempos, &[MeterChange::new(0, 4, 4)]).expect("valid");
    assert_eq!(
        u128::from(m.frame_at(MAX_TICKS)),
        oracle(48_000, &tempos, MAX_TICKS)
    );
    assert_eq!(m.next_tempo_change(MAX_TICKS - 1), Some(MAX_TICKS));
    assert_eq!(m.milli_bpm_at(MAX_TICKS), 60_000);
}

// ---- grids ------------------------------------------------------------------------------------------------------

#[test]
fn grid_boundaries_follow_each_meter_from_its_change() {
    // 4/4 at 0 (bar 107 520); 7/8 at 8 qn = 215 040 (beat 13 440, bar 94 080); 3/4 at 403 200 (bar 80 640);
    // 5/4 at 503 200, off the 3/4 grid (bar 134 400).
    let m = build(
        48_000,
        &[(0, 120_000)],
        &[(0, 4, 4), (215_040, 7, 8), (403_200, 3, 4), (503_200, 5, 4)],
    );
    assert_eq!(m.next_grid(-1, Grid::Bar), 0);
    assert_eq!(m.next_grid(-1, bars(2)), 0);
    assert_eq!(m.next_grid(0, Grid::Beat), PPQ);
    assert_eq!(m.next_grid(0, Grid::Bar), 107_520);
    assert_eq!(m.next_grid(107_520, Grid::Bar), 215_040);
    assert_eq!(m.next_grid(0, bars(2)), 215_040);

    // 7/8.
    assert_eq!(
        m.next_grid(215_039, Grid::Beat),
        215_040,
        "the change is a boundary"
    );
    assert_eq!(m.next_grid(215_040, Grid::Beat), 228_480);
    assert_eq!(m.next_grid(215_040, Grid::Bar), 309_120);
    assert_eq!(m.next_grid(309_120, Grid::Bar), 403_200);

    // Bars(3) never crosses a change: 4/4 would reach 322 560, the 7/8 grid 497 280.
    assert_eq!(m.next_grid(0, bars(3)), 215_040);
    assert_eq!(m.next_grid(215_040, bars(3)), 403_200);

    // 3/4, cut short by the 5/4 change.
    assert_eq!(m.next_grid(403_200, Grid::Bar), 483_840);
    assert_eq!(m.next_grid(483_840, Grid::Bar), 503_200);
    assert_eq!(m.next_grid(403_200, bars(2)), 503_200);

    // 5/4: bars, and Bars(2), counted from 503 200.
    assert_eq!(m.next_grid(503_199, Grid::Beat), 503_200);
    assert_eq!(m.next_grid(503_200, Grid::Beat), 530_080);
    assert_eq!(m.next_grid(503_200, Grid::Bar), 637_600);
    assert_eq!(m.next_grid(637_599, Grid::Bar), 637_600);
    assert_eq!(m.next_grid(503_199, bars(2)), 503_200);
    assert_eq!(m.next_grid(637_600, bars(2)), 772_000);
    assert_eq!(m.next_grid(772_000, bars(2)), 1_040_800);

    assert_eq!(m.meter_at(500_000), MeterChange::new(403_200, 3, 4));
    assert_eq!(m.meter_at(-5), MeterChange::new(0, 4, 4));
}

/// The step of `grid` for `meter`, as the brief defines it.
fn step(meter: &MeterChange, grid: Grid) -> i64 {
    let beat = 4 * PPQ / i64::from(meter.denominator);
    let bar = beat * i64::from(meter.numerator);
    match grid {
        Grid::Beat => beat,
        Grid::Bar => bar,
        Grid::Bars(n) => bar * i64::from(n.get()),
        // `Grid` is `#[non_exhaustive]` (answer 9): a downstream match needs this arm.
        _ => unreachable!("no other grid in 0.5"),
    }
}

#[test]
fn next_grid_matches_an_enumeration_of_boundaries_on_random_meters() {
    const DENOMINATORS: [u16; 11] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1_024];
    let mut rng = Rng(0x6121_D000_0000_0002);
    for _ in 0..100 {
        let n = rng.inclusive(1, 5);
        let mut at = 0;
        let mut meters = Vec::new();
        for i in 0..n {
            if i > 0 {
                at += rng.inclusive(1, 400_000) as i64;
            }
            meters.push(MeterChange::new(
                at,
                rng.inclusive(1, 12) as u16,
                rng.pick(&DENOMINATORS),
            ));
        }
        let map =
            TempoMap::new(48_000, &[TempoChange::new(0, 120_000)], &meters).expect("valid meters");
        let last = meters.last().expect("one meter");
        let after_max = last.at + 300_000;

        for grid in [Grid::Beat, Grid::Bar, bars(rng.inclusive(1, 4) as u32)] {
            let limit = after_max + step(last, grid) + 1;
            let mut boundaries = Vec::new();
            for (j, meter) in meters.iter().enumerate() {
                let end = meters.get(j + 1).map_or(limit, |next| next.at);
                let s = step(meter, grid);
                let mut b = meter.at;
                while b < end {
                    boundaries.push(b);
                    b += s;
                }
            }
            let mut afters: Vec<Ticks> = vec![-1];
            for meter in &meters {
                afters.extend([meter.at - 1, meter.at, meter.at + 1]);
            }
            for _ in 0..60 {
                afters.push(rng.inclusive(0, after_max as u64) as i64);
            }
            for &after in afters.iter().filter(|&&a| a >= -1) {
                let want = boundaries[boundaries.partition_point(|&b| b <= after)];
                assert_eq!(
                    map.next_grid(after, grid),
                    want,
                    "{meters:?}, {grid:?}, after {after}"
                );
            }
        }
    }
}

// ---- lines for notes ---------------------------------------------------------------------------------------------

/// `Lines::of(note)`, which must be there.
fn lines(note: u16) -> Lines {
    Lines::of(note).expect("a note value")
}

#[test]
fn lines_are_a_note_value_apart_plain_or_in_triplets() {
    assert_eq!(lines(4).step(), PPQ);
    assert_eq!(lines(16).step(), 6_720);
    assert_eq!(lines(1).step(), 4 * PPQ);
    assert_eq!(lines(1_024).step(), 105);
    for none in [0, 3, 6, 12, 2_048, u16::MAX] {
        assert_eq!(Lines::of(none), None, "1/{none}");
    }
    // Three in the time of two, for every note value, and asked twice it is done once.
    assert_eq!(lines(8).triplets().step(), 8_960);
    assert_eq!(lines(1_024).triplets().step(), 70);
    let mut note = 1;
    while note <= MAX_DENOMINATOR {
        let (plain, triplets) = (lines(note), lines(note).triplets());
        assert_eq!(3 * triplets.step(), 2 * plain.step(), "1/{note}");
        assert_eq!(triplets.triplets(), triplets, "1/{note}");
        note *= 2;
    }
    // Swing below 500 or above 750 is 500 or 750.
    assert_eq!(lines(16).swing(0), lines(16));
    assert_eq!(lines(16).swing(500), lines(16));
    assert_eq!(lines(16).swing(900), lines(16).swing(750));
    assert_ne!(lines(16).swing(600), lines(16));
}

#[test]
fn the_nearest_line_by_hand() {
    let m = build(48_000, &[(0, 120_000)], FOUR_FOUR);
    let sixteenths = lines(16);
    assert_eq!(m.nearest_line(0, sixteenths), 0);
    assert_eq!(m.nearest_line(3_359, sixteenths), 0);
    assert_eq!(
        m.nearest_line(3_360, sixteenths),
        6_720,
        "half way goes later"
    );
    assert_eq!(
        m.nearest_line(6_720, sixteenths),
        6_720,
        "a line is its own"
    );
    assert_eq!(
        m.nearest_line(107_519, sixteenths),
        107_520,
        "the next bar line"
    );
    assert_eq!(m.nearest_line(-5, sixteenths), 0);
    assert_eq!(m.nearest_line(Ticks::MIN, sixteenths), 0);
    assert!(m.nearest_line(Ticks::MAX, sixteenths) <= MAX_TICKS + 1);
    // 2⁵⁰ is no bar line in 4/4. The horizon ends its bar, as it ends the grid of `next_grid`.
    assert_eq!(m.nearest_line(MAX_TICKS, lines(1)), MAX_TICKS + 1);

    // Triplets of eighths: three to a beat.
    let triplets = lines(8).triplets();
    assert_eq!(
        m.nearest_line(13_440, triplets),
        17_920,
        "an eighth lies half way between two of them"
    );
    assert_eq!(m.nearest_line(13_439, triplets), 8_960);

    // Swing at 667 thousandths: the second sixteenth of each pair lies at 13 440 · 0.667 = 8 964.48, so on 8 964.
    let swung = lines(16).swing(667);
    assert_eq!(
        m.nearest_line(6_720, swung),
        8_964,
        "the plain line is no line now"
    );
    assert_eq!(m.nearest_line(4_481, swung), 0);
    assert_eq!(m.nearest_line(4_482, swung), 8_964, "half way");
    assert_eq!(m.nearest_line(11_201, swung), 8_964);
    assert_eq!(
        m.nearest_line(11_202, swung),
        13_440,
        "half way between a swung line and the next"
    );
    assert_eq!(
        m.nearest_line(13_440, swung),
        13_440,
        "the first of a pair never moves"
    );
    assert_eq!(m.nearest_line(22_000, swung), 13_440 + 8_964);
    // At 750 the second lies on the dotted note.
    assert_eq!(m.nearest_line(10_000, lines(16).swing(750)), 10_080);
}

#[test]
fn every_bar_begins_its_lines_anew() {
    // 7/8 has seven eighths: with swing, lines 1, 3 and 5 are late, line 6 is not, and the bar line is line 0 again.
    let m = build(48_000, &[(0, 120_000)], &[(0, 7, 8)]);
    let swung = lines(8).swing(750);
    let bar = 7 * 13_440;
    assert_eq!(m.nearest_line(6 * 13_440 + 100, swung), 6 * 13_440);
    assert_eq!(m.nearest_line(bar - 100, swung), bar);
    assert_eq!(
        m.nearest_line(bar + 13_440, swung),
        bar + 2 * 13_440 * 3 / 4,
        "line 1 of the second bar is late"
    );
    assert_eq!(m.nearest_line(bar + 100, swung), bar, "its line 0 is not");

    // Quarter-note triplets do not divide a 7/8 bar: the last gap is shorter, and the bar line is a line.
    let triplets = lines(4).triplets();
    assert_eq!(triplets.step(), 17_920);
    assert_eq!(m.nearest_line(5 * 17_920 + 2_000, triplets), 5 * 17_920);
    assert_eq!(
        m.nearest_line(5 * 17_920 + 2_240, triplets),
        bar,
        "half way of the short gap of 4 480"
    );

    // A meter change cuts a bar short, and is a line.
    let m = build(
        48_000,
        &[(0, 120_000)],
        &[(0, 4, 4), (215_040, 7, 8), (403_200, 3, 4), (503_200, 5, 4)],
    );
    assert_eq!(m.nearest_line(503_199, lines(16)), 503_200);
    assert_eq!(m.nearest_line(503_200 - 3_000, lines(1)), 503_200);
    assert_eq!(
        m.nearest_line(483_840 + 5_000, lines(1)),
        483_840,
        "the cut bar's own bar line"
    );
    assert_eq!(m.nearest_line(503_200 + 6_719, lines(8)), 503_200);
    assert_eq!(
        m.nearest_line(503_200 + 6_720, lines(8)),
        503_200 + 13_440,
        "counted from the change"
    );
}

/// Where line `k` of a bar lies, by the definition in words: a pair is two steps long, and its second line lies at
/// `swing` thousandths of it, to the nearest tick, half a tick later.
fn line_by_definition(step: Ticks, swing: u16, k: i64) -> Ticks {
    if k % 2 == 0 {
        return k * step;
    }
    let twice = 2 * (2 * step * i64::from(swing)) + 1_000;
    (k - 1) * step + twice.div_euclid(2_000)
}

#[test]
fn the_nearest_line_matches_an_enumeration_of_lines_on_random_meters() {
    const DENOMINATORS: [u16; 6] = [1, 2, 4, 8, 16, 32];
    const NOTES: [u16; 6] = [1, 2, 4, 8, 16, 64];
    let mut rng = Rng(0x6121_D000_0000_0033);
    for _ in 0..60 {
        let n = rng.inclusive(1, 5);
        let mut at = 0;
        let mut meters = Vec::new();
        for i in 0..n {
            if i > 0 {
                at += rng.inclusive(1, 400_000) as i64;
            }
            meters.push(MeterChange::new(
                at,
                rng.inclusive(1, 12) as u16,
                rng.pick(&DENOMINATORS),
            ));
        }
        let map =
            TempoMap::new(48_000, &[TempoChange::new(0, 120_000)], &meters).expect("valid meters");
        let last = meters.last().expect("one meter");
        let limit = last.at + 600_000;

        let swing = rng.inclusive(450, 800) as u16;
        let mut asked = lines(rng.pick(&NOTES)).swing(swing);
        if rng.inclusive(0, 1) == 1 {
            asked = asked.triplets();
        }
        let (step, swing) = (asked.step(), swing.clamp(500, 750));

        // Every line up to `limit` and one past it: bar by bar, from each bar line, never past the next bar line or the
        // next meter change, each of which is a line.
        let mut all = Vec::new();
        for (j, meter) in meters.iter().enumerate() {
            let end = meters.get(j + 1).map_or(limit, |next| next.at);
            let bar = 4 * PPQ / i64::from(meter.denominator) * i64::from(meter.numerator);
            let mut start = meter.at;
            while start < end {
                let bar_end =
                    (start + bar).min(meters.get(j + 1).map_or(Ticks::MAX, |next| next.at));
                let mut k = 0;
                while start + line_by_definition(step, swing, k) < bar_end {
                    all.push(start + line_by_definition(step, swing, k));
                    k += 1;
                }
                start = bar_end;
            }
        }
        assert!(
            all.windows(2).all(|pair| pair[0] < pair[1]),
            "{meters:?}, {asked:?}"
        );

        let mut ticks: Vec<Ticks> = Vec::new();
        for meter in &meters {
            ticks.extend([meter.at - 1, meter.at, meter.at + 1]);
        }
        for _ in 0..200 {
            ticks.push(rng.inclusive(0, (limit - 300_000) as u64) as i64);
        }
        for &tick in ticks.iter().filter(|&&t| t >= 0) {
            // The line at or before, and the one after: the nearer, and the later of two as near.
            let after = all.partition_point(|&line| line <= tick);
            let (before, next) = (all[after - 1], all[after]);
            let want = if next - tick <= tick - before {
                next
            } else {
                before
            };
            let found = map.nearest_line(tick, asked);
            assert_eq!(found, want, "{meters:?}, {asked:?}, tick {tick}");
            assert_eq!(
                map.nearest_line(found, asked),
                found,
                "a line is its own nearest"
            );
        }
    }
}

#[test]
fn toward_moves_a_tick_part_of_the_way_to_its_line() {
    assert_eq!(toward(1_000, 1_007, 0), 1_000);
    assert_eq!(toward(1_000, 1_007, 1_000), 1_007);
    assert_eq!(
        toward(1_000, 1_007, 2_000),
        1_007,
        "more than all the way is all the way"
    );
    // Half of 7 is 3.5: the half tick goes to the line's side, whichever side that is.
    assert_eq!(toward(1_007, 1_000, 500), 1_003);
    assert_eq!(toward(993, 1_000, 500), 997);
    assert_eq!(toward(1_006, 1_000, 500), 1_003);
    assert_eq!(toward(1_000, 1_000, 500), 1_000);
    assert_eq!(toward(-10, 10, 250), -5);
    // The ends of the range do not overflow.
    assert_eq!(toward(Ticks::MIN, Ticks::MAX, 1_000), Ticks::MAX);
    assert_eq!(toward(Ticks::MAX, Ticks::MIN, 1_000), Ticks::MIN);
    assert_eq!(toward(Ticks::MIN, Ticks::MAX, 500), 0);

    let mut rng = Rng(0x6121_D000_0000_0034);
    for _ in 0..2_000 {
        let tick = rng.inclusive(0, 1 << 40) as i64;
        let line = tick + rng.inclusive(0, 200_000) as i64 - 100_000;
        let part = rng.inclusive(0, 1_000) as u16;
        let moved = toward(tick, line, part);
        // Between the two, and as far from where it was as a pencil says: the part of the way, to the nearest tick,
        // half a tick counted as a whole one.
        let between = moved >= tick.min(line) && moved <= tick.max(line);
        assert!(between, "{tick} {line} {part}: {moved}");
        let way = (line - tick).abs();
        let gone = (2 * way * i64::from(part) + 1_000) / 2_000;
        assert_eq!((moved - tick).abs(), gone, "{tick} {line} {part}");
        // A larger part never leaves it farther away.
        let more = toward(tick, line, part.saturating_add(137));
        assert!(
            (line - more).abs() <= (line - moved).abs(),
            "{tick} {line} {part}"
        );
        // All the way from where it is, is the line.
        assert_eq!(toward(moved, line, 1_000), line);
    }
}

// ---- conversions ------------------------------------------------------------------------------------------------

#[test]
fn ticks_and_quarter_notes_convert_exactly_where_exact() {
    for r in [96, 192, 240, 384, 480, 960] {
        assert_eq!(PPQ % r, 0, "MIDI resolution {r}");
    }
    assert_eq!(ticks_to_ppq(PPQ), 1.0);
    assert_eq!(ticks_to_ppq(13_440), 0.5);
    assert_eq!(ticks_to_ppq(105), 1.0 / 256.0, "a 1/1024 note");
    assert_eq!(ppq_to_ticks(0.5), Ok(13_440));
    assert_eq!(ppq_to_ticks(1.0 / 3.0), Ok(8_960), "a triplet eighth");
    assert_eq!(ppq_to_ticks(0.2), Ok(5_376), "a quintuplet sixteenth");
    assert_eq!(ppq_to_ticks(1.0 / 7.0), Ok(3_840), "a septuplet");
    assert_eq!(ppq_to_ticks(-0.5), Ok(-13_440));

    // Ties to even: 1/512 qn = 52.5 ticks, 3/512 = 157.5.
    assert_eq!(ppq_to_ticks(1.0 / 512.0), Ok(52));
    assert_eq!(ppq_to_ticks(3.0 / 512.0), Ok(158));
    assert_eq!(ppq_to_ticks(-1.0 / 512.0), Ok(-52));
    assert_eq!(ppq_to_ticks(f64::MIN_POSITIVE), Ok(0));
    assert_eq!(ppq_to_ticks(5e-324), Ok(0));

    assert_eq!(ppq_to_ticks_exact(0.5), Some(13_440));
    assert_eq!(ppq_to_ticks_exact(1.0 / 256.0), Some(105));
    assert_eq!(ppq_to_ticks_exact(1.0 / 3.0), None);
    assert_eq!(ppq_to_ticks_exact(1.0 / 512.0), None);

    assert_eq!(ppq_to_ticks(f64::NAN), Err(TimeError::NotFinite));
    assert_eq!(ppq_to_ticks(f64::INFINITY), Err(TimeError::NotFinite));
    // 2³⁷ qn = 105 · 2⁴⁵ ticks > 2⁵⁰.
    assert_eq!(
        ppq_to_ticks(2f64.powi(37)),
        Err(TimeError::PositionOutOfRange(105 << 45))
    );
    assert_eq!(
        ppq_to_ticks(-(2f64.powi(37))),
        Err(TimeError::PositionOutOfRange(-(105 << 45)))
    );
    assert_eq!(
        ppq_to_ticks(1e300),
        Err(TimeError::PositionOutOfRange(i64::MAX))
    );
    assert_eq!(ppq_to_ticks_exact(2f64.powi(37)), None);
}

#[test]
fn ticks_round_trip_through_quarter_notes() {
    let mut rng = Rng(0x7120_7121_0000_0003);
    let mut ticks = vec![
        0,
        1,
        -1,
        105,
        MAX_TICKS,
        -MAX_TICKS,
        MAX_TICKS - 1,
        -MAX_TICKS + 1,
    ];
    for _ in 0..20_000 {
        ticks.push(rng.inclusive(0, 2 * MAX_TICKS as u64) as i64 - MAX_TICKS);
    }
    for t in ticks {
        assert_eq!(ppq_to_ticks(ticks_to_ppq(t)), Ok(t), "tick {t}");
    }
}

#[test]
fn float_tempos_round_to_thousandths() {
    assert_eq!(milli_bpm(120.0), 120_000);
    assert_eq!(milli_bpm(93.5), 93_500);
    assert_eq!(TempoChange::from_bpm(0, 93.5), TempoChange::new(0, 93_500));
    // Ties to even: 1/16 bpm = 62.5 thousandths, 3/16 = 187.5.
    assert_eq!(milli_bpm(1.0 / 16.0), 62);
    assert_eq!(milli_bpm(3.0 / 16.0), 188);
    assert_eq!(milli_bpm(0.0), 0);
    assert_eq!(milli_bpm(-5.0), 0);
    assert_eq!(milli_bpm(f64::NAN), 0);
    assert_eq!(milli_bpm(1e300), u32::MAX);
    assert_eq!(milli_bpm(f64::INFINITY), u32::MAX);
}

// ---- errors -----------------------------------------------------------------------------------------------------

#[test]
fn a_map_breaking_a_rule_is_refused_with_a_typed_error() {
    let t = |at, m| TempoChange::new(at, m);
    let mt = |at, n, d| MeterChange::new(at, n, d);
    let t120 = [t(0, 120_000)];
    let m44 = [mt(0, 4, 4)];
    assert_eq!(TempoMap::new(48_000, &[], &m44), Err(TimeError::NoTempos));
    assert_eq!(
        TempoMap::new(48_000, &[t(5, 120_000)], &m44),
        Err(TimeError::FirstTempoNotAtZero(5))
    );
    assert_eq!(
        TempoMap::new(48_000, &[t(-1, 120_000)], &m44),
        Err(TimeError::FirstTempoNotAtZero(-1))
    );
    assert_eq!(
        TempoMap::new(48_000, &[t(0, 120_000), t(0, 90_000)], &m44),
        Err(TimeError::TemposOutOfOrder { index: 1 })
    );
    assert_eq!(
        TempoMap::new(48_000, &[t(0, 120_000), t(MAX_TICKS + 1, 90_000)], &m44),
        Err(TimeError::PositionOutOfRange(MAX_TICKS + 1))
    );
    assert_eq!(
        TempoMap::new(48_000, &[t(0, 0)], &m44),
        Err(TimeError::TempoOutOfRange {
            index: 0,
            milli_bpm: 0
        })
    );
    assert_eq!(TempoMap::new(48_000, &t120, &[]), Err(TimeError::NoMeters));
    assert_eq!(
        TempoMap::new(48_000, &t120, &[mt(3, 4, 4)]),
        Err(TimeError::FirstMeterNotAtZero(3))
    );
    assert_eq!(
        TempoMap::new(48_000, &t120, &[mt(0, 4, 4), mt(10, 3, 4), mt(10, 5, 4)]),
        Err(TimeError::MetersOutOfOrder { index: 2 })
    );
    assert_eq!(
        TempoMap::new(48_000, &t120, &[mt(0, 4, 4), mt(MAX_TICKS + 1, 3, 4)]),
        Err(TimeError::PositionOutOfRange(MAX_TICKS + 1))
    );
    assert_eq!(
        TempoMap::new(48_000, &t120, &[mt(0, 0, 4)]),
        Err(TimeError::BadMeter {
            index: 0,
            numerator: 0,
            denominator: 4
        })
    );
    for e in [
        TimeError::NoTempos,
        TimeError::BadMeter {
            index: 0,
            numerator: 0,
            denominator: 4,
        },
        TimeError::NotFinite,
    ] {
        assert!(!e.to_string().is_empty());
    }
}

#[test]
fn the_default_map_is_48_khz_120_bpm_four_four() {
    let m = TempoMap::default();
    assert_eq!(m.sample_rate(), 48_000);
    assert_eq!(m.frame_at(PPQ), 24_000);
    assert_eq!(m.milli_bpm_at(0), 120_000);
    assert_eq!(m.meter_at(0), MeterChange::new(0, 4, 4));
    assert_eq!(m.tempos(), &[TempoChange::new(0, 120_000)]);
    assert_eq!(m.meters(), &[MeterChange::new(0, 4, 4)]);
}

// ---- one test per reviewed answer that changes behaviour --------------------------------------------------------

/// Answer 1: the map always rounds up, where the host's `jsRound` would round down.
#[test]
fn answer_1_the_map_rounds_up_never_to_nearest() {
    // 44.1 kHz, 120 bpm: tick 3 is 2.46 frames.
    let m = build(44_100, &[(0, 120_000)], FOUR_FOUR);
    assert_eq!((3.0f64 * 105.0 / 128.0).round(), 2.0);
    assert_eq!(m.frame_at(3), 3);
    // A quarter note that would round down: at 93.5 bpm, 8 qn is 226 395.72 frames (the existing test's Fc,
    // jsRound 226 396). Here the fraction is ≥ ½, so both agree.
    let m = build(44_100, &[(0, 93_500)], FOUR_FOUR);
    assert_eq!(m.frame_at(8 * PPQ), 226_396);
}

/// Answer 2: saturation past the horizon, no panic.
#[test]
fn answer_2_past_the_horizon_saturates() {
    let m = build(48_000, &[(0, 120_000)], FOUR_FOUR);
    assert_eq!(m.frame_at(MAX_TICKS + 1), Frame::MAX);
    assert_eq!(m.frame_at(i64::MAX), Frame::MAX);
    let top = m.frame_at(MAX_TICKS);
    assert_eq!(m.tick_at_or_after(top + 1), MAX_TICKS + 1);
    assert_eq!(m.tick_at_or_after(Frame::MAX), MAX_TICKS + 1);
}

/// Answer 3: tempos outside 1 to 999 bpm are refused.
#[test]
fn answer_3_tempos_outside_1_to_999_bpm_are_refused() {
    let m44 = [MeterChange::new(0, 4, 4)];
    for bad in [0, 999, 999_001, u32::MAX] {
        assert_eq!(
            TempoMap::new(48_000, &[TempoChange::new(0, bad)], &m44),
            Err(TimeError::TempoOutOfRange {
                index: 0,
                milli_bpm: bad
            })
        );
    }
    for good in [MIN_MILLI_BPM, MAX_MILLI_BPM] {
        assert!(TempoMap::new(48_000, &[TempoChange::new(0, good)], &m44).is_ok());
    }
    assert!(TempoMap::new(48_000, &[TempoChange::from_bpm(0, 1_000.0)], &m44).is_err());
}

/// Answer 4: a sample rate of 0 or above 768 000 is refused.
#[test]
fn answer_4_sample_rates_outside_1_to_768_000_are_refused() {
    let t = [TempoChange::new(0, 120_000)];
    let m = [MeterChange::new(0, 4, 4)];
    for bad in [0, MAX_SAMPLE_RATE + 1, u32::MAX] {
        assert_eq!(
            TempoMap::new(bad, &t, &m),
            Err(TimeError::SampleRateOutOfRange(bad))
        );
    }
    for good in [1, MAX_SAMPLE_RATE] {
        assert_eq!(
            TempoMap::new(good, &t, &m).map(|x| x.sample_rate()),
            Ok(good)
        );
    }
}

/// Answer 5: every piece start is reported, equal tempos included, and pieces are never merged.
#[test]
fn answer_5_equal_adjacent_tempos_are_reported_and_not_merged() {
    let m = build(
        48_000,
        &[(0, 120_000), (100, 120_000), (200, 120_000)],
        FOUR_FOUR,
    );
    assert_eq!(m.next_tempo_change(0), Some(100));
    assert_eq!(m.next_tempo_change(99), Some(100));
    assert_eq!(m.next_tempo_change(100), Some(200));
    assert_eq!(m.next_tempo_change(200), None);

    // 48 kHz, 120 bpm split at tick 1: ⌈25/28⌉ + ⌈9 · 25/28⌉ = 1 + 9 = 10, but one piece gives ⌈250/28⌉ = 9.
    let split = build(48_000, &[(0, 120_000), (1, 120_000)], FOUR_FOUR);
    let whole = build(48_000, &[(0, 120_000)], FOUR_FOUR);
    assert_eq!(split.frame_at(10), 10);
    assert_eq!(whole.frame_at(10), 9);
}

/// Answer 6: tick 0 counts as a tempo change.
#[test]
fn answer_6_tick_0_is_a_tempo_change() {
    let m = build(48_000, &[(0, 120_000)], FOUR_FOUR);
    assert_eq!(m.next_tempo_change(-1), Some(0));
    assert_eq!(m.next_tempo_change(i64::MIN), Some(0));
    assert_eq!(m.next_tempo_change(0), None);
}

/// Answer 7: denominators are powers of two up to 1024.
#[test]
fn answer_7_denominators_are_powers_of_two_up_to_1024() {
    let t = [TempoChange::new(0, 120_000)];
    for bad in [0u16, 3, 6, 2_048, u16::MAX] {
        assert_eq!(
            TempoMap::new(48_000, &t, &[MeterChange::new(0, 4, bad)]),
            Err(TimeError::BadMeter {
                index: 0,
                numerator: 4,
                denominator: bad
            })
        );
    }
    let m = TempoMap::new(48_000, &t, &[MeterChange::new(0, 3, MAX_DENOMINATOR)]).expect("valid");
    assert_eq!(m.next_grid(0, Grid::Beat), 105, "a 1/1024 note");
    assert_eq!(m.next_grid(0, Grid::Bar), 315);
}

/// Answer 8: a meter change may fall anywhere, and is bar 0 of its own grid.
#[test]
fn answer_8_a_meter_change_off_the_bar_line_starts_its_own_grid() {
    // 4/4, then 3/4 at 1 000 ticks (mid-beat): the 4/4 bar is cut short, and 3/4 bars count from 1 000.
    let m = build(48_000, &[(0, 120_000)], &[(0, 4, 4), (1_000, 3, 4)]);
    assert_eq!(m.next_grid(0, Grid::Bar), 1_000);
    assert_eq!(m.next_grid(0, Grid::Beat), 1_000);
    assert_eq!(m.next_grid(1_000, Grid::Beat), 1_000 + PPQ);
    assert_eq!(m.next_grid(1_000, Grid::Bar), 1_000 + 3 * PPQ);
    assert_eq!(m.next_grid(1_000 + 3 * PPQ, bars(2)), 1_000 + 6 * PPQ);
}

/// Answer 10: grid results are capped at `MAX_TICKS + 1`.
#[test]
fn answer_10_grid_results_are_capped_at_the_horizon() {
    let m = build(48_000, &[(0, 120_000)], FOUR_FOUR);
    // u32::MAX bars of 4/4 still end inside the horizon, so that boundary is exact, not capped.
    assert_eq!(
        m.next_grid(0, bars(u32::MAX)),
        i64::from(u32::MAX) * 4 * PPQ
    );
    assert_eq!(m.next_grid(MAX_TICKS, Grid::Beat), MAX_TICKS + 1);
    assert_eq!(m.next_grid(MAX_TICKS - 1, Grid::Beat), MAX_TICKS + 1);
    assert_eq!(m.next_grid(i64::MAX, Grid::Beat), MAX_TICKS + 1);
    // 2⁵⁰ is not a multiple of a beat (26 880 = 2⁸ · 105), so the last beat below the horizon is exact.
    let last_beat = MAX_TICKS / PPQ * PPQ;
    assert_eq!(m.next_grid(last_beat - 1, Grid::Beat), last_beat);
}

/// Answer 11: thousandths of a bpm only; a Standard MIDI File tempo loses its fraction.
#[test]
fn answer_11_a_microsecond_tempo_rounds_to_thousandths() {
    let bpm = 60_000_000.0 / 461_538.0;
    assert!(bpm > 130.0);
    assert_eq!(milli_bpm(bpm), 130_000);
}

// ---- positions for display --------------------------------------------------------------------------------------

#[test]
fn a_position_reads_as_a_ruler_does_through_meter_changes() {
    // Two bars of 4/4; 7/8 from there, cut short after one bar and three eighths; then 3/4.
    let eighth = PPQ / 2;
    let seven = 8 * PPQ;
    let three = seven + 10 * eighth;
    let map = build(
        48_000,
        &[(0, 120_000)],
        &[(0, 4, 4), (seven, 7, 8), (three, 3, 4)],
    );
    for (tick, reads) in [
        (-5, "1.1.0"),
        (0, "1.1.0"),
        (PPQ - 1, "1.1.26879"),
        (PPQ, "1.2.0"),
        (4 * PPQ, "2.1.0"),
        (seven - 1, "2.4.26879"),
        (seven, "3.1.0"),
        (seven + 6 * eighth + 1, "3.7.1"),
        (seven + 7 * eighth, "4.1.0"),
        (three - 1, "4.3.13439"),
        (three, "5.1.0"),
        (three + 3 * PPQ, "6.1.0"),
    ] {
        assert_eq!(map.position_at(tick).to_string(), reads, "tick {tick}");
    }
    // Not in the song: a fourth beat of 3/4, an eighth beat of 7/8, a tick past its beat, and the cut part of bar 4.
    for gone in [
        Position::new(4, 3, 0),
        Position::new(2, 7, 0),
        Position::new(2, 0, 13_440),
        Position::new(3, 3, 0),
        Position::new(3, 6, 13_439),
        Position::new(u64::MAX, 0, 0),
    ] {
        assert_eq!(map.tick_of(gone), None, "{gone}");
    }
    assert_eq!(map.tick_of(Position::new(3, 2, 13_439)), Some(three - 1));
    assert_eq!(
        Position::new(u64::MAX, u16::MAX, 0).to_string(),
        "18446744073709551616.65536.0"
    );
}

#[test]
fn a_position_and_its_tick_are_one_place_everywhere() {
    let mut rng = Rng(0x0b5e_55ed);
    for _ in 0..300 {
        let mut meters = vec![(
            0,
            1 + (rng.next_u64() % 19) as u16,
            1u16 << (rng.next_u64() % 11),
        )];
        for _ in 0..rng.next_u64() % 6 {
            let at = meters.last().unwrap().0 + 1 + (rng.next_u64() % (40 * PPQ as u64)) as Ticks;
            meters.push((
                at,
                1 + (rng.next_u64() % 19) as u16,
                1u16 << (rng.next_u64() % 11),
            ));
        }
        let map = build(48_000, &[(0, 120_000)], &meters);
        let end = meters.last().unwrap().0 + 60 * PPQ;
        let mut ticks: Vec<Ticks> = (0..60)
            .map(|_| (rng.next_u64() % end as u64) as Ticks)
            .collect();
        ticks.extend(meters.iter().flat_map(|m| [m.0, (m.0 - 1).max(0)]));
        ticks.extend([0, MAX_TICKS - 1, MAX_TICKS]);
        ticks.sort_unstable();
        let mut last = None;
        for &tick in &ticks {
            let place = map.position_at(tick);
            assert_eq!(map.tick_of(place), Some(tick), "{place} in {meters:?}");
            assert!(
                last.is_none_or(|(t, p)| (t < tick) == (p < place)),
                "in order"
            );
            last = Some((tick, place));
            // A bar line is where the grid says it is, and nowhere else.
            let line = place.beat == 0 && place.tick == 0;
            assert_eq!(
                line,
                tick == 0 || map.next_grid(tick - 1, Grid::Bar) == tick
            );
        }
        assert_eq!(map.position_at(MAX_TICKS + 9), map.position_at(MAX_TICKS));
        let mut past = map.position_at(MAX_TICKS);
        past.tick += 1;
        assert_eq!(map.tick_of(past), None);
    }
}

// ---- tempo ramps ------------------------------------------------------------------------------------------------

/// A map in 4/4 whose tempos marked `true` are ramps.
fn ramps(rate: u32, tempos: &[(Ticks, u32, bool)]) -> Result<TempoMap, TimeError> {
    let tempos: Vec<TempoChange> = tempos
        .iter()
        .map(|&(at, m, ramp)| {
            let change = TempoChange::new(at, m);
            if ramp { change.ramp() } else { change }
        })
        .collect();
    TempoMap::new(rate, &tempos, &[MeterChange::new(0, 4, 4)])
}

#[test]
fn a_ramp_lasts_as_long_as_its_mean_tempo() {
    // 60 to 120 bpm over four quarter notes from the second bar, then 120. The mean is 90 bpm: 4 · 60 / 90 s, 128 000
    // frames. Halfway through that time the tempo is 90, after 4/3 s at a mean of 75 bpm: 5/3 quarter notes.
    let bar = 4 * PPQ;
    let up = ramps(
        48_000,
        &[
            (0, 60_000, false),
            (bar, 60_000, true),
            (2 * bar, 120_000, false),
        ],
    )
    .unwrap();
    assert_eq!(up.frame_at(bar), 192_000);
    assert_eq!(up.frame_at(2 * bar), 192_000 + 128_000);
    let middle = bar + 5 * PPQ / 3;
    assert_eq!(up.frame_at(middle), 192_000 + 64_000);
    assert_eq!(up.tick_at_or_after(192_000 + 64_000), middle);
    assert_eq!(up.milli_bpm_at(middle), 90_000);
    assert_eq!(
        (up.milli_bpm_at(bar - 1), up.milli_bpm_at(bar)),
        (60_000, 60_000)
    );
    assert_eq!(up.milli_bpm_at(2 * bar), 120_000);
    assert_eq!(up.frame_at(3 * bar), 192_000 + 128_000 + 96_000);
    // Slowing down takes as long and passes 90 at the same time, 7/3 quarter notes in.
    let down = ramps(48_000, &[(0, 120_000, true), (bar, 60_000, false)]).unwrap();
    assert_eq!(down.frame_at(bar), 128_000);
    assert_eq!(down.frame_at(7 * PPQ / 3), 64_000);
    assert_eq!(down.milli_bpm_at(7 * PPQ / 3), 90_000);
}

#[test]
fn a_ramp_goes_where_a_clock_whose_tempo_moves_every_frame_goes() {
    for (from, to) in [(60_000u32, 174_321u32), (174_321, 60_000), (999_000, 1_000)] {
        let ticks = 6 * PPQ;
        let map = ramps(8_000, &[(0, from, true), (ticks, to, false)]).unwrap();
        let seconds = ticks as f64 / PPQ as f64 * 60_000.0 / (f64::from(from + to) / 2.0);
        // The tempo at the middle of each frame, held for that frame.
        let (mut at, mut frame) = (0.0f64, 0u64);
        while (frame as f64 + 1.0) / 8_000.0 < seconds {
            let way = (frame as f64 + 0.5) / 8_000.0 / seconds;
            let bpm = (f64::from(from) + way * (f64::from(to) - f64::from(from))) / 1_000.0;
            at += bpm / 60.0 / 8_000.0 * PPQ as f64;
            frame += 1;
            // The first tick after this frame's time.
            if frame % 97 == 0 {
                assert!(
                    (map.tick_at_or_after(frame + 1) as f64 - at).abs() < 1.001,
                    "{from} to {to}, frame {frame}"
                );
                let got = map.frame_at(at.round() as Ticks);
                assert!(
                    got.abs_diff(frame) <= 1,
                    "{from} to {to}: {got}, not {frame}"
                );
            }
        }
        assert!(frame > 1_000);
    }
}

#[test]
fn a_ramp_between_equal_tempos_is_a_steady_tempo() {
    let mut rng = Rng(0x5ead_1e55);
    for _ in 0..200 {
        let rate = 1 + (rng.next_u64() % u64::from(MAX_SAMPLE_RATE)) as u32;
        let bpm = MIN_MILLI_BPM + (rng.next_u64() % 998_001) as u32;
        let end = 1 + (rng.next_u64() % (MAX_RAMP_TICKS as u64)) as Ticks;
        let steady = ramps(rate, &[(0, bpm, false), (end, 90_000, false)]).unwrap();
        // The one tempo, said twice: a ramp from it to itself, then the jump.
        let split = 1 + (rng.next_u64() % end as u64) as Ticks;
        let ramp = ramps(rate, &[(0, bpm, true), (end, bpm, false)]).unwrap();
        for tick in [1, split, end - 1, end] {
            assert_eq!(
                ramp.frame_at(tick),
                steady.frame_at(tick),
                "{rate} Hz, {bpm}, {tick} of {end}"
            );
            assert_eq!(ramp.milli_bpm_at(tick), bpm);
        }
        let frame = steady.frame_at(split);
        assert_eq!(ramp.tick_at_or_after(frame), steady.tick_at_or_after(frame));
    }
}

#[test]
fn ticks_and_frames_stay_one_order_through_ramps() {
    let mut rng = Rng(0x0ff_beef);
    let edges = [MIN_MILLI_BPM, MAX_MILLI_BPM];
    for round in 0..600 {
        let rate = [1, 8_000, 44_100, 48_000, MAX_SAMPLE_RATE][(rng.next_u64() % 5) as usize];
        // Ramps of one tick up to the longest.
        let longest = 1u64 << (rng.next_u64() % 35);
        let mut tempos = Vec::new();
        let mut at = 0;
        for _ in 0..1 + rng.next_u64() % 6 {
            let bpm = match rng.next_u64() % 4 {
                0 => edges[(rng.next_u64() % 2) as usize],
                _ => MIN_MILLI_BPM + (rng.next_u64() % 998_001) as u32,
            };
            tempos.push((at, bpm, !rng.next_u64().is_multiple_of(4)));
            at += 1 + (rng.next_u64() % longest) as Ticks;
        }
        tempos.last_mut().unwrap().2 = false;
        let map = ramps(rate, &tempos).unwrap();
        let mut ticks: Vec<Ticks> = (0..40)
            .map(|_| (rng.next_u64() % at as u64) as Ticks)
            .collect();
        ticks.extend(tempos.iter().flat_map(|t| [(t.0 - 1).max(0), t.0, t.0 + 1]));
        ticks.sort_unstable();
        for pair in ticks.windows(2) {
            assert!(
                map.frame_at(pair[0]) <= map.frame_at(pair[1]),
                "round {round}: {pair:?} in {tempos:?}"
            );
        }
        for &tick in &ticks {
            let frame = map.frame_at(tick);
            for f in [frame.saturating_sub(1), frame, frame + 1] {
                let least = map.tick_at_or_after(f);
                assert!(
                    map.frame_at(least) >= f,
                    "round {round}: frame {f} in {tempos:?} at {rate}"
                );
                assert!(
                    least == 0 || map.frame_at(least - 1) < f,
                    "round {round}: frame {f} in {tempos:?} at {rate}"
                );
            }
            let (now, i) = (
                map.milli_bpm_at(tick),
                tempos.partition_point(|t| t.0 <= tick) - 1,
            );
            let (a, b) = (
                tempos[i].1,
                tempos
                    .get(i + 1)
                    .filter(|_| tempos[i].2)
                    .map_or(tempos[i].1, |t| t.1),
            );
            // The square of the tempo moves evenly over the ticks.
            let next = tempos.get(i + 1).map_or(tick + 1, |t| t.0);
            let way = (tick - tempos[i].0) as f64 / (next - tempos[i].0) as f64;
            let square = f64::from(a).powi(2) * (1.0 - way) + f64::from(b).powi(2) * way;
            assert!(
                (f64::from(now) - square.sqrt()).abs() < 0.501,
                "{now}, not {}",
                square.sqrt()
            );
            assert!(
                (a.min(b)..=a.max(b)).contains(&now),
                "{now} between {a} and {b}"
            );
        }
    }
}

#[test]
fn a_ramp_to_nowhere_and_one_too_long_are_refused() {
    let nowhere = ramps(48_000, &[(0, 90_000, false), (9, 60_000, true)]).unwrap_err();
    assert_eq!(nowhere, TimeError::RampWithoutEnd { index: 1 });
    assert_eq!(
        nowhere.to_string(),
        "tempo 1 is a ramp with no tempo after it"
    );
    let long = |ticks| {
        ramps(
            MAX_SAMPLE_RATE,
            &[(0, MAX_MILLI_BPM, true), (ticks, MIN_MILLI_BPM, false)],
        )
    };
    let refused = long(MAX_RAMP_TICKS + 1).unwrap_err();
    assert_eq!(refused, TimeError::RampTooLong { index: 0 });
    assert!(refused.to_string().contains("longer than"));
    // The longest, at the fastest rate and between the furthest tempos: right at its last tick.
    let map = long(MAX_RAMP_TICKS).unwrap();
    let end = map.frame_at(MAX_RAMP_TICKS);
    assert_eq!(
        u128::from(end),
        (MAX_RAMP_TICKS as u128 * 768_000 * 125).div_ceil(28 * 1_000_000)
    );
    assert!(map.frame_at(MAX_RAMP_TICKS - 1) <= end);
    assert_eq!(map.tick_at_or_after(end + 1), MAX_RAMP_TICKS + 1);
}
