//! Eshkakon, object 2. Interpret an already validated response payload only.
//! The caller checks framing, sender and integrity. The two PRI snapshots
//! have different coefficients and channel counts despite the same address.
//! All conversions are provisional pending paired raw and operator readings.

use eshkakon_telemetry::Source;
use std::array;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measurement {
    Instant(Instant),
    Counters(Counters),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instant {
    pub raw_flows: [u16; 4],
    /// In PRI order, not the merged diagram order. B has only eight slots.
    pub raw_analog: [Option<u16>; 9],
    /// R1..R4, m³/h, before display rounding.
    pub flows: [f64; 4],
    /// A·D9 has no valid scale. B·D9 is outside the configured count.
    pub analog: [Option<f64>; 9],
    /// Active-low inputs 1..12. Multiple asserted inputs remain visible.
    pub washing: [bool; 12],
    /// Inputs 13 and 14, 1000 and 300 m³ reservoirs respectively.
    pub overflow: [bool; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counters {
    pub raw: [u32; 4],
    /// Scaled absolute counts in m³. A period total requires a checked delta.
    pub volumes: [f64; 4],
}

// Units and input types from Unit7.vivUE (lines 93–111), not the older vivU.
// Preserve PRI's Single coefficients, particularly B·D2's divisor 37.3.
#[derive(Clone, Copy)]
enum Input {
    ZeroFive = 0,
    FourTwenty = 1,
    ZeroTwenty = 2,
}

use Input::{FourTwenty, ZeroFive, ZeroTwenty};

/// The two installed programs convert a 4–20 mA input differently. Whole raw
/// counts are recovered from the values saved by each of them only with its
/// own form. Never share one conversion between the profiles.
#[derive(Clone, Copy)]
enum LiveZero {
    /// A: 16 mA span, zero at k1 / 4.
    Quarter,
    /// B: 20 mA span, zero at k1 / 5.
    Fifth,
}

#[derive(Clone, Copy)]
struct Scale(Input, f32, f32);

impl Scale {
    fn value(self, raw: u16, live_zero: LiveZero, shift: f64) -> f64 {
        let Self(mode, k1, k2) = self;
        let (k1, k2) = (f64::from(k1), f64::from(k2));
        let (span, baseline) = match mode {
            ZeroFive => (5., 0.),
            FourTwenty => match live_zero {
                LiveZero::Quarter => (16., k1 / 4.),
                LiveZero::Fifth => (20., k1 / 5.),
            },
            ZeroTwenty => (20., 0.),
        };
        let scaled = f64::from(raw) * k1 / (k2 * span) * 2500. / 65535.;
        scaled - baseline + shift
    }
}

// Unit7:15,241–249 and Unit55:111–121. Both use D3 +1148.02 and D5 −50.
// This makes A·D3 at zero 1137.27 and A·D5 at zero −87.5, consistent with
// A's saved fields. A labels D5 as a section, not air temperature. With
// this PRI B·D3 cannot exceed 1156.253, unlike the 1211.97 screenshot, and
// B·D5 cannot exceed 5.79 °C. The coefficients in use must differ.
// Keep the original shifts explicit. Do not infer a new scale or feed the
// unverified D3 directly to the reservoir table (1170..1213 m).
const SHIFT: [f64; 8] = [0., 0., 1148.02, 0., -50., 0., 0., 0.];

struct Profile {
    count: usize,
    live_zero: LiveZero,
    analog: [Scale; 8],
    k1r: [f64; 4],
}

const K2R: f64 = 1000.;
const PROFILES: [Profile; 2] = [
    Profile {
        count: 9,
        live_zero: LiveZero::Quarter,
        analog: [
            Scale(ZeroFive, 100., 112.),
            Scale(FourTwenty, 6., 58.25),
            Scale(FourTwenty, 43., 50.),
            Scale(ZeroTwenty, 115., 125.),
            Scale(FourTwenty, 150., 91.),
            Scale(FourTwenty, 150., 78.),
            Scale(FourTwenty, 150., 95.),
            Scale(FourTwenty, 150., 77.),
        ],
        k1r: [5000., 5000., 1100., 10000.],
    },
    Profile {
        count: 8,
        live_zero: LiveZero::Fifth,
        analog: [
            Scale(FourTwenty, 400., 150.),
            Scale(FourTwenty, 6., 37.3),
            Scale(FourTwenty, 13., 150.),
            Scale(ZeroTwenty, 115., 120.),
            Scale(FourTwenty, 50., 95.),
            Scale(FourTwenty, 50., 78.),
            Scale(ZeroTwenty, 1., 115.),
            Scale(ZeroTwenty, 1., 115.),
        ],
        k1r: [3600., 3600., 3600., 4200.],
    },
];

/// Cubic metres per count of the accumulated block, R1..R4.
pub fn counter_scale(source: Source) -> [f64; 4] {
    PROFILES[source.index()].k1r.map(|k| k / (K2R * 3600.))
}

/// Flow at the full scale of each counter input R1..R4, in m³/h.
pub fn counter_full_scale(source: Source) -> [f64; 4] {
    PROFILES[source.index()].k1r
}

/// Payload offsets are zero-based. Delphi stores the first byte as md0[1].
/// Restrict this reader to the two expected response shapes. In particular,
/// do not interpret a short acknowledgement as fresh measurements.
pub fn decode(source: Source, payload: &[u8]) -> Result<Measurement, String> {
    let profile = &PROFILES[source.index()];
    match payload.first() {
        Some(0x01) => {
            let expected = 13 + 2 * profile.count;
            if payload.len() != expected {
                return Err(format!(
                    "Профиль {source:?} ожидает {expected} байт показаний, получено {}",
                    payload.len()
                ));
            }
            // Unit7:205–239. IN1..8 occupy the byte after IN9..16.
            let active = !u16::from_be_bytes([payload[3], payload[4]]);
            let word = |p: usize| u16::from_le_bytes([payload[p], payload[p + 1]]);
            let raw_flows = array::from_fn(|i| word(5 + i * 2));
            let raw_analog = array::from_fn(|i| (i < profile.count).then(|| word(13 + i * 2)));
            Ok(Measurement::Instant(Instant {
                raw_flows,
                raw_analog,
                flows: array::from_fn(|i| f64::from(raw_flows[i]) * profile.k1r[i] / K2R),
                analog: array::from_fn(|i| {
                    let scale = profile.analog.get(i)?;
                    Some(scale.value(raw_analog[i]?, profile.live_zero, SHIFT[i]))
                }),
                washing: array::from_fn(|i| active & (1 << i) != 0),
                overflow: array::from_fn(|i| active & (1 << (12 + i)) != 0),
            }))
        }
        Some(0x80) => {
            // OtladU:121–128, Unit1:611–620. The extended form appends
            // six alarm bytes. They do not change the four count fields.
            if !matches!(payload.len(), 19 | 25) {
                return Err(format!(
                    "Ожидается 19 или 25 байт счётчиков, получено {}",
                    payload.len()
                ));
            }
            let raw = array::from_fn(|i| {
                let p = 3 + i * 4;
                u32::from_le_bytes([payload[p], payload[p + 1], payload[p + 2], payload[p + 3]])
            });
            Ok(Measurement::Counters(Counters {
                raw,
                volumes: array::from_fn(|i| f64::from(raw[i]) * profile.k1r[i] / (K2R * 3600.)),
            }))
        }
        Some(code) => Err(format!("Неизвестный тип блока измерений 0x{code:02X}")),
        None => Err("Пустой блок измерений".into()),
    }
}

/// Synthetic raw samples for the local emulator. No framing or device access.
/// Slot 9 is zero on A (invalid scale) and omitted from B's wire payload.
pub fn sample_words(source: Source, tick: u64) -> ([u16; 4], [u16; 9]) {
    let profile = &PROFILES[source.index()];
    let wave = (tick % 120) as f64 * std::f64::consts::TAU / 120.;
    let (x, y) = wave.sin_cos();
    let washing = tick % 12 < 4;
    let (rates, levels) = match source {
        Source::A => (
            [
                1580. + 70. * x,
                1610. + 50. * y,
                if washing { 220. } else { 0. },
                0.,
            ],
            [
                3.2 + 0.1 * x,
                3.12 + 0.09 * y,
                1211.93 + 0.04 * x,
                2.1,
                2.9,
                3.,
                2.7,
                3.1,
            ],
        ),
        Source::B => (
            [
                1080. + 40. * x,
                2070. + 85. * y,
                if washing { 7.2 } else { 0. },
                0.,
            ],
            [
                3.2 + 0.1 * x,
                3.12 + 0.09 * y,
                1154. + 0.04 * x,
                2.1,
                2. + 3. * x,
                6.5 + 0.5 * y,
                0.08,
                0.03,
            ],
        ),
    };
    let flows = array::from_fn(|i| (rates[i] * K2R / profile.k1r[i]).round() as u16);
    let mut analog = [0; 9];
    for (i, scale) in profile.analog.iter().enumerate() {
        let low = scale.value(0, profile.live_zero, SHIFT[i]);
        let high = scale.value(u16::MAX, profile.live_zero, SHIFT[i]);
        analog[i] = ((levels[i] - low) * 65535. / (high - low)).round() as u16;
    }
    (flows, analog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Source::{A, B};

    fn instant(source: Source, data: &[u8]) -> Instant {
        let Measurement::Instant(values) = decode(source, data).unwrap() else {
            panic!("expected measurements");
        };
        values
    }

    fn close(observed: Option<f64>, expected: f64) {
        assert!(
            (observed.unwrap() - expected).abs() < 1e-10,
            "{observed:?} != {expected}"
        );
    }

    #[test]
    #[ignore = "optional calibration check against two private PRI files"]
    fn scales_match_supplied_object_two_pri_files() {
        // Unit4.dtd_T fields for A, inferred shorter layout for B. These
        // checks are against the two local files, not a general PRI parser.
        let root = std::path::PathBuf::from(
            std::env::var_os("DOM2000_FIXTURES")
                .expect("set DOM2000_FIXTURES to the local fixture directory"),
        );
        for (source, directory, bytes, offsets) in [
            (A, "A", 231_768, [8580, 19308, 27888, 55866, 66620, 204456]),
            (B, "B", 98_072, [2244, 5052, 7296, 14650, 18908, 70888]),
        ] {
            let profile = &PROFILES[source.index()];
            let pri = std::fs::read(root.join(directory).join("DOM2000.pri")).unwrap();
            assert_eq!(pri.len(), bytes);
            let [k2, k1r, k2r, tip, count_d, count_r] = offsets;
            let word = |p: usize| <[u8; 4]>::try_from(&pri[p..p + 4]).unwrap();
            // Count fields use object−1. Calibration arrays use object × 33.
            assert_eq!(i32::from_le_bytes(word(count_d + 4)), profile.count as i32);
            assert_eq!(i32::from_le_bytes(word(count_r + 4)), 4);
            let single = |base: usize, n: usize| f32::from_le_bytes(word(base + 4 * (66 + n)));
            for (i, &Scale(input, span, divisor)) in profile.analog.iter().enumerate() {
                assert_eq!(pri[tip + 66 + i], input as u8);
                assert_eq!(single(0, i), span);
                assert_eq!(single(k2, i), divisor);
            }
            if source == A {
                assert_eq!(single(k2, 8), 0.);
            }
            for (i, &expected) in profile.k1r.iter().enumerate() {
                assert_eq!(f64::from(single(k1r, i)), expected);
                assert_eq!(f64::from(single(k2r, i)), K2R);
            }
        }
    }

    #[test]
    #[ignore = "optional calibration check against two private PRI files"]
    fn readings_saved_by_each_program_come_from_whole_raw_counts() {
        // DOM2000 keeps the last converted value of each input as a Single.
        // Only the right conversion maps it back to an integer raw word.
        let root = std::path::PathBuf::from(
            std::env::var_os("DOM2000_FIXTURES")
                .expect("set DOM2000_FIXTURES to the local fixture directory"),
        );
        for (source, directory, saved) in [(A, "A", 106_040), (B, "B", 39_000)] {
            let profile = &PROFILES[source.index()];
            let pri = std::fs::read(root.join(directory).join("DOM2000.pri")).unwrap();
            let mut informative = 0;
            for (i, scale) in profile.analog.iter().enumerate() {
                let p = saved + 4 * (64 + i);
                let value = f32::from_le_bytes(pri[p..p + 4].try_into().unwrap());
                let zero = scale.value(0, profile.live_zero, SHIFT[i]);
                let count = (scale.value(u16::MAX, profile.live_zero, SHIFT[i]) - zero) / 65535.;
                let raw = (f64::from(value) - zero) / count;
                let step = f64::from(value.next_up() - value).abs() / count;
                let tolerance = step.max(0.01);
                assert!((-tolerance..=65535. + tolerance).contains(&raw));
                assert!(
                    (raw - raw.round()).abs() <= tolerance,
                    "{source:?} D{}: {raw}",
                    i + 1
                );
                // A single-precision D3 is too coarse to tell integers apart.
                informative += u32::from(step < 0.1 && matches!(scale.0, FourTwenty));
            }
            assert!(informative >= 4);
        }
    }

    #[test]
    fn profile_a_converts_all_three_input_types_and_retains_unscaled_d9() {
        let mut data = [0; 31];
        data[..5].copy_from_slice(&[1, 0x11, 0x22, 0xee, 0xfe]);
        data[5..13].copy_from_slice(&[0x34, 0x12, 0, 1, 5, 0, 0xff, 0xff]);
        data[13..15].copy_from_slice(&1234_u16.to_le_bytes());
        data[15..17].copy_from_slice(&19999_u16.to_le_bytes());
        data[19..21].copy_from_slice(&u16::MAX.to_le_bytes());
        data[29..31].copy_from_slice(&0x55aa_u16.to_le_bytes());
        let v = instant(A, &data);
        assert_eq!(v.raw_flows, [4660, 256, 5, 65535]);
        assert_eq!(v.flows, [23300., 1280., 5.5, 655350.]);
        assert_eq!(v.raw_analog[8], Some(0x55aa));
        assert_eq!(v.analog[8], None);
        close(v.analog[0], 8.406086169876511);
        close(v.analog[1], 3.4114567421464344);
        close(v.analog[2], 1137.27);
        close(v.analog[3], 115.);
        close(v.analog[4], -87.5);
        assert_eq!(v.washing, array::from_fn(|i| matches!(i, 0 | 8)));
        assert_eq!(v.overflow, [true, false]);
        data[17..19].copy_from_slice(&36417_u16.to_le_bytes());
        close(instant(A, &data).analog[2], 1211.9405481803617);
    }

    #[test]
    fn profile_b_does_not_read_past_eight_channels() {
        let mut data = [0; 29];
        data[..5].copy_from_slice(&[1, 0, 0, 0xd7, 0x7f]);
        data[5..13].copy_from_slice(&[10, 0, 5, 0, 2, 0, 0, 0]);
        data[15..17].copy_from_slice(&12811_u16.to_le_bytes());
        data[17..19].copy_from_slice(&u16::MAX.to_le_bytes());
        data[21..23].copy_from_slice(&60456_u16.to_le_bytes());
        data[27..29].copy_from_slice(&u16::MAX.to_le_bytes());
        let v = instant(B, &data);
        assert_eq!(v.raw_analog[8], None);
        assert_eq!(v.analog[8], None);
        assert_eq!(v.flows, [36., 18., 7.2, 0.]);
        assert_eq!(v.washing, array::from_fn(|i| matches!(i, 7 | 11)));
        assert_eq!(v.overflow, [false, true]);
        close(v.analog[1], 2.730630030503113);
        close(v.analog[2], 1156.2533333333333);
        close(v.analog[4], 0.6907518280709834);
        close(v.analog[7], 1.0869565217391306);
    }

    #[test]
    fn current_loop_inputs_use_the_conversion_of_their_own_profile() {
        let at = |source, channel: usize, raw: u16| {
            let mut data = vec![0; if source == A { 31 } else { 29 }];
            data[0] = 1;
            data[13 + 2 * channel..][..2].copy_from_slice(&raw.to_le_bytes());
            instant(source, &data).analog[channel]
        };
        // No signal at all. A·D2 and B·D2 have the same k1 of 6.
        close(at(A, 1, 0), -1.5);
        close(at(B, 1, 0), -1.2);
        close(at(A, 4, 0), -87.5);
        close(at(B, 0, 0), -80.);
        close(at(B, 2, 0), 1145.42);
        close(at(B, 4, 0), -60.);
        // Water temperature on B near zero, mid-range and full scale.
        close(at(B, 5, 1019), -8.754091080710445);
        close(at(B, 5, 13_086), 5.999964786872546);
        close(at(B, 5, u16::MAX), 70.12820512820512);
        // The 0–20 mA inputs do not depend on the profile's form.
        close(at(A, 3, u16::MAX), 115.);
        close(at(B, 3, u16::MAX), 119.79166666666667);
    }

    #[test]
    fn absolute_counters_are_unsigned_and_ignore_the_optional_alarm_tail() {
        let mut bytes = [0xff; 25];
        bytes[..3].copy_from_slice(&[0x80, 0x12, 0x34]);
        let raw = [0x80000001_u32, 0, 3600, u32::MAX];
        for (part, count) in bytes[3..19].as_chunks_mut::<4>().0.iter_mut().zip(raw) {
            part.copy_from_slice(&count.to_le_bytes());
        }
        for (source, volume) in [(A, 1.1), (B, 3.6)] {
            let short = decode(source, &bytes[..19]).unwrap();
            assert_eq!(short, decode(source, &bytes).unwrap());
            let Measurement::Counters(v) = short else {
                panic!("expected counters")
            };
            assert_eq!(v.raw, raw);
            assert_eq!(v.volumes[1], 0.);
            assert_eq!(v.volumes[2], volume);
        }
    }

    #[test]
    fn rejects_wrong_lengths_empty_payload_and_other_message_types() {
        assert!(decode(A, &[]).is_err());
        let mut data = [0; 256];
        for code in [0x00, 0x01, 0x40, 0x80, 0xff] {
            data[0] = code;
            for len in 1..=data.len() {
                for src in [A, B] {
                    let allowed = matches!(
                        (code, len, src),
                        (1, 31, A) | (1, 29, B) | (0x80, 19 | 25, _)
                    );
                    assert_eq!(decode(src, &data[..len]).is_ok(), allowed);
                }
            }
        }
    }

    #[test]
    fn synthetic_words_round_trip_with_repeatable_wash_windows() {
        for (src, count) in [(A, 9), (B, 8)] {
            for tick in (0..120).chain([u64::MAX]) {
                let (flows, analog) = sample_words(src, tick);
                let mut bytes = vec![1, 255, 255, 255, 255];
                for value in flows.iter().chain(&analog[..count]) {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                let v = instant(src, &bytes);
                assert_eq!(v.flows[2] > 0., tick % 12 < 4);
                assert!(v.analog[..8].iter().all(|x| x.is_some_and(f64::is_finite)));
                assert!((3.09..3.31).contains(&v.analog[0].unwrap()));
                let range = if src == A {
                    1211.88..1211.98
                } else {
                    1153.95..1154.05
                };
                assert!(range.contains(&v.analog[2].unwrap()));
            }
        }
    }
}
