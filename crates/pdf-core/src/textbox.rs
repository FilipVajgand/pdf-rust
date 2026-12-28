//! Text in a box, the way people edit it.
//!
//! Every character remembers the letter it was in the file. As long as that letter doesn't have to move,
//! nothing in the file changes for it.

use crate::blocks::{Align, Block, is_blank};
use crate::layout::{Measure, layout};
use crate::{FaceId, Letter, Mark, PageText, marks};
use hayro::vello_cpu::kurbo::{Affine, Point, Vec2};
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// The distance between the lines of new text, in font sizes.
const LINE_GAP: f64 = 1.2;
/// Anything wider than this many font sizes isn't a space, but the gap between two columns.
const WIDEST_SPACE: f64 = 1.0;

/// Stands for a letter that nobody can read, but that moves along with the others.
pub const UNREADABLE: &str = "\u{FFFD}";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontUse {
    /// One of the PDF's own, by its place in `PageText::fonts`.
    Pdf(usize),
    /// One that's installed on this Mac.
    Installed(FaceId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
    /// Set in the same way as this piece of text in the file, which looks like `seen`.
    File {
        show: usize,
        seen: Option<[u8; 4]>,
    },
    Rgb([u8; 3]),
}

/// A letter that's drawn again below itself, to look bolder or to have a shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LetterCopy {
    /// How far it is from the letter.
    pub away: Vec2,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub font: FontUse,
    pub size: f64,
    /// How much wider than usual the letters are.
    pub stretch: f64,
    /// How far the letters lean to the right for each unit of their height.
    pub slant: f64,
    /// How far above the line they are.
    pub rise: f64,
    /// Extra room after each letter.
    pub spacing: f64,
    pub color: Color,
    /// From the lowest one up.
    pub copies: Vec<LetterCopy>,
    /// Which underlines, links and so on these letters have: places in `Origin::marks`.
    pub marks: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Char {
    /// What people see as one character. "\n" starts a new line.
    pub text: String,
    /// Its place in `TextBox::styles`.
    pub style: usize,
    pub was: Option<Was>,
    /// The font that writes it because the one of its style can't.
    pub instead: Option<FontUse>,
    /// A hyphen that's only there because its word didn't fit on the line.
    pub soft: bool,
}

/// What a character was in the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Was {
    /// `None` for a gap that people see as a space.
    pub letter: Option<usize>,
    /// Joined letters such as "ffi" are one letter in the file. This is one part of that many.
    pub part: usize,
    pub parts: usize,
    pub line: usize,
    /// Which character of its line it was.
    pub place: usize,
    pub x: f64,
    pub width: f64,
    pub style: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextBox {
    /// From the box's own space to the page, as in `Block`.
    pub frame: Affine,
    pub chars: Vec<Char>,
    pub styles: Vec<Style>,
    /// `None` if it's as wide as the text.
    pub width: Option<f64>,
    pub align: Align,
    /// How much further right the first line starts.
    pub indent: f64,
    /// The distance between lines.
    pub line_gap: f64,
    /// The size of the letters that this distance goes with.
    pub usual_size: f64,
    /// How wide spaces are, in font sizes. `None` if there aren't any yet.
    pub space: Option<f64>,
    /// The style of new text while the box is empty.
    pub style: usize,
    pub from: Option<Origin>,
}

/// The text in the file that a box stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub frame: Affine,
    pub width: Option<f64>,
    pub align: Align,
    pub line_gap: f64,
    pub lines: Vec<OriginLine>,
    /// Every letter, including spaces at the ends of lines and copies below other letters.
    pub letters: Vec<usize>,
    /// As in `Block`: letters that were drawn twice, each with the copy below it.
    pub copies: Vec<(usize, usize)>,
    /// Underlines, links and so on that belong to some of the letters.
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OriginLine {
    /// Which of `Origin::letters` are on it.
    pub letters: Range<usize>,
    /// Of its largest letters.
    pub size: f64,
    pub baseline: f64,
    pub left: f64,
    pub right: f64,
    /// How many characters it has, without a space at its end.
    pub count: usize,
    /// How wide its first word is.
    pub word: f64,
}

impl TextBox {
    /// An empty box.
    pub fn new(frame: Affine, style: Style, width: Option<f64>) -> Self {
        Self {
            frame,
            chars: vec![],
            width,
            align: Align::Left,
            indent: 0.0,
            line_gap: LINE_GAP * style.size,
            usual_size: style.size,
            styles: vec![style],
            space: None,
            style: 0,
            from: None,
        }
    }

    pub fn from_block(t: &PageText, block: &Block) -> Self {
        let to_box = block.frame.inverse();
        let spacing = t.letter_spacing(block);
        let mut b = Self {
            frame: block.frame,
            chars: vec![],
            styles: vec![],
            width: block.width,
            align: block.align,
            indent: block.indent,
            line_gap: 0.0,
            usual_size: 0.0,
            space: None,
            style: 0,
            from: None,
        };
        let mut lines = vec![];
        for (n, line) in block.lines.iter().enumerate() {
            let inked = |id: &usize| !is_blank(&t.letters[*id]);
            let first = line.letters.iter().position(inked).unwrap_or(0);
            let last = line.letters.iter().rposition(inked).unwrap_or(0);
            let letters = &line.letters[first..=last.max(first)];
            let start = b.chars.len();
            let mut end = 0.0;
            for (&id, missing_space) in letters.iter().zip(t.missing_spaces(letters)) {
                let letter = &t.letters[id];
                let [wide, _, _, _, x, _] = (to_box * letter.matrix).as_coeffs();
                let style = b.add_style(t, Style::of(t, block, id, to_box, line.baseline, spacing));
                if missing_space {
                    b.add_was(
                        " ",
                        Was { letter: None, part: 0, parts: 1, line: n, place: 0, x: end, width: x - end, style },
                    );
                }
                b.add_letter(
                    letter,
                    Was {
                        letter: Some(id),
                        part: 0,
                        parts: 1,
                        line: n,
                        place: 0,
                        x,
                        width: letter.advance * wide,
                        style,
                    },
                );
                end = x + letter.advance * wide;
            }
            let count = b.chars.len() - start;
            let word = b.chars[start..].iter().take_while(|c| c.text != " ").filter_map(|c| c.was).last();
            let word = word.map_or(0.0, |w| w.x + w.width) - line.left;
            let from = lines.last().map_or(0, |line: &OriginLine| line.letters.end);
            let sizes = b.chars[start..].iter().map(|c| b.styles[c.style].size);
            lines.push(OriginLine {
                size: sizes.fold(0.0, f64::max),
                letters: from..from + line.letters.len(),
                baseline: line.baseline,
                left: line.left,
                right: line.right,
                count,
                word,
            });

            // What's between the last word of this line and the first word of the next.
            let Some(next) = block.lines.get(n + 1) else { break };
            let style = b.chars.last().map_or(0, |c| c.style);
            if let Some(&id) = line.letters.get(last + 1) {
                let letter = &t.letters[id];
                let [wide, _, _, _, x, _] = (to_box * letter.matrix).as_coeffs();
                b.add_letter(
                    letter,
                    Was {
                        letter: Some(id),
                        part: 0,
                        parts: 1,
                        line: n,
                        place: 0,
                        x,
                        width: letter.advance * wide,
                        style,
                    },
                );
            } else if t.is_soft_hyphen(&line.letters, &next.letters) {
                b.chars.last_mut().expect("the hyphen").soft = true;
            } else if !t.is_unspaced(&line.letters, &next.letters) {
                b.add_was(" ", Was { letter: None, part: 0, parts: 1, line: n, place: 0, x: end, width: 0.0, style });
            }
        }
        b.usual_size = b.most_common_size();
        let mut gaps: Vec<f64> = lines.windows(2).map(|p| p[1].baseline - p[0].baseline).collect();
        gaps.sort_by(f64::total_cmp);
        b.line_gap = gaps.get(gaps.len() / 2).copied().unwrap_or(LINE_GAP * b.usual_size);
        b.space = b.usual_space(spacing);
        let copies = block.copies.clone();
        let letters = block.letters().chain(copies.iter().map(|c| c.1)).collect();
        let (frame, width, align, line_gap) = (b.frame, b.width, b.align, b.line_gap);
        b.from = Some(Origin { frame, width, align, line_gap, lines, letters, copies, marks: vec![] });
        let marks = marks::find(t, &mut b);
        b.from.as_mut().expect("it was just set").marks = marks;
        b
    }

    /// Makes marks a part of the style of each character.
    pub(crate) fn set_marks(&mut self, owned: Vec<Vec<usize>>) {
        for (i, marks) in owned.into_iter().enumerate().filter(|(_, marks)| !marks.is_empty()) {
            let style = Style { marks, ..self.styles[self.chars[i].style].clone() };
            let style = self.style_index(style);
            self.chars[i].style = style;
            self.chars[i].was.iter_mut().for_each(|was| was.style = style);
        }
    }

    fn add_letter(&mut self, letter: &Letter, was: Was) {
        let mut parts: Vec<&str> = letter.text.graphemes(true).collect();
        if parts.is_empty() {
            parts.push(UNREADABLE);
        }
        let width = was.width / parts.len() as f64;
        for (part, text) in parts.iter().enumerate() {
            let x = was.x + part as f64 * width;
            self.add_was(text, Was { part, parts: parts.len(), x, width, ..was });
        }
    }

    fn add_was(&mut self, text: &str, was: Was) {
        let before = self.chars.last().and_then(|c| c.was).filter(|w| w.line == was.line);
        let was = Was { place: before.map_or(0, |w| w.place + 1), ..was };
        self.chars.push(Char { text: text.to_owned(), style: was.style, was: Some(was), instead: None, soft: false });
    }

    /// The place of a style that looks the same, or a new one.
    fn add_style(&mut self, t: &PageText, style: Style) -> usize {
        let same_color = |a: &Color, b: &Color| match (a, b) {
            (Color::File { show: a, .. }, Color::File { show: b, .. }) => a == b || t.same_paint(*a, *b),
            _ => a == b,
        };
        let same =
            |s: &Style| s.has_same_shape(&style) && s.colors().zip(style.colors()).all(|(a, b)| same_color(&a, &b));
        self.styles.iter().position(same).unwrap_or_else(|| {
            self.styles.push(style);
            self.styles.len() - 1
        })
    }

    pub(crate) fn style_index(&mut self, style: Style) -> usize {
        let same = |s: &Style| s.has_same_shape(&style) && s.colors().eq(style.colors());
        self.styles.iter().position(same).unwrap_or_else(|| {
            self.styles.push(style);
            self.styles.len() - 1
        })
    }

    /// How wide the spaces between words usually are, in font sizes.
    fn usual_space(&self, spacing: f64) -> Option<f64> {
        let last = self.chars.last()?.was?.line;
        let mut spaces: Vec<(bool, f64)> = vec![];
        for three in self.chars.windows(3) {
            let [Some(a), Some(_), Some(b)] = [three[0].was, three[1].was, three[2].was] else { continue };
            if three[1].text == " " && three[0].text != " " && three[2].text != " " && a.line == b.line {
                let style = &self.styles[three[1].style];
                let room = (b.x - a.x - a.width) / (style.size * style.stretch) - 2.0 * spacing;
                if room < WIDEST_SPACE {
                    spaces.push((a.line == last, room.max(0.05)));
                }
            }
        }
        // In a stretched paragraph, only the last line shows how wide they are without that.
        if self.align == Align::Justify {
            if spaces.iter().any(|s| s.0) {
                spaces.retain(|s| s.0);
            } else {
                return spaces.into_iter().map(|s| s.1).reduce(f64::min);
            }
        }
        spaces.sort_by(|a, b| a.1.total_cmp(&b.1));
        spaces.get(spaces.len() / 2).map(|s| s.1)
    }

    /// Whether there's more in it than spaces.
    pub fn has_text(&self) -> bool {
        self.chars.iter().any(|c| !c.text.trim().is_empty())
    }

    /// What it says. Hyphens that only split a word at the end of a line are left out.
    pub fn text(&self) -> String {
        self.text_of(0..self.chars.len())
    }

    pub fn text_of(&self, range: Range<usize>) -> String {
        self.chars[range].iter().filter(|c| !c.soft).map(|c| c.text.as_str()).collect()
    }

    /// Replaces some characters and returns the place after the new ones. Without a style, they look like
    /// what they replace, or like what's in front of them.
    pub fn replace(&mut self, range: Range<usize>, text: &str, style: Option<Style>) -> usize {
        let range = range.start.min(self.chars.len())..range.end.min(self.chars.len());
        let style = match style {
            Some(style) => self.style_index(style),
            None => self.style_at(&range),
        };
        self.style = style;
        let text = clean(text);
        let mut new: Vec<Char> = text
            .graphemes(true)
            .map(|text| Char { text: text.to_owned(), style, was: None, instead: None, soft: false })
            .collect();
        let end = range.start + new.len();
        // Characters that stay the same keep their letters in the file.
        let same = |(old, new): &(&Char, &Char)| old.text == new.text && old.style == new.style && !old.soft;
        let front = self.chars[range.clone()].iter().zip(&new).take_while(same).count();
        let range = range.start + front..range.end;
        new.drain(..front);
        let back = self.chars[range.clone()].iter().rev().zip(new.iter().rev()).take_while(same).count();
        let range = range.start..range.end - back;
        new.truncate(new.len() - back);
        self.chars.splice(range, new);
        end
    }

    /// Changes the look of some characters.
    pub fn restyle(&mut self, range: Range<usize>, change: impl Fn(&mut Style)) {
        let mut changed: Vec<Option<usize>> = vec![None; self.styles.len()];
        for i in range {
            // A letter that can't be read can't be drawn in another way either.
            if self.chars[i].text == UNREADABLE {
                continue;
            }
            let old = self.chars[i].style;
            let new = changed[old].unwrap_or_else(|| {
                let mut style = self.styles[old].clone();
                change(&mut style);
                self.style_index(style)
            });
            changed[old] = Some(new);
            self.chars[i].style = new;
        }
        if self.chars.is_empty() {
            let mut style = self.styles[self.style].clone();
            change(&mut style);
            self.style = self.style_index(style);
        }
        self.adjust_size();
    }

    /// Sets the lines further apart if the letters are larger now.
    pub(crate) fn adjust_size(&mut self) {
        let size = self.most_common_size();
        self.line_gap *= size / self.usual_size;
        self.usual_size = size;
    }

    fn most_common_size(&self) -> f64 {
        let mut count: Vec<(f64, usize)> = vec![];
        for size in self.chars.iter().map(|c| self.styles[c.style].size) {
            match count.iter_mut().find(|(known, _)| (known - size).abs() <= 1e-3 * size) {
                Some((_, count)) => *count += 1,
                None => count.push((size, 1)),
            }
        }
        // The first one if there are several.
        let most = count.iter().rev().max_by_key(|(_, count)| *count);
        most.map_or(self.styles[self.style].size, |(size, _)| *size)
    }

    /// Holds the text at another side. The box stays where it is.
    pub fn set_align(&mut self, align: Align, m: &dyn Measure) {
        let bounds = layout(self, m).bounds;
        let held = match align {
            Align::Left | Align::Justify => bounds.x0,
            Align::Center => bounds.center().x,
            Align::Right => bounds.x1,
        };
        self.align = align;
        self.frame *= Affine::translate((held, 0.0));
        self.chars.iter_mut().filter_map(|c| c.was.as_mut()).for_each(|was| was.x -= held);
        if let Some(from) = &mut self.from {
            from.frame *= Affine::translate((held, 0.0));
            for line in &mut from.lines {
                line.left -= held;
                line.right -= held;
            }
        }
    }

    /// The font that writes a character.
    pub fn font(&self, i: usize) -> FontUse {
        let c = &self.chars[i];
        c.instead.unwrap_or(self.styles[c.style].font)
    }

    /// The font that text typed here gets.
    pub(crate) fn font_at(&self, range: &Range<usize>) -> FontUse {
        self.styles[self.style_at(range)].font
    }

    /// The style of what's being replaced, or of what's in front of it.
    fn style_at(&self, range: &Range<usize>) -> usize {
        let around = if range.is_empty() { range.start.saturating_sub(1) } else { range.start };
        self.chars.get(around).map_or(self.style, |c| c.style)
    }

    /// The letter in the file, if this character still looks like it.
    pub fn original(&self, i: usize) -> Option<&Was> {
        let was = self.chars.get(i)?.was.as_ref()?;
        // Joined letters have to be typed anew unless all of their parts are still there.
        let is_part = |part: usize| {
            let other = (i + part).checked_sub(was.part).and_then(|i| self.chars.get(i));
            let same = |w: &Was, c: &Char| {
                w.style == c.style && c.instead.is_none() && w.letter == was.letter && w.part == part
            };
            other.is_some_and(|c| c.was.as_ref().is_some_and(|w| same(w, c)))
        };
        (0..was.parts).all(is_part).then_some(was)
    }
}

impl Style {
    fn of(t: &PageText, block: &Block, id: usize, to_box: Affine, baseline: f64, spacing: f64) -> Self {
        let letter = &t.letters[id];
        let [wide, _, lean, tall, x, y] = (to_box * letter.matrix).as_coeffs();
        let color = Color::File { show: letter.show, seen: letter.color };
        let copies = block.copies.iter().filter(|copy| copy.0 == id).map(|&(_, below)| {
            let copy = &t.letters[below];
            let is_same = t.same_paint(copy.show, letter.show);
            LetterCopy {
                away: to_box * copy.origin() - Point::new(x, y),
                color: if is_same { color } else { Color::File { show: copy.show, seen: copy.color } },
            }
        });
        Self {
            font: FontUse::Pdf(letter.font),
            size: -tall,
            stretch: -wide / tall,
            slant: -lean / tall,
            rise: baseline - y,
            spacing: spacing * wide,
            color,
            copies: copies.collect(),
            marks: vec![],
        }
    }

    /// Makes the letters larger or smaller, and everything that goes with their size.
    pub fn set_size(&mut self, size: f64) {
        let times = size / self.size;
        self.size = size;
        self.rise *= times;
        self.spacing *= times;
        self.copies.iter_mut().for_each(|copy| copy.away *= times);
    }

    /// A shadow keeps its own colour, unless it had the same one.
    pub fn set_color(&mut self, color: Color) {
        let old = self.color;
        let is_same = |copy: Color| match (copy, old) {
            (Color::File { seen: Some(copy), .. }, Color::File { seen: Some(old), .. }) => copy == old,
            _ => copy == old,
        };
        self.copies.iter_mut().filter(|copy| is_same(copy.color)).for_each(|copy| copy.color = color);
        self.color = color;
    }

    /// Its own, and those of its copies.
    fn colors(&self) -> impl Iterator<Item = Color> + '_ {
        std::iter::once(self.color).chain(self.copies.iter().map(|copy| copy.color))
    }

    /// Everything but the colour is the same.
    fn has_same_shape(&self, other: &Self) -> bool {
        let near = |a: f64, b: f64, off: f64| (a - b).abs() <= off;
        let em = self.size;
        self.font == other.font
            && near(self.size, other.size, 1e-3 * em)
            && near(self.stretch, other.stretch, 1e-3)
            && near(self.slant, other.slant, 1e-3)
            && near(self.rise, other.rise, 0.01 * em)
            && near(self.spacing, other.spacing, 1e-3 * em)
            && self.copies.len() == other.copies.len()
            && self.copies.iter().zip(&other.copies).all(|(a, b)| (a.away - b.away).hypot() < 0.01 * em)
            && self.marks == other.marks
    }
}

