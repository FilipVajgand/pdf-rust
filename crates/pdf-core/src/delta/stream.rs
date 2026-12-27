//! Changes a list of instructions. Everything that isn't changed stays as it is, byte by byte.

use super::{
    names::{Names, resources},
    write::{Line, number, write, write_matrix},
};
use crate::{
    PageText, Show, StreamKind,
    content::{Op, Operand},
    letters::Stream,
    objects::resolve,
};
use lopdf::{Document, Object, ObjectId, content::Content};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    slice,
};

/// What's different in one stream.
#[derive(Default)]
pub struct Changed {
    pub names: Names,
    /// Instructions that are written in another way now.
    pub instead: BTreeMap<usize, Vec<u8>>,
    /// New text that goes right after an instruction.
    pub after: BTreeMap<usize, Vec<u8>>,
    /// What's drawn above everything else.
    pub on_top: Vec<u8>,
}

/// What the instructions after another one still have to know about its text position.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    Nothing,
    /// Where the line started.
    Line,
    /// That, and where the last letter ended.
    All,
}

impl Stream {
    pub fn name(&self, op: usize) -> &[u8] {
        self.ops[op].name(&self.bytes)
    }

    pub fn raw(&self, op: usize) -> &[u8] {
        &self.bytes[self.ops[op].range.clone()]
    }

    fn need_after(&self, op: usize) -> Need {
        let next = (op + 1..self.ops.len()).find_map(|i| match self.name(i) {
            b"BT" | b"ET" | b"Tm" => Some(Need::Nothing),
            b"Td" | b"TD" | b"T*" | b"'" | b"\"" => Some(Need::Line),
            b"Tj" | b"TJ" => Some(Need::All),
            _ => None,
        });
        next.unwrap_or(Need::Nothing)
    }

    /// The marked sections that some instructions are in.
    fn sections_around(&self, is_meant: impl Fn(usize) -> bool) -> BTreeSet<usize> {
        let (mut open, mut found) = (vec![], BTreeSet::new());
        for op in 0..self.ops.len() {
            match self.name(op) {
                b"BMC" | b"BDC" => open.push(op),
                b"EMC" => drop(open.pop()),
                _ if is_meant(op) => found.extend(&open),
                _ => {}
            }
        }
        found
    }

    /// The layers that an instruction is in, as instructions that start them.
    pub fn layers_around(&self, op: usize) -> Vec<&[u8]> {
        let sections = self.sections_around(|i| i == op).into_iter();
        let is_layer = |i: &usize| matches!(self.ops[*i].operands.first(), Some(Operand::Name(tag)) if tag == b"OC");
        sections.filter(is_layer).map(|i| self.raw(i)).collect()
    }
}

/// The instruction without some of its letters. The others stay where they are.
pub fn without(t: &PageText, show: &Show, removed: &HashSet<usize>) -> Vec<u8> {
    let stream = &t.streams[show.stream];
    let items = match stream.ops[show.op].operands.last() {
        Some(Operand::Array(items)) => items.as_slice(),
        Some(one) => slice::from_ref(one),
        None => &[],
    };
    let mut line = Line::default();
    let mut letters = show.letters.clone().peekable();
    for (n, item) in items.iter().enumerate() {
        line.split();
        if let Operand::Number(by) = item {
            line.back(*by);
        }
        while let Some(id) = letters.next_if(|&id| t.letters[id].place.item == n) {
            let letter = &t.letters[id];
            if removed.contains(&id) {
                line.back(-1000.0 * letter.step);
            } else {
                line.text(t.code_of(letter));
            }
        }
    }
    if stream.need_after(show.op) != Need::All {
        line.trim();
    }
    let mut out = vec![];
    let name = stream.name(show.op);
    if name == b"\"" {
        write(&mut out, "Tw", vec![number(show.state.word_space)]);
        write(&mut out, "Tc", vec![number(show.state.char_space)]);
    }
    if matches!(name, b"'" | b"\"") {
        write(&mut out, "T*", vec![]);
    }
    line.write(&mut out);
    out
}

impl Changed {
    /// Takes the old words out of descriptions of the text, and forgets names that aren't used any more.
    pub fn clean_up(&mut self, doc: &Document, page: ObjectId, t: &PageText, index: usize) {
        let stream = &t.streams[index];
        for op in stream.sections_around(|op| self.instead.contains_key(&op) || self.after.contains_key(&op)) {
            if let Some(new) = self.without_words(doc, stream, op) {
                self.instead.insert(op, new);
            }
        }
        // Drawings without names of their own use these.
        let is_shared = (index + 1..t.streams.len()).any(|other| {
            !matches!(t.streams[other].kind, StreamKind::Page)
                && resources(doc, page, t, other).is_none_or(|r| r.1 == index)
        });
        for (kind, operators) in [(&b"XObject"[..], &[&b"Do"[..]][..]), (b"Properties", &[b"BDC", b"DP"])] {
            let name = |op: usize| match stream.ops[op].operands.last() {
                Some(Operand::Name(name)) if operators.contains(&stream.name(op)) => Some(name),
                _ => None,
            };
            let mut unused: Vec<&Vec<u8>> = self.instead.keys().filter_map(|&op| name(op)).collect();
            if is_shared || unused.is_empty() {
                continue;
            }
            for op in (0..stream.ops.len()).filter(|op| !self.instead.contains_key(op)) {
                if let Some(used) = name(op) {
                    unused.retain(|n| *n != used);
                }
            }
            unused.into_iter().for_each(|name| self.names.remove(doc, kind, name));
        }
    }

