//! Compares my list of letters with what the drawing engine really draws.

use super::{Above, Letter, PageText, Paint as Effect, Show, StreamKind, around, corners, is_upright, walk::Glyph};
use crate::{blocks::is_blank, draw::interpreter_settings};
use hayro::{
    hayro_interpret::{
        BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
        InterpreterSettings, Paint, RenderContent, SoftMask, font::GlyphRun, interpret_page,
    },
    hayro_syntax::page::Page,
    vello_cpu::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape},
};

/// How far two positions may be apart, in points.
const CLOSE: f64 = 0.01;

/// Marks what's visible, adds colours, and allows editing only if all positions are the same.
pub(super) fn compare(text: &mut PageText, glyphs: &[Glyph], page: &Page<'_>) {
    let mut heard = Listener::default();
    let area = page.intersected_crop_box();
    let area = Rect::new(area.x0, area.y0, area.x1, area.y1);
    text.area = area;
    let cache = InterpreterCache::new();
    let hear = |render_content, heard: &mut Listener| {
        let settings = InterpreterSettings { render_content, ..interpreter_settings() };
        let mut context = Context::new(Affine::IDENTITY, area, &cache, page.xref(), settings);
        interpret_page(page, &mut context, heard);
    };
    hear(RenderContent::PAGE, &mut heard);
    (heard.clips, heard.groups, heard.is_page_over) = (vec![], vec![], true);
    hear(RenderContent::ANNOTATIONS, &mut heard);

    text.agrees = matches(text, glyphs, &heard, area);
    for letter in &mut text.letters {
        letter.movable &= letter.visible && text.agrees;
        letter.editable &= letter.movable;
    }
    text.above = above(text, &heard);
}

/// What the page's notes paint, for each of them.
fn above(text: &PageText, heard: &Listener) -> Vec<Above> {
    let mut above = vec![];
    let mut heard = heard.notes.iter();
    for (note, stream) in text.streams.iter().enumerate() {
        let (StreamKind::Annotation { .. }, Some(clip)) = (stream.kind, stream.start.clip) else { continue };
        // Those in a hidden layer aren't drawn.
        let mut rest = heard.clone();
        if let Some((_, painted)) = rest.find(|(area, _)| is_same(*area, clip.bounds)) {
            above.extend(painted.iter().map(|&(area, paint)| Above { note, area, paint }));
            heard = rest;
        }
    }
    for letter in text.letters.iter().filter(|letter| letter.visible && !is_blank(letter)) {
        if let Some(note) = text.note_of(letter.place.stream) {
            above.push(Above { note, area: letter.on_page(), paint: Effect::Thin });
        }
    }
    above
}

fn is_same(a: Rect, b: Rect) -> bool {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].iter().all(|off| off.abs() < 0.1)
}

fn matches(text: &mut PageText, glyphs: &[Glyph], heard: &Listener, page: Rect) -> bool {
    let mut next = 0;
    // For each number of runs, how many instructions wrote them.
    let mut written = vec![0];
    for (index, Show { state, letters, layered, .. }) in text.shows.iter().enumerate() {
        // At this point, "visible" means that the engine should say something about it.
        let expected: Vec<usize> = letters.clone().filter(|&i| text.letters[i].visible).collect();
        let Some(&first) = expected.first() else { continue };
        // Text with an outline is drawn twice: filled, then outlined.
        let times = if matches!(state.mode, 2 | 6) && !glyphs[first].drawn { 2 } else { 1 };
        let same = heard.runs.get(next).is_some_and(|run| run.is(&expected, glyphs));
        if !same {
            if !layered {
                return false;
            }
            // It's in a layer, and that layer is switched off.
            expected.iter().for_each(|&i| text.letters[i].visible = false);
            continue;
        }
        let run = &heard.runs[next];
        next += times;
        written.resize(next + 1, index + 1);
        let covers = &heard.covers[heard.covers.partition_point(|c| c.after < next)..];
        for i in expected {
            let letter = &mut text.letters[i];
            let seen = letter.on_page();
            let inside = |area: Rect| overlap(seen, area);
            letter.visible = !matches!(state.mode, 3 | 7)
                && letter.matrix.is_finite()
                && inside(page)
                && state.clip.is_none_or(|c| inside(c.bounds))
                && !covers.iter().any(|c| c.hides(letter));
            letter.color = run.color;
        }
    }
    let painted = heard.painted.iter().filter_map(|&(runs, area)| Some((*written.get(runs)?, area)));
    text.painted = painted.collect();
    next == heard.runs.len()
}

