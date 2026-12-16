//! What the composer holds besides its text (`app.md` §9.1): the images
//! attached, the long pastes held behind their chips, and the history of what
//! was sent. The rules are the SDK's and the TUI's: an image is `[Image #N]`
//! in the text and a `Part::Image` when sent, a long paste is a
//! `[Pasted text #N · …]` chip swapped for its text when sent
//! (`agent::paste`), and what the text is made of — the verb, a `!cmd`, an
//! `@path`, a chip — is `agent::typed`'s. Nothing here draws or touches a
//! window, so its tests run without one.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use agent::capabilities_core::attach::{
    try_load_image_bytes, try_read_image, ImageLoadError, LoadedImage, MAX_IMAGE_BYTES,
};
use agent::paste::{self, PastedText};
use agent::typed::{self, Chip, Look, Newer, Recalled, SentHistory};
use agent::Part;
use gpui_kit::{Image, ImageFormat};

use crate::pictures::Picture;

/// An image attached to the message being written.
#[derive(Clone)]
pub struct Attached {
    /// The number in its `[Image #N]` chip; never reused.
    pub id: usize,
    /// The file's name, or `pasted image` for one from the clipboard.
    pub name: String,
    /// The encoded image, as the model gets it.
    pub part: Part,
    /// The same image as the lightbox draws it. Made once, with the
    /// attachment: every copy of it shares the hash taken on first use.
    pub picture: Picture,
    /// What the thumbnail is drawn from.
    pub thumbnail: Arc<Image>,
    /// Its size in bytes, for the label.
    pub bytes: usize,
}

impl Attached {
    /// The chip that stands for it in the text.
    pub fn chip(&self) -> String {
        typed::image_chip(self.id)
    }
}

/// A long paste, as the row above the text shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldPaste {
    pub id: usize,
    /// `[Pasted text #3 · 212 lines]`.
    pub chip: String,
    /// Its size in the words of the chip: `212 lines`, `4,100 chars`.
    pub size: String,
    /// The first line of it, cut, for the card.
    pub first_line: String,
}

/// What a send hands over.
pub struct Submission {
    /// The words as typed, chips in place: what your message shows and the
    /// history keeps.
    pub shown: String,
    /// What the model gets: each held paste swapped for its text.
    pub text: String,
    /// The images whose chips are still in the text, in attachment order.
    pub images: Vec<Part>,
    /// The same images as the composer held them, so a message taken back
    /// from the queue gets them back under their chips.
    pub attached: Vec<Attached>,
}

/// Why something could not be attached, in the words the tray says.
pub fn refusal(error: &ImageLoadError) -> String {
    match error {
        ImageLoadError::TooLarge { bytes } => format!(
            "That image is {} MB; the limit is {} MB.",
            bytes / (1024 * 1024),
            MAX_IMAGE_BYTES / (1024 * 1024)
        ),
        other => format!("Could not attach it: {other}."),
    }
}

/// What a composer hands to another along with its text: the images and the
/// long pastes the chips in that text stand for, under the numbers they have.
#[derive(Clone, Default)]
pub struct Carried {
    images: Vec<Attached>,
    pastes: HashMap<usize, PastedText>,
}

/// The composer's held things.
#[derive(Default)]
pub struct ComposerHeld {
    images: Vec<Attached>,
    pastes: HashMap<usize, PastedText>,
    /// The next chip number, shared by images and pastes so no two chips
    /// repeat.
    next_id: usize,
    /// What was sent, words as typed (chips and all), and the images each
    /// brings back: the SDK's rules, the TUI's.
    history: SentHistory<Attached>,
}

