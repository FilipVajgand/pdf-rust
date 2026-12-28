mod common;

use common::{PdfBuilder, bytes, open, simple, text_page};
use lopdf::{EncryptionState, EncryptionVersion, Object, Permissions, Stream, StringFormat, dictionary};
use pdf_core::{Document, OpenError, Page, Source, draw, to_bytes};

fn locked(owner: &str, user: &str, permissions: Permissions) -> Vec<u8> {
    let (mut doc, _) = PdfBuilder::new().font("F1", "Helvetica").page(612.0, 792.0, &text_page("Secret")).finish();
    let state = EncryptionState::try_from(EncryptionVersion::V2 {
        document: &doc,
        owner_password: owner,
        user_password: user,
        key_length: 128,
        permissions,
    })
    .unwrap();
    doc.encrypt(&state).unwrap();
    bytes(doc)
}

#[test]
fn opens_and_counts_pages() {
    let s = Source::from_bytes("ticket.pdf", simple("Ticket", 3), None).unwrap();
    assert_eq!(s.name, "ticket.pdf");
    assert_eq!(s.page_ids.len(), 3);
    assert_eq!(s.pdf.pages().len(), 3);
    assert!(s.password.is_none() && !s.restricted && !s.signed);
}

#[test]
fn asks_for_password() {
    let file = locked("owner", "user", Permissions::all());
    let open = |p| Source::from_bytes("a.pdf", file.clone(), p);
    assert!(matches!(open(None), Err(OpenError::NeedsPassword)));
    assert!(matches!(open(Some("nope")), Err(OpenError::WrongPassword)));
    for right in ["user", "owner"] {
        let s = open(Some(right)).unwrap();
        assert_eq!(s.password.as_deref(), Some(right));
        assert_eq!(s.page_ids.len(), 1);
    }
}

#[test]
fn notices_restricted_files() {
    let no_changes = Permissions::PRINTABLE | Permissions::COPYABLE;
    let s = Source::from_bytes("a.pdf", locked("owner", "", no_changes), None).unwrap();
    assert!(s.restricted && s.password.is_none());
    let s = Source::from_bytes("a.pdf", locked("owner", "", Permissions::all()), None).unwrap();
    assert!(!s.restricted);
    // Whoever knows the owner password may change the file.
    let s = Source::from_bytes("a.pdf", locked("owner", "user", no_changes), Some("owner")).unwrap();
    assert!(!s.restricted);
    let s = Source::from_bytes("a.pdf", locked("owner", "user", no_changes), Some("user")).unwrap();
    assert!(s.restricted);
}

/// A file whose pages are listed in some other way than one after the other.
fn listed(names: &[&str], list: impl FnOnce(&mut lopdf::Document, lopdf::ObjectId, &[lopdf::ObjectId])) -> Vec<u8> {
    let mut b = PdfBuilder::new().font("F1", "Helvetica");
    for name in names {
        b = b.page(612.0, 792.0, &text_page(name));
    }
    let (mut doc, pages) = b.finish();
    let tree = doc.catalog().unwrap().get(b"Pages").unwrap().as_reference().unwrap();
    list(&mut doc, tree, &pages);
    bytes(doc)
}

fn texts(source: &Source) -> Vec<String> {
    let read = |page| source.page_text(page).letters.iter().map(|l| l.text.as_str()).collect();
    (0..source.page_ids.len()).map(read).collect()
}

fn kids(all: &[lopdf::ObjectId]) -> Object {
    all.iter().map(|&id| id.into()).collect::<Vec<Object>>().into()
}

