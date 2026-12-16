//! The images a conversation shows (`app.md` §9.4, §14): a sent message's
//! image parts as thumbnails in its turn, and one opened whole in the pane.
//!
//! A [`Picture`] is an image part as the model got it (its media type and
//! base64) and, once it is taken, a hash of both. What is drawn is a decoded
//! copy cut down to the size it is shown at, kept in a [`Cache`] by that hash
//! and size, so one image sent twice, or drawn on every frame, is decoded
//! once. The hash (over up to 6.7 MB of base64) and the decode both run off
//! the window's thread ([`Pictures`]); the row that asks draws a box of its
//! final size until the answer comes, so the list never measures it again.
//! One cache serves every session of the app, and what it lets go of is
//! released from the GPU as well (GPUI keeps a painted image's texture until
//! it is told to drop it).
//!
//! The limits of what may be attached are the SDK's image loader's, applied
//! when the image is dropped or pasted (`composer`); an image part that is
//! here has passed them, whether it was just sent or read from a saved
//! session, so nothing here checks a size or a format a second time.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use agent::model::Part;
use base64::Engine as _;
use gpui_kit::{AppContext as _, Context, Entity, Global, RenderImage};
use image::Frame;

/// The longest side of a thumbnail's bitmap: twice the box it is drawn in,
/// for a 2× display.
const THUMB_SIDE: u32 = 320;
/// The longest side of the image in the pane.
const FULL_SIDE: u32 = 1600;
/// What the cache keeps decoded, in bitmap bytes; the oldest answers go first.
const KEEP_BYTES: usize = 96 * 1024 * 1024;

/// An image part of a message, as the transcript draws and opens it.
#[derive(Debug, Clone)]
pub struct Picture {
    media_type: Arc<str>,
    data: Arc<str>,
    /// Taken off the window's thread; every clone of the picture shares it.
    hash: Arc<OnceLock<u64>>,
}

impl Picture {
    /// The picture an image part holds; `None` for any other part.
    #[must_use]
    pub fn of(part: &Part) -> Option<Self> {
        let Part::Image { media_type, data } = part else {
            return None;
        };
        Some(Self {
            media_type: Arc::from(media_type.as_str()),
            data: data.clone(),
            hash: Arc::new(OnceLock::new()),
        })
    }

    /// The pictures among `parts`, in order.
    #[must_use]
    pub fn all(parts: &[Part]) -> Vec<Self> {
        parts.iter().filter_map(Self::of).collect()
    }

    /// What the cache knows it by, a hash of its type and its bytes, once it
    /// has been taken.
    #[must_use]
    pub fn known_hash(&self) -> Option<u64> {
        self.hash.get().copied()
    }

    /// Take the hash if it is not taken. It reads every byte: never on the
    /// window's thread.
    pub fn hash_now(&self) -> u64 {
        *self.hash.get_or_init(|| {
            let mut hasher = DefaultHasher::new();
            self.media_type.hash(&mut hasher);
            self.data.hash(&mut hasher);
            hasher.finish()
        })
    }

    /// `PNG`, `JPEG`, `GIF` or `WEBP`: its format, in words.
    #[must_use]
    pub fn format(&self) -> String {
        self.media_type
            .strip_prefix("image/")
            .unwrap_or(&self.media_type)
            .to_uppercase()
    }

    /// How big the image is as saved, in the words of the composer's cards.
    #[must_use]
    pub fn size_words(&self) -> String {
        crate::composer_draft::size_words(self.data.len() / 4 * 3)
    }
}

/// How large a copy is wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PictureSize {
    /// The box in the turn.
    Thumb,
    /// The pane.
    Full,
}

impl PictureSize {
    fn side(self) -> u32 {
        match self {
            Self::Thumb => THUMB_SIDE,
            Self::Full => FULL_SIDE,
        }
    }
}

/// An image decoded and cut down to its size.
#[derive(Debug, Clone)]
pub struct Decoded {
    pub image: Arc<RenderImage>,
    /// The image's own size in pixels, before it was cut down.
    pub width: u32,
    pub height: u32,
    bytes: usize,
}

/// What the cache holds for a picture at a size.
#[derive(Debug, Clone)]
pub enum CachedPicture {
    /// A decode is running.
    Decoding,
    Ready(Decoded),
    /// It could not be decoded, and why; asked again, it is not tried again.
    Failed(String),
}

type Key = (u64, PictureSize);

/// The decoded copies, by the hash of the picture and the size. Plain state:
/// the decode that fills it is [`Pictures`]'.
#[derive(Debug, Default)]
pub struct Cache {
    slots: HashMap<Key, CachedPicture>,
    /// The decoded copies, oldest first, for the ones to drop.
    order: VecDeque<Key>,
    bytes: usize,
}

impl Cache {
    /// What the cache holds for the picture hashed `hash` at `size`.
    #[must_use]
    pub fn get(&self, hash: u64, size: PictureSize) -> Option<&CachedPicture> {
        self.slots.get(&(hash, size))
    }

    /// Take the decode of the picture hashed `hash` at `size`: `true` once,
    /// for the caller that is to run it. A copy that is decoded, being
    /// decoded or failed is not wanted again.
    pub fn claim(&mut self, hash: u64, size: PictureSize) -> bool {
        let key = (hash, size);
        if self.slots.contains_key(&key) {
            return false;
        }
        self.slots.insert(key, CachedPicture::Decoding);
        true
    }

