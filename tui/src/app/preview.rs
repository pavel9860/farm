//! Image previews for quick view: decoding with hard limits and encoding
//! for the terminal on a worker thread.

use crate::quadrants::{self, Quadrants};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use ratatui::layout::Size;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::{FilterType, Resize};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

/// Largest image file decoded.
pub const MAX_FILE_BYTES: u64 = 128 << 20;
/// Widest or tallest image decoded.
pub const MAX_DIMENSION: u32 = 16_384;
/// Most pixels decoded (width × height).
pub const MAX_PIXELS: u64 = 32 << 20;
/// Most memory a decoder may allocate.
pub const MAX_ALLOC: u64 = 512 << 20;
/// Decoded images larger than this on either side are scaled down before
/// they are kept.
pub const MAX_KEPT: u32 = 2048;

/// File extensions quick view shows as images (lower case).
pub const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "jpe", "gif", "webp", "bmp"];

/// Whether `path` names an image by its extension.
pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// What is known about an image once it is decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    /// Width in pixels, before any scaling down.
    pub width: u32,
    /// Height in pixels, before any scaling down.
    pub height: u32,
    /// Format name (`PNG`, `JPEG`, …).
    pub format: &'static str,
}

fn format_name(f: ImageFormat) -> Option<&'static str> {
    Some(match f {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WebP",
        ImageFormat::Bmp => "BMP",
        _ => return None,
    })
}

fn reader(path: &Path) -> Result<(ImageReader<BufReader<File>>, &'static str), String> {
    let reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|e| e.to_string())?;
    let name = reader
        .format()
        .and_then(format_name)
        .ok_or_else(|| "not a PNG, JPEG, GIF, WebP or BMP image".to_owned())?;
    Ok((reader, name))
}

/// Decodes the image at `path` (the first frame of an animation), refusing
/// files over [`MAX_FILE_BYTES`], images over [`MAX_DIMENSION`] on a side
/// or [`MAX_PIXELS`] in all, and decoders that want more than
/// [`MAX_ALLOC`]; the size is checked from the header before any pixel is
/// decoded. The result is scaled down to at most [`MAX_KEPT`] a side.
pub fn decode_limited(path: &Path) -> Result<(DynamicImage, ImageInfo), String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE_BYTES {
        return Err(format!(
            "image file larger than {} MiB",
            MAX_FILE_BYTES >> 20
        ));
    }
    let (probe, format) = reader(path)?;
    let (width, height) = probe.into_dimensions().map_err(|e| e.to_string())?;
    if width == 0 || height == 0 {
        return Err("empty image".into());
    }
    if width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(format!("image too large to preview ({width}×{height})"));
    }
    let (mut reader, _) = reader(path)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| e.to_string())?;
    let image = if image.width() > MAX_KEPT || image.height() > MAX_KEPT {
        image.thumbnail(MAX_KEPT, MAX_KEPT)
    } else {
        image
    };
    Ok((
        image,
        ImageInfo {
            width,
            height,
            format,
        },
    ))
}

/// Where an image preview stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageState {
    /// Being decoded.
    Decoding,
    /// Decoded.
    Ready(ImageInfo),
    /// Could not be shown.
    Failed(String),
}

/// An image ready to draw: through a graphics protocol, or as quadrant
/// blocks when the terminal has none.
pub enum Drawing {
    /// Drawn by the terminal itself (kitty, iTerm2, sixel).
    Protocol(Protocol),
    /// Drawn as characters.
    Blocks(Quadrants),
}

enum Reply {
    Decoded(ImageInfo),
    Encoded(Size, Box<Drawing>),
    Failed(String),
}

/// One image in quick view: decoded once on a worker thread, encoded there
/// again for every new area size. Dropping it stops the worker once the
/// decode in progress ends.
pub struct ImagePreview {
    requests: Sender<Size>,
    replies: Receiver<Reply>,
    state: ImageState,
    encoded: Option<(Size, Box<Drawing>)>,
    asked: Option<Size>,
    protocol: ProtocolType,
}

impl ImagePreview {
    /// Starts decoding `path` for drawing with `picker`.
    pub fn start(path: PathBuf, picker: Picker) -> ImagePreview {
        let (requests, req_rx) = mpsc::channel::<Size>();
        let (tx, replies) = mpsc::channel();
        let protocol = picker.protocol_type();
        let spawned = std::thread::Builder::new()
            .name("farm-image".into())
            .spawn(move || work(&path, &picker, &req_rx, &tx));
        let state = match spawned {
            Ok(_) => ImageState::Decoding,
            Err(err) => ImageState::Failed(err.to_string()),
        };
        ImagePreview {
            requests,
            replies,
            state,
            encoded: None,
            asked: None,
            protocol,
        }
    }

    /// Where the preview stands.
    pub fn state(&self) -> &ImageState {
        &self.state
    }

    /// The protocol images are drawn with.
    pub fn protocol_type(&self) -> ProtocolType {
        self.protocol
    }

    /// The image encoded for an area of `size`, if it is ready; otherwise
    /// asks the worker for it.
    pub fn for_size(&mut self, size: Size) -> Option<&Drawing> {
        if !matches!(self.state, ImageState::Ready(_)) {
            return None;
        }
        if self.encoded.as_ref().is_some_and(|(s, _)| *s == size) {
            return self.encoded.as_ref().map(|(_, p)| p.as_ref());
        }
        if self.asked != Some(size) {
            self.asked = Some(size);
            if self.requests.send(size).is_err() {
                self.state = ImageState::Failed("image worker stopped".into());
            }
        }
        None
    }

    /// Takes what the worker sent. Returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.replies.try_recv() {
                Ok(Reply::Decoded(info)) => self.state = ImageState::Ready(info),
                Ok(Reply::Encoded(size, p)) => self.encoded = Some((size, p)),
                Ok(Reply::Failed(err)) => self.state = ImageState::Failed(err),
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => {
                    if self.state == ImageState::Decoding {
                        self.state = ImageState::Failed("image worker stopped".into());
                        changed = true;
                    }
                    return changed;
                }
            }
            changed = true;
        }
    }
}

fn work(path: &Path, picker: &Picker, requests: &Receiver<Size>, replies: &Sender<Reply>) {
    let image = match decode_limited(path) {
        Ok((image, info)) => {
            if replies.send(Reply::Decoded(info)).is_err() {
                return;
            }
            image
        }
        Err(err) => {
            let _ = replies.send(Reply::Failed(err));
            return;
        }
    };
    while let Ok(mut size) = requests.recv() {
        while let Ok(newer) = requests.try_recv() {
            size = newer;
        }
        let drawing = if picker.protocol_type() == ProtocolType::Halfblocks {
            let font = picker.font_size();
            let fitted = quadrants::fit(
                image.width(),
                image.height(),
                size,
                (font.width, font.height),
            );
            Ok(Drawing::Blocks(Quadrants::new(&image, fitted)))
        } else {
            picker
                .new_protocol(
                    image.clone(),
                    size,
                    Resize::Scale(Some(FilterType::Triangle)),
                )
                .map(Drawing::Protocol)
        };
        let reply = match drawing {
            Ok(d) => Reply::Encoded(size, Box::new(d)),
            Err(err) => Reply::Failed(err.to_string()),
        };
        if replies.send(reply).is_err() {
            return;
        }
    }
}
