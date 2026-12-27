//! Puts letters into rows, and splits rows into the pieces that belong together.

use super::{LEAST_SPACE, SPACE, Spot, edges::Edges, usual_gap};
use crate::PageText;
use std::{collections::BTreeMap, ops::Range};

/// This many dots in a row lead to a page number or make a line to write on.
const LEAST_DOTS: usize = 5;

/// Neighbouring letters on one line, from left to right.
pub(super) struct Segment {
    pub spots: Vec<Spot>,
    pub y: f64,
    /// Without the spaces at its ends.
    pub left: f64,
    pub right: f64,
    pub size: f64,
}

/// Everything at the same height across the page, as far as it doesn't overlap.
struct Row {
    text: Segment,
    gaps: Vec<Gap>,
    /// The two narrowest gaps.
    narrowest: [f64; 2],
}

/// The room between two letters that aren't spaces.
struct Gap {
    /// The two letters' places in the row.
    after: usize,
    before: usize,
    from: f64,
    to: f64,
    /// In font sizes, beyond the usual distance between letters.
    width: f64,
    /// How wide a space is here.
    space: f64,
    after_sentence: bool,
}

pub(super) fn segments(page: &PageText, spots: Vec<Spot>, edges: &Edges, typed: &[Option<f64>]) -> Vec<Segment> {
    let rows: Vec<Row> = rows(page, runs(spots)).into_iter().map(|text| Row::new(page, text, typed)).collect();
    let mut out = vec![];
    for (i, row) in rows.iter().enumerate() {
        let wide = row.gaps.iter().filter(|g| row.splits_at(g, edges, &rows, i)).map(|g| g.before);
        let mut starts: Vec<usize> = wide.chain(row.dots(page)).chain([row.text.spots.len()]).collect();
        starts.sort_unstable();
        let mut from = 0;
        for start in starts {
            let text = row.after_marker(page, from..start).unwrap_or(from);
            let piece = |range: Range<usize>| Segment::new(row.text.spots[range].to_vec());
            out.extend([from..text, text..start].into_iter().filter_map(piece));
            from = start;
        }
    }
    out
}

impl Segment {
    /// `None` if there are only spaces.
    pub fn new(spots: Vec<Spot>) -> Option<Self> {
        let inked = || spots.iter().filter(|s| !s.blank);
        let left = inked().map(|s| s.x).reduce(f64::min)?;
        let right = inked().map(|s| s.right).fold(left, f64::max);
        // Raised letters are smaller than the rest, and there are fewer of them.
        let mut sizes: Vec<f64> = inked().map(|s| s.size).collect();
        sizes.sort_by(f64::total_cmp);
        let size = sizes[sizes.len() / 2];
        let y = inked().find(|s| s.size == size).map_or(0.0, |s| s.y);
        Some(Self { spots, y, left, right, size })
    }

    /// How far apart two pieces of text at the same height are, or how much they overlap if it's less than 0.
    /// One can be in a gap of the other, for example after someone changed a letter there.
    pub fn distance(&self, other: &Self) -> f64 {
        let beside = (other.left - self.right).max(self.left - other.right);
        if beside >= 0.0 {
            return beside;
        }
        let (few, many) = if self.spots.len() < other.spots.len() { (self, other) } else { (other, self) };
        let overlap = |a: &Spot, b: &Spot| a.right.min(b.right) - a.x.max(b.x);
        let around = |s: &Spot| {
            let next = many.spots.partition_point(|m| m.x < s.x);
            let near = &many.spots[next.saturating_sub(1)..(next + 1).min(many.spots.len())];
            near.iter().map(|m| overlap(s, m)).fold(f64::MIN, f64::max)
        };
        beside.max(-few.spots.iter().map(around).fold(f64::MIN, f64::max))
    }

    pub fn inked(&self) -> impl DoubleEndedIterator<Item = &Spot> {
        self.spots.iter().filter(|s| !s.blank)
    }
}