impl PageText {
    /// Whether two pieces of text are painted in the same way.
    pub(crate) fn same_paint(&self, a: usize, b: usize) -> bool {
        let (a, b) = (&self.shows[a], &self.shows[b]);
        a.stream == b.stream && a.state.mode == b.state.mode && a.state.settings == b.state.settings
    }

    /// Whether the hyphen at the end of a line is only there because the word didn't fit.
    fn is_soft_hyphen(&self, line: &[usize], next: &[usize]) -> bool {
        let (line, next) = (self.read(line), self.read(next));
        let Some(start) = line.trim_end().strip_suffix(['-', '‐']) else { return false };
        let word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '‐');
        let start =
            &start[start.rfind(|c| !word(c)).map_or(0, |i| i + start[i..].chars().next().map_or(1, char::len_utf8))..];
        let end = next.trim_start();
        let end = &end[..end.find(|c| !word(c)).unwrap_or(end.len())];
        let is_plain = |part: &str| part.chars().count() > 1 && part.chars().all(char::is_alphabetic);
        // "well-known" may be written like that anyway.
        let mut all = String::new();
        for pair in self.letters.windows(2) {
            all += &pair[0].text;
            let below = (pair[0].matrix.inverse() * pair[1].origin()).y;
            all += if below.abs() > 0.5 { "\n" } else { "" };
        }
        is_plain(start)
            && is_plain(end)
            && end.starts_with(char::is_lowercase)
            && !all.contains(&format!("{start}-{end}"))
    }

    /// Whether a line follows another without a space between them: in Chinese and Japanese, and after a
    /// hyphen or slash inside a word.
    fn is_unspaced(&self, line: &[usize], next: &[usize]) -> bool {
        let (line, next) = (self.read(line), self.read(next));
        let mut end = line.trim_end().chars().rev();
        let (Some(last), Some(start)) = (end.next(), next.trim_start().chars().next()) else { return false };
        let joins = matches!(last, '-' | '‐' | '–' | '—' | '/') && end.next().is_some_and(char::is_alphanumeric);
        is_wide(last) && is_wide(start) || joins && start.is_alphanumeric()
    }

    /// How far apart the letters of a box are set beyond their usual distance, in font sizes.
    fn letter_spacing(&self, block: &Block) -> f64 {
        let mut all: Vec<f64> = block.lines.iter().map(|l| self.line_spacing(&l.letters)).collect();
        all.sort_by(f64::total_cmp);
        Some(all[all.len() / 2]).filter(|s| *s > 0.02).unwrap_or(0.0)
    }
}

/// Chinese and Japanese characters. There are no spaces between their words.
pub(crate) fn is_wide(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}' | '\u{20000}'..='\u{3FFFF}')
}

/// Typed or pasted text, with accents joined to their letters and only simple spaces and line breaks.
pub(crate) fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let simple = |c: char| match c {
        '\n' | '\r' | '\u{B}' | '\u{C}' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some('\n'),
        c if c.is_whitespace() => Some(' '),
        '\u{AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}' => None,
        // These say which way text runs.
        '\u{61C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => None,
        c => Some(c).filter(|c| !c.is_control()),
    };
    text.nfc().filter_map(simple).collect()
}
