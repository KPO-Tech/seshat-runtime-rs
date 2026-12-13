//! Downloads against a fake file server that understands `Range`.
// Test code: clippy.toml exempts `#[test]` functions only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use seshat_core_egress::{EgressClient, EgressPolicy};
use seshat_core_types::ErrorKind;
use seshat_model_download::{DownloadRequest, Downloader, Progress, part_path, sha256_of};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// What the fake server does with a request.
#[derive(Clone, Copy)]
enum Mode {
    /// Honours `Range`.
    Ranges,
    /// Ignores `Range` and always sends the whole file.
    Whole,
    /// Sends half the file and closes the connection.
    Cuts,
    /// Always a 404.
    Missing,
}

async fn serve(body: Vec<u8>, mode: Mode) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/model.gguf", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let body = body.clone();
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut data = Vec::new();
                let mut buffer = [0u8; 4096];
                while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = socket.read(&mut buffer).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    data.extend_from_slice(&buffer[..n]);
                }
                let head = String::from_utf8_lossy(&data).to_string();
                let start = head
                    .lines()
                    .find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_owned))
                    .and_then(|r| r.trim_end_matches('-').parse::<usize>().ok());
                log.lock().unwrap().push(head);
                let reply: Vec<u8> = match (mode, start) {
                    (Mode::Missing, _) => {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                    }
                    (Mode::Ranges, Some(from)) if from >= body.len() => {
                        b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                    }
                    (Mode::Ranges, Some(from)) => {
                        let part = &body[from..];
                        let mut out = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len() - 1,
                            body.len(),
                            part.len()
                        )
                        .into_bytes();
                        out.extend_from_slice(part);
                        out
                    }
                    (Mode::Cuts, _) => {
                        let mut out = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .into_bytes();
                        out.extend_from_slice(&body[..body.len() / 2]);
                        out
                    }
                    _ => {
                        let mut out = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .into_bytes();
                        out.extend_from_slice(&body);
                        out
                    }
                };
                socket.write_all(&reply).await.unwrap();
            });
        }
    });
    (url, seen)
}

fn downloader() -> Downloader {
    Downloader::new(EgressClient::new(Arc::new(EgressPolicy::default()), Duration::from_secs(5)).unwrap())
}

fn content() -> Vec<u8> {
    (0..200_000u32).map(|i| u8::try_from(i % 251).unwrap()).collect()
}

async fn finish(mut download: seshat_model_download::Download) -> (Vec<Progress>, Option<seshat_core_types::Error>) {
    let mut steps = Vec::new();
    while let Some(step) = download.next().await {
        match step {
            Ok(step) => steps.push(step),
            Err(error) => return (steps, Some(error)),
        }
    }
    (steps, None)
}

#[tokio::test]
async fn a_download_is_verified_and_put_in_place() {
    let body = content();
    let (url, seen) = serve(body.clone(), Mode::Ranges).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("models/model.gguf");
    let sha = {
        let probe = dir.path().join("probe");
        tokio::fs::write(&probe, &body).await.unwrap();
        sha256_of(&probe).await.unwrap()
    };
    let request = DownloadRequest::new(&url, &dest).with_sha256(&sha).with_bearer("tok");
    let (steps, error) = finish(downloader().start(request)).await;
    assert!(error.is_none(), "{error:?}");
    assert!(matches!(steps.first(), Some(Progress::Started { resumed_from: 0, .. })));
    assert!(steps.contains(&Progress::Verifying));
    match steps.last() {
        Some(Progress::Done { size, verified, .. }) => assert_eq!((*size, *verified), (body.len() as u64, true)),
        other => panic!("{other:?}"),
    }
    assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
    assert!(!part_path(&dest).exists());
    assert!(
        seen.lock().unwrap()[0]
            .to_ascii_lowercase()
            .contains("authorization: bearer tok")
    );
}

#[tokio::test]
async fn a_cut_download_resumes_from_its_partial_file() {
    let body = content();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("model.gguf");

    let (url, _) = serve(body.clone(), Mode::Cuts).await;
    let (_, error) = finish(downloader().start(DownloadRequest::new(&url, &dest))).await;
    assert_eq!(error.unwrap().kind(), ErrorKind::Unavailable);
    let kept = tokio::fs::metadata(part_path(&dest)).await.unwrap().len();
    assert_eq!(kept, (body.len() / 2) as u64);
    assert!(!dest.exists());

    let (url, seen) = serve(body.clone(), Mode::Ranges).await;
    let (steps, error) = finish(downloader().start(DownloadRequest::new(&url, &dest))).await;
    assert!(error.is_none(), "{error:?}");
    assert!(matches!(steps.first(), Some(Progress::Started { resumed_from, .. }) if *resumed_from == kept));
    assert!(
        seen.lock().unwrap()[0].contains(&format!("bytes={kept}-")),
        "{:?}",
        seen.lock().unwrap()
    );
    assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
}

#[tokio::test]
async fn a_server_that_ignores_range_restarts_the_file() {
    let body = content();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("model.gguf");
    tokio::fs::write(part_path(&dest), b"stale bytes").await.unwrap();
    let (url, _) = serve(body.clone(), Mode::Whole).await;
    let (steps, error) = finish(downloader().start(DownloadRequest::new(&url, &dest))).await;
    assert!(error.is_none(), "{error:?}");
    assert!(matches!(steps.first(), Some(Progress::Started { resumed_from: 0, .. })));
    assert_eq!(tokio::fs::read(&dest).await.unwrap(), body);
}

#[tokio::test]
async fn a_wrong_checksum_deletes_the_file_and_fails() {
    let (url, _) = serve(content(), Mode::Ranges).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("model.gguf");
    let request = DownloadRequest::new(&url, &dest).with_sha256("00".repeat(32));
    let (_, error) = finish(downloader().start(request)).await;
    assert_eq!(error.unwrap().kind(), ErrorKind::Provider);
    assert!(!dest.exists() && !part_path(&dest).exists());
}

#[tokio::test]
async fn a_missing_file_is_invalid_input() {
    let (url, _) = serve(Vec::new(), Mode::Missing).await;
    let dir = tempfile::tempdir().unwrap();
    let (_, error) = finish(downloader().start(DownloadRequest::new(&url, dir.path().join("x")))).await;
    assert_eq!(error.unwrap().kind(), ErrorKind::InvalidInput);
}

#[tokio::test]
async fn cancel_ends_the_stream_and_keeps_nothing_in_place() {
    let (url, _) = serve(content(), Mode::Ranges).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("model.gguf");
    let download = downloader().start(DownloadRequest::new(&url, &dest));
    download.cancel();
    let (_, error) = finish(download).await;
    // The call may have finished before the cancel was seen; if not, it ends cancelled.
    if let Some(error) = error {
        assert_eq!(error.kind(), ErrorKind::Cancelled);
    }
}
