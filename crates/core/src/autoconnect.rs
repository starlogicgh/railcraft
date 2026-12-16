//! Filling the gap between two open track ends with catalog pieces.
//!
//! A connection is modelled as up to three *runs* of curves (each run one
//! radius, one direction) with straights in the gaps before, between and
//! after them. The runs fix the heading change; for a fixed set of runs the
//! straights only slide the end point along known directions, so their
//! lengths follow from a small linear solve. Those lengths are then rounded
//! to the straights the track system has, and every candidate is scored:
//! few pieces, few direction changes, no tiny fillers, and the smallest gap.

use crate::geometry::{Connector, PieceGeometry, normalize_angle};
use glam::DVec2;
use std::collections::HashMap;
use std::f64::consts::PI;

/// Most pieces in one curve run.
const MAX_RUN: usize = 8;
/// Most pieces in one combination of short straights.
const MAX_STRAIGHT_COMBO: usize = 4;
/// Straights shorter than this count as fillers in the score.
const SHORT: f64 = 60.0;

/// One piece the solver may use. Only straights and curves are used; other
/// shapes are ignored. Indices into the caller's list identify pieces.
#[derive(Debug, Clone)]
pub struct FillPart {
    pub geometry: PieceGeometry,
}

/// One piece of a fill, in laying order from the start end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FillStep {
    /// Index into the parts list.
    pub part: usize,
    /// Lay the piece the other way round (join it by connector 1): this
    /// makes a curve turn right.
    pub reversed: bool,
}

#[derive(Debug, Clone)]
pub struct Fill {
    pub steps: Vec<FillStep>,
    /// Distance between the last piece's end and the target end, mm.
    pub gap: f64,
    /// Heading mismatch at the target end, radians.
    pub heading_error: f64,
    /// Lower is cleaner.
    pub score: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct FillOptions {
    /// Largest gap accepted at the target end, mm.
    pub max_gap: f64,
    /// Largest heading mismatch accepted, radians.
    pub max_heading_error: f64,
    pub max_pieces: usize,
}

impl Default for FillOptions {
    fn default() -> Self {
        Self {
            max_gap: 1.0,
            max_heading_error: 0.2_f64.to_radians(),
            max_pieces: 60,
        }
    }
}

/// Find the cleanest fill from open end `from` to open end `to` (both as
/// connectors: position and outward heading).
///
/// `Err(Some(closest))`: the heading change can be made, but no candidate
/// closes within `max_gap`; the closest one is returned for reporting.
/// `Err(None)`: no combination of the system's curves makes the heading
/// change at all (flexible track would be needed).
pub fn plan_fill(
    from: Connector,
    to: Connector,
    parts: &[FillPart],
    options: FillOptions,
) -> Result<Fill, Option<Fill>> {
    let solver = Solver::new(parts, options);
    solver.solve(from, to)
}

/// A combination of curves of one radius, turning one way.
#[derive(Debug, Clone)]
struct RunOption {
    radius: f64,
    /// Total angle, radians, positive.
    angle: f64,
    /// Parts, largest angle first.
    parts: Vec<usize>,
    /// All the same piece (a plain run like 4 × 30°).
    simple: bool,
}

struct Solver<'a> {
    options: FillOptions,
    /// Run options per radius, sorted by angle.
    groups: Vec<Vec<RunOption>>,
    /// Straights: (length, part), longest first.
    straights: Vec<(f64, usize)>,
    /// Combinations of up to MAX_STRAIGHT_COMBO straights, sorted by length.
    combos: Vec<(f64, Vec<usize>)>,
    parts: &'a [FillPart],
}

#[derive(Debug, Clone, Copy)]
struct Run<'o> {
    option: &'o RunOption,
    /// +1 left, -1 right.
    sign: f64,
}

impl<'a> Solver<'a> {
    fn new(parts: &'a [FillPart], options: FillOptions) -> Self {
        // Straights, one part per distinct length (the first listed wins).
        let mut straights: Vec<(f64, usize)> = Vec::new();
        // Curve types per radius: (angle, part).
        let mut curve_types: Vec<(f64, Vec<(f64, usize)>)> = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            match p.geometry {
                PieceGeometry::Straight { length } if length > 0.0 => {
                    if !straights.iter().any(|&(l, _)| (l - length).abs() < 0.01) {
                        straights.push((length, i));
                    }
                }
                PieceGeometry::Curve { radius, angle } if radius > 0.0 && angle.abs() > 1e-6 => {
                    let angle = angle.abs();
                    let group = match curve_types.iter_mut().find(|(r, _)| (r - radius).abs() < 0.05) {
                        Some((_, g)) => g,
                        None => {
                            curve_types.push((radius, Vec::new()));
                            &mut curve_types.last_mut().expect("just pushed").1
                        }
                    };
                    if !group.iter().any(|&(a, _)| (a - angle).abs() < 1e-6) {
                        group.push((angle, i));
                    }
                }
                _ => {}
            }
        }
        straights.sort_by(|a, b| b.0.total_cmp(&a.0));

