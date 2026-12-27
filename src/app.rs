//! App state and the background plumbing: sign-in, library loads, cover art and playback.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{Image, ImageCache, Key, KeyEvent, Latest, Live, LiveText, TextEdit, Tx, Waker};

use crate::api::{self, Album, AudioStream, Session, Track};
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

    // Album art loaded on demand for the albums the view actually draws.
    art: ArtStore,

    // Rune background job waker and image decode cache
    cache: Option<ImageCache>,

    // Background jobs
    auth_job: Latest<Result<Session, String>>,
    albums_job: Latest<Result<Vec<Album>, String>>,
    tracks_job: Latest<Result<(String, Vec<Track>), String>>,
    songs_job: Latest<Result<Vec<Track>, String>>,
    art_jobs: Vec<Latest<ArtResult>>,

    pub player: Option<AudioPlayer>,
    /// Metadata of the track selected for playback. Kept as a full track, not an index into
    /// `tracks`: those lists get replaced when the user switches albums or tabs.
    pub current: Option<Track>,
    pub volume: f32,
    pub show_password: bool,
    pub using_transcode: bool,

    // Transcode quality setting (bitrate in bps; 0 = direct play only)
    pub transcode_bitrate: u32,

    // Live values for the transport bar, so progress updates don't rebuild the whole view.
    pub progress: Live<f32>,
    pub position_text: LiveText,

    // Playback opens the authenticated stream, prebuffers it, then decodes while it downloads.
    play_job: Latest<Result<ReadyAudio, String>>,
}

/// Decoded cover art for visible albums, bounded to an LRU of `ART_CACHE_CAPACITY` images.
/// The view calls [`ArtStore::get`] while drawing; a miss queues a background fetch and wakes
/// `poll` to schedule it.
struct ArtStore {
    waker: Option<Waker>,
    inner: RefCell<ArtInner>,
}

#[derive(Default)]
struct ArtInner {
    images: HashMap<String, Image>,
    /// Least recently used first; ids that are currently in `images`.
    order: VecDeque<String>,
    /// Albums already loaded, loading, or failed since the last reset. Eviction removes an id
    /// so it can be fetched again if it scrolls back into view.
    requested: HashSet<String>,
    /// Albums the view asked for, not yet handed to a fetch slot.
    queue: VecDeque<String>,
}

impl ArtStore {
    fn new() -> Self {
        Self {
            waker: None,
            inner: RefCell::new(ArtInner::default()),
        }
    }

    fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    fn wake(&self) {
        if let Some(waker) = &self.waker {
            waker();
        }
    }

    /// Cached art for `album_id`, touching it as most recently used. A miss schedules a fetch
    /// for a visible album and returns `None` so the view draws a placeholder.
    fn get(&self, album_id: &str) -> Option<Image> {
        let mut inner = self.inner.borrow_mut();
        if let Some(image) = inner.images.get(album_id).cloned() {
            if let Some(pos) = inner.order.iter().position(|id| id == album_id) {
                inner.order.remove(pos);
                inner.order.push_back(album_id.to_string());
            }
            return Some(image);
        }
        let wake = if inner.requested.insert(album_id.to_string()) {
            inner.queue.push_back(album_id.to_string());
            true
        } else {
            false
        };
        drop(inner);
        if wake {
            self.wake();
        }
        None
    }

    /// Stores a decoded image, evicting the least recently used one past capacity.
    fn put(&self, album_id: String, image: Image) {
        let mut inner = self.inner.borrow_mut();
        inner.requested.insert(album_id.clone());
        if inner.images.insert(album_id.clone(), image).is_none() {
            inner.order.push_back(album_id);
        } else {
            if let Some(pos) = inner.order.iter().position(|id| *id == album_id) {
                inner.order.remove(pos);
            }
            inner.order.push_back(album_id);
        }
        while inner.order.len() > ART_CACHE_CAPACITY {
            if let Some(old) = inner.order.pop_front() {
                inner.images.remove(&old);
                inner.requested.remove(&old);
            }
        }
    }

    /// A failed fetch is forgotten so a later view rebuild can try again, without waking
    /// `poll` and retrying in a tight loop on its own.
    fn fetch_failed(&self, album_id: &str) {
        let mut inner = self.inner.borrow_mut();
        if !inner.images.contains_key(album_id) {
            inner.requested.remove(album_id);
        }
    }

    fn take_queued(&self) -> Option<String> {
        self.inner.borrow_mut().queue.pop_front()
    }

    fn reset(&self) {
        *self.inner.borrow_mut() = ArtInner::default();
    }
}

struct ReadyAudio {
    track: Track,
    stream: AudioStream,
    duration: f64,
    transcode: bool,
}

