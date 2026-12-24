//! Reading pictures: for the model that lets you find them by description,
//! and for the thumbnails that show them in the launcher. macOS reads them
//! with ImageIO (`native/picture.m`), so whatever Preview opens works, HEIC
//! included; other platforms read JPEG, PNG and WebP. Documents and films are
//! shown by their first page or a frame, from Quick Look, on macOS only.

use serde::Serialize;
use std::path::Path;

/// A picture made ready to show or to describe.
pub struct Picture {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    /// The size of the original, the right way up.
    pub width: u32,
    pub height: u32,
}

/// The longer side a picture is given to the model at.
const MODEL_EDGE: u32 = 1024;

/// File types read as pictures here.
#[cfg(target_os = "macos")]
const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "heic", "heif", "avif", "tif", "tiff", "gif",
];
#[cfg(not(target_os = "macos"))]
const EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];

pub fn is_picture(extension: &str) -> bool {
    EXTENSIONS.contains(&extension)
}

/// The picture as the model sees it: upright, on white, 1024 at most.
pub fn for_model(path: &Path) -> Result<Picture, String> {
    read(path, MODEL_EDGE, true)
}

#[cfg(target_os = "macos")]
mod native {
    use std::ffi::{c_char, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    extern "C" {
        fn samlu_picture_is_turned(path: *const c_char) -> bool;
        fn samlu_picture_read(
            path: *const c_char,
            edge: i32,
            opaque: bool,
            bytes: *mut *mut u8,
            length: *mut usize,
            is_png: *mut bool,
            width: *mut i32,
            height: *mut i32,
        ) -> bool;
        fn samlu_document_read(
            path: *const c_char,
            edge: i32,
            bytes: *mut *mut u8,
            length: *mut usize,
            is_png: *mut bool,
        ) -> bool;
        fn samlu_picture_free(bytes: *mut u8);
    }

    fn c_path(path: &Path) -> Option<CString> {
        CString::new(path.as_os_str().as_bytes()).ok()
    }

    pub fn is_turned(path: &Path) -> bool {
        c_path(path).is_some_and(|path| unsafe { samlu_picture_is_turned(path.as_ptr()) })
    }

    pub fn read(path: &Path, edge: u32, opaque: bool) -> Result<super::Picture, String> {
        let path = c_path(path).ok_or("Unreadable path")?;
        let (mut bytes, mut length, mut is_png) = (std::ptr::null_mut(), 0usize, false);
        let (mut width, mut height) = (0i32, 0i32);
        let read = unsafe {
            samlu_picture_read(
                path.as_ptr(),
                edge as i32,
                opaque,
                &mut bytes,
                &mut length,
                &mut is_png,
                &mut width,
                &mut height,
            )
        };
        if !read || bytes.is_null() {
            return Err("Not a picture macOS can read".into());
        }
        Ok(super::Picture {
            bytes: unsafe { take(bytes, length) },
            mime: mime(is_png),
            width: width.max(0) as u32,
            height: height.max(0) as u32,
        })
    }

    /// A document's first page or a film's frame, as Finder shows it. Its
    /// size is the thumbnail's own business, so it is left at 0.
    pub fn document(path: &Path, edge: u32) -> Option<super::Picture> {
        let path = c_path(path)?;
        let (mut bytes, mut length, mut is_png) = (std::ptr::null_mut(), 0usize, false);
        let read = unsafe {
            samlu_document_read(
                path.as_ptr(),
                edge as i32,
                &mut bytes,
                &mut length,
                &mut is_png,
            )
        };
        (read && !bytes.is_null()).then(|| super::Picture {
            bytes: unsafe { take(bytes, length) },
            mime: mime(is_png),
            width: 0,
            height: 0,
        })
    }

    fn mime(is_png: bool) -> &'static str {
        if is_png {
            "image/png"
        } else {
            "image/jpeg"
        }
    }

    /// Copies and frees a buffer the native side made.
    unsafe fn take(bytes: *mut u8, length: usize) -> Vec<u8> {
        let copy = std::slice::from_raw_parts(bytes, length).to_vec();
        samlu_picture_free(bytes);
        copy
    }
}

#[cfg(target_os = "macos")]
use native::{document, is_turned as turned, read};