        let groups = curve_types
            .into_iter()
            .map(|(radius, mut types)| {
                types.sort_by(|a, b| b.0.total_cmp(&a.0));
                let mut best: HashMap<i64, RunOption> = HashMap::new();
                let mut stack = Vec::new();
                run_combinations(&types, 0, 0.0, &mut stack, &mut |angle, picked| {
                    let key = (angle.to_degrees() * 100.0).round() as i64;
                    let simple = picked.windows(2).all(|w| w[0] == w[1]);
                    let candidate = RunOption {
                        radius,
                        angle,
                        parts: picked.iter().map(|&t| types[t].1).collect(),
                        simple,
                    };
                    match best.get(&key) {
                        Some(b) if b.parts.len() <= candidate.parts.len() => {}
                        _ => {
                            best.insert(key, candidate);
                        }
                    }
                });
                let mut options: Vec<RunOption> = best.into_values().collect();
                options.sort_by(|a, b| a.angle.total_cmp(&b.angle));
                options
            })
            .collect();

        let mut combos: HashMap<i64, (f64, Vec<usize>)> = HashMap::new();
        let mut stack = Vec::new();
        straight_combinations(&straights, 0, 0.0, &mut stack, &mut |length, picked| {
            let key = (length * 100.0).round() as i64;
            match combos.get(&key) {
                Some((_, p)) if p.len() <= picked.len() => {}
                _ => {
                    combos.insert(key, (length, picked.to_vec()));
                }
            }
        });
        let mut combos: Vec<(f64, Vec<usize>)> = combos.into_values().collect();
        combos.push((0.0, Vec::new()));
        combos.sort_by(|a, b| a.0.total_cmp(&b.0));

