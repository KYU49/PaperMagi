//! 本物と同じ形で応答するサーバーを立てて、翻訳とダウンロードを確かめる。

use papermagi_core::{
    chat::Server,
    download::{Family, Kind, Model, find_models},
    model::Rect,
    repository::{Repository, layout},
    storage::local_fs::LocalFsBackend,
    translate::{Paragraph, Part, Translation, Translator},
};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use uuid::Uuid;

type Requests = Arc<Mutex<Vec<String>>>;

/// 届いたリクエストを `answer` に渡し、返ってきたものを送る。
async fn serve(answer: impl Fn(&str) -> Vec<u8> + Send + 'static) -> (String, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Requests::default();
    let log = requests.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut got = vec![];
            let mut buffer = [0; 4096];
            let text = loop {
                let n = s.read(&mut buffer).await.unwrap();
                got.extend_from_slice(&buffer[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else {
                    continue;
                };
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .map_or(0, |l| l.parse::<usize>().unwrap());
                if body.len() >= length {
                    break text;
                }
            };
            let _ = s.write_all(&answer(&text)).await;
            log.lock().unwrap().push(text);
        }
    });
    (url, requests)
}

fn response(status: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

#[tokio::test]
async fn translates_with_earlier_paragraphs() {
    let (url, requests) = serve(|r| {
        // 繰り返しが止まらなかったときは `length` で終わる
        let (text, finish) = match r {
            r if r.contains("loop") => ("ああああ", "length"),
            r if r.contains("second") => (" 二番目 ", "stop"),
            _ => ("一番目", "stop"),
        };
        let body =
            format!("{{\"choices\":[{{\"text\":\"{text}\",\"finish_reason\":\"{finish}\"}}]}}");
        response("200 OK", body.as_bytes())
    })
    .await;
    let server = Server {
        url: format!("{url}/v1"),
        ..Default::default()
    };
    let mut t = Translator::new(server, Family::Plamo);
    assert_eq!(t.translate("first").await.unwrap(), "一番目");
    assert_eq!(t.translate("second").await.unwrap(), "二番目");
    assert_eq!(t.translate("loop").await.unwrap(), "");
    let r = requests.lock().unwrap();
    assert!(r[0].starts_with("POST /v1/completions "));
    assert!(r[1].contains("first") && r[1].contains("一番目"));
    // 前の段落なしで、もう一度だけ試す
    assert_eq!(r.len(), 4);
    assert!(r[2].contains("二番目") && !r[3].contains("二番目"));
}

#[tokio::test]
async fn chat_models_get_earlier_paragraphs_as_a_conversation() {
    let (url, requests) = serve(|r| {
        let text = if r.contains("second") { "二" } else { "一" };
        let body = format!(
            "{{\"choices\":[{{\"message\":{{\"content\":\"{text}\"}},\"finish_reason\":\"stop\"}}]}}"
        );
        response("200 OK", body.as_bytes())
    })
    .await;
    let server = Server {
        url: format!("{url}/v1"),
        ..Default::default()
    };
    let mut t = Translator::new(server, Family::HyMt);
    assert_eq!(t.translate("first").await.unwrap(), "一");
    assert_eq!(t.translate("second").await.unwrap(), "二");
    let r = requests.lock().unwrap();
    assert!(r[1].starts_with("POST /v1/chat/completions "));
    let body = r[1].split_once("\r\n\r\n").unwrap().1;
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    let list = body["messages"].as_array().unwrap();
    let has = |i: usize, role: &str, text: &str| {
        assert_eq!(list[i]["role"], role);
        assert!(list[i]["content"].as_str().unwrap().ends_with(text));
    };
    assert_eq!(list.len(), 3);
    has(0, "user", "first");
    has(1, "assistant", "一");
    has(2, "user", "second");
}

#[tokio::test]
async fn download_resumes_and_is_checked() {
    let data: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect();
    let body = data.clone();
    let (url, requests) = serve(move |r| {
        let from = r.split("range: bytes=").nth(1).unwrap();
        let from: usize = from.split('-').next().unwrap().parse().unwrap();
        response("206 Partial Content", &body[from..])
    })
    .await;
    let leak = |s: String| -> &'static str { s.leak() };
    let mut model = Model {
        name: "test",
        kind: Kind::Translate(Family::HyMt),
        url: leak(format!("{url}/a/model.gguf")),
        size: data.len() as u64,
        sha256: leak(format!("{:x}", Sha256::digest(&data))),
    };
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().join("models");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("model.gguf.part"), &data[..100_000]).unwrap();
    let mut seen = vec![];
    let path = model.download(&dir, |n| seen.push(n)).await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert_eq!((seen[0], *seen.last().unwrap()), (100_000, 300_000));
    assert!(requests.lock().unwrap()[0].contains("bytes=100000-"));

    // 中身が違えば残さない
    std::fs::remove_file(&path).unwrap();
    model.sha256 = "0";
    assert!(model.download(&dir, |_| {}).await.is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn finds_models_one_folder_down() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("plamo");
    std::fs::create_dir(&sub).unwrap();
    let write = |path: &std::path::Path, architecture: &str, name: &str| {
        let mut data = b"GGUF....general.architecture\x08\0\0\0".to_vec();
        data.extend((architecture.len() as u64).to_le_bytes());
        data.extend(architecture.bytes().chain(name.bytes()));
        std::fs::write(path, data).unwrap();
    };
    let (plamo, hy) = (sub.join("a.gguf"), dir.path().join("c.gguf"));
    let gemma = dir.path().join("b.gguf");
    write(&plamo, "plamo3", "PLaMo Translate");
    write(&hy, "hunyuan-dense", "..Hy MT3 1.8B 1118..Hy-MT3..");
    write(&gemma, "gemma4", &"Gemma".repeat(20));
    // 使えないもの
    write(&sub.join("a.gguf.part"), "plamo3", "translate");
    write(&dir.path().join("mmproj.gguf"), "clip", "gemma4");
    write(&dir.path().join("mtp-gemma.gguf"), "gemma4", "");
    write(&dir.path().join("e.gguf"), "gemma-embedding", "gemma4");
    std::fs::write(dir.path().join("f.gguf"), b"GGUF").unwrap();
    assert_eq!(
        find_models(dir.path()),
        [
            (plamo, Kind::Translate(Family::Plamo)),
            (hy, Kind::Translate(Family::HyMt)),
            (gemma, Kind::Chat)
        ]
    );
    assert!(find_models(&dir.path().join("none")).is_empty());
}

#[tokio::test]
async fn saved_translation_can_be_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Repository::new(Arc::new(LocalFsBackend::new(dir.path()).unwrap()));
    let paper = Uuid::new_v4();
    assert!(Translation::load(&repo, paper).await.unwrap().is_none());
    let rect = Rect {
        x0: 1.0,
        y0: 2.0,
        x1: 3.0,
        y1: 4.0,
    };
    let part = Part {
        page: 2,
        rect,
        chars: 5,
    };
    let p = Paragraph {
        size: 9.5,
        parts: vec![part],
        source: "siRNA".into(),
        text: "訳文".into(),
    };
    let t = Translation::new(paper, Uuid::new_v4(), "plamo", vec![p]);
    t.save(&repo).await.unwrap();
    assert_eq!(Translation::load(&repo, paper).await.unwrap(), Some(t));
    let text = repo.text(&layout::translation(paper)).await.unwrap();
    assert_eq!(text.unwrap(), "\u{c}訳文\n\n");
}
