//! Highlighting: what a drag over text covers, and that the text below it can still be read.

mod common;

use common::{
    Dice, PdfBuilder,
    editing::{Open, change, check, find, page},
    for_each_real_file, open, pixel, text_page,
};
use pdf_core::{
    Bitmap, Document, Edit, Item, MarkKind, Page, PageBox, Source, draw,
    kurbo::{Point, Rect, Vec2},
    letters_between, to_bytes, word_at,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const YELLOW: [u8; 3] = [255, 235, 60];

fn boxes(o: &Open) -> Vec<PageBox> {
    o.d.pages[0].boxes()
}

/// Around these words, from the top of tall letters to the bottom of long ones.
fn around(o: &Open, words: &str, size: f64) -> Rect {
    let (x0, x1, y) = find(o.f.text(), words);
    Rect::new(x0, y - 0.25 * size, x1, y + 0.8 * size)
}

fn upright(areas: Vec<[Point; 4]>) -> Vec<Rect> {
    areas.iter().map(|a| a[1..].iter().fold(Rect::from_points(a[0], a[2]), |r, p| r.union_pt(*p))).collect()
}

#[track_caller]
fn assert_areas(found: Option<Vec<[Point; 4]>>, wanted: &[Rect]) {
    let found = upright(found.expect("there's text"));
    let same =
        |a: &Rect, b: &Rect| [a.x0 - b.x0, a.x1 - b.x1, a.y0 - b.y0, a.y1 - b.y1].iter().all(|off| off.abs() < 0.01);
    let all = found.len() == wanted.len() && found.iter().zip(wanted).all(|(a, b)| same(a, b));
    assert!(all, "{found:.2?} instead of {wanted:.2?}");
}

/// Just inside of the first letter of some words, or of the last.
fn first(o: &Open, words: &str) -> Point {
    let (x0, _, y) = find(o.f.text(), words);
    Point::new(x0 + 1., y + 3.)
}

fn last(o: &Open, words: &str) -> Point {
    let (_, x1, y) = find(o.f.text(), words);
    Point::new(x1 - 1., y + 3.)
}

#[test]
fn the_letters_between_two_places() {
    let o = page("BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET");
    let (all, date) = (around(&o, "Signed on 1 December in Paris", 12.), around(&o, "1 December", 12.));
    let (from, to) = (first(&o, "1 December"), last(&o, "1 December"));
    assert_areas(letters_between(&boxes(&o), from, to), &[date]);
    assert_areas(letters_between(&boxes(&o), to, from), &[date]);
    // The space after it doesn't count.
    assert_areas(letters_between(&boxes(&o), from, to + Vec2::new(3.5, 0.)), &[date]);
    // The letters below the pointer count, no matter on which half of them it is.
    let (_, x1, _) = find(o.f.text(), "1");
    assert_areas(letters_between(&boxes(&o), Point::new(x1 - 0.5, 101.), to - Vec2::new(2.5, 0.)), &[date]);
    // A bit beside the line is fine, too. How far above or below the drag ends doesn't matter.
    let (start, end) = (Point::new(all.x0 - 8., 103.), Point::new(all.x1 + 30., 60.));
    assert_areas(letters_between(&boxes(&o), start, end), &[all]);
    assert_areas(letters_between(&boxes(&o), from, from), &[around(&o, "1", 12.)]);
    // Between two words, there's nothing to mark.
    let space = Point::new(x1 + 1.5, 103.);
    assert_areas(letters_between(&boxes(&o), space, space), &[]);
}

#[test]
fn far_from_text_theres_none() {
    let o = page("BT /F1 12 Tf 50 100 Td (Signed on 1 December) Tj ET");
    let to = last(&o, "December");
    for from in [Point::new(30., 103.), Point::new(60., 75.), Point::new(60., 130.)] {
        assert_eq!(letters_between(&boxes(&o), from, to), None);
    }
    assert_eq!(letters_between(&[], to, to), None);
}

const LINES: &str = "BT /F1 12 Tf 15 TL 50 150 Td (The quick brown fox jumps over the lazy) Tj T* (dog and then \
    it runs into the deep forest) Tj T* (where nobody has ever seen it again) Tj ET";

#[test]
fn several_lines() {
    let o = page(LINES);
    assert_eq!(boxes(&o).len(), 1);
    let (from, to) = (first(&o, "fox"), last(&o, "nobody"));
    let wanted = [
        around(&o, "fox jumps over the lazy", 12.),
        around(&o, "dog and then it runs into the deep forest", 12.),
        around(&o, "where nobody", 12.),
    ];
    assert_areas(letters_between(&boxes(&o), from, to), &wanted);
    assert_areas(letters_between(&boxes(&o), to, from), &wanted);
}

#[test]
fn small_letters_beside_large_ones() {
    let o = page("BT /F1 24 Tf 50 100 Td (Gate) Tj /F1 10 Tf ( closes at noon) Tj ET");
    let areas = letters_between(&boxes(&o), first(&o, "closes"), last(&o, "noon"));
    assert_areas(areas, &[around(&o, "closes at noon", 10.)]);
}

#[test]
fn several_boxes() {
    // A heading, a line, and a table with two rows.
    let at = |x: i32, y: i32, size: i32, text: &str| format!("BT /F1 {size} Tf {x} {y} Td ({text}) Tj ET ");
    let content = [
        at(50, 170, 20, "Boarding pass"),
        at(50, 130, 12, "Have a good trip"),
        [(50, 80, "From"), (150, 80, "To"), (250, 80, "Gate"), (50, 50, "Paris"), (150, 50, "Rome")]
            .map(|(x, y, text)| at(x, y, 12, text))
            .concat(),
        at(250, 50, 12, "B12"),
    ];
    let o = page(&content.concat());
    assert_eq!(boxes(&o).len(), 8);
    let area = |words: &str| around(&o, words, 12.);
    let covered = |from: Point, to: Point| {
        let mut areas = upright(letters_between(&boxes(&o), from, to).unwrap());
        areas.sort_by(|a, b| (-a.y1, a.x0).partial_cmp(&(-b.y1, b.x0)).unwrap());
        Some(areas.iter().map(|r| [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(Point::from)).collect())
    };
    // From one box down to another.
    let wanted = [around(&o, "pass", 20.), area("Have")];
    assert_areas(covered(first(&o, "pass"), last(&o, "Have")), &wanted);
    assert_areas(covered(last(&o, "Have"), first(&o, "pass")), &wanted);
    // Along a row, and a corner of the table.
    assert_areas(covered(first(&o, "om"), last(&o, "Ga")), &[area("om"), area("To"), area("Ga")]);
    let wanted = ["From", "To", "Paris", "Rome"].map(area);
    assert_areas(covered(first(&o, "From"), last(&o, "Rome")), &wanted);
}

#[test]
fn turned_text() {
    let o = page("BT /F1 12 Tf 0 1 -1 0 100 50 Tm (Signed on 1 December) Tj ET");
    let b = &boxes(&o)[0];
    let all = letters_between(&boxes(&o), Point::new(97., 51.), Point::new(97., 400.)).unwrap();
    let wide = b.bounds.width();
    assert_areas(Some(all), &[Rect::new(100. - 0.8 * 12., 50., 100. + 0.25 * 12., 50. + wide)]);
}

#[test]
fn a_word() {
    let o = page("BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET");
    let (x0, _, y) = find(o.f.text(), "December");
    assert_areas(word_at(&boxes(&o), Point::new(x0 + 20., y + 4.)), &[around(&o, "December", 12.)]);
    assert_eq!(word_at(&boxes(&o), Point::new(x0 + 20., y + 40.)), None);
}

#[test]
fn a_line_above_large_letters() {
    let (large, small) = ("BT /F1 150 Tf 40 50 Td (DRAFT) Tj ET ", "BT /F1 12 Tf 90 100 Td (Signed in Paris) Tj ET ");
    for content in [[large, small], [small, large]] {
        let o = page(&content.concat());
        assert_eq!(boxes(&o).len(), 2);
        let (x0, _, y) = find(o.f.text(), "in");
        assert_areas(word_at(&boxes(&o), Point::new(x0 + 2., y + 3.)), &[around(&o, "in", 12.)]);
        let areas = letters_between(&boxes(&o), first(&o, "Signed"), last(&o, "Paris"));
        assert_areas(areas, &[around(&o, "Signed in Paris", 12.)]);
    }
}

/// Puts marker on the first page of a document.
fn mark(d: &mut Document, areas: &[[Point; 4]], color: [u8; 3]) {
    let edit = Edit::Item(Item::highlight(areas, color));
    // Before it's part of the document, the page can already be shown with it.
    let shown = d.pages[0].with(None, edit.clone());
    d.set_edit(d.pages[0].id, None, Some(edit));
    let picture = |page: &Page| draw(page, 1., None).unwrap().bgra;
    assert!(picture(&shown) == picture(&d.pages[0]));
}

fn corners(r: Rect) -> [Point; 4] {
    [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(Point::from)
}

fn saved(d: &Document) -> Document {
    open(to_bytes(d).unwrap())
}

fn is_close(a: [u8; 3], b: [u8; 3]) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= 1)
}

#[test]
fn text_under_highlight_stays_dark() {
    // A black stem 10 points wide, next to a red area.
    let content = "0 g 50 20 10 60 re f 1 0.2 0.2 rg 100 20 30 60 re f";
    let mut d = open(PdfBuilder::new().page(200., 100., content).build());
    mark(&mut d, &[corners(Rect::new(40., 30., 160., 70.))], YELLOW);
    for d in [&d, &saved(&d)] {
        let b = draw(&d.pages[0], 2., None).unwrap();
        let at = |x: f64, y: f64| pixel(&b, x * 2., (100. - y) * 2.);
        assert!(is_close(at(55., 50.), [0; 3]), "{:?}", at(55., 50.));
        assert!(is_close(at(45., 50.), YELLOW), "{:?}", at(45., 50.));
        assert!(is_close(at(115., 50.), [255, 47, 12]), "{:?}", at(115., 50.));
        assert!(is_close(at(45., 25.), [255; 3]) && is_close(at(165., 50.), [255; 3]));
    }
}

#[test]
fn marked_lines_have_one_colour() {
    let o = page(&LINES.replace("15 TL", "10 TL"));
    let mut d = o.d.clone();
    let areas = letters_between(&boxes(&o), first(&o, "The"), last(&o, "again")).unwrap();
    mark(&mut d, &areas, YELLOW);
    // Straight down through all three lines there's marker or a letter, but nothing lighter or darker.
    let all = upright(areas);
    for scale in [1.0, 1.37, 2.0] {
        let b: Bitmap = draw(&d.pages[0], scale, None).unwrap();
        let bottom = d.pages[0].size().1;
        let (x, top, end) = (all[0].x0 + 2.0, bottom - all[0].y1 + 1.5, bottom - all[2].y0 - 1.5);
        let steps = ((end - top) * scale as f64) as usize;
        for n in 0..steps {
            let color = pixel(&b, x * scale as f64, top * scale as f64 + n as f64);
            let blue = color[2] as f64 / YELLOW[2] as f64;
            let green = color[1] as f64 / YELLOW[1] as f64;
            assert!(blue <= 1.02 && (blue - green).abs() < 0.05, "{color:?} at {n} with {scale}");
        }
    }
}

#[test]
fn highlighted_text_can_be_edited_after_saving() {
    let content = "BT /F1 12 Tf 50 100 Td (Signed on 1 December in Paris) Tj ET";
    let o = page(content);
    let mut d = o.d.clone();
    mark(&mut d, &letters_between(&boxes(&o), first(&o, "1 Dec"), last(&o, "December")).unwrap(), YELLOW);
    // Opened again, it belongs to its words, and grows with them.
    let o = common::editing::open(to_bytes(&d).unwrap());
    let before = o.boxed("Signed");
    assert!(before.from.as_ref().unwrap().marks.iter().any(|mark| mark.kind == MarkKind::Area));
    let mut b = before.clone();
    change(&o.f, &mut b, "1 ", "12 ");
    let t = check(&o, &before, &b).unwrap().page_text(0);
    let (x0, x1, y) = find(&t, "12 December");
    let marker = Rect::new(x0, y - 3., x1, y + 9.6);
    let same = |r: Rect| {
        [r.x0 - marker.x0, r.x1 - marker.x1, r.y0 - marker.y0, r.y1 - marker.y1].iter().all(|off| off.abs() < 0.03)
    };
    assert!(t.shapes.iter().any(|s| same(s.bounds())), "{:?}", t.shapes.iter().map(|s| s.bounds()).collect::<Vec<_>>());
    let b = draw(&o.put(&b).pages[0], 4., None).unwrap();
    let dark = b.bgra.as_chunks::<4>().0.iter().filter(|p| p[2] < 40).count();
    assert!(dark > 1000, "the letters are still black: {dark}");
}

#[test]
fn several_highlighted_lines_can_be_edited_after_saving() {
    for leading in ["15 TL", "10 TL"] {
        let o = page(&LINES.replace("15 TL", leading));
        let mut d = o.d.clone();
        mark(&mut d, &letters_between(&boxes(&o), first(&o, "fox"), last(&o, "nobody")).unwrap(), YELLOW);
        let o = common::editing::open(to_bytes(&d).unwrap());
        let before = o.boxed("The quick");
        let marks = &before.from.as_ref().unwrap().marks;
        assert!(marks.len() == 1 && marks[0].kind == MarkKind::Area, "{leading}: {marks:?}");
        // This also checks that the marker is where its letters are.
        let mut b = before.clone();
        change(&o.f, &mut b, "deep", "deep and dark");
        let t = check(&o, &before, &b).unwrap().page_text(0);
        assert_eq!(t.shapes.len(), 3, "{leading}");
    }
}

#[test]
fn the_same_way_round_or_not() {
    // One of them is mirrored, so its corners go the other way round. Where both are, nothing is left out.
    let mut d = open(PdfBuilder::new().page(200., 100., "").build());
    let mut mirrored = corners(Rect::new(60., 20., 100., 60.));
    mirrored.reverse();
    mark(&mut d, &[corners(Rect::new(40., 30., 80., 70.)), mirrored], YELLOW);
    let b = draw(&d.pages[0], 1., None).unwrap();
    for (x, y) in [(50., 60.), (70., 50.), (90., 30.)] {
        assert!(is_close(pixel(&b, x, 100. - y), YELLOW), "{x} {y}: {:?}", pixel(&b, x, 100. - y));
    }
}

#[test]
fn marker_can_have_any_shape() {
    let mut d = open(PdfBuilder::new().page(200., 100., &text_page("A")).build());
    mark(&mut d, &[corners(Rect::new(50., 20., 100., 40.)), corners(Rect::new(50., 40., 70., 60.))], YELLOW);
    let Edit::Item(item) = &*d.pages[0].edits()[0] else { panic!() };
    assert_eq!(item.frame.transform_rect_bbox(item.area()), Rect::new(50., 20., 100., 60.));
    // The empty corner isn't part of it.
    assert!(item.is_at(Point::new(60., 50.), 0.) && item.is_at(Point::new(90., 30.), 0.));
    assert!(!item.is_at(Point::new(90., 50.), 0.) && !item.is_at(Point::new(90., 46.), 3.));
    assert!(item.is_at(Point::new(90., 42.), 3.) && item.is_at(Point::new(48., 30.), 3.));
    // Each side can be pulled on its own. The corner across stays.
    let to = item.frame.transform_rect_bbox(item.area());
    let corner = |right: bool, bottom: bool| {
        item.frame * Point::new(if right { item.size.width } else { 0. }, if bottom { item.size.height } else { 0. })
    };
    let (fixed, moved) = (corner(false, false), corner(true, true));
    let wider = item.resized(true, true, moved + (moved - fixed).x * Vec2::new(1., 0.));
    let area = wider.frame.transform_rect_bbox(wider.area());
    assert!((area.width() - 2. * to.width()).abs() < 1e-6 && (area.height() - to.height()).abs() < 1e-6, "{area}");
    let flat = item.resized(true, true, fixed);
    let area = flat.frame.transform_rect_bbox(flat.area());
    assert!(area.width() >= 3.9 && area.height() >= 3.9, "{area}");
}

/// How far inside of an area something is. Outside of it, this is negative.
fn depth(area: &[Point; 4], p: Point) -> f64 {
    let turn = (area[1] - area[0]).cross(area[2] - area[1]).signum();
    let side = |i: usize| {
        let (a, along) = (area[i], area[(i + 1) % 4] - area[i]);
        along.cross(p - a) / along.hypot() * turn
    };
    (0..4).map(side).fold(f64::MAX, f64::min)
}

/// Marks text on real pages at random. That makes it darker by exactly this colour, nothing else changes, and the
/// saved file looks the same.
#[test]
fn real_files_can_be_highlighted() {
    let marked = AtomicUsize::new(0);
    for_each_real_file(|_, bytes| {
        let source = Source::from_bytes("a.pdf", bytes, None).map_err(|e| format!("{e:?}"))?;
        let number = |name: &str, usual: u64| std::env::var(name).map_or(usual, |n| n.parse().unwrap());
        // EDITS=100 tries many more, and SEED=1 tries others.
        let mut dice = Dice(source.page_ids.len() as u64 + 7 + 1000 * number("SEED", 0));
        for _ in 0..number("EDITS", 1) {
            let mut d = Document::default();
            let ids = d.insert(0, &source);
            let mut d = d.only(&[ids[dice.roll(ids.len())]]);
            let page = d.pages[0].clone();
            let (n, all) = (page.index + 1, page.boxes());
            let mut place = || {
                let b = all.get(dice.roll(all.len()))?;
                let mut share = || dice.roll(101) as f64 / 100.;
                let at = b.bounds.origin() + Vec2::new(b.bounds.width() * share(), b.bounds.height() * share());
                Some(b.text.frame * at)
            };
            let Some((from, to)) = place().zip(place()) else { continue };
            let areas = letters_between(&all, from, to).ok_or("there's text")?;
            if areas.is_empty() {
                continue;
            }
            d.set_edit(page.id, None, Some(Edit::Item(Item::highlight(&areas, YELLOW))));
            let picture = |page: &Page| draw(page, 1., None).map_err(|e| e.to_string());
            let (before, after) = (picture(&page)?, picture(&d.pages[0])?);
            let areas: Vec<_> = areas.iter().map(|area| area.map(|p| page.to_view() * p)).collect();
            let (mut darker, mut same) = (0, 0);
            for (i, (a, b)) in before.bgra.chunks(4).zip(after.bgra.chunks(4)).enumerate() {
                let wide = before.width as usize;
                let at = Point::new((i % wide) as f64 + 0.5, (i / wide) as f64 + 0.5);
                let depth = areas.iter().map(|area| depth(area, at)).fold(f64::MIN, f64::max);
                // Mixing colours makes the drawing engine round more precisely, which shows at the edges of many layers.
                if depth < -1.5 && (0..3).any(|c| a[c].abs_diff(b[c]) > 10) {
                    return Err(format!("page {n} changed at {at:?}: {a:?} -> {b:?}"));
                } else if depth > 1. {
                    let is_right = (0..3).all(|c| (b[c] as f64 - a[c] as f64 * YELLOW[2 - c] as f64 / 255.).abs() < 2.);
                    darker += is_right as usize;
                    same += !is_right as usize;
                }
            }
            // Notes and form fields stay above it.
            if same * 10 > darker {
                return Err(format!("page {n}: {same} pixels aren't as dark as {darker} others"));
            }
            if picture(&saved(&d).pages[0])?.bgra != after.bgra {
                return Err(format!("page {n} looks different in the saved file"));
            }
            marked.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    });
    println!("{marked:?} pages");
}
