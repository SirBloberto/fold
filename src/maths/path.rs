use super::Vec2;
use super::shape::{Bounds, Reach, segment};
use crate::tape::Scalar;

#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub start: Vec2,
    pub pieces: Vec<Piece>,
    pub closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Piece {
    Line(Vec2, Vec2),
    Curve(Vec2, Vec2, Vec2),
}

impl Path {
    pub fn new(start: Vec2) -> Path {
        Path {
            start,
            pieces: Vec::new(),
            closed: false,
        }
    }

    pub fn end(&self) -> Vec2 {
        self.pieces
            .last()
            .map_or(self.start, |piece| piece.points()[2])
    }

    pub fn with(&self, piece: Piece) -> Path {
        let mut next = self.clone();
        next.pieces.push(piece);
        next
    }

    pub fn closed(&self) -> Path {
        let joined = if self.end() == self.start {
            self.clone()
        } else {
            self.with(Piece::Line(self.end(), self.start))
        };
        Path {
            closed: true,
            ..joined
        }
    }

    pub fn bounds(&self) -> Bounds {
        let points = self.pieces.iter().flat_map(|piece| piece.points());
        points.fold(Bounds::between(self.start, self.start), Bounds::including)
    }

    pub fn distance(&self, pt: Vec2) -> Scalar {
        let nearest = self
            .pieces
            .iter()
            .map(|piece| piece.distance(pt))
            .reduce(|a, b| a.min(b));
        let Some(nearest) = nearest else {
            return (pt - self.start).length();
        };
        if !self.closed {
            return nearest;
        }
        let winding = self
            .pieces
            .iter()
            .map(|piece| piece.winding(pt))
            .fold(Scalar::from(0.0), |sum, turn| sum + turn);
        let bounds = self.bounds();
        let span = Reach::Box {
            min: bounds.min,
            max: bounds.max,
        };
        let beside = span.distance(pt).unwrap_or(Scalar::from(0.0)).at_most(0.0);
        let inside = beside.select(winding.abs().at_most(0.0), 1.0);
        inside.select(nearest, -nearest)
    }
}

impl Piece {
    fn points(self) -> [Vec2; 3] {
        match self {
            Piece::Line(from, to) => [from, to, to],
            Piece::Curve(from, ctrl, to) => [from, ctrl, to],
        }
    }

    fn distance(self, pt: Vec2) -> Scalar {
        let exact = match self {
            Piece::Line(from, to) => segment(pt, from, to),
            Piece::Curve(from, ctrl, to) => curve(pt, from, ctrl, to),
        };
        let [from, _, to] = self.points();
        let floor = hull(self.points())
            .distance(pt)
            .unwrap_or(Scalar::from(0.0));
        let ceiling = (pt - from).length().min((pt - to).length());
        exact.max(floor).min(ceiling)
    }

    fn winding(self, pt: Vec2) -> Scalar {
        match self {
            Piece::Line(from, to) => crossing(pt, [from, between(from, to, 0.5), to]),
            Piece::Curve(from, ctrl, to) => {
                let turn = (from.y - ctrl.y) / (from.y - ctrl.y * 2.0 + to.y);
                let turn = inside_unit(turn).select(turn, 1.0);
                let near = between(from, ctrl, turn);
                let far = between(ctrl, to, turn);
                let middle = between(near, far, turn);
                crossing(pt, [from, near, middle]) + crossing(pt, [middle, far, to])
            }
        }
    }
}

fn hull(points: [Vec2; 3]) -> Reach {
    let [one, two, three] = points;
    let bounds = Bounds::between(one, two).including(three);
    Reach::Box {
        min: bounds.min,
        max: bounds.max,
    }
}

fn between(from: Vec2, to: Vec2, amt: impl Into<Scalar>) -> Vec2 {
    let amt = amt.into();
    from * (1.0 - amt) + to * amt
}

fn inside_unit(t: Scalar) -> Scalar {
    (t - 0.5).abs().at_most(0.5)
}

fn on_curve([from, ctrl, to]: [Vec2; 3], t: Scalar) -> Vec2 {
    let rest = 1.0 - t;
    from * (rest * rest) + ctrl * (t * rest * 2.0) + to * (t * t)
}

