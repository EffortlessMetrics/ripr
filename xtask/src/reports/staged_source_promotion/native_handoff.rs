//! Adapt the real preflight producer to the staged consumer. Native trust,
//! retained raw evidence and row semantics remain owned by the existing
//! source-promotion acceptance validator; this module only binds its input.
use super::{StagedPromotionPacket, parse_unique_json, sha256_hex};
use serde_json::Value;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

// The existing owner permits 64 MiB of original evidence, hex-encoded in the
// preflight, plus three bounded native decisions and the structural metadata.
const MAX_PREFLIGHT_BYTES: u64 = 160 * 1024 * 1024;

pub(super) fn read_and_bind(
    packet: &StagedPromotionPacket,
    path: &Path,
) -> Result<Value, (String, String)> {
    let phase = "native_handoff_custody";
    let custody = |reason: String| (phase.to_string(), reason);
    let meta = fs::symlink_metadata(path).map_err(|error| {
        custody(format!(
            "inspect native preflight {}: {error}",
            path.display()
        ))
    })?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_PREFLIGHT_BYTES {
        return Err(custody(
            "native preflight must be a bounded regular non-symlink file".into(),
        ));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|error| custody(format!("open native preflight: {error}")))?
        .take(MAX_PREFLIGHT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| custody(format!("read native preflight: {error}")))?;
    if bytes.len() as u64 > MAX_PREFLIGHT_BYTES {
        return Err(custody("native preflight exceeds byte budget".into()));
    }
    if sha256_hex(&bytes) != packet.qualification.receipt_sha256 {
        return Err(custody("native preflight bytes SHA-256 mismatch".into()));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| custody(format!("native preflight is not UTF-8: {error}")))?;
    let preflight = parse_unique_json(text)
        .map_err(|error| custody(format!("parse native preflight: {error}")))?;
    super::super::source_promotion_acceptance::bind_staged_subject(
        &preflight,
        &packet.public_base_p,
        &packet.swarm_return_s,
        &packet.qualified_tree_t,
        &packet.qualification.receipt_id,
    )
    .map_err(|error| ("native_handoff_acceptance".to_string(), error))?;
    Ok(preflight)
}
