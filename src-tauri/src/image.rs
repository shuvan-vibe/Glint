use crate::encoding::{decode_bytes, detect_encoding};
use crate::error::ViewerError;
use crate::fs_readonly::open_readonly;
use serde::Serialize;
use std::io::Read;
use std::path::Path;

const MAX_RASTER_BYTES: u64 = 250 * 1024 * 1024; // 250 MB
const MAX_SVG_BYTES: u64 = 25 * 1024 * 1024; // 25 MB

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageMeta {
    pub file_size: u64,
    pub mime_type: String,
    pub is_svg: bool,
    pub stream_token: Option<String>,
    pub svg_text: Option<String>,
}

pub fn mime_for_image_ext(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

pub fn open_image(path: &Path, stream_token: String) -> Result<ImageMeta, ViewerError> {
    let mut file = open_readonly(path)?;
    let file_size = file
        .metadata()
        .map_err(|e| ViewerError::from_io(path, &e))?
        .len();

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if file_size == 0 {
        return Err(ViewerError::corrupt(path, "This image file is empty."));
    }

    if ext == "svg" {
        if file_size > MAX_SVG_BYTES {
            return Err(ViewerError::too_large(
                path,
                MAX_SVG_BYTES / (1024 * 1024),
                "SVG files larger than 25 MB cannot be sanitized in memory.",
            ));
        }
        let mut bytes = Vec::with_capacity(file_size as usize);
        file.read_to_end(&mut bytes)
            .map_err(|e| ViewerError::from_io(path, &e))?;
        let (enc, bom) = detect_encoding(&bytes[..bytes.len().min(4096)]);
        let svg_text = decode_bytes(&bytes[bom..], enc);
        if !svg_text.to_ascii_lowercase().contains("<svg") {
            return Err(ViewerError::corrupt(
                path,
                "This file does not appear to contain a valid <svg> root element.",
            ));
        }

        return Ok(ImageMeta {
            file_size,
            mime_type: "image/svg+xml".into(),
            is_svg: true,
            stream_token: None,
            svg_text: Some(svg_text),
        });
    }

    if file_size > MAX_RASTER_BYTES {
        return Err(ViewerError::too_large(
            path,
            MAX_RASTER_BYTES / (1024 * 1024),
            "Images larger than 250 MB exceed the safe display limit.",
        ));
    }

    let mut header = [0u8; 16];
    let n = file
        .read(&mut header)
        .map_err(|e| ViewerError::from_io(path, &e))?;
    let h = &header[..n];

    let valid_magic = match ext.as_str() {
        "png" => h.len() >= 8 && &h[..8] == b"\x89PNG\r\n\x1a\n",
        "jpg" | "jpeg" => h.len() >= 3 && h[0] == 0xFF && h[1] == 0xD8 && h[2] == 0xFF,
        "gif" => h.len() >= 6 && (&h[..6] == b"GIF87a" || &h[..6] == b"GIF89a"),
        "webp" => h.len() >= 12 && &h[..4] == b"RIFF" && &h[8..12] == b"WEBP",
        "bmp" => h.len() >= 2 && &h[..2] == b"BM",
        "ico" => {
            h.len() >= 4
                && h[0] == 0
                && h[1] == 0
                && (h[2] == 1 || h[2] == 2)
                && h[3] == 0
        }
        _ => true,
    };

    if !valid_magic {
        return Err(ViewerError::corrupt(
            path,
            format!(
                "Invalid {} image signature. The file may be corrupted or have the wrong extension.",
                ext.to_ascii_uppercase()
            ),
        ));
    }

    Ok(ImageMeta {
        file_size,
        mime_type: mime_for_image_ext(&ext).into(),
        is_svg: false,
        stream_token: Some(stream_token),
        svg_text: None,
    })
}