impl ComposerHeld {
    fn take_id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }

    /// Attach the image in `bytes` as `name`; the chip to put in the text.
    pub fn attach_image(&mut self, name: &str, bytes: Vec<u8>) -> Result<String, ImageLoadError> {
        let loaded = try_load_image_bytes(&bytes)?;
        self.attach_loaded(name, bytes, loaded)
    }

    /// Hold an image the SDK's loader accepted, under a new chip. The loader
    /// only ever makes an image part; a part that is not one is refused.
    fn attach_loaded(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        loaded: LoadedImage,
    ) -> Result<String, ImageLoadError> {
        let format = match loaded.media_type {
            "image/png" => ImageFormat::Png,
            "image/jpeg" => ImageFormat::Jpeg,
            "image/gif" => ImageFormat::Gif,
            _ => ImageFormat::Webp,
        };
        let picture = Picture::of(&loaded.part).ok_or(ImageLoadError::NotImageData)?;
        let id = self.take_id();
        let size = bytes.len();
        let attached = Attached {
            id,
            name: name.to_string(),
            part: loaded.part,
            picture,
            thumbnail: Arc::new(Image::from_bytes(format, bytes)),
            bytes: size,
        };
        let chip = attached.chip();
        self.images.push(attached);
        Ok(chip)
    }

    /// Attach the image file at `path`. A file that is not an image is the
    /// caller's to take as a mention; this says why it is not one.
    pub fn attach_image_file(&mut self, path: &Path) -> Result<String, ImageLoadError> {
        let (bytes, loaded) = try_read_image(path)?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        self.attach_loaded(&name, bytes, loaded)
    }

    /// Hold a long paste behind a chip and return the chip; `None` when
    /// `pasted` is short enough to go in as it is.
    pub fn hold_paste(&mut self, pasted: &str) -> Option<String> {
        let text = paste::normalise_newlines(pasted);
        if !paste::is_long(&text) {
            return None;
        }
        let id = self.take_id();
        let chip = paste::chip_label(id, &text);
        self.pastes.insert(
            id,
            PastedText {
                chip: chip.clone(),
                text,
            },
        );
        Some(chip)
    }

    /// The images whose chip is in `text`, as the row above the text shows
    /// them.
    pub fn images_in(&self, text: &str) -> Vec<&Attached> {
        self.images
            .iter()
            .filter(|attached| text.contains(&attached.chip()))
            .collect()
    }

    /// The long pastes whose chip is in `text`, as the row above shows them.
    pub fn pastes_in(&self, text: &str) -> Vec<HeldPaste> {
        let chars: Vec<char> = text.chars().collect();
        let mut found: Vec<HeldPaste> = paste::held_ranges(&chars, &self.pastes)
            .into_iter()
            .filter_map(|range| {
                let chip: String = chars[range].iter().collect();
                self.pastes
                    .values()
                    .find(|held| held.chip == chip)
                    .map(|held| HeldPaste {
                        id: id_of(&chip),
                        chip: held.chip.clone(),
                        size: size_of(&held.chip),
                        first_line: first_line(&held.text),
                    })
            })
            .collect();
        found.dedup_by(|later, earlier| later.id == earlier.id);
        found
    }

    /// The text without the chip `chip` (an attachment's remove), and the
    /// attachment dropped with it.
    pub fn remove_chip(&mut self, text: &str, chip: &str) -> String {
        self.images.retain(|attached| attached.chip() != chip);
        let Some(at) = text.find(chip) else {
            return text.to_string();
        };
        let (before, after) = (&text[..at], &text[at + chip.len()..]);
        // A chip sat between words: one blank goes with it (the one after,
        // else the one before), and nothing else in the message is touched.
        match (after.strip_prefix(' '), before.strip_suffix(' ')) {
            (Some(rest), _) => format!("{before}{rest}"),
            (None, Some(head)) => format!("{head}{after}"),
            (None, None) => format!("{before}{after}"),
        }
    }

    /// What the chips in `text` stand for, to put in another composer.
    pub fn carried(&self, text: &str) -> Carried {
        Carried {
            images: self.images_in(text).into_iter().cloned().collect(),
            pastes: self
                .pastes_in(text)
                .into_iter()
                .filter_map(|card| Some((card.id, self.pastes.get(&card.id)?.clone())))
                .collect(),
        }
    }

    /// Put what another composer carried under its chips, numbers kept so the
    /// chips in the text stay held; the numbers this one gives out next
    /// start above them.
    pub fn restore_carried(&mut self, carried: Carried) {
        self.restore(carried.images);
        self.restore_pastes(carried.pastes);
    }

    /// Put attachments taken back from a queued message under their chips.
    pub fn restore(&mut self, attached: Vec<Attached>) {
        for attached in attached {
            self.next_id = self.next_id.max(attached.id);
            if !self.images.iter().any(|held| held.id == attached.id) {
                self.images.push(attached);
            }
        }
    }

    /// Put long pastes carried from another composer behind their chips, as
    /// [`Self::restore`] does images.
    pub fn restore_pastes(&mut self, pastes: HashMap<usize, PastedText>) {
        for (id, paste) in pastes {
            self.next_id = self.next_id.max(id);
            self.pastes.insert(id, paste);
        }
    }

    /// Whether the chip `kind` written as `text` stands for something held:
    /// only a held chip is coloured in the input.
    pub fn holds(&self, kind: Chip, text: &str) -> bool {
        match kind {
            Chip::Image(id) => self.images.iter().any(|attached| attached.id == id),
            Chip::Paste(id) => paste::holds(id, text, &self.pastes),
        }
    }

    /// What each char of `text` is, for the input's colours: the TUI's rules
    /// (`agent::typed`), with only held chips coloured.
    pub fn looks(&self, text: &str) -> Vec<Look> {
        typed::looks(&typed::Typed {
            text,
            verb_len: known_verb_len(text),
            held: &|kind, chip| self.holds(kind, chip),
        })
    }

    /// Take what is written as a message: the words, what the model gets, and
    /// the images that stay referenced. The attachments are used up; the
    /// pastes stay, so a chip recalled from history still names its text.
    /// `None` for nothing to send.
    pub fn submit(&mut self, text: &str) -> Option<Submission> {
        let shown = text.trim().to_string();
        if shown.is_empty() {
            return None;
        }
        let images: Vec<Attached> = self.images_in(&shown).into_iter().cloned().collect();
        let parts = images
            .iter()
            .map(|attached| attached.part.clone())
            .collect();
        self.images.clear();
        self.history.record(&shown);
        self.history.keep_attachments(&shown, images.clone());
        Some(Submission {
            text: paste::expand(&shown, &self.pastes),
            shown,
            images: parts,
            attached: images,
        })
    }

    /// Keep `sent`, taken off the queue unsent, in the history: a message
    /// typed is there already; a prompt nobody typed (a command's, a skill's)
    /// is recorded now, with its images, as the next `↑`.
    pub fn keep_sent(&mut self, sent: &Submission) {
        if self.history.entries().contains(&sent.shown) {
            return;
        }
        self.history.record(&sent.shown);
        self.history
            .keep_attachments(&sent.shown, sent.attached.clone());
    }

    /// `text` with each held paste's chip swapped for its text.
    #[must_use]
    pub fn expand(&self, text: &str) -> String {
        paste::expand(text, &self.pastes)
    }

    /// `↑`: the next older thing sent, with its images back under their
    /// chips. `None` when there is none older.
    pub fn older(&mut self) -> Option<String> {
        let recalled = self.history.older()?;
        Some(put_back(&mut self.images, recalled))
    }

    /// `↓`: one newer; past the newest, an empty composer. `None` when not
    /// browsing.
    pub fn newer(&mut self) -> Option<String> {
        match self.history.newer()? {
            Newer::Entry(recalled) => Some(put_back(&mut self.images, recalled)),
            Newer::Present => Some(String::new()),
        }
    }

    /// The history stands at its start: the next `↑` is the newest.
    pub fn stop_browsing(&mut self) {
        self.history.stop_browsing();
    }

    /// Whether `↑` and `↓` are walking the history now.
    pub fn browsing(&self) -> bool {
        self.history.browsing().is_some()
    }
}

