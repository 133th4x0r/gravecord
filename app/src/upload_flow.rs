//! The cloud upload of a message's files with the progress its placeholder row shows, and the cancel of that row
//! (module 48325): for each file `POST /channels/{id}/attachments` asks for a signed address, then the bytes are
//! PUT there while `XMLHttpRequest.upload.onprogress` reports (throttled to 50 ms: `createResumeAwareProgressFn`).
//! The message that follows names each upload (`OW` in module 292348).
//!
//! An upload that stops with an error code of the server ends as a failed message; one that stops without a code
//! (the signed address refused the bytes, the connection broke) or that the cancel button stopped leaves nothing
//! behind: the placeholder row goes and the composer stays empty (design/golden/windows/upload/after-failure).

use crate::net::{Upload, attachment_entry_with_clip};
use crate::send_policy::Failure;
use dc_http::Client;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// `createResumeAwareProgressFn` reports at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(50);

/// Called with the index of the file, the bytes sent and the file's size.
pub(crate) type Report = Arc<dyn Fn(usize, u64, u64) + Send + Sync>;

/// How an upload stopped without finishing.
#[derive(Debug, PartialEq)]
pub(crate) enum End {
    /// The cancel button of the placeholder row.
    Cancelled,
    /// The server's answer, with its error code when it gave one.
    Failed(Failure),
}

impl End {
    /// Whether the user sees anything of this end: a coded failure turns the message red, the rest is silent.
    #[cfg(test)]
    pub(crate) fn is_silent(&self) -> bool {
        match self {
            End::Cancelled => true,
            End::Failed(failure) => failure.code.is_none(),
        }
    }
}

fn cancels() -> &'static Mutex<HashMap<String, Arc<Notify>>> {
    static CANCELS: OnceLock<Mutex<HashMap<String, Arc<Notify>>>> = OnceLock::new();
    CANCELS.get_or_init(Mutex::default)
}

/// The signal the cancel button of message `nonce` sends.
pub(crate) fn register(nonce: &str) -> Arc<Notify> {
    let signal = Arc::new(Notify::new());
    cancels()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(nonce.to_owned(), signal.clone());
    signal
}

pub(crate) fn forget(nonce: &str) {
    cancels()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(nonce);
}

/// Stops the upload of message `nonce` if one is running.
pub(crate) fn cancel(nonce: &str) {
    if let Some(signal) = cancels()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(nonce)
    {
        signal.notify_one();
    }
}

fn failure_of(error: &dc_http::Error) -> Failure {
    match error {
        dc_http::Error::Status { status, body, .. } => {
            Failure::from_response(status.as_u16(), body)
        }
        _ => Failure::default(),
    }
}

/// One file of the upload request (`getUploadPayload` of module 122924): a shared clip carries the same clip fields
/// its message entry will.
fn reservation(
    index: usize,
    filename: &str,
    size: usize,
    is_clip: bool,
    clip: Option<&crate::net::ClipUploadMeta>,
) -> Value {
    let mut file = json!({
        "filename": filename,
        "file_size": size,
        "id": (index + 1).to_string(),
        "is_clip": is_clip,
    });
    if let (Some(clip), Some(object)) = (clip, file.as_object_mut()) {
        object.extend(clip.fields());
    }
    json!({ "files": [file] })
}

/// The attachments entries of the message, after every file went up; `cancel` ends it early.
pub(crate) async fn upload_files(
    client: &Client,
    channel: u64,
    files: &[Upload],
    report: Report,
    cancel: Arc<Notify>,
) -> Result<Vec<Value>, End> {
    tokio::select! {
        done = run(client, channel, files, report) => done,
        () = cancel.notified() => Err(End::Cancelled),
    }
}

