use flate2::read::ZlibDecoder;
use std::io::Read;

pub const ITEM_ID_ZENY: u64 = 100;
pub const ITEM_ID_BIG_CAT_COIN: u64 = 151;

/// Max single-mail Zeny amount (kept safely under i32::MAX for C++ `atoi` in SessionServer).
pub const MAX_ZENY_PER_ADD: u64 = 1_000_000_000;
/// Max single-mail Big Cat Coin amount.
pub const MAX_BCC_PER_ADD: u64 = 100_000_000;
/// Max safe total Big Cat Coin (stored as uint32 `lottery_coin` in `BlobUser`).
pub const MAX_BCC_TOTAL: u64 = 2_000_000_000;

/// Extracts `BlobData.user.lottery_coin` (Big Cat Coin) from `ro_xd_r2.charbase.data`.
/// `charbase.data` is a zlib-compressed serialized `Cmd::BlobData` protobuf where:
/// - `BlobData` field 2 (`user`, length-delimited) is `BlobUser`
/// - `BlobUser` field 28 (`lottery_coin`, varint uint32) is Big Cat Coin balance.
pub fn extract_lottery_coin(compressed_blob: &[u8]) -> u64 {
    if compressed_blob.is_empty() {
        return 0;
    }

    let mut decompressed = Vec::new();
    let mut decoder = ZlibDecoder::new(compressed_blob);
    let raw: &[u8] = match decoder.read_to_end(&mut decompressed) {
        Ok(n) if n > 0 => &decompressed,
        _ => compressed_blob,
    };

    parse_blob_data_lottery_coin(raw)
}

fn parse_blob_data_lottery_coin(blob_data: &[u8]) -> u64 {
    let mut offset = 0usize;
    let mut coin = 0u64;

    while offset < blob_data.len() {
        let Some(key) = decode_varint(blob_data, &mut offset) else {
            break;
        };
        let tag = key >> 3;
        let wire = key & 0x07;

        if tag == 2 && wire == 2 {
            let Some(slice) = read_length_delimited(blob_data, &mut offset) else {
                break;
            };
            if let Some(found) = parse_blob_user_lottery_coin(slice) {
                coin = found;
            }
        } else if !skip_field(blob_data, &mut offset, wire) {
            break;
        }
    }

    coin
}

fn parse_blob_user_lottery_coin(blob_user: &[u8]) -> Option<u64> {
    let mut offset = 0usize;
    let mut coin: Option<u64> = None;

    while offset < blob_user.len() {
        let Some(key) = decode_varint(blob_user, &mut offset) else {
            break;
        };
        let tag = key >> 3;
        let wire = key & 0x07;

        if tag == 28 && wire == 0 {
            let Some(val) = decode_varint(blob_user, &mut offset) else {
                break;
            };
            coin = Some(val);
        } else if !skip_field(blob_user, &mut offset, wire) {
            break;
        }
    }

    coin
}

/// Extracts pending (unclaimed) `(zeny, big_cat_coin)` totals from a `ro_xd_r2.mail.attach` blob.
/// `mail.attach` is an uncompressed `Cmd::BlobAttach` protobuf:
/// - `BlobAttach` field 1 (repeated `MailAttach`)
/// - `MailAttach` field 3 (repeated `ItemInfo`) or field 4 (repeated `ItemData` -> field 1 `ItemInfo base`)
/// - `ItemInfo` field 2 (`uint32 id`), field 3 (`uint32 count`, default 1).
pub fn extract_pending_mail_currency(attach_blob: &[u8]) -> (u64, u64) {
    if attach_blob.is_empty() {
        return (0, 0);
    }

    let mut pending_zeny = 0u64;
    let mut pending_bcc = 0u64;
    let mut offset = 0usize;

    while offset < attach_blob.len() {
        let Some(key) = decode_varint(attach_blob, &mut offset) else {
            break;
        };
        let tag = key >> 3;
        let wire = key & 0x07;

        if tag == 1 && wire == 2 {
            let Some(mail_attach) = read_length_delimited(attach_blob, &mut offset) else {
                break;
            };
            parse_mail_attach(mail_attach, &mut pending_zeny, &mut pending_bcc);
        } else if !skip_field(attach_blob, &mut offset, wire) {
            break;
        }
    }

    (pending_zeny, pending_bcc)
}

fn parse_mail_attach(buf: &[u8], pending_zeny: &mut u64, pending_bcc: &mut u64) {
    let mut offset = 0usize;
    while offset < buf.len() {
        let Some(key) = decode_varint(buf, &mut offset) else {
            break;
        };
        let tag = key >> 3;
        let wire = key & 0x07;

        if tag == 3 && wire == 2 {
            let Some(item_info) = read_length_delimited(buf, &mut offset) else {
                break;
            };
            accumulate_item_info(item_info, pending_zeny, pending_bcc);
        } else if tag == 4 && wire == 2 {
            let Some(item_data) = read_length_delimited(buf, &mut offset) else {
                break;
            };
            parse_item_data_base(item_data, pending_zeny, pending_bcc);
        } else if !skip_field(buf, &mut offset, wire) {
            break;
        }
    }
}

