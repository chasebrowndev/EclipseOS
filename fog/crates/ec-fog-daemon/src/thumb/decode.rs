// SPDX-License-Identifier: AGPL-3.0-only

//! Reading a source image and writing its thumbnail (FOG §Performance model,
//! Thumbnails). Pure-Rust decoders only: PNG, JPEG, GIF, WebP and BMP, the
//! formats `image` is built with here. Nothing else is decodable, so a file
//! of any other type is `Unsupported` by construction.

use std::fs::{File, Metadata, OpenOptions};
use std::io::BufReader;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use ec_fog_proto::ThumbFailure;
use image::{ImageError, ImageReader, Limits, RgbaImage};

/// Largest source file read at all.
pub(crate) const MAX_SOURCE: u64 = 64 << 20;

/// Decoder bounds for every source: the image's largest edge, and the bytes
/// the decoder may allocate for the decoded pixels. A decompression bomb
/// (a small file declaring huge dimensions) fails the header check, before
/// any pixel buffer is allocated.
pub(crate) fn limits() -> Limits {
    let mut l = Limits::default();
    l.max_image_width = Some(16_384);
    l.max_image_height = Some(16_384);
    l.max_alloc = Some(128 << 20);
    l
}

/// Open `path` for reading without ever blocking on it, and refuse anything
/// that is not a regular file once it is open. `O_NONBLOCK` makes opening a
/// FIFO return at once instead of waiting for a writer; the `fstat` check is
/// on the descriptor actually read, so a swap after the caller's `stat`
/// cannot turn the read into a device or FIFO read.
pub(crate) fn open_regular(path: &Path) -> Result<File, ThumbFailure> {
    let (f, m) = open_file(path)?;
    if m.len() > MAX_SOURCE {
        return Err(ThumbFailure::TooLarge);
    }
    Ok(f)
}

/// [`open_regular`] without the size limit, for readers that take only a
/// prefix (Quick Look's text). Still refuses anything but a regular file.
pub(crate) fn open_file(path: &Path) -> Result<(File, Metadata), ThumbFailure> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(io_failure)?;
    let m = f.metadata().map_err(io_failure)?;
    if !m.is_file() {
        return Err(ThumbFailure::NotAFile);
    }
    Ok((f, m))
}

/// Decode `path` and shrink it to fit `edge` x `edge`, keeping its aspect.
pub(crate) fn thumbnail(path: &Path, edge: u32, limits: Limits) -> Result<RgbaImage, ThumbFailure> {
    let file = open_regular(path)?;
    scaled(file, edge, limits).map(|(_, _, img)| img)
}

/// Decode an open regular file and shrink it to fit `edge` x `edge`, keeping
/// its aspect. Returns the original's width and height with the result.
pub(crate) fn scaled(
    file: File,
    edge: u32,
    limits: Limits,
) -> Result<(u32, u32, RgbaImage), ThumbFailure> {
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(io_failure)?;
    reader.limits(limits);
    let img = reader.decode().map_err(decode_failure)?;
    let (w, h) = (img.width(), img.height());
    // Never enlarge: `thumbnail` would scale a small image up to the edge.
    if w <= edge && h <= edge {
        return Ok((w, h, img.to_rgba8()));
    }
    Ok((w, h, img.thumbnail(edge, edge).to_rgba8()))
}

/// Encode `img` as an RGBA PNG carrying `texts` as `tEXt` chunks (the
/// spec's `Thumb::URI`, `Thumb::MTime`, …).
pub(crate) fn encode_png(
    img: &RgbaImage,
    texts: &[(&str, String)],
) -> Result<Vec<u8>, ThumbFailure> {
    let io = || ThumbFailure::Io { errno: libc::EIO };
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width(), img.height());
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        for (k, v) in texts {
            enc.add_text_chunk((*k).to_string(), v.clone())
                .map_err(|_| io())?;
        }
        let mut w = enc.write_header().map_err(|_| io())?;
        w.write_image_data(img.as_raw()).map_err(|_| io())?;
        w.finish().map_err(|_| io())?;
    }
    Ok(out)
}

fn io_failure(e: std::io::Error) -> ThumbFailure {
    ThumbFailure::Io {
        errno: e.raw_os_error().unwrap_or(libc::EIO),
    }
}

