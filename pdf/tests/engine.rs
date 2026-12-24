//! pdfiumが必要。なければ `python tools/fetch_pdfium.py` で取得する。

use futures_executor::block_on;
use papermagi_pdf::{
    PdfEngine, PdfError,
    search::{SearchOptions, SearchText, compile},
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