fn crossing(pt: Vec2, points: [Vec2; 3]) -> Scalar {
    let [from, ctrl, to] = points;
    let heading = from.y.at_most(pt.y) - to.y.at_most(pt.y);
    let a = from.y - ctrl.y * 2.0 + to.y;
    let b = (ctrl.y - from.y) * 2.0;
    let c = from.y - pt.y;
    let root = (b * b - a * c * 4.0).max(0.0).sqrt();
    let q = (b + Scalar::from(0.0).at_most(b).select(root, -root)) * -0.5;
    let first = q / a;
    let t = inside_unit(first).select(first, c / q).clamp(0.0, 1.0);
    let span = hull(points);
    let Reach::Box { min, max } = span else {
        unreachable!("a hull is a box");
    };
    let x = on_curve(points, t).x.min(max.x).max(min.x);
    heading * (1.0 - x.at_most(pt.x))
}

fn curve(pt: Vec2, from: Vec2, ctrl: Vec2, to: Vec2) -> Scalar {
    let a = ctrl - from;
    let b = from - ctrl * 2.0 + to;
    let c = a * 2.0;
    let d = from - pt;
    let bend = b.dot(b);
    let k = 1.0 / bend;
    let kx = k * a.dot(b);
    let ky = k * (a.dot(a) * 2.0 + d.dot(b)) / 3.0;
    let kz = k * d.dot(a);
    let p = ky - kx * kx;
    let q = kx * (kx * kx * 2.0 - ky * 3.0) + kz;
    let h = q * q + p * p * p * 4.0;
    let away = |t: Scalar| {
        let t = t.clamp(0.0, 1.0);
        let gap = d + (c + b * t) * t;
        gap.dot(gap)
    };
    let root = h.max(0.0).sqrt();
    let one = away(cube_root((root - q) * 0.5) + cube_root((-root - q) * 0.5) - kx);
    let z = (-p).max(0.0).sqrt();
    let turn = arc_cos((q / (p * z * 2.0)).clamp(-1.0, 1.0)) / 3.0;
    let m = turn.cos();
    let n = turn.sin() * 3.0f32.sqrt();
    let three = away((m + m) * z - kx).min(away((-n - m) * z - kx));
    let squared = Scalar::from(0.0).at_most(h).select(one, three);
    let chord = to - from;
    let straight = bend.at_most(chord.dot(chord) * STRAIGHT);
    straight.select(segment(pt, from, to), squared.sqrt())
}

const STRAIGHT: f32 = 1e-8;

fn cube_root(x: Scalar) -> Scalar {
    let size = x.abs().powf(1.0 / 3.0);
    Scalar::from(0.0).at_most(x).select(size, -size)
}

