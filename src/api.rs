//! Jellyfin REST client: auth, library browsing and the media URLs the player streams.
//!
//! Everything here is blocking, so callers run it on Rune's background pool (`Latest`) and hand
//! the result back to the UI thread.

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DEVICE_ID: &str = "jellyamp-desktop";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub server: String,
    pub token: String,
    pub user_id: String,
    pub user_name: String,
}

impl Session {
    /// The `Authorization` value Jellyfin wants on authenticated calls.
    pub fn auth_header(&self) -> String {
        format!(
            "MediaBrowser Client=\"JellyAmp\", Device=\"Desktop\", DeviceId=\"{DEVICE_ID}\", \
             Version=\"{VERSION}\", Token=\"{}\"",
            self.token
        )
    }
}

fn login_header() -> String {
    format!(
        "MediaBrowser Client=\"JellyAmp\", Device=\"Desktop\", DeviceId=\"{DEVICE_ID}\", Version=\"{VERSION}\""
    )
}

#[derive(Clone, Debug)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub year: Option<i32>,
    pub has_art: bool,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub album_id: String,
    pub index: u32,
    pub ticks: u64,
}

impl Track {
    pub fn duration(&self) -> f64 {
        self.ticks as f64 / 10_000_000.0
    }
}

/// Accepts `host:port`, a full URL, or a pasted web-UI URL and returns the API root.
pub fn normalize_server(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter your Jellyfin server address.".to_string());
    }
    let mut url = if trimmed.contains("://") {
        trimmed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("//") {
        format!("http://{rest}")
    } else {
        format!("http://{trimmed}")
    };
    // A pasted `/web/#/music` route is the UI, not the API.
    if let Some(i) = url.find("/web")
        && i > 8
    {
        url.truncate(i);
    }
    let url = url.trim_end_matches('/');
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("Enter your Jellyfin server address.".to_string());
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err("Server addresses must start with http:// or https://.".to_string());
    }
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() {
        return Err("Enter your Jellyfin server address.".to_string());
    }
    Ok(url.to_string())
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
/// Per-operation timeout (connect, headers, each body read) for the streaming client path.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// One shared HTTP client for the whole process: its connection pool and TLS session are reused
/// by metadata calls, cover art and track downloads instead of paying for a fresh client on
/// every request.
///
/// `timeout` here is the blocking client's per-operation timeout, so a long progressive track
/// stream is only aborted if the server stalls for `STREAM_IDLE_TIMEOUT`. Metadata requests
/// set their own shorter total timeout via `RequestBuilder::timeout`.
fn client() -> Result<&'static reqwest::blocking::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::blocking::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .connect_timeout(Duration::from_secs(8))
                .timeout(STREAM_IDLE_TIMEOUT)
                .pool_max_idle_per_host(8)
                .build()
                .map_err(|e| format!("Could not start an HTTP client: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn unreachable(base: &str, err: reqwest::Error) -> String {
    if err.is_timeout() {
        format!("{base} timed out. Is the server awake and reachable?")
    } else {
        format!("Could not reach {base}. {err}")
    }
}

fn status_error(res: reqwest::blocking::Response) -> String {
    let status = res.status();
    let body = res.text().unwrap_or_default();
    let detail = body.trim();
    if detail.is_empty() {
        format!("Jellyfin answered {status}.")
    } else {
        format!("Jellyfin answered {status}: {detail}")
    }
}

pub fn authenticate(server: &str, username: &str, password: &str) -> Result<Session, String> {
    let base = normalize_server(server)?;
    let username = username.trim();
    if username.is_empty() {
        return Err("Enter your Jellyfin username.".to_string());
    }

    let res = client()?
        .post(format!("{base}/Users/AuthenticateByName"))
        .timeout(REQUEST_TIMEOUT)
        .header("Authorization", login_header())
        .json(&serde_json::json!({ "Username": username, "Pw": password }))
        .send()
        .map_err(|e| unreachable(&base, e))?;

    if !res.status().is_success() {
        return Err(match res.status().as_u16() {
            401 | 403 => "Wrong username or password.".to_string(),
            _ => status_error(res),
        });
    }

    let body: AuthResponse = res
        .json()
        .map_err(|e| format!("Unexpected sign-in response: {e}"))?;
    Ok(Session {
        server: base,
        token: body.access_token,
        user_id: body.user.id,
        user_name: body.user.name,
    })
}

/// Fetch every page Jellyfin has for an `/Items` query. The server caps how many items one
/// response returns, so a single request silently truncates large libraries.
fn all_items(
    session: &Session,
    filters: &[(&str, &str)],
    unexpected: &str,
) -> Result<Vec<ItemDto>, String> {
    const PAGE_SIZE: usize = 200;
    let mut items = Vec::new();
    loop {
        let start = items.len().to_string();
        let limit = PAGE_SIZE.to_string();
        let mut query: Vec<(&str, &str)> = filters.to_vec();
        query.push(("Limit", &limit));
        query.push(("StartIndex", &start));

        let res = client()?
            .get(format!(
                "{}/Users/{}/Items",
                session.server, session.user_id
            ))
            .timeout(REQUEST_TIMEOUT)
            .header("Authorization", session.auth_header())
            .query(&query)
            .send()
            .map_err(|e| unreachable(&session.server, e))?;

        if !res.status().is_success() {
            return Err(status_error(res));
        }

        let body: ItemsResponse = res
            .json()
            .map_err(|e| format!("Unexpected {unexpected}: {e}"))?;
        let received = body.items.len();
        items.extend(body.items);
        if received < PAGE_SIZE
            || items.len() >= 50_000
            || (body.total_record_count > 0 && items.len() as u64 >= body.total_record_count)
        {
            break;
        }
    }
    Ok(items)
}

fn track_from_item(item: ItemDto, i: usize, album_id: &str) -> Track {
    Track {
        artist: if item.album_artist.is_empty() {
            item.artists.first().cloned().unwrap_or_default()
        } else {
            item.album_artist
        },
        album_id: if album_id.is_empty() {
            item.album_id.unwrap_or_default()
        } else {
            item.album_id.unwrap_or_else(|| album_id.to_string())
        },
        index: item.index_number.unwrap_or(i as u32 + 1),
        ticks: item.run_time_ticks.unwrap_or(0),
        name: item.name,
        id: item.id,
    }
}

pub fn albums(session: &Session) -> Result<Vec<Album>, String> {
    let items = all_items(
        session,
        &[
            ("IncludeItemTypes", "MusicAlbum"),
            ("Recursive", "true"),
            ("SortBy", "SortName"),
            ("Fields", "ProductionYear"),
            ("ImageTypeLimit", "1"),
            ("EnableImageTypes", "Primary"),
        ],
        "album list",
    )?;
    Ok(items
        .into_iter()
        .map(|item| Album {
            has_art: item.image_tags.contains_key("Primary"),
            artist: if item.album_artist.is_empty() {
                item.artists.first().cloned().unwrap_or_default()
            } else {
                item.album_artist
            },
            year: item.production_year,
            name: item.name,
            id: item.id,
        })
        .collect())
}

pub fn tracks(session: &Session, album_id: &str) -> Result<Vec<Track>, String> {
    let items = all_items(
        session,
        &[
            ("ParentId", album_id),
            ("IncludeItemTypes", "Audio"),
            ("Recursive", "true"),
            ("SortBy", "ParentIndexNumber,IndexNumber,SortName"),
            ("Fields", "RunTimeTicks,IndexNumber"),
        ],
        "track list",
    )?;
    Ok(items
        .into_iter()
        .enumerate()
        .map(|(i, item)| track_from_item(item, i, album_id))
        .collect())
}

pub fn songs(session: &Session) -> Result<Vec<Track>, String> {
    let items = all_items(
        session,
        &[
            ("IncludeItemTypes", "Audio"),
            ("Recursive", "true"),
            ("SortBy", "SortName"),
            ("Fields", "RunTimeTicks,IndexNumber"),
        ],
        "song list",
    )?;
    Ok(items
        .into_iter()
        .enumerate()
        .map(|(i, item)| track_from_item(item, i, ""))
        .collect())
}

pub fn image(session: &Session, item_id: &str) -> Result<Vec<u8>, String> {
    let res = client()?
        .get(format!("{}/Items/{item_id}/Images/Primary", session.server))
        .timeout(REQUEST_TIMEOUT)
        .header("Authorization", session.auth_header())
        .query(&[("maxHeight", "200"), ("quality", "85")])
        .send()
        .map_err(|e| unreachable(&session.server, e))?;

    if !res.status().is_success() {
        return Err(status_error(res));
    }
    res.bytes()
        .map(|b| b.to_vec())
        .map_err(|e| format!("Could not read cover art: {e}"))
}

/// Direct-play stream for an audio item. The player sends the token as a header, so it never
/// appears in a URL or a log line.
pub fn stream_url(session: &Session, item_id: &str) -> String {
    format!("{}/Audio/{}/stream?static=true", session.server, item_id)
}

/// Server-side transcode to MP3, for sources the local backend can't decode.
pub fn transcode_url(session: &Session, item_id: &str, bitrate: u32) -> String {
    format!(
        "{}/Audio/{}/universal?UserId={}&DeviceId=jellyamp-desktop&MaxStreamingBitrate={}\
         &Container=mp3&TranscodingContainer=mp3&AudioCodec=mp3",
        session.server, item_id, session.user_id, bitrate
    )
}

// ---------------------------------------------------------------- playback stream

/// Bytes buffered before playback starts: enough that decoding and the output device have a
/// head start while the rest of the track arrives in the background.
const STREAM_PREBUFFER: usize = 128 * 1024;

#[derive(Default)]
struct StreamInner {
    data: Vec<u8>,
    done: bool,
    error: Option<String>,
}

struct StreamState {
    inner: Mutex<StreamInner>,
    ready: Condvar,
}

impl StreamState {
    fn lock(&self) -> MutexGuard<'_, StreamInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(&self, guard: MutexGuard<'a, StreamInner>) -> MutexGuard<'a, StreamInner> {
        self.ready.wait(guard).unwrap_or_else(|e| e.into_inner())
    }
}

