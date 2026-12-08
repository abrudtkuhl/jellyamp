//! App state and the background plumbing: sign-in, library loads, cover art and playback.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{Image, ImageCache, Key, KeyEvent, Latest, TextEdit, Tx, Waker};

use crate::api::{self, Album, Session, Track};
use crate::audio::AudioPlayer;

const DEFAULT_SERVER: &str = "";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Connect,
    Library,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryTab {
    Albums,
    Songs,
}

pub struct State {
    pub screen: Screen,
    pub server: TextEdit,
    pub user: TextEdit,
    pub pass: TextEdit,
    pub busy: bool,
    pub error: Option<String>,

    pub session: Option<Session>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
    pub open_album: Option<String>,
    pub sidebar_collapsed: bool,
    pub library_tab: LibraryTab,
    play_when_loaded: bool,
    random_when_loaded: bool,

    // LRU cache for album art: (key, image) with capacity limit
    art_lru: Vec<(String, Image)>,
    art_set: HashMap<String, usize>, // id -> index in art_lru
    art_max_capacity: usize,

    // Legacy art field kept for view compatibility
    pub art: HashMap<String, Image>,

    // Queue of album IDs waiting for art load
    art_queue: VecDeque<String>,

    // Rune background job waker and cache
    cache: Option<ImageCache>,

    // Background jobs
    auth_job: Latest<Result<Session, String>>,
    albums_job: Latest<Result<Vec<Album>, String>>,
    tracks_job: Latest<Result<(String, Vec<Track>), String>>,
    songs_job: Latest<Result<Vec<Track>, String>>,
    art_job: Latest<(String, Result<Vec<u8>, String>)>,

    pub player: Option<AudioPlayer>,
    pub current: Option<usize>,
    pub volume: f32,
    pub show_password: bool,
    pub using_transcode: bool,

    // Transcode quality setting (bitrate in bps; 0 = direct play only)
    pub transcode_bitrate: u32,

    // Playback downloads the authenticated stream before decoding it.
    play_job: Latest<Result<ReadyAudio, String>>,
    current_audio: Option<PathBuf>,
}

struct ReadyAudio {
    index: usize,
    path: PathBuf,
    duration: f64,
    transcode: bool,
}

const ART_CACHE_CAPACITY: usize = 32; // keep last 32 album covers in memory

#[cfg(debug_assertions)]
const DEMO_ART: [&[u8]; 5] = [
    include_bytes!("../assets/demo/cover-1.svg"),
    include_bytes!("../assets/demo/cover-2.svg"),
    include_bytes!("../assets/demo/cover-3.svg"),
    include_bytes!("../assets/demo/cover-4.svg"),
    include_bytes!("../assets/demo/cover-5.svg"),
];

