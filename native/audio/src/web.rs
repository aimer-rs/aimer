//! The web: one `HTMLAudioElement` per voice.
//!
//! The browser fetches, buffers, streams and decodes, so every source becomes
//! a URL and is prepared in place, with no helper thread (there are none):
//! a bundled asset is served from the site root, like bundled images; a URL
//! is used as it is, so `AudioSource::url` streams here too; a host file
//! cannot be reached and fails with [`AudioError::Unsupported`].
//!
//! Browsers refuse to start audio before the user has interacted with the
//! page. Such a refusal arrives asynchronously. A track then waits for the
//! next press or key and starts by itself; a short sound is left out, because
//! nobody wants to hear it late.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AudioContext, Blob, HtmlAudioElement, StereoPannerNode, Url};

use crate::backend::{Backend, Voice, VoiceData};
use crate::{AudioError, AudioSource};

/// `HAVE_FUTURE_DATA`: enough is buffered to play on from the playhead.
const HAVE_FUTURE_DATA: u16 = 3;
/// `MEDIA_ERR_NETWORK`.
const MEDIA_ERR_NETWORK: u16 = 2;
/// The last buffered range ending this close to the end counts as complete.
const COMPLETE_SLACK: f64 = 0.25;

/// Where the balanced voices play. Made for the first of them, because a page has only a few.
type Output = Rc<RefCell<Option<AudioContext>>>;

pub(crate) struct WebBackend {
    output: Output,
}

/// The URL a bundled asset is served from: the site root.
fn asset_url(key: &str) -> String {
    if key.starts_with('/') {
        key.to_string()
    } else {
        format!("/{key}")
    }
}

impl WebBackend {
    fn voice(&self, data: &VoiceData) -> Result<WebVoice, AudioError> {
        match data {
            VoiceData::Stream(url) => WebVoice::new(url, self.output.clone()),
            VoiceData::Asset(key) => WebVoice::new(&asset_url(key), self.output.clone()),
            VoiceData::Bytes(bytes) => {
                let url = blob_url(bytes).map_err(|error| AudioError::Playback(describe(&error)))?;
                let mut voice = WebVoice::new(&url, self.output.clone())?;
                voice.blob = Some(url);
                Ok(voice)
            }
            // `prepare_now` has refused files already.
            VoiceData::Path(_) => Err(AudioError::Unsupported),
        }
    }
}

impl Backend for WebBackend {
    fn new() -> Self {
        Self {
            output: Output::default(),
        }
    }

    fn open(&mut self, data: &VoiceData) -> Result<Box<dyn Voice>, AudioError> {
        self.voice(data).map(|voice| Box::new(voice) as Box<dyn Voice>)
    }

    fn open_sound(&mut self, data: &VoiceData) -> Result<Box<dyn Voice>, AudioError> {
        let mut voice = self.voice(data)?;
        voice.waits = false;
        Ok(Box::new(voice))
    }

    fn fetch(_url: &str) -> Result<Vec<u8>, AudioError> {
        // Never called: `prepare_now` handles every source.
        Err(AudioError::Unsupported)
    }

    fn prepare_now(source: &AudioSource, _want_bytes: bool) -> Option<Result<VoiceData, AudioError>> {
        Some(match source {
            AudioSource::Bundled(key) => Ok(VoiceData::Stream(asset_url(key))),
            AudioSource::Url(url) | AudioSource::Stream(url) => Ok(VoiceData::Stream(url.clone())),
            AudioSource::Bytes(bytes) => Ok(VoiceData::Bytes(bytes.clone())),
            AudioSource::File(_) => Err(AudioError::Unsupported),
        })
    }
}

/// A URL of the browser for a file in memory; it has to be given back.
fn blob_url(bytes: &[u8]) -> Result<String, JsValue> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    Url::create_object_url_with_blob(&Blob::new_with_u8_array_sequence(&parts)?)
}