/// An authenticated audio response being downloaded on a background thread while the decoder
/// reads from the bytes that have already arrived.
pub struct AudioStream {
    pub(crate) reader: StreamReader,
    pub(crate) content_length: Option<u64>,
    pub(crate) content_type: Option<String>,
}

/// `Read + Seek` view of a [`StreamState`]. Reads block only when the decoder has caught up with
/// the download; seeking inside the received bytes is immediate, and forward seeking waits for
/// the download to reach the target on the next read.
pub struct StreamReader {
    state: Arc<StreamState>,
    pos: u64,
    length: Option<u64>,
}

impl Read for StreamReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut inner = self.state.lock();
        loop {
            if self.pos < inner.data.len() as u64 {
                let start = self.pos as usize;
                let n = (inner.data.len() - start).min(buf.len());
                buf[..n].copy_from_slice(&inner.data[start..start + n]);
                self.pos += n as u64;
                return Ok(n);
            }
            if let Some(error) = &inner.error {
                return Err(io::Error::other(error.clone()));
            }
            if inner.done {
                return Ok(0);
            }
            inner = self.state.wait(inner);
        }
    }
}

impl Seek for StreamReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let target = match from {
            SeekFrom::Start(pos) => pos as i128,
            SeekFrom::Current(delta) => self.pos as i128 + delta as i128,
            SeekFrom::End(delta) => {
                let end = match self.length {
                    Some(length) => length as i128,
                    None => {
                        let mut inner = self.state.lock();
                        while !inner.done && inner.error.is_none() {
                            inner = self.state.wait(inner);
                        }
                        inner.data.len() as i128
                    }
                };
                end + delta as i128
            }
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "negative seek position",
            ));
        }
        self.pos = target as u64;
        Ok(self.pos)
    }
}

