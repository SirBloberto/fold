use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::Op;
use super::float;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub lo: f32,
    pub hi: f32,
    pub nan: bool,
    pub minus_zero: bool,
}

impl Range {
    pub const ANY: Range = Range {
        lo: f32::NEG_INFINITY,
        hi: f32::INFINITY,
        nan: true,
        minus_zero: true,
    };

    pub fn between(lo: f32, hi: f32) -> Range {
        Range {
            lo: if lo.is_nan() { f32::NEG_INFINITY } else { lo },
            hi: if hi.is_nan() { f32::INFINITY } else { hi },
            nan: false,
            minus_zero: false,
        }
    }

    pub fn of(n: f32) -> Range {
        if n.is_nan() {
            return Range::ANY;
        }
        Range {
            lo: n,
            hi: n,
            nan: false,
            minus_zero: n == 0.0 && n.is_sign_negative(),
        }
    }

    pub fn single(self) -> Option<f32> {
        let exact = self.lo == self.hi && !self.nan && !(self.lo == 0.0 && self.minus_zero);
        exact.then_some(self.lo + 0.0)
    }

    pub fn is_finite(self) -> bool {
        !self.nan && self.lo.is_finite() && self.hi.is_finite()
    }

    pub fn at_least_zero(self) -> bool {
        !self.nan && self.lo >= 0.0 && !self.minus_zero
    }

    fn has_zero(self) -> bool {
        self.lo <= 0.0 && self.hi >= 0.0
    }

    fn has_infinity(self) -> bool {
        self.lo.is_infinite() || self.hi.is_infinite()
    }

    pub fn within(self, other: Range) -> Range {
        Range {
            lo: self.lo.max(other.lo),
            hi: self.hi.min(other.hi),
            nan: self.nan && other.nan,
            minus_zero: self.minus_zero && other.minus_zero,
        }
    }

    fn widen(self) -> Range {
        Range {
            lo: self.lo.next_down(),
            hi: self.hi.next_up(),
            ..self
        }
    }

    fn corners(a: Range, b: Range, f: impl Fn(f32, f32) -> f32) -> Range {
        let values = [f(a.lo, b.lo), f(a.lo, b.hi), f(a.hi, b.lo), f(a.hi, b.hi)];
        if values.iter().any(|v| v.is_nan()) {
            return Range::between(f32::NEG_INFINITY, f32::INFINITY);
        }
        let lo = values.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        Range::between(lo, hi)
    }
}

pub fn square(a: Range) -> Range {
    let far = a.lo.abs().max(a.hi.abs());
    let near = if a.has_zero() {
        0.0
    } else {
        a.lo.abs().min(a.hi.abs())
    };
    Range {
        nan: a.nan,
        ..Range::between(near * near, far * far)
    }
}

pub fn fraction(a: Range) -> Range {
    Range {
        nan: !a.is_finite(),
        ..Range::between(0.0, 1.0)
    }
}

