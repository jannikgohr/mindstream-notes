//! How the server stops. These run the program itself, because what is
//! tested is what a signal does to it.
#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use common::raw::Device;
use etebase::utils::{randombytes, to_base64};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

struct Server {
    process: Child,
    url: String,
    blob_dir: std::path::PathBuf,
}

impl Server {
    /// Start the program on a free port and wait until it listens.
    fn start() -> Self {
        let blob_dir = std::env::temp_dir().join(format!(
            "mindstream-server-stopping-{}-{}",
            std::process::id(),
            common::unique()
        ));
        let mut process = Command::new(env!("CARGO_BIN_EXE_mindstream-server"))
            .env("MINDSTREAM_DATABASE_URL", common::database_url())
            .env("MINDSTREAM_DATABASE_CONNECTIONS", "4")
            .env("MINDSTREAM_BLOB_DIR", &blob_dir)
            .env("MINDSTREAM_LISTEN", "127.0.0.1:0")
            .env("MINDSTREAM_SIGNUP", "open")
            .env("RUST_LOG", "mindstream_server=info")
            .env("NO_COLOR", "1")
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the server");
        let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
        let address = lines
            .by_ref()
            .map(|line| line.expect("the server's log"))
            .find_map(|line| {
                line.split_once("listening on ")
                    .map(|(_, at)| at.to_owned())
            })
            .expect("the server never listened");
        // Whoever stops reading a pipe breaks it for who writes to it.
        std::thread::spawn(move || lines.for_each(drop));
        Self {
            process,
            url: format!("http://{address}"),
            blob_dir,
        }
    }

    fn address(&self) -> &str {
        self.url.trim_start_matches("http://")
    }

    /// What `docker stop` sends.
    fn terminate(&self) {
        // SAFETY: a signal to a child that has not been waited for.
        let sent = unsafe { libc::kill(self.process.id() as i32, libc::SIGTERM) };
        assert_eq!(sent, 0);
    }

    async fn exited(mut self) -> ExitStatus {
        let blob_dir = self.blob_dir.clone();
        let exited = tokio::task::spawn_blocking(move || self.process.wait().unwrap())
            .await
            .unwrap();
        let _ = std::fs::remove_dir_all(blob_dir);
        exited
    }
}

/// Begin uploading `content` and return once the server is reading it, with
/// all of it still to be sent.
async fn begin_upload(
    server: &Server,
    device: &Device,
    collection: &str,
    size: usize,
) -> TcpStream {
    let uid = || to_base64(&randombytes(16)).unwrap();
    let mut stream = TcpStream::connect(server.address()).await.unwrap();
    let head = format!(
        "PUT /api/v1/collection/{collection}/item/{}/chunk/{}/ HTTP/1.1\r\nHost: test\r\n\
         Mindstream-Protocol: {}\r\nMindstream-Format: 1\r\nAuthorization: Token {}\r\n\
         Expect: 100-continue\r\nContent-Length: {size}\r\n\r\n",
        uid(),
        uid(),
        mindstream_server::PROTOCOL_LEVEL,
        device.token,
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    // The server asks for the body when it is ready to read it.
    let mut go_on = [0u8; 25];
    stream.read_exact(&mut go_on).await.unwrap();
    assert_eq!(&go_on, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream
}

#[tokio::test]
async fn a_stopping_server_finishes_an_upload_and_sends_sockets_away() {
    const TRY_AGAIN_LATER: u16 = 1013;
    let server = Server::start();
    let device = Device::signup(&server.url, "stopping").await;
    let collection = device.create_collection().await;
    let note = device.add_item(&collection).await;
    let mut feed = device.feed().await;
    let (mut room, _) = device.enter(&collection, &note).await;
    let content = vec![7u8; 100_000];
    let mut upload = begin_upload(&server, &device, &collection, content.len()).await;
    // Connected and silent, as a browser does ahead of time.
    let mut unused = TcpStream::connect(server.address()).await.unwrap();

    server.terminate();
    assert_eq!(feed.close_code().await, Some(TRY_AGAIN_LATER));
    assert_eq!(room.close_code().await, Some(TRY_AGAIN_LATER));
    assert_eq!(unused.read(&mut [0u8; 1]).await.unwrap_or(0), 0);
    assert!(TcpStream::connect(server.address()).await.is_err());

    upload.write_all(&content).await.unwrap();
    let mut answer = String::new();
    upload.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 201"), "{answer}");
    let exited = tokio::time::timeout(Duration::from_secs(5), server.exited())
        .await
        .expect("still running after its last request");
    assert!(exited.success(), "{exited}");
}
