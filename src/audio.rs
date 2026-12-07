//! Playback.
//!
//! JellyAmp downloads the authenticated stream to a temporary file and decodes it with rodio
//! (cpal output + Symphonia). Doing this on every platform keeps volume, mute, and seeking
//! consistent, including on macOS where Rune's AVFoundation player has no volume control.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::api::{self, Session};

pub struct AudioPlayer {
    // The sink keeps the OS output stream alive for as long as the player exists.
    _sink: rodio::MixerDeviceSink,
    player: rodio::Player,
    duration: Option<f64>,
    volume: AtomicU32,
    muted: AtomicBool,
}

impl AudioPlayer {
    pub fn open_file(path: &Path, duration: f64, volume: f32) -> Result<Self, String> {
        use rodio::Source as _;

        let sink = rodio::DeviceSinkBuilder::open_default_sink()
            .map_err(|e| format!("No audio output device: {e}"))?;
        let file = std::fs::File::open(path)
            .map_err(|e| format!("Could not open the downloaded track: {e}"))?;
        let decoder = rodio::Decoder::try_from(file)
            .map_err(|e| format!("Could not decode this track: {e}"))?;
        let decoded = decoder.total_duration().map(|d| d.as_secs_f64());
        let duration = decoded
            .filter(|d| *d > 0.0)
            .or((duration > 0.0).then_some(duration));

        let player = rodio::Player::connect_new(sink.mixer());
        player.set_volume(volume);
        player.append(decoder);
        player.play();

        Ok(Self {
            _sink: sink,
            player,
            duration,
            volume: AtomicU32::new(volume.to_bits()),
            muted: AtomicBool::new(false),
        })
    }

    /// Download the stream and start decoding it. Blocking: call from Rune's background pool.
    pub fn download(
        session: &Session,
        item_id: &str,
        transcode: bool,
        bitrate: u32,
    ) -> Result<std::path::PathBuf, String> {
        api::download_track(session, item_id, transcode, bitrate)
    }

    pub fn is_playing(&self) -> bool {
        !self.player.is_paused() && !self.player.empty()
    }

    pub fn time(&self) -> f64 {
        self.player.get_pos().as_secs_f64()
    }

    pub fn duration(&self) -> Option<f64> {
        self.duration
    }

    pub fn is_ended(&self) -> bool {
        self.player.empty()
    }

    pub fn play(&self) {
        self.player.play();
    }

    pub fn pause(&self) {
        self.player.pause();
    }

    pub fn seek(&self, seconds: f64) {
        let _ = self
            .player
            .try_seek(std::time::Duration::from_secs_f64(seconds.max(0.0)));
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume.store(volume.to_bits(), Ordering::SeqCst);
        if !self.muted.load(Ordering::SeqCst) {
            self.player.set_volume(volume);
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
        let volume = if muted {
            0.0
        } else {
            f32::from_bits(self.volume.load(Ordering::SeqCst))
        };
        self.player.set_volume(volume);
    }

    pub fn muted(&self) -> bool {
        self.muted.load(Ordering::SeqCst)
    }
}
