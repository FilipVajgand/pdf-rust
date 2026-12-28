//! The text boxes of a page, the way they are now.

use crate::{Edit, Layout, Page, PageFonts, TextBox, blocks::is_blank, layout};
use hayro::vello_cpu::kurbo::{Affine, Point, Rect};
use std::{collections::HashSet, sync::Arc};

/// How far letters surely reach above and below their line, in font sizes.
const ABOVE: f64 = 0.7;
const BELOW: f64 = 0.1;

/// A text box on a page.
#[derive(Clone, Debug)]
pub struct PageBox {
    /// Its place in the page's edits, if it was changed or added.
    pub slot: Option<usize>,
    pub text: Arc<TextBox>,
    /// Its outline, in its own space.
    pub bounds: Rect,
    pub(crate) arranged: Arc<Layout>,
    /// What its letters cover, line by line.
    covers: Vec<Rect>,
}

impl PageBox {
    fn new(slot: Option<usize>, text: TextBox, fonts: &PageFonts) -> Self {
        let arranged = layout(&text, fonts);
        let covers = covered(&text, &arranged, |_| true);
        Self { slot, text: Arc::new(text), bounds: arranged.bounds, arranged: Arc::new(arranged), covers }
    }
}

fn letters(b: &TextBox) -> &[usize] {
    b.from.as_ref().map_or(&[], |from| &from.letters)
}

impl Page {
    /// The boxes as they are in the file.
    fn originals(&self) -> &[PageBox] {
        self.source.boxes[self.index].get_or_init(|| {
            let fonts = PageFonts::new(&self.source, self.index);
            let t = fonts.text();
            t.blocks().iter().map(|block| PageBox::new(None, TextBox::from_block(t, block), &fonts)).collect()
        })
    }

    /// Whether its text has been read. That happens only once, but for some damaged files it never ends.
    pub fn is_read(&self) -> bool {
        self.source.boxes[self.index].get().is_some()
    }

    /// What a box was in the file.
    pub fn original_box(&self, b: &TextBox) -> Option<Arc<TextBox>> {
        let mut originals = self.originals().iter().filter(|_| b.from.is_some());
        originals.find(|original| letters(&original.text) == letters(b)).map(|original| original.text.clone())
    }

    /// All text boxes with something in them. The changed ones come last, because they're on top.
    pub fn boxes(&self) -> Vec<PageBox> {
        let fonts = PageFonts::new(&self.source, self.index);

        let edits = self.edits().iter().enumerate().filter_map(|(slot, edit)| match &**edit {
            Edit::Text(b) => Some((slot, b)),
            Edit::Item(_) => None,
        });
        let changed: HashSet<usize> = edits.clone().flat_map(|(_, b)| letters(b)).copied().collect();
        let is_same = |b: &&PageBox| letters(&b.text).iter().all(|id| !changed.contains(id));
        let edits = edits.filter(|(_, b)| b.has_text());
        let edits = edits.map(|(slot, b)| PageBox::new(Some(slot), b.clone(), &fonts));
        self.originals().iter().filter(is_same).cloned().chain(edits).collect()
    }

    /// Whether there's something to see on this page but no letters, as on a scan. Invisible text that was
    /// recognised on one doesn't count.
    pub fn is_picture(&self) -> bool {
        let t = self.source.page_text(self.index);
        !t.painted.is_empty() && t.letters.iter().all(|l| !l.visible || is_blank(l))
    }

    /// Whether the letter at a position is one that can't be changed.
    pub fn has_fixed_text_at(&self, at: Point) -> bool {
        let t = self.source.page_text(self.index);
        let is_hit = |&id: &usize| {
            let l = &t.letters[id];
            l.visible && !l.editable && !is_blank(l) && l.area().contains(l.matrix.inverse() * at)
        };
        let was_changed = |id: usize| {
            self.edits().iter().any(|edit| match &**edit {
                Edit::Text(b) => letters(b).contains(&id),
                Edit::Item(_) => false,
            })
        };
        (0..t.letters.len()).filter(is_hit).any(|id| !was_changed(id))
    }

    /// Whether letters of a box that are new, or somewhere else now, are over other text or off the page.
    pub fn is_in_the_way(&self, b: &TextBox, arranged: &Layout, others: &[PageBox]) -> bool {
        let mine = covered(b, arranged, |at| !at.kept);
        let page = self.original().intersected_crop_box();
        let page = Rect::new(page.x0, page.y0, page.x1, page.y1).inflate(0.01, 0.01);
        let is_off = |area: &Rect| corners(*area, b.frame).iter().any(|p| !page.contains(*p));
        mine.iter().any(is_off)
            || others.iter().any(|other| {
                let between = b.frame.inverse() * other.text.frame;
                other.covers.iter().any(|theirs| mine.iter().any(|mine| overlap(*mine, *theirs, between)))
            })
    }
}

/// The areas of the letters for which `f` is true, without the space above small ones.
fn covered(b: &TextBox, arranged: &Layout, f: impl Fn(&crate::At) -> bool) -> Vec<Rect> {
    let mut areas: Vec<Rect> = vec![];
    for line in &arranged.lines {
        let mut open = false;
        for (i, at) in line.chars.clone().zip(&line.at) {
            let is_space = b.chars[i].text.trim().is_empty();
            if !at.shown || !f(at) {
                open = false;
            } else if !is_space {
                let style = &b.styles[b.chars[i].style];
                let (em, y) = (style.size, line.baseline - style.rise);
                let area = Rect::new(at.x, y - ABOVE * em, at.x + at.width, y + BELOW * em);
                match areas.last_mut().filter(|_| open) {
                    Some(last) => *last = last.union(area),
                    None => areas.push(area),
                }
                open = true;
            }
        }
    }
    areas
}

fn corners(r: Rect, to: Affine) -> [Point; 4] {
    [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|p| to * Point::from(p))
}

/// Whether an area covers part of another one that may be turned.
fn overlap(mine: Rect, theirs: Rect, turned: Affine) -> bool {
    /// Letters that only touch don't matter.
    const TOUCH: f64 = 0.5;
    // Two areas are apart if a line parallel to one of their sides fits between them.
    let apart = |a: Rect, b: Rect, to_a: Affine| {
        let b = corners(b, to_a);
        let (xs, ys) = (b.map(|p| p.x), b.map(|p| p.y));
        let low = |v: [f64; 4]| v.into_iter().fold(f64::MAX, f64::min) + TOUCH;
        let high = |v: [f64; 4]| v.into_iter().fold(f64::MIN, f64::max) - TOUCH;
        low(xs) >= a.x1 || high(xs) <= a.x0 || low(ys) >= a.y1 || high(ys) <= a.y0
    };
    !apart(mine, theirs, turned) && !apart(theirs, mine, turned.inverse())
}
