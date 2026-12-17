//! Areas (stations, shadow stations, junctions) and turnout names, worked
//! out from the track when asked for.
//!
//! Turnouts joined by track outside any block form a throat. Throats that
//! share two or more blocks are the two ends of one station: they make one
//! area, named after what its tracks' names have in common. Turnouts are
//! then named by area code and number, numbered by where they lie.

use crate::layout::{AreaId, BlockId, Layout, PieceId};
use crate::switches;
use crate::track::TrackGraph;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// An area worked out from the track.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaSuggestion {
    pub name: String,
    pub code: String,
    pub switches: Vec<PieceId>,
    /// The blocks around it (its tracks).
    pub blocks: Vec<BlockId>,
}

pub fn is_switch(layout: &Layout, id: PieceId) -> bool {
    layout
        .piece(id)
        .is_some_and(|p| !switches::positions(&p.geometry).is_empty())
}

/// Group the turnouts into areas by how they are joined.
pub fn suggest_areas(layout: &Layout) -> Vec<AreaSuggestion> {
    let track = TrackGraph::new(layout);
    let block_of: HashMap<PieceId, BlockId> = layout
        .pieces
        .iter()
        .filter_map(|p| Some((p.id, p.block?)))
        .collect();
    let track = &track;
    let neighbours = |id: PieceId| -> Vec<PieceId> {
        track
            .connectors(id)
            .into_iter()
            .filter_map(|c| track.joined((id, c)).map(|(q, _)| q))
            .collect()
    };
    // Throats: turnouts joined through pieces outside blocks.
    let mut seen = HashSet::new();
    let mut throats: Vec<(Vec<PieceId>, BTreeSet<BlockId>)> = Vec::new();
    for p in &layout.pieces {
        if seen.contains(&p.id) || p.block.is_some() || !is_switch(layout, p.id) {
            continue;
        }
        let (mut switches, mut blocks) = (Vec::new(), BTreeSet::new());
        let mut todo = vec![p.id];
        seen.insert(p.id);
        while let Some(id) = todo.pop() {
            if is_switch(layout, id) {
                switches.push(id);
            }
            for q in neighbours(id) {
                if let Some(&b) = block_of.get(&q) {
                    blocks.insert(b);
                } else if seen.insert(q) {
                    todo.push(q);
                }
            }
        }
        throats.push((switches, blocks));
    }
    // Throats sharing two or more blocks belong to one station.
    let mut parent: Vec<usize> = (0..throats.len()).collect();
    fn root(parent: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for i in 0..throats.len() {
        for j in i + 1..throats.len() {
            if throats[i].1.intersection(&throats[j].1).count() >= 2 {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[a] = b;
            }
        }
    }
    let mut groups: BTreeMap<usize, (Vec<PieceId>, BTreeSet<BlockId>)> = BTreeMap::new();
    for (i, (switches, blocks)) in throats.into_iter().enumerate() {
        let g = groups.entry(root(&mut parent, i)).or_default();
        g.0.extend(switches);
        g.1.extend(blocks);
    }
    let mut out: Vec<AreaSuggestion> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut codes: Vec<String> = layout.areas.iter().map(|a| a.code.clone()).collect();
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by(|a, b| position_key(layout, a.0[0]).total_cmp(&position_key(layout, b.0[0])));
    for (mut switches, blocks) in groups {
        sort_by_placement(layout, &mut switches);
        let block_names: Vec<&str> = blocks
            .iter()
            .filter_map(|b| layout.block(*b).map(|b| b.name.as_str()))
            .collect();
        let base = name_from_blocks(&block_names).unwrap_or_else(|| {
            if switches.len() == 1 {
                "Junction".into()
            } else {
                "Area".into()
            }
        });
        let name = unique(&base, &names);
        names.push(name.clone());
        let code = unique_code(&code_for(&name), &codes);
        codes.push(code.clone());
        out.push(AreaSuggestion {
            name,
            code,
            switches,
            blocks: blocks.into_iter().collect(),
        });
    }
    out
}

fn position_key(layout: &Layout, id: PieceId) -> f64 {
    layout
        .piece(id)
        .map_or(0.0, |p| p.pose.pos.x * 1e6 - p.pose.pos.y)
}

/// Left to right, then top to bottom.
pub fn sort_by_placement(layout: &Layout, pieces: &mut [PieceId]) {
    let pos = |id: PieceId| layout.piece(id).map(|p| p.pose.pos).unwrap_or_default();
    pieces.sort_by(|a, b| {
        let (a, b) = (pos(*a), pos(*b));
        (a.x.round()).total_cmp(&b.x.round()).then(b.y.total_cmp(&a.y))
    });
}

/// What the names of a station's tracks have in common: "Station track 1"
/// and "Station track 2" give "Station"; "Shadow 2 track 1" and "Shadow 2
/// track 2" give "Shadow 2".
pub fn name_from_blocks(names: &[&str]) -> Option<String> {
    let mut best = String::new();
    for (i, a) in names.iter().enumerate() {
        for b in &names[i + 1..] {
            let common: String = a
                .chars()
                .zip(b.chars())
                .take_while(|(x, y)| x == y)
                .map(|(x, _)| x)
                .collect();
            if common.len() > best.len() {
                best = common;
            }
        }
    }
    // Only whole words; then without a trailing number or "track".
    let at_word_end = best.ends_with([' ', '-', '_'])
        || names
            .iter()
            .filter(|n| n.starts_with(best.as_str()))
            .all(|n| n.len() == best.len() || n[best.len()..].starts_with([' ', '-', '_']));
    if !at_word_end {
        best = best
            .rsplit_once(' ')
            .map_or(String::new(), |(head, _)| head.to_owned());
    }
    let mut name = best
        .trim_end_matches(|c: char| c.is_ascii_digit() || " -_.,/".contains(c))
        .to_owned();
    for word in [" track", " tracks", " spoor", " gleis", " siding"] {
        if name.to_lowercase().ends_with(word) {
            name.truncate(name.len() - word.len());
        }
    }
    let name = name.trim().to_owned();
    (name.chars().filter(|c| c.is_alphabetic()).count() >= 3).then_some(name)
}

fn unique(base: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !taken.contains(n))
        .expect("a free name")
}