/// Open the authenticated audio stream and wait only for the initial prebuffer. The rest of the
/// track is fetched on a background thread and stops as soon as the reader is dropped.
pub fn open_track_stream(
    session: &Session,
    item_id: &str,
    transcode: bool,
    bitrate: u32,
) -> Result<AudioStream, String> {
    let url = if transcode {
        transcode_url(session, item_id, bitrate)
    } else {
        stream_url(session, item_id)
    };

    // No request-level total timeout: the client's per-operation timeout allows a track to
    // keep streaming for as long as bytes keep arriving, while still aborting a stalled server.
    let mut res = client()?
        .get(url)
        .header("Authorization", session.auth_header())
        .send()
        .map_err(|e| unreachable(&session.server, e))?;

    if !res.status().is_success() {
        return Err(status_error(res));
    }

    let content_length = res.content_length().filter(|length| *length > 0);
    let content_type = res
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or(value)
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|value| !value.is_empty());

    let state = Arc::new(StreamState {
        inner: Mutex::new(StreamInner::default()),
        ready: Condvar::new(),
    });
    let weak = Arc::downgrade(&state);
    std::thread::Builder::new()
        .name("jellyamp-stream".into())
        .spawn(move || {
            let mut buf = [0u8; 32 * 1024];
            loop {
                match res.read(&mut buf) {
                    Ok(0) => {
                        if let Some(state) = weak.upgrade() {
                            let mut inner = state.lock();
                            inner.done = true;
                            state.ready.notify_all();
                        }
                        break;
                    }
                    Ok(n) => {
                        let Some(state) = weak.upgrade() else {
                            break;
                        };
                        let mut inner = state.lock();
                        inner.data.extend_from_slice(&buf[..n]);
                        state.ready.notify_all();
                    }
                    Err(e) => {
                        if let Some(state) = weak.upgrade() {
                            let mut inner = state.lock();
                            inner.error = Some(format!("Could not download the track: {e}"));
                            inner.done = true;
                            state.ready.notify_all();
                        }
                        break;
                    }
                }
            }
        })
        .map_err(|e| format!("Could not start the track stream: {e}"))?;

    let reader = StreamReader {
        state: Arc::clone(&state),
        pos: 0,
        length: content_length,
    };
    {
        let mut inner = state.lock();
        while inner.data.len() < STREAM_PREBUFFER && !inner.done && inner.error.is_none() {
            inner = state.wait(inner);
        }
        if let Some(error) = &inner.error {
            return Err(error.clone());
        }
        if inner.done && inner.data.is_empty() {
            return Err("Jellyfin returned an empty audio stream.".to_string());
        }
    }

    Ok(AudioStream {
        reader,
        content_length,
        content_type,
    })
}

