//! Saved files that ask for a password.

mod common;

use common::{PdfBuilder, open, text_page};
use lopdf::{EncryptionState, Object, dictionary};
use pdf_core::{
    Document, OpenError, SaveError, SaveOptions, Shrink, Source, draw, is_password, sizes, to_bytes, to_bytes_with,
};

fn with(password: &str) -> SaveOptions {
    SaveOptions { password: Some(password.into()), ..Default::default() }
}

/// Two pages with text, and a title and a bookmark that would give away what they're about.
fn ticket() -> Document {
    let builder = PdfBuilder::new().font("F1", "Helvetica");
    let builder = builder.page(612.0, 792.0, &text_page("To Paris")).page(300.0, 200.0, "0 0.5 1 rg 0 0 300 200 re f");
    let (mut doc, pages) = builder.finish();
    let info = doc.add_object(dictionary! { "Title" => Object::string_literal("Surprise trip") });
    doc.trailer.set("Info", info);
    let list = doc.new_object_id();
    let entry = dictionary! {
        "Title" => Object::string_literal("Hotel Ritz"), "Parent" => list,
        "Dest" => vec![pages[1].into(), "Fit".into()],
    };
    let entry = doc.add_object(entry);
    doc.set_object(list, dictionary! { "Type" => "Outlines", "First" => entry, "Last" => entry, "Count" => 1 });
    doc.catalog_mut().unwrap().set("Outlines", list);
    open(common::bytes(doc))
}

fn contains(file: &[u8], text: &str) -> bool {
    file.windows(text.len()).any(|w| w == text.as_bytes())
}

#[test]
fn saved_file_needs_password() {
    let d = ticket();
    let plain = lopdf::Document::load_mem(&to_bytes(&d).unwrap()).unwrap();
    let file = to_bytes_with(&d, &with("open me")).unwrap();
    let read = |password| Source::from_bytes("a.pdf", file.clone(), password);
    assert!(matches!(read(None), Err(OpenError::NeedsPassword)));
    assert!(matches!(read(Some("")), Err(OpenError::WrongPassword)));
    assert!(matches!(read(Some("open m")), Err(OpenError::WrongPassword)));
    let source = read(Some("open me")).unwrap();
    assert_eq!(source.password.as_deref(), Some("open me"));
    // Whoever can open it may do everything with it.
    assert!(!source.restricted);

    // It looks the same and has the same parts.
    let mut again = Document::default();
    again.insert(0, &source);
    assert_eq!(again.pages.len(), 2);
    for (a, b) in d.pages.iter().zip(&again.pages) {
        assert!(draw(a, 1.0, None).unwrap().bgra == draw(b, 1.0, None).unwrap().bgra);
    }
    // Without the password there's nothing to read.
    let raw = lopdf::Document::load_mem(&file).unwrap();
    let options = lopdf::LoadOptions::with_password("open me");
    let unlocked = lopdf::Document::load_mem_with_options(&file, options).unwrap();
    for (file, is_there) in
        [(common::bytes(plain), true), (common::bytes(unlocked.clone()), true), (file.clone(), false)]
    {
        assert_eq!(contains(&file, "Surprise trip"), is_there);
        assert_eq!(contains(&file, "Hotel Ritz"), is_there);
    }
    let lock = raw.get_encrypted().unwrap();
    let number = |key: &[u8]| lock.get(key).unwrap().as_i64().unwrap();
    assert_eq!((number(b"V"), number(b"R"), number(b"Length")), (5, 6, 256));
    let filters = lock.get(b"CF").unwrap().as_dict().unwrap();
    let filter = filters.get(lock.get(b"StmF").unwrap().as_name().unwrap()).unwrap().as_dict().unwrap();
    assert_eq!(filter.get(b"CFM").unwrap().as_name().unwrap(), b"AESV3");
    assert_eq!(lock.get(b"StmF").unwrap(), lock.get(b"StrF").unwrap());

    // Older programs learn that this is newer than their version of the format.
    let adobe = unlocked.catalog().unwrap().get(b"Extensions").unwrap().as_dict().unwrap().get(b"ADBE").unwrap();
    assert_eq!(adobe.as_dict().unwrap().get(b"ExtensionLevel").unwrap().as_i64().unwrap(), 8);
    // Printing, copying, changing and everything else is allowed.
    assert_eq!(number(b"P"), -4);

    // Every file has a key of its own, even with the same password.
    let key = |file: &[u8]| {
        let doc = lopdf::Document::load_mem(file).unwrap();
        EncryptionState::decode(&doc, "open me").unwrap().file_encryption_key().to_vec()
    };
    let other = to_bytes_with(&d, &with("open me")).unwrap();
    assert_eq!(key(&file).len(), 32);
    assert_ne!(key(&file), key(&other));
}

