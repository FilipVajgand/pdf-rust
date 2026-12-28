//! Every letter on a page: what it says, where it is, and which bytes draw it.

mod listen;
mod paths;
mod walk;

use crate::{
    Source,
    content::{Op, Operand},
    draw::guarded,
    fonts::pdf::PdfFont,
};
use hayro::vello_cpu::kurbo::{Affine, Point, Rect, Vec2};
use lopdf::ObjectId;
use std::{ops::Range, sync::Arc};
pub(crate) use walk::{codes, is_simple};

/// The text of one page, and the lines and boxes around it.
#[derive(Default)]
pub struct PageText {
    pub streams: Vec<Stream>,
    pub shows: Vec<Show>,
    /// In the order they're drawn.
    pub letters: Vec<Letter>,
    pub shapes: Vec<Shape>,
    pub notes: Vec<Note>,
    pub fonts: Vec<PdfFont>,
    /// The part of the page that's shown.
    pub area: Rect,
    /// The drawing engine puts every letter in the same place. If it doesn't, no letter is editable.
    pub agrees: bool,
    /// Areas and pictures that may hide what's below them. Each comes with the number of `shows` that are
    /// drawn before it.
    pub(crate) painted: Vec<(usize, Rect)>,
    /// What notes and form fields paint. They're all above the page.
    pub(crate) above: Vec<Above>,
}

/// Something that a note or form field paints.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Above {
    /// Its place in [`PageText::streams`].
    pub note: usize,
    pub area: Rect,
    pub paint: Paint,
}

/// What it does to the things below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Paint {
    Hides,
    /// It only colours them, like a marker.
    Tints,
    /// Letters and lines are too thin to hide much.
    Thin,
}

/// A list of instructions: the page's own, or those of a drawing it uses.
pub struct Stream {
    pub kind: StreamKind,
    pub bytes: Arc<[u8]>,
    pub ops: Arc<[Op]>,
    /// What applies before the first instruction.
    pub start: State,
    /// The instructions in the stream around it that set the colour and so on.
    pub(crate) around: Arc<Vec<Setting>>,
    /// The names it has for fonts, with their places in [`PageText::fonts`].
    pub(crate) fonts: Vec<(Vec<u8>, usize)>,
    /// How many of its instructions are drawn. A broken one ends the drawing.
    pub(crate) followed: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    Page,
    /// A drawing used by instruction `op` of stream `parent`.
    Form {
        parent: usize,
        op: usize,
        id: ObjectId,
    },
    /// What a form field or note shows: drawing `id`. `index` counts the page's notes.
    Annotation {
        index: usize,
        id: ObjectId,
    },
}

/// One instruction that writes text.
pub struct Show {
    pub stream: usize,
    pub op: usize,
    /// What applies to its first letter.
    pub state: State,
    /// The text position after its last letter.
    pub after: Affine,
    pub letters: Range<usize>,
    /// It's in a layer that can be switched off.
    layered: bool,
}

#[derive(Clone, Debug)]
pub struct Letter {
    /// What it says. A joined "fi" is one letter with two characters. Empty if the font doesn't say.
    pub text: String,
    pub place: Place,
    /// Index of the instruction that writes it, in [`PageText::shows`].
    pub show: usize,
    pub font: usize,
    /// From the letter's own space to the page. One unit is the font size, and y points up.
    pub matrix: Affine,
    /// Its width.
    pub advance: f64,
    /// How far the next letter is: the width plus any extra spacing.
    pub step: f64,
    /// Red, green, blue and how solid it is. `None` for patterns and letters that aren't drawn.
    pub color: Option<[u8; 4]>,
    pub visible: bool,
    /// It can be removed or put somewhere else, even if nobody can read it.
    pub movable: bool,
    /// It's also a letter people can type.
    pub editable: bool,
}

/// Where a letter's bytes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub stream: usize,
    pub op: usize,
    /// Which entry of a `TJ` list. 0 for the other instructions.
    pub item: usize,
    /// Its first byte in that string.
    pub start: usize,
    pub len: usize,
}

