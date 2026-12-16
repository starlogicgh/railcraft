//! Blocks as the trains see them: where each block ends, how long it is,
//! and every way from one block to the next with the turnout positions it
//! needs. Worked out from the track, never entered by hand.

use railcraft_core::switches;
use railcraft_core::track::{End, Passage, TrackGraph};
use railcraft_core::{Layout, PieceId};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A block reached by the search: (block, entry, switches, pieces, length).
type Found = (u64, End, Vec<(u64, usize)>, Vec<u64>, f64);

/// The most pieces between two blocks that are searched.
const MAX_LINK_PIECES: usize = 40;

#[derive(Debug, Clone, PartialEq)]
pub struct BlockInfo {
    pub id: u64,
    pub name: String,
    pub pieces: BTreeSet<u64>,
    /// Connectors of the block's pieces that lead out of it.
    pub ends: Vec<End>,
    /// Where each end is on the layout, mm.
    pub end_points: Vec<[f64; 2]>,
    /// The name of the area it belongs to.
    pub area: Option<String>,
}

/// A way from one block to the next.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub from: u64,
    /// The end of `from` it leaves by.
    pub exit: End,
    pub to: u64,
    /// The connector it enters `to` by.
    pub entry: End,
    /// Turnouts on the way and the position each must have: (piece, position).
    pub switches: Vec<(u64, usize)>,
    /// Pieces between the blocks.
    pub pieces: Vec<u64>,
    pub length: f64,
}

/// A route through a piece: the connector it starts at, and its line on the plan.
pub type RouteLine = (usize, Vec<[f64; 2]>);

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlockGraph {
    pub track: TrackGraph,
    pub blocks: BTreeMap<u64, BlockInfo>,
    pub links: Vec<Link>,
    /// Which block each piece is in.
    pub block_of: HashMap<u64, u64>,
    /// Per piece, per route: the connector it starts at and its line on
    /// the plan, to draw trains on the track.
    pub shapes: HashMap<u64, Vec<RouteLine>>,
}

impl BlockGraph {
    pub fn new(layout: &Layout) -> Self {
        let track = TrackGraph::new(layout);
        let mut blocks: BTreeMap<u64, BlockInfo> = layout
            .blocks
            .iter()
            .map(|b| {
                (
                    b.id.0,
                    BlockInfo {
                        id: b.id.0,
                        name: b.name.clone(),
                        pieces: BTreeSet::new(),
                        ends: Vec::new(),
                        end_points: Vec::new(),
                        area: b.area.and_then(|a| layout.area(a)).map(|a| a.name.clone()),
                    },
                )
            })
            .collect();
        let mut block_of = HashMap::new();
        for p in &layout.pieces {
            if let Some(b) = p.block
                && let Some(info) = blocks.get_mut(&b.0)
            {
                info.pieces.insert(p.id.0);
                block_of.insert(p.id.0, b.0);
            }
        }
        for info in blocks.values_mut() {
            for &piece in &info.pieces {
                for c in track.connectors(PieceId(piece)) {
                    let outside = track
                        .joined((PieceId(piece), c))
                        .is_none_or(|(q, _)| block_of.get(&q.0) != Some(&info.id));
                    if outside {
                        info.ends.push((PieceId(piece), c));
                        let at = layout
                            .piece(PieceId(piece))
                            .and_then(|p| p.world_connectors().get(c).map(|c| [c.pos.x, c.pos.y]))
                            .unwrap_or_default();
                        info.end_points.push(at);
                    }
                }
            }
        }
        let shapes = layout
            .pieces
            .iter()
            .map(|p| {
                let connectors = p.world_connectors();
                let routes = p
                    .world_paths(15.0)
                    .into_iter()
                    .map(|line| {
                        let start = line
                            .first()
                            .and_then(|s| {
                                (0..connectors.len()).min_by(|&a, &b| {
                                    connectors[a]
                                        .pos
                                        .distance(*s)
                                        .total_cmp(&connectors[b].pos.distance(*s))
                                })
                            })
                            .unwrap_or(0);
                        (start, line.iter().map(|q| [q.x, q.y]).collect())
                    })
                    .collect();
                (p.id.0, routes)
            })
            .collect();
        let positions: HashMap<u64, Vec<switches::SwitchPosition>> = layout
            .pieces
            .iter()
            .map(|p| (p.id.0, switches::positions(&p.geometry)))
            .filter(|(_, p)| !p.is_empty())
            .collect();
        let mut links = Vec::new();
        for info in blocks.values() {
            for &exit in &info.ends {
                let mut found = Vec::new();
                search(
                    &track,
                    &block_of,
                    &positions,
                    exit,
                    Vec::new(),
                    Vec::new(),
                    0.0,
                    &mut found,
                );
                for (to, entry, switches, pieces, length) in found {
                    links.push(Link {
                        from: info.id,
                        exit,
                        to,
                        entry,
                        switches,
                        pieces,
                        length,
                    });
                }
            }
        }
        Self {
            track,
            blocks,
            links,
            block_of,
            shapes,
        }
    }

