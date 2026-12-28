mod common;

use common::{BLACK, PdfBuilder, WHITE, bytes, for_each_real_file, open, pixel, poppler_text, simple, text_page};
use lopdf::{Dictionary, Object, ObjectId, Stream, StringFormat, dictionary};
use pdf_core::{
    Document, Edit, Found, PageFonts, SaveOptions, Source, draw, save, to_bytes, to_bytes_with, write_file,
};
use std::{collections::HashSet, path::PathBuf};

fn text(s: &str) -> Object {
    Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
}

fn saved(d: &Document) -> lopdf::Document {
    lopdf::Document::load_mem(&to_bytes(d).unwrap()).unwrap()
}

/// Adds more files after the pages already there.
fn join(files: &[&[u8]]) -> Document {
    let mut d = Document::default();
    for (i, f) in files.iter().enumerate() {
        d.insert(usize::MAX, &Source::from_bytes(&format!("{i}.pdf"), f.to_vec(), None).unwrap());
    }
    d
}

fn dict<'a>(doc: &'a lopdf::Document, o: &'a Object) -> &'a Dictionary {
    doc.dereference(o).unwrap().1.as_dict().unwrap()
}

/// The page number a link or bookmark leads to, starting at 1.
fn target(doc: &lopdf::Document, d: &Dictionary) -> Option<usize> {
    let dest = d.get(b"Dest").or_else(|_| dict(doc, d.get(b"A")?).get(b"D")).ok()?;
    let page = doc.dereference(dest).ok()?.1.as_array().expect("destinations are written out").first()?;
    doc.page_iter().position(|p| page.as_reference().ok() == Some(p)).map(|p| p + 1)
}

fn annotations(doc: &lopdf::Document, page: usize) -> Vec<Dictionary> {
    let page = doc.get_dictionary(doc.page_iter().nth(page - 1).unwrap()).unwrap();
    let Ok(list) = page.get(b"Annots") else { return vec![] };
    doc.dereference(list).unwrap().1.as_array().unwrap().iter().map(|a| dict(doc, a).clone()).collect()
}

/// Bookmarks as "title>page", with children in brackets.
fn bookmarks(doc: &lopdf::Document) -> String {
    fn level(doc: &lopdf::Document, parent: &Dictionary) -> String {
        let (mut out, mut next) = (vec![], parent.get(b"First").ok());
        while let Some(item) = next {
            let item = dict(doc, item);
            let title = String::from_utf8_lossy(item.get(b"Title").unwrap().as_str().unwrap()).into_owned();
            let page = target(doc, item).map_or("-".into(), |p| p.to_string());
            let kids = level(doc, item);
            out.push(format!("{title}>{page}{}", if kids.is_empty() { kids } else { format!("({kids})") }));
            next = item.get(b"Next").ok();
        }
        out.join(" ")
    }
    doc.catalog().unwrap().get(b"Outlines").map_or(String::new(), |o| level(doc, dict(doc, o)))
}

/// Three pages. Page 1 links to page 3 directly, to page 2 by name in both the old and the new way,
/// and to a website. There are bookmarks for pages 1, 2 and 3.
fn linked() -> Vec<u8> {
    let mut b = PdfBuilder::new().font("F1", "Helvetica");
    for n in 1..=3 {
        b = b.page(612.0, 792.0, &text_page(&format!("Linked {n}")));
    }
    let (mut doc, pages) = b.finish();
    let at =
        |page: usize| -> Object { vec![pages[page - 1].into(), "XYZ".into(), 0.into(), 700.into(), 0.into()].into() };
    let link = |extra: Dictionary| {
        let mut d = dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![72.into(), 700.into(), 200.into(), 724.into()] };
        d.extend(&extra);
        d
    };
    let links = [
        dictionary! { "Dest" => at(3) },
        dictionary! { "Dest" => text("chapter") },
        dictionary! { "A" => dictionary! { "S" => "GoTo", "D" => "old" } },
        dictionary! { "A" => dictionary! { "S" => "URI", "URI" => text("https://example.com") } },
    ];
    let links: Vec<Object> = links.into_iter().map(|l| doc.add_object(link(l)).into()).collect();
    doc.get_dictionary_mut(pages[0]).unwrap().set("Annots", links);

    let leaf = doc.add_object(dictionary! {
        "Limits" => vec![text("a"), text("z")],
        "Names" => vec![text("chapter"), dictionary! { "D" => at(2) }.into()],
    });
    let (outline, part, section, last) =
        (doc.new_object_id(), doc.new_object_id(), doc.new_object_id(), doc.new_object_id());
    let items = [
        (outline, dictionary! { "First" => part, "Last" => last, "Count" => 2 }),
        (
            part,
            dictionary! { "Title" => text("Part"), "Parent" => outline, "Dest" => at(1), "Next" => last, "First" => section, "Last" => section, "Count" => -1 },
        ),
        (section, dictionary! { "Title" => text("Section"), "Parent" => part, "Dest" => text("chapter") }),
        (
            last,
            dictionary! { "Title" => text("End"), "Parent" => outline, "A" => dictionary! { "S" => "GoTo", "D" => at(3) }, "Prev" => part },
        ),
    ];
    for (id, d) in items {
        doc.set_object(id, d);
    }
    let catalog = doc.catalog_mut().unwrap();
    catalog.set("Names", dictionary! { "Dests" => dictionary! { "Kids" => vec![leaf.into()] } });
    catalog.set("Dests", dictionary! { "old" => at(2) });
    catalog.set("Outlines", outline);
    bytes(doc)
}