/// A self-contained library used for README screenshots (`--scene demo --snap`).
#[cfg(debug_assertions)]
pub fn demo(s: &mut State) {
    s.screen = Screen::Library;
    s.session = Some(Session {
        server: "https://music.example.com".into(),
        token: "demo-token".into(),
        user_id: "demo-user".into(),
        user_name: "listener".into(),
    });
    s.busy = false;
    s.error = None;
    s.server = TextEdit::new("https://music.example.com");
    s.user = TextEdit::new("listener");
    s.pass = TextEdit::new("");
    s.sidebar_collapsed = false;
    s.library_tab = LibraryTab::Albums;
    s.open_album = None;
    s.albums = vec![
        Album {
            id: "demo-1".into(),
            name: "Neon Coast".into(),
            artist: "Mira Vale".into(),
            year: Some(2024),
            has_art: true,
        },
        Album {
            id: "demo-2".into(),
            name: "Paper Planets".into(),
            artist: "The Slow Orbit".into(),
            year: Some(2022),
            has_art: true,
        },
        Album {
            id: "demo-3".into(),
            name: "Blue Hour".into(),
            artist: "Harbor Lights".into(),
            year: Some(2025),
            has_art: true,
        },
        Album {
            id: "demo-4".into(),
            name: "Static Bloom".into(),
            artist: "Ash Meridian".into(),
            year: Some(2023),
            has_art: true,
        },
        Album {
            id: "demo-5".into(),
            name: "Midnight Transit".into(),
            artist: "Low Ceiling".into(),
            year: Some(2021),
            has_art: true,
        },
    ];
    let track = |name: &str, artist: &str, album: &str, index: u32, ticks: u64| Track {
        id: format!("demo-track-{album}-{index}"),
        name: name.into(),
        artist: artist.into(),
        album_id: album.into(),
        index,
        ticks,
    };
    s.tracks = vec![
        track("Saltwater Drive", "Mira Vale", "demo-1", 1, 2_540_000_000),
        track("Night Ferry", "Mira Vale", "demo-1", 2, 1_980_000_000),
        track("Glasshouse", "Mira Vale", "demo-1", 3, 2_210_000_000),
        track("Low Tide", "Mira Vale", "demo-1", 4, 1_870_000_000),
        track(
            "Paper Planets",
            "The Slow Orbit",
            "demo-2",
            1,
            2_430_000_000,
        ),
        track("Static Bloom", "Ash Meridian", "demo-3", 1, 2_760_000_000),
        track(
            "Midnight Transit",
            "Low Ceiling",
            "demo-5",
            1,
            2_080_000_000,
        ),
    ];
    s.current = Some(0);
    s.using_transcode = false;
    s.player = None;
}

pub fn init() -> State {
    let mut s = State {
        screen: Screen::Connect,
        server: TextEdit::new(DEFAULT_SERVER),
        user: TextEdit::new(""),
        pass: TextEdit::new(""),
        busy: false,
        error: None,
        session: None,
        albums: Vec::new(),
        tracks: Vec::new(),
        open_album: None,
        sidebar_collapsed: false,
        library_tab: LibraryTab::Albums,
        play_when_loaded: false,
        random_when_loaded: false,
        art_lru: Vec::new(),
        art_set: HashMap::new(),
        art_max_capacity: ART_CACHE_CAPACITY,
        art: HashMap::new(),
        art_queue: VecDeque::new(),
        cache: None,
        auth_job: Latest::default(),
        albums_job: Latest::default(),
        tracks_job: Latest::default(),
        songs_job: Latest::default(),
        art_job: Latest::default(),
        player: None,
        current: None,
        volume: 0.8,
        show_password: false,
        using_transcode: false,
        transcode_bitrate: 320000, // 320kbps default; increase for better quality
        play_job: Latest::default(),
        current_audio: None,
    };

    if let Some(session) = api::load_session() {
        s.server = TextEdit::new(session.server.clone());
        s.user = TextEdit::new(session.user_name.clone());
        s.session = Some(session);
        s.screen = Screen::Library;
    }
    s
}

pub fn setup(s: &mut State, waker: Waker) {
    s.cache = Some(ImageCache::new(waker.clone()));
    s.auth_job.set_waker(waker.clone());
    s.albums_job.set_waker(waker.clone());
    s.tracks_job.set_waker(waker.clone());
    s.songs_job.set_waker(waker.clone());
    s.art_job.set_waker(waker.clone());
    s.play_job.set_waker(waker.clone());

    // Temps from an earlier run may have been left behind by a crash.
    api::clean_temp();

    #[cfg(debug_assertions)]
    if s.albums.iter().any(|a| a.id.starts_with("demo-"))
        && let Some(cache) = &s.cache
    {
        for (album, svg) in s.albums.iter().zip(DEMO_ART) {
            let image = cache.svg(svg, 400.0, 2.0);
            let _ = image.wait();
            s.art.insert(album.id.clone(), image);
        }
    }

    // Initialize LRU cache structures
    s.art_set.reserve(ART_CACHE_CAPACITY);

    if s.session.is_some() && s.albums.is_empty() {
        load_albums(s);
    }
}

