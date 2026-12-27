//! Reads a page's drawing instructions and remembers where each one is.
//!
//! The pieces are read with hayro's own code, so this sees the same instructions as the drawing.

use hayro::hayro_syntax::{
    content::{Operator, UntypedIter},
    object::Object,
    reader::{Reader, ReaderExt},
};
use std::ops::Range;

/// hayro stops reading at an instruction with more operands than this.
const MOST_OPERANDS: usize = 33;

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    Number(f64),
    Name(Vec<u8>),
    /// A string's bytes, without escapes.
    Str(Vec<u8>),
    Array(Vec<Operand>),
    /// Where a dictionary is.
    Dict(Range<usize>),
    Other,
}

/// One instruction, such as `/F1 12 Tf`.
#[derive(Clone, Debug, PartialEq)]
pub struct Op {
    pub operands: Vec<Operand>,
    /// Where it is, from the first operand to the end of the operator.
    pub range: Range<usize>,
    name: Range<usize>,
}

impl Op {
    /// The operator, such as `Tf`. `bytes` is what the instruction was read from.
    pub fn name<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        &bytes[self.name.clone()]
    }

    /// The operand at `index` if it's a number.
    pub fn number(&self, index: usize) -> Option<f64> {
        if let Some(Operand::Number(n)) = self.operands.get(index) { Some(*n) } else { None }
    }
}

/// Reads all instructions. Like the drawing, it stops where the content stops making sense.
pub fn read(bytes: &[u8]) -> Vec<Op> {
    let mut reader = Reader::new(bytes);
    std::iter::from_fn(|| read_one(&mut reader, bytes)).collect()
}

fn read_one(r: &mut Reader<'_>, bytes: &[u8]) -> Option<Op> {
    let (mut operands, mut start) = (vec![], None);
    loop {
        r.skip_white_spaces_and_comments();
        let (at, first) = (r.offset(), r.peek_byte()?);
        if matches!(first, b'.' | b'+' | b'-' | b'0'..=b'9' | b'/' | b'[' | b'<' | b'(') {
            if let Some(object) = r.read_without_context::<Object<'_>>() {
                if operands.len() == MOST_OPERANDS {
                    return None;
                }
                operands.push(operand(&object, at..r.offset()));
                start.get_or_insert(at);
            } else {
                // Something like "12abc" counts as an unknown instruction.
                r.read_without_context::<Operator<'_>>()?;
                operands.clear();
                start = None;
            }
        } else if r.read_without_context::<Operator<'_>>().is_some() {
            let name = at..r.offset();
            if &bytes[name.clone()] == b"BI" {
                r.jump(at + image_length(&bytes[at..])?);
            }
            return Some(Op { operands, range: start.unwrap_or(at)..r.offset(), name });
        } else if !r.peek_bytes(2).is_some_and(|b| b == b">>") {
            // A bracket without a partner.
            r.forward();
        } else {
            return None;
        }
    }
}

/// How long an image inside the instructions is, from `BI` to `EI`.
fn image_length(from: &[u8]) -> Option<usize> {
    let mut one = UntypedIter::new(from);
    let Some(Object::Stream(image)) = one.next()?.operands().last() else { return None };
    let data = image.raw_data();
    let end = (data.as_ptr() as usize).checked_sub(from.as_ptr() as usize)? + data.len() + 2;
    from.get(..end)?.ends_with(b"EI").then_some(end)
}

fn operand(object: &Object<'_>, range: Range<usize>) -> Operand {
    match object {
        Object::Number(n) => Operand::Number(n.as_f64()),
        Object::Name(n) => Operand::Name(n.to_vec()),
        Object::String(s) => Operand::Str(s.as_bytes().to_vec()),
        Object::Array(a) => Operand::Array(a.iter::<Object<'_>>().map(|o| operand(&o, 0..0)).collect()),
        Object::Dict(_) => Operand::Dict(range),
        _ => Operand::Other,
    }
}