#[test]
fn merged_text_comes_out_in_order() {
    let mut d = join(&[&simple("Paris", 2), &simple("Rome", 2)]);
    d.insert(1, &Source::from_bytes("c", simple("Oslo", 2), None).unwrap());
    let out = to_bytes(&d).unwrap();
    assert_eq!(Source::from_bytes("out", out.clone(), None).unwrap().page_ids.len(), 6);
    let Some(text) = poppler_text(&out) else { return eprintln!("skipped: pdftotext isn't installed") };
    assert_eq!(text.split_whitespace().collect::<Vec<_>>().join(" "), "Paris 1 Oslo 1 Oslo 2 Paris 2 Rome 1 Rome 2");
}

#[test]
fn shared_objects_are_copied_once() {
    let mut b = PdfBuilder::new();
    let mut seed = 1u32;
    let noise = (0..200_000).map(|_| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    });
    let image = dictionary! {
        "Type" => "XObject", "Subtype" => "Image", "Width" => 500, "Height" => 400,
        "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8,
    };
    let image = b.doc.add_object(Stream::new(image, noise.collect()));
    for _ in 0..2 {
        b = b.page_with(500.0, 400.0, "q 500 0 0 400 0 0 cm /Im Do Q", |_, page| {
            page.set("Resources", dictionary! { "XObject" => dictionary! { "Im" => image } });
        });
    }
    let source = Source::from_bytes("a", b.build(), None).unwrap();
    let mut d = Document::default();
    d.insert(0, &source);
    d.insert(2, &source);
    let size = to_bytes(&d).unwrap().len();
    assert!((200_000..250_000).contains(&size), "{size}");
}

#[test]
fn links_and_bookmarks_survive_a_merge() {
    let out = saved(&join(&[&simple("First", 1), &linked(), &linked()]));
    for (page, first) in [(2, 2), (5, 5)] {
        let links = annotations(&out, page);
        assert_eq!(
            links.iter().map(|l| target(&out, l)).collect::<Vec<_>>(),
            [Some(first + 2), Some(first + 1), Some(first + 1), None]
        );
        assert_eq!(dict(&out, links[3].get(b"A").unwrap()).get(b"URI").unwrap(), &text("https://example.com"));
    }
    assert_eq!(bookmarks(&out), "Part>2(Section>3) End>4 Part>5(Section>6) End>7");
}

#[test]
fn links_to_removed_pages_are_dropped() {
    let mut d = join(&[&linked()]);
    d.remove(&[d.pages[2].id]);
    let out = saved(&d);
    assert_eq!(annotations(&out, 1).iter().map(|l| target(&out, l)).collect::<Vec<_>>(), [Some(2), Some(2), None]);
    assert_eq!(bookmarks(&out), "Part>1(Section>2)");
    let leftover = out.objects.values().filter_map(|o| o.as_stream().ok()).filter_map(|s| s.get_plain_content().ok());
    assert!(
        !leftover.into_iter().any(|c| String::from_utf8_lossy(&c).contains("Linked 3")),
        "removed pages must be gone"
    );
}

#[test]
fn a_heading_stays_while_something_under_it_does() {
    let mut d = join(&[&linked()]);
    d.remove(&[d.pages[0].id]);
    assert_eq!(bookmarks(&saved(&d)), "Part>-(Section>1) End>2");
}

/// One page with a filled-in text field and a two-button choice whose second button is on page 2.
fn form(value: &str) -> Vec<u8> {
    let (mut doc, pages) =
        PdfBuilder::new().font("F1", "Helvetica").page(300.0, 200.0, "").page(300.0, 200.0, "").finish();
    let fonts = dict(&doc, dict(&doc, &pages[0].into()).get(b"Resources").unwrap()).get(b"Font").unwrap().clone();
    let mut look = |content: String| {
        let d = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 100.into(), 20.into()],
            "Resources" => dictionary! { "Font" => fonts.clone() },
        };
        doc.add_object(Stream::new(d, content.into_bytes()))
    };
    let (written, on) = (look(format!("BT /F1 12 Tf 2 5 Td ({value}) Tj ET")), look("0 g 0 0 20 20 re f".into()));
    let widget = |page: usize, extra: Dictionary| {
        let mut d = dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "F" => 4, "P" => pages[page],
            "Rect" => vec![50.into(), 100.into(), 150.into(), 120.into()],
        };
        d.extend(&extra);
        d
    };
    let choice = doc.new_object_id();
    let name = doc.add_object(widget(0, dictionary! {
        "FT" => "Tx", "T" => text("name"), "V" => text(value), "DA" => text("/F1 12 Tf 0 g"), "AP" => dictionary! { "N" => written },
    }));
    let buttons = [0, 1].map(|page| {
        let look = dictionary! { "N" => dictionary! { "On" => on } };
        doc.add_object(widget(page, dictionary! { "Parent" => choice, "AS" => "On", "AP" => look }))
    });
    doc.set_object(
        choice,
        dictionary! { "FT" => "Btn", "T" => text("choice"), "Kids" => vec![buttons[0].into(), buttons[1].into()] },
    );
    doc.get_dictionary_mut(pages[0]).unwrap().set("Annots", vec![name.into(), buttons[0].into()]);
    doc.get_dictionary_mut(pages[1]).unwrap().set("Annots", vec![Object::from(buttons[1])]);
    doc.catalog_mut().unwrap().set("AcroForm", dictionary! {
        "Fields" => vec![name.into(), choice.into()], "DR" => dictionary! { "Font" => fonts }, "DA" => text("/F1 0 Tf 0 g"),
    });
    bytes(doc)
}

