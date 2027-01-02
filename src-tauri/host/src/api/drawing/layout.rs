//! Places the boxes of a diagram in layers along its arrows, after Sugiyama:
//! an arrow over several layers, or one with a label, has a place of its own
//! in each layer it passes.

use std::collections::HashMap;

/// Between two things in a layer.
const ASIDE: f64 = 40.0;
/// Between two layers.
const BETWEEN: f64 = 60.0;
/// The room an arrow without a label takes in a layer it passes.
const LANE: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

pub struct Arrow {
    pub from: usize,
    pub to: usize,
    /// How large its label is.
    pub label: Option<Size>,
}

pub struct Layout {
    /// The middle of each box.
    pub boxes: Vec<(f64, f64)>,
    /// What each arrow passes between its ends. With a label, the middle one
    /// of these points has it.
    pub bends: Vec<Vec<(f64, f64)>>,
}

struct Item {
    layer: usize,
    /// Along the layer, and across it.
    size: (f64, f64),
    above: Vec<usize>,
    below: Vec<usize>,
    at: f64,
    lane: bool,
}

/// `sideways` puts the layers next to each other instead of below.
pub fn layered(boxes: &[Size], arrows: &[Arrow], sideways: bool) -> Layout {
    let turned = |size: &Size| match sideways {
        true => (size.height, size.width),
        false => (size.width, size.height),
    };
    if arrows.iter().all(|arrow| arrow.from == arrow.to) {
        return Layout {
            boxes: grid(boxes),
            bends: vec![Vec::new(); arrows.len()],
        };
    }
    let forward = forward(boxes.len(), arrows);
    let mut pairs = HashMap::new();
    let reaches: Vec<usize> = arrows
        .iter()
        .map(|arrow| {
            let pair = (arrow.from.min(arrow.to), arrow.from.max(arrow.to));
            let before = pairs.entry(pair).or_insert(0);
            *before += 1;
            // Two arrows between the same boxes would lie on each other.
            if arrow.label.is_some() || *before > 1 {
                2
            } else {
                1
            }
        })
        .collect();
    let layers = ranks(boxes.len(), arrows, &forward, &reaches);

    let mut items: Vec<Item> = boxes
        .iter()
        .zip(&layers)
        .map(|(size, layer)| Item {
            layer: *layer,
            size: turned(size),
            above: Vec::new(),
            below: Vec::new(),
            at: 0.0,
            lane: false,
        })
        .collect();
    let mut passes: Vec<Vec<usize>> = Vec::new();
    for (arrow, forward) in arrows.iter().zip(&forward) {
        if arrow.from == arrow.to {
            passes.push(Vec::new());
            continue;
        }
        let (top, bottom) = match forward {
            true => (arrow.from, arrow.to),
            false => (arrow.to, arrow.from),
        };
        let between = layers[top] + 1..layers[bottom];
        let middle = between.start + between.len() / 2;
        let mut lanes = Vec::new();
        let mut last = top;
        for layer in between {
            let label = arrow.label.as_ref().filter(|_| layer == middle);
            let next = items.len();
            items.push(Item {
                layer,
                size: label.map_or((LANE, 0.0), turned),
                above: vec![last],
                below: Vec::new(),
                at: 0.0,
                lane: true,
            });
            items[last].below.push(next);
            lanes.push(next);
            last = next;
        }
        items[last].below.push(bottom);
        items[bottom].above.push(last);
        // The one with the label stays in the middle of an odd number.
        if lanes.len().is_multiple_of(2) && !lanes.is_empty() {
            lanes.remove(0);
        }
        if !forward {
            lanes.reverse();
        }
        passes.push(lanes);
    }

    let mut rows = vec![Vec::new(); items.iter().map(|item| item.layer + 1).max().unwrap_or(0)];
    for (at, item) in items.iter().enumerate() {
        rows[item.layer].push(at);
    }
    order(&mut rows, &items);
    place(&rows, &mut items);

    let mut across = Vec::new();
    let mut edge = 0.0;
    for row in &rows {
        let size = row.iter().map(|at| items[*at].size.1).fold(0.0, f64::max);
        across.push(edge + size / 2.0);
        edge += size + BETWEEN;
    }
    let middle = |at: &usize| {
        let item = &items[*at];
        match sideways {
            true => (across[item.layer], item.at),
            false => (item.at, across[item.layer]),
        }
    };
    Layout {
        boxes: (0..boxes.len()).map(|at| middle(&at)).collect(),
        bends: passes
            .iter()
            .map(|lanes| lanes.iter().map(middle).collect())
            .collect(),
    }
}

/// Boxes that no arrow joins, in rows about as wide as they are high.
fn grid(boxes: &[Size]) -> Vec<(f64, f64)> {
    let columns = (boxes.len() as f64).sqrt().ceil().max(1.0) as usize;
    let width = boxes.iter().map(|size| size.width).fold(0.0, f64::max) + ASIDE;
    let mut top = 0.0;
    let mut places = Vec::new();
    for row in boxes.chunks(columns) {
        let height = row.iter().map(|size| size.height).fold(0.0, f64::max);
        for column in 0..row.len() {
            places.push((column as f64 * width, top + height / 2.0));
        }
        top += height + ASIDE;
    }
    places
}