/// Where the first word is.
pub(super) fn first_word(spots: &[Spot]) -> Range<usize> {
    let start = spots.iter().position(|s| !s.blank).unwrap_or(spots.len());
    let mut end = f64::INFINITY;
    let goes_on = |s: &&Spot| {
        let goes_on = !s.blank && s.x - end < LEAST_SPACE * s.size;
        end = if end.is_finite() { end.max(s.right) } else { s.right };
        goes_on
    };
    start..start + spots[start..].iter().take_while(goes_on).count()
}

/// Letters that continue each other in the order they're drawn. Those that only draw spaces are left out.
fn runs(spots: Vec<Spot>) -> Vec<Segment> {
    let mut runs: Vec<Vec<Spot>> = vec![];
    let mut end = 0.0;
    for s in spots {
        let follows = runs.last().and_then(|run| run.last()).is_some_and(|last: &Spot| {
            let (em, gap) = (last.size.max(s.size), s.x - end);
            let accent = s.accent || last.accent;
            let level = (s.y - last.y).abs() < if accent { 0.35 } else { 0.15 } * em;
            level && gap < 0.6 * em && (gap > -0.35 * em || accent && s.x > last.x - 0.4 * em)
        });
        if !follows {
            runs.push(vec![]);
        }
        if !follows || !s.accent {
            end = s.right;
        }
        runs.last_mut().expect("there's always one by now").push(s);
    }
    runs.into_iter().filter_map(Segment::new).collect()
}

fn rows(page: &PageText, mut runs: Vec<Segment>) -> Vec<Segment> {
    runs.sort_by(|a, b| a.y.total_cmp(&b.y));
    let runs = &runs;
    let mut sizes: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, run) in runs.iter().enumerate() {
        sizes.entry((run.size * 20.0).round() as i64).or_default().push(i);
    }
    // Which run each raised or lowered one belongs to. That one is always bigger.
    let hosts: Vec<Option<usize>> = (0..runs.len())
        .map(|small| {
            let bigger = sizes.range((runs[small].size * 20.0 / 0.85).floor() as i64..);
            let near = bigger.flat_map(|(size, same)| {
                let (y, away) = (runs[small].y, *size as f64 / 20.0);
                let first = same.partition_point(|&i| runs[i].y < y - away);
                same[first..].iter().copied().take_while(move |&i| runs[i].y <= y + away)
            });
            near.filter(|&host| host != small).find(|&host| is_raised(page, &runs[small], &runs[host]))
        })
        .collect();

    let largest = runs.iter().map(|r| r.size).fold(0.0, f64::max);
    let mut rows: Vec<Vec<usize>> = vec![];
    let mut row_of = vec![0; runs.len()];
    let mut first = 0;
    for (i, run) in runs.iter().enumerate().filter(|(i, _)| hosts[*i].is_none()) {
        while first < rows.len() && runs[rows[first][0]].y < run.y - 0.15 * largest {
            first += 1;
        }
        let apart = |row: &[usize]| row.iter().map(|&o| run.distance(&runs[o])).fold(f64::MAX, f64::min);
        let fits = |row: &[usize]| {
            let other = &runs[row[0]];
            let level = (other.y - run.y).abs() < 0.15 * other.size.max(run.size);
            level && apart(row) > -0.2 * other.size.min(run.size)
        };
        let near = (first..rows.len()).filter(|&r| fits(&rows[r]));
        row_of[i] = near.min_by(|&a, &b| apart(&rows[a]).total_cmp(&apart(&rows[b]))).unwrap_or(rows.len());
        if row_of[i] == rows.len() {
            rows.push(vec![]);
        }
        rows[row_of[i]].push(i);
    }
    for (i, host) in hosts.iter().enumerate() {
        // One that belongs to another raised one stays on its own.
        match host.filter(|&h| hosts[h].is_none()) {
            Some(host) => rows[row_of[host]].push(i),
            None if host.is_some() => rows.push(vec![i]),
            None => {}
        }
    }
    let join = |row: Vec<usize>| {
        let mut spots: Vec<Spot> = row.iter().flat_map(|&i| runs[i].spots.iter().copied()).collect();
        spots.sort_by(|a, b| a.x.total_cmp(&b.x));
        Segment::new(spots)
    };
    rows.into_iter().filter_map(join).collect()
}