#[cfg(not(target_os = "macos"))]
fn document(_path: &Path, _edge: u32) -> Option<Picture> {
    None
}

/// Whether the camera was held so that a reader ignoring orientation sees the
/// picture on its side or upside down.
#[cfg(target_os = "macos")]
pub fn is_turned(path: &Path) -> bool {
    turned(path)
}

#[cfg(not(target_os = "macos"))]
fn decoder(path: &Path) -> Result<impl image::ImageDecoder, String> {
    let mut reader = image::ImageReader::open(path)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    reader.into_decoder().map_err(|error| error.to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn is_turned(path: &Path) -> bool {
    use image::ImageDecoder;
    decoder(path)
        .and_then(|mut decoder| decoder.orientation().map_err(|error| error.to_string()))
        .is_ok_and(|orientation| orientation != image::metadata::Orientation::NoTransforms)
}

#[cfg(not(target_os = "macos"))]
fn read(path: &Path, edge: u32, opaque: bool) -> Result<Picture, String> {
    use image::ImageDecoder;
    let mut decoder = decoder(path)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture =
        image::DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    picture.apply_orientation(orientation);
    let (width, height) = (picture.width(), picture.height());
    if width > edge || height > edge {
        picture = picture.thumbnail(edge, edge);
    }
    let clear = picture.color().has_alpha();
    if clear && opaque {
        let mut white = image::RgbaImage::from_pixel(
            picture.width(),
            picture.height(),
            image::Rgba([255, 255, 255, 255]),
        );
        image::imageops::overlay(&mut white, &picture.to_rgba8(), 0, 0);
        picture = image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(white).to_rgb8());
    }
    let png = opaque || clear;
    let mut bytes = std::io::Cursor::new(Vec::new());
    if png {
        picture.write_to(&mut bytes, image::ImageFormat::Png)
    } else {
        picture
            .to_rgb8()
            .write_to(&mut bytes, image::ImageFormat::Jpeg)
    }
    .map_err(|error| error.to_string())?;
    Ok(Picture {
        bytes: bytes.into_inner(),
        mime: if png { "image/png" } else { "image/jpeg" },
        width,
        height,
    })
}

/* ---------------------------------------------------------------- command */

#[derive(Serialize)]
pub struct Preview {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

/// A file kept in the cloud: opening it would download it, so it is shown
/// without its picture.
#[cfg(target_os = "macos")]
fn is_elsewhere(meta: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}
#[cfg(not(target_os = "macos"))]
fn is_elsewhere(_meta: &std::fs::Metadata) -> bool {
    false
}

fn preview(path: &Path, edge: u32) -> Option<Preview> {
    use base64::Engine as _;
    let extension = path.extension()?.to_str()?.to_lowercase();
    let meta = path.metadata().ok()?;
    if !meta.is_file() || is_elsewhere(&meta) {
        return None;
    }
    let picture = if is_picture(&extension) {
        if meta.len() > super::deep_find::MAX_PICTURE_BYTES {
            return None;
        }
        read(path, edge, false).ok()?
    } else {
        document(path, edge)?
    };
    Some(Preview {
        url: format!(
            "data:{};base64,{}",
            picture.mime,
            base64::engine::general_purpose::STANDARD.encode(&picture.bytes)
        ),
        width: picture.width,
        height: picture.height,
    })
}

/// What a found file looks like, small in its row or larger beside the list:
/// the picture itself, a document's first page, a film's frame. A width of 0
/// means it is not a picture, so its size says nothing.
#[tauri::command]
pub async fn launcher_picture(path: String, large: bool) -> Option<Preview> {
    let edge = if large { 560 } else { 96 };
    tauri::async_runtime::spawn_blocking(move || preview(Path::new(&path), edge))
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("samlu-pictures-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> image::RgbImage {
        // Red on the left, blue on the right.
        image::RgbImage::from_fn(300, 200, |x, _| {
            image::Rgb(if x < 150 {
                [220, 20, 20]
            } else {
                [20, 20, 220]
            })
        })
    }

    fn pixels(picture: &Picture) -> image::RgbImage {
        image::load_from_memory(&picture.bytes).unwrap().to_rgb8()
    }

    #[test]
    fn a_wrong_extension_is_still_read() {
        let dir = folder("extension");
        let path = dir.join("photo.jpg");
        sample()
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        let picture = for_model(&path).unwrap();
        assert_eq!((picture.width, picture.height), (300, 200));
        assert_eq!(pixels(&picture).dimensions(), (300, 200));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn transparency_reaches_the_model_as_white() {
        let dir = folder("clear");
        let path = dir.join("logo.png");
        image::RgbaImage::from_pixel(40, 40, image::Rgba([0, 0, 0, 0]))
            .save(&path)
            .unwrap();
        assert_eq!(
            pixels(&for_model(&path).unwrap()).get_pixel(20, 20).0,
            [255, 255, 255]
        );
        assert!(preview(&path, 96)
            .unwrap()
            .url
            .starts_with("data:image/png"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn previews_are_small() {
        let dir = folder("preview");
        let path = dir.join("photo.png");
        sample().save(&path).unwrap();
        let shown = preview(&path, 96).unwrap();
        assert_eq!((shown.width, shown.height), (300, 200));
        assert!(shown.url.starts_with("data:image/jpeg;base64,"));
        assert!(shown.url.len() < 8000);
        let broken = dir.join("broken.png");
        std::fs::write(&broken, "not a picture either").unwrap();
        assert!(preview(&broken, 96).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A document shows its page; what has no page keeps Samlu's icon.
    #[cfg(target_os = "macos")]
    #[test]
    fn documents_show_their_first_page() {
        let dir = folder("documents");
        let text = dir.join("notes.txt");
        std::fs::write(&text, "The lake at sunrise.\n".repeat(40)).unwrap();
        let shown = preview(&text, 96).unwrap();
        assert_eq!((shown.width, shown.height), (0, 0));
        assert!(shown.url.starts_with("data:image/"));
        let unknown = dir.join("data.samlu-unknown");
        std::fs::write(&unknown, [0u8, 1, 2, 3]).unwrap();
        assert!(preview(&unknown, 96).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Every type macOS reads, made with its own `sips`.
    #[cfg(target_os = "macos")]
    #[test]
    fn reads_what_the_mac_reads() {
        let dir = folder("types");
        let source = dir.join("source.png");
        sample().save(&source).unwrap();
        for (format, extension) in [("heic", "heic"), ("tiff", "tiff"), ("gif", "gif")] {
            let path = dir.join(format!("copy.{extension}"));
            let made = std::process::Command::new("/usr/bin/sips")
                .args(["-s", "format", format])
                .arg(&source)
                .arg("--out")
                .arg(&path)
                .output()
                .unwrap();
            assert!(made.status.success(), "sips made no {format}");
            let picture = for_model(&path).unwrap_or_else(|error| panic!("{format}: {error}"));
            let pixels = pixels(&picture);
            assert!(pixels.get_pixel(30, 100).0[0] > 150, "{format} left is red");
            assert!(
                pixels.get_pixel(270, 100).0[2] > 150,
                "{format} right is blue"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A photo taken with the camera on its side comes out upright.
    #[test]
    fn a_turned_photo_is_put_upright() {
        let dir = folder("turned");
        let plain = dir.join("plain.jpg");
        sample().save(&plain).unwrap();
        assert!(!is_turned(&plain));
        // The same JPEG with an EXIF block saying "turn a quarter right" (6).
        let jpeg = std::fs::read(&plain).unwrap();
        let mut exif =
            b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
        let mut turned = jpeg[..2].to_vec();
        turned.extend([0xff, 0xe1]);
        turned.extend(((exif.len() + 2) as u16).to_be_bytes());
        turned.append(&mut exif);
        turned.extend(&jpeg[2..]);
        let path = dir.join("turned.jpg");
        std::fs::write(&path, turned).unwrap();
        assert!(is_turned(&path));
        let picture = for_model(&path).unwrap();
        assert_eq!((picture.width, picture.height), (200, 300));
        let pixels = pixels(&picture);
        assert!(pixels.get_pixel(100, 30).0[0] > 150, "red is on top");
        assert!(pixels.get_pixel(100, 270).0[2] > 150, "blue is below");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