fn fields(doc: &lopdf::Document) -> Vec<(String, Dictionary)> {
    let form = dict(doc, doc.catalog().unwrap().get(b"AcroForm").unwrap());
    let fields = doc.dereference(form.get(b"Fields").unwrap()).unwrap().1.as_array().unwrap();
    let name = |d: &Dictionary| String::from_utf8_lossy(d.get(b"T").unwrap().as_str().unwrap()).into_owned();
    fields.iter().map(|f| (name(dict(doc, f)), dict(doc, f).clone())).collect()
}

#[test]
fn the_same_file_twice_keeps_its_fields_apart() {
    let source = Source::from_bytes("a", form("Ann"), None).unwrap();
    let mut again = Document::default();
    again.insert(0, &source);
    again.insert(2, &source);
    for (d, values) in [(again, ["Ann", "Ann"]), (join(&[&form("Ann"), &form("Bo")]), ["Ann", "Bo"])] {
        let out = saved(&d);
        let fields = fields(&out);
        assert_eq!(fields.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["name", "choice", "name_2", "choice_2"]);
        assert_eq!([&fields[0].1, &fields[2].1].map(|f| f.get(b"V").unwrap().clone()), values.map(text));
        let pages: Vec<ObjectId> = out.page_iter().collect();
        for (i, page) in pages.iter().enumerate() {
            for a in annotations(&out, i + 1) {
                assert_eq!(a.get(b"P").unwrap().as_reference().unwrap(), *page);
            }
        }
        for (field, first) in [(1, 0), (3, 2)] {
            let kids = fields[field].1.get(b"Kids").unwrap().as_array().unwrap();
            let on: Vec<_> = kids.iter().map(|k| dict(&out, k).get(b"P").unwrap().as_reference().unwrap()).collect();
            assert_eq!(on, pages[first..first + 2]);
        }
    }
}

#[test]
fn fields_on_removed_pages_go_with_them() {
    let mut d = join(&[&form("Ann")]);
    d.remove(&[d.pages[0].id]);
    let out = saved(&d);
    let fields = fields(&out);
    assert_eq!(fields.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["choice"]);
    assert_eq!(fields[0].1.get(b"Kids").unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn a_signature_keeps_its_look_but_not_its_claim() {
    let (mut doc, pages) = PdfBuilder::new().page(300.0, 200.0, "").finish();
    let look = dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 100.into(), 20.into()] };
    let look = doc.add_object(Stream::new(look, b"0 g 0 0 100 20 re f".to_vec()));
    let value = doc.add_object(dictionary! { "Type" => "Sig", "Contents" => text("secret bytes") });
    let field = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Sig", "T" => text("Signature"), "V" => value, "F" => 132,
        "Rect" => vec![50.into(), 100.into(), 150.into(), 120.into()], "AP" => dictionary! { "N" => look },
    });
    doc.get_dictionary_mut(pages[0]).unwrap().set("Annots", vec![Object::from(field)]);
    doc.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => vec![field.into()], "SigFlags" => 3 });
    let before = join(&[&bytes(doc)]);
    assert!(before.pages[0].source.signed);
    let after = open(to_bytes(&before).unwrap());
    assert!(!after.pages[0].source.signed);
    let picture = draw(&after.pages[0], 1.0, None).unwrap();
    assert_eq!(pixel(&picture, 100.0, 90.0), BLACK);
    assert!(picture.bgra == draw(&before.pages[0], 1.0, None).unwrap().bgra);
}