/// A few small letters above or below the line, such as the "st" in "1st", or a footnote number.
fn is_raised(page: &PageText, small: &Segment, host: &Segment) -> bool {
    let em = host.size;
    let up = (host.y - small.y) / em;
    let away = (small.left - host.right).max(host.left - small.right);
    if small.size > 0.85 * em || up.abs() < 0.05 || !(-0.35..0.7).contains(&up) || away > 0.3 * em {
        return false;
    }
    let count = small.inked().count();
    if count > 5 {
        return false;
    }
    let near = |gap: f64| gap > -0.15 * em && gap < 0.3 * em;
    let clear = host.inked().all(|s| s.right < small.left + 0.15 * em || s.x > small.right - 0.15 * em);
    let after = host.inked().any(|s| near(small.left - s.right));
    let no_word = small.inked().all(|s| !page.letters[s.id].text.chars().any(char::is_alphabetic));
    let before = up > 0.0 && count <= 3 && no_word && host.inked().any(|s| near(s.x - small.right));
    clear && (after || before)
}

impl Row {
    fn new(page: &PageText, text: Segment, typed: &[Option<f64>]) -> Self {
        let mut gaps = vec![];
        let mut end: Option<(f64, usize)> = None;
        for (i, s) in text.spots.iter().enumerate().filter(|(_, s)| !s.blank) {
            if let Some((from, last)) = end {
                let width = (s.x - from) / text.spots[last].size.max(s.size);
                let after_sentence = ends_sentence(page, &text.spots[..=last]);
                gaps.push(Gap { after: last, before: i, from, to: s.x, width, space: SPACE, after_sentence });
            }
            let right = end.map_or(s.right, |(from, _)| if s.accent { from } else { from.max(s.right) });
            end = Some((right, i));
        }
        let usual = usual_gap(gaps.iter().map(|g| g.width));
        gaps.iter_mut().for_each(|g| g.width -= usual);
        gaps.retain(|g| g.width > LEAST_SPACE);
        let mut narrowest = [f64::MAX; 2];
        for g in &gaps {
            if g.width < narrowest[0] {
                narrowest = [g.width, narrowest[0]];
            } else {
                narrowest[1] = narrowest[1].min(g.width);
            }
        }

        let blank = text.spots.iter().find(|s| s.blank).map(|s| (s.right - s.x) / s.size);
        let blank = blank.unwrap_or(SPACE).clamp(0.15, 0.7);
        let typed = |i: usize| typed[page.letters[text.spots[i].id].font].unwrap_or(0.0);
        // Spaced-out text has that distance on both sides of a space.
        gaps.iter_mut().for_each(|g| g.space = blank.max(typed(g.after).min(typed(g.before))) + usual);
        Self { text, gaps, narrowest }
    }

    /// The narrowest other gap. That's how wide a space is in this row.
    fn other(&self, gap: &Gap) -> f64 {
        let other = if gap.width > self.narrowest[0] { self.narrowest[0] } else { self.narrowest[1] };
        if other < f64::MAX { other } else { gap.space }
    }

    /// Whether what comes after this gap is something else.
    fn splits_at(&self, gap: &Gap, edges: &Edges, rows: &[Row], own: usize) -> bool {
        if edges.between(gap.from, gap.to, self.text.y, self.text.size) {
            return true;
        }
        if gap.width < 2.1 * gap.space || gap.width < 2.5 && self.is_stretched(gap, rows, own) {
            return false;
        }
        let usual = self.other(gap).clamp(0.7 * gap.space, 1.6 * gap.space);
        // Many people put two spaces between sentences.
        let most = if gap.after_sentence { 3.2 } else { 1.8 } * usual;
        gap.width > most.min((2.6 * gap.space).max(1.5))
    }