#[test]
fn unusual_passwords() {
    let d = ticket();
    let long = "ő".repeat(63) + "o";
    for password in [" ", "a b", "jelszó őű", "Grüße", "密码", "\\(o_o)/", "123456", &long] {
        assert!(is_password(password), "{password}");
        let file = to_bytes_with(&d, &with(password)).unwrap();
        assert!(Source::from_bytes("a.pdf", file.clone(), Some(password)).is_ok(), "{password}");
        let wrong = Source::from_bytes("a.pdf", file, Some("something else"));
        assert!(matches!(wrong, Err(OpenError::WrongPassword)), "{password}");
    }
    // The format doesn't allow every character, and only 127 bytes count. No program could open the file with more.
    for password in ["bell\u{7}", &(long + "k"), &"ő".repeat(64)] {
        assert!(!is_password(password), "{password}");
        assert_eq!(to_bytes_with(&d, &with(password)).unwrap_err(), SaveError::Password);
    }
    // Nothing at all isn't a password.
    assert!(!is_password(""));
    assert!(!contains(&to_bytes_with(&d, &with("")).unwrap(), "/Encrypt"));
    assert!(contains(&to_bytes_with(&d, &with(" ")).unwrap(), "/Encrypt"));
}

#[test]
fn sizes_are_what_you_get() {
    let d = ticket();
    for shrink in [Shrink::None, Shrink::Strong] {
        let [plain, locked] = sizes(&d, shrink).unwrap();
        assert_eq!(plain, to_bytes_with(&d, &SaveOptions { shrink, password: None }).unwrap().len());
        let file = to_bytes_with(&d, &SaveOptions { shrink, password: Some("open me".into()) }).unwrap();
        // Scrambled text takes a little more or less each time.
        assert!(file.len().abs_diff(locked) < 200, "{} instead of {locked}", file.len());
        assert!(locked > plain);
    }
    assert_eq!(sizes(&Document::default(), Shrink::None).unwrap_err(), SaveError::Empty);
}

/// The PDF engine of the Mac, which Preview and Safari use.
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CString, c_char, c_void};

    type Ref = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect([f64; 4]);

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGDataProviderCreateWithData(info: Ref, data: *const u8, size: usize, release: Ref) -> Ref;
        fn CGPDFDocumentCreateWithProvider(provider: Ref) -> Ref;
        fn CGPDFDocumentIsUnlocked(document: Ref) -> bool;
        fn CGPDFDocumentUnlockWithPassword(document: Ref, password: *const c_char) -> bool;
        fn CGPDFDocumentGetNumberOfPages(document: Ref) -> usize;
        fn CGPDFDocumentGetPage(document: Ref, number: usize) -> Ref;
        fn CGColorSpaceCreateDeviceRGB() -> Ref;
        fn CGBitmapContextCreate(
            data: *mut u8,
            width: usize,
            height: usize,
            bits: usize,
            row: usize,
            space: Ref,
            kind: u32,
        ) -> Ref;
        fn CGContextSetRGBFillColor(context: Ref, red: f64, green: f64, blue: f64, alpha: f64);
        fn CGContextFillRect(context: Ref, rect: Rect);
        fn CGContextDrawPDFPage(context: Ref, page: Ref);
        fn CGContextFlush(context: Ref);
    }

    /// Opens a file with a password and draws all its pages, each in 612 by 792 pixels. `None` if it stays locked.
    pub fn draw(file: &[u8], password: &str) -> Option<Vec<Vec<u8>>> {
        let (width, height) = (612, 792);
        let password = CString::new(password).unwrap();
        // The few objects made here are never freed, which doesn't matter in a test.
        // SAFETY: `file` and `pixels` outlive everything that uses them, and `pixels` has the size given.
        unsafe {
            let nothing = std::ptr::null_mut();
            let provider = CGDataProviderCreateWithData(nothing, file.as_ptr(), file.len(), nothing);
            let document = CGPDFDocumentCreateWithProvider(provider);
            assert!(!document.is_null(), "it isn't a PDF");
            assert!(!CGPDFDocumentIsUnlocked(document), "it's open without a password");
            if !CGPDFDocumentUnlockWithPassword(document, password.as_ptr()) {
                return None;
            }
            let one = |number| {
                let mut pixels = vec![255; width * height * 4];
                let space = CGColorSpaceCreateDeviceRGB();
                let context = CGBitmapContextCreate(pixels.as_mut_ptr(), width, height, 8, width * 4, space, 1);
                CGContextSetRGBFillColor(context, 1.0, 1.0, 1.0, 1.0);
                CGContextFillRect(context, Rect([0.0, 0.0, width as f64, height as f64]));
                CGContextDrawPDFPage(context, CGPDFDocumentGetPage(document, number));
                CGContextFlush(context);
                pixels
            };
            Some((1..=CGPDFDocumentGetNumberOfPages(document)).map(one).collect())
        }
    }
}

#[test]
#[cfg(target_os = "macos")]
fn opens_in_macos_engine_with_password() {
    let d = ticket();
    for password in ["open me", "jelszó ő", "密码"] {
        let file = to_bytes_with(&d, &with(password)).unwrap();
        assert!(mac::draw(&file, "something else").is_none(), "{password}");
        let pages = mac::draw(&file, password).unwrap_or_else(|| panic!("“{password}” doesn't open it"));
        assert_eq!(pages.len(), 2);
        // The first page has dark letters, the second one is blue.
        let dark = pages[0].chunks(4).filter(|p| p[0] < 80).count();
        assert!((200..3000).contains(&dark), "{password}: {dark}");
        let corner = &pages[1][(792 - 10) * 612 * 4 + 40..][..3];
        assert!(corner[0] < 40 && corner[2] > 215, "{password}: {corner:?}");
    }
}