/// Some programs repeat a page by listing it again.
#[test]
fn a_page_can_be_listed_more_than_once() {
    let mut ids = vec![];
    let file = listed(&["First", "Second"], |doc, tree, pages| {
        ids = pages.to_vec();
        let note = dictionary! {
            "Type" => "Annot", "Subtype" => "Text", "Rect" => vec![9.into(), 9.into(), 29.into(), 29.into()],
            "Contents" => Object::string_literal("Hello"),
        };
        let note = doc.add_object(note);
        doc.get_dictionary_mut(pages[0]).unwrap().set("Annots", vec![note.into()]);
        let again = [pages[0], pages[1], pages[0], pages[0]];
        doc.get_dictionary_mut(tree).unwrap().set("Kids", kids(&again));
    });
    let source = Source::from_bytes("a.pdf", file, None).unwrap();
    assert_eq!(texts(&source), ["First", "Second", "First", "First"]);
    // Links lead to the first one, as they did before.
    assert_eq!(source.page_ids[..2], ids);
    // Each of them can be changed without the others.
    let mut d = Document::default();
    d.insert(0, &source);
    let ids: Vec<_> = d.pages.iter().map(|page| page.id).collect();
    d.rotate(&ids[2..3], 1);
    d.remove(&ids[..1]);
    let saved = Source::from_bytes("b.pdf", to_bytes(&d).unwrap(), None).unwrap();
    assert_eq!(texts(&saved), ["Second", "First", "First"]);
    let turns = saved.page_ids.iter().map(|&page| saved.doc.get_dictionary(page).unwrap());
    let turns: Vec<i64> = turns.map(|page| page.get(b"Rotate").map_or(0, |turn| turn.as_i64().unwrap())).collect();
    assert_eq!(turns, [0, 90, 0]);

    // There can be many more of them than there are objects in the file.
    let file = listed(&["Ticket"], |doc, tree, pages| {
        doc.get_dictionary_mut(tree).unwrap().set("Kids", kids(&[pages[0]; 40]));
    });
    assert_eq!(texts(&Source::from_bytes("a.pdf", file, None).unwrap()), ["Ticket"; 40]);
}

#[test]
fn parts_of_the_list_can_repeat_too() {
    // A part has a setting for all of its pages.
    let file = listed(&["First", "Second"], |doc, tree, pages| {
        let part = dictionary! {
            "Type" => "Pages", "Parent" => tree, "Count" => 2, "Kids" => kids(pages), "Rotate" => 90,
        };
        let part = doc.add_object(part);
        pages.iter().for_each(|&page| doc.get_dictionary_mut(page).unwrap().set("Parent", part));
        doc.get_dictionary_mut(tree).unwrap().set("Kids", kids(&[part, part]));
    });
    let source = Source::from_bytes("a.pdf", file, None).unwrap();
    assert_eq!(texts(&source), ["First", "Second", "First", "Second"]);
    let mut d = Document::default();
    d.insert(0, &source);
    for page in &d.pages {
        let picture = draw(page, 0.5, None).unwrap();
        assert!(picture.width > picture.height);
    }

    // A part that contains itself.
    let file = listed(&["First", "Second"], |doc, tree, pages| {
        doc.get_dictionary_mut(tree).unwrap().set("Kids", kids(&[pages[0], tree, pages[1]]));
    });
    assert_eq!(texts(&Source::from_bytes("a.pdf", file, None).unwrap()), ["First", "Second"]);

    // Each part has the next one twice, which makes a billion billion billion.
    let start = std::time::Instant::now();
    for (last, deep, times, least) in [(true, 90, 2, 1000), (false, 90, 2, 0), (true, 9000, 1, 0)] {
        let file = listed(&["First"], |doc, tree, pages| {
            let mut below = kids(if last { pages } else { &[] });
            for _ in 0..deep {
                let part = doc.add_object(dictionary! { "Type" => "Pages", "Kids" => below, "Count" => 1 });
                below = kids(&vec![part; times]);
            }
            let first = pages[0];
            let mut all = below.as_array().unwrap().clone();
            all.insert(0, first.into());
            all.insert(0, first.into());
            doc.get_dictionary_mut(tree).unwrap().set("Kids", all);
        });
        let source = Source::from_bytes("a.pdf", file, None).unwrap();
        assert!(source.page_ids.len() > least);
    }
    assert!(start.elapsed().as_secs() < 600, "{:?}", start.elapsed());
}