/// The text of a recalled entry, its images put back in `images` under their
/// chips, each once.
fn put_back(images: &mut Vec<Attached>, recalled: Recalled<'_, Attached>) -> String {
    for attached in recalled.attachments {
        if !images.iter().any(|held| held.id == attached.id) {
            images.push(attached.clone());
        }
    }
    recalled.text.to_owned()
}

/// The chars of the known `/command` `text` starts with
/// (`agent::typed::known_verb_len`, with the commands every frontend has).
pub fn known_verb_len(text: &str) -> Option<usize> {
    typed::known_verb_len(text, |verb| agent::Builtin::for_verb(verb).is_some())
}

/// The number in a paste chip.
fn id_of(chip: &str) -> usize {
    let chars: Vec<char> = chip.chars().collect();
    paste::chip_ranges(&chars).first().map_or(0, |(_, id)| *id)
}

/// The size a paste chip states: what follows its ` · `.
fn size_of(chip: &str) -> String {
    chip.split_once(" · ")
        .map(|(_, rest)| rest.trim_end_matches(']').to_string())
        .unwrap_or_default()
}

/// The first line of a paste, cut to a card's width.
fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let cut: String = line.trim().chars().take(48).collect();
    if line.trim().chars().count() > 48 {
        format!("{cut}…")
    } else {
        cut
    }
}

/// How big an attached image is, for its label: `412 KB`.
pub fn size_words(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

#[cfg(test)]
mod tests;
