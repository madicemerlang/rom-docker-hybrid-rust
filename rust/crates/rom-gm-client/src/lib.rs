use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const GMTOOLS_PROTOCMD: u8 = 203; // 0xCB
const EXEC_GM_CMD: u8 = 1;
const PAY_KEY: &str = "r0!@#$%^&";

/// Action IDs matching `server/SessionServer/GMCommandManager.cpp` and `gmtools.class.php`.
pub mod act {
    pub const GAG_PLAYER: u64 = 2;
    pub const LOCK_PLAYER: u64 = 3;
    pub const LOCK_ACCOUNT: u64 = 4;
    pub const SEND_NOTICE: u64 = 8;
    pub const EXEC_GM_CMD_PLAYER: u64 = 10;
    pub const SEND_MAIL: u64 = 11;
    pub const CHARGE: u64 = 12;
}

#[derive(Debug, Clone)]
pub struct GmClient {
    pub host: String,
    pub port: u16,
    pub server_id: u64,
}

#[derive(Debug, Clone)]
pub struct MailItem {
    pub item_id: u64,
    pub count: u64,
}

#[derive(Debug, Clone)]
pub struct GmResponse {
    pub ret: String,
    pub data: String,
}

impl GmClient {
    pub fn new(host: impl Into<String>, port: u16, server_id: u64) -> Self {
        Self {
            host: host.into(),
            port,
            server_id,
        }
    }

    pub async fn send_mail(
        &self,
        player_id: u64,
        title: &str,
        content: &str,
        items: &[MailItem],
    ) -> Result<GmResponse> {
        if items.is_empty() || items.len() > 4 {
            bail!("Mail must include between 1 and 4 items");
        }
        let now = unix_now();
        let mut map = serde_json::Map::new();
        map.insert("player_id".into(), json!(player_id.to_string()));
        map.insert("sysmail".into(), json!(true));
        map.insert("title".into(), json!(title));
        map.insert("msg".into(), json!(content));
        map.insert("acc".into(), json!(true));
        map.insert("starttime".into(), json!(now.to_string()));
        map.insert("endtime".into(), json!("0"));
        map.insert("itemdata".into(), json!(false));
        map.insert("json".into(), json!(""));

        for (idx, item) in items.iter().enumerate() {
            let n = idx + 1;
            map.insert(format!("item{}", n), json!(item.item_id.to_string()));
            map.insert(format!("count{}", n), json!(item.count.to_string()));
        }

        self.send_action(act::SEND_MAIL, Value::Object(map)).await
    }

    pub async fn exec_gm_cmd(&self, player_id: u64, command: &str) -> Result<GmResponse> {
        let data = json!({
            "player_id": player_id.to_string(),
            "command": command,
        });
        self.send_action(act::EXEC_GM_CMD_PLAYER, data).await
    }

