//! Writes pictures, drawings and marker.

use super::{
    Changes,
    write::{number, write, write_matrix},
};
use crate::{Item, Picture, What, items::smooth};
use hayro::vello_cpu::kurbo::{BezPath, PathEl, Point, QuadBez};
use lopdf::{Object, ObjectId, Stream, dictionary};

impl Changes<'_> {
    /// Puts something above everything that's on the page so far.
    pub fn item(&mut self, item: &Item) {
        let mut out = b"q\n".to_vec();
        match &item.what {
            What::Picture(picture) => {
                let (id, doc) = (self.picture(picture), &self.source.doc);
                let name = self.changed(0).names.add(doc, b"XObject", id);
                write_matrix(&mut out, "cm", item.frame * picture.way());
                write(&mut out, "Do", vec![Object::Name(name)]);
            }
            What::Ink(ink) => {
                write_matrix(&mut out, "cm", item.frame);
                write(&mut out, "RG", ink.color.map(|c| number(c as f64 / 255.0)).to_vec());
                write(&mut out, "w", vec![number(ink.width)]);
                // Round ends and corners.
                write(&mut out, "J", vec![1.into()]);
                write(&mut out, "j", vec![1.into()]);
                ink.strokes.iter().for_each(|stroke| write_path(&mut out, &smooth(stroke)));
                write(&mut out, "S", vec![]);
            }
            What::Highlight(marker) => {
                // This darkens what's below instead of covering it.
                let (id, doc) = (self.new.add(dictionary! { "BM" => "Multiply" }), &self.source.doc);
                let name = self.changed(0).names.add(doc, b"ExtGState", id);
                write(&mut out, "gs", vec![Object::Name(name)]);
                write_matrix(&mut out, "cm", item.frame);
                write(&mut out, "rg", marker.color.map(|c| number(c as f64 / 255.0)).to_vec());
                // All at once, so that nothing gets darker where two areas meet.
                write_path(&mut out, &marker.outline());
                write(&mut out, "f", vec![]);
            }
        }
        out.extend(b"Q\n");
        self.uncover(&item.painted(), matches!(item.what, What::Picture(_)));
        self.changed(0).on_top.extend(out);
    }

    /// The object for a picture. In the file there's only one, no matter how often the picture is used.
    fn picture(&mut self, picture: &Picture) -> ObjectId {
        let mut image = picture.image.clone();
        if let Some(mask) = &picture.mask {
            image.dict.set("SMask", self.part(picture, 1, mask.clone()));
        }
        if let Some(profile) = &picture.profile {
            let profile = self.part(picture, 2, profile.clone());
            image.dict.set("ColorSpace", vec!["ICCBased".into(), profile.into()]);
        }
        self.part(picture, 0, image)
    }

    fn part(&mut self, picture: &Picture, part: u8, stream: Stream) -> ObjectId {
        let id = self.new.add(stream);
        self.shared.insert(id, (picture.id, part));
        id
    }
}

fn write_path(out: &mut Vec<u8>, path: &BezPath) {
    let mut last = Point::ZERO;
    for step in path.elements() {
        let (operator, points) = match *step {
            PathEl::MoveTo(p) => ("m", vec![p]),
            PathEl::LineTo(p) => ("l", vec![p]),
            PathEl::QuadTo(a, p) => {
                let curve = QuadBez::new(last, a, p).raise();
                ("c", vec![curve.p1, curve.p2, curve.p3])
            }
            PathEl::CurveTo(a, b, p) => ("c", vec![a, b, p]),
            PathEl::ClosePath => ("h", vec![]),
        };
        last = points.last().copied().unwrap_or(last);
        // More digits than this can't be seen.
        let short = |n: f64| number((n * 1000.0).round() / 1000.0);
        write(out, operator, points.iter().flat_map(|p| [short(p.x), short(p.y)]).collect());
    }
}
