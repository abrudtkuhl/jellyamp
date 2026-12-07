//! Jellyfin REST client: auth, library browsing and the media URLs the player streams.
//!
//! Everything here is blocking, so callers run it on Rune's background pool (`Latest`) and hand
//! the result back to the UI thread.

use std::collections::HashMap;
use std::path::PathBuf;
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

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|e| format!("Could not start an HTTP client: {e}"))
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

pub fn albums(session: &Session) -> Result<Vec<Album>, String> {
    let res = client()?
        .get(format!(
            "{}/Users/{}/Items",
            session.server, session.user_id
        ))
        .header("Authorization", session.auth_header())
        .query(&[
            ("IncludeItemTypes", "MusicAlbum"),
            ("Recursive", "true"),
            ("SortBy", "SortName"),
            ("Fields", "ProductionYear"),
            ("ImageTypeLimit", "1"),
            ("EnableImageTypes", "Primary"),
            ("Limit", "200"),
        ])
        .send()
        .map_err(|e| unreachable(&session.server, e))?;

    if !res.status().is_success() {
        return Err(status_error(res));
    }

    let body: ItemsResponse = res
        .json()
        .map_err(|e| format!("Unexpected album list: {e}"))?;
    Ok(body
        .items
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
    let res = client()?
        .get(format!(
            "{}/Users/{}/Items",
            session.server, session.user_id
        ))
        .header("Authorization", session.auth_header())
        .query(&[
            ("ParentId", album_id),
            ("IncludeItemTypes", "Audio"),
            ("Recursive", "true"),
            ("SortBy", "ParentIndexNumber,IndexNumber,SortName"),
            ("Fields", "RunTimeTicks,IndexNumber"),
            ("Limit", "200"),
        ])
        .send()
        .map_err(|e| unreachable(&session.server, e))?;

    if !res.status().is_success() {
        return Err(status_error(res));
    }

    let body: ItemsResponse = res
        .json()
        .map_err(|e| format!("Unexpected track list: {e}"))?;
    Ok(body
        .items
        .into_iter()
        .enumerate()
        .map(|(i, item)| Track {
            artist: if item.album_artist.is_empty() {
                item.artists.first().cloned().unwrap_or_default()
            } else {
                item.album_artist
            },
            album_id: item.album_id.unwrap_or_else(|| album_id.to_string()),
            index: item.index_number.unwrap_or(i as u32 + 1),
            ticks: item.run_time_ticks.unwrap_or(0),
            name: item.name,
            id: item.id,
        })
        .collect())
}

pub fn songs(session: &Session) -> Result<Vec<Track>, String> {
    let res = client()?
        .get(format!(
            "{}/Users/{}/Items",
            session.server, session.user_id
        ))
        .header("Authorization", session.auth_header())
        .query(&[
            ("IncludeItemTypes", "Audio"),
            ("Recursive", "true"),
            ("SortBy", "SortName"),
            ("Fields", "RunTimeTicks,IndexNumber"),
            ("Limit", "500"),
        ])
        .send()
        .map_err(|e| unreachable(&session.server, e))?;
    if !res.status().is_success() {
        return Err(status_error(res));
    }
    let body: ItemsResponse = res
        .json()
        .map_err(|e| format!("Unexpected song list: {e}"))?;
    Ok(body
        .items
        .into_iter()
        .enumerate()
        .map(|(i, item)| Track {
            artist: if item.album_artist.is_empty() {
                item.artists.first().cloned().unwrap_or_default()
            } else {
                item.album_artist
            },
            album_id: item.album_id.unwrap_or_default(),
            index: item.index_number.unwrap_or(i as u32 + 1),
            ticks: item.run_time_ticks.unwrap_or(0),
            name: item.name,
            id: item.id,
        })
        .collect())
}

pub fn image(session: &Session, item_id: &str) -> Result<Vec<u8>, String> {
    let res = client()?
        .get(format!("{}/Items/{item_id}/Images/Primary", session.server))
        .header("Authorization", session.auth_header())
        .query(&[("maxHeight", "360"), ("quality", "95")])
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

// ---------------------------------------------------------------- playback download

fn downloads_dir() -> PathBuf {
    std::env::temp_dir().join("jellyamp")
}

/// Stream an authenticated audio item into a temporary file for the local decoder.
pub fn download_track(
    session: &Session,
    item_id: &str,
    transcode: bool,
    bitrate: u32,
) -> Result<PathBuf, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);

    let url = if transcode {
        transcode_url(session, item_id, bitrate)
    } else {
        stream_url(session, item_id)
    };

    // A track is small, but a server-side transcode can stall while it fills its buffer.
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| format!("Could not start an HTTP client: {e}"))?;

    let mut res = client
        .get(url)
        .header("Authorization", session.auth_header())
        .send()
        .map_err(|e| unreachable(&session.server, e))?;

    if !res.status().is_success() {
        return Err(status_error(res));
    }

    let dir = downloads_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create a temp folder: {e}"))?;
    let name = format!(
        "{}-{}-{}.audio",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let path = dir.join(name);

    let result = (|| -> std::io::Result<u64> {
        let mut file = std::fs::File::create(&path)?;
        // Audio is still the listener's data: keep the temp file private on Unix.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        std::io::copy(&mut res, &mut file)
    })();

    match result {
        Ok(0) => {
            let _ = std::fs::remove_file(&path);
            Err("Jellyfin returned an empty audio stream.".to_string())
        }
        Ok(_) => Ok(path),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(format!("Could not download the track: {e}"))
        }
    }
}

/// Remove downloads left behind by a previous run.
pub fn clean_temp() {
    let dir = downloads_dir();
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