pub fn poll(s: &mut State, _time: f64, tx: &mut Tx) -> bool {
    let mut changed = false;

    if let Some(result) = s.auth_job.take() {
        s.busy = false;
        match result {
            Ok(session) => {
                api::save_session(&session);
                s.server = TextEdit::new(session.server.clone());
                s.user = TextEdit::new(session.user_name.clone());
                s.pass = TextEdit::new("");
                s.session = Some(session);
                s.error = None;
                s.screen = Screen::Library;
                load_albums(s);
            }
            Err(message) => s.error = Some(message),
        }
        changed = true;
    }

    if let Some(result) = s.albums_job.take() {
        s.busy = false;
        match result {
            Ok(albums) => {
                s.art_queue = albums
                    .iter()
                    .filter(|a| a.has_art)
                    .map(|a| a.id.clone())
                    .collect();
                s.albums = albums;
                s.error = None;
            }
            Err(message) => s.error = Some(message),
        }
        changed = true;
    }

    if let Some(result) = s.tracks_job.take() {
        s.busy = false;
        match result {
            Ok((album_id, tracks)) => {
                s.open_album = Some(album_id);
                s.tracks = tracks;
                s.error = None;
                if std::mem::take(&mut s.play_when_loaded) && !s.tracks.is_empty() {
                    play_index(s, 0);
                }
            }
            Err(message) => s.error = Some(message),
        }
        changed = true;
    }

    if let Some(result) = s.songs_job.take() {
        s.busy = false;
        match result {
            Ok(tracks) => {
                s.tracks = tracks;
                s.open_album = None;
                s.error = None;
                if std::mem::take(&mut s.random_when_loaded) && !s.tracks.is_empty() {
                    let index = random_index(s.tracks.len());
                    play_index(s, index);
                }
            }
            Err(message) => {
                s.random_when_loaded = false;
                s.error = Some(message);
            }
        }
        changed = true;
    }

    if let Some((album_id, bytes)) = s.art_job.take()
        && let (Ok(bytes), Some(cache)) = (bytes, &s.cache)
    {
        // Add to LRU cache: evict oldest if at capacity
        if s.art_lru.len() >= s.art_max_capacity && !s.art_lru.is_empty() {
            let (old_id, _) = s.art_lru.remove(0);
            s.art_set.remove(&old_id);
            s.art.remove(&old_id);
        }
        let image = cache.load(bytes);
        s.art_lru.push((album_id.clone(), image.clone()));
        s.art_set.insert(album_id.clone(), s.art_lru.len() - 1);
        s.art.insert(album_id, image);
        changed = true;
    }

    if pump_art(s) {
        changed = true;
    }

    if let Some(result) = s.play_job.take() {
        match result {
            Ok(ready) => match AudioPlayer::open_file(&ready.path, ready.duration, s.volume) {
                Ok(player) => {
                    if let Some(previous) = s.current_audio.replace(ready.path) {
                        let _ = std::fs::remove_file(previous);
                    }
                    s.player = Some(player);
                    s.current = Some(ready.index);
                    s.using_transcode = ready.transcode;
                    s.error = None;
                }
                Err(message) => {
                    let _ = std::fs::remove_file(&ready.path);
                    if ready.transcode {
                        s.player = None;
                        s.error = Some(message);
                    } else {
                        // Direct play hit a codec the decoder can't handle; retry as MP3.
                        s.error = Some(format!("{message} Retrying with transcoding…"));
                        play_index_transcode(s, ready.index);
                    }
                }
            },
            Err(message) => {
                s.player = None;
                s.error = Some(message);
            }
        }
        changed = true;
    }

    let ended = s.player.as_ref().is_some_and(|player| player.is_ended());
    let playing = s.player.as_ref().is_some_and(|player| player.is_playing());

    if ended {
        next_track(s);
        changed = true;
    } else if playing {
        tx.wake_after(Duration::from_millis(250));
        changed = true;
    }

    changed
}