async fn run(
    client: &Client,
    channel: u64,
    files: &[Upload],
    report: Report,
) -> Result<Vec<Value>, End> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let mut prepared = Vec::with_capacity(files.len());
    let mut batch_total: u64 = 0;
    for (index, file) in files.iter().enumerate() {
        let bytes = std::fs::read(&file.path).map_err(|_| End::Failed(Failure::default()))?;
        let filename = file.filename();
        batch_total = batch_total.saturating_add(bytes.len() as u64);
        prepared.push((
            index,
            filename,
            bytes,
            file.description.clone(),
            file.is_clip || file.clip.is_some(),
            file.clip.clone(),
        ));
    }

    // Reserve slots and upload all files in parallel (`Promise.all`, module 358579 / 433777),
    // reporting aggregate bytes across the whole batch throttled to 50 ms (`48325`).
    let sent_per_file: Arc<Vec<AtomicU64>> = Arc::new(
        (0..prepared.len())
            .map(|_| AtomicU64::new(0))
            .collect(),
    );
    let last_report = Arc::new(Mutex::new(None::<Instant>));

    let futures = prepared
        .into_iter()
        .map(|(index, filename, bytes, description, is_clip, clip_meta)| {
            let sent_per_file = sent_per_file.clone();
            let last_report = last_report.clone();
            let report = report.clone();
            async move {
                let request =
                    reservation(index, &filename, bytes.len(), is_clip, clip_meta.as_ref());
                let granted = client
                    .post(&format!("/channels/{channel}/attachments"), &request)
                    .await
                    .map_err(|error| End::Failed(failure_of(&error)))?;
                let slot = &granted["attachments"][0];
                let (Some(url), Some(uploaded)) = (
                    slot["upload_url"].as_str(),
                    slot["upload_filename"].as_str(),
                ) else {
                    return Err(End::Failed(Failure::default()));
                };
                client
                    .put_upload_with_progress(
                        url,
                        bytes,
                        Arc::new(move |sent, _file_total| {
                            sent_per_file[index].store(sent, Ordering::Relaxed);
                            let aggregate: u64 = sent_per_file
                                .iter()
                                .map(|cell| cell.load(Ordering::Relaxed))
                                .sum();
                            let mut last = last_report
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            let due = last.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY);
                            if due || aggregate >= batch_total {
                                *last = Some(Instant::now());
                                report(0, aggregate.min(batch_total), batch_total);
                            }
                        }),
                    )
                    .await
                    .map_err(|error| End::Failed(failure_of(&error)))?;
                Ok::<Value, End>(attachment_entry_with_clip(
                    index,
                    &filename,
                    uploaded,
                    description.as_deref(),
                    is_clip,
                    clip_meta.as_ref(),
                ))
            }
        });

    futures_util::future::try_join_all(futures).await
}

/// A local server for the two requests of an upload, for the tests of the upload and of what is uploaded.
#[cfg(test)]
pub(crate) mod test_server {
    use super::*;
    use dc_proto::identity::Identity;
    use dc_proto::secrets::Token;
    use std::path::PathBuf;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// What the local server saw of one request.
    #[derive(Debug, Clone)]
    pub(crate) struct Seen {
        pub method: String,
        pub path: String,
        pub body: Vec<u8>,
    }

    /// How the local server answers the PUT.
    #[derive(Clone, Copy)]
    pub(crate) enum Put {
        Ok,
        Fails,
        Never,
    }

    /// A server for the two requests of an upload: the grant (`POST .../attachments`, with `grant_status`) and the
    /// PUT of the bytes. Every request it reads goes into the list.
    pub(crate) async fn serve(
        grant_status: u16,
        put: Put,
    ) -> (String, Arc<Mutex<Vec<Seen>>>, tokio::task::JoinHandle<()>) {
        serve_with_messages(grant_status, put, (200, json!({"id": "9"}))).await
    }