#[test]
fn hidden_layers_stay_hidden() {
    let layered = |settings: fn(ObjectId, ObjectId) -> Dictionary| {
        let mut b = PdfBuilder::new();
        let shown = b.doc.add_object(dictionary! { "Type" => "OCG", "Name" => text("Shown") });
        let hidden = b.doc.add_object(dictionary! { "Type" => "OCG", "Name" => text("Hidden") });
        let content = "0 g /OC /A BDC 10 10 30 30 re f EMC /OC /B BDC 60 10 30 30 re f EMC";
        let b = b.page_with(100.0, 50.0, content, |_, page| {
            let layers = dictionary! { "A" => shown, "B" => hidden };
            page.set("Resources", dictionary! { "Properties" => layers });
        });
        let (mut doc, _) = b.finish();
        let layers = dictionary! { "OCGs" => vec![shown.into(), hidden.into()], "D" => settings(shown, hidden) };
        doc.catalog_mut().unwrap().set("OCProperties", layers);
        bytes(doc)
    };
    let off = layered(|_, hidden| dictionary! { "OFF" => vec![Object::from(hidden)] });
    let on = layered(|shown, _| dictionary! { "BaseState" => "OFF", "ON" => vec![Object::from(shown)] });
    let d = open(to_bytes(&join(&[&off, &simple("Plain", 1), &on])).unwrap());
    for page in [0, 2] {
        let b = draw(&d.pages[page], 1.0, None).unwrap();
        assert_eq!((pixel(&b, 25.0, 25.0), pixel(&b, 75.0, 25.0)), (BLACK, WHITE), "page {page}");
    }
}

#[test]
fn a_file_knows_whether_others_changed_it() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("stamp");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("a.pdf");
    let _ = std::fs::remove_file(&path);
    let mine = b"what this program wrote";
    let stamp = write_file(&path, mine).unwrap();
    assert_eq!(stamp.check(&path), Found::Same);
    let date = std::fs::metadata(&path).unwrap().modified().unwrap();
    let touch = |seconds| {
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(date + std::time::Duration::from_secs(seconds)).unwrap();
    };
    // Only the date is another one. Drives in a network do that by themselves.
    touch(10);
    assert_eq!(stamp.check(&path), Found::Same);
    std::fs::write(&path, b"what that program wrote").unwrap();
    touch(10);
    assert_eq!(stamp.check(&path), Found::Changed);
    // Some drives count in whole seconds, so the date alone doesn't tell.
    std::fs::write(&path, b"something longer than before").unwrap();
    touch(0);
    assert_eq!(stamp.check(&path), Found::Changed);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(stamp.check(&path), Found::Gone);
    // It may come back the way it was, for example from the trash.
    std::fs::write(&path, mine).unwrap();
    assert_eq!(stamp.check(&path), Found::Same);
    // What's there can't be read, so nobody knows.
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    assert_eq!(stamp.check(&path), Found::Changed);
}

#[test]
fn attachments_survive_a_merge() {
    let with_file = |content: &str| {
        let (mut doc, _) = PdfBuilder::new().page(100.0, 100.0, "").finish();
        let data = doc.add_object(Stream::new(dictionary! { "Type" => "EmbeddedFile" }, content.as_bytes().to_vec()));
        let file = doc.add_object(
            dictionary! { "Type" => "Filespec", "F" => text("invoice.xml"), "EF" => dictionary! { "F" => data } },
        );
        let files = dictionary! { "Names" => vec![text("invoice.xml"), file.into()] };
        let script = dictionary! { "S" => "JavaScript", "JS" => text("function total() {}") };
        let scripts = dictionary! { "Names" => vec![text("total"), script.into()] };
        let names = dictionary! { "EmbeddedFiles" => files, "JavaScript" => scripts };
        doc.catalog_mut().unwrap().set("Names", names);
        bytes(doc)
    };
    let d = join(&[&with_file("<one/>"), &with_file("<two/>")]);
    let out = saved(&d);
    let names = dict(&out, out.catalog().unwrap().get(b"Names").unwrap());
    let list = dict(&out, names.get(b"EmbeddedFiles").unwrap()).get(b"Names").unwrap().as_array().unwrap();
    let mut found: Vec<_> = list
        .chunks(2)
        .map(|pair| {
            let file = dict(&out, dict(&out, &pair[1]).get(b"EF").unwrap()).get(b"F").unwrap();
            let data = out.dereference(file).unwrap().1.as_stream().unwrap().get_plain_content().unwrap();
            (pair[0].as_str().unwrap().to_vec(), String::from_utf8(data).unwrap())
        })
        .collect();
    assert!(found[0].0 < found[1].0, "names must be sorted and different");
    found.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!([&found[0].1, &found[1].1], ["<one/>", "<two/>"]);

    // All pages are the whole document.
    let all: Vec<_> = d.pages.iter().map(|page| page.id).collect();
    let out = saved(&d.only(&all));
    assert!(dict(&out, out.catalog().unwrap().get(b"Names").unwrap()).has(b"EmbeddedFiles"));
    // Whoever gets a single page doesn't get them. Nothing in the window says that they're there.
    let out = saved(&d.only(&[d.pages[0].id]));
    let names = dict(&out, out.catalog().unwrap().get(b"Names").unwrap());
    assert!(!names.has(b"EmbeddedFiles") && names.has(b"JavaScript"));
    let is_file = |object: &Object| object.as_dict().is_ok_and(|d| d.has(b"EF") || d.has_type(b"Filespec"));
    assert!(!out.objects.values().any(is_file));
}

