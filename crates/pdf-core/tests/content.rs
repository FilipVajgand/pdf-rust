mod common;

use common::{for_each_real_file, real_files};
use hayro::hayro_syntax::{Pdf, content::UntypedIter, object::Object};
use pdf_core::content::{Op, Operand, read};

fn names(bytes: &[u8]) -> Vec<String> {
    read(bytes).iter().map(|op| String::from_utf8_lossy(op.name(bytes)).into_owned()).collect()
}

fn operands(bytes: &[u8]) -> Vec<Operand> {
    read(bytes).remove(0).operands
}

#[test]
fn strings_with_escapes_and_hex() {
    let text = |s: &[u8]| match operands(s).remove(0) {
        Operand::Str(s) => s,
        other => panic!("{other:?}"),
    };
    assert_eq!(text(br"(a\(b\)c) Tj"), b"a(b)c");
    assert_eq!(text(b"(nested (one) here) Tj"), b"nested (one) here");
    assert_eq!(text(br"(\101\7\n\\) Tj"), b"A\x07\n\\");
    assert_eq!(text(b"(line\\\nbreak) Tj"), b"linebreak");
    assert_eq!(text(b"<48 65 6C6C 6F> Tj"), b"Hello");
    assert_eq!(text(b"<414> Tj"), b"A@");
    let array = operands(b"[(ab) -120.5 <63>] TJ");
    let parts = vec![Operand::Str(b"ab".into()), Operand::Number(-120.5), Operand::Str(b"c".into())];
    assert_eq!(array, vec![Operand::Array(parts)]);
}

#[test]
fn names_and_numbers() {
    let expected = vec![Operand::Name(b"F 1".into()), Operand::Number(-0.5), Operand::Number(12.0)];
    assert_eq!(operands(b"/F#201 -.5 12 Tf"), expected);
}

#[test]
fn inline_image_is_one_op() {
    let content = b"q BI /W 4 /H 4 /BPC 8 /CS /G ID \x01EI \x80(Tj \xff EI Q (after) Tj";
    assert_eq!(names(content), ["q", "BI", "Q", "Tj"]);
    let image = &read(content)[1];
    assert!(content[image.range.clone()].starts_with(b"BI") && content[image.range.clone()].ends_with(b" EI"));
}

/// The gaps between instructions may only hold space and comments.
fn check_ranges(bytes: &[u8]) -> Result<Vec<Op>, String> {
    let ops = read(bytes);
    let mut at = 0;
    for op in &ops {
        if op.range.start < at || op.range.end > bytes.len() || op.range.is_empty() {
            return Err(format!("{:?} starts before {at}", op.range));
        }
        let gap = &bytes[at..op.range.start];
        if !gap.contains(&b'%') && !gap.iter().all(|b| b" \t\r\n\x0c\0".contains(b)) {
            return Err(format!("{:?} is skipped before {:?}", String::from_utf8_lossy(gap), op.range));
        }
        at = op.range.end;
    }
    Ok(ops)
}

#[test]
fn ranges_rebuild_the_input() {
    let content = b"q % a comment with (Tj\n1 0 0 1 5 5 cm BT /F1 12 Tf (a) ' ET\nQ";
    let ops = check_ranges(content).unwrap();
    let texts: Vec<_> = ops.iter().map(|op| &content[op.range.clone()]).collect();
    let expected: [&[u8]; 7] = [b"q", b"1 0 0 1 5 5 cm", b"BT", b"/F1 12 Tf", b"(a) '", b"ET", b"Q"];
    assert_eq!(texts, expected);
}

#[test]
fn survives_garbage() {
    // Mostly characters that mean something, so that more than the first byte gets read.
    let characters = b"()<>[]{}/%BIDE TjQq019.-+#\\\n\x80\xff";
    let mut seed = 0x2545F4914F6CDD1Du64;
    for length in 0..3000 {
        let bytes: Vec<u8> = (0..length % 200)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                characters[(seed % characters.len() as u64) as usize]
            })
            .collect();
        read(&bytes);
    }
}

fn number(o: &Object<'_>) -> Option<f64> {
    if let Object::Number(n) = o { Some(n.as_f64()) } else { None }
}

/// Compares with what the drawing engine reads.
fn compare(bytes: &[u8]) -> Result<usize, String> {
    let ops = check_ranges(bytes)?;
    let (mut theirs, mut n) = (UntypedIter::new(bytes), 0);
    while let Some(expected) = theirs.next() {
        let Some(op) = ops.get(n) else { return Err(format!("instruction {n} is missing")) };
        let numbers = |o: &Operand| if let Operand::Number(v) = o { Some(*v) } else { None };
        let same = op.name(bytes) == &**expected.operator
            && op.operands.iter().map(numbers).eq(expected.operands().map(|o| number(&o)));
        if !same {
            return Err(format!("instruction {n} at {:?}: {op:?} instead of {expected:?}", op.range));
        }
        n += 1;
    }
    if ops.len() == n { Ok(n) } else { Err(format!("{} instructions instead of {n}", ops.len())) }
}

#[test]
fn agrees_with_the_drawing_engine() {
    let compared = std::sync::atomic::AtomicUsize::new(0);
    for_each_real_file(|_, bytes| {
        let Ok(pdf) = Pdf::new(bytes) else { return Ok(()) };
        for (i, page) in pdf.pages().iter().enumerate() {
            let content = page.page_stream().unwrap_or_default();
            let n = compare(content).map_err(|e| format!("page {}: {e}", i + 1))?;
            compared.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    });
    println!("{} files, {compared:?} instructions", real_files().len());
}