// ---------------------------------------------------------------- actions

pub fn on_key(s: &mut State, event: &KeyEvent, _: &mut Tx) -> bool {
    match &event.key {
        Key::Text(t) => {
            // --- Play / Pause: Space bar ---
            if t == " " {
                toggle(s);
                return true;
            }
            // --- Next / Previous ---
            if t == "n" {
                next_track(s);
                return true;
            }
            if t == "p" {
                prev_track(s);
                return true;
            }
            // --- Mute ---
            if t == "m" {
                if let Some(player) = &s.player {
                    player.set_muted(!player.muted());
                }
                return true;
            }
        }
        // --- Arrow keys: seek 5 seconds ---
        Key::Left => {
            seek(s, -5.0);
            return true;
        }
        Key::Right => {
            seek(s, 5.0);
            return true;
        }
        Key::Up => {
            seek(s, 5.0);
            return true;
        }
        Key::Down => {
            seek(s, -5.0);
            return true;
        }
        _ => {}
    }
    // --- Unhandled: return false ---
    false
}

// ---------------------------------------------------------------- actions

pub fn connect(s: &mut State) {
    if s.busy {
        return;
    }
    let server = s.server.text.trim().to_string();
    let user = s.user.text.trim().to_string();
    let pass = s.pass.text.clone();
    if user.is_empty() {
        s.error = Some("Enter your Jellyfin username.".to_string());
        return;
    }
    s.busy = true;
    s.error = None;
    s.auth_job
        .request((), move |_| api::authenticate(&server, &user, &pass));
}

fn load_albums(s: &mut State) {
    let Some(session) = s.session.clone() else {
        return;
    };
    s.busy = true;
    s.albums_job.request((), move |_| api::albums(&session));
}

pub fn open_album(s: &mut State, album_id: String) {
    let Some(session) = s.session.clone() else {
        return;
    };
    s.busy = true;
    s.error = None;
    s.open_album = Some(album_id.clone());
    s.tracks.clear();
    s.tracks_job.request((), move |_| {
        api::tracks(&session, &album_id).map(|t| (album_id, t))
    });
}

pub fn play_first_album(s: &mut State) {
    if let Some(album) = s.albums.first() {
        let id = album.id.clone();
        s.play_when_loaded = true;
        open_album(s, id);
    }
}

pub fn load_songs(s: &mut State) {
    let Some(session) = s.session.clone() else {
        return;
    };
    s.library_tab = LibraryTab::Songs;
    s.busy = true;
    s.error = None;
    s.songs_job.request((), move |_| api::songs(&session));
}

/// Forget the saved token and return to the sign-in screen.
pub fn disconnect(s: &mut State) {
    if let Some(player) = s.player.take() {
        player.pause();
    }
    if let Some(path) = s.current_audio.take() {
        let _ = std::fs::remove_file(path);
    }
    api::clear_session();
    s.session = None;
    s.screen = Screen::Connect;
    s.albums.clear();
    s.tracks.clear();
    s.open_album = None;
    s.current = None;
    s.art.clear();
    s.art_lru.clear();
    s.art_set.clear();
    s.art_queue.clear();
    s.pass = TextEdit::new("");
    s.error = None;
    s.busy = false;
    s.sidebar_collapsed = false;
    s.library_tab = LibraryTab::Albums;
    s.using_transcode = false;
}

/// Load the whole song library, then start a random track from it.
pub fn play_random(s: &mut State) {
    let Some(session) = s.session.clone() else {
        return;
    };
    s.library_tab = LibraryTab::Songs;
    s.busy = true;
    s.error = None;
    s.random_when_loaded = true;
    s.songs_job.request((), move |_| api::songs(&session));
}

fn random_index(len: usize) -> usize {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    (nanos % len.max(1) as u128) as usize
}