/// Puts something into a file, right before some of its text. Everything after that isn't where the file says.
fn shifted(file: &[u8], before: &str, new: &[u8]) -> Vec<u8> {
    let at = file.windows(before.len()).position(|w| w == before.as_bytes()).unwrap();
    [&file[..at], new, &file[at..]].concat()
}

fn look(page: &Page) -> Vec<u8> {
    draw(page, 0.5, None).unwrap().bgra
}

fn assert_saved_as_shown(source: std::sync::Arc<Source>, original: &Document) {
    let mut d = Document::default();
    d.insert(0, &source);
    let saved = open(to_bytes(&d).unwrap());
    assert_eq!((d.pages.len(), saved.pages.len()), (original.pages.len(), original.pages.len()));
    for ((shown, saved), original) in d.pages.iter().zip(&saved.pages).zip(&original.pages) {
        assert!(look(shown) == look(original), "it doesn't look the same");
        assert!(look(saved) == look(shown), "it doesn't look the same when it's saved");
    }
}

#[test]
fn what_a_damaged_file_shows_is_saved() {
    let file = simple("Ticket", 3);
    let original = open(file.clone());
    // Something was added at the start, in the middle or near the end.
    for before in ["1 0 obj", "3 0 obj", "/Contents", "endstream", "xref"] {
        for by in [1, 2, 5, 9, 30, 2000] {
            let damaged = shifted(&file, before, &vec![b' '; by]);
            println!("{by} spaces before {before}");
            assert_saved_as_shown(Source::from_bytes("a.pdf", damaged, None).unwrap(), &original);
        }
    }
    // The list of pages leads nowhere.
    let one = simple("Ticket", 1);
    let mut lost = one.clone();
    let at = one.windows(7).position(|w| w == b"[5 0 R]").unwrap();
    lost[at + 1] = b'9';
    assert_saved_as_shown(Source::from_bytes("a.pdf", lost, None).unwrap(), &open(one));
    // A byte is wrong: the length of a page's text has another name, and another object has a page's number.
    let end = file.windows(4).rposition(|w| w == b"xref").unwrap() - "start".len();
    let last = file.windows(6).rposition(|w| w == b" 0 obj").unwrap();
    for (old, new, near) in [("/Length", "/Le?gth", 0), ("10 0 obj", " 5 0 obj", last - "10".len())] {
        let mut damaged = file.clone();
        let at = near + file[near..].windows(old.len()).position(|w| w == old.as_bytes()).unwrap();
        damaged[at..at + old.len()].copy_from_slice(new.as_bytes());
        println!("{new:?} instead of {old:?}");
        assert_saved_as_shown(Source::from_bytes("a.pdf", damaged, None).unwrap(), &original);
    }
    // Or the list of objects is gone.
    assert_saved_as_shown(Source::from_bytes("a.pdf", file[..end].to_vec(), None).unwrap(), &original);
}

#[test]
fn a_damaged_file_with_a_password_opens() {
    for (user, password) in [("", None), ("user", Some("user"))] {
        let file = locked("owner", user, Permissions::all());
        let original = Source::from_bytes("a.pdf", file.clone(), password).unwrap();
        let mut d = Document::default();
        d.insert(0, &original);
        // A bit is damaged, or so much that only the drawing engine can read it.
        let mut without_start = file.clone();
        without_start[..5].copy_from_slice(b"?????");
        for damaged in [shifted(&file, "2 0 obj", b"%moved\n"), shifted(&file, "endstream", b" "), without_start] {
            let open = |password| Source::from_bytes("a.pdf", damaged.clone(), password);
            let source = open(password).unwrap();
            assert_eq!(source.password.as_deref(), password);
            assert_saved_as_shown(source, &d);
            if password.is_some() {
                assert_eq!(open(None).err(), Some(OpenError::NeedsPassword));
                assert_eq!(open(Some("nope")).err(), Some(OpenError::WrongPassword));
            }
        }
    }
}

