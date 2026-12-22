use anyhow::{bail, Result};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::{Read, Write};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const PACKET_FLAG_COMPRESS: u8 = 1;
pub const MIN_COMPRESS_SIZE: usize = 48;
pub const MAX_FRAME_LEN: usize = 65532;

// Top-level Command IDs (from server/Proto/xCmd.proto)
pub const CMD_RECORD_USER_TRADE: u8 = 57;
pub const CMD_TRADE: u8 = 201;
pub const CMD_SOCIAL: u8 = 208;
pub const CMD_REG: u8 = 253;
pub const CMD_SYSTEM: u8 = 255;

// SystemParam (from server/Proto/SystemCmd.proto)
pub const SYS_REGIST_REGION: u8 = 6;

// SocialParam (from server/Proto/SocialCmd.proto)
pub const SOCIAL_ONLINE_STATUS: u8 = 5;

// RecordServerTradeParam (server/Proto/SceneTrade.proto)
pub const TRADE_SESSION_TO_ME: u8 = 1;
pub const TRADE_REDUCE_MONEY: u8 = 3;
pub const TRADE_ADD_ITEM: u8 = 4;
pub const TRADE_ADD_MONEY: u8 = 5;
pub const TRADE_REDUCE_ITEM: u8 = 6;
pub const TRADE_SESSION_FORWARD_USERCMD: u8 = 7;
pub const TRADE_SESSION_FORWARD_SCENECMD: u8 = 8;
pub const TRADE_PRICE_QUERY: u8 = 22;

// RecordUserTradeParam (server/Proto/RecordTrade.proto)
pub const USER_BRIEF_PENDING_LIST: u8 = 1;
pub const USER_DETAIL_PENDING_LIST: u8 = 3;
pub const USER_ITEM_SELL_INFO: u8 = 4;
pub const USER_MY_PENDING_LIST: u8 = 7;
pub const USER_MY_TRADE_LOG_LIST: u8 = 9;
pub const USER_REQ_SERVER_PRICE: u8 = 14;
pub const USER_BUY_ITEM: u8 = 15;
pub const USER_SELL_ITEM: u8 = 20;
pub const USER_CANCEL_PENDING: u8 = 22;
pub const USER_PANEL: u8 = 24;
pub const USER_HOT_ITEMID: u8 = 26;
pub const USER_NTF_CAN_TAKE_COUNT: u8 = 30;
pub const USER_QUERY_ITEM_COUNT: u8 = 37;

#[derive(Debug, Clone)]
pub struct Packet {
    pub cmd: u8,
    pub param: u8,
    pub proto: Vec<u8>,
}

/// Reads a single xServer TCP frame: `[flags: u8][len: u16 LE][body: len bytes]`.
pub async fn read_packet<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Option<Packet>> {
    let mut hdr = [0u8; 3];
    match reader.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }

    let flags = hdr[0];
    let len = u16::from_le_bytes([hdr[1], hdr[2]]) as usize;
    if len == 0 {
        return Ok(None);
    }

    let mut raw = vec![0u8; len];
    reader.read_exact(&mut raw).await?;

    let body = if (flags & PACKET_FLAG_COMPRESS) != 0 {
        let mut decoder = ZlibDecoder::new(&raw[..]);
        let mut decompressed = Vec::with_capacity(len * 2);
        decoder.read_to_end(&mut decompressed)?;
        decompressed
    } else {
        raw
    };

    if body.len() < 2 {
        bail!("Packet body shorter than 2 bytes");
    }

    Ok(Some(Packet {
        cmd: body[0],
        param: body[1],
        proto: body[2..].to_vec(),
    }))
}

/// Encodes and writes an xServer TCP frame (`[flags: u8][len: u16 LE][body]`).
pub fn encode_frame(cmd: u8, param: u8, proto: &[u8]) -> Result<Vec<u8>> {
    let mut body = Vec::with_capacity(2 + proto.len());
    body.push(cmd);
    body.push(param);
    body.extend_from_slice(proto);

    let (flags, final_body) = if body.len() >= MIN_COMPRESS_SIZE {
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&body)?;
        let compressed = enc.finish()?;
        if compressed.len() < body.len() {
            (PACKET_FLAG_COMPRESS, compressed)
        } else {
            (0u8, body)
        }
    } else {
        (0u8, body)
    };

    if final_body.len() > MAX_FRAME_LEN {
        bail!("Encoded packet exceeds max frame length ({} > {})", final_body.len(), MAX_FRAME_LEN);
    }

    let len = final_body.len() as u16;
    let mut frame = Vec::with_capacity(3 + final_body.len());
    frame.push(flags);
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&final_body);
    Ok(frame)
}

