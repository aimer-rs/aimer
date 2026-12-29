//! The plain-data vocabulary of the audio crate: where a sound comes from, how
//! often it repeats, what it is doing, and why it failed.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

/// Where the encoded audio comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioSource {
    /// A file registered in `Aimer.toml`, addressed by its project-relative
    /// path (the same key `Image::asset` uses). It is looked up in the working
    /// directory, then in the app bundle's resource directory.
    Bundled(String),
    /// A file on the host file system.
    File(PathBuf),
    /// An `http` or `https` URL. The whole file is downloaded before it plays,
    /// so seeking and looping are instant afterwards. For long remote audio use
    /// [`AudioSource::Stream`] instead.
    Url(String),
    /// An `http` or `https` URL played while it downloads.
    ///
    /// A [`Sound`](crate::Sound) cannot stream, so it downloads this source
    /// like [`AudioSource::Url`].
    Stream(String),
    /// A whole encoded file in memory.
    Bytes(Arc<[u8]>),
}

impl AudioSource {
    /// A bundled asset, by its project-relative path.
    #[inline]
    pub fn bundled(key: impl Into<String>) -> Self {
        Self::Bundled(key.into())
    }

    /// A file on the host file system.
    #[inline]
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File(path.into())
    }

    /// A remote file, downloaded completely before it plays.
    #[inline]
    pub fn url(url: impl Into<String>) -> Self {
        Self::Url(url.into())
    }

    /// A remote file, played as soon as enough of it has arrived.
    #[inline]
    pub fn stream(url: impl Into<String>) -> Self {
        Self::Stream(url.into())
    }

    /// A whole encoded file in memory, such as one the application has read or made itself.
    #[inline]
    pub fn bytes(file: impl Into<Arc<[u8]>>) -> Self {
        Self::Bytes(file.into())
    }

    /// A sound made of `samples`, for one speaker or both alike, `rate` of them a second.
    ///
    /// They go from `-1.0` to `1.0`; what is beyond is cut off, and `NaN` is silent.
    ///
    /// ```
    /// use aimer_audio::AudioSource;
    ///
    /// // A tenth of a second of a clear A.
    /// let beep: Vec<f32> = (0..4410)
    ///     .map(|index| (index as f32 / 44_100.0 * 440.0 * std::f32::consts::TAU).sin() * 0.3)
    ///     .collect();
    /// let beep = AudioSource::samples(44_100, &beep);
    /// ```
    pub fn samples(rate: u32, samples: &[f32]) -> Self {
        Self::bytes(wav(rate, samples))
    }
}

/// A WAV file of one channel with 16-bit samples.
fn wav(rate: u32, samples: &[f32]) -> Vec<u8> {
    let size = samples.len() as u32 * 2;
    let mut file = Vec::with_capacity(44 + size as usize);
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    file.extend(1_u16.to_le_bytes()); // PCM
    file.extend(1_u16.to_le_bytes()); // one channel
    file.extend(rate.to_le_bytes());
    file.extend((rate * 2).to_le_bytes()); // bytes a second
    file.extend(2_u16.to_le_bytes()); // bytes a sample
    file.extend(16_u16.to_le_bytes()); // bits a sample
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    for sample in samples {
        file.extend(((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    file
}

/// How many times a track plays before it finishes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioLoops {
    /// Play once.
    #[default]
    Once,
    /// Play this many times in total. `Count(0)` and `Count(1)` play once.
    Count(u32),
    /// Repeat until paused or stopped.
    Infinite,
}

impl AudioLoops {
    /// The number of repeats after the first play; `-1` means forever.
    pub(crate) fn extra_plays(self) -> i64 {
        match self {
            Self::Once => 0,
            Self::Count(total) => i64::from(total.saturating_sub(1)),
            Self::Infinite => -1,
        }
    }
}

/// What a player or sound is doing right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    /// Nothing has been loaded.
    Idle,
    /// The source is being fetched or opened.
    Loading,
    /// Loaded, and not started yet (or stopped).
    Ready,
    /// Producing sound. A track asked to play while still loading counts as
    /// playing: it starts the moment it is ready.
    Playing,
    /// Asked to play, but waiting for streamed data to arrive. It resumes by
    /// itself, so it counts as playing for [`AudioPlayer::is_playing`](crate::AudioPlayer::is_playing).
    Buffering,
    /// Paused partway through.
    Paused,
    /// Reached the end and is not repeating.
    Finished,
    /// Loading or playback failed; see `error()`.
    Failed,
}

/// Why audio could not be loaded or played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioError {
    /// This platform has no audio backend yet.
    Unsupported,
    /// The bundled asset or file does not exist.
    NotFound(String),
    /// The file could not be read.
    Io(String),
    /// The download failed.
    Network(String),
    /// The data is not audio the platform can decode.
    Decode(String),
    /// The platform refused to start playback.
    Playback(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("audio playback is not supported on this platform"),
            Self::NotFound(what) => write!(f, "audio source not found: {what}"),
            Self::Io(why) => write!(f, "could not read audio: {why}"),
            Self::Network(why) => write!(f, "could not download audio: {why}"),
            Self::Decode(why) => write!(f, "could not decode audio: {why}"),
            Self::Playback(why) => write!(f, "could not play audio: {why}"),
        }
    }
}

impl std::error::Error for AudioError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loops_map_to_extra_plays_with_forever_as_minus_one() {
        assert_eq!(AudioLoops::Once.extra_plays(), 0);
        assert_eq!(AudioLoops::Count(0).extra_plays(), 0);
        assert_eq!(AudioLoops::Count(1).extra_plays(), 0);
        assert_eq!(AudioLoops::Count(3).extra_plays(), 2);
        assert_eq!(AudioLoops::Infinite.extra_plays(), -1);
    }

    #[test]
    fn a_huge_count_does_not_overflow() {
        assert_eq!(AudioLoops::Count(u32::MAX).extra_plays(), i64::from(u32::MAX) - 1);
    }

    #[test]
    fn samples_become_a_wav_file() {
        let AudioSource::Bytes(file) = AudioSource::samples(8000, &[0.0, 1.0, -3.0, f32::NAN]) else {
            panic!("it is in memory")
        };
        assert_eq!(file.len(), 44 + 8);
        assert_eq!((&file[..4], &file[36..40]), (&b"RIFF"[..], &b"data"[..]));
        assert_eq!(file[24..28], 8000_u32.to_le_bytes());
        let samples: Vec<i16> = file[44..].chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect();
        assert_eq!(samples, [0, 32767, -32767, 0]);
    }
}
