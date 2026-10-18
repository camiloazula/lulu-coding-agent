//! The images a conversation shows (`app.md` §9.4, §14): a sent message's
//! image parts as thumbnails in its turn, and one opened whole in the pane.
//!
//! A [`Picture`] is an image part as the model got it (its media type and
//! base64) with a hash of both, taken once. What is drawn is a decoded copy
//! cut down to the size it is shown at, kept in a [`Cache`] by that hash and
//! size, so one image sent twice, or drawn on every frame, is decoded once.
//! The decode runs off the window's thread ([`Pictures`]); the row that asks
//! draws a box of its final size until the answer comes, so the list never
//! measures it again.
//!
//! The limits of what may be attached are the SDK's image loader's, applied
//! when the image is dropped or pasted (`composer`); an image part that is
//! here has passed them, whether it was just sent or read from a saved
//! session, so nothing here checks a size or a format a second time.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use agent::model::Part;
use base64::Engine as _;
use gpui_kit::{AppContext as _, Context, RenderImage};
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
    hash: u64,
}

impl Picture {
    /// The picture an image part holds; `None` for any other part.
    #[must_use]
    pub fn of(part: &Part) -> Option<Self> {
        let Part::Image { media_type, data } = part else {
            return None;
        };
        let mut hasher = DefaultHasher::new();
        media_type.hash(&mut hasher);
        data.hash(&mut hasher);
        Some(Self {
            media_type: Arc::from(media_type.as_str()),
            data: data.clone(),
            hash: hasher.finish(),
        })
    }

    /// The pictures among `parts`, in order.
    #[must_use]
    pub fn all(parts: &[Part]) -> Vec<Self> {
        parts.iter().filter_map(Self::of).collect()
    }

    /// What the cache knows it by: a hash of its type and its bytes.
    #[must_use]
    pub fn hash(&self) -> u64 {
        self.hash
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
        crate::composer::size_words(self.data.len() / 4 * 3)
    }
}

/// How large a copy is wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    /// The box in the turn.
    Thumb,
    /// The pane.
    Full,
}

impl Size {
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
pub enum Slot {
    /// A decode is running.
    Decoding,
    Ready(Decoded),
    /// It could not be decoded, and why; asked again, it is not tried again.
    Failed(String),
}

type Key = (u64, Size);

/// The decoded copies, by picture and size. Plain state: the decode that
/// fills it is [`Pictures`]'.
#[derive(Debug, Default)]
pub struct Cache {
    slots: HashMap<Key, Slot>,
    /// The decoded copies, oldest first, for the ones to drop.
    order: VecDeque<Key>,
    bytes: usize,
}

impl Cache {
    /// What the cache holds for `picture` at `size`.
    #[must_use]
    pub fn get(&self, picture: &Picture, size: Size) -> Option<&Slot> {
        self.slots.get(&(picture.hash, size))
    }

    /// Take the decode of `picture` at `size`: `true` once, for the caller
    /// that is to run it. A copy that is decoded, being decoded or failed is
    /// not wanted again.
    pub fn claim(&mut self, picture: &Picture, size: Size) -> bool {
        let key = (picture.hash, size);
        if self.slots.contains_key(&key) {
            return false;
        }
        self.slots.insert(key, Slot::Decoding);
        true
    }

    /// The decode of `picture` at `size` ended. The oldest decoded copies go
    /// when the cache holds more than it keeps; they are decoded again if
    /// they are asked for.
    pub fn settle(&mut self, picture: &Picture, size: Size, outcome: Result<Decoded, String>) {
        let key = (picture.hash, size);
        match outcome {
            Ok(decoded) => {
                let bytes = decoded.bytes;
                if let Some(Slot::Ready(old)) = self.slots.insert(key, Slot::Ready(decoded)) {
                    self.bytes = self.bytes.saturating_sub(old.bytes);
                    self.order.retain(|kept| *kept != key);
                }
                self.bytes += bytes;
                self.order.push_back(key);
            }
            Err(why) => {
                self.slots.insert(key, Slot::Failed(why));
            }
        }
        while self.bytes > KEEP_BYTES && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(Slot::Ready(gone)) = self.slots.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(gone.bytes);
            }
        }
    }

    /// How many bitmap bytes are decoded now.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// Decode `picture` and cut it down to fit `size`: the work the window does