    /// Text that fills a column has wide gaps too. They're about the same everywhere in the row, and a
    /// row above or below is as wide but has its gaps in other places. In a table they'd line up.
    fn is_stretched(&self, gap: &Gap, rows: &[Row], own: usize) -> bool {
        let em = self.text.size;
        let widest = self.gaps.iter().filter(|g| !g.after_sentence).map(|g| g.width).fold(0.0, f64::max);
        if self.gaps.len() < 2 || widest > 1.6 * self.narrowest[0] || gap.width > 3.0 * self.narrowest[0] {
            return false;
        }
        let near = |a: f64, b: f64, off: f64| (a - b).abs() < off * em;
        let is_neighbour = |other: &&Row| {
            let (a, b) = (&self.text, &other.text);
            near(a.y, b.y, 2.5) && near(a.left, b.left, 0.15) && near(a.right, b.right, 0.15)
        };
        // Rows are in order from top to bottom, so the neighbours are close by.
        let around = &rows[own.saturating_sub(12)..(own + 13).min(rows.len())];
        around
            .iter()
            .filter(|o| !near(o.text.y, self.text.y, 0.3))
            .filter(is_neighbour)
            .any(|o| !o.gaps.iter().any(|g| near(g.from, gap.from, 0.08) || near(g.to, gap.to, 0.08)))
    }

    /// Where rows of dots start and end.
    fn dots(&self, page: &PageText) -> Vec<usize> {
        let spots = &self.text.spots;
        let inked: Vec<usize> = (0..spots.len()).filter(|&i| !spots[i].blank).collect();
        let is_dot = |i: usize| is_dot(page, &spots[i]);
        let runs = inked.chunk_by(|&a, &b| is_dot(a) && is_dot(b));
        let long = runs.filter(|run| run.len() >= LEAST_DOTS);
        long.flat_map(|run| [run[0], run[run.len() - 1] + 1]).collect()
    }

    /// Where the text starts after a bullet or a number, if there's one at the start.
    fn after_marker(&self, page: &PageText, piece: Range<usize>) -> Option<usize> {
        let spots = &self.text.spots[piece.clone()];
        let word = first_word(spots);
        let next = word.end + spots[word.end..].iter().position(|s| !s.blank)?;
        let gap = self.gaps.iter().find(|g| g.before == piece.start + next)?;
        let (first, follower) = (&page.letters[spots[word.start].id], &page.letters[spots[next].id]);
        let is_word = follower.text.chars().all(char::is_alphabetic);
        let marker: String = spots[word.clone()].iter().map(|s| page.letters[s.id].text.as_str()).collect();
        let is_marker = match marker.as_str() {
            "" | "•" | "◦" | "▪" | "▫" | "■" | "□" | "●" | "○" | "‣" | "⁃" | "∙" | "➢" | "➤" | "✓" | "✔" => {
                word.len() == 1
            }
            "-" | "–" | "—" | "*" | "·" | "»" => is_word,
            "o" => is_word && first.font != follower.font,
            number => is_number(number) && gap.width > 1.3 * self.other(gap),
        };
        is_marker.then_some(piece.start + next)
    }
}

pub(super) fn is_dot(page: &PageText, spot: &Spot) -> bool {
    page.letters[spot.id].text == "."
}

/// The number of an item in a list, such as "3.", "(a)", "iv)" or "2.1."
pub(super) fn is_number(word: &str) -> bool {
    let Some(number) = word.strip_prefix('(').unwrap_or(word).strip_suffix(['.', ')']) else { return false };
    let count = number.chars().count();
    let digits =
        number.chars().all(|c| c.is_ascii_digit() || c == '.') && number.starts_with(|c: char| c.is_ascii_digit());
    let roman = number.chars().all(|c| "ivxIVX".contains(c));
    digits && count < 7 || roman && (1..5).contains(&count) || count == 1 && number.chars().all(char::is_alphabetic)
}

/// Whether the last of these letters is at the end of a sentence.
fn ends_sentence(page: &PageText, spots: &[Spot]) -> bool {
    let last = |s: &Spot| page.letters[s.id].text.chars().last();
    let mut back = spots.iter().rev().filter(|s| !s.blank).filter_map(last);
    back.find(|c| !matches!(c, ')' | '"' | '”' | '’' | '»' | '\'')).is_some_and(|c| matches!(c, '.' | '!' | '?' | '…'))
}