/// Everything that decides where the next letter goes and how it looks.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// From the stream's own space to the page.
    pub ctm: Affine,
    /// Where the next letter goes.
    pub text: Affine,
    /// Where the current line started.
    pub line: Affine,
    pub font: Option<usize>,
    pub size: f64,
    /// 1 is the font's normal width.
    pub scale: f64,
    pub char_space: f64,
    pub word_space: f64,
    pub leading: f64,
    pub rise: f64,
    pub mode: u8,
    pub line_width: f64,
    pub clip: Option<Clip>,
    /// The instructions in this stream that set the colour, line style and so on.
    pub settings: Arc<Vec<Setting>>,
}

/// Nothing is drawn outside of this.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub bounds: Rect,
    /// The area is exactly this box, not some shape inside it.
    pub exact: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub kind: SettingKind,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingKind {
    FillSpace,
    Fill,
    StrokeSpace,
    Stroke,
    LineWidth,
    LineCap,
    LineJoin,
    MiterLimit,
    Dash,
    /// A set of settings stored under a name, such as how see-through things are.
    Named(Vec<u8>),
}

/// A straight line or a box.
#[derive(Clone, Debug)]
pub struct Shape {
    pub kind: ShapeKind,
    pub stream: usize,
    /// The instructions that describe it, without the one that paints it.
    pub ops: Range<usize>,
    /// On the page, going round.
    pub corners: [Point; 4],
    /// Everything that's painted together with it. The next instruction does that.
    pub(crate) outline: Range<usize>,
    /// What applied when it was painted.
    pub(crate) state: Arc<State>,
    /// How many of [`PageText::shows`] are drawn before it.
    pub(crate) after: usize,
    /// Taking its instructions away changes nothing else.
    pub(crate) alone: bool,
}

/// A link, or a highlight or line that another program put on top of the text.
#[derive(Clone, Debug)]
pub struct Note {
    /// Its number among all the page's notes and form fields.
    pub index: usize,
    /// It only leads somewhere, and has no look that would have to fit.
    pub is_link: bool,
    /// What it covers, each as four corners in any order.
    pub areas: Vec<[Point; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    Fill,
    Line,
    /// The outline of a box.
    Frame,
}

impl Source {
    /// The text of a page. It's worked out once and then remembered.
    pub fn page_text(&self, index: usize) -> Arc<PageText> {
        self.texts[index].get_or_init(|| Arc::new(self.read_text(index))).clone()
    }

    fn read_text(&self, index: usize) -> PageText {
        let page = &self.pdf.pages()[index];
        guarded(|| {
            let walk::Walk { mut text, glyphs, .. } = walk::walk(page);
            listen::compare(&mut text, &glyphs, page);
            text
        })
        .unwrap_or_default()
    }
}

impl PageText {
    /// The code of a letter, as it's in the file.
    pub(crate) fn code_of(&self, letter: &Letter) -> &[u8] {
        let Place { stream, op, item, start, len } = letter.place;
        let written = match self.streams[stream].ops[op].operands.last() {
            Some(Operand::Array(items)) => items.get(item),
            one => one,
        };
        if let Some(Operand::Str(bytes)) = written { &bytes[start..start + len] } else { &[] }
    }

    /// The note that a stream is a part of, by its place in `streams`.
    pub(crate) fn note_of(&self, mut stream: usize) -> Option<usize> {
        loop {
            stream = match self.streams[stream].kind {
                StreamKind::Page => return None,
                StreamKind::Annotation { .. } => return Some(stream),
                StreamKind::Form { parent, .. } => parent,
            }
        }
    }

    /// What applied to the first letter of the instruction that wrote this one.
    pub fn state_of(&self, letter: &Letter) -> &State {
        &self.shows[letter.show].state
    }
}

impl Letter {
    /// Where it starts on the page, on its baseline.
    pub fn origin(&self) -> Point {
        self.matrix * Point::ORIGIN
    }