#[test]
fn rotation_and_inherited_settings_are_saved() {
    let (mut doc, pages) =
        PdfBuilder::new().font("F1", "Helvetica").page(612.0, 792.0, &text_page("Inherited")).finish();
    let page = doc.get_dictionary_mut(pages[0]).unwrap();
    let (parent, size, resources) = (
        page.get(b"Parent").unwrap().as_reference().unwrap(),
        page.remove(b"MediaBox").unwrap(),
        page.remove(b"Resources").unwrap(),
    );
    let tree = doc.get_dictionary_mut(parent).unwrap();
    tree.set("MediaBox", size);
    tree.set("Resources", resources);
    tree.set("Rotate", 180);
    let mut d = join(&[&bytes(doc)]);
    d.rotate(&[d.pages[0].id], -1);
    let before = draw(&d.pages[0], 1.0, None).unwrap();
    let after = draw(&open(to_bytes(&d).unwrap()).pages[0], 1.0, None).unwrap();
    assert_eq!((after.width, after.height), (792, 612));
    assert!(before.bgra == after.bgra && before.bgra.contains(&0));
}

#[test]
fn newer_files_stay_newer() {
    let file = |version: &&str| {
        let (mut doc, _) = PdfBuilder::new().page(100.0, 100.0, "").finish();
        doc.version = version.to_string();
        common::bytes(doc)
    };
    // There's no version 9.9, so that file is only damaged.
    let cases: [(&[&str], &str); 5] =
        [(&["1.4"], "1.7"), (&["1.4", "2.0"], "2.0"), (&["2.0", "1.3"], "2.0"), (&["9.9"], "1.7"), (&["17"], "1.7")];
    for (versions, wanted) in cases {
        let files: Vec<_> = versions.iter().map(file).collect();
        let d = join(&files.iter().map(|f| &f[..]).collect::<Vec<_>>());
        assert_eq!(saved(&d).version, wanted, "{versions:?}");
        let how = SaveOptions { password: Some("open me".into()), ..Default::default() };
        let locked = lopdf::Document::load_mem(&to_bytes_with(&d, &how).unwrap()).unwrap();
        assert_eq!(locked.version, wanted, "{versions:?} with a password");
    }
}

#[test]
fn title_and_author_come_from_the_first_file() {
    let titled = |title: &str| {
        let (mut doc, _) = PdfBuilder::new().page(100.0, 100.0, "").finish();
        let info = doc.add_object(dictionary! { "Title" => text(title), "Author" => text("Ann") });
        doc.trailer.set("Info", info);
        bytes(doc)
    };
    let out = saved(&join(&[&titled("One"), &titled("Two")]));
    let info = dict(&out, out.trailer.get(b"Info").unwrap());
    assert_eq!((info.get(b"Title").unwrap(), info.get(b"Author").unwrap()), (&text("One"), &text("Ann")));
}

#[test]
fn very_long_bookmark_lists_and_loops_are_fine() {
    let (mut doc, pages) = PdfBuilder::new().page(100.0, 100.0, "").finish();
    let ids: Vec<ObjectId> = (0..20_000).map(|_| doc.new_object_id()).collect();
    for (i, &id) in ids.iter().enumerate() {
        let mut item = dictionary! { "Title" => text(&i.to_string()), "Dest" => vec![pages[0].into(), "Fit".into()] };
        // The last one points back to the first, as damaged files sometimes do.
        item.set("Next", ids[(i + 1) % ids.len()]);
        doc.set_object(id, item);
    }
    doc.catalog_mut().unwrap().set("Outlines", dictionary! { "First" => ids[0], "Last" => ids[19_999] });
    let out = saved(&join(&[&bytes(doc)]));
    assert_eq!(bookmarks(&out).split(' ').count(), 20_000);
}

/// Three pages that share their list of pictures and fonts, the way many programs write them. Each page shows
/// its own picture, which has the page's number in it, and the first one also shows one within a drawing that
/// has no list of its own.
fn sharing(how: &str) -> Vec<u8> {
    let content = |n: usize, more: &str| {
        format!("q 50 0 0 50 100 {} cm /P{n} Do Q {more} BT /F{n} 24 Tf 72 700 Td (Only {n}) Tj ET", 100 * n)
    };
    let (mut doc, pages) = PdfBuilder::new()
        .page(300., 800., &content(1, "/X Do"))
        .page(300., 800., &content(2, "/Area gs"))
        .page(300., 800., &content(3, ""))
        .finish();
    let mut picture = |n: u8| {
        let dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1, "BitsPerComponent" => 8,
            "ColorSpace" => "DeviceGray",
        };
        doc.add_object(Stream::new(dict, vec![n]))
    };
    let pictures = dictionary! { "P1" => picture(1), "P2" => picture(2), "P3" => picture(3), "Q" => picture(4) };
    let mut fonts = Dictionary::new();
    for (n, base) in ["Helvetica", "Courier", "Times-Roman"].into_iter().enumerate() {
        let font = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => base };
        fonts.set(format!("F{}", n + 1), doc.add_object(font));
    }
    let form = dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 300.into(), 800.into()] };
    let mut drawings = pictures;
    drawings.set("X", doc.add_object(Stream::new(form, b"q 50 0 0 50 200 400 cm /Q Do Q".to_vec())));
    let settings = dictionary! { "Area" => doc.add_object(dictionary! { "Type" => "ExtGState", "ca" => 0.5 }) };
    let mut all = dictionary! { "Font" => fonts, "XObject" => drawings.clone(), "ExtGState" => settings };
    let list = match how {
        "one list" => Some(doc.add_object(all).into()),
        "shared parts" => {
            all.set("XObject", doc.add_object(drawings));
            Some(Object::Dictionary(all))
        }
        _ => {
            let tree = doc.catalog().unwrap().get(b"Pages").unwrap().as_reference().unwrap();
            doc.get_dictionary_mut(tree).unwrap().set("Resources", all);
            None
        }
    };
    for page in pages {
        let page = doc.get_dictionary_mut(page).unwrap();
        page.remove(b"Resources");
        if let Some(list) = &list {
            page.set("Resources", list.clone());
        }
    }
    bytes(doc)
}

