//! Staged-consumer controls use the existing full retained native fixture and
//! API-response decoder. No flat count receipt or validator stub can pass.
use super::super::super::source_promotion_acceptance as acceptance;
use super::*;
use serde_json::{Value, json};

fn subject(packet: &StagedPromotionPacket) -> ExpectedStagedSubject {
    ExpectedStagedSubject {
        public_base_p: packet.public_base_p.clone(),
        swarm_return_s: packet.swarm_return_s.clone(),
        github_preview_k: packet.github_preview_k.commit_sha.clone(),
        qualified_tree_t: packet.qualified_tree_t.clone(),
    }
}

fn read_preflight(path: &Path) -> Result<Value, String> {
    serde_json::from_slice(&fs::read(path).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())
}

fn retain(
    packet: &StagedPromotionPacket,
    path: &Path,
    preflight: &Value,
) -> Result<StagedPromotionPacket, String> {
    let bytes = serde_json::to_vec_pretty(preflight).map_err(|error| error.to_string())?;
    fs::write(path, &bytes).map_err(|error| error.to_string())?;
    let mut bound = packet.clone();
    bound.qualification.receipt_sha256 = sha256_hex(&bytes);
    Ok(bound)
}

#[test]
fn native_staged_positive_reads_each_owner_and_retains_subject_denominator() -> Result<(), String> {
    let (fixture, packet, path) = build_real_git_fixture("native-staged-positive")?;
    let repo = fixture.root.join("repo");
    let retained = read_preflight(&path)?;
    assert_eq!(
        retained["acceptance"]["rows"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(retained["acceptance"]["rows"][0]["selected"], 3);
    assert_eq!(retained["acceptance"]["rows"][0]["executed"], 3);
    let mut owners = Vec::new();
    let verdict = evaluate_with_native_revalidation(
        &packet,
        &subject(&packet),
        &path,
        &repo,
        |preflight, root| {
            acceptance::revalidate_with_reader_and_tree(preflight, root, |reference, owner| {
                owners.push(owner);
                acceptance::tests::responses(&retained, reference, owner)
            })
        },
    );
    assert_eq!(verdict.status, "admitted", "{verdict:?}");
    assert_eq!(owners, [1609, 2766, 2769]);
    assert_eq!(verdict.identities.swarm_return_s, packet.swarm_return_s);
    assert_eq!(verdict.identities.qualified_tree_t, packet.qualified_tree_t);
    let binding = serde_json::to_value(&packet.qualification).map_err(|error| error.to_string())?;
    assert!(binding.get("mandatory_commands_executed").is_none());
    assert!(binding.get("mandatory_commands_skipped").is_none());
    assert!(verdict.claim.contains("required-row denominator"));
    Ok(())
}

#[test]
fn native_staged_retained_rows_and_original_bytes_cannot_be_replaced_by_summaries()
-> Result<(), String> {
    let (fixture, packet, path) = build_real_git_fixture("native-staged-retained")?;
    let repo = fixture.root.join("repo");
    let original = read_preflight(&path)?;
    assert_eq!(
        evaluate_fixture(&packet, &subject(&packet), &path, &repo).status,
        "admitted"
    );
    for (pointer, value, reason) in [
        (
            "/acceptance/rows",
            json!([]),
            "handoff qualification denominator is invalid",
        ),
        ("/acceptance/rows/0/skipped", json!(1), "is incomplete"),
        ("/acceptance/rows/0/selected", json!(0), "is incomplete"),
        ("/acceptance/rows/0/executed", json!(2), "is incomplete"),
        (
            "/acceptance/manifest_bytes",
            json!("20"),
            "manifest differs",
        ),
        (
            "/acceptance/qualification_bundle_bytes",
            json!("20"),
            "bundle differs",
        ),
        (
            "/acceptance/packet_inputs/0/bytes",
            json!("41"),
            "raw digest differs",
        ),
        ("/acceptance/packet_inputs", json!([]), "packet inventory"),
    ] {
        let mut changed = original.clone();
        *changed
            .pointer_mut(pointer)
            .ok_or_else(|| format!("missing fixture {pointer}"))? = value;
        // Rebind the outer digest so this tests native semantics, not just the
        // already-covered file hash check.
        let bound = retain(&packet, &path, &changed)?;
        let verdict = evaluate_fixture(&bound, &subject(&bound), &path, &repo);
        assert_eq!(verdict.status, "rejected", "{pointer}: {verdict:?}");
        assert_eq!(
            verdict.phase, "native_handoff_acceptance",
            "{pointer}: {verdict:?}"
        );
        assert!(verdict.reason.contains(reason), "{pointer}: {verdict:?}");
    }
    let mut changed = original.clone();
    changed["acceptance"]["rows"][0]["selected"] = json!(4);
    changed["acceptance"]["rows"][0]["executed"] = json!(4);
    let bound = retain(&packet, &path, &changed)?;
    let verdict = evaluate_fixture(&bound, &subject(&bound), &path, &repo);
    assert_eq!(verdict.status, "rejected", "{verdict:?}");
    assert!(verdict.reason.contains("rows differ"), "{verdict:?}");

    let legacy = json!({"schema":"ripr.swarm_qualification_receipt.v1",
        "issuer_repository":EXPECTED_ISSUER_REPOSITORY,"authority_kind":EXPECTED_AUTHORITY_KIND,
        "instrument":"ripr-xtask-qualification","receipt_id":"legacy",
        "qualified_s":packet.swarm_return_s,"qualified_t":packet.qualified_tree_t,
        "outcome":"passed","mandatory_commands_executed":12,"mandatory_commands_skipped":0,
        "stale":false});
    let bound = retain(&packet, &path, &legacy)?;
    let verdict = evaluate_fixture(&bound, &subject(&bound), &path, &repo);
    assert_eq!(verdict.status, "rejected", "{verdict:?}");
    assert!(
        verdict.reason.contains("requires preflight v2"),
        "{verdict:?}"
    );
    Ok(())
}

#[test]
fn native_staged_valid_foreign_subject_or_decision_cannot_satisfy_exact_public_binding()
-> Result<(), String> {
    let (fixture, packet, path) = build_real_git_fixture("native-staged-subject")?;
    let repo = fixture.root.join("repo");
    let original = read_preflight(&path)?;
    assert_eq!(
        evaluate_fixture(&packet, &subject(&packet), &path, &repo).status,
        "admitted"
    );
    let other = "f".repeat(40);
    for (candidate, tree) in [
        (other.as_str(), packet.qualified_tree_t.as_str()),
        (packet.swarm_return_s.as_str(), other.as_str()),
    ] {
        let mut changed = acceptance::tests::fixture_for_candidate(
            candidate,
            tree,
            &format!("refs/tags/ripr-release-0.11.0-{candidate}"),
        )?;
        changed["source_parent"] = json!(packet.public_base_p);
        acceptance::validate(&changed)?;
        let bound = retain(&packet, &path, &changed)?;
        let verdict = evaluate_fixture(&bound, &subject(&bound), &path, &repo);
        assert_eq!(verdict.status, "rejected", "{verdict:?}");
        assert_eq!(verdict.phase, "native_handoff_acceptance");
        assert!(
            verdict
                .reason
                .contains("P/S/T or qualification decision differs"),
            "{verdict:?}"
        );
    }
    let mut changed = original.clone();
    changed["source_parent"] = json!(other);
    let bound = retain(&packet, &path, &changed)?;
    let verdict = evaluate_fixture(&bound, &subject(&bound), &path, &repo);
    assert_eq!(verdict.status, "rejected", "{verdict:?}");
    assert!(
        verdict
            .reason
            .contains("P/S/T or qualification decision differs"),
        "{verdict:?}"
    );

    let mut bound = retain(&packet, &path, &original)?;
    bound.qualification.receipt_id =
        "https://github.com/EffortlessMetrics/ripr-swarm/issues/2769#issuecomment-9999".to_string();
    let verdict = evaluate_fixture(&bound, &subject(&bound), &path, &repo);
    assert_eq!(verdict.status, "rejected", "{verdict:?}");
    assert!(
        verdict.reason.contains("qualification decision differs"),
        "{verdict:?}"
    );
    Ok(())
}

#[test]
fn native_staged_currentness_requires_live_identity_trust_and_exact_bodies() -> Result<(), String> {
    let (fixture, packet, path) = build_real_git_fixture("native-staged-current")?;
    let repo = fixture.root.join("repo");
    let retained = read_preflight(&path)?;
    assert_eq!(
        evaluate_fixture(&packet, &subject(&packet), &path, &repo).status,
        "admitted"
    );
    for changed_owner in [1609, 2766, 2769] {
        let mut observed = Vec::new();
        let verdict = evaluate_with_native_revalidation(
            &packet,
            &subject(&packet),
            &path,
            &repo,
            |preflight, root| {
                acceptance::revalidate_with_reader_and_tree(preflight, root, |reference, owner| {
                    observed.push(owner);
                    let bytes = acceptance::tests::responses(&retained, reference, owner)?;
                    if owner != changed_owner {
                        return Ok(bytes);
                    }
                    let mut current: Value =
                        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
                    let body = current["body"].as_str().ok_or("fixture body missing")?;
                    current["body"] = json!(format!("{body} "));
                    serde_json::to_vec(&current).map_err(|error| error.to_string())
                })
            },
        );
        assert!(observed.contains(&changed_owner));
        assert_eq!(verdict.status, "rejected", "{verdict:?}");
        assert_eq!(verdict.phase, "native_acceptance_currentness");
        assert!(
            verdict.reason.contains("changed since preflight"),
            "{verdict:?}"
        );
    }
    for (field, replacement, reason) in [
        (
            "author_association",
            json!("NONE"),
            "issuer or raw body digest",
        ),
        ("id", json!(9999), "identity/location differs"),
        (
            "issue_url",
            json!("https://api.github.com/repos/foreign/repo/issues/1609"),
            "identity/location differs",
        ),
    ] {
        let verdict = evaluate_with_native_revalidation(
            &packet,
            &subject(&packet),
            &path,
            &repo,
            |preflight, root| {
                acceptance::revalidate_with_reader_and_tree(preflight, root, |reference, owner| {
                    let bytes = acceptance::tests::responses(&retained, reference, owner)?;
                    let mut current: Value =
                        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
                    current[field] = replacement.clone();
                    serde_json::to_vec(&current).map_err(|error| error.to_string())
                })
            },
        );
        assert_eq!(verdict.status, "rejected", "{field}: {verdict:?}");
        assert_eq!(verdict.phase, "native_acceptance_currentness");
        assert!(verdict.reason.contains(reason), "{field}: {verdict:?}");
    }
    let verdict = evaluate_with_native_revalidation(
        &packet,
        &subject(&packet),
        &path,
        &repo,
        |preflight, root| {
            acceptance::revalidate_with_reader_and_tree(preflight, root, |_, _| {
                Err("native API unavailable; no retained-only fallback".to_string())
            })
        },
    );
    assert_eq!(verdict.status, "rejected", "{verdict:?}");
    assert_eq!(verdict.phase, "native_acceptance_currentness");
    assert!(verdict.reason.contains("no retained-only fallback"));
    Ok(())
}
