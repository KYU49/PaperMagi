use papermagi_core::{model::Protection, pdf::analyze};

fn load(name: &str) -> papermagi_core::pdf::PdfAnalysis {
    analyze(
        &std::fs::read(format!(
            "{}/tests/fixtures/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    )
}

#[test]
fn fingerprint_survives_annotation_and_resave_by_other_software() {
    let original = load("paper.pdf");
    assert!(original.content_fingerprint.is_some());
    assert_eq!(original.page_count, Some(2));
    for name in [
        "annotated_pypdf.pdf",
        "annotated_mupdf.pdf",
        "resaved_qpdf.pdf",
    ] {
        let a = load(name);
        assert_ne!(a.sha256, original.sha256, "{name}");
        assert_eq!(
            a.content_fingerprint, original.content_fingerprint,
            "{name}"
        );
    }
}

#[test]
fn owner_password_is_opened_with_empty_password() {
    let original = load("paper.pdf");
    for name in ["owner_locked.pdf", "owner_locked_rc4.pdf"] {
        let a = load(name);
        assert_eq!(a.protection, Protection::EmptyPassword, "{name}");
        assert_eq!(
            a.content_fingerprint, original.content_fingerprint,
            "{name}"
        );
        assert!(a.pages[0].contains("siRNA"), "{name}");
    }
}

#[test]
fn user_password_is_locked() {
    let a = load("user_locked.pdf");
    assert_eq!(
        (a.protection, a.content_fingerprint, a.pages.len()),
        (Protection::Locked, None, 0)
    );
}

#[test]
fn scans_with_different_images_differ() {
    assert_ne!(
        load("scan_red.pdf").content_fingerprint,
        load("scan_blue.pdf").content_fingerprint
    );
}

#[test]
fn broken_pdf_does_not_fail() {
    let a = analyze(b"%PDF-1.7 broken");
    assert_eq!((a.content_fingerprint, a.page_count), (None, None));
}