type ArtResult = (String, Result<Vec<u8>, String>);

const ART_CACHE_CAPACITY: usize = 64; // keep the last 64 album covers in memory
const ART_FETCHERS: usize = 4; // covers fetched concurrently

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
    s.current = s.tracks.first().cloned();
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
        art: ArtStore::new(),
        cache: None,
        auth_job: Latest::default(),
        albums_job: Latest::default(),
        tracks_job: Latest::default(),
        songs_job: Latest::default(),
        art_jobs: (0..ART_FETCHERS).map(|_| Latest::default()).collect(),
        player: None,
        current: None,
        volume: 0.8,
        show_password: false,
        using_transcode: false,
        transcode_bitrate: 320000, // 320kbps default; increase for better quality
        progress: Live::new(0.0),
        position_text: LiveText::new("0:00"),
        play_job: Latest::default(),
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
    s.play_job.set_waker(waker.clone());
    for job in &s.art_jobs {
        job.set_waker(waker.clone());
    }
    s.art.set_waker(waker);

    // Temp files from versions that downloaded tracks before playback may be left over.
    api::clean_temp();

    #[cfg(debug_assertions)]
    if s.albums.iter().any(|a| a.id.starts_with("demo-"))
        && let Some(cache) = &s.cache
    {
        for (album, svg) in s.albums.iter().zip(DEMO_ART) {
            let image = cache.svg(svg, 400.0, 2.0);
            let _ = image.wait();
            s.art.put(album.id.clone(), image);
        }
    }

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
                s.art.reset();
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
                s.art.reset();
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
            Err(message) => {
                s.play_when_loaded = false;
                s.error = Some(message);
            }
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

    let mut landed = Vec::new();
    for job in &s.art_jobs {
        if let Some(result) = job.take() {
            landed.push(result);
        }
    }
    for (album_id, bytes) in landed {
        match (bytes, &s.cache) {
            (Ok(bytes), Some(cache)) => {
                let image = cache.load(bytes);
                s.art.put(album_id, image);
                changed = true;
            }
            (Err(_), _) => s.art.fetch_failed(&album_id),
            (Ok(_), None) => {}
        }
    }

    pump_art(s);

    if let Some(result) = s.play_job.take() {
        match result {
            Ok(ready) => {
                let ReadyAudio {
                    track,
                    stream,
                    duration,
                    transcode,
                } = ready;
                match AudioPlayer::open_stream(stream, duration, s.volume) {
                    Ok(player) => {
                        s.player = Some(player);
                        s.using_transcode = transcode;
                        s.error = None;
                    }
                    Err(message) => {
                        s.player = None;
                        if transcode {
                            s.error = Some(message);
                        } else {
                            // Direct play hit a codec the decoder can't handle; retry as MP3.
                            s.error = Some(format!("{message} Retrying with transcoding…"));
                            play_track_transcode(s, track);
                        }
                    }
                }
            }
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
        advance_after_end(s);
        changed = true;
    } else if playing {
        // Refresh the live progress bindings; the view itself is not rebuilt.
        tx.wake_after(Duration::from_millis(250));
    }
    update_progress(s);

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
    open_album_inner(s, album_id, false);
}

fn open_album_inner(s: &mut State, album_id: String, autoplay: bool) {
    let Some(session) = s.session.clone() else {
        return;
    };
    // A pending song-library load must not land after this album and replace its tracks.
    s.songs_job.cancel();
    s.random_when_loaded = false;
    s.play_when_loaded = autoplay;
    s.library_tab = LibraryTab::Albums;
    s.busy = true;
    s.error = None;
    s.open_album = Some(album_id.clone());
    s.tracks.clear();
    s.current = None; // Clear stale current track when switching albums
    s.tracks_job.request((), move |_| {
        api::tracks(&session, &album_id).map(|t| (album_id, t))
    });
}

pub fn play_first_album(s: &mut State) {
    if let Some(album) = s.albums.first() {
        let id = album.id.clone();
        open_album_inner(s, id, true);
    }
}

pub fn load_songs(s: &mut State) {
    let Some(session) = s.session.clone() else {
        return;
    };
    s.tracks_job.cancel();
    s.play_when_loaded = false;
    s.random_when_loaded = false;
    s.library_tab = LibraryTab::Songs;
    s.open_album = None;
    s.tracks.clear();
    s.current = None; // Clear stale current track when switching to songs view
    s.busy = true;
    s.error = None;
    s.songs_job.request((), move |_| api::songs(&session));
}