fn pump_art(s: &mut State) -> bool {
    if s.art_job.is_pending() {
        return false;
    }
    let Some(session) = s.session.clone() else {
        return false;
    };
    while let Some(album_id) = s.art_queue.pop_front() {
        // Skip if already in cache (check LRU set for O(1) lookup)
        if s.art_set.contains_key(&album_id) {
            // Move to end of LRU (most recently used)
            if let Some(&idx) = s.art_set.get(&album_id) {
                let (_id, image) = s.art_lru.swap_remove(idx);
                s.art_lru.push((album_id.clone(), image));
                s.art_set.insert(album_id, s.art_lru.len() - 1);
            }
            continue;
        }
        // If at capacity, evict oldest (front of LRU vector)
        if s.art_lru.len() >= s.art_max_capacity && !s.art_lru.is_empty() {
            let (old_id, _) = s.art_lru.remove(0);
            s.art_set.remove(&old_id);
            // Also remove from the HashMap art
            s.art.remove(&old_id);
        }
        s.art_job.request((), move |_| {
            let bytes = api::image(&session, &album_id);
            (album_id.clone(), bytes)
        });
        return true;
    }
    false
}

pub fn play_index(s: &mut State, index: usize) {
    start_playback(s, index, false);
}

fn play_index_transcode(s: &mut State, index: usize) {
    start_playback(s, index, true);
}

fn start_playback(s: &mut State, index: usize, transcode: bool) {
    let Some(session) = s.session.clone() else {
        return;
    };
    let Some(track) = s.tracks.get(index) else {
        return;
    };
    // Silence the old track while the new one downloads.
    if let Some(player) = s.player.take() {
        player.pause();
    }
    s.current = Some(index);
    s.using_transcode = transcode;
    s.error = None;

    let item_id = track.id.clone();
    let duration = track.duration();
    let bitrate = s.transcode_bitrate;
    s.play_job.request((), move |_| {
        AudioPlayer::download(&session, &item_id, transcode, bitrate).map(|path| ReadyAudio {
            index,
            path,
            duration,
            transcode,
        })
    });
}

pub fn toggle(s: &mut State) {
    let restart = match &s.player {
        None => {
            if let Some(index) = s
                .current
                .or(if s.tracks.is_empty() { None } else { Some(0) })
            {
                play_index(s, index);
            }
            return;
        }
        Some(player) if player.is_ended() => true,
        Some(player) => {
            if player.is_playing() {
                player.pause();
            } else {
                player.play();
            }
            false
        }
    };
    if restart && let Some(index) = s.current {
        // A finished rodio source leaves the queue; reopen the track instead of seeking.
        play_index(s, index);
    }
}

pub fn seek(s: &mut State, delta: f64) {
    if let Some(player) = &s.player {
        let target = (player.time() + delta).max(0.0);
        player.seek(target);
    }
}

pub fn next_track(s: &mut State) {
    if s.tracks.is_empty() {
        return;
    }
    let next = match s.current {
        Some(i) if i + 1 < s.tracks.len() => i + 1,
        _ => 0,
    };
    play_index(s, next);
}

pub fn prev_track(s: &mut State) {
    if s.tracks.is_empty() {
        return;
    }
    let prev = match s.current {
        Some(i) if i > 0 => i - 1,
        Some(_) => 0,
        None => 0,
    };
    play_index(s, prev);
}

pub fn set_volume(s: &mut State, volume: f32) {
    s.volume = volume.clamp(0.0, 1.0);
    if let Some(player) = &s.player {
        player.set_volume(s.volume);
    }
}

pub fn now_playing(s: &State) -> Option<&Track> {
    s.current.and_then(|i| s.tracks.get(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_index_stays_inside_the_library() {
        for len in 0..50 {
            let index = random_index(len);
            if len == 0 {
                assert_eq!(index, 0);
            } else {
                assert!(index < len);
            }
        }
    }
}
