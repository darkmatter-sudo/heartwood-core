//! The file that keeps a relay's record of announced activations across restarts
//! (`<data>/activation-record.json`): what each seated validator's node last stated of the
//! protocol in its hello ([`heartwood_p2p::activation_record`]). A relay that holds for an
//! activation its software does not know still holds after a restart of the same software,
//! before any peer has spoken to it again; a relay whose new software knows the activation reads
//! the same statements and does not hold.
//!
//! The file is the node's own: written for its user only (as the finality anchor file is), read
//! back only when it is a regular file that gives its group and others no access, of at most
//! [`MAX_BYTES`], of this chain and genesis. Any other file is ignored with a warning, and the
//! record starts empty: the hold then waits for the peers to speak again.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use heartwood_p2p::activation_record::Stated;
use heartwood_p2p::tls::NodeId;
use serde_json::{Value, json};

/// The file's name in the data directory.
pub const FILE_NAME: &str = "activation-record.json";

/// The largest file read: far above the statements of the most seats.
pub const MAX_BYTES: u64 = 256 * 1024;

/// The file's format.
const FORMAT: u64 = 1;

/// The lowercase hex of `bytes`.
fn to_hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The 32 bytes of a lowercase hex text of 64 digits.
fn of_hex(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0_u8; 32];
    if text.len() != 64 || text.bytes().any(|digit| digit.is_ascii_uppercase()) {
        return None;
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(bytes)
}

/// The file in the data directory `data`.
pub fn path_in(data: &Path) -> PathBuf {
    data.join(FILE_NAME)
}

/// The file's text for the chain `chain_id` of genesis `genesis_hash`.
pub fn text(chain_id: u64, genesis_hash: &[u8; 32], entries: &[(NodeId, Stated)]) -> String {
    let stated: Vec<Value> = (entries.iter())
        .map(|(node, stated)| {
            json!({
                "nodeId": to_hex(&node.0),
                "protocol": stated.protocol,
                "next": stated.next.map(|(height, version)| json!([height, version])),
            })
        })
        .collect();
    let file = json!({
        "format": FORMAT,
        "chainId": chain_id,
        "genesisHash": to_hex(genesis_hash),
        "stated": stated,
    });
    format!("{file}\n")
}

/// Write the statements to `path`, durably; a failure is logged and the record goes on in memory.
pub fn write(path: &Path, chain_id: u64, genesis_hash: &[u8; 32], entries: &[(NodeId, Stated)]) {
    let bytes = text(chain_id, genesis_hash, entries);
    if let Err(error) = heartwood_blockchain::finality_anchor::write_bytes(path, bytes.as_bytes()) {
        heartwood_kernel::warning!(
            "Could not write the record of announced activations to {}: {error}",
            path.display()
        );
    }
}

/// The statements the file at `path` keeps for the chain `chain_id` of genesis `genesis_hash`: none
/// when there is no file; a file that is refused is named in a warning, and gives none.
pub fn read(path: &Path, chain_id: u64, genesis_hash: &[u8; 32]) -> Vec<(NodeId, Stated)> {
    match read_checked(path, chain_id, genesis_hash) {
        Ok(entries) => entries,
        Err(why) => {
            heartwood_kernel::warning!(
                "Ignored the record of announced activations {}: {why}",
                path.display()
            );
            Vec::new()
        }
    }
}

fn read_checked(
    path: &Path,
    chain_id: u64,
    genesis_hash: &[u8; 32],
) -> Result<Vec<(NodeId, Stated)>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        metadata => metadata.map_err(|error| error.to_string())?,
    };
    if !metadata.file_type().is_file() {
        return Err("not a regular file".to_owned());
    }
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o077 != 0 {
        return Err("the file gives its group or others access".to_owned());
    }
    if metadata.len() > MAX_BYTES {
        return Err(format!("longer than {MAX_BYTES} bytes"));
    }
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    parse(&bytes, chain_id, genesis_hash)
}

/// The statements of the file's `bytes`, of the chain `chain_id` and genesis `genesis_hash`.
pub fn parse(
    bytes: &[u8],
    chain_id: u64,
    genesis_hash: &[u8; 32],
) -> Result<Vec<(NodeId, Stated)>, String> {
    let file: Value = serde_json::from_slice(bytes).map_err(|_| "not JSON".to_owned())?;
    if file["format"].as_u64() != Some(FORMAT) {
        return Err("of another format".to_owned());
    }
    if file["chainId"].as_u64() != Some(chain_id)
        || file["genesisHash"].as_str() != Some(to_hex(genesis_hash).as_str())
    {
        return Err("of another chain".to_owned());
    }
    let malformed = || "a statement is malformed".to_owned();
    let list = file["stated"].as_array().ok_or_else(malformed)?;
    list.iter()
        .map(|entry| {
            let node = (entry["nodeId"].as_str())
                .and_then(of_hex)
                .ok_or_else(malformed)?;
            let protocol = (entry["protocol"].as_u64())
                .and_then(|value| u16::try_from(value).ok())
                .ok_or_else(malformed)?;
            let next = match &entry["next"] {
                Value::Null => None,
                Value::Array(pair) if pair.len() == 2 => {
                    let height = pair[0].as_u64().and_then(|value| u32::try_from(value).ok());
                    let version = pair[1].as_u64().and_then(|value| u16::try_from(value).ok());
                    Some((
                        height.ok_or_else(malformed)?,
                        version.ok_or_else(malformed)?,
                    ))
                }
                _ => return Err(malformed()),
            };
            Ok((NodeId(node), Stated { protocol, next }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENESIS: [u8; 32] = [9; 32];

    fn scratch(name: &str) -> PathBuf {
        let data = std::env::temp_dir().join(format!("heartwood-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(&data).unwrap();
        data
    }

    fn entries() -> Vec<(NodeId, Stated)> {
        vec![
            (
                NodeId([1; 32]),
                Stated {
                    protocol: 2,
                    next: Some((36_000, 3)),
                },
            ),
            (
                NodeId([2; 32]),
                Stated {
                    protocol: 3,
                    next: None,
                },
            ),
        ]
    }

    #[test]
    fn the_statements_come_back_from_the_file_as_written() {
        let dir = scratch("activation-file-back");
        let path = path_in(&dir);
        write(&path, 7, &GENESIS, &entries());
        assert_eq!(read(&path, 7, &GENESIS), entries());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_of_another_chain_or_a_shared_file_gives_nothing() {
        let dir = scratch("activation-file-refused");
        let path = path_in(&dir);
        assert!(read(&path, 7, &GENESIS).is_empty(), "no file");
        write(&path, 7, &GENESIS, &entries());
        assert!(read(&path, 8, &GENESIS).is_empty(), "another chain");
        assert!(read(&path, 7, &[8; 32]).is_empty(), "another genesis");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(read(&path, 7, &GENESIS).is_empty(), "readable by others");
        }
        let malformed = br#"{"format":1,"chainId":7,"genesisHash":"x","stated":[]}"#;
        assert!(parse(malformed, 7, &GENESIS).is_err());
        let text =
            text(7, &GENESIS, &[]).replace("\"stated\":[]", "\"stated\":[{\"nodeId\":\"01\"}]");
        assert!(parse(text.as_bytes(), 7, &GENESIS).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