/// Remove temporary downloads left behind by earlier versions that downloaded tracks to disk.
pub fn clean_temp() {
    let dir = std::env::temp_dir().join("jellyamp");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let _ = std::fs::remove_file(entry.path());
    }
}

// ---------------------------------------------------------------- persistence

fn session_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("JellyAmp").join("session.json"))
}

pub fn load_session() -> Option<Session> {
    let path = session_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save_session(session: &Session) {
    let Some(path) = session_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(raw) = serde_json::to_string_pretty(session) {
        let _ = std::fs::write(&path, raw);
        // The file holds an access token: keep it readable only by this user.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
}

pub fn clear_session() {
    if let Some(path) = session_path() {
        let _ = std::fs::remove_file(path);
    }
}

// ---------------------------------------------------------------- wire types

#[derive(Deserialize)]
struct AuthResponse {
    #[serde(rename = "AccessToken")]
    access_token: String,
    #[serde(rename = "User")]
    user: UserDto,
}

#[derive(Deserialize)]
struct UserDto {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Name")]
    name: String,
}

#[derive(Deserialize)]
struct ItemsResponse {
    #[serde(rename = "Items", default)]
    items: Vec<ItemDto>,
    #[serde(rename = "TotalRecordCount", default)]
    total_record_count: u64,
}

#[derive(Deserialize)]
struct ItemDto {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "AlbumArtist", default)]
    album_artist: String,
    #[serde(rename = "Artists", default)]
    artists: Vec<String>,
    #[serde(rename = "AlbumId")]
    album_id: Option<String>,
    #[serde(rename = "IndexNumber")]
    index_number: Option<u32>,
    #[serde(rename = "RunTimeTicks")]
    run_time_ticks: Option<u64>,
    #[serde(rename = "ProductionYear")]
    production_year: Option<i32>,
    #[serde(rename = "ImageTags", default)]
    image_tags: HashMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_host_gets_http_and_no_trailing_slash() {
        assert_eq!(
            normalize_server("music.example.com:8096/").unwrap(),
            "http://music.example.com:8096"
        );
    }

    #[test]
    fn pasted_web_ui_url_is_trimmed_to_the_api_root() {
        assert_eq!(
            normalize_server("https://jelly.example.com/web/#/music").unwrap(),
            "https://jelly.example.com"
        );
    }

    #[test]
    fn empty_and_scheme_only_addresses_are_rejected() {
        assert!(normalize_server("   ").is_err());
        assert!(normalize_server("http://").is_err());
        assert!(normalize_server("https://").is_err());
        assert!(normalize_server("http:///library").is_err());
    }

    #[test]
    fn https_is_preserved_and_trimmed() {
        assert_eq!(
            normalize_server("  https://music.example.com/jellyfin/  ").unwrap(),
            "https://music.example.com/jellyfin"
        );
    }

    #[test]
    fn non_http_schemes_are_rejected() {
        assert!(normalize_server("ftp://music.example.com").is_err());
    }

    #[test]
    fn albums_walk_every_page() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::{Arc, Mutex};
        use std::thread;

        const TOTAL: usize = 450;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_server = seen.clone();
        let server = thread::spawn(move || {
            for stream in listener.incoming().take(3) {
                let mut stream = stream.unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut chunk).unwrap();
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let head = String::from_utf8_lossy(&buf);
                let path = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                seen_server.lock().unwrap().push(path.clone());
                let start: usize = path
                    .split(['?', '&'])
                    .find_map(|pair| pair.strip_prefix("StartIndex="))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let count = (TOTAL - start).min(200);
                let items: Vec<String> = (0..count)
                    .map(|i| {
                        let n = start + i;
                        format!(
                            r#"{{"Id":"a{n}","Name":"Album {n}","AlbumArtist":"Artist","ProductionYear":2024,"ImageTags":{{"Primary":"tag"}}}}"#
                        )
                    })
                    .collect();
                let body = format!(
                    r#"{{"Items":[{}],"TotalRecordCount":{TOTAL}}}"#,
                    items.join(",")
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
        });

        let session = Session {
            server: format!("http://{addr}"),
            token: "token".into(),
            user_id: "user".into(),
            user_name: "listener".into(),
        };
        let albums = albums(&session).unwrap();
        server.join().unwrap();
        assert_eq!(albums.len(), TOTAL);
        assert_eq!(albums.first().unwrap().id, "a0");
        assert_eq!(albums.last().unwrap().id, "a449");
        assert!(
            albums
                .iter()
                .all(|album| album.has_art && album.year == Some(2024))
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        for (index, start) in [0, 200, 400].into_iter().enumerate() {
            assert!(
                seen[index].contains(&format!("StartIndex={start}")),
                "request {} was {}",
                index,
                seen[index]
            );
        }
    }

    #[test]
    fn track_stream_starts_after_prebuffer_and_finishes_in_background() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::sync::mpsc;
        use std::thread;

        let total = 256 * 1024;
        let first = 140 * 1024;
        let body: Vec<u8> = (0..total).map(|i| (i % 251) as u8).collect();
        let expected = body.clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let server = thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg; charset=binary\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body[..first]).unwrap();
            stream.flush().unwrap();
            release_rx.recv().unwrap();
            stream.write_all(&body[first..]).unwrap();
        });

        let session = Session {
            server: format!("http://{addr}"),
            token: "token".into(),
            user_id: "user".into(),
            user_name: "listener".into(),
        };
        // Returns while the server is still withholding the rest of the body.
        let mut stream = open_track_stream(&session, "track", false, 0).unwrap();
        assert_eq!(stream.content_length, Some(total as u64));
        assert_eq!(stream.content_type.as_deref(), Some("audio/mpeg"));

        let mut got = vec![0u8; total];
        let mut read = 0;
        while read < first {
            let n = stream.reader.read(&mut got[read..first]).unwrap();
            assert!(n > 0);
            read += n;
        }
        release_tx.send(()).unwrap();
        while read < total {
            let n = stream.reader.read(&mut got[read..]).unwrap();
            assert!(n > 0);
            read += n;
        }
        assert_eq!(read, total);
        assert_eq!(got, expected);
        let mut tail = [0u8; 8];
        assert_eq!(stream.reader.read(&mut tail).unwrap(), 0);
        server.join().unwrap();
    }

    #[test]
    fn stream_reader_seeks_within_known_length() {
        let state = Arc::new(StreamState {
            inner: Mutex::new(StreamInner {
                data: b"0123456789".to_vec(),
                done: true,
                error: None,
            }),
            ready: Condvar::new(),
        });
        let mut reader = StreamReader {
            state,
            pos: 0,
            length: Some(10),
        };
        assert_eq!(reader.seek(SeekFrom::End(-4)).unwrap(), 6);
        let mut buf = [0u8; 4];
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"6789");
        assert_eq!(reader.seek(SeekFrom::Current(-10)).unwrap(), 0);
        assert!(reader.seek(SeekFrom::Current(-1)).is_err());
    }

    #[test]
    fn stream_reader_surfaces_a_download_error() {
        let state = Arc::new(StreamState {
            inner: Mutex::new(StreamInner {
                data: Vec::new(),
                done: true,
                error: Some("connection reset".into()),
            }),
            ready: Condvar::new(),
        });
        let mut reader = StreamReader {
            state,
            pos: 0,
            length: None,
        };
        let mut buf = [0u8; 4];
        let err = reader.read(&mut buf).unwrap_err();
        assert!(err.to_string().contains("connection reset"));
    }

    #[test]
    fn duration_converts_jellyfin_ticks_to_seconds() {
        let track = Track {
            id: "1".into(),
            name: "Song".into(),
            artist: "Artist".into(),
            album_id: "2".into(),
            index: 1,
            ticks: 215_000_000,
        };
        assert!((track.duration() - 21.5).abs() < f64::EPSILON);
    }
}