fn decode_failure(e: ImageError) -> ThumbFailure {
    match e {
        ImageError::Limits(_) => ThumbFailure::TooLarge,
        ImageError::Unsupported(_) => ThumbFailure::Unsupported,
        ImageError::IoError(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => io_failure(e),
        _ => ThumbFailure::Corrupt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn solid(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([200, 100, 50, 255]))
    }

    #[test]
    fn png_round_trip_keeps_text_and_shrinks() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("big.png");
        let bytes = encode_png(&solid(300, 150), &[("Thumb::URI", "file:///x".into())]).unwrap();
        std::fs::write(&src, &bytes).unwrap();
        let out = thumbnail(&src, 128, limits()).unwrap();
        assert_eq!((out.width(), out.height()), (128, 64));
        // The text survives in the file it was encoded to.
        let chunks = crate::thumb::store::text_chunks(&src).unwrap();
        assert_eq!(chunks[0].0, b"Thumb::URI");
        assert_eq!(chunks[0].1, b"file:///x");
    }

    #[test]
    fn each_supported_format_decodes() {
        let d = tempfile::tempdir().unwrap();
        let img = image::DynamicImage::ImageRgba8(solid(40, 40));
        let cases = [
            ("a.jpg", image::ImageFormat::Jpeg),
            ("b.gif", image::ImageFormat::Gif),
            ("c.webp", image::ImageFormat::WebP),
            ("d.bmp", image::ImageFormat::Bmp),
        ];
        for (name, fmt) in cases {
            let p = d.path().join(name);
            let mut f = std::fs::File::create(&p).unwrap();
            // JPEG has no alpha; GIF/WebP/BMP writers take RGBA or convert.
            let dynimg = if fmt == image::ImageFormat::Jpeg {
                image::DynamicImage::ImageRgb8(img.to_rgb8())
            } else {
                img.clone()
            };
            dynimg.write_to(&mut f, fmt).unwrap();
            drop(f);
            let out = thumbnail(&p, 128, limits()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!((out.width(), out.height()), (40, 40), "{name}");
        }
    }

    #[test]
    fn oversized_dimensions_are_refused_before_decoding() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("wide.png");
        std::fs::write(&src, encode_png(&solid(64, 64), &[]).unwrap()).unwrap();
        let mut small = limits();
        small.max_image_width = Some(32);
        assert_eq!(
            thumbnail(&src, 128, small).unwrap_err(),
            ThumbFailure::TooLarge
        );
    }

    #[test]
    fn allocation_limit_refuses_large_decodes() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("pix.png");
        std::fs::write(&src, encode_png(&solid(256, 256), &[]).unwrap()).unwrap();
        let mut tight = limits();
        tight.max_alloc = Some(1024);
        assert_eq!(
            thumbnail(&src, 128, tight).unwrap_err(),
            ThumbFailure::TooLarge
        );
    }

    #[test]
    fn garbage_is_corrupt_or_unsupported() {
        let d = tempfile::tempdir().unwrap();
        let bad = d.path().join("bad.png");
        // The PNG signature, then nothing: a truncated file.
        std::fs::write(&bad, [137u8, 80, 78, 71, 13, 10, 26, 10, 0, 0]).unwrap();
        assert_eq!(
            thumbnail(&bad, 128, limits()).unwrap_err(),
            ThumbFailure::Corrupt
        );
        let txt = d.path().join("note.txt");
        std::fs::write(&txt, b"hello, not an image").unwrap();
        assert_eq!(
            thumbnail(&txt, 128, limits()).unwrap_err(),
            ThumbFailure::Unsupported
        );
    }

    #[test]
    fn directories_and_fifos_are_never_opened_for_read() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            thumbnail(d.path(), 128, limits()).unwrap_err(),
            ThumbFailure::NotAFile
        );
        let fifo = d.path().join("pipe");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        // Must return at once: with no writer, a blocking open would hang.
        assert_eq!(open_regular(&fifo).unwrap_err(), ThumbFailure::NotAFile);
    }

    #[test]
    fn missing_file_is_an_io_error() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            thumbnail(&d.path().join("none.png"), 128, limits()).unwrap_err(),
            ThumbFailure::Io {
                errno: libc::ENOENT
            }
        );
    }
}