pub async fn write_packet<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    cmd: u8,
    param: u8,
    proto: &[u8],
) -> Result<()> {
    let frame = encode_frame(cmd, param, proto)?;
    writer.write_all(&frame).await?;
    Ok(())
}

/// Wraps a user-level Trade response (`cmd=57, param=...`) in `SessionToMeRecordTrade` (`cmd=201, param=1`).
pub fn wrap_session_to_me(char_id: u64, user_cmd: u8, user_param: u8, user_proto: &[u8]) -> Vec<u8> {
    let mut inner = Vec::with_capacity(2 + user_proto.len());
    inner.push(user_cmd);
    inner.push(user_param);
    inner.extend_from_slice(user_proto);

    let mut w = PbWriter::new();
    w.varint(1, CMD_TRADE as u64);
    w.varint(2, TRADE_SESSION_TO_ME as u64);
    w.varint(3, char_id);
    w.bytes(4, &inner);
    w.varint(5, inner.len() as u64);
    w.into_bytes()
}

// ============================================================================
// Lightweight Protobuf Wire Reader / Writer (Zero protoc dependency)
// ============================================================================

#[derive(Default)]
pub struct PbWriter {
    buf: Vec<u8>,
}

impl PbWriter {
    pub fn new() -> Self {
        Self { buf: Vec::with_capacity(64) }
    }

    pub fn varint(&mut self, tag: u32, val: u64) {
        self.write_raw_varint(((tag as u64) << 3) | 0);
        self.write_raw_varint(val);
    }

    pub fn bool_field(&mut self, tag: u32, val: bool) {
        self.varint(tag, if val { 1 } else { 0 });
    }

    pub fn bytes(&mut self, tag: u32, data: &[u8]) {
        self.write_raw_varint(((tag as u64) << 3) | 2);
        self.write_raw_varint(data.len() as u64);
        self.buf.extend_from_slice(data);
    }

    pub fn string(&mut self, tag: u32, s: &str) {
        self.bytes(tag, s.as_bytes());
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    fn write_raw_varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push(((v as u8) & 0x7F) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }
}

pub enum PbValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed64(u64),
    Fixed32(u32),
}

pub struct PbReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> PbReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn next_field(&mut self) -> Option<(u32, PbValue<'a>)> {
        if self.pos >= self.buf.len() {
            return None;
        }
        let key = self.read_varint()?;
        let tag = (key >> 3) as u32;
        let wire = (key & 0x07) as u8;
        match wire {
            0 => Some((tag, PbValue::Varint(self.read_varint()?))),
            1 => {
                if self.pos + 8 > self.buf.len() {
                    return None;
                }
                let val = u64::from_le_bytes(self.buf[self.pos..self.pos + 8].try_into().ok()?);
                self.pos += 8;
                Some((tag, PbValue::Fixed64(val)))
            }
            2 => {
                let len = self.read_varint()? as usize;
                if self.pos + len > self.buf.len() {
                    return None;
                }
                let slice = &self.buf[self.pos..self.pos + len];
                self.pos += len;
                Some((tag, PbValue::Bytes(slice)))
            }
            5 => {
                if self.pos + 4 > self.buf.len() {
                    return None;
                }
                let val = u32::from_le_bytes(self.buf[self.pos..self.pos + 4].try_into().ok()?);
                self.pos += 4;
                Some((tag, PbValue::Fixed32(val)))
            }
            _ => None,
        }
    }

    fn read_varint(&mut self) -> Option<u64> {
        let mut res = 0u64;
        let mut shift = 0u32;
        while self.pos < self.buf.len() && shift < 64 {
            let b = self.buf[self.pos];
            self.pos += 1;
            res |= ((b & 0x7F) as u64) << shift;
            if (b & 0x80) == 0 {
                return Some(res);
            }
            shift += 7;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frame_roundtrip_and_compression() {
        let big_payload = vec![0x42u8; 200];
        let encoded = encode_frame(CMD_TRADE, TRADE_SESSION_TO_ME, &big_payload).unwrap();
        assert_eq!(encoded[0], PACKET_FLAG_COMPRESS);

        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let pkt = rt.block_on(async {
            let mut cursor = &encoded[..];
            read_packet(&mut cursor).await.unwrap().unwrap()
        });
        assert_eq!(pkt.cmd, CMD_TRADE);
        assert_eq!(pkt.param, TRADE_SESSION_TO_ME);
        assert_eq!(pkt.proto, big_payload);
    }
}
