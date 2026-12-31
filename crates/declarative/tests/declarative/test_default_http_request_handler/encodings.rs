//! Bodies with content encodings.

use std::io::Write as _;

use flate2::Compression;
use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};

pub fn gzip(body: &[u8]) -> Vec<u8> {
    gzip_with(body, Compression::default())
}

pub fn gzip_with(body: &[u8], level: Compression) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), level);
    encoder.write_all(body).unwrap();
    encoder.finish().unwrap()
}

pub fn zlib(body: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(body).unwrap();
    encoder.finish().unwrap()
}

fn raw_deflate(body: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(body).unwrap();
    encoder.finish().unwrap()
}

/// Encodes a body with each of the encodings: `gzip, deflate`. The word `raw-deflate` has no header.
pub fn encoded(encodings: &str, body: &[u8]) -> Vec<u8> {
    encodings
        .split(", ")
        .fold(body.to_vec(), |body, encoding| match encoding {
            "identity" => body,
            "gzip" => gzip(&body),
            "deflate" => zlib(&body),
            "raw-deflate" => raw_deflate(&body),
            other => panic!("{other}"),
        })
}
