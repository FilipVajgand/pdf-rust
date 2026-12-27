//! Draws a page with the boxes this app finds in its text: `boxes file.pdf page picture.ppm [scale]`.
//! Blue is held at the left, green in the middle, red at the right, and purple is stretched to both sides.

use pdf_core::{Align, Document, Source, draw, kurbo::Point};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let source = Source::open(args[1].as_ref(), None).expect("the file opens");
    let index = args[2].parse::<usize>().expect("a page number") - 1;
    let scale: f64 = args.get(4).map_or(1.5, |s| s.parse().expect("a number"));
    let mut document = Document::default();
    document.insert(0, &source);
    let page = &document.pages[index];
    let picture = draw(page, scale as f32, None).expect("the page can be drawn");
    let (w, h) = (picture.width as usize, picture.height as usize);
    let mut rgb: Vec<u8> = picture.bgra.chunks(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let mut dot = |p: Point, color: [u8; 3]| {
        if p.x >= 0.0 && p.y >= 0.0 && (p.x as usize) < w && (p.y as usize) < h {
            let at = (p.y as usize * w + p.x as usize) * 3;
            rgb[at..at + 3].copy_from_slice(&color);
        }
    };
    let text = source.page_text(index);
    let start = std::time::Instant::now();
    let blocks = text.blocks();
    println!("{} letters, {} boxes, {:?}, agrees: {}", text.letters.len(), blocks.len(), start.elapsed(), text.agrees);
    for b in &blocks {
        let color = match b.align {
            Align::Left => [40, 110, 255],
            Align::Center => [0, 160, 60],
            Align::Right => [230, 40, 40],
            Align::Justify => [160, 50, 220],
        };
        let size = text.letters[b.lines[0].letters[0]].matrix.determinant().abs().sqrt();
        let left = b.lines.iter().map(|l| l.left).fold(f64::MAX, f64::min);
        let right = b.lines.iter().map(|l| l.right).fold(f64::MIN, f64::max);
        let bottom = b.lines.last().map_or(0.0, |l| l.baseline) + 0.25 * size;
        let corners = [(left, -0.8 * size), (right, -0.8 * size), (right, bottom), (left, bottom)];
        for i in 0..4 {
            let to_picture = |p: (f64, f64)| ((page.to_view() * b.frame * Point::from(p)).to_vec2() * scale).to_point();
            let (from, to) = (to_picture(corners[i]), to_picture(corners[(i + 1) % 4]));
            let steps = (to - from).hypot().ceil().max(1.0) as usize;
            (0..=steps).for_each(|n| dot(from.lerp(to, n as f64 / steps as f64), color));
        }
    }
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    out.extend(rgb);
    std::fs::write(&args[3], out).expect("the picture can be written");
}