fn arc_cos(x: Scalar) -> Scalar {
    (1.0 - x * x).max(0.0).sqrt().atan2(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maths::vec2;

    fn point(x: f32, y: f32) -> Vec2 {
        vec2(x, y)
    }

    fn value(n: Scalar) -> f32 {
        n.known().expect("known inputs give known results")
    }

    fn sampled(pt: Vec2, points: [Vec2; 3]) -> f32 {
        (0..=20000)
            .map(|i| value((on_curve(points, Scalar::from(i as f32 / 20000.0)) - pt).length()))
            .fold(f32::INFINITY, f32::min)
    }

    fn curves() -> Vec<[Vec2; 3]> {
        vec![
            [point(-80.0, 0.0), point(0.0, -120.0), point(80.0, 0.0)],
            [point(0.0, 0.0), point(100.0, 0.0), point(100.0, 100.0)],
            [point(-50.0, 40.0), point(200.0, -30.0), point(-60.0, -45.0)],
            [point(10.0, 10.0), point(10.0, 10.0), point(90.0, 30.0)],
            [point(-40.0, -40.0), point(0.0, 0.0), point(40.0, 40.0)],
            [point(0.0, 0.0), point(30.0, 0.5), point(60.0, 0.0)],
        ]
    }

    #[test]
    fn curve_distance_matches_dense_sampling() {
        for points in curves() {
            let piece = Piece::Curve(points[0], points[1], points[2]);
            for y in (-150..=150).step_by(15) {
                for x in (-150..=150).step_by(15) {
                    let pt = point(x as f32 + 0.37, y as f32 + 0.61);
                    let want = sampled(pt, points);
                    let got = value(piece.distance(pt));
                    assert!(
                        (got - want).abs() <= 0.02 + want * 1e-4,
                        "{points:?} at ({x}, {y}): got {got}, sampled {want}"
                    );
                }
            }
        }
    }

    fn square(size: f32, clockwise: bool) -> Path {
        let corners = [(-size, -size), (size, -size), (size, size), (-size, size)];
        let mut order: Vec<_> = corners.iter().map(|&(x, y)| point(x, y)).collect();
        if !clockwise {
            order.reverse();
        }
        let mut path = Path::new(order[0]);
        for &corner in &order[1..] {
            path = path.with(Piece::Line(path.end(), corner));
        }
        path.closed()
    }

    fn joined(outer: &Path, inner: &Path) -> Path {
        let mut both = outer.clone();
        both.pieces.extend(inner.pieces.iter().copied());
        both
    }

    #[test]
    fn closed_paths_are_negative_inside_and_positive_outside() {
        let path = square(50.0, true);
        assert_eq!(value(path.distance(point(0.0, 0.0))), -50.0);
        assert_eq!(value(path.distance(point(60.0, 0.0))), 10.0);
        assert_eq!(value(path.distance(point(50.0, 20.0))), 0.0);
        assert!(value(path.distance(point(0.0, -50.0))) <= 0.0);
    }

    #[test]
    fn nonzero_makes_holes_from_loops_drawn_the_other_way() {
        let hole = joined(&square(50.0, true), &square(20.0, false));
        assert!(value(hole.distance(point(0.0, 0.0))) > 0.0);
        assert!(value(hole.distance(point(35.0, 0.0))) < 0.0);
        let doubled = joined(&square(50.0, true), &square(20.0, true));
        assert!(value(doubled.distance(point(0.0, 0.0))) < 0.0);
    }

    #[test]
    fn rays_through_corners_count_each_crossing_once() {
        let diamond = Path::new(point(0.0, -40.0))
            .with(Piece::Line(point(0.0, -40.0), point(40.0, 0.0)))
            .with(Piece::Line(point(40.0, 0.0), point(0.0, 40.0)))
            .with(Piece::Line(point(0.0, 40.0), point(-40.0, 0.0)))
            .closed();
        for y in [-40.0, -20.0, 0.0, 20.0, 40.0] {
            for x in [-60.0, -30.0, -10.0, 0.0, 10.0, 30.0, 60.0] {
                let inside = f32::abs(x) + f32::abs(y) < 40.0;
                let d = value(diamond.distance(point(x, y)));
                assert_eq!(d < 0.0, inside, "({x}, {y}) gave {d}");
            }
        }
    }

    #[test]
    fn curved_outlines_split_where_they_turn_back() {
        let lens = Path::new(point(-60.0, 0.0))
            .with(Piece::Curve(
                point(-60.0, 0.0),
                point(0.0, -80.0),
                point(60.0, 0.0),
            ))
            .with(Piece::Curve(
                point(60.0, 0.0),
                point(0.0, 80.0),
                point(-60.0, 0.0),
            ))
            .closed();
        for y in (-45..=45).step_by(5) {
            for x in (-70..=70).step_by(5) {
                let pt = point(x as f32, y as f32);
                let top = sampled(pt, [point(-60.0, 0.0), point(0.0, -80.0), point(60.0, 0.0)]);
                let bottom = sampled(pt, [point(60.0, 0.0), point(0.0, 80.0), point(-60.0, 0.0)]);
                let edge = top.min(bottom);
                let half = 40.0 * (1.0 - (x as f32 / 60.0).powi(2));
                let inside = (y as f32).abs() < half;
                let d = value(lens.distance(pt));
                if edge > 0.05 {
                    assert_eq!(d < 0.0, inside, "({x}, {y}) gave {d}");
                }
            }
        }
    }

    #[test]
    fn an_unfinished_path_is_its_starting_point() {
        let dot = Path::new(point(3.0, 4.0));
        assert_eq!(value(dot.distance(point(0.0, 0.0))), 5.0);
    }
}