#[test]
fn a_damaged_file_keeps_its_settings_and_its_title() {
    // The size, the font and how the pages are turned are only written down once, for all pages.
    let builder = PdfBuilder::new().font("F1", "Helvetica");
    let builder =
        (1..=3).fold(builder, |b, n| b.page(300.0, 200.0, &format!("BT /F1 20 Tf 20 100 Td (Page {n}) Tj ET")));
    let (mut doc, pages) = builder.finish();
    let tree = doc.get_dictionary(pages[0]).unwrap().get(b"Parent").unwrap().as_reference().unwrap();
    for key in ["MediaBox", "Resources"] {
        let values = pages.iter().map(|page| doc.get_dictionary_mut(*page).unwrap().remove(key.as_bytes()));
        let value = values.last().flatten().unwrap();
        doc.get_dictionary_mut(tree).unwrap().set(key, value);
    }
    doc.get_dictionary_mut(tree).unwrap().set("Rotate", 90);
    let info = doc.add_object(dictionary! { "Title" => Object::string_literal("My trip") });
    doc.trailer.set("Info", info);
    let file = bytes(doc);
    let source = Source::from_bytes("a.pdf", shifted(&file, "endstream", b" "), None).unwrap();
    let mut d = Document::default();
    d.insert(0, &source);
    assert_eq!(d.pages[0].size(), (200.0, 300.0));
    // Other programs only take whole numbers there.
    assert_eq!(source.doc.get_dictionary(source.page_ids[0]).unwrap().get(b"Rotate").unwrap(), &Object::Integer(90));
    let saved = lopdf::Document::load_mem(&to_bytes(&d).unwrap()).unwrap();
    let info = saved.get_dictionary(saved.trailer.get(b"Info").unwrap().as_reference().unwrap()).unwrap();
    assert_eq!(info.get(b"Title").unwrap().as_str().unwrap(), b"My trip");
    assert_saved_as_shown(source, &open(file));
}

#[test]
fn what_was_deleted_doesnt_come_back() {
    let content = "0 0 1 rg 0 0 50 50 re f";
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        "<</Type/Pages/Count 1/Kids[3 0 R]>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R/Annots[5 0 R]>>".into(),
        format!("<</Length {}>>stream\n{content}\nendstream", content.len()),
        "<</Type/Annot/Subtype/Stamp/Rect[100 0 150 50]/AP<</N 6 0 R>>>>".into(),
        "<</Type/XObject/Subtype/Form/BBox[0 0 50 50]/Length 25>>stream\n1 0 0 rg 0 0 50 50 re f   \nendstream".into(),
    ];
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut list = String::from("xref\n0 7\n0000000000 65535 f \n");
    for (n, object) in objects.iter().enumerate() {
        list += &format!("{:010} 00000 n \n", file.len());
        file.extend(format!("{} 0 obj\n{object}\nendobj\n", n + 1).bytes());
    }
    let first = file.len();
    file.extend(format!("{list}trailer\n<</Size 7/Root 1 0 R>>\nstartxref\n{first}\n%%EOF\n").bytes());
    let color = |file: &[u8]| common::pixel(&draw(&open(file.to_vec()).pages[0], 1., None).unwrap(), 125., 75.);
    assert_eq!(color(&file), [255, 0, 0]);
    // The stamp was deleted later, but the page still mentions it.
    let second = file.len();
    file.extend(b"xref\n0 1\n0000000000 65535 f \n5 1\n0000000000 00001 f \n");
    file.extend(format!("trailer\n<</Size 7/Root 1 0 R/Prev {first}>>\nstartxref\n{second}\n%%EOF\n").bytes());
    assert_eq!(color(&file), [255; 3]);
    assert_saved_as_shown(Source::from_bytes("a.pdf", file.clone(), None).unwrap(), &open(file));
}

