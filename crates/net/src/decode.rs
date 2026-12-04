//! Undoing `Content-Encoding`: gzip, deflate (zlib-wrapped or raw) and brotli.

use async_compression::tokio::bufread::{BrotliDecoder, DeflateDecoder, GzipDecoder, ZlibDecoder};
use streamchat_core::net::NetError;
use tokio::io::{AsyncRead, AsyncReadExt};

/// Decodes `body` as described by a `Content-Encoding` value (codings are undone in reverse
/// order). An unknown coding leaves the body as it is at that point. The result is limited to
/// `max` bytes ([`NetError::TooLarge`] beyond).
pub(crate) async fn decode_body(mut body: Vec<u8>, encoding: &str, max: usize) -> Result<Vec<u8>, NetError> {
    for coding in encoding.split(',').map(|c| c.trim().to_ascii_lowercase()).rev() {
        if body.is_empty() {
            break;
        }
        body = match coding.as_str() {
            "" | "identity" => continue,
            "gzip" | "x-gzip" => {
                // a gzip file may hold several members one after another; all of them are the body
                let mut decoder = GzipDecoder::new(&body[..]);
                decoder.multiple_members(true);
                read_limited(decoder, max).await?
            }
            "deflate" if is_zlib(&body) => read_limited(ZlibDecoder::new(&body[..]), max).await?,
            "deflate" => read_limited(DeflateDecoder::new(&body[..]), max).await?,
            "br" => read_limited(BrotliDecoder::new(&body[..]), max).await?,
            _ => break,
        };
    }
    if body.len() > max {
        return Err(NetError::TooLarge);
    }
    Ok(body)
}

/// HTTP "deflate" is meant to be zlib-wrapped, but some servers send raw deflate.
fn is_zlib(data: &[u8]) -> bool {
    match data {
        [cmf, flg, ..] => cmf & 0x0f == 8 && (u16::from(*cmf) << 8 | u16::from(*flg)) % 31 == 0,
        _ => false,
    }
}

async fn read_limited(reader: impl AsyncRead + Unpin, max: usize) -> Result<Vec<u8>, NetError> {
    let mut out = Vec::new();
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    reader
        .take(limit)
        .read_to_end(&mut out)
        .await
        .map_err(|e| NetError::Protocol(format!("bad compressed body: {e}")))?;
    if out.len() > max {
        return Err(NetError::TooLarge);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use async_compression::tokio::bufread::{BrotliEncoder, DeflateEncoder, GzipEncoder, ZlibEncoder};

    use super::*;

    async fn all(reader: impl AsyncRead + Unpin) -> Vec<u8> {
        let mut out = Vec::new();
        let mut reader = reader;
        reader.read_to_end(&mut out).await.unwrap();
        out
    }

    #[tokio::test]
    async fn decodes_every_coding() {
        let text = "привет, мир! ".repeat(500).into_bytes();
        let gz = all(GzipEncoder::new(&text[..])).await;
        let br = all(BrotliEncoder::new(&text[..])).await;
        let zlib = all(ZlibEncoder::new(&text[..])).await;
        let raw = all(DeflateEncoder::new(&text[..])).await;
        assert_eq!(decode_body(gz.clone(), "gzip", 1 << 20).await.unwrap(), text);
        let two_members = [gz.clone(), all(GzipEncoder::new(&b"tail"[..])).await].concat();
        assert_eq!(decode_body(two_members, "gzip", 1 << 20).await.unwrap(), [&text[..], b"tail"].concat());
        assert_eq!(decode_body(br.clone(), "BR", 1 << 20).await.unwrap(), text);
        assert_eq!(decode_body(zlib, "deflate", 1 << 20).await.unwrap(), text);
        assert_eq!(decode_body(raw, "deflate", 1 << 20).await.unwrap(), text);
        let both = all(BrotliEncoder::new(&gz[..])).await;
        assert_eq!(decode_body(both, "gzip, br", 1 << 20).await.unwrap(), text);
        assert_eq!(decode_body(text.clone(), "identity", 1 << 20).await.unwrap(), text);
        assert_eq!(decode_body(gz.clone(), "zstd", 1 << 20).await.unwrap(), gz, "unknown codings are left alone");
        assert_eq!(decode_body(Vec::new(), "gzip", 10).await.unwrap(), b"");
        assert_eq!(decode_body(gz, "gzip", 100).await, Err(NetError::TooLarge));
        assert_eq!(decode_body(br, "br", text.len()).await.unwrap().len(), text.len());
        assert!(matches!(decode_body(b"not gzip".to_vec(), "gzip", 100).await, Err(NetError::Protocol(_))));
    }
}
