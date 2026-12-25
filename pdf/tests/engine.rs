//! pdfiumが必要。なければ `python tools/fetch_pdfium.py` で取得する。

use futures_executor::block_on;
use papermagi_core::{
    annotations,
    model::{Annotation, AnnotationKind, AnnotationSet, AnnotationStorage, now},
};
use papermagi_pdf::{
    PdfEngine, PdfError,
    search::{SearchOptions, SearchText, compile},
    select,
};
use std::sync::LazyLock;

static ENGINE: LazyLock<PdfEngine> = LazyLock::new(|| PdfEngine::start().unwrap());

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../core/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// 保存先を切り替えて、もう一度始めたとき。
#[test]
fn starts_again() {
    LazyLock::force(&ENGINE);
    let again = PdfEngine::start().unwrap();
    let doc = block_on(again.open(fixture("paper.pdf"))).unwrap();
    assert_eq!(doc.info.pages.len(), 2);
}

#[test]
fn extracts_japanese_text_that_pdf_extract_cannot() {
    let pages = block_on(ENGINE.extract_text(fixture("japanese.pdf"))).unwrap();
    assert_eq!(pages[0].trim(), "遺伝子発現の解析と肝臓への送達");
}

#[test]
fn renders_and_finds_text() {
    block_on(async {
        let doc = ENGINE.open(fixture("paper.pdf")).await.unwrap();
        assert_eq!(doc.info.pages.len(), 2);
        let b = doc.render(0, 600).await.unwrap();
        assert_eq!(
            (b.width, b.bgra.len()),
            (600, (b.width * b.height * 4) as usize)
        );
        assert_eq!(&b.bgra[..4], [255; 4]);

        let text = SearchText::new(&doc.text(0).await.unwrap());
        let hits = text.find(&compile("sirna conjugates", SearchOptions::default()).unwrap());
        assert_eq!((hits.len(), hits[0].len()), (1, 1));
        // 文字の位置に、実際に黒い画素がある
        let (r, s) = (hits[0][0], 600.0 / doc.info.pages[0].width);
        let dark = |x: f32, y: f32| {
            let i = ((y * s) as u32 * b.width + (x * s) as u32) as usize * 4;
            b.bgra[i] < 128
        };
        let steps = |from: f32, len: f32| (0..40).map(move |i| from + len * i as f32 / 40.0);
        assert!(steps(r.y, r.height).any(|y| steps(r.x, r.width).any(|x| dark(x, y))));
        assert!(
            !steps(r.y + 40.0, r.height)
                .any(|y| steps(r.x, 20.0).any(|x| x < r.x - 1.0 && dark(x, y)))
        );
        assert!(doc.render(9, 100).await.is_err());
    });
}

#[test]
fn password_protection() {
    block_on(async {
        assert!(ENGINE.open(fixture("owner_locked.pdf")).await.is_ok());
        assert!(matches!(
            ENGINE.open(fixture("user_locked.pdf")).await,
            Err(PdfError::Locked)
        ));
        assert!(ENGINE.open(b"broken".to_vec()).await.is_err());
    });
}

/// ページの向きや切り取りによらず、選んだ文字の上に、書き込んだハイライトが重なること。
#[test]
fn highlights_land_on_the_selected_text() {
    block_on(async {
        for name in ["paper.pdf", "rotated.pdf", "owner_locked.pdf"] {
            let data = fixture(name);
            let doc = ENGINE.open(data.clone()).await.unwrap();
            for page in 0..doc.info.pages.len() {
                let size = doc.info.pages[page];
                let chars = doc.text(page).await.unwrap();
                let r = chars.iter().find_map(|c| c.rect).unwrap();
                let word = select::word(&chars, r.x + 1.0, r.y + 1.0).unwrap();
                let selected = select::select(&chars, word);
                let v = selected.rects[0];
                let pdf_rect = size.rect_to_pdf(&v);
                let back = size.rect_to_view(&pdf_rect);
                assert!((back.x - v.x).abs() < 0.1 && (back.y - v.y).abs() < 0.1);

                let file = uuid::Uuid::now_v7();
                let mut set = AnnotationSet::new(file);
                set.annotations.push(Annotation {
                    id: "a".into(),
                    file_id: file,
                    page: page as u32 + 1,
                    kind: AnnotationKind::Highlight {
                        quads: vec![pdf_rect],
                        text: selected.text.clone(),
                    },
                    color: "#FFE45C".into(),
                    note: String::new(),
                    storage: AnnotationStorage::Pdf,
                    waiting_for: None,
                    created_at: now(),
                    updated_at: now(),
                    deleted_at: None,
                    extra: Default::default(),
                });
                let out = annotations::write(&data, file, &set).unwrap().unwrap();
                let doc = ENGINE.open(out).await.unwrap();
                let b = doc.render(page, 1000).await.unwrap();
                let s = 1000.0 / size.width;
                let at = |x: f32, y: f32| {
                    let i = ((y * s) as u32 * b.width + (x * s) as u32) as usize * 4;
                    [b.bgra[i], b.bgra[i + 1], b.bgra[i + 2]]
                };
                let yellow = |p: [u8; 3]| p[2] > 200 && p[0] < 130 && p[1] > 180;
                // 四隅の内側は黄色、外側は白
                for (x, y) in [(v.x + 0.8, v.y + 0.8), (v.x + v.width - 0.8, v.y + 0.8)] {
                    assert!(yellow(at(x, y)), "{name} {page}: {:?}", at(x, y));
                }
                assert!(!yellow(at(v.x + 1.0, v.y - 2.0)), "{name} {page}");
                assert_eq!(select::text_in(&chars, &[v]), selected.text);
            }
        }
    });
}