pub fn of_op(op: Op, [a, b, c]: [Range; 3]) -> Range {
    let mixed_signs = !(a.at_least_zero() && b.at_least_zero());
    match op {
        Op::Add => {
            let opposite = (a.hi == f32::INFINITY && b.lo == f32::NEG_INFINITY)
                || (a.lo == f32::NEG_INFINITY && b.hi == f32::INFINITY);
            let sum = Range::between(a.lo + b.lo, a.hi + b.hi);
            Range {
                nan: opposite || a.nan || b.nan,
                minus_zero: a.minus_zero && b.minus_zero,
                ..sum
            }
        }
        Op::Sub => {
            let same = (a.hi == f32::INFINITY && b.hi == f32::INFINITY)
                || (a.lo == f32::NEG_INFINITY && b.lo == f32::NEG_INFINITY);
            let difference = Range::between(a.lo - b.hi, a.hi - b.lo);
            Range {
                nan: same || a.nan || b.nan,
                minus_zero: a.minus_zero,
                ..difference
            }
        }
        Op::Mul => Range {
            nan: a.nan
                || b.nan
                || (a.has_zero() && b.has_infinity())
                || (b.has_zero() && a.has_infinity()),
            minus_zero: mixed_signs,
            ..Range::corners(a, b, |x, y| x * y)
        },
        Op::Div if b.has_zero() => Range::ANY,
        Op::Div => Range {
            nan: a.nan || b.nan || (a.has_infinity() && b.has_infinity()),
            minus_zero: mixed_signs,
            ..Range::corners(a, b, |x, y| x / y)
        },
        Op::Neg => Range {
            lo: -a.hi,
            hi: -a.lo,
            nan: a.nan,
            minus_zero: a.has_zero(),
        },
        Op::Sqrt => Range {
            lo: a.lo.max(0.0).sqrt(),
            hi: a.hi.sqrt(),
            nan: a.nan || a.lo < 0.0,
            minus_zero: a.minus_zero,
        },
        Op::Abs => {
            let far = a.lo.abs().max(a.hi.abs());
            let near = if a.has_zero() {
                0.0
            } else {
                a.lo.abs().min(a.hi.abs())
            };
            Range {
                nan: a.nan,
                ..Range::between(near, far)
            }
        }
        Op::Floor => Range {
            lo: a.lo.floor(),
            hi: a.hi.floor(),
            ..a
        },
        Op::Sin => wave(a, float::sin, FRAC_PI_2),
        Op::Cos => wave(a, float::cos, 0.0),
        Op::Exp => {
            let top = above(float::exp(a.hi.max(EXP_NORMAL)));
            Range {
                lo: below(float::exp(a.lo)).max(0.0),
                hi: if a.hi <= 0.0 { top.min(1.0) } else { top },
                nan: a.nan,
                minus_zero: false,
            }
        }
        Op::Atan2 => Range {
            nan: a.nan || b.nan,
            minus_zero: true,
            ..Range::between(-std::f32::consts::PI, std::f32::consts::PI).widen()
        },
        Op::Min => Range {
            lo: a.lo.min(b.lo),
            hi: match (a.nan, b.nan) {
                (false, false) => a.hi.min(b.hi),
                (true, false) => b.hi,
                (false, true) => a.hi,
                (true, true) => a.hi.max(b.hi),
            },
            nan: a.nan && b.nan,
            minus_zero: a.minus_zero || b.minus_zero,
        },
        Op::Max => Range {
            lo: match (a.nan, b.nan) {
                (false, false) => a.lo.max(b.lo),
                (true, false) => b.lo,
                (false, true) => a.lo,
                (true, true) => a.lo.min(b.lo),
            },
            hi: a.hi.max(b.hi),
            nan: a.nan && b.nan,
            minus_zero: a.minus_zero || b.minus_zero,
        },
        Op::Clamp if b.nan || c.nan => Range::ANY,
        Op::Clamp => Range {
            lo: c.lo.min(a.lo.max(b.lo)),
            hi: b.hi.max(a.hi.min(c.hi)),
            nan: a.nan,
            minus_zero: a.minus_zero || b.minus_zero || c.minus_zero,
        },
        Op::ToLinear | Op::ToSrgb if a.lo >= 0.0 && a.hi <= 1.0 && !a.nan => Range {
            minus_zero: a.minus_zero,
            ..Range::between(0.0, 1.0).widen()
        },
        Op::Hash => Range::between(0.0, 1.0),
        Op::AtMost if !a.nan && !b.nan && a.hi <= b.lo => Range::of(1.0),
        Op::AtMost if a.lo > b.hi => Range::of(0.0),
        Op::IsNan | Op::AtMost => Range::between(0.0, 1.0),
        Op::Hint if b.nan => a,
        Op::Hint => Range {
            lo: a.lo.max(b.lo).min(a.hi),
            ..a
        },
        Op::Select => Range {
            lo: b.lo.min(c.lo),
            hi: b.hi.max(c.hi),
            nan: b.nan || c.nan,
            minus_zero: b.minus_zero || c.minus_zero,
        },
        Op::Pow if a.lo >= 0.0 && !a.nan && !a.minus_zero => match b.single() {
            Some(y) => {
                let (near, far) = if y >= 0.0 { (a.lo, a.hi) } else { (a.hi, a.lo) };
                Range {
                    lo: (float::pow(near, y) * (1.0 - POW_SLACK)).max(0.0),
                    hi: float::pow(far, y) * (1.0 + POW_SLACK),
                    nan: false,
                    minus_zero: false,
                }
            }
            None => Range::ANY,
        },
        Op::Pow | Op::ToLinear | Op::ToSrgb => Range::ANY,
    }
}

