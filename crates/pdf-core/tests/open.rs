mod common;

use common::{PdfBuilder, bytes, simple, text_page};
use lopdf::{EncryptionState, EncryptionVersion, Object, Permissions, Stream, StringFormat, dictionary};
use pdf_core::{OpenError, Source};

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
    assert!(!s.had_password && !s.restricted && !s.signed);
}

#[test]
fn asks_for_password() {
    let file = locked("owner", "user", Permissions::all());
    let open = |p| Source::from_bytes("a.pdf", file.clone(), p);
    assert!(matches!(open(None), Err(OpenError::NeedsPassword)));
    assert!(matches!(open(Some("nope")), Err(OpenError::WrongPassword)));
    for right in ["user", "owner"] {
        let s = open(Some(right)).unwrap();
        assert!(s.had_password, "{right}");
        assert_eq!(s.page_ids.len(), 1);
    }
}

#[test]
fn notices_restricted_files() {
    let no_changes = Permissions::PRINTABLE | Permissions::COPYABLE;
    let s = Source::from_bytes("a.pdf", locked("owner", "", no_changes), None).unwrap();
    assert!(s.restricted && !s.had_password);
    let s = Source::from_bytes("a.pdf", locked("owner", "", Permissions::all()), None).unwrap();
    assert!(!s.restricted);
    // Whoever knows the owner password may change the file.
    let s = Source::from_bytes("a.pdf", locked("owner", "user", no_changes), Some("owner")).unwrap();
    assert!(!s.restricted);
    let s = Source::from_bytes("a.pdf", locked("owner", "user", no_changes), Some("user")).unwrap();
    assert!(s.restricted);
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
    for junk in [&b""[..], b"Dear Sir or Madam", b"%PDF-1.7\n", b"\x89PNG\r\n\x1a\n\0\0\0"] {
        let r = Source::from_bytes("notes.txt", junk.to_vec(), None);
        assert!(matches!(r, Err(OpenError::Unreadable(_))), "{junk:?}");
    }
}

#[test]
fn decrypted_bytes_open_without_password() {
    let file = locked("owner", "user", Permissions::all());
    let s = Source::from_bytes("a.pdf", file, Some("user")).unwrap();
    let again = Source::from_bytes("b.pdf", s.bytes.to_vec(), None).unwrap();
    assert!(!again.had_password && !again.restricted);
    let page = again.doc.get_page_content(again.page_ids[0]);
    assert!(String::from_utf8_lossy(&page).contains("(Secret) Tj"));
}
