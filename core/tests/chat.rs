//! 本物と同じ形で応答するサーバーを立てて、通信を確かめる。

use papermagi_core::chat::{Delta, Finish, Message, Role, Server};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// 1回だけ応答し、届いたリクエストを返す。
async fn serve(parts: Vec<String>) -> (Server, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        let mut got = vec![];
        let mut buffer = [0; 4096];
        loop {
            let n = s.read(&mut buffer).await.unwrap();
            got.extend_from_slice(&buffer[..n]);
            let text = String::from_utf8_lossy(&got).to_lowercase();
            let Some((head, body)) = text.split_once("\r\n\r\n") else {
                continue;
            };
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .map_or(0, |l| l.parse::<usize>().unwrap());
            if body.len() >= length {
                break;
            }
        }
        for p in parts {
            s.write_all(p.as_bytes()).await.unwrap();
            s.flush().await.unwrap();
            tokio::task::yield_now().await;
        }
        String::from_utf8(got).unwrap()
    });
    let server = Server {
        url,
        model: "gemma".into(),
        key: Some("test-key".into()),
        progress: false,
    };
    (server, task)
}

#[tokio::test]
async fn answers_arrive_little_by_little() {
    let head = "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n";
    let chunk =
        |t: &str| format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{t}\"}}}}]}}\n\n");
    let parts = vec![
        head.into(),
        chunk("a"),
        chunk("b"),
        "data: [DONE]\n\n".into(),
    ];
    let (server, task) = serve(parts).await;
    let question = Message {
        role: Role::User,
        text: "why".into(),
    };
    let mut got = vec![];
    let finish = server
        .ask("PAPER", &[question], |d| got.push(d))
        .await
        .unwrap();
    assert_eq!(finish, Finish::Complete);
    assert_eq!(got, [Delta::Text("a".into()), Delta::Text("b".into())]);
    let request = task.await.unwrap();
    assert!(request.starts_with("POST /v1/chat/completions "));
    assert!(request.contains("Bearer test-key"));
    assert!(request.contains("PAPER") && request.contains("why"));
}

#[tokio::test]
async fn reports_what_the_server_says() {
    let body = r#"{"error":{"message":"model is missing"}}"#;
    let head = format!(
        "HTTP/1.1 404 Not Found\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let (server, _task) = serve(vec![head]).await;
    let e = server.models().await.unwrap_err().to_string();
    assert!(e.contains("model is missing"), "{e}");

    // 誰も待ち受けていない
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    drop(listener);
    let server = Server {
        url: url.clone(),
        ..Default::default()
    };
    let e = server.models().await.unwrap_err().to_string();
    assert!(e.contains(&url), "{e}");
}