/// A short code for an area name: initials and numbers ("Shadow station 1"
/// → "SS1"), or the first three letters of a single word ("Station" → "STA").
pub fn code_for(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let letters: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| w.chars().next().is_some_and(|c| c.is_alphabetic()))
        .collect();
    let mut code = if letters.len() == 1 {
        letters[0]
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(3)
            .collect::<String>()
    } else {
        letters.iter().filter_map(|w| w.chars().next()).collect()
    };
    for w in &words {
        if w.chars().all(|c| c.is_ascii_digit()) {
            code.push_str(w);
        }
    }
    let code = code.to_uppercase();
    if code.is_empty() { "A".into() } else { code }
}

pub fn unique_code(base: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t.eq_ignore_ascii_case(base)) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}{n}"))
        .find(|c| !taken.iter().any(|t| t.eq_ignore_ascii_case(c)))
        .expect("a free code")
}

/// Names for turnouts and slips: "<area code>-<n>", or "W<n>" outside an
/// area, numbered left to right. Turnouts that have a name keep it unless
/// `overwrite`. Returns only the names that change.
pub fn suggest_switch_names(layout: &Layout, overwrite: bool) -> Vec<(PieceId, String)> {
    let switches: Vec<&crate::layout::PlacedPiece> = layout
        .pieces
        .iter()
        .filter(|p| !switches::positions(&p.geometry).is_empty())
        .collect();
    let mut taken: HashSet<String> = if overwrite {
        HashSet::new()
    } else {
        switches.iter().filter_map(|p| p.label.clone()).collect()
    };
    let mut groups: BTreeMap<Option<AreaId>, Vec<PieceId>> = BTreeMap::new();
    for p in &switches {
        if overwrite || p.label.is_none() {
            groups
                .entry(p.area.filter(|a| layout.area(*a).is_some()))
                .or_default()
                .push(p.id);
        }
    }
    let mut out = Vec::new();
    for (area, mut ids) in groups {
        sort_by_placement(layout, &mut ids);
        let prefix = match area.and_then(|a| layout.area(a)) {
            Some(a) => format!("{}-", a.code),
            None => "W".into(),
        };
        let mut n = 1;
        for id in ids {
            while taken.contains(&format!("{prefix}{n}")) {
                n += 1;
            }
            let name = format!("{prefix}{n}");
            taken.insert(name.clone());
            if layout.piece(id).and_then(|p| p.label.as_deref()) != Some(name.as_str()) {
                out.push((id, name));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_the_tracks() {
        assert_eq!(
            name_from_blocks(&["Station track 1", "Station track 2", "Loop"]).as_deref(),
            Some("Station")
        );
        assert_eq!(
            name_from_blocks(&["Shadow 2 track 1", "Shadow 2 track 2"]).as_deref(),
            Some("Shadow 2")
        );
        assert_eq!(
            name_from_blocks(&["Hbf 1", "Hbf 2", "Hbf 3"]).as_deref(),
            Some("Hbf")
        );
        assert_eq!(name_from_blocks(&["Loop", "Branch"]), None);
        // Whole words only: "Stationary" and "Station 2" share no word.
        assert_eq!(name_from_blocks(&["Stationary", "Station 2"]), None);
    }

    #[test]
    fn codes_are_short_and_unique() {
        assert_eq!(code_for("Shadow station 1"), "SS1");
        assert_eq!(code_for("Station"), "STA");
        assert_eq!(code_for("Shadow 2"), "SHA2");
        assert_eq!(unique_code("STA", &["STA".into()]), "STA2");
    }
}