/// For each arrow whether it points down. Those that close a circle do not.
fn forward(count: usize, arrows: &[Arrow]) -> Vec<bool> {
    let mut out = vec![Vec::new(); count];
    for (at, arrow) in arrows.iter().enumerate() {
        out[arrow.from].push(at);
    }
    let mut forward = vec![true; arrows.len()];
    #[derive(Clone, Copy, PartialEq)]
    enum Seen {
        No,
        Open,
        Done,
    }
    let mut seen = vec![Seen::No; count];
    // The first box given is most likely where the circle begins.
    for start in 0..count {
        let mut path = vec![(start, 0)];
        if seen[start] != Seen::No {
            continue;
        }
        seen[start] = Seen::Open;
        while let Some((at, next)) = path.last_mut() {
            let Some(arrow) = out[*at].get(*next) else {
                seen[*at] = Seen::Done;
                path.pop();
                continue;
            };
            *next += 1;
            let to = arrows[*arrow].to;
            match seen[to] {
                Seen::No => {
                    seen[to] = Seen::Open;
                    path.push((to, 0));
                }
                Seen::Open => forward[*arrow] = false,
                Seen::Done => {}
            }
        }
    }
    forward
}

fn ranks(count: usize, arrows: &[Arrow], forward: &[bool], reaches: &[usize]) -> Vec<usize> {
    let downward: Vec<_> = arrows
        .iter()
        .zip(forward)
        .zip(reaches)
        .filter(|((arrow, _), _)| arrow.from != arrow.to)
        .map(|((arrow, forward), reach)| match forward {
            true => (arrow.from, arrow.to, *reach),
            false => (arrow.to, arrow.from, *reach),
        })
        .collect();
    let mut layers = vec![0; count];
    // Without circles this ends after as many rounds as there are layers.
    loop {
        let mut moved = false;
        for (top, bottom, reach) in &downward {
            if layers[*bottom] < layers[*top] + reach {
                layers[*bottom] = layers[*top] + reach;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    // One that only points to others goes next to the first of them.
    for at in 0..count {
        if downward.iter().any(|(_, bottom, _)| *bottom == at) {
            continue;
        }
        let first = downward
            .iter()
            .filter(|(top, ..)| *top == at)
            .map(|(_, bottom, reach)| layers[*bottom] - reach)
            .min();
        layers[at] = first.unwrap_or(0);
    }
    layers
}

/// Sort each row so that few arrows cross.
fn order(rows: &mut [Vec<usize>], items: &[Item]) {
    let mut places = vec![0.0; items.len()];
    let note = |rows: &[Vec<usize>], places: &mut Vec<f64>| {
        for row in rows {
            for (place, at) in row.iter().enumerate() {
                places[*at] = place as f64;
            }
        }
    };
    note(rows, &mut places);
    let mut best = (crossings(rows, items, &places), rows.to_vec());
    for round in 0..24 {
        let down = round % 2 == 0;
        for step in 1..rows.len() {
            let row = if down { step } else { rows.len() - 1 - step };
            let wanted = |at: &usize| {
                let near = if down {
                    &items[*at].above
                } else {
                    &items[*at].below
                };
                match near.len() {
                    0 => places[*at],
                    count => near.iter().map(|at| places[*at]).sum::<f64>() / count as f64,
                }
            };
            let mut sorted: Vec<_> = rows[row].iter().map(|at| (wanted(at), *at)).collect();
            sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows[row] = sorted.into_iter().map(|(_, at)| at).collect();
            for (place, at) in rows[row].iter().enumerate() {
                places[*at] = place as f64;
            }
        }
        let found = crossings(rows, items, &places);
        if found < best.0 {
            best = (found, rows.to_vec());
        }
    }
    rows.clone_from_slice(&best.1);
}

fn crossings(rows: &[Vec<usize>], items: &[Item], places: &[f64]) -> usize {
    let mut count = 0;
    for row in rows {
        let lines: Vec<_> = row
            .iter()
            .flat_map(|at| items[*at].below.iter().map(|to| (places[*at], places[*to])))
            .collect();
        for (at, a) in lines.iter().enumerate() {
            let crosses = |b: &&(f64, f64)| (a.0 - b.0) * (a.1 - b.1) < 0.0;
            count += lines[at + 1..].iter().filter(crosses).count();
        }
    }
    count
}

/// Give each item its place along its row, near what it is joined to.
fn place(rows: &[Vec<usize>], items: &mut [Item]) {
    for row in rows {
        let wanted = vec![0.0; row.len()];
        settle(row, items, &wanted);
    }
    for round in 0..16 {
        let down = round % 2 == 0;
        for step in 0..rows.len() {
            let row = &rows[if down { step } else { rows.len() - 1 - step }];
            let middle = row.iter().map(|at| items[*at].at).sum::<f64>() / row.len() as f64;
            let wanted: Vec<f64> = row
                .iter()
                .map(|at| {
                    let item = &items[*at];
                    // In the last rounds both sides count, or a box would
                    // stand under those above it only.
                    let near: Vec<f64> = match (round < 12, down) {
                        (true, true) => item.above.iter().map(|at| items[*at].at).collect(),
                        (true, false) => item.below.iter().map(|at| items[*at].at).collect(),
                        _ => {
                            let all = item.above.iter().chain(&item.below);
                            all.map(|at| items[*at].at).collect()
                        }
                    };
                    match near.len() {
                        0 if item.above.is_empty() && item.below.is_empty() => middle,
                        0 => item.at,
                        count => near.iter().sum::<f64>() / count as f64,
                    }
                })
                .collect();
            settle(row, items, &wanted);
        }
    }
}

/// The places nearest to the wanted ones that keep the row's order and its
/// gaps, by pooling neighbours that would overlap.
fn settle(row: &[usize], items: &mut [Item], wanted: &[f64]) {
    let mut before = 0.0;
    let mut offsets = Vec::new();
    for (place, at) in row.iter().enumerate() {
        if place > 0 {
            let last = &items[row[place - 1]];
            before += last.size.0 / 2.0 + ASIDE + items[*at].size.0 / 2.0;
        }
        offsets.push(before);
    }
    // Sum of places, weight and number of each pool.
    let mut pools: Vec<(f64, f64, usize)> = Vec::new();
    for (place, at) in row.iter().enumerate() {
        // Straight arrows look better than boxes in the exact middle.
        let weight = match &items[*at] {
            item if item.lane => 2.0,
            item if item.above.is_empty() && item.below.is_empty() => 0.001,
            _ => 1.0,
        };
        let mut pool = ((wanted[place] - offsets[place]) * weight, weight, 1);
        while let Some(last) = pools.last() {
            if last.0 / last.1 <= pool.0 / pool.1 {
                break;
            }
            pool = (pool.0 + last.0, pool.1 + last.1, pool.2 + last.2);
            pools.pop();
        }
        pools.push(pool);
    }
    let places = pools
        .iter()
        .flat_map(|(sum, weight, count)| std::iter::repeat_n(sum / weight, *count));
    for ((place, at), offset) in places.zip(row).zip(offsets) {
        items[*at].at = place + offset;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Size = Size {
        width: 100.0,
        height: 50.0,
    };

    fn arrow(from: usize, to: usize, label: Option<f64>) -> Arrow {
        Arrow {
            from,
            to,
            label: label.map(|width| Size {
                width,
                height: 25.0,
            }),
        }
    }

    fn apart(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() >= BOX.width || (a.1 - b.1).abs() >= BOX.height
    }

    #[test]
    fn boxes_stand_apart_below_what_points_to_them() {
        // A circle, a box that points to itself, two that nothing joins, and
        // two arrows between the same boxes.
        let arrows = [
            arrow(0, 1, None),
            arrow(1, 2, Some(80.0)),
            arrow(1, 3, Some(60.0)),
            arrow(2, 4, None),
            arrow(3, 4, None),
            arrow(4, 0, None),
            arrow(0, 4, None),
            arrow(1, 1, None),
            arrow(5, 4, None),
            arrow(0, 1, None),
        ];
        for sideways in [false, true] {
            let layout = layered(&[BOX; 8], &arrows, sideways);
            for a in 0..8 {
                for b in a + 1..8 {
                    assert!(apart(layout.boxes[a], layout.boxes[b]), "{a} {b}");
                }
            }
            let along = |at: usize| match sideways {
                true => layout.boxes[at].0,
                false => layout.boxes[at].1,
            };
            for (from, to) in [(0, 1), (1, 2), (1, 3), (2, 4), (5, 4)] {
                assert!(along(from) < along(to), "{from} {to}");
            }
            // The label's place is there, and no arrow with bends goes
            // through a box.
            for (arrow, bends) in arrows.iter().zip(&layout.bends) {
                assert!(arrow.label.is_none() || bends.len() % 2 == 1);
                for bend in bends {
                    let inside = |middle: &&(f64, f64)| {
                        (middle.0 - bend.0).abs() < BOX.width / 2.0
                            && (middle.1 - bend.1).abs() < BOX.height / 2.0
                    };
                    assert_eq!(layout.boxes.iter().find(inside), None);
                }
            }
            assert_eq!(layout.bends[9].len(), 1);
        }
    }

    #[test]
    fn a_chain_is_straight_and_loose_boxes_fill_a_square() {
        let chain = layered(&[BOX; 3], &[arrow(0, 1, None), arrow(1, 2, None)], false);
        assert!(chain.boxes.iter().all(|at| at.0 == chain.boxes[0].0));
        let loose = layered(&[BOX; 4], &[], false).boxes;
        assert_eq!((loose[0].0, loose[0].1), (loose[2].0, loose[1].1));
        assert!(layered(&[], &[], false).boxes.is_empty());
    }
}
