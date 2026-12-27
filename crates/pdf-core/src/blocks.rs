//! Guesses which letters people see as one box: a line, a table cell or a paragraph.
//!
//! A PDF only says where each letter is, so this goes by distances, lines and edges. Where the guess is
//! wrong, people can split and join boxes.

mod edges;
mod paragraphs;
mod rows;

use crate::{Letter, PageText};
use hayro::vello_cpu::kurbo::{Affine, Point};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How wide a space usually is, in font sizes.
const SPACE: f64 = 0.278;
/// A bigger gap than this between two letters is a space, even if the file has none there.
const LEAST_SPACE: f64 = 0.15;
/// Text can be spaced out this much. Beyond that, the spacing is only a way to get somewhere else.
const WIDEST_SPACING: f64 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    /// Every line but the last is stretched to the full width.
    Justify,
}

/// Letters that people see as one piece of text.
#[derive(Clone, Debug)]
pub struct Block {
    pub lines: Vec<BlockLine>,
    /// From the box's own space to the page. One unit is a point and y points down. The first line's
    /// baseline is at 0, and x is 0 where the text is held: its left edge, its middle or its right edge.
    pub frame: Affine,
    pub align: Align,
    /// Paragraphs wrap at this width. Everything else is as wide as its text.
    pub width: Option<f64>,
    /// How much further right the first line starts.
    pub indent: f64,
    /// Letters that were drawn twice to look bolder, each with the copy below it.
    pub copies: Vec<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub struct BlockLine {
    /// From left to right, spaces included.
    pub letters: Vec<usize>,
    pub baseline: f64,
    pub left: f64,
    pub right: f64,
}

/// A letter in a space where its text runs level: x along the text and y down, in points.
#[derive(Clone, Copy, Debug)]
struct Spot {
    id: usize,
    x: f64,
    y: f64,
    right: f64,
    size: f64,
    blank: bool,
    /// It goes above or below another letter.
    accent: bool,
}

impl PageText {
    /// The boxes on this page. The last one is on top.
    pub fn blocks(&self) -> Vec<Block> {
        let (letters, mut copies) = self.without_copies();
        let mut directions: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for id in letters {
            let m = self.letters[id].matrix;
            if m.determinant() > 0.0 {
                directions
                    .entry((angle(m).to_degrees() * 20.0).round().rem_euclid(7200.0) as i64)
                    .or_default()
                    .push(id);
            }
        }
        let typed = self.typewriters();
        let mut blocks = vec![];
        for letters in directions.values() {
            let to_level = Affine::FLIP_Y * Affine::rotate(-angle(self.letters[letters[0]].matrix));
            let spots = letters.iter().map(|&id| self.spot(id, to_level)).collect();
            let edges = edges::Edges::new(&self.shapes, to_level);
            let segments = rows::segments(self, spots, &edges, &typed);
            blocks.extend(paragraphs::blocks(self, segments, &edges, to_level));
        }
        blocks.retain(|b| b.letters().any(|id| self.letters[id].editable && !is_blank(&self.letters[id])));
        for block in &mut blocks {
            let own = block.letters().filter_map(|id| Some((id, copies.remove(&id)?)));
            block.copies =
                own.collect::<Vec<_>>().into_iter().flat_map(|(id, c)| c.into_iter().map(move |c| (id, c))).collect();
        }
        blocks.sort_by_key(|b| b.letters().max());
        blocks
    }

    /// What some letters of one line say. Gaps count as spaces, since many files leave the spaces out.
    pub fn read(&self, line: &[usize]) -> String {
        let missing = self.missing_spaces(line);
        let words = line.iter().zip(missing).map(|(&id, space)| (if space { " " } else { "" }, &self.letters[id].text));
        words.flat_map(|(space, text)| [space, text.as_str()]).collect()
    }

    /// For each letter of a line, whether there's a gap before it that should be a space.
    pub(crate) fn missing_spaces(&self, line: &[usize]) -> Vec<bool> {
        let (gaps, usual) = self.gaps(line);
        let is_space = |gap: Option<f64>| gap.is_some_and(|g| g - usual > LEAST_SPACE);
        std::iter::once(false).chain(gaps.into_iter().map(is_space)).take(line.len()).collect()
    }

    /// How far apart the letters of a line are set beyond their usual distance, in font sizes.
    pub(crate) fn line_spacing(&self, line: &[usize]) -> f64 {
        self.gaps(line).1
    }

