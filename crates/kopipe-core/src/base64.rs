//! Standard Base64 with padding.

use anyhow::{Result, bail, ensure};

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64_TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn b64_val(b: u8) -> Result<u32> {
    match b {
        b'A'..=b'Z' => Ok((b - b'A') as u32),
        b'a'..=b'z' => Ok((b - b'a' + 26) as u32),
        b'0'..=b'9' => Ok((b - b'0' + 52) as u32),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => bail!("Invalid base64 byte"),
    }
}

pub fn decode(input: &str) -> Result<Vec<u8>> {
    let bytes = input.trim().as_bytes();
    ensure!(bytes.len().is_multiple_of(4), "Invalid base64 length");
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let chunks = bytes.as_chunks::<4>().0;
    for (index, chunk) in chunks.iter().enumerate() {
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        let is_last = index + 1 == chunks.len();
        ensure!(!(pad2 && !pad3), "Invalid base64 padding");
        ensure!(is_last || (!pad2 && !pad3), "Invalid base64 padding");
        ensure!(!pad2 || (v1 & 0x0f) == 0, "Invalid base64 padding");
        let v2 = if pad2 { 0 } else { b64_val(chunk[2])? };
        ensure!(!pad3 || (v2 & 0x03) == 0, "Invalid base64 padding");
        let v3 = if pad3 { 0 } else { b64_val(chunk[3])? };
        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((triple >> 16) & 0xff) as u8);
        if !pad2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if !pad3 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_internal_padding_and_nonzero_pad_bits() {
        assert_eq!(decode("Zg==").unwrap(), b"f");
        assert_eq!(decode("Zm8=").unwrap(), b"fo");
        assert!(decode("Zg==Zg==").is_err());
        assert!(decode("Zh==").is_err());
        assert!(decode("Zm9=").is_err());
    }
}