/// Refresh the library by re-fetching albums and tracks from the Jellyfin server.
/// This does not require disconnecting and reconnecting.
pub fn refresh_library(s: &mut State) {
    let Some(session) = s.session.clone() else {
        s.error = Some("Not connected to a server.".to_string());
        return;
    };
    s.busy = true;
    s.error = None;
    // Reset art cache so covers are re-fetched
    s.art.reset();
    // Re-load the album list
    s.albums_job.request((), move |_| api::albums(&session));
}

/// Forget the saved token and return to the sign-in screen.
pub fn disconnect(s: &mut State) {
    if let Some(player) = s.player.take() {
        player.pause();
    }
    // Cancel every in-flight request so nothing from the old session lands afterwards.
    s.auth_job.cancel();
    s.albums_job.cancel();
    s.tracks_job.cancel();
    s.songs_job.cancel();
    s.play_job.cancel();
    for job in &s.art_jobs {
        job.cancel();
    }
    api::clear_session();
    s.session = None;
    s.screen = Screen::Connect;
    s.albums.clear();
    s.tracks.clear();
    s.open_album = None;
    s.current = None;
    s.play_when_loaded = false;
    s.random_when_loaded = false;
    s.art.reset();
    s.pass = TextEdit::new("");
    s.error = None;
    s.busy = false;
    s.sidebar_collapsed = false;
    s.library_tab = LibraryTab::Albums;
    s.using_transcode = false;
    update_progress(s);
}