    /// The start of a section without the words that programs read out or copy instead of its text.
    fn without_words(&mut self, doc: &Document, stream: &Stream, op: usize) -> Option<Vec<u8>> {
        let mut start = Content::decode(stream.raw(op)).ok()?.operations.pop().filter(|op| op.operator == "BDC")?;
        let about = start.operands.last_mut()?;
        let named = about.as_name().ok().map(|name| self.names.get(doc, b"Properties", name));
        let mut dict = named.unwrap_or(Some(&*about)).and_then(|d| resolve(doc, d).as_dict().ok())?.clone();
        let words = [&b"ActualText"[..], b"Alt", b"E"].into_iter().filter_map(|key| dict.remove(key)).count();
        if words == 0 {
            return None;
        }
        *about = if named.is_some() { Object::Name(self.names.add(doc, b"Properties", dict)) } else { dict.into() };
        let mut out = vec![];
        write(&mut out, "BDC", start.operands);
        Some(out)
    }

    /// The new instructions.
    pub fn content(&self, t: &PageText, index: usize) -> Vec<u8> {
        let stream = &t.streams[index];
        let shows: BTreeMap<usize, &Show> =
            t.shows.iter().filter(|s| s.stream == index).map(|show| (show.op, show)).collect();
        // Things on top need everything before them to be over and done with.
        let close = !self.on_top.is_empty();
        let ops = if close { &stream.ops[..stream.followed] } else { &stream.ops[..] };
        let mut out = if close { b"q\n".to_vec() } else { vec![] };
        let (mut at, mut saved, mut in_text, mut in_outline) = (0, 0, false, false);
        // The marked sections that are open, and how many of them started inside the current piece of text.
        let (mut sections, mut inside) = (vec![], 0usize);
        for (i, op) in ops.iter().enumerate() {
            let mut instead = self.instead.get(&i).map(Vec::as_slice);
            match op.name(&stream.bytes) {
                b"q" => saved += 1,
                // This one has no partner, so it does nothing. After the "q" above, it would.
                b"Q" if saved == 0 && close => instead = Some(b""),
                b"Q" if saved > 0 => saved -= 1,
                b"BT" => (in_text, inside) = (true, 0),
                b"ET" => (in_text, inside) = (false, 0),
                b"BMC" | b"BDC" => {
                    sections.push(i);
                    inside += 1;
                }
                b"EMC" => {
                    sections.pop();
                    inside = inside.saturating_sub(1);
                }
                b"m" | b"re" => in_outline = true,
                b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => in_outline = false,
                _ => {}
            }
            let after = self.after.get(&i);
            if instead.is_none() && after.is_none() || op.range.start < at {
                continue;
            }
            out.extend(&stream.bytes[at..op.range.start]);
            out.extend(instead.unwrap_or(&stream.bytes[op.range.clone()]));
            at = op.range.end;
            let Some(after) = after else { continue };
            out.push(b'\n');
            if let Some(end) = ops.get(i + 1).filter(|next| next.name(&stream.bytes) == b"ET") {
                // Nothing else is in this piece of text.
                out.extend(b"ET\n");
                out.extend(after);
                at = end.range.end;
                continue;
            }
            // Text can't be inside other text, so that ends here and goes on afterwards.
            let reopened = &sections[sections.len().saturating_sub(inside)..];
            reopened.iter().for_each(|_| out.extend(b"EMC\n"));
            out.extend(b"ET\n");
            out.extend(after);
            out.extend(b"BT\n");
            for section in reopened {
                out.extend(self.instead.get(section).map_or(stream.raw(*section), Vec::as_slice));
                out.push(b'\n');
            }
            if let Some(show) = shows.get(&i) {
                go_on_after(show, stream.need_after(i), &mut out);
            }
        }
        if !close {
            out.extend(&stream.bytes[at..]);
            return out;
        }
        let end = if stream.followed < stream.ops.len() {
            ops.last().map_or(0, |op: &Op| op.range.end)
        } else {
            stream.bytes.len()
        };
        out.extend(&stream.bytes[at.min(end)..end]);
        out.push(b'\n');
        if in_text {
            out.extend(b"ET\n");
        }
        if in_outline {
            out.extend(b"n\n");
        }
        sections.iter().for_each(|_| out.extend(b"EMC\n"));
        (0..=saved).for_each(|_| out.extend(b"Q\n"));
        out.extend(&self.on_top);
        out
    }
}

/// Puts the text position back to where it was after an instruction.
fn go_on_after(show: &Show, need: Need, out: &mut Vec<u8>) {
    let state = &show.state;
    if need == Need::Nothing {
        return;
    }
    write_matrix(out, "Tm", state.line);
    let moved = (state.line.inverse() * show.after).as_coeffs()[4];
    if need == Need::All {
        let mut line = Line::default();
        line.back(-1000.0 * moved / (state.size * state.scale));
        line.write(out);
    }
}