fn overlap(a: Rect, b: Rect) -> bool {
    let both = a.intersect(b);
    both.width() > 0.0 && both.height() > 0.0
}

#[derive(Default)]
struct Listener {
    runs: Vec<Run>,
    covers: Vec<Cover>,
    /// Everything that's painted besides letters and thin lines, with the number of runs before it.
    painted: Vec<(usize, Rect)>,
    /// The box everything is currently cut to. `None` if it's another shape.
    clips: Vec<Option<Rect>>,
    /// For each group being drawn, whether it's solid, and what it does to the things below.
    groups: Vec<(bool, Effect)>,
    /// Now it's drawing the notes.
    is_page_over: bool,
    /// The area of each note, and what it paints there.
    notes: Vec<(Rect, Vec<(Rect, Effect)>)>,
}

/// The letters of one instruction.
struct Run {
    glyphs: Vec<(u32, Affine)>,
    color: Option<[u8; 4]>,
}

/// A solid box or picture that hides what was drawn before it.
struct Cover {
    /// How many runs came before.
    after: usize,
    area: Rect,
}

impl Run {
    fn is(&self, letters: &[usize], glyphs: &[Glyph]) -> bool {
        self.glyphs.len() == letters.len()
            && self
                .glyphs
                .iter()
                .zip(letters)
                .all(|((code, transform), &i)| *code == glyphs[i].code && same_place(*transform, glyphs[i].transform))
    }
}

fn same_place(a: Affine, b: Affine) -> bool {
    let near = |a: f64, b: f64, off: f64| (a - b).abs() <= off || !(a.is_finite() || b.is_finite());
    let (a, b) = (a.as_coeffs(), b.as_coeffs());
    // Far from the origin, the engine's smaller numbers round a bit more.
    let far = a[4].abs().max(a[5].abs()) * 1e-6;
    (0..4).all(|i| near(a[i], b[i], CLOSE / 1000.0 + a[i].abs() * 1e-5))
        && (4..6).all(|i| near(a[i], b[i], CLOSE + far))
}

impl Cover {
    /// It covers the middle of the letter, where the ink is.
    fn hides(&self, letter: &Letter) -> bool {
        let middle = Rect::new(0.2 * letter.advance, 0.1, 0.8 * letter.advance, 0.4);
        let middle = around(&corners(middle, letter.matrix));
        self.area.x0 <= middle.x0 && self.area.y0 <= middle.y0 && self.area.x1 >= middle.x1 && self.area.y1 >= middle.y1
    }
}

impl Listener {
    /// Remembers what a note paints.
    fn note(&mut self, area: Rect, to_page: Affine, effect: Effect) {
        let Some((all, painted)) = self.notes.last_mut() else { return };
        let area = around(&corners(area, to_page)).intersect(self.clips.last().copied().flatten().unwrap_or(*all));
        if area.width() > 0.0 && area.height() > 0.0 {
            let is_thin = area.width().min(area.height()) <= 1.0;
            let tints = self.groups.iter().any(|group| group.1 == Effect::Tints);
            let effect = match effect {
                _ if is_thin => Effect::Thin,
                Effect::Hides if tints => Effect::Tints,
                effect => effect,
            };
            painted.push((area, effect));
        }
    }

    fn paint(&mut self, area: Rect, to_page: Affine) {
        let area = around(&corners(area, to_page));
        let area = self.clips.last().copied().flatten().map_or(area, |clip| area.intersect(clip));
        if area.width() > 1.0 && area.height() > 1.0 {
            self.painted.push((self.runs.len(), area));
        }
    }