    /// [`serve`] that also answers the message create (`POST .../messages`) with `messages`' status and body.
    pub(crate) async fn serve_with_messages(
        grant_status: u16,
        put: Put,
        messages: (u16, Value),
    ) -> (String, Arc<Mutex<Vec<Seen>>>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let base = origin.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let record = record.clone();
                let base = base.clone();
                let messages = messages.clone();
                tokio::spawn(async move {
                    let mut bytes = Vec::new();
                    let mut buffer = [0_u8; 16 * 1024];
                    let (head_end, length) = loop {
                        let read = stream.read(&mut buffer).await.unwrap_or(0);
                        if read == 0 {
                            return;
                        }
                        bytes.extend_from_slice(&buffer[..read]);
                        if let Some(at) = bytes.windows(4).position(|window| window == b"\r\n\r\n")
                        {
                            let head = String::from_utf8_lossy(&bytes[..at]).to_lowercase();
                            let length = head
                                .lines()
                                .find_map(|line| line.strip_prefix("content-length: "))
                                .and_then(|value| value.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            break (at + 4, length);
                        }
                    };
                    while bytes.len() < head_end + length {
                        let read = stream.read(&mut buffer).await.unwrap_or(0);
                        if read == 0 {
                            return;
                        }
                        bytes.extend_from_slice(&buffer[..read]);
                    }
                    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
                    let mut line = head.lines().next().unwrap_or("").split(' ');
                    let (method, path) = (
                        line.next().unwrap_or("").to_owned(),
                        line.next().unwrap_or("").to_owned(),
                    );
                    record.lock().unwrap().push(Seen {
                        method: method.clone(),
                        path: path.clone(),
                        body: bytes[head_end..].to_vec(),
                    });
                    let (status, body) = if method == "POST" && path.ends_with("/messages") {
                        (messages.0, messages.1.to_string())
                    } else if method == "POST" {
                        if grant_status == 200 {
                            (
                                200,
                                json!({"attachments": [{
                                    "id": 1,
                                    "upload_url": format!("{base}/put"),
                                    "upload_filename": "up/abc/notes.txt",
                                }]})
                                .to_string(),
                            )
                        } else {
                            (
                                grant_status,
                                json!({"code": 50013, "message": "no"}).to_string(),
                            )
                        }
                    } else {
                        match put {
                            Put::Ok => (200, String::new()),
                            Put::Fails => (500, String::new()),
                            Put::Never => {
                                tokio::time::sleep(Duration::from_secs(30)).await;
                                return;
                            }
                        }
                    };
                    let reason = if status == 200 { "OK" } else { "Error" };
                    let answer = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(answer.as_bytes()).await;
                });
            }
        });
        (origin, seen, task)
    }

    pub(crate) fn client(origin: &str) -> Client {
        Client::new(Token::new("fixture"), Identity::new())
            .unwrap()
            .with_api_base(origin.to_owned())
    }

    pub(crate) fn fixture(name: &str, bytes: &[u8]) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("gravecord-upload-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

#[cfg(test)]
mod tests {
    use super::test_server::{Put, client, fixture, serve};
    use super::*;
    use std::path::PathBuf;

    fn upload(path: PathBuf, name: &str, description: Option<&str>) -> Upload {
        Upload {
            path,
            name: name.to_owned(),
            description: description.map(str::to_owned),
            is_clip: false,
            clip: None,
        }
    }

    #[tokio::test]
    async fn an_upload_asks_for_an_address_then_puts_the_bytes_and_names_the_file() {
        let (origin, seen, server) = serve(200, Put::Ok).await;
        let path = fixture("ok.txt", &[9; 150_000]);
        let steps = Arc::new(Mutex::new(Vec::new()));
        let record = steps.clone();
        let entries = upload_files(
            &client(&origin),
            77,
            &[upload(path.clone(), "SPOILER_notes.txt", Some("a note"))],
            Arc::new(move |index, sent, total| record.lock().unwrap().push((index, sent, total))),
            Arc::new(Notify::new()),
        )
        .await
        .unwrap();
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert_eq!(
            (seen[0].method.as_str(), seen[0].path.as_str()),
            ("POST", "/channels/77/attachments")
        );
        let asked: Value = serde_json::from_slice(&seen[0].body).unwrap();
        assert_eq!(
            asked,
            json!({"files": [{"filename": "SPOILER_notes.txt", "file_size": 150_000, "id": "1", "is_clip": false}]})
        );
        assert_eq!(
            (seen[1].method.as_str(), seen[1].path.as_str()),
            ("PUT", "/put")
        );
        assert_eq!(seen[1].body.len(), 150_000);
        assert_eq!(
            entries,
            vec![json!({
                "id": "0",
                "filename": "SPOILER_notes.txt",
                "uploaded_filename": "up/abc/notes.txt",
                "description": "a note",
            })]
        );
        let steps = steps.lock().unwrap();
        assert_eq!(*steps.last().unwrap(), (0, 150_000, 150_000));
        assert!(steps.windows(2).all(|pair| pair[0].1 <= pair[1].1));
        server.abort();
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn a_plain_video_carries_no_clip_fields() {
        let (origin, seen, server) = serve(200, Put::Ok).await;
        let path = fixture("plain.mp4", &[3; 4_096]);
        let entries = upload_files(
            &client(&origin),
            77,
            &[upload(path.clone(), "", None)],
            Arc::new(|_, _, _| {}),
            Arc::new(Notify::new()),
        )
        .await
        .unwrap();
        let seen = seen.lock().unwrap().clone();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let asked: Value = serde_json::from_slice(&seen[0].body).unwrap();
        assert_eq!(
            asked,
            json!({"files": [{"filename": name, "file_size": 4_096, "id": "1", "is_clip": false}]})
        );
        assert_eq!(seen[1].body.len(), 4_096);
        assert_eq!(
            entries,
            vec![json!({"id": "0", "filename": name, "uploaded_filename": "up/abc/notes.txt"})]
        );
        server.abort();
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn a_shared_clip_sends_the_same_clip_fields_in_both_requests() {
        let (origin, seen, server) = serve(200, Put::Ok).await;
        let path = fixture("clip.mp4", &[5; 2_048]);
        let clip = crate::net::ClipUploadMeta {
            title: None,
            application_id: Some("356875570916753430".to_owned()),
            created_at_iso: Some("2023-11-14T22:13:20.000Z".to_owned()),
            participant_ids: vec!["1001".to_owned()],
            remote_clip_id: None,
            events_timeline: Some(vec![
                json!({"timestamp_ms": 0, "speaking": {"user_id": "1001", "speaking_flags": 1}}),
            ]),
            sync_timestamp_iso: None,
        };
        let file = Upload {
            path: path.clone(),
            name: "Clip from Jan 2, 3_04 PM.mp4".to_owned(),
            description: None,
            is_clip: true,
            clip: Some(clip),
        };
        let entries = upload_files(
            &client(&origin),
            77,
            &[file],
            Arc::new(|_, _, _| {}),
            Arc::new(Notify::new()),
        )
        .await
        .unwrap();
        let seen = seen.lock().unwrap().clone();
        let clip_fields = json!({
            "is_clip": true,
            "application_id": "356875570916753430",
            "clip_created_at": "2023-11-14T22:13:20.000Z",
            "clip_participant_ids": ["1001"],
            "clip_events_timeline": [
                {"timestamp_ms": 0, "speaking": {"user_id": "1001", "speaking_flags": 1}},
            ],
        });
        let mut reserved = json!({
            "filename": "Clip from Jan 2, 3_04 PM.mp4",
            "file_size": 2_048,
            "id": "1",
        });
        reserved
            .as_object_mut()
            .unwrap()
            .extend(clip_fields.as_object().unwrap().clone());
        let asked: Value = serde_json::from_slice(&seen[0].body).unwrap();
        assert_eq!(asked, json!({"files": [reserved]}));
        assert_eq!(seen[1].body.len(), 2_048);
        let mut entry = json!({
            "id": "0",
            "filename": "Clip from Jan 2, 3_04 PM.mp4",
            "uploaded_filename": "up/abc/notes.txt",
        });
        entry
            .as_object_mut()
            .unwrap()
            .extend(clip_fields.as_object().unwrap().clone());
        assert_eq!(entries, vec![entry]);
        server.abort();
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn a_refusal_with_a_code_is_seen_and_one_without_is_silent() {
        let (origin, _, server) = serve(403, Put::Ok).await;
        let path = fixture("coded.txt", b"hello");
        let ended = upload_files(
            &client(&origin),
            5,
            &[upload(path.clone(), "coded.txt", None)],
            Arc::new(|_, _, _| {}),
            Arc::new(Notify::new()),
        )
        .await
        .unwrap_err();
        match &ended {
            End::Failed(failure) => {
                assert_eq!((failure.status, failure.code), (Some(403), Some(50013)));
            }
            other => panic!("{other:?}"),
        }
        assert!(!ended.is_silent());
        server.abort();

        let (origin, _, server) = serve(200, Put::Fails).await;
        let ended = upload_files(
            &client(&origin),
            5,
            &[upload(path.clone(), "coded.txt", None)],
            Arc::new(|_, _, _| {}),
            Arc::new(Notify::new()),
        )
        .await
        .unwrap_err();
        assert!(ended.is_silent(), "{ended:?}");
        server.abort();
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn the_cancel_button_stops_a_running_upload() {
        let (origin, _, server) = serve(200, Put::Never).await;
        let path = fixture("cancel.txt", b"hello");
        let nonce = "cancel-test-nonce";
        let signal = register(nonce);
        let canceller = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            cancel(nonce);
        });
        let ended = upload_files(
            &client(&origin),
            5,
            &[upload(path.clone(), "cancel.txt", None)],
            Arc::new(|_, _, _| {}),
            signal,
        )
        .await
        .unwrap_err();
        assert_eq!(ended, End::Cancelled);
        assert!(ended.is_silent());
        forget(nonce);
        canceller.await.unwrap();
        server.abort();
        let _ = std::fs::remove_file(path);
    }
}