    /// The track a train covers, as a line on the plan from its front
    /// back: starting at block end `front` (where it faces), `gap` mm in
    /// from it, `length` mm long. `pick` chooses the route through a
    /// turnout (None: the first).
    pub fn trace(
        &self,
        front: End,
        gap: f64,
        length: f64,
        pick: impl Fn(&[Passage]) -> Option<Passage>,
    ) -> Vec<[f64; 2]> {
        let (from, to) = (gap.max(0.0), gap.max(0.0) + length.max(0.0));
        let mut out: Vec<[f64; 2]> = Vec::new();
        let mut covered = 0.0;
        let mut at = front;
        let mut steps = 0;
        while covered < to && steps < 10_000 {
            steps += 1;
            let options = self.track.passages_from(at.0, at.1);
            let Some(pass) = pick(&options).or(options.first().copied()) else {
                break;
            };
            let Some((start, line)) = self.shapes.get(&pass.piece.0).and_then(|r| r.get(pass.route)) else {
                break;
            };
            let mut line = line.clone();
            if *start != pass.from {
                line.reverse();
            }
            for w in line.windows(2) {
                let (a, b) = (w[0], w[1]);
                let s = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                let (lo, hi) = (covered.max(from), (covered + s).min(to));
                if s > 0.0 && lo < hi {
                    let at = |u: f64| {
                        let f = (u - covered) / s;
                        [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
                    };
                    let p = at(lo);
                    if out
                        .last()
                        .is_none_or(|q| (q[0] - p[0]).abs() + (q[1] - p[1]).abs() > 1e-6)
                    {
                        out.push(p);
                    }
                    out.push(at(hi));
                }
                covered += s;
            }
            let Some(next) = self.track.joined((pass.piece, pass.to)) else {
                break;
            };
            at = next;
        }
        out
    }

    pub fn name(&self, block: u64) -> String {
        self.blocks
            .get(&block)
            .map_or_else(|| format!("block {block}"), |b| b.name.clone())
    }

    /// Run through a block from the connector it was entered by: the end it
    /// leaves by and the distance. `None` if the way through isn't clear.
    pub fn traverse(&self, block: u64, entry: End) -> Option<(End, f64)> {
        let info = self.blocks.get(&block)?;
        let (mut at, mut length) = (entry, 0.0);
        for _ in 0..=info.pieces.len() {
            let p = self.track.passages_from(at.0, at.1);
            // Plain track: one way through.
            let pass = p.first()?;
            length += pass.length;
            let out = (at.0, pass.to);
            if info.ends.contains(&out) {
                return Some((out, length));
            }
            at = self.track.joined(out)?;
        }
        None
    }

    /// The other end of a block: where a train that runs away from `end`
    /// leaves it.
    pub fn opposite(&self, block: u64, end: End) -> Option<End> {
        self.traverse(block, end).map(|(e, _)| e)
    }

    /// The length of a block between two ends (its longest way through).
    pub fn length(&self, block: u64) -> f64 {
        let Some(info) = self.blocks.get(&block) else {
            return 0.0;
        };
        info.ends
            .iter()
            .filter_map(|&e| self.traverse(block, e).map(|(_, l)| l))
            .fold(0.0, f64::max)
    }

    pub fn links_from(&self, exit: End) -> impl Iterator<Item = &Link> {
        self.links.iter().filter(move |l| l.exit == exit)
    }

    /// The end of `block` nearest to a point on the layout.
    pub fn nearest_end(&self, block: u64, x: f64, y: f64) -> Option<End> {
        let b = self.blocks.get(&block)?;
        b.ends
            .iter()
            .zip(&b.end_points)
            .min_by(|(_, p), (_, q)| {
                let d = |p: &[f64; 2]| (p[0] - x).powi(2) + (p[1] - y).powi(2);
                d(p).total_cmp(&d(q))
            })
            .map(|(e, _)| *e)
    }

    /// The end of `block` that leads towards block `toward`, if one does.
    pub fn end_toward(&self, block: u64, toward: u64) -> Option<End> {
        self.links
            .iter()
            .find(|l| l.from == block && l.to == toward)
            .map(|l| l.exit)
    }
}

impl BlockGraph {
    /// The shortest way for a train facing `from` (an end of the block it
    /// is in) to block `dest`, without reversing: the links in order.
    pub fn find_route(&self, from: End, dest: u64) -> Option<Vec<Link>> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        // Dijkstra over block exits; distances in whole mm.
        let mut best: HashMap<End, u64> = HashMap::new();
        let mut came: HashMap<End, (End, usize)> = HashMap::new();
        let mut heap = BinaryHeap::new();
        best.insert(from, 0);
        heap.push(Reverse((0u64, from.0.0, from.1)));
        let mut arrived: Option<(End, usize)> = None;
        while let Some(Reverse((d, piece, c))) = heap.pop() {
            let at = (PieceId(piece), c);
            if best.get(&at).is_some_and(|&b| b < d) {
                continue;
            }
            for (i, link) in self.links.iter().enumerate().filter(|(_, l)| l.exit == at) {
                if link.to == dest {
                    arrived = Some((at, i));
                    break;
                }
                let Some((exit, through)) = self.traverse(link.to, link.entry) else {
                    continue;
                };
                let nd = d + (link.length + through) as u64;
                if best.get(&exit).is_none_or(|&b| nd < b) {
                    best.insert(exit, nd);
                    came.insert(exit, (at, i));
                    heap.push(Reverse((nd, exit.0.0, exit.1)));
                }
            }
            if arrived.is_some() {
                break;
            }
        }
        let (mut at, last) = arrived?;
        let mut route = vec![self.links[last].clone()];
        while at != from {
            let &(prev, i) = came.get(&at)?;
            route.push(self.links[i].clone());
            at = prev;
        }
        route.reverse();
        Some(route)
    }
}