fn wave(a: Range, value: fn(f32) -> f32, peak: f64) -> Range {
    let whole = Range {
        nan: a.nan || !a.is_finite(),
        minus_zero: true,
        ..Range::between(-1.0, 1.0).widen()
    };
    let narrow = a.lo >= -WAVE_LIMIT && a.hi <= WAVE_LIMIT && (a.hi - a.lo) < 6.0;
    if a.nan || !narrow {
        return whole;
    }
    let (lo, hi) = (a.lo as f64, a.hi as f64);
    let edge = 1e-6 * (1.0 + lo.abs().max(hi.abs()));
    let reaches = |at: f64| {
        let turns = ((lo - edge - at) / TAU).ceil();
        at + turns * TAU <= hi + edge
    };
    let ends = [value(a.lo), value(a.hi)];
    let top = if reaches(peak) {
        1.0
    } else {
        ends[0].max(ends[1]) + WAVE_SLACK
    };
    let bottom = if reaches(peak + PI) {
        -1.0
    } else {
        ends[0].min(ends[1]) - WAVE_SLACK
    };
    Range {
        minus_zero: true,
        ..Range::between(bottom.max(-1.0), top.min(1.0))
    }
}

const WAVE_LIMIT: f32 = 8192.0;
const WAVE_SLACK: f32 = 1e-6;

pub const POW_SLACK: f32 = 1.0 / 4096.0;

pub const EXP_NORMAL: f32 = -87.0;
pub const SLACK_ULPS: usize = 4;

fn below(x: f32) -> f32 {
    (0..SLACK_ULPS).fold(x, |x, _| x.next_down())
}

fn above(x: f32) -> f32 {
    (0..SLACK_ULPS).fold(x, |x, _| x.next_up())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(range: Range, value: f32) -> bool {
        if value.is_nan() {
            range.nan
        } else {
            range.lo <= value && value <= range.hi
        }
    }

    #[test]
    fn min_and_max_keep_the_bound_of_the_side_that_cannot_be_nan() {
        let samples = [f32::NAN, -3.0, -0.5, 0.0, 2.0, 7.0];
        let ranges = [
            Range::between(-1.0, 3.0),
            Range {
                nan: true,
                ..Range::between(-1.0, 3.0)
            },
            Range::between(2.0, 9.0),
            Range {
                nan: true,
                ..Range::between(-4.0, 0.0)
            },
        ];
        for a in ranges {
            for b in ranges {
                let low = of_op(Op::Min, [a, b, Range::ANY]);
                let high = of_op(Op::Max, [a, b, Range::ANY]);
                for x in samples.into_iter().filter(|&x| holds(a, x)) {
                    for y in samples.into_iter().filter(|&y| holds(b, y)) {
                        assert!(
                            holds(low, float::min(x, y)),
                            "min({x}, {y}) outside {low:?}"
                        );
                        assert!(
                            holds(high, float::max(x, y)),
                            "max({x}, {y}) outside {high:?}"
                        );
                    }
                }
            }
        }
        let maybe = Range {
            nan: true,
            ..Range::ANY
        };
        let floor = of_op(Op::Max, [maybe, Range::between(2.0, 5.0), Range::ANY]);
        assert_eq!((floor.lo, floor.nan), (2.0, false));
    }

    #[test]
    fn sine_and_cosine_ranges_hold_every_value_in_a_narrow_input() {
        let mut seed: u32 = 12345;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        for case in 0..3000 {
            let centre = (next() - 0.5) * 2.0 * 8000.0 / (1.0 + (case % 7) as f32 * 300.0);
            let width = next() * next() * 5.9;
            let input = Range::between(centre - width / 2.0, centre + width / 2.0);
            for (op, value) in [
                (Op::Sin, float::sin as fn(f32) -> f32),
                (Op::Cos, float::cos),
            ] {
                let range = of_op(op, [input, Range::ANY, Range::ANY]);
                for i in 0..=400 {
                    let x = input.lo + (input.hi - input.lo) * i as f32 / 400.0;
                    let x = x.clamp(input.lo, input.hi);
                    let got = value(x);
                    assert!(
                        holds(range, got),
                        "{op:?}({x}) = {got} outside {range:?} for {input:?}"
                    );
                }
            }
        }
        let quarter = of_op(Op::Sin, [Range::between(0.1, 0.2), Range::ANY, Range::ANY]);
        assert!(quarter.lo > 0.09 && quarter.hi < 0.2, "{quarter:?}");
        let over_the_top = of_op(Op::Sin, [Range::between(1.5, 1.7), Range::ANY, Range::ANY]);
        assert_eq!(over_the_top.hi, 1.0);
    }
}