    fn cover(&mut self, area: Rect, to_page: Affine, solid: bool) {
        let edges = corners(area, to_page);
        let clip = self.clips.last().copied().unwrap_or(Some(Rect::new(-1e9, -1e9, 1e9, 1e9)));
        if let Some(clip) = clip.filter(|_| solid && self.groups.iter().all(|g| g.0) && is_upright(&edges)) {
            let area = around(&edges).intersect(clip);
            if area.width() > 1.0 && area.height() > 1.0 {
                self.covers.push(Cover { after: self.runs.len(), area });
            }
        }
    }
}

impl<'a> Device<'a> for Listener {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        let glyphs = run.glyphs().iter().map(|g| (g.char_code(), props.transform * g.transform())).collect();
        self.runs.push(Run { glyphs, color: color(&props.paint) });
    }

    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let is_seen = self.is_page_over && color(&props.paint).is_none_or(|c| c[3] > 0);
        if let DrawMode::Stroke(stroke) = mode {
            // A frame doesn't hide what's inside it, so each of its lines counts for itself.
            let by = f64::from(stroke.line_width) / 2.0;
            for line in path.segments().filter(|_| is_seen) {
                self.note(line.bounding_box().inflate(by, by), props.transform, Effect::Thin);
            }
        } else {
            self.paint(path.control_box(), props.transform);
            if is_seen {
                self.note(path.control_box(), props.transform, effect(props.blend_mode));
            }
        }
        let solid = props.soft_mask.is_none()
            && props.blend_mode == BlendMode::Normal
            && color(&props.paint).is_some_and(|c| c[3] == 255);
        if let (DrawMode::Fill(_), true, Some(area)) = (mode, solid, as_box(path)) {
            self.cover(area, props.transform, true);
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let area = Rect::new(0.0, 0.0, image.width() as f64, image.height() as f64);
        self.note(area, props.transform, effect(props.blend_mode));
        if let Image::Raster(raster) = &image {
            let dict = raster.stream().dict();
            let see_through =
                dict.contains_key("SMask") || dict.contains_key("Mask") || dict.contains_key("SMaskInData");
            let solid = !see_through && props.soft_mask.is_none() && props.blend_mode == BlendMode::Normal;
            self.paint(area, props.transform);
            self.cover(area, props.transform, solid);
        }
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        if self.is_page_over && self.clips.is_empty() {
            // Every note starts with its own area.
            self.notes.push((clip.path.bounding_box(), vec![]));
        }
        let last = self.clips.last().copied().unwrap_or(Some(Rect::new(-1e9, -1e9, 1e9, 1e9)));
        self.clips.push(last.zip(as_box(&clip.path)).map(|(a, b)| a.intersect(b)));
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn push_transparency_group(
        &mut self,
        opacity: f32,
        mask: Option<SoftMask<'a>>,
        blend: BlendMode,
        _: bool,
        _: bool,
    ) {
        self.groups.push((opacity >= 1.0 && mask.is_none() && blend == BlendMode::Normal, effect(blend)));
    }

    fn pop_transparency_group(&mut self) {
        self.groups.pop();
    }
}

/// These let dark letters through, however solid the colour is.
fn effect(blend: BlendMode) -> Effect {
    if matches!(blend, BlendMode::Multiply | BlendMode::Darken) { Effect::Tints } else { Effect::Hides }
}

fn color(paint: &Paint<'_>) -> Option<[u8; 4]> {
    if let Paint::Color(color) = paint { Some(color.to_rgba().to_rgba8()) } else { None }
}

/// The box a path describes, if it's one.
fn as_box(path: &BezPath) -> Option<Rect> {
    let mut points: Vec<Point> = vec![];
    for (i, element) in path.elements().iter().enumerate() {
        match element {
            PathEl::MoveTo(p) if i == 0 => points.push(*p),
            PathEl::LineTo(p) if points.len() < 5 => points.push(*p),
            PathEl::ClosePath => {}
            _ => return None,
        }
    }
    if points.len() == 5 && (points[4] - points[0]).hypot() < 1e-3 {
        points.pop();
    }
    let points: [Point; 4] = points.try_into().ok()?;
    is_upright(&points).then(|| around(&points))
}