        Self {
            options,
            groups,
            straights,
            combos,
            parts,
        }
    }

    fn solve(&self, from: Connector, to: Connector) -> Result<Fill, Option<Fill>> {
        let start = from.pos;
        let h0 = from.heading;
        // Arrive travelling into the target end.
        let arrive = normalize_angle(to.heading + PI);
        let turn = normalize_angle(arrive - h0);
        let tol = self.options.max_heading_error;
        let mut best: Option<Fill> = None;
        let mut closest: Option<Fill> = None;
        let mut eval = |runs: &[Run]| self.evaluate(start, h0, to.pos, arrive, runs, &mut best, &mut closest);
        let plain: Vec<&RunOption> = self
            .groups
            .iter()
            .flatten()
            .filter(|o| o.simple && o.parts.len() <= 4)
            .collect();

        // The same heading change can be made turning either way round
        // (a U-turn left or right), so try the turn and its complements.
        for turn in [turn, turn - 2.0 * PI, turn + 2.0 * PI] {
            // No curves.
            if turn.abs() <= tol {
                eval(&[]);
            }
            // One run.
            for group in &self.groups {
                for sign in [1.0, -1.0] {
                    for o in in_range(group, sign * turn, tol) {
                        eval(&[Run { option: o, sign }]);
                    }
                }
            }
            // Two runs: an S or a J.
            for g1 in &self.groups {
                for o1 in g1 {
                    for s1 in [1.0, -1.0] {
                        let rest = turn - s1 * o1.angle;
                        for g2 in &self.groups {
                            for s2 in [1.0, -1.0] {
                                for o2 in in_range(g2, s2 * rest, tol) {
                                    eval(&[Run { option: o1, sign: s1 }, Run { option: o2, sign: s2 }]);
                                }
                            }
                        }
                    }
                }
            }
            // Three runs, the first two plain and short.
            for &o1 in &plain {
                for s1 in [1.0, -1.0] {
                    for &o2 in &plain {
                        for s2 in [1.0, -1.0] {
                            let rest = turn - s1 * o1.angle - s2 * o2.angle;
                            for g3 in &self.groups {
                                for s3 in [1.0, -1.0] {
                                    for o3 in in_range(g3, s3 * rest, tol) {
                                        eval(&[
                                            Run { option: o1, sign: s1 },
                                            Run { option: o2, sign: s2 },
                                            Run { option: o3, sign: s3 },
                                        ]);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        best.ok_or(closest)
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate(
        &self,
        start: DVec2,
        h0: f64,
        target: DVec2,
        arrive: f64,
        runs: &[Run],
        best: &mut Option<Fill>,
        closest: &mut Option<Fill>,
    ) {
        // Cheap lower bound before any solving.
        let curve_pieces: usize = runs.iter().map(|r| r.option.parts.len()).sum();
        let changes = runs.windows(2).filter(|w| w[0].sign != w[1].sign).count();
        // Mixing radii looks untidy and is harder to lay: count the extras.
        let mut radii: Vec<f64> = runs.iter().map(|r| r.option.radius).collect();
        radii.sort_by(f64::total_cmp);
        radii.dedup_by(|a, b| (*a - *b).abs() < 0.05);
        let extra_radii = radii.len().saturating_sub(1);
        let floor =
            curve_pieces as f64 + 1.5 * changes as f64 + 0.5 * runs.len() as f64 + 2.5 * extra_radii as f64;
        if best.as_ref().is_some_and(|b| floor >= b.score) {
            return;
        }

        // Headings at each gap and the curves' own displacement.
        let mut heading = h0;
        let mut dirs = vec![DVec2::from_angle(heading)];
        let mut arcs = DVec2::ZERO;
        for r in runs {
            let t = r.sign * r.option.angle;
            arcs += chord(heading, t, r.option.radius);
            heading += t;
            dirs.push(DVec2::from_angle(heading));
        }
        let heading_error = normalize_angle(heading - arrive).abs();
        let need = target - start - arcs;

        // Straight lengths per gap: none, one gap, or two gaps.
        let mut assignments: Vec<Vec<f64>> = Vec::new();
        let gaps = dirs.len();
        if need.length() < self.options.max_gap {
            assignments.push(vec![0.0; gaps]);
        }
        for (i, d) in dirs.iter().enumerate() {
            let along = need.dot(*d);
            if along > 0.0 && need.perp_dot(*d).abs() < 25.0 {
                let mut l = vec![0.0; gaps];
                l[i] = along;
                assignments.push(l);
            }
        }
        for i in 0..gaps {
            for j in i + 1..gaps {
                let det = dirs[i].perp_dot(dirs[j]);
                if det.abs() < 1e-6 {
                    continue;
                }
                let li = need.perp_dot(dirs[j]) / det;
                let lj = dirs[i].perp_dot(need) / det;
                if li >= -0.5 && lj >= -0.5 {
                    let mut l = vec![0.0; gaps];
                    l[i] = li.max(0.0);
                    l[j] = lj.max(0.0);
                    assignments.push(l);
                }
            }
        }

        for lengths in assignments {
            let mut end = start + arcs;
            let mut fills: Vec<Vec<usize>> = Vec::with_capacity(gaps);
            let mut pieces = curve_pieces;
            let mut short = 0;
            for (l, d) in lengths.iter().zip(&dirs) {
                let (parts, sum) = self.straights_for(*l);
                end += *d * sum;
                pieces += parts.len();
                short += parts.iter().filter(|&&p| self.length_of(p) < SHORT).count();
                fills.push(parts);
            }
            if pieces == 0 || pieces > self.options.max_pieces {
                continue;
            }
            let gap = end.distance(target);
            let score = pieces as f64
                + 1.5 * changes as f64
                + 2.5 * extra_radii as f64
                + 0.5 * runs.len() as f64
                + 0.5 * short as f64
                + 4.0 * gap
                + 20.0 * heading_error.to_degrees();
            let ok = gap <= self.options.max_gap && heading_error <= self.options.max_heading_error;
            let better = |b: &Option<Fill>| b.as_ref().is_none_or(|b| score < b.score);
            let closer = |c: &Option<Fill>| {
                c.as_ref()
                    .is_none_or(|c| gap + 50.0 * heading_error < c.gap + 50.0 * c.heading_error)
            };
            if (ok && better(best)) || closer(closest) {
                let mut steps = Vec::with_capacity(pieces);
                for (i, straights) in fills.iter().enumerate() {
                    steps.extend(straights.iter().map(|&part| FillStep {
                        part,
                        reversed: false,
                    }));
                    if let Some(r) = runs.get(i) {
                        steps.extend(r.option.parts.iter().map(|&part| FillStep {
                            part,
                            reversed: r.sign < 0.0,
                        }));
                    }
                }
                let fill = Fill {
                    steps,
                    gap,
                    heading_error,
                    score,
                };
                if ok && better(best) {
                    *best = Some(fill.clone());
                }
                if closer(closest) {
                    *closest = Some(fill);
                }
            }
        }
    }

    fn length_of(&self, part: usize) -> f64 {
        match self.parts[part].geometry {
            PieceGeometry::Straight { length } => length,
            _ => 0.0,
        }
    }

    /// The straights that come closest to `length`, preferring few pieces.
    fn straights_for(&self, length: f64) -> (Vec<usize>, f64) {
        if length < 0.5 || self.straights.is_empty() {
            return (Vec::new(), 0.0);
        }
        let (longest, longest_part) = self.straights[0];
        let base = (length / longest).floor() as i64;
        let mut best: Option<(f64, Vec<usize>, f64)> = None;
        for n in (base - 3).max(0)..=base {
            let rest = length - n as f64 * longest;
            if rest < -0.5 {
                continue;
            }
            let at = self.combos.partition_point(|c| c.0 < rest);
            let lo = at.saturating_sub(3);
            let hi = (at + 3).min(self.combos.len());
            for (sum, combo) in &self.combos[lo..hi] {
                let err = (rest - sum).abs();
                let count = n as usize + combo.len();
                let cost = err + 0.05 * count as f64;
                if best.as_ref().is_none_or(|b| cost < b.0) {
                    let mut parts = vec![longest_part; n as usize];
                    parts.extend(combo);
                    best = Some((cost, parts, n as f64 * longest + sum));
                }
            }
        }
        let (_, mut parts, sum) = best.expect("the empty combination always matches");
        parts.sort_by(|a, b| self.length_of(*b).total_cmp(&self.length_of(*a)));
        (parts, sum)
    }
}

/// Run options whose angle is within `tol` of `angle` (which must be > 0).
fn in_range(options: &[RunOption], angle: f64, tol: f64) -> &[RunOption] {
    if angle <= tol {
        return &[];
    }
    let lo = options.partition_point(|o| o.angle < angle - tol);
    let hi = options.partition_point(|o| o.angle <= angle + tol);
    &options[lo..hi]
}

/// Displacement along an arc of `radius` turning by signed `angle` from `heading`.
fn chord(heading: f64, angle: f64, radius: f64) -> DVec2 {
    let (h, e) = (heading, heading + angle);
    if angle >= 0.0 {
        radius * DVec2::new(e.sin() - h.sin(), h.cos() - e.cos())
    } else {
        radius * DVec2::new(h.sin() - e.sin(), e.cos() - h.cos())
    }
}

/// Every multiset of curve types (indices, non-decreasing) up to MAX_RUN
/// pieces with a total angle of at most 180°.
fn run_combinations(
    types: &[(f64, usize)],
    from: usize,
    total: f64,
    stack: &mut Vec<usize>,
    out: &mut impl FnMut(f64, &[usize]),
) {
    if !stack.is_empty() {
        out(total, stack);
    }
    if stack.len() == MAX_RUN {
        return;
    }
    for t in from..types.len() {
        let next = total + types[t].0;
        if next > PI + 1e-9 {
            continue;
        }
        stack.push(t);
        run_combinations(types, t, next, stack, out);
        stack.pop();
    }
}

fn straight_combinations(
    straights: &[(f64, usize)],
    from: usize,
    total: f64,
    stack: &mut Vec<usize>,
    out: &mut impl FnMut(f64, &[usize]),
) {
    if !stack.is_empty() {
        out(total, stack);
    }
    if stack.len() == MAX_STRAIGHT_COMBO {
        return;
    }
    for (t, &(length, part)) in straights.iter().enumerate().skip(from) {
        stack.push(part);
        straight_combinations(straights, t, total + length, stack, out);
        stack.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Pose;

    /// A small system: Märklin C-like straights and R1/R2 curves.
    fn parts() -> Vec<FillPart> {
        let s = |length| FillPart {
            geometry: PieceGeometry::Straight { length },
        };
        let c = |radius, deg: f64| FillPart {
            geometry: PieceGeometry::Curve {
                radius,
                angle: deg.to_radians(),
            },
        };
        vec![
            s(188.3),
            s(94.2),
            s(64.3),
            s(77.5),
            s(70.8),
            s(41.3),
            c(360.0, 30.0),
            c(360.0, 15.0),
            c(437.5, 30.0),
            c(437.5, 15.0),
        ]
    }

    /// Lay the fill out from `from` and return where it ends.
    fn walk(from: Connector, fill: &Fill, parts: &[FillPart]) -> Pose {
        let mut at = from;
        for step in &fill.steps {
            let g = &parts[step.part].geometry;
            let c = g.connectors();
            let (by, out) = if step.reversed { (1, 0) } else { (0, 1) };
            let pose = crate::pose_for_connection(c[by], at);
            at = pose.transform(c[out]);
        }
        at
    }

    fn check(from: Connector, to: Connector) -> Fill {
        let parts = parts();
        let fill = plan_fill(from, to, &parts, FillOptions::default()).expect("a fill");
        let end = walk(from, &fill, &parts);
        assert!(
            end.pos.distance(to.pos) <= 1.0,
            "gap {} for {fill:?}",
            end.pos.distance(to.pos)
        );
        let facing = normalize_angle(end.heading - (to.heading + PI)).abs();
        assert!(
            facing < 0.2_f64.to_radians(),
            "heading off by {}",
            facing.to_degrees()
        );
        fill
    }

    #[test]
    fn straight_gap_uses_straights_only() {
        // 2 × 188.3 + 94.2 = 470.8 mm.
        let fill = check(Pose::new(0.0, 0.0, 0.0), Pose::new(470.8, 0.0, PI));
        assert_eq!(fill.steps.len(), 3);
        assert!(fill.steps.iter().all(|s| s.part <= 5));
    }

    #[test]
    fn quarter_circle_uses_curves() {
        // Three R1 30° curves turn 90° left: end at (360, 360) facing north.
        let fill = check(Pose::new(0.0, 0.0, 0.0), Pose::new(360.0, 360.0, -PI / 2.0));
        assert_eq!(fill.steps.len(), 3);
        assert!(fill.steps.iter().all(|s| s.part == 6 && !s.reversed));
    }

    #[test]
    fn right_turns_lay_curves_reversed() {
        let fill = check(Pose::new(0.0, 0.0, 0.0), Pose::new(360.0, -360.0, PI / 2.0));
        assert!(fill.steps.iter().all(|s| s.reversed));
    }

    #[test]
    fn closes_an_offset_with_an_s_curve() {
        // Parallel track 77.5 mm to the side, some way ahead: an S-curve
        // of two R2 15°... or whatever is cleanest, but it must close.
        let fill = check(Pose::new(0.0, 0.0, 0.0), Pose::new(600.0, 77.5, PI));
        assert!(fill.steps.iter().any(|s| s.reversed));
        assert!(fill.steps.iter().any(|s| !s.reversed));
    }

    #[test]
    fn closes_an_oval_end() {
        // A U-turn: back the other way, 720 mm across (two R1 semicircles'
        // worth of diameter) and 188.3 mm further along.
        check(Pose::new(0.0, 0.0, 0.0), Pose::new(188.3, 720.0, 0.0));
    }

    #[test]
    fn impossible_heading_is_refused() {
        // A 17° heading change can't be made from 15° and 30° curves.
        let err = plan_fill(
            Pose::new(0.0, 0.0, 0.0),
            Pose::new(500.0, 100.0, PI + 17f64.to_radians()),
            &parts(),
            FillOptions::default(),
        )
        .unwrap_err();
        assert!(err.is_none(), "no curve combination turns 17°");
    }
}

#[cfg(test)]
mod tidy_tests {
    use super::*;
    use crate::geometry::Pose;

    #[test]
    fn prefers_one_radius() {
        // A U-turn with an offset that mixed radii could make with fewer
        // pieces: still all curves should share one radius.
        let s = |length| FillPart {
            geometry: PieceGeometry::Straight { length },
        };
        let c = |radius, deg: f64| FillPart {
            geometry: PieceGeometry::Curve {
                radius,
                angle: deg.to_radians(),
            },
        };
        let parts = vec![
            s(188.3),
            s(94.2),
            s(64.3),
            c(360.0, 30.0),
            c(437.5, 30.0),
            c(515.0, 30.0),
        ];
        let fill = plan_fill(
            Pose::new(0.0, 0.0, 0.0),
            Pose::new(-376.6, 720.0, 0.0),
            &parts,
            FillOptions::default(),
        )
        .expect("a fill");
        let radii: Vec<usize> = fill.steps.iter().map(|s| s.part).filter(|&p| p >= 3).collect();
        assert!(radii.windows(2).all(|w| w[0] == w[1]), "{fill:?}");
    }
}
