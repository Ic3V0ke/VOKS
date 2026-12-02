use crate::profile::Library;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use tauri::http::{header, Method, Request, Response, StatusCode};
use uuid::Uuid;

const CHUNK: u64 = 2 * 1024 * 1024;

pub fn serve(library: &Library, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let response = |status| {
        Response::builder()
            .status(status)
            .header(header::CACHE_CONTROL, "no-store")
            .body(Vec::new())
            .unwrap()
    };
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return response(StatusCode::METHOD_NOT_ALLOWED);
    }
    let Some((kind, id)) = request.uri().path().trim_start_matches('/').split_once('/') else {
        return response(StatusCode::NOT_FOUND);
    };
    let Ok(id) = Uuid::parse_str(id) else {
        return response(StatusCode::NOT_FOUND);
    };
    let (path, media) = match kind {
        "avatar" => (library.avatar(id), "image/png"),
        "recording" => {
            let media = match library.recording(id).map(|item| item.format.extension()) {
                Some("flac") => "audio/flac",
                _ => "audio/wav",
            };
            (library.recording_path(id), media)
        }
        _ => return response(StatusCode::NOT_FOUND),
    };
    let Some(mut file) = path.and_then(|path| File::open(path).ok()) else {
        return response(StatusCode::NOT_FOUND);
    };
    let Ok(meta) = file.metadata() else {
        return response(StatusCode::NOT_FOUND);
    };
    let size = meta.len();
    if size == 0 {
        return response(StatusCode::NOT_FOUND);
    }
    let mut builder = Response::builder()
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, media);
    if request.method() == Method::HEAD {
        return builder
            .header(header::CONTENT_LENGTH, size)
            .body(Vec::new())
            .unwrap();
    }
    let requested = request.headers().get(header::RANGE);
    let range = match requested {
        Some(value) => value.to_str().ok().and_then(|value| slice(value, size)),
        None => Some((0, size - 1)),
    };
    let Some((start, end)) = range else {
        return builder
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{size}"))
            .body(Vec::new())
            .unwrap();
    };
    let end = end.min(start + CHUNK - 1);
    let mut buffer = vec![0; (end - start + 1) as usize];
    if file
        .seek(SeekFrom::Start(start))
        .and_then(|_| file.read_exact(&mut buffer))
        .is_err()
    {
        return response(StatusCode::NOT_FOUND);
    }
    if requested.is_some() || end + 1 < size {
        builder = builder
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
    }
    builder
        .header(header::CONTENT_LENGTH, buffer.len())
        .body(buffer)
        .unwrap()
}

fn slice(value: &str, size: u64) -> Option<(u64, u64)> {
    let (from, through) = value.strip_prefix("bytes=")?.split_once('-')?;
    if from.is_empty() {
        let length: u64 = through.parse().ok()?;
        return (length > 0).then(|| (size.saturating_sub(length), size - 1));
    }
    let start: u64 = from.parse().ok()?;
    let end = if through.is_empty() {
        size - 1
    } else {
        through.parse::<u64>().ok()?.min(size - 1)
    };
    (start <= end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_ranges_are_bounded_by_file_size() {
        assert_eq!(slice("bytes=10-", 90), Some((10, 89)));
        assert_eq!(slice("bytes=-5", 90), Some((85, 89)));
        assert_eq!(slice("bytes=30-120", 90), Some((30, 89)));
        assert_eq!(slice("bytes=90-", 90), None);
        assert_eq!(slice("bytes=2-5,8-10", 90), None);
    }
}