    /// Where most of its ink is, on the page.
    pub(crate) fn middle(&self) -> Point {
        self.matrix * Point::new(self.advance / 2.0, 0.25)
    }

    /// Roughly the area it covers, in its own space.
    pub fn area(&self) -> Rect {
        Rect::new(0.0, -0.2, self.advance.max(0.05), 0.75)
    }

    /// The same on the page.
    pub(crate) fn on_page(&self) -> Rect {
        around(&corners(self.area(), self.matrix))
    }

    /// Whether something in this area of the page covers its middle, where the ink is.
    pub(crate) fn is_below(&self, area: Rect) -> bool {
        let middle = Rect::new(0.2 * self.advance, 0.1, 0.8 * self.advance, 0.4);
        let middle = around(&corners(middle, self.matrix));
        area.x0 <= middle.x0 && area.y0 <= middle.y0 && area.x1 >= middle.x1 && area.y1 >= middle.y1
    }
}

impl Shape {
    pub fn bounds(&self) -> Rect {
        around(&self.corners)
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            ctm: Affine::IDENTITY,
            text: Affine::IDENTITY,
            line: Affine::IDENTITY,
            font: None,
            size: 1.0,
            scale: 1.0,
            char_space: 0.0,
            word_space: 0.0,
            leading: 0.0,
            rise: 0.0,
            mode: 0,
            line_width: 1.0,
            clip: None,
            settings: Arc::default(),
        }
    }
}

impl State {
    /// Where the next letter goes, as [`Letter::matrix`].
    pub fn letter_matrix(&self) -> Affine {
        self.ctm * self.text * Affine::new([self.size * self.scale, 0.0, 0.0, self.size, 0.0, self.rise])
    }

    /// Moves on by a letter's width, in font sizes, and some extra spacing, in points.
    fn step(&mut self, width: Vec2, extra: f64, vertical: bool) {
        let by = if vertical {
            Vec2::new(0.0, width.y * self.size + extra)
        } else {
            Vec2::new((width.x * self.size + extra) * self.scale, 0.0)
        };
        self.text *= Affine::translate(by);
    }

    fn next_line(&mut self, x: f64, y: f64) {
        self.line *= Affine::translate((x, y));
        self.text = self.line;
    }

    fn set(&mut self, kind: SettingKind, bytes: &[u8]) {
        let settings = Arc::make_mut(&mut self.settings);
        settings.retain(|s| match kind {
            SettingKind::FillSpace => !matches!(s.kind, SettingKind::FillSpace | SettingKind::Fill),
            SettingKind::StrokeSpace => !matches!(s.kind, SettingKind::StrokeSpace | SettingKind::Stroke),
            _ => s.kind != kind,
        });
        settings.push(Setting { kind, bytes: bytes.to_vec() });
    }

    /// Only what's also inside `area` is drawn from now on.
    fn cut(&mut self, area: Clip) {
        self.clip = Some(match self.clip {
            Some(old) => Clip { bounds: old.bounds.intersect(area.bounds), exact: old.exact && area.exact },
            None => area,
        });
    }
}

/// The smallest box around some points.
pub(crate) fn around(points: &[Point]) -> Rect {
    let first = points.first().copied().unwrap_or_default();
    points.iter().fold(Rect::from_points(first, first), |r, &p| r.union_pt(p))
}

/// The box takes this form on the page: its corners, going round.
pub(crate) fn corners(r: Rect, to_page: Affine) -> [Point; 4] {
    [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|p| to_page * Point::from(p))
}

/// The corners lie on a box that isn't slanted.
fn is_upright(c: &[Point; 4]) -> bool {
    let same = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let edges =
        |c: [Point; 4]| same(c[0].y, c[1].y) && same(c[1].x, c[2].x) && same(c[2].y, c[3].y) && same(c[3].x, c[0].x);
    edges(*c) || edges([c[1], c[2], c[3], c[0]])
}