fn parse_item_data_base(buf: &[u8], pending_zeny: &mut u64, pending_bcc: &mut u64) {
    let mut offset = 0usize;
    while offset < buf.len() {
        let Some(key) = decode_varint(buf, &mut offset) else {
            break;
        };
        let tag = key >> 3;
        let wire = key & 0x07;

        if tag == 1 && wire == 2 {
            let Some(base) = read_length_delimited(buf, &mut offset) else {
                break;
            };
            accumulate_item_info(base, pending_zeny, pending_bcc);
        } else if !skip_field(buf, &mut offset, wire) {
            break;
        }
    }
}

fn accumulate_item_info(buf: &[u8], pending_zeny: &mut u64, pending_bcc: &mut u64) {
    let mut offset = 0usize;
    let mut item_id = 0u64;
    let mut count = 1u64;

    while offset < buf.len() {
        let Some(key) = decode_varint(buf, &mut offset) else {
            break;
        };
        let tag = key >> 3;
        let wire = key & 0x07;

        if tag == 2 && wire == 0 {
            let Some(v) = decode_varint(buf, &mut offset) else {
                break;
            };
            item_id = v;
        } else if tag == 3 && wire == 0 {
            let Some(v) = decode_varint(buf, &mut offset) else {
                break;
            };
            count = v;
        } else if !skip_field(buf, &mut offset, wire) {
            break;
        }
    }

    if item_id == ITEM_ID_ZENY {
        *pending_zeny = pending_zeny.saturating_add(count);
    } else if item_id == ITEM_ID_BIG_CAT_COIN {
        *pending_bcc = pending_bcc.saturating_add(count);
    }
}

fn decode_varint(buf: &[u8], offset: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while *offset < buf.len() && shift < 64 {
        let b = buf[*offset];
        *offset += 1;
        result |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}

fn read_length_delimited<'a>(buf: &'a [u8], offset: &mut usize) -> Option<&'a [u8]> {
    let len = decode_varint(buf, offset)? as usize;
    let end = offset.checked_add(len)?;
    if end > buf.len() {
        return None;
    }
    let slice = &buf[*offset..end];
    *offset = end;
    Some(slice)
}

fn skip_field(buf: &[u8], offset: &mut usize, wire: u64) -> bool {
    match wire {
        0 => decode_varint(buf, offset).is_some(),
        1 => {
            if let Some(end) = offset.checked_add(8) {
                if end <= buf.len() {
                    *offset = end;
                    return true;
                }
            }
            false
        }
        2 => read_length_delimited(buf, offset).is_some(),
        5 => {
            if let Some(end) = offset.checked_add(4) {
                if end <= buf.len() {
                    *offset = end;
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

pub fn format_i64(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let formatted = insert_commas(&digits);
    if neg {
        format!("-{}", formatted)
    } else {
        formatted
    }
}

pub fn format_u64(n: u64) -> String {
    insert_commas(&n.to_string())
}

fn insert_commas(digits: &str) -> String {
    let bytes = digits.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn enc_varint(out: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            out.push(((v as u8) & 0x7F) | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }

    fn enc_varint_field(out: &mut Vec<u8>, tag: u64, v: u64) {
        enc_varint(out, (tag << 3) | 0);
        enc_varint(out, v);
    }

    fn enc_bytes_field(out: &mut Vec<u8>, tag: u64, data: &[u8]) {
        enc_varint(out, (tag << 3) | 2);
        enc_varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }

    #[test]
    fn test_extract_lottery_coin_zlib_with_floats() {
        let mut blob_user = Vec::new();
        // Field 1: float x (wire type 5, 4 bytes)
        enc_varint(&mut blob_user, (1 << 3) | 5);
        blob_user.extend_from_slice(&1.5f32.to_le_bytes());
        // Field 28: lottery_coin = 12345
        enc_varint_field(&mut blob_user, 28, 12345);

        let mut blob_data = Vec::new();
        enc_varint_field(&mut blob_data, 1, 10); // version
        enc_bytes_field(&mut blob_data, 2, &blob_user); // user

        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&blob_data).unwrap();
        let compressed = encoder.finish().unwrap();

        assert_eq!(extract_lottery_coin(&compressed), 12345);
        assert_eq!(extract_lottery_coin(&[]), 0);
    }

    #[test]
    fn test_extract_pending_mail_currency() {
        let mut item_zeny = Vec::new();
        enc_varint_field(&mut item_zeny, 2, ITEM_ID_ZENY);
        enc_varint_field(&mut item_zeny, 3, 500_000);

        let mut item_bcc = Vec::new();
        enc_varint_field(&mut item_bcc, 2, ITEM_ID_BIG_CAT_COIN);
        enc_varint_field(&mut item_bcc, 3, 250);

        let mut mail_attach = Vec::new();
        enc_bytes_field(&mut mail_attach, 3, &item_zeny);
        enc_bytes_field(&mut mail_attach, 3, &item_bcc);

        let mut blob_attach = Vec::new();
        enc_bytes_field(&mut blob_attach, 1, &mail_attach);

        assert_eq!(extract_pending_mail_currency(&blob_attach), (500_000, 250));
    }

    #[test]
    fn test_format_numbers() {
        assert_eq!(format_u64(0), "0");
        assert_eq!(format_u64(999), "999");
        assert_eq!(format_u64(1000), "1,000");
        assert_eq!(format_i64(12_960_052), "12,960,052");
        assert_eq!(format_i64(-1500), "-1,500");
    }
}