/// Follow the track from a block end through pieces outside any block
/// until another block is reached, branching at turnouts.
#[allow(clippy::too_many_arguments)]
fn search(
    track: &TrackGraph,
    block_of: &HashMap<u64, u64>,
    positions: &HashMap<u64, Vec<switches::SwitchPosition>>,
    from: End,
    switches: Vec<(u64, usize)>,
    pieces: Vec<u64>,
    length: f64,
    found: &mut Vec<Found>,
) {
    let Some(next) = track.joined(from) else {
        return;
    };
    let piece = next.0.0;
    if let Some(&b) = block_of.get(&piece) {
        found.push((b, next, switches, pieces, length));
        return;
    }
    if pieces.len() >= MAX_LINK_PIECES || pieces.contains(&piece) {
        return;
    }
    for pass in track.passages_from(next.0, next.1) {
        let mut sw = switches.clone();
        if let Some(pos) = positions.get(&piece) {
            match pos.iter().position(|p| p.routes.contains(&pass.route)) {
                Some(i) => sw.push((piece, i)),
                None => continue,
            }
        }
        let mut ps = pieces.clone();
        ps.push(piece);
        search(
            track,
            block_of,
            positions,
            (next.0, pass.to),
            sw,
            ps,
            length + pass.length,
            found,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{STATION_LENGTH, StationLoop};

    #[test]
    fn blocks_links_and_lengths_come_from_the_track() {
        let s = StationLoop::new();
        let g = BlockGraph::new(&s.layout);
        assert_eq!(g.blocks.len(), 3);
        for b in [s.track1, s.track2, s.loop_block] {
            assert_eq!(g.blocks[&b].ends.len(), 2, "{}", g.name(b));
        }
        assert!(
            (g.length(s.track1) - STATION_LENGTH).abs() < 0.5,
            "{}",
            g.length(s.track1)
        );
        assert_eq!(g.links.len(), 8);
        // From the loop into the station: through the west turnout.
        let into: Vec<&Link> = g.links.iter().filter(|l| l.from == s.loop_block).collect();
        let west: Vec<&Link> = into
            .iter()
            .copied()
            .filter(|l| l.switches[0].0 == s.west)
            .collect();
        assert_eq!(west.len(), 2);
        let to_track2 = west.iter().find(|l| l.to == s.track2).unwrap();
        assert_eq!(to_track2.switches, [(s.west, 1)]);
        let to_track1 = west.iter().find(|l| l.to == s.track1).unwrap();
        assert_eq!(to_track1.switches, [(s.west, 0)]);
        // Station track 2 leaves east through the east turnout's diverging route.
        let out = g
            .links
            .iter()
            .filter(|l| l.from == s.track2)
            .find(|l| l.switches[0].0 == s.east)
            .unwrap();
        assert_eq!((out.to, out.switches.clone()), (s.loop_block, vec![(s.east, 1)]));
        // Running through a block gets to its other end.
        let (a, b) = (g.blocks[&s.track1].ends[0], g.blocks[&s.track1].ends[1]);
        assert_eq!(g.opposite(s.track1, a), Some(b));
        assert!(g.end_toward(s.track1, s.loop_block).is_some());
        // From station track 1 heading east, to station track 2: round the
        // loop and in through the west turnout's diverging route.
        let east = *g.blocks[&s.track1]
            .ends
            .iter()
            .find(|e| g.track.joined(**e).is_some_and(|(p, _)| p.0 == s.east))
            .unwrap();
        let route = g.find_route(east, s.track2).unwrap();
        let path: Vec<u64> = route.iter().map(|l| l.to).collect();
        assert_eq!(path, [s.loop_block, s.track2]);
        assert_eq!(route[0].switches, [(s.east, 0)]);
        assert_eq!(route[1].switches, [(s.west, 1)]);
    }
}

#[cfg(test)]
mod area_tests {
    use crate::testing::StationLoop;
    use railcraft_core::PieceId;
    use railcraft_core::areas::{suggest_areas, suggest_switch_names};

    #[test]
    fn the_station_turnouts_are_one_area_and_named_left_to_right() {
        let mut s = StationLoop::new();
        let areas = suggest_areas(&s.layout);
        assert_eq!(areas.len(), 1, "{areas:?}");
        assert_eq!(
            (areas[0].name.as_str(), areas[0].code.as_str()),
            ("Station", "STA")
        );
        assert_eq!(areas[0].switches, [PieceId(s.west), PieceId(s.east)]);
        assert_eq!(areas[0].blocks.len(), 3);

        // Outside an area: W1, W2.
        let names = suggest_switch_names(&s.layout, false);
        assert_eq!(
            names,
            [(PieceId(s.west), "W1".into()), (PieceId(s.east), "W2".into())]
        );
        let id = s.layout.add_area("Station", "STA");
        for p in [s.west, s.east] {
            s.layout.piece_mut(PieceId(p)).unwrap().area = Some(id);
        }
        s.layout.piece_mut(PieceId(s.east)).unwrap().label = Some("STA-1".into());
        // A name that's set is kept: the west turnout gets the next free one.
        let names = suggest_switch_names(&s.layout, false);
        assert_eq!(names, [(PieceId(s.west), "STA-2".into())]);
        let names = suggest_switch_names(&s.layout, true);
        assert_eq!(
            names,
            [
                (PieceId(s.west), "STA-1".into()),
                (PieceId(s.east), "STA-2".into())
            ]
        );
    }
}