    /// The decode of the picture hashed `hash` at `size` ended. The oldest
    /// decoded copies go when the cache holds more than it keeps (they are
    /// decoded again if asked for); the images that went are handed back, to
    /// be released from the GPU.
    #[must_use = "the images that went must be released from the GPU"]
    pub fn settle(
        &mut self,
        hash: u64,
        size: PictureSize,
        outcome: Result<Decoded, PictureError>,
    ) -> Vec<Arc<RenderImage>> {
        let key = (hash, size);
        let mut gone = Vec::new();
        match outcome {
            Ok(decoded) => {
                let bytes = decoded.bytes;
                if let Some(CachedPicture::Ready(old)) =
                    self.slots.insert(key, CachedPicture::Ready(decoded))
                {
                    self.bytes = self.bytes.saturating_sub(old.bytes);
                    self.order.retain(|kept| *kept != key);
                    gone.push(old.image);
                }
                self.bytes += bytes;
                self.order.push_back(key);
            }
            Err(why) => {
                self.slots
                    .insert(key, CachedPicture::Failed(why.to_string()));
            }
        }
        while self.bytes > KEEP_BYTES && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(CachedPicture::Ready(evicted)) = self.slots.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(evicted.bytes);
                gone.push(evicted.image);
            }
        }
        gone
    }

    /// Every decoded image, taken out: the cache is going away.
    #[must_use = "the images must be released from the GPU"]
    pub fn drain(&mut self) -> Vec<Arc<RenderImage>> {
        self.order.clear();
        self.bytes = 0;
        self.slots
            .drain()
            .filter_map(|(_, slot)| match slot {
                CachedPicture::Ready(decoded) => Some(decoded.image),
                _ => None,
            })
            .collect()
    }

    /// How many bitmap bytes are decoded now.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// Why a picture could not be decoded.
#[derive(Debug, thiserror::Error)]
pub enum PictureError {
    /// The image part is not base64.
    #[error("the image is not valid base64")]
    NotBase64,
    /// Its bytes are not an image, in the decoder's words.
    #[error(transparent)]
    NotImage(image::ImageError),
}

/// Decode `picture` and cut it down to fit `size`: the work the window does
/// off its thread.
///
/// # Errors
/// The image part is not base64, or its bytes are not an image.
pub fn decode(picture: &Picture, size: PictureSize) -> Result<Decoded, PictureError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(picture.data.as_bytes())
        .map_err(|_| PictureError::NotBase64)?;
    let whole = image::load_from_memory(&bytes).map_err(PictureError::NotImage)?;
    let (width, height) = (whole.width(), whole.height());
    let side = size.side();
    let shown = if width > side || height > side {
        whole.thumbnail(side, side)
    } else {
        whole
    };
    let mut pixels = shown.into_rgba8();
    // GPUI draws BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let bytes = pixels.as_raw().len();
    Ok(Decoded {
        image: Arc::new(RenderImage::new(vec![Frame::new(pixels)])),
        width,
        height,
        bytes,
    })
}

/// The app's pictures: the cache, and the hashing and decoding that fill it.
/// An entity of its own, so a row of the list can ask for a picture while it
/// is drawn.
#[derive(Debug, Default)]
pub struct Pictures {
    cache: Cache,
    /// Pictures whose hash is being taken, by the address of the cell that
    /// will hold it (held, so the address is not reused meanwhile).
    hashing: HashMap<usize, Arc<OnceLock<u64>>>,
}

impl Pictures {
    /// What there is to draw for `picture` at `size`. A picture's hash, and
    /// then a copy nobody has asked for, are made off the window's thread,
    /// and the window draws again when each is.
    pub fn show(
        &mut self,
        picture: &Picture,
        size: PictureSize,
        cx: &mut Context<Self>,
    ) -> CachedPicture {
        let Some(hash) = picture.known_hash() else {
            self.take_hash(picture, cx);
            return CachedPicture::Decoding;
        };
        if self.cache.claim(hash, size) {
            let job = picture.clone();
            cx.spawn(async move |this, cx| {
                let outcome = cx
                    .background_executor()
                    .spawn(async move { decode(&job, size) })
                    .await;
                let _ = this.update(cx, |pictures, cx| {
                    for gone in pictures.cache.settle(hash, size, outcome) {
                        cx.drop_image(gone, None);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        self.cache
            .get(hash, size)
            .cloned()
            .unwrap_or(CachedPicture::Decoding)
    }

    /// Take `picture`'s hash in the background, once.
    fn take_hash(&mut self, picture: &Picture, cx: &mut Context<Self>) {
        let cell = Arc::as_ptr(&picture.hash).addr();
        if self.hashing.contains_key(&cell) {
            return;
        }
        self.hashing.insert(cell, picture.hash.clone());
        let job = picture.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move { job.hash_now() })
                .await;
            let _ = this.update(cx, |pictures, cx| {
                pictures.hashing.remove(&cell);
                cx.notify();
            });
        })
        .detach();
    }

    /// The cache, for a test.
    #[must_use]
    pub fn cache(&self) -> &Cache {
        &self.cache
    }
}

/// The one `Pictures` of the app, held as a global so that every session's
/// window shares it: one cap, and an image seen in two sessions decoded once.
struct SharedPictures(Entity<Pictures>);

impl Global for SharedPictures {}

/// The app's `Pictures`, made when first asked for. When it is released its
/// images are released from the GPU.
pub fn shared<T: 'static>(cx: &mut Context<T>) -> Entity<Pictures> {
    if let Some(SharedPictures(held)) = cx.try_global::<SharedPictures>() {
        return held.clone();
    }
    let made = cx.new(|_| Pictures::default());
    made.update(cx, |_, cx| {
        cx.on_release(|pictures, cx| {
            for image in pictures.cache.drain() {
                cx.drop_image(image, None);
            }
        })
        .detach();
    });
    cx.set_global(SharedPictures(made.clone()));
    made
}

#[cfg(test)]
mod tests;