/// What's in the pictures of a file.
fn pictures(doc: &lopdf::Document) -> Vec<Vec<u8>> {
    let streams = doc.objects.values().filter_map(|o| o.as_stream().ok());
    let pictures = streams.filter(|s| s.dict.get(b"Subtype").is_ok_and(|t| t.as_name().is_ok_and(|t| t == b"Image")));
    let mut found: Vec<_> = pictures.map(|s| s.content.clone()).collect();
    found.sort();
    found
}

#[test]
fn a_page_brings_only_what_it_uses() {
    for how in ["one list", "shared parts", "inherited"] {
        let all = open(sharing(how));
        let new = saved(&all);
        assert_eq!(pictures(&new), [[1], [2], [3], [4]], "{how}");
        if how == "one list" {
            // With all pages there, they can go on sharing it.
            let list = |page| new.get_dictionary(page).unwrap().get(b"Resources").unwrap().as_reference().unwrap();
            assert_eq!(new.page_iter().map(list).collect::<HashSet<_>>().len(), 1);
        }
        for (n, own) in [vec![vec![1], vec![4]], vec![vec![2]], vec![vec![3]]].into_iter().enumerate() {
            let one = all.only(&[all.pages[n].id]);
            let new = saved(&one);
            assert_eq!(pictures(&new), own, "{how}, page {}", n + 1);
            if how != "shared parts" {
                let fonts = new.objects.values().filter(|o| o.as_dict().is_ok_and(|d| d.has_type(b"Font")));
                assert_eq!(fonts.count(), 1, "{how}, page {}", n + 1);
            }
            let again = open(to_bytes(&one).unwrap());
            let look = |page| draw(page, 1.0, None).unwrap().bgra;
            assert!(look(&again.pages[0]) == look(&all.pages[n]), "{how}, page {}", n + 1);
        }
        // Changes bring along what they need, such as a font for letters that the old one doesn't have.
        let page = &all.pages[1];
        let (fonts, mut text) = (PageFonts::new(&page.source, page.index), (*page.boxes()[0].text).clone());
        fonts.type_in(&mut text, 0..4, "Тільки", None);
        let mut one = all.only(&[page.id]);
        one.set_edit(page.id, None, Some(Edit::Text(text)));
        let file = to_bytes(&one).unwrap();
        assert_eq!(pictures(&lopdf::Document::load_mem(&file).unwrap()), [[2]], "{how}");
        let again = PageFonts::new(&open(file).pages[0].source, 0);
        let seen = again.text().letters.iter().filter(|l| l.visible).map(|l| &*l.text).collect::<String>();
        assert_eq!(seen, "Тільки 2", "{how}");
    }
}

#[test]
fn a_list_of_its_own_stays_as_it_is() {
    let own = PdfBuilder::new().font("F1", "Helvetica").font("F2", "Courier").page(300., 300., &text_page("Hi"));
    let all = open(own.page(300., 300., "").build());
    let new = saved(&all.only(&[all.pages[0].id]));
    let page = new.get_dictionary(new.page_iter().next().unwrap()).unwrap();
    let list = page.get(b"Resources").unwrap().as_dict().unwrap().get(b"Font").unwrap().as_dict().unwrap();
    assert!(list.has(b"F1") && list.has(b"F2"));
}