/// Load the whole song library, then start a random track from it.
pub fn play_random(s: &mut State) {
    let Some(session) = s.session.clone() else {
        return;
    };
    s.tracks_job.cancel();
    s.play_when_loaded = false;
    s.library_tab = LibraryTab::Songs;
    s.open_album = None;
    s.tracks.clear();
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

fn pump_art(s: &mut State) {
    let Some(session) = s.session.clone() else {
        return;
    };
    loop {
        let Some(slot) = s.art_jobs.iter().position(|job| !job.is_pending()) else {
            return;
        };
        let Some(album_id) = s.art.take_queued() else {
            return;
        };
        let session = session.clone();
        let result_id = album_id.clone();
        s.art_jobs[slot].request((), move |_| {
            let bytes = api::image(&session, &album_id);
            (result_id, bytes)
        });
    }
}

pub fn play_index(s: &mut State, index: usize) {
    let Some(track) = s.tracks.get(index).cloned() else {
        return;
    };
    start_playback(s, track, false);
}

/// Play a track from the current list by id. Rows use ids rather than positions so a rebuilt
/// list can never make a row play the wrong song.
pub fn play_track_id(s: &mut State, track_id: &str) {
    let Some(track) = s.tracks.iter().find(|track| track.id == track_id).cloned() else {
        return;
    };
    start_playback(s, track, false);
}

fn play_track_transcode(s: &mut State, track: Track) {
    start_playback(s, track, true);
}

fn start_playback(s: &mut State, track: Track, transcode: bool) {
    let Some(session) = s.session.clone() else {
        return;
    };
    // Silence the old track (dropping its player also stops its background download).
    if let Some(player) = s.player.take() {
        player.pause();
    }
    s.current = Some(track.clone());
    s.using_transcode = transcode;
    s.error = None;

    let item_id = track.id.clone();
    let duration = track.duration();
    let bitrate = s.transcode_bitrate;
    s.play_job.request((), move |_| {
        api::open_track_stream(&session, &item_id, transcode, bitrate).map(|stream| ReadyAudio {
            track,
            stream,
            duration,
            transcode,
        })
    });
}

pub fn toggle(s: &mut State) {
    match &s.player {
        None => {
            if let Some(track) = s.current.clone().or_else(|| s.tracks.first().cloned()) {
                start_playback(s, track, false);
            }
        }
        Some(player) if player.is_ended() => {
            // A finished rodio source leaves the queue; reopen the track instead of seeking.
            if let Some(track) = s.current.clone() {
                start_playback(s, track, false);
            }
        }
        Some(player) => {
            if player.is_playing() {
                player.pause();
            } else {
                player.play();
                // Make sure the next frame polls and keeps the progress wake scheduled.
                s.art.wake();
            }
            update_progress(s);
        }
    }
}

pub fn seek(s: &mut State, delta: f64) {
    if let Some(player) = &s.player {
        let target = (player.time() + delta).max(0.0);
        player.seek(target);
    }
    update_progress(s);
}

pub fn next_track(s: &mut State) {
    if s.tracks.is_empty() {
        return;
    }
    let next = s
        .current
        .as_ref()
        .and_then(|current| s.tracks.iter().position(|t| t.id == current.id))
        .map(|i| if i + 1 < s.tracks.len() { i + 1 } else { 0 })
        .unwrap_or(0);
    let track = s.tracks[next].clone();
    start_playback(s, track, false);
}

pub fn prev_track(s: &mut State) {
    if s.tracks.is_empty() {
        return;
    }
    let prev = s
        .current
        .as_ref()
        .and_then(|current| s.tracks.iter().position(|t| t.id == current.id))
        .map(|i| i.saturating_sub(1))
        .unwrap_or(0);
    let track = s.tracks[prev].clone();
    start_playback(s, track, false);
}

/// Called when the decoder runs out of audio. Advances through the current list, and stops at
/// the end instead of looping the first track forever.
fn advance_after_end(s: &mut State) {
    let Some(index) = s
        .current
        .as_ref()
        .and_then(|current| s.tracks.iter().position(|t| t.id == current.id))
    else {
        stop_playback(s);
        return;
    };
    if let Some(next) = s.tracks.get(index + 1).cloned() {
        start_playback(s, next, false);
    } else {
        stop_playback(s);
    }
}

fn stop_playback(s: &mut State) {
    s.player = None;
}

pub fn set_volume(s: &mut State, volume: f32) {
    s.volume = volume.clamp(0.0, 1.0);
    if let Some(player) = &s.player {
        player.set_volume(s.volume);
    }
}

pub fn now_playing(s: &State) -> Option<&Track> {
    s.current.as_ref()
}

/// Cached cover art for an album. A missing cover queues a background fetch for next poll.
pub fn album_art(s: &State, album_id: &str) -> Option<Image> {
    s.art.get(album_id)
}

/// Duration to show for the current track: the decoder's value when known, otherwise the
/// catalog metadata.
pub fn playback_duration(s: &State) -> f64 {
    s.player
        .as_ref()
        .and_then(|player| player.duration())
        .filter(|duration| *duration > 0.0)
        .unwrap_or_else(|| now_playing(s).map(|t| t.duration()).unwrap_or(0.0))
}

/// Publish the transport position to the live progress bindings without rebuilding the view.
fn update_progress(s: &State) {
    let position = s.player.as_ref().map(|player| player.time()).unwrap_or(0.0);
    let duration = playback_duration(s);
    let fraction = if duration > 0.0 {
        (position / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    s.progress.set(fraction);
    s.position_text.set(crate::view::winamp_clock(position));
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

    fn test_image() -> Image {
        let cache = ImageCache::new(std::sync::Arc::new(|| {}));
        cache.rgba(1, 1, vec![255u8; 4])
    }

    #[test]
    fn art_misses_queue_once_and_wake_the_app() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut store = ArtStore::new();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        store.set_waker(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));

        assert!(store.get("album-a").is_none());
        assert!(store.get("album-a").is_none());
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        assert_eq!(store.take_queued().as_deref(), Some("album-a"));
        assert!(store.take_queued().is_none());

        store.put("album-a".into(), test_image());
        assert!(store.get("album-a").is_some());
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn art_cache_evicts_least_recently_used_and_can_refetch() {
        let store = ArtStore::new();
        for i in 0..ART_CACHE_CAPACITY {
            let id = format!("album-{i}");
            store.put(id.clone(), test_image());
            let _ = store.get(&id);
        }
        // Touch album-0 so album-1 becomes the least recently used entry.
        assert!(store.get("album-0").is_some());
        store.put("album-new".into(), test_image());

        let inner = store.inner.borrow();
        assert_eq!(inner.images.len(), ART_CACHE_CAPACITY);
        assert!(!inner.images.contains_key("album-1"));
        assert!(inner.images.contains_key("album-0"));
        assert!(inner.images.contains_key("album-new"));
        drop(inner);

        // An evicted visible cover is queued for fetching again instead of staying blank.
        assert!(store.get("album-1").is_none());
        assert_eq!(store.take_queued().as_deref(), Some("album-1"));
    }

    #[test]
    fn failed_art_fetch_can_be_retried_later() {
        let store = ArtStore::new();
        assert!(store.get("album-x").is_none());
        assert_eq!(store.take_queued().as_deref(), Some("album-x"));
        store.fetch_failed("album-x");
        assert!(store.get("album-x").is_none());
        assert_eq!(store.take_queued().as_deref(), Some("album-x"));
    }

    #[test]
    fn current_track_metadata_survives_a_track_list_swap() {
        let mut s = init();
        let playing = Track {
            id: "song-1".into(),
            name: "Song One".into(),
            artist: "Artist".into(),
            album_id: "album-a".into(),
            index: 1,
            ticks: 10_000_000,
        };
        s.current = Some(playing);
        s.tracks = vec![Track {
            id: "album-track".into(),
            name: "Other".into(),
            artist: "Other Artist".into(),
            album_id: "album-b".into(),
            index: 1,
            ticks: 10_000_000,
        }];
        assert_eq!(now_playing(&s).unwrap().name, "Song One");
    }
}
