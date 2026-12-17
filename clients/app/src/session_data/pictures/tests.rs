//! A conversation's images: their hash, decoding once, cutting down, and the cache.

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

/// The hash of a picture, taken as the background does.
fn hash(picture: &Picture) -> u64 {
    picture.hash_now()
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
fn a_picture_has_no_hash_until_it_is_taken_and_clones_share_it() {
    let image = picture(8, 8, 10);
    let clone = image.clone();
    assert_eq!(image.known_hash(), None, "making a picture reads no bytes");
    let taken = hash(&clone);
    assert_eq!(image.known_hash(), Some(taken));
}

#[test]
fn the_same_image_has_the_same_hash_wherever_it_was_sent() {
    let image = picture(8, 8, 10);
    assert_eq!(hash(&image), hash(&picture(8, 8, 10)));
    assert_ne!(hash(&image), hash(&picture(8, 8, 11)));
    assert_eq!(image.format(), "PNG");
}

#[test]
fn an_image_is_decoded_once_however_often_it_is_asked_for() {
    let mut cache = Cache::default();
    let image = picture(8, 8, 10);
    let digest = hash(&image);
    assert!(
        cache.claim(digest, PictureSize::Thumb),
        "the first asks for the decode"
    );
    assert!(
        !cache.claim(digest, PictureSize::Thumb),
        "the second finds it running"
    );
    assert!(matches!(
        cache.get(digest, PictureSize::Thumb),
        Some(CachedPicture::Decoding)
    ));
    let gone = cache.settle(
        digest,
        PictureSize::Thumb,
        decode(&image, PictureSize::Thumb),
    );
    assert!(gone.is_empty());
    assert!(matches!(
        cache.get(digest, PictureSize::Thumb),
        Some(CachedPicture::Ready(_))
    ));
    // The same image sent in another message is the same copy.
    assert!(!cache.claim(hash(&picture(8, 8, 10)), PictureSize::Thumb));
    // Another size is another copy.
    assert!(cache.claim(digest, PictureSize::Full));
    assert!(cache.claim(hash(&picture(8, 8, 11)), PictureSize::Thumb));
}

#[test]
fn a_picture_that_would_not_decode_is_not_tried_again() {
    let mut cache = Cache::default();
    let bad = Picture::of(&Part::Image {
        media_type: "image/png".to_string(),
        data: "not an image".into(),
    })
    .unwrap();
    let digest = hash(&bad);
    assert!(cache.claim(digest, PictureSize::Thumb));
    let _ = cache.settle(digest, PictureSize::Thumb, decode(&bad, PictureSize::Thumb));
    assert!(matches!(
        cache.get(digest, PictureSize::Thumb),
        Some(CachedPicture::Failed(_))
    ));
    assert!(!cache.claim(digest, PictureSize::Thumb));
}

#[test]
fn an_image_is_cut_down_to_the_size_it_is_shown_at_and_keeps_its_own() {
    let wide = picture(1280, 640, 3);
    let thumb = decode(&wide, PictureSize::Thumb).unwrap();
    assert_eq!((thumb.width, thumb.height), (1280, 640));
    let shown = thumb.image.size(0);
    assert_eq!((shown.width.0, shown.height.0), (320, 160));
    let full = decode(&wide, PictureSize::Full).unwrap();
    assert_eq!(
        full.image.size(0).width.0,
        1280,
        "a small image is not enlarged"
    );
    let tiny = decode(&picture(10, 5, 3), PictureSize::Thumb).unwrap();
    assert_eq!(tiny.image.size(0).width.0, 10);
}

#[test]
fn the_oldest_copies_go_when_the_cache_holds_too_much_and_are_handed_back() {
    let mut cache = Cache::default();
    let pictures: Vec<Picture> = (0..4).map(|shade| picture(4, 4, shade)).collect();
    let mut kept = Vec::new();
    let mut handed_back = Vec::new();
    for picture in &pictures {
        let digest = hash(picture);
        assert!(cache.claim(digest, PictureSize::Thumb));
        let mut decoded = decode(picture, PictureSize::Thumb).unwrap();
        kept.push(decoded.image.clone());
        // Each stands for a third of what the cache keeps.
        decoded.bytes = KEEP_BYTES / 3;
        handed_back.extend(cache.settle(digest, PictureSize::Thumb, Ok(decoded)));
    }
    assert!(cache.bytes() <= KEEP_BYTES);
    let first = hash(&pictures[0]);
    assert!(
        cache.get(first, PictureSize::Thumb).is_none(),
        "the oldest went"
    );
    assert!(
        matches!(
            cache.get(hash(&pictures[1]), PictureSize::Thumb),
            Some(CachedPicture::Ready(_))
        ),
        "only as many go as it takes to fit"
    );
    assert!(matches!(
        cache.get(hash(&pictures[3]), PictureSize::Thumb),
        Some(CachedPicture::Ready(_))
    ));
    assert_eq!(handed_back.len(), 1, "the one that went is given back");
    assert!(
        Arc::ptr_eq(&handed_back[0], &kept[0]),
        "it is the oldest's image, to be released from the GPU"
    );
    // One that went is wanted, so it is decoded again.
    assert!(cache.claim(first, PictureSize::Thumb));
}

#[test]
fn a_cache_that_goes_away_gives_every_decoded_image_back() {
    let mut cache = Cache::default();
    for shade in 0..3 {
        let image = picture(4, 4, shade);
        let digest = hash(&image);
        cache.claim(digest, PictureSize::Thumb);
        let _ = cache.settle(
            digest,
            PictureSize::Thumb,
            decode(&image, PictureSize::Thumb),
        );
    }
    cache.claim(99, PictureSize::Thumb); // still decoding: nothing to give back
    assert_eq!(cache.drain().len(), 3);
    assert_eq!(cache.bytes(), 0);
}

#[test]
fn a_copy_decoded_again_is_counted_once_and_the_old_image_is_given_back() {
    let mut cache = Cache::default();
    let image = picture(4, 4, 1);
    let digest = hash(&image);
    cache.claim(digest, PictureSize::Thumb);
    let _ = cache.settle(
        digest,
        PictureSize::Thumb,
        decode(&image, PictureSize::Thumb),
    );
    let once = cache.bytes();
    let gone = cache.settle(
        digest,
        PictureSize::Thumb,
        decode(&image, PictureSize::Thumb),
    );
    assert_eq!(cache.bytes(), once);
    assert_eq!(cache.order.len(), 1);
    assert_eq!(gone.len(), 1);
}