#[test]
fn ordinary_patterns_stay_as_they_are() {
    for (size, step) in [(10, 10), (10, 15), (40, 10), (10, 0)] {
        let (mut doc, _) = PdfBuilder::new().page(612.0, 792.0, "").finish();
        doc.add_object(Stream::new(
            dictionary! {
                "PatternType" => 1, "BBox" => [0, 0, size, size].map(Object::from).to_vec(),
                "XStep" => step, "YStep" => -step,
            },
            vec![],
        ));
        let file = bytes(doc);
        assert_eq!(*Source::from_bytes("a.pdf", file.clone(), None).unwrap().bytes, file, "{size}, {step}");
    }
}

#[test]
fn notices_signed_files() {
    let signature = |value: bool| {
        let (mut doc, _) = PdfBuilder::new().page(612.0, 792.0, "").finish();
        let mut field = dictionary! {
            "FT" => "Sig", "T" => Object::String(b"Signature1".to_vec(), StringFormat::Literal),
        };
        if value {
            let v = doc.add_object(dictionary! { "Type" => "Sig", "Filter" => "Adobe.PPKLite" });
            field.set("V", v);
        }
        let field = doc.add_object(field);
        doc.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => vec![field.into()] });
        Source::from_bytes("a.pdf", bytes(doc), None).unwrap().signed
    };
    assert!(signature(true));
    assert!(!signature(false), "an empty signature field isn't a signature");
}

#[test]
fn rejects_other_files() {
    for junk in [&b""[..], b"Dear Sir or Madam", b"%PDF-1.7\n", b"PK\x03\x04\0\0\0"] {
        let r = Source::from_bytes("notes.txt", junk.to_vec(), None);
        assert!(matches!(r, Err(OpenError::Unreadable(_))), "{junk:?}");
    }
}

#[test]
fn a_file_that_can_not_be_read_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("pdf-rust-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let why = |path: &std::path::Path| Source::open(path, None).err().unwrap().to_string();
    assert_eq!(why(&dir), "This is a folder. Add the files that are in it instead.");
    let path = dir.join("a.pdf");
    assert_eq!(why(&path), "The file isn't there any more.");
    std::fs::write(&path, simple("A", 1)).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o0)).unwrap();
    assert_eq!(why(&path), "You don't have permission to read it.");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The first bytes of files that Preview wrote.
#[test]
fn pictures_are_not_damaged_pdfs() {
    let open = |bytes: &[u8]| Source::from_bytes("a", bytes.to_vec(), None).err();
    for ours in [&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..], b"\xff\xd8\xff\xe0\0\x10JFIF\0"] {
        assert_eq!(open(ours), Some(OpenError::Picture), "{ours:?}");
    }
    let others = [
        &b"\0\0\0\x24ftypheic\0\0\0\0mif1MiPrmiafMiHB"[..],
        b"\0\0\0\x20ftypavif\0\0\0\0MiPravifmiafmif1",
        b"II*\0\x08\0\0\0\x0a\0",
        b"MM\0*\0\0\0\x08\0\x0a",
        b"GIF87a@\x000\0",
        b"GIF89a@\x000\0",
        b"RIFFN\0\0\0WEBPVP8 ",
        b"BM6$\0\0\0\0\0\x006\0\0\0",
    ];
    for other in others {
        assert_eq!(open(other), Some(OpenError::OtherPicture), "{other:?}");
    }
    // Films and sounds begin alike, and so do letters.
    for no_picture in [&b"\0\0\0\x18ftypmp42\0\0\0\0"[..], b"RIFFN\0\0\0WAVEfmt ", b"BMW, Munich 1972", b"BM"] {
        assert!(matches!(open(no_picture), Some(OpenError::Unreadable(_))), "{no_picture:?}");
    }
}

#[test]
fn decrypted_bytes_open_without_password() {
    let file = locked("owner", "user", Permissions::all());
    let s = Source::from_bytes("a.pdf", file, Some("user")).unwrap();
    let again = Source::from_bytes("b.pdf", s.bytes.to_vec(), None).unwrap();
    assert!(again.password.is_none() && !again.restricted);
    let page = again.doc.get_page_content(again.page_ids[0]);
    assert!(String::from_utf8_lossy(&page).contains("(Secret) Tj"));
}