#[test]
fn a_page_keeps_what_it_needs() {
    let stream = |dict: Dictionary, content: &str| Stream::new(dict, content.as_bytes().to_vec());
    let form = || dictionary! { "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 200.into(), 200.into()] };
    let red = "/Red cs 1 scn 20 20 100 100 re f";
    // What's on the page, and what's drawn on it as a note.
    let cases = [
        ("a colour", red, None),
        ("a picture in the instructions", "q 100 0 0 100 20 20 cm BI /W 1 /H 1 /BPC 8 /CS /Red ID \u{7f} EI Q", None),
        ("a colour that replaces another", "1 0 0 rg 20 20 100 100 re f", None),
        ("a drawing", "/Drawing Do", None),
        ("a drawing that says what's visible", "/Half gs 0 0 1 rg 20 20 100 100 re f", None),
        ("letters that are drawings", "BT /Drawn 100 Tf 20 20 Td (a) Tj ET", None),
        ("a note", "", Some(false)),
        ("a note with states", "", Some(true)),
        ("something that can't be read", "/Red cs 1 scn 20 20 100 100 re f >> /Blue cs 1 scn 0 0 9 9 re f", None),
    ];
    for (what, content, note) in cases {
        let (mut doc, pages) = PdfBuilder::new().page(200., 200., content).page(200., 200., "").finish();
        let tint = |c1: Vec<Object>| {
            let start: Vec<Object> = vec![0.into(); 3];
            let way = dictionary! { "FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "N" => 1, "C0" => start, "C1" => c1 };
            Object::from(vec!["Separation".into(), "Ink".into(), "DeviceRGB".into(), way.into()])
        };
        let (red_ink, blue_ink) = (tint(vec![1.into(), 0.into(), 0.into()]), tint(vec![0.into(), 0.into(), 1.into()]));
        let usual =
            dictionary! { "WhitePoint" => vec![0.95.into(), 1.into(), 1.09.into()], "Gamma" => vec![3.into(); 3] };
        let colors = dictionary! {
            "Red" => red_ink, "Blue" => blue_ink, "DefaultRGB" => vec!["CalRGB".into(), usual.into()],
        };
        // It shows itself, too, which has to end somewhere.
        let drawing = doc.add_object(stream(form(), &format!("{red} /Drawing Do")));
        let mut group = form();
        group.set("Group", dictionary! { "S" => "Transparency", "CS" => "DeviceRGB" });
        let shows = doc.add_object(stream(group, "/Red cs 1 scn 20 20 50 100 re f"));
        let letter = doc.add_object(stream(Dictionary::new(), "1000 0 d0 /Red cs 1 scn 0 0 900 900 re f"));
        let drawn = dictionary! {
            "Type" => "Font", "Subtype" => "Type3", "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
            "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
            "CharProcs" => dictionary! { "a" => letter }, "FirstChar" => 97, "LastChar" => 97, "Widths" => vec![1000.into()],
            "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => vec![97.into(), "a".into()] },
        };
        let list = dictionary! {
            "ColorSpace" => colors, "XObject" => dictionary! { "Drawing" => drawing },
            "ExtGState" => dictionary! { "Half" => dictionary! { "SMask" => dictionary! { "S" => "Luminosity", "G" => shows } } },
            "Font" => dictionary! { "Drawn" => drawn },
        };
        let list = doc.add_object(list);
        for page in &pages {
            doc.get_dictionary_mut(*page).unwrap().set("Resources", list);
        }
        if let Some(has_states) = note {
            let look: Object = if has_states { dictionary! { "On" => drawing }.into() } else { drawing.into() };
            let note = dictionary! {
                "Type" => "Annot", "Subtype" => "Stamp", "Rect" => vec![0.into(), 0.into(), 200.into(), 200.into()],
                "AS" => "On", "AP" => dictionary! { "N" => look },
            };
            doc.get_dictionary_mut(pages[0]).unwrap().set("Annots", vec![note.into()]);
        }
        let all = open(bytes(doc));
        let look = |page| draw(page, 1.0, None).unwrap();
        let before = look(&all.pages[0]);
        assert_ne!(pixel(&before, 45.0, 120.0), WHITE, "{what} isn't shown at all");
        let file = to_bytes(&all.only(&[all.pages[0].id])).unwrap();
        let new = lopdf::Document::load_mem(&file).unwrap();
        assert!(look(&open(file).pages[0]).bgra == before.bgra, "{what} is lost");
        // Other programs may understand more of it, and some colours are used without being named.
        let page = new.get_dictionary(new.page_iter().next().unwrap()).unwrap();
        let colors = dict(&new, dict(&new, page.get(b"Resources").unwrap()).get(b"ColorSpace").unwrap());
        assert!(colors.has(b"DefaultRGB"), "{what}");
        let is_sure = !["can't be read", "in the instructions", "letters"].iter().any(|part| what.contains(part));
        assert_eq!(colors.has(b"Blue"), !is_sure, "{what}");
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn saves_over_the_file_that_is_open() {
    let path = folder("over").join("a.pdf");
    std::fs::write(&path, simple("Open", 2)).unwrap();
    let mut d = Document::default();
    d.insert(0, &Source::open(&path, None).unwrap());
    d.remove(&[d.pages[0].id]);
    save(&d, &path).unwrap();
    assert_eq!(Source::open(&path, None).unwrap().page_ids.len(), 1);
    assert!(draw(&d.pages[0], 1.0, None).is_ok(), "the open document still works");
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "nothing is left behind");
}

/// Tags and comments aren't inside the file, but they belong to it.
#[test]
fn a_save_keeps_what_the_finder_knows() {
    use std::os::{darwin::fs::FileTimesExt, unix::fs::PermissionsExt};
    let path = folder("tags").join("a.pdf");
    std::fs::write(&path, "the old file").unwrap();
    let tag = "com.apple.metadata:_kMDItemUserTags";
    xattr::set(&path, tag, b"bplist00\xa1\x01VTravel").unwrap();
    xattr::set(&path, "com.apple.metadata:kMDItemFinderComment", b"For Lisbon").unwrap();
    // The Mac's own notes about a file are about this very one.
    xattr::set(&path, "com.apple.test#N", b"old").unwrap();
    let created = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let times = std::fs::FileTimes::new().set_created(created).set_modified(created);
    std::fs::File::options().write(true).open(&path).unwrap().set_times(times).unwrap();
    // Nobody else may read it, and it can't be written to.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();

    save(&join(&[&simple("New", 1)]), &path).unwrap();
    assert_eq!(xattr::get(&path, tag).unwrap().unwrap(), b"bplist00\xa1\x01VTravel");
    assert_eq!(xattr::get(&path, "com.apple.metadata:kMDItemFinderComment").unwrap().unwrap(), b"For Lisbon");
    assert_eq!(xattr::get(&path, "com.apple.test#N").unwrap(), None);
    let about = std::fs::metadata(&path).unwrap();
    assert_eq!((about.created().unwrap(), about.permissions().mode() & 0o777), (created, 0o400));
    assert!(about.modified().unwrap().elapsed().unwrap().as_secs() < 60);
}

#[test]
fn names_can_be_as_long_as_the_mac_allows() {
    let dir = folder("long");
    for name in ["a".repeat(251), "é".repeat(100), "北京".repeat(41)] {
        let path = dir.join(name + ".pdf");
        for _ in 0..2 {
            save(&join(&[&simple("New", 1)]), &path).unwrap();
        }
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
}

#[test]
fn a_failed_save_leaves_the_old_file_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("failed");
    let path = dir.join("a.pdf");
    std::fs::write(&path, "the old file").unwrap();
    let lock = |mode| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
    lock(0o555);
    let result = save(&join(&[&simple("New", 1)]), &path);
    lock(0o755);
    assert!(result.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "the old file");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    assert!(save(&Document::default(), &path).is_err(), "an empty document isn't a PDF");
    // A folder can't be replaced by a file. That only turns out at the end.
    std::fs::create_dir(dir.join("Folder")).unwrap();
    assert!(save(&join(&[&simple("New", 1)]), &dir.join("Folder")).is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
}

/// It says what's wrong and what to do, instead of "Operation not permitted (os error 1)".
#[test]
fn a_failed_save_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("why");
    let path = dir.join("a.pdf");
    std::fs::write(&path, "the old file").unwrap();
    let why = |path: &std::path::Path| save(&join(&[&simple("New", 1)]), path).unwrap_err().to_string();
    assert_eq!(why(&dir.join("gone").join("a.pdf")), "The folder isn't there any more. Save it somewhere else.");
    // The Finder can lock files and folders.
    for (locked, name) in [(&path, "a.pdf"), (&dir, "why")] {
        let set =
            |flag| assert!(std::process::Command::new("chflags").arg(flag).arg(locked).status().unwrap().success());
        set("uchg");
        let said = why(&path);
        set("nouchg");
        let to_do = "Unlock it in the Finder with File > Get Info, or save it somewhere else.";
        assert_eq!(said, format!("“{name}” is locked. {to_do}"));
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let said = why(&path);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(said, "You don't have permission to write there. Save it somewhere else.");
}

#[test]
fn a_link_to_a_file_stays_one() {
    let dir = folder("link");
    let (path, link) = (dir.join("a.pdf"), dir.join("Shortcut.pdf"));
    std::fs::write(&path, "the old file").unwrap();
    std::os::unix::fs::symlink("a.pdf", &link).unwrap();
    save(&join(&[&simple("New", 1)]), &link).unwrap();
    assert_eq!(std::fs::read_link(&link).unwrap(), PathBuf::from("a.pdf"));
    assert!(Source::open(&path, None).is_ok());
}

#[test]
fn pages_look_the_same_after_saving() {
    for_each_real_file(|_, file| {
        let source = Source::from_bytes("real", file, None).map_err(|e| e.to_string())?;
        let mut d = Document::default();
        d.insert(0, &source);
        d.pages.truncate(12);
        let out = to_bytes(&d).map_err(|e| e.to_string())?;
        let after = open(out);
        if after.pages.len() != d.pages.len() {
            return Err(format!("{} pages became {}", d.pages.len(), after.pages.len()));
        }
        for (i, (a, b)) in d.pages.iter().zip(&after.pages).enumerate() {
            let (a, b) =
                (draw(a, 1.0, None).map_err(|e| e.to_string())?, draw(b, 1.0, None).map_err(|e| e.to_string())?);
            if (a.width, a.height) != (b.width, b.height) || a.bgra != b.bgra {
                return Err(format!("page {} looks different", i + 1));
            }
        }
        Ok(())
    });
}