    pub async fn send_action(&self, act_id: u64, data: Value) -> Result<GmResponse> {
        let now = unix_now();
        let json_str = serde_json::to_string(&data)?;
        let packet = encode_exec_gm_packet(act_id, &json_str, now, self.server_id)?;

        let addr = format!("{}:{}", self.host, self.port);
        let mut stream = timeout(Duration::from_secs(3), TcpStream::connect(&addr))
            .await
            .with_context(|| format!("Timed out connecting to GateServer GM port {}", addr))?
            .with_context(|| format!("Failed to connect to GateServer GM port {}", addr))?;

        timeout(Duration::from_secs(3), stream.write_all(&packet))
            .await
            .context("Timed out writing GM packet")?
            .context("Failed writing GM packet")?;

        let mut buf = vec![0u8; 2048];
        let n = timeout(Duration::from_secs(4), stream.read(&mut buf))
            .await
            .context("Timed out reading GM response from GateServer")?
            .context("Failed reading GM response")?;

        if n == 0 {
            bail!("Empty response from GateServer (connection closed)");
        }

        decode_ret_exec_gm_packet(&buf[..n])
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn compute_sign(timestamp: u64, server_id: u64) -> String {
    let raw = format!("{}{}{}", PAY_KEY, timestamp, server_id);
    let digest = Sha1::digest(raw.as_bytes());
    let mut hex = String::with_capacity(40);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{:02x}", b);
    }
    hex
}

/// Encodes `[flags:u8=0][len:u16 LE][cmd:u8=203][param:u8=1][ExecGMCmd protobuf fields 3..7]`.
/// Matches `GateServer/ProcessCmd.cpp` (`PARSE_CMD_PROTOBUF(ExecGMCmd, message)`) and `gmtools.class.php`.
pub fn encode_exec_gm_packet(
    act_id: u64,
    data_json: &str,
    timestamp: u64,
    server_id: u64,
) -> Result<Vec<u8>> {
    let sign = compute_sign(timestamp, server_id);

    let mut payload = Vec::with_capacity(data_json.len() + 96);
    // xCommand 2-byte header
    payload.push(GMTOOLS_PROTOCMD);
    payload.push(EXEC_GM_CMD);

    // Protobuf fields for Cmd::ExecGMCmd (fields 1 & 2 are optional defaults; server parses from byte 2)
    encode_varint_field(&mut payload, 3, act_id);
    encode_string_field(&mut payload, 4, data_json);
    encode_string_field(&mut payload, 5, &sign);
    encode_varint_field(&mut payload, 6, timestamp);
    encode_varint_field(&mut payload, 7, server_id);

    let len: u16 = payload
        .len()
        .try_into()
        .context("GM payload exceeds u16 maximum length")?;

    let mut frame = Vec::with_capacity(3 + payload.len());
    frame.push(0u8); // flags = 0 (uncompressed, unencrypted)
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Decodes `RetExecGMCmd` from GateServer reply.
/// GateServer sends `[flags:u8][len:u16 LE][cmd:u8=203][param:u8=2][protobuf...]`.
pub fn decode_ret_exec_gm_packet(raw: &[u8]) -> Result<GmResponse> {
    // Strip xServer 3-byte frame header + 2-byte xCommand header if present
    let pb_bytes = if raw.len() >= 5 && raw[0] == 0 {
        let declared_len = u16::from_le_bytes([raw[1], raw[2]]) as usize;
        let end = (3 + declared_len).min(raw.len());
        if end >= 5 && raw[3] == GMTOOLS_PROTOCMD {
            &raw[5..end]
        } else {
            &raw[3..end]
        }
    } else {
        raw
    };

    let mut ret = String::new();
    let mut data = String::new();
    let mut offset = 0usize;

    while offset < pb_bytes.len() {
        let Some(key) = decode_varint(pb_bytes, &mut offset) else {
            break;
        };
        let tag = key >> 3;
        let wire = key & 0x07;
        match wire {
            0 => {
                let _ = decode_varint(pb_bytes, &mut offset);
            }
            2 => {
                let Some(slen) = decode_varint(pb_bytes, &mut offset) else {
                    break;
                };
                let slen = slen as usize;
                if offset + slen > pb_bytes.len() {
                    break;
                }
                let s = String::from_utf8_lossy(&pb_bytes[offset..offset + slen]).into_owned();
                offset += slen;
                match tag {
                    3 => ret = s,
                    4 => data = s,
                    _ => {}
                }
            }
            _ => break,
        }
    }

    Ok(GmResponse { ret, data })
}

fn encode_varint(out: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

fn encode_varint_field(out: &mut Vec<u8>, tag: u64, val: u64) {
    encode_varint(out, (tag << 3) | 0);
    encode_varint(out, val);
}

fn encode_string_field(out: &mut Vec<u8>, tag: u64, s: &str) {
    encode_varint(out, (tag << 3) | 2);
    encode_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sign_and_packet_framing() {
        let pkt = encode_exec_gm_packet(act::SEND_MAIL, r#"{"player_id":"1"}"#, 1700000000, 10002)
            .unwrap();
        assert_eq!(pkt[0], 0);
        let len = u16::from_le_bytes([pkt[1], pkt[2]]) as usize;
        assert_eq!(len + 3, pkt.len());
        assert_eq!(pkt[3], 203);
        assert_eq!(pkt[4], 1);
    }

    #[test]
    fn test_decode_ret_packet() {
        let mut pb = Vec::new();
        encode_string_field(&mut pb, 3, "success");
        encode_string_field(&mut pb, 4, "ok");

        let mut frame = Vec::new();
        let len = (2 + pb.len()) as u16;
        frame.push(0);
        frame.extend_from_slice(&len.to_le_bytes());
        frame.push(203);
        frame.push(2);
        frame.extend_from_slice(&pb);

        let resp = decode_ret_exec_gm_packet(&frame).unwrap();
        assert_eq!(resp.ret, "success");
        assert_eq!(resp.data, "ok");
    }
}