/// Whether the page may balance what `url` plays. A sound of another site would become silent.
fn is_own(url: &str) -> bool {
    let Some(location) = web_sys::window().map(|window| window.location()) else {
        return false;
    };
    let (Ok(page), Ok(origin)) = (location.href(), location.origin()) else {
        return false;
    };
    Url::new_with_base(url, &page).is_ok_and(|url| url.origin() == origin)
}

fn describe(value: &JsValue) -> String {
    value
        .as_string()
        .or_else(|| js_sys::Reflect::get(value, &"message".into()).ok()?.as_string())
        .unwrap_or_else(|| "the browser refused to play".into())
}

/// The name of a rejection, such as `NotAllowedError`.
fn name_of(error: &JsValue) -> Option<String> {
    js_sys::Reflect::get(error, &"name".into()).ok()?.as_string()
}

/// A track that the browser refused to start.
struct Waiting {
    element: HtmlAudioElement,
    intent: Rc<Cell<bool>>,
    refused: Rc<RefCell<Option<String>>>,
    output: Output,
}

thread_local! {
    static WAITING: RefCell<Vec<Waiting>> = const { RefCell::new(Vec::new()) };
    static LISTENS: Cell<bool> = const { Cell::new(false) };
}

impl Waiting {
    fn start(self) {
        if let Some(context) = &*self.output.borrow() {
            let _ = context.resume();
        }
        match self.element.play() {
            Ok(promise) => self.follow(promise, true),
            Err(error) => *self.refused.borrow_mut() = Some(describe(&error)),
        }
    }

    /// Sees whether the start of the element works out. `waits` tells what to do when it was too early for one.
    fn follow(self, promise: js_sys::Promise, waits: bool) {
        wasm_bindgen_futures::spawn_local(async move {
            let Err(error) = JsFuture::from(promise).await else { return };
            match name_of(&error).as_deref() {
                Some("NotAllowedError") if waits => {
                    listen();
                    WAITING.with_borrow_mut(|waiting| waiting.push(self));
                }
                Some("NotAllowedError") => self.intent.set(false),
                // It was paused before it had begun, by us.
                Some("AbortError") => {}
                _ => *self.refused.borrow_mut() = Some(describe(&error)),
            }
        });
    }
}

/// Has the page start what waits, at every press and key.
fn listen() {
    if LISTENS.replace(true) {
        return;
    }
    let Some(window) = web_sys::window() else { return };
    let start = Closure::<dyn FnMut()>::new(|| {
        for track in WAITING.take() {
            if track.intent.get() {
                track.start();
            }
        }
    });
    // A finger counts only when it is lifted. The capture phase comes before the app can take the event.
    for event in ["pointerdown", "pointerup", "keydown"] {
        let _ = window.add_event_listener_with_callback_and_bool(event, start.as_ref().unchecked_ref(), true);
    }
    // For as long as the page is there.
    start.forget();
}

struct WebVoice {
    element: HtmlAudioElement,
    /// Whether it starts later when it was too early, as a track does.
    waits: bool,
    /// A rejected `play()`, reported by its promise after the call returned.
    refused: Rc<RefCell<Option<String>>>,
    /// Whether the engine last asked this voice to play: `paused` flips back
    /// asynchronously when a start is refused, which is not the end.
    intent: Rc<Cell<bool>>,
    output: Output,
    /// In the way of the sound once it has left the middle. An element cannot be taken out of it again.
    panner: Option<StereoPannerNode>,
    /// The URL to give back when the voice is dropped.
    blob: Option<String>,
}

impl WebVoice {
    fn new(url: &str, output: Output) -> Result<Self, AudioError> {
        let element = HtmlAudioElement::new_with_src(url).map_err(|error| AudioError::Playback(describe(&error)))?;
        // Start fetching at once, so the first `play` has less to wait for.
        element.set_preload("auto");
        Ok(Self {
            element,
            waits: true,
            refused: Rc::new(RefCell::new(None)),
            intent: Rc::default(),
            output,
            panner: None,
            blob: None,
        })
    }