    /// The distance between the letters of a line, except beside spaces, and what's usual.
    fn gaps(&self, line: &[usize]) -> (Vec<Option<f64>>, f64) {
        let gap = |pair: &[usize]| {
            let (a, b) = (&self.letters[pair[0]], &self.letters[pair[1]]);
            let em = (b.matrix.determinant() / a.matrix.determinant()).sqrt().max(1.0);
            let beside_space = is_blank(a) || is_blank(b) || is_accent(a) || is_accent(b);
            (!beside_space).then(|| ((a.matrix.inverse() * b.origin()).x - a.advance) / em)
        };
        let gaps: Vec<Option<f64>> = line.windows(2).map(gap).collect();
        let spacing =
            |id: &usize| Some(self.letters[*id].step - self.letters[*id].advance).filter(|s| *s < WIDEST_SPACING);
        let spacing = line.iter().filter(|&&id| !is_blank(&self.letters[id])).filter_map(spacing);
        let usual = usual_gap(gaps.iter().flatten().copied()).max(spacing.reduce(f64::min).unwrap_or(0.0));
        (gaps, usual)
    }

    fn spot(&self, id: usize, to_level: Affine) -> Spot {
        let letter = &self.letters[id];
        let m = to_level * letter.matrix;
        let (at, wide) = (m * Point::ORIGIN, m.as_coeffs()[0]);
        Spot {
            id,
            x: at.x,
            y: at.y,
            right: at.x + letter.advance * wide,
            size: m.determinant().abs() / wide,
            blank: is_blank(letter),
            accent: is_accent(letter),
        }
    }

    /// For each font, how wide its letters are if they're all the same, as on a typewriter.
    fn typewriters(&self) -> Vec<Option<f64>> {
        let mut seen: Vec<(Option<f64>, BTreeSet<&str>)> = vec![(None, BTreeSet::new()); self.fonts.len()];
        for letter in self.letters.iter().filter(|l| !l.text.is_empty()) {
            let (width, words) = &mut seen[letter.font];
            let same = width.is_none_or(|w| (w - letter.advance).abs() < 1e-3);
            *width = Some(if same { letter.advance } else { f64::NAN });
            if words.len() < 4 && letter.text.chars().all(char::is_alphabetic) {
                words.insert(&letter.text);
            }
        }
        // Digits are often all as wide, so there have to be some letters too.
        seen.into_iter().map(|(width, words)| width.filter(|w| *w > 0.0 && words.len() > 3)).collect()
    }

    /// The letters that can be moved. Some programs draw a letter twice, slightly apart, to make it bolder.
    /// Of those only the top one counts, and the second list has the copies below it.
    fn without_copies(&self) -> (Vec<usize>, HashMap<usize, Vec<usize>>) {
        let mut near: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        let mut copies: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut kept = vec![true; self.letters.len()];
        for (id, letter) in self.letters.iter().enumerate() {
            kept[id] = letter.movable;
            if !letter.movable {
                continue;
            }
            let at = letter.origin();
            let cell = ((at.x / 4.0).floor() as i64, (at.y / 4.0).floor() as i64);
            let around = (0..9).map(|n| (cell.0 + n % 3 - 1, cell.1 + n / 3 - 1));
            let twin = around.flat_map(|c| near.get(&c).into_iter().flatten()).copied();
            let twin = twin.filter(|&other| is_twin(letter, &self.letters[other])).max();
            if let Some(twin) = twin {
                kept[twin] = false;
                let mut below = copies.remove(&twin).unwrap_or_default();
                below.push(twin);
                copies.insert(id, below);
                near.values_mut().for_each(|ids| ids.retain(|&other| other != twin));
            }
            near.entry(cell).or_default().push(id);
        }
        ((0..kept.len()).filter(|&id| kept[id]).collect(), copies)
    }
}

impl Block {
    pub fn letters(&self) -> impl Iterator<Item = usize> + '_ {
        self.lines.iter().flat_map(|l| l.letters.iter().copied())
    }
}

/// The direction the text runs in.
fn angle(m: Affine) -> f64 {
    let c = m.as_coeffs();
    c[1].atan2(c[0])
}

pub(crate) fn is_blank(letter: &Letter) -> bool {
    !letter.text.is_empty() && letter.text.chars().all(char::is_whitespace)
}

/// Some files write "é" as "´" and an "e" in the same place.
fn is_accent(letter: &Letter) -> bool {
    let mut characters = letter.text.chars();
    let accent = |c| matches!(c, '`' | '^' | '¨' | '¯' | '´' | '¸' | '\u{2B0}'..='\u{36F}');
    characters.next().is_some_and(accent) && characters.next().is_none()
}

fn is_twin(a: &Letter, b: &Letter) -> bool {
    let apart = a.matrix.inverse() * b.origin();
    let size = b.matrix.determinant() / a.matrix.determinant();
    a.text == b.text
        && (a.advance - b.advance).abs() < 1e-3
        && (size - 1.0).abs() < 0.04
        && apart.to_vec2().hypot() < (a.advance / 2.0).min(0.12)
}

/// The usual gap between neighbouring letters. It's about 0 unless the text is spaced out on purpose.
fn usual_gap(gaps: impl Iterator<Item = f64>) -> f64 {
    let mut gaps: Vec<f64> = gaps.collect();
    if gaps.len() < 4 {
        return 0.0;
    }
    gaps.sort_by(f64::total_cmp);
    gaps[gaps.len() / 2].clamp(0.0, WIDEST_SPACING)
}
