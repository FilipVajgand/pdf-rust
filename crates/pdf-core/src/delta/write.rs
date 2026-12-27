//! Writes drawing instructions.

use hayro::vello_cpu::kurbo::Affine;
use lopdf::{
    Object, StringFormat,
    content::{Content, Operation},
};

/// Adds one instruction.
pub fn write(out: &mut Vec<u8>, operator: &str, operands: Vec<Object>) {
    let one = Content { operations: [Operation::new(operator, operands)] };
    out.extend(one.encode().expect("writing to memory can't fail"));
    out.push(b'\n');
}

pub fn write_matrix(out: &mut Vec<u8>, operator: &str, m: Affine) {
    write(out, operator, matrix(m));
}

pub fn matrix(m: Affine) -> Vec<Object> {
    let c = m.as_coeffs();
    // What's left over from calculating, such as 0.00000000001, is really 0.
    let least = c[..4].iter().fold(0f64, |a, b| a.max(b.abs())) * 1e-7;
    c.iter().enumerate().map(|(i, &n)| number(if i < 4 && n.abs() < least { 0.0 } else { n })).collect()
}

/// Leaves out digits that nobody could see.
pub fn number(n: f64) -> Object {
    if !n.is_finite() || n.abs() < 1e-9 {
        return Object::Integer(0);
    }
    let digits = (7 - n.abs().log10().floor() as i32).clamp(0, 15);
    let n = (n * 10f64.powi(digits)).round() / 10f64.powi(digits);
    if n.fract() == 0.0 { Object::Integer(n as i64) } else { Object::Real(n) }
}

/// What one instruction writes: letters, and moves between them.
#[derive(Default)]
pub struct Line {
    items: Vec<Object>,
    /// The next letters go into a string of their own.
    apart: bool,
}

impl Line {
    pub fn text(&mut self, code: &[u8]) {
        if let Some(Object::String(last, format)) = self.items.last_mut().filter(|_| !self.apart) {
            last.extend(code);
            *format = format_of(last);
        } else {
            self.items.push(Object::String(code.to_vec(), format_of(code)));
        }
        self.apart = false;
    }

    /// Moves back by this many thousandths of the font size, as PDFs count it.
    pub fn back(&mut self, by: f64) {
        match self.items.last_mut() {
            Some(Object::Real(last)) => *last += by,
            _ => self.items.push(Object::Real(by)),
        }
    }

    pub fn split(&mut self) {
        self.apart = true;
    }

    /// Leaves out a move after the last letter.
    pub fn trim(&mut self) {
        self.items.pop_if(|last| matches!(last, Object::Real(_)));
    }

    pub fn write(mut self, out: &mut Vec<u8>) {
        for item in &mut self.items {
            if let Object::Real(n) = *item {
                *item = number(n);
            }
        }
        self.items.retain(|item| !matches!(item, Object::Integer(0)));
        match self.items.as_slice() {
            [] => {}
            [Object::String(..)] => write(out, "Tj", self.items),
            _ => write(out, "TJ", vec![self.items.into()]),
        }
    }
}

fn format_of(code: &[u8]) -> StringFormat {
    let plain = code.iter().all(|b| (b' '..=b'~').contains(b));
    if plain { StringFormat::Literal } else { StringFormat::Hexadecimal }
}