/// off its thread.
///
/// # Errors
/// The image part is not base64, or its bytes are not an image.
pub fn decode(picture: &Picture, size: Size) -> Result<Decoded, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(picture.data.as_bytes())
        .map_err(|_| "the image is not valid base64".to_string())?;
    let whole = image::load_from_memory(&bytes).map_err(|why| why.to_string())?;
    let (width, height) = (whole.width(), whole.height());
    let side = size.side();
    let shown = if width > side || height > side {
        whole.thumbnail(side, side)
    } else {
        whole
    };
    let mut pixels = shown.into_rgba8();
    // GPUI draws BGRA.
    for pixel in pixels.chunks_exact_mut(4) {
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

/// The window's pictures: the cache, and the decodes that fill it. An entity
/// of its own, so a row of the list can ask for a picture while it is drawn.
#[derive(Debug, Default)]
pub struct Pictures {
    cache: Cache,
}

impl Pictures {
    /// What there is to draw for `picture` at `size`. A copy nobody has
    /// asked for is decoded off the window's thread, and the window draws
    /// again when it is.
    pub fn show(&mut self, picture: &Picture, size: Size, cx: &mut Context<Self>) -> Slot {
        if self.cache.claim(picture, size) {
            let picture = picture.clone();
            cx.spawn(async move |this, cx| {
                let job = picture.clone();
                let outcome = cx
                    .background_executor()
                    .spawn(async move { decode(&job, size) })
                    .await;
                let _ = this.update(cx, |pictures, cx| {
                    pictures.cache.settle(&picture, size, outcome);
                    cx.notify();
                });
            })
            .detach();
        }
        self.cache
            .get(picture, size)
            .cloned()
            .unwrap_or(Slot::Decoding)
    }

    /// The cache, for a test.
    #[must_use]
    pub fn cache(&self) -> &Cache {
        &self.cache
    }
}

/// A new, empty `Pictures`, for a window to hold.
pub fn new<T: 'static>(cx: &mut Context<T>) -> gpui_kit::Entity<Pictures> {
    cx.new(|_| Pictures::default())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// A PNG of `width` × `height`, as the image part of a message.
    fn part(width: u32, height: u32, shade: u8) -> Part {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba([shade, 40, 90, 255]))
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        Part::Image {
            media_type: "image/png".to_string(),
            data: base64::engine::general_purpose::STANDARD.encode(out).into(),
        }
    }

    fn picture(width: u32, height: u32, shade: u8) -> Picture {
        Picture::of(&part(width, height, shade)).unwrap()
    }

    #[test]
    fn only_an_image_part_is_a_picture() {
        assert!(Picture::of(&Part::Text {
            content: "hello".into()
        })
        .is_none());
        let parts = [
            Part::Text {
                content: "see".into(),
            },
            part(4, 4, 1),
            part(4, 4, 2),
        ];
        assert_eq!(Picture::all(&parts).len(), 2);
    }

    #[test]
    fn the_same_image_has_the_same_hash_wherever_it_was_sent() {
        let a = picture(8, 8, 10);
        let b = picture(8, 8, 10);
        assert_eq!(a.hash(), b.hash());
        assert_ne!(a.hash(), picture(8, 8, 11).hash());
        assert_eq!(a.format(), "PNG");
    }

    #[test]
    fn an_image_is_decoded_once_however_often_it_is_asked_for() {
        let mut cache = Cache::default();
        let a = picture(8, 8, 10);
        assert!(
            cache.claim(&a, Size::Thumb),
            "the first asks for the decode"
        );
        assert!(!cache.claim(&a, Size::Thumb), "the second finds it running");
        assert!(matches!(cache.get(&a, Size::Thumb), Some(Slot::Decoding)));
        cache.settle(&a, Size::Thumb, decode(&a, Size::Thumb));
        assert!(matches!(cache.get(&a, Size::Thumb), Some(Slot::Ready(_))));
        // The same image sent in another message is the same copy.
        assert!(!cache.claim(&picture(8, 8, 10), Size::Thumb));
        // Another size is another copy.
        assert!(cache.claim(&a, Size::Full));
        assert!(cache.claim(&picture(8, 8, 11), Size::Thumb));
    }

    #[test]
    fn a_picture_that_would_not_decode_is_not_tried_again() {
        let mut cache = Cache::default();
        let bad = Picture::of(&Part::Image {
            media_type: "image/png".to_string(),
            data: "not an image".into(),
        })
        .unwrap();
        assert!(cache.claim(&bad, Size::Thumb));
        cache.settle(&bad, Size::Thumb, decode(&bad, Size::Thumb));
        assert!(matches!(
            cache.get(&bad, Size::Thumb),
            Some(Slot::Failed(_))
        ));
        assert!(!cache.claim(&bad, Size::Thumb));
    }

    #[test]
    fn an_image_is_cut_down_to_the_size_it_is_shown_at_and_keeps_its_own() {
        let wide = picture(1280, 640, 3);
        let thumb = decode(&wide, Size::Thumb).unwrap();
        assert_eq!((thumb.width, thumb.height), (1280, 640));
        let shown = thumb.image.size(0);
        assert_eq!((shown.width.0, shown.height.0), (320, 160));
        let full = decode(&wide, Size::Full).unwrap();
        assert_eq!(
            full.image.size(0).width.0,
            1280,
            "a small image is not enlarged"
        );
        let tiny = decode(&picture(10, 5, 3), Size::Thumb).unwrap();
        assert_eq!(tiny.image.size(0).width.0, 10);
    }

    #[test]
    fn the_oldest_copies_go_when_the_cache_holds_too_much() {
        let mut cache = Cache::default();
        let pictures: Vec<Picture> = (0..4).map(|shade| picture(4, 4, shade)).collect();
        let ready = |picture: &Picture| decode(picture, Size::Thumb).unwrap();
        for picture in &pictures {
            assert!(cache.claim(picture, Size::Thumb));
            let mut decoded = ready(picture);
            // Each stands for a third of what the cache keeps.
            decoded.bytes = KEEP_BYTES / 3;
            cache.settle(picture, Size::Thumb, Ok(decoded));
        }
        assert!(cache.bytes() <= KEEP_BYTES);
        assert!(
            cache.get(&pictures[0], Size::Thumb).is_none(),
            "the oldest went"
        );
        assert!(
            matches!(cache.get(&pictures[1], Size::Thumb), Some(Slot::Ready(_))),
            "only as many go as it takes to fit"
        );
        assert!(matches!(
            cache.get(&pictures[3], Size::Thumb),
            Some(Slot::Ready(_))
        ));
        // One that went is wanted, so it is decoded again.
        assert!(cache.claim(&pictures[0], Size::Thumb));
    }

    #[test]
    fn a_copy_decoded_again_is_counted_once() {
        let mut cache = Cache::default();
        let a = picture(4, 4, 1);
        cache.claim(&a, Size::Thumb);
        cache.settle(&a, Size::Thumb, decode(&a, Size::Thumb));
        let once = cache.bytes();
        cache.settle(&a, Size::Thumb, decode(&a, Size::Thumb));
        assert_eq!(cache.bytes(), once);
        assert_eq!(cache.order.len(), 1);
    }
}