    /// Leads the sound of the element through a panner.
    fn make_panner(&self) -> Result<StereoPannerNode, JsValue> {
        let mut output = self.output.borrow_mut();
        let context = match &*output {
            Some(context) => context,
            None => output.insert(AudioContext::new()?),
        };
        let panner = context.create_stereo_panner()?;
        panner.connect_with_audio_node(&context.destination())?;
        context
            .create_media_element_source(&self.element)?
            .connect_with_audio_node(&panner)?;
        Ok(panner)
    }

    /// A context made before the reader touched the page stands still until it is told to go on.
    fn wake_output(&self) {
        if self.panner.is_some()
            && let Some(context) = &*self.output.borrow()
        {
            let _ = context.resume();
        }
    }
}

impl Drop for WebVoice {
    fn drop(&mut self) {
        self.intent.set(false);
        let _ = self.element.pause();
        // Detaching the source stops the download.
        self.element.remove_attribute("src").ok();
        self.element.load();
        if let Some(panner) = &self.panner {
            let _ = panner.disconnect();
        }
        if let Some(url) = &self.blob {
            let _ = Url::revoke_object_url(url);
        }
    }
}

impl Voice for WebVoice {
    fn duration(&self) -> f64 {
        let duration = self.element.duration();
        // `NaN` until the metadata arrives; `Infinity` for a live stream.
        if duration.is_finite() { duration } else { f64::NAN }
    }

    fn position(&self) -> f64 {
        self.element.current_time().max(0.0)
    }

    fn is_playing(&self) -> bool {
        self.intent.get() && !self.element.ended()
    }

    fn play(&mut self) -> Result<(), AudioError> {
        self.intent.set(true);
        *self.refused.borrow_mut() = None;
        self.wake_output();
        let promise = self
            .element
            .play()
            .map_err(|error| AudioError::Playback(describe(&error)))?;
        let track = Waiting {
            element: self.element.clone(),
            intent: self.intent.clone(),
            refused: self.refused.clone(),
            output: self.output.clone(),
        };
        track.follow(promise, self.waits);
        Ok(())
    }

    fn pause(&mut self) {
        self.intent.set(false);
        let _ = self.element.pause();
    }

    fn stop(&mut self) {
        self.pause();
        self.element.set_current_time(0.0);
    }

    fn seek(&mut self, seconds: f64) {
        self.element.set_current_time(seconds.max(0.0));
    }

    fn set_volume(&mut self, volume: f32) {
        self.element.set_volume(f64::from(volume));
    }

    fn set_pan(&mut self, pan: f32) {
        if pan != 0.0 && self.panner.is_none() && is_own(&self.element.src()) {
            self.panner = self.make_panner().ok();
        }
        if let Some(panner) = &self.panner {
            panner.pan().set_value(pan);
        }
    }

    fn set_extra_loops(&mut self, extra: i64) {
        self.element.set_loop(extra < 0);
    }

    fn is_buffering(&self) -> bool {
        self.intent.get() && !self.element.ended() && self.element.ready_state() < HAVE_FUTURE_DATA
    }

    fn buffered(&self) -> f64 {
        let position = self.position();
        let ranges = self.element.buffered();
        let mut end = position;
        for index in 0..ranges.length() {
            let (Ok(start), Ok(stop)) = (ranges.start(index), ranges.end(index)) else {
                continue;
            };
            if start <= position + COMPLETE_SLACK && stop > end {
                end = stop;
            }
        }
        let duration = self.duration();
        if duration.is_finite() && end >= duration - COMPLETE_SLACK {
            return duration;
        }
        end
    }

    fn error(&self) -> Option<AudioError> {
        if let Some(why) = self.refused.borrow().clone() {
            return Some(AudioError::Playback(why));
        }
        let error = self.element.error()?;
        let message = error.message();
        let message = if message.is_empty() {
            format!("media error {}", error.code())
        } else {
            message
        };
        Some(if error.code() == MEDIA_ERR_NETWORK {
            AudioError::Network(message)
        } else {
            AudioError::Decode(message)
        })
    }
}
