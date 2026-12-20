//! GitHub Release-notes admission and post-publication body verification.
//!
//! This command family is a fail-closed controller boundary. Admission produces
//! a byte-exact immutable copy and receipt before any remote mutation; creation
//! revalidates that copy and passes its bytes through `--notes-file -` so a
//! post-validation path replacement cannot substitute them; the verifier
//! compares the public GitHub readback with those authorized bytes and records
//! failure as a publication hold. It never edits,
//! deletes, retargets, or retries a GitHub Release.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::reports::release_server::sha256_bytes;
use crate::run::{capture_process_output, run_owned_with_stdin};

const AUTHORITY_SCHEMA: &str = "ripr.github_release_notes_authority.v1";
const ADMISSION_SCHEMA: &str = "ripr.github_release_notes_admission.v1";
const VERIFICATION_SCHEMA: &str = "ripr.github_release_notes_verification.v1";
const PACKET_AUTHORITY_ISSUE: u64 = 1469;
const REQUIRED_COPY_ACCEPTANCE_ISSUES: [u64; 2] = [1466, 1805];
const RELEASE_REPOSITORY: &str = "EffortlessMetrics/ripr";
const GITHUB_HOST: &str = "github.com";
static TEMP_OUTPUT_COUNTER: AtomicU64 = AtomicU64::new(0);

const USAGE: &str = "usage: cargo xtask github-release-notes <admit|create|verify> ...\n  admit --authority <authority.json> --packet <note-packet.json> --notes-file <release-notes.md> --receipt <admission.json> --admitted-notes <admitted-release-notes.md>\n  create --admission <admission.json> --repo <owner/repo>\n  verify --admission <admission.json> --release-json <github-release.json> --tag-object <github-tag-object.sha> --receipt <verification.json>";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseNotesAuthority {
    schema: String,
    authority_issue: u64,
    version: String,
    tag: String,
    target_commitish: String,
    candidate_sha: String,
    candidate_tree: String,
    packet_sha256: String,
    notes_sha256: String,
    prerelease: bool,
    copy_acceptance_issues: Vec<u64>,
    shipped_product: Vec<String>,
    compatibility: Vec<String>,
    non_claims: Vec<String>,
}

struct AdmissionEvaluation {
    authority: Option<ReleaseNotesAuthority>,
    notes_len: Option<u64>,
    notes_sha256: Option<String>,
    notes_text: Option<String>,
    admitted_notes_path: String,
    violations: Vec<String>,
}

pub(crate) fn github_release_notes(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    match args.first().map(String::as_str) {
        Some("admit") => admit_github_release_notes(&args[1..]),
        Some("create") => create_github_release_notes(&args[1..]),
        Some("verify") => verify_github_release_notes(&args[1..]),
        _ => Err(USAGE.to_string()),
    }
}

fn admit_github_release_notes(args: &[String]) -> Result<(), String> {
    let fields = parse_fields(
        args,
        &[
            "--authority",
            "--packet",
            "--notes-file",
            "--receipt",
            "--admitted-notes",
        ],
        USAGE,
    )?;
    let authority = PathBuf::from(required_field(&fields, "--authority", USAGE)?);
    let packet = PathBuf::from(required_field(&fields, "--packet", USAGE)?);
    let notes_file = PathBuf::from(required_field(&fields, "--notes-file", USAGE)?);
    let receipt = PathBuf::from(required_field(&fields, "--receipt", USAGE)?);
    let admitted_notes = PathBuf::from(required_field(&fields, "--admitted-notes", USAGE)?);
    validate_output_path(&receipt, "admission receipt")?;
    validate_output_path(&admitted_notes, "admitted release notes")?;
    validate_distinct_output_paths(
        &[&authority, &packet, &notes_file],
        &[&receipt, &admitted_notes],
    )?;

    let admitted_receipt_path = admission_receipt_path(&admitted_notes)?;
    let mut resolver = |candidate_sha: &str| resolve_candidate_tree(candidate_sha);
    let evaluation = evaluate_admission(
        &authority,
        &packet,
        &notes_file,
        admitted_receipt_path,
        &mut resolver,
    );
    write_admission_outputs(&evaluation, &receipt, &admitted_notes)?;
    if evaluation.violations.is_empty() {
        eprintln!(
            "admitted GitHub release notes in {}; publication must use that immutable copy",
            admitted_notes.display()
        );
        Ok(())
    } else {
        Err(format!(
            "github-release-notes admission rejected; retained receipt {}: {}",
            receipt.display(),
            evaluation.violations.join("; ")
        ))
    }
}

fn create_github_release_notes(args: &[String]) -> Result<(), String> {
    let fields = parse_fields(args, &["--admission", "--repo"], USAGE)?;
    let admission = PathBuf::from(required_field(&fields, "--admission", USAGE)?);
    let repository = required_field(&fields, "--repo", USAGE)?;
    let readback = read_admission_receipt(&admission);
    create_github_release_with_runner(&readback, &repository, remote_tag_target, |args, notes| {
        run_owned_with_stdin("gh", args, notes)
    })?;
    eprintln!(
        "created GitHub Release through the admitted-notes transport; verify the public readback before continuing distribution"
    );
    Ok(())
}

fn create_github_release_with_runner(
    readback: &AdmissionReadback,
    repository: &str,
    mut remote_tag_target: impl FnMut(&str, &str) -> Result<String, String>,
    mut create: impl FnMut(&[String], &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    if repository != RELEASE_REPOSITORY {
        return Err(format!(
            "refusing GitHub Release creation for `{repository}`; the source-owned release controller only admits `{RELEASE_REPOSITORY}`"
        ));
    }
    if !readback.violations.is_empty() {
        return Err(format!(
            "refusing GitHub Release creation before remote mutation because the admitted-notes copy is not valid: {}",
            readback.violations.join("; ")
        ));
    }
    let version = readback
        .version
        .as_deref()
        .ok_or_else(|| "admission receipt is missing its version".to_string())?;
    let tag = readback
        .tag
        .as_deref()
        .ok_or_else(|| "admission receipt is missing its tag".to_string())?;
    let target = readback
        .target_commitish
        .as_deref()
        .ok_or_else(|| "admission receipt is missing its target identity".to_string())?;
    let prerelease = readback
        .prerelease
        .ok_or_else(|| "admission receipt is missing its prerelease bit".to_string())?;
    let notes_text = readback
        .notes_text
        .as_ref()
        .ok_or_else(|| "admitted release notes are unavailable or not UTF-8".to_string())?;
    let remote_target = remote_tag_target(repository, tag).map_err(|error| {
        format!(
            "refusing GitHub Release creation before remote mutation because the exact existing tag target cannot be verified: {error}"
        )
    })?;
    if remote_target != target {
        return Err(format!(
            "refusing GitHub Release creation before remote mutation because existing tag `{tag}` targets `{remote_target}`, not authorized candidate `{target}`; repair the tag through the existing release authority instead of substituting a release target"
        ));
    }

    let mut create_args = vec![
        "release".to_string(),
        "create".to_string(),
        tag.to_string(),
        "--repo".to_string(),
        format!("{GITHUB_HOST}/{repository}"),
        "--verify-tag".to_string(),
        "--target".to_string(),
        target.to_string(),
        "--title".to_string(),
        format!("ripr {version}"),
        "--notes-file".to_string(),
        "-".to_string(),
    ];
    if prerelease {
        create_args.push("--prerelease".to_string());
    }
    create(&create_args, notes_text.as_bytes()).map_err(|error| {
        format!(
            "GitHub Release creation failed before returning success; transport failure timing is not proof that no remote mutation occurred, so do not retry blindly or mutate again before inspecting the public tag/release state and obtaining the existing corrective-release decision: {error}"
        )
    })
}

fn remote_tag_target(repository: &str, tag: &str) -> Result<String, String> {
    let args = vec![
        "api".to_string(),
        "--hostname".to_string(),
        GITHUB_HOST.to_string(),
        format!("repos/{repository}/git/ref/tags/{tag}"),
        "--jq".to_string(),
        ".object.sha".to_string(),
    ];
    let output = capture_process_output("gh", &args, &[]).map_err(|error| {
        format!(
            "remote tag `{tag}` is missing or unreadable: {}",
            error.message
        )
    })?;
    let output = String::from_utf8(output)
        .map_err(|error| format!("remote tag target is not UTF-8: {error}"))?;
    let target = output.trim();
    if !valid_hex_digest(target, 40) {
        return Err(format!(
            "remote tag target `{target}` is not a full lowercase commit SHA"
        ));
    }
    Ok(target.to_string())
}

fn verify_github_release_notes(args: &[String]) -> Result<(), String> {
    let fields = parse_fields(
        args,
        &["--admission", "--release-json", "--tag-object", "--receipt"],
        USAGE,
    )?;
    let admission = PathBuf::from(required_field(&fields, "--admission", USAGE)?);
    let release_json = PathBuf::from(required_field(&fields, "--release-json", USAGE)?);
    let tag_object = PathBuf::from(required_field(&fields, "--tag-object", USAGE)?);
    let receipt = PathBuf::from(required_field(&fields, "--receipt", USAGE)?);
    validate_output_path(&receipt, "verification receipt")?;
    validate_distinct_output_paths(&[&admission, &release_json, &tag_object], &[&receipt])?;

    let evaluation = evaluate_verification(&admission, &release_json, &tag_object);
    write_json_receipt(&receipt, &verification_receipt(&evaluation))?;
    if evaluation.violations.is_empty() {
        eprintln!(
            "verified GitHub release body byte-for-byte; retained receipt {}",
            receipt.display()
        );
        Ok(())
    } else {
        Err(format!(
            "github-release public verification failed; hold publication and retain receipt {}: {}",
            receipt.display(),
            evaluation.violations.join("; ")
        ))
    }
}

fn parse_fields(
    args: &[String],
    allowed: &[&str],
    usage: &str,
) -> Result<BTreeMap<String, String>, String> {
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Err(usage.to_string());
    }
    let mut fields = BTreeMap::new();
    let mut index = 0;
    while index < args.len() {
        let flag = &args[index];
        if !allowed.contains(&flag.as_str()) {
            return Err(format!(
                "unknown github-release-notes option `{flag}`\n{usage}"
            ));
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("missing value for `{flag}`"))?;
        if value.is_empty() || value.starts_with("--") || value.chars().any(char::is_control) {
            return Err(format!("invalid value for `{flag}`"));
        }
        if fields.insert(flag.clone(), value.clone()).is_some() {
            return Err(format!("duplicate github-release-notes option `{flag}`"));
        }
        index += 2;
    }
    Ok(fields)
}

fn required_field(
    fields: &BTreeMap<String, String>,
    flag: &str,
    usage: &str,
) -> Result<String, String> {
    fields
        .get(flag)
        .cloned()
        .ok_or_else(|| format!("missing required option `{flag}`\n{usage}"))
}

fn admission_receipt_path(path: &Path) -> Result<String, String> {
    let absolute = std::path::absolute(path).map_err(|error| {
        format!(
            "resolve admitted release notes path {}: {error}",
            path.display()
        )
    })?;
    absolute
        .to_str()
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "admitted release notes path `{}` cannot be represented losslessly in the admission receipt",
                path.display()
            )
        })
}

fn validate_output_path(path: &Path, label: &str) -> Result<(), String> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(format!(
            "{label} path is empty or contains parent traversal"
        ));
    }
    Ok(())
}

fn validate_distinct_output_paths(inputs: &[&Path], outputs: &[&Path]) -> Result<(), String> {
    for (index, output) in outputs.iter().enumerate() {
        for other in outputs.iter().skip(index + 1) {
            if path_key(output) == path_key(other) {
                return Err(format!(
                    "output paths `{}` and `{}` must be distinct",
                    output.display(),
                    other.display()
                ));
            }
        }
        for input in inputs {
            if path_key(output) == path_key(input) {
                return Err(format!(
                    "output path `{}` must not replace input `{}`",
                    output.display(),
                    input.display()
                ));
            }
        }
    }
    Ok(())
}

fn path_key(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if let Ok(canonical) = fs::canonicalize(&absolute) {
        return canonical;
    }

    let mut missing = Vec::new();
    let mut cursor = absolute.clone();
    loop {
        if let Ok(canonical) = fs::canonicalize(&cursor) {
            let mut resolved = canonical;
            for component in missing.iter().rev() {
                resolved.push(component);
            }
            return resolved;
        }
        let Some(component) = cursor.file_name().map(|name| name.to_os_string()) else {
            return absolute;
        };
        missing.push(component);
        if !cursor.pop() {
            return absolute;
        }
    }
}

fn evaluate_admission(
    authority_path: &Path,
    packet_path: &Path,
    notes_path: &Path,
    admitted_notes_path: String,
    resolve_tree: &mut dyn FnMut(&str) -> Result<String, String>,
) -> AdmissionEvaluation {
    let mut violations = Vec::new();
    let authority = match read_utf8_file(authority_path, "release-notes authority") {
        Ok(text) => match serde_json::from_str::<ReleaseNotesAuthority>(&text) {
            Ok(authority) => {
                violations.extend(validate_authority(&authority, resolve_tree));
                Some(authority)
            }
            Err(error) => {
                violations.push(format!(
                    "release-notes authority is malformed or schema-incomplete: {error}"
                ));
                None
            }
        },
        Err(error) => {
            violations.push(error);
            None
        }
    };

    let packet_digest = match fs::read(packet_path) {
        Ok(bytes) => Some(sha256_bytes(&bytes)),
        Err(error) => {
            violations.push(format!(
                "retained #1469 note packet is absent or unreadable before publication: {error}"
            ));
            None
        }
    };

    if let (Some(authority), Some(packet_digest)) = (authority.as_ref(), packet_digest.as_ref())
        && *packet_digest != authority.packet_sha256
    {
        violations.push(
            "retained #1469 note packet bytes do not match the authorized packet digest"
                .to_string(),
        );
    }

    let notes = match fs::read(notes_path) {
        Ok(bytes) => Some(bytes),
        Err(error) => {
            violations.push(format!(
                "release-notes file is absent or unreadable before publication: {error}"
            ));
            None
        }
    };
    let mut notes_text = None;
    let mut notes_len = None;
    let mut notes_sha256 = None;
    if let Some(bytes) = notes {
        notes_len = Some(bytes.len() as u64);
        notes_sha256 = Some(sha256_bytes(&bytes));
        match String::from_utf8(bytes) {
            Ok(text) => {
                violations.extend(validate_notes_text(&text));
                if let (Some(authority), Some(digest)) = (authority.as_ref(), notes_sha256.as_ref())
                {
                    if *digest != authority.notes_sha256 {
                        violations.push(
                            "release-notes bytes do not match the authorized #1469 notes digest"
                                .to_string(),
                        );
                    }
                    if !markdown_heading_binds_version(&text, &authority.version, &authority.tag) {
                        violations.push(format!(
                            "release notes must bind the first active whitespace field containing a digit in the release-title Markdown heading to `{}` or `{}`",
                            authority.version, authority.tag
                        ));
                    }
                }
                notes_text = Some(text);
            }
            Err(_) => violations.push("release-notes file is not valid UTF-8".to_string()),
        }
    }

    violations.sort();
    violations.dedup();
    AdmissionEvaluation {
        authority,
        notes_len,
        notes_sha256,
        notes_text,
        admitted_notes_path,
        violations,
    }
}

fn validate_authority(
    authority: &ReleaseNotesAuthority,
    resolve_tree: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<String> {
    let mut violations = Vec::new();
    if authority.schema != AUTHORITY_SCHEMA {
        violations.push(format!(
            "release-notes authority schema must be `{AUTHORITY_SCHEMA}`"
        ));
    }
    if authority.authority_issue != PACKET_AUTHORITY_ISSUE {
        violations.push(format!(
            "release-notes authority must name immutable #{PACKET_AUTHORITY_ISSUE} note packet authority"
        ));
    }
    if !valid_release_version(&authority.version) {
        violations.push(format!(
            "release-notes authority version `{}` is not a supported release version",
            authority.version
        ));
    }
    if authority.tag != format!("v{}", authority.version) {
        violations.push(
            "release-notes authority tag does not exactly match its authorized version".to_string(),
        );
    }
    if valid_release_version(&authority.version)
        && authority.prerelease != authority.version.contains("-rc.")
    {
        violations.push(
            "release-notes authority prerelease bit does not match its authorized version"
                .to_string(),
        );
    }
    if authority.target_commitish != authority.candidate_sha {
        violations
            .push("release target identity differs from the authorized candidate SHA".to_string());
    }
    for (label, value) in [
        ("target identity", authority.target_commitish.as_str()),
        ("candidate SHA", authority.candidate_sha.as_str()),
        ("candidate tree", authority.candidate_tree.as_str()),
    ] {
        if !valid_hex_digest(value, 40) {
            violations.push(format!(
                "{label} must be 40 lowercase hexadecimal characters"
            ));
        }
    }
    for (label, value) in [
        ("#1469 packet digest", authority.packet_sha256.as_str()),
        ("authorized notes digest", authority.notes_sha256.as_str()),
    ] {
        if !valid_hex_digest(value, 64) {
            violations.push(format!(
                "{label} must be 64 lowercase hexadecimal characters"
            ));
        }
    }
    for issue in REQUIRED_COPY_ACCEPTANCE_ISSUES {
        if !authority.copy_acceptance_issues.contains(&issue) {
            violations.push(format!(
                "release-notes authority is missing required copy acceptance issue identity #{issue}"
            ));
        }
    }
    for (label, values) in [
        ("shipped-product", &authority.shipped_product),
        ("compatibility", &authority.compatibility),
        ("non-claims", &authority.non_claims),
    ] {
        if !values.iter().any(|entry| non_whitespace_entry(entry)) {
            violations.push(format!(
                "release-notes authority lacks a non-empty {label} packet entry"
            ));
        }
        if values.iter().any(|entry| !non_whitespace_entry(entry)) {
            violations.push(format!(
                "release-notes authority {label} packet contains an empty or whitespace-only entry"
            ));
        }
        if values.iter().any(|entry| contains_placeholder(entry)) {
            violations.push(format!(
                "release-notes authority {label} packet contains an unresolved placeholder"
            ));
        }
    }
    if valid_hex_digest(&authority.candidate_sha, 40) {
        match resolve_tree(&authority.candidate_sha) {
            Ok(tree) => {
                if tree != authority.candidate_tree {
                    violations.push(
                        "authorized candidate tree does not match the resolved candidate SHA"
                            .to_string(),
                    );
                }
            }
            Err(error) => violations.push(format!(
                "cannot resolve authorized candidate SHA/tree before publication: {error}"
            )),
        }
    }
    violations
}

fn validate_notes_text(text: &str) -> Vec<String> {
    let mut violations = Vec::new();
    if text.trim().is_empty() {
        violations.push("release notes are absent, empty, or whitespace-only".to_string());
    }
    if contains_placeholder(text) {
        violations.push("release notes contain an unresolved placeholder".to_string());
    }
    violations
}

fn non_whitespace_entry(value: &str) -> bool {
    value.chars().any(|character| !character.is_whitespace())
}

fn valid_release_version(value: &str) -> bool {
    if value.ends_with('-') {
        return false;
    }
    let (core, prerelease) = value.split_once('-').unwrap_or((value, ""));
    let numeric = core
        .split('.')
        .map(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'))
        })
        .collect::<Vec<_>>();
    if numeric != [true, true, true] {
        return false;
    }
    if prerelease.is_empty() {
        return true;
    }
    let Some(number) = prerelease.strip_prefix("rc.") else {
        return false;
    };
    !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
        && !number.starts_with('0')
}

fn valid_hex_digest(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn contains_placeholder(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    for exact in [
        "<version>",
        "{version}",
        "{{version}}",
        "${version}",
        "%version%",
        "<tag>",
        "{tag}",
        "{{tag}}",
        "<insert release notes>",
        "insert release notes",
        "release notes go here",
        "lorem ipsum",
    ] {
        if lower.contains(exact) {
            return true;
        }
    }
    let compact = lower
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    for compact_exact in [
        "<version>",
        "{version}",
        "{{version}}",
        "${version}",
        "%version%",
        "<tag>",
        "{tag}",
        "{{tag}}",
        "<insertreleasenotes>",
        "insertreleasenotes",
        "releasenotesgohere",
    ] {
        if compact.contains(compact_exact) {
            return true;
        }
    }
    for word in ["todo", "tbd", "fixme", "placeholder"] {
        if contains_word(&lower, word) {
            return true;
        }
    }
    false
}

fn contains_word(lower: &str, word: &str) -> bool {
    lower.match_indices(word).any(|(index, _)| {
        let before = index.checked_sub(1).and_then(|i| lower.as_bytes().get(i));
        let after = lower.as_bytes().get(index + word.len());
        let boundary = |byte: Option<&u8>| {
            byte.is_none_or(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_')
        };
        boundary(before) && boundary(after)
    })
}

const INLINE_OBJECT_MARKER: char = '\u{e000}';
const INLINE_OBJECT_MARKER_SUBSTITUTE: char = '\u{e001}';

struct InlineHtmlFrame {
    name: String,
    text_start: usize,
}

fn markdown_heading_binds_version(text: &str, version: &str, tag: &str) -> bool {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_GFM);
    let mut title_text = None;
    let mut footnote_depth = 0usize;
    let mut excluded_container_depth = 0usize;
    let mut strikethrough_depth = 0usize;
    let mut image_depth = 0usize;
    let mut suppressed_html_stack: Vec<String> = Vec::new();
    let mut markdown_inline_frames: Vec<usize> = Vec::new();
    let mut html_inline_frames: Vec<InlineHtmlFrame> = Vec::new();
    for event in Parser::new_ext(text, options) {
        match event {
            Event::Start(Tag::FootnoteDefinition(_)) => footnote_depth += 1,
            Event::End(TagEnd::FootnoteDefinition) => {
                footnote_depth = footnote_depth.saturating_sub(1);
            }
            Event::Start(Tag::BlockQuote(_) | Tag::List(_) | Tag::Item) => {
                excluded_container_depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item) => {
                excluded_container_depth = excluded_container_depth.saturating_sub(1);
            }
            Event::Start(Tag::Heading { .. })
                if footnote_depth == 0 && excluded_container_depth == 0 && title_text.is_none() =>
            {
                title_text = Some(String::new());
            }
            Event::End(TagEnd::Heading(_))
                if footnote_depth == 0 && excluded_container_depth == 0 && title_text.is_some() =>
            {
                return title_text
                    .is_some_and(|heading| markdown_text_binds_version(&heading, version, tag));
            }
            Event::Start(Tag::Image { .. })
                if title_text.is_some() && suppressed_html_stack.is_empty() =>
            {
                if image_depth == 0
                    && let Some(heading) = title_text.as_mut()
                {
                    heading.push(INLINE_OBJECT_MARKER);
                }
                image_depth += 1;
            }
            Event::End(TagEnd::Image)
                if title_text.is_some() && suppressed_html_stack.is_empty() =>
            {
                image_depth = image_depth.saturating_sub(1);
            }
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Link { .. })
                if title_text.is_some() && image_depth == 0 && suppressed_html_stack.is_empty() =>
            {
                if let Some(heading) = title_text.as_mut() {
                    markdown_inline_frames.push(heading.len());
                }
            }
            Event::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Link)
                if title_text.is_some() && image_depth == 0 && suppressed_html_stack.is_empty() =>
            {
                if let (Some(text_start), Some(heading)) =
                    (markdown_inline_frames.pop(), title_text.as_mut())
                    && heading.len() == text_start
                {
                    heading.push(INLINE_OBJECT_MARKER);
                }
            }
            Event::Start(Tag::Strikethrough)
                if title_text.is_some() && image_depth == 0 && suppressed_html_stack.is_empty() =>
            {
                if let Some(heading) = title_text.as_mut() {
                    heading.push(INLINE_OBJECT_MARKER);
                }
                strikethrough_depth += 1;
            }
            Event::End(TagEnd::Strikethrough)
                if title_text.is_some() && image_depth == 0 && suppressed_html_stack.is_empty() =>
            {
                strikethrough_depth = strikethrough_depth.saturating_sub(1);
            }
            Event::InlineHtml(html_fragment) if title_text.is_some() && image_depth == 0 => {
                let tag_name = inline_html_tag_name(&html_fragment);
                let closing = html_fragment.trim_start().starts_with("</");
                let element_tag = inline_html_is_element_tag(&html_fragment);
                let suppressed_container = inline_html_is_suppressed_container(&html_fragment);
                let struck_delta = html_struck_tag_delta(&html_fragment);
                if closing {
                    if suppressed_html_stack
                        .last()
                        .is_some_and(|open| open.eq_ignore_ascii_case(tag_name))
                    {
                        suppressed_html_stack.pop();
                    } else if suppressed_html_stack.is_empty() {
                        if struck_delta == -1 {
                            strikethrough_depth = strikethrough_depth.saturating_sub(1);
                        } else if let Some(heading) = title_text.as_mut()
                            && !close_html_inline_frame(&mut html_inline_frames, tag_name, heading)
                        {
                            heading.push(INLINE_OBJECT_MARKER);
                        }
                    }
                } else if !suppressed_html_stack.is_empty() {
                    if inline_html_opens_container(&html_fragment) {
                        suppressed_html_stack.push(tag_name.to_ascii_lowercase());
                    }
                } else if suppressed_container {
                    if let Some(heading) = title_text.as_mut() {
                        heading.push(INLINE_OBJECT_MARKER);
                    }
                    if inline_html_opens_container(&html_fragment) {
                        suppressed_html_stack.push(tag_name.to_ascii_lowercase());
                    }
                } else if !element_tag {
                    if let Some(heading) = title_text.as_mut() {
                        heading.push(INLINE_OBJECT_MARKER);
                    }
                } else if tag_name.eq_ignore_ascii_case("br") {
                    if let Some(heading) = title_text.as_mut() {
                        heading.push(' ');
                    }
                } else if struck_delta == 1 {
                    if let Some(heading) = title_text.as_mut() {
                        heading.push(INLINE_OBJECT_MARKER);
                    }
                    strikethrough_depth += 1;
                } else if inline_html_is_void_element_name(tag_name) {
                    if let Some(heading) = title_text.as_mut() {
                        heading.push(INLINE_OBJECT_MARKER);
                    }
                } else if let Some(heading) = title_text.as_mut() {
                    html_inline_frames.push(InlineHtmlFrame {
                        name: tag_name.to_ascii_lowercase(),
                        text_start: heading.len(),
                    });
                }
            }
            Event::FootnoteReference(_) | Event::TaskListMarker(_)
                if title_text.is_some() && image_depth == 0 && suppressed_html_stack.is_empty() =>
            {
                if let Some(heading) = title_text.as_mut() {
                    heading.push(INLINE_OBJECT_MARKER);
                }
            }
            Event::Text(text_fragment) => {
                if image_depth == 0
                    && suppressed_html_stack.is_empty()
                    && let Some(heading) = title_text.as_mut()
                {
                    push_heading_text(heading, &text_fragment, strikethrough_depth > 0);
                }
            }
            Event::Code(code_fragment) => {
                if image_depth == 0
                    && suppressed_html_stack.is_empty()
                    && let Some(heading) = title_text.as_mut()
                {
                    push_heading_text(heading, &code_fragment, strikethrough_depth > 0);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if image_depth == 0
                    && suppressed_html_stack.is_empty()
                    && let Some(heading) = title_text.as_mut()
                {
                    heading.push(' ');
                }
            }
            _ => {}
        }
    }
    false
}

fn close_html_inline_frame(
    frames: &mut Vec<InlineHtmlFrame>,
    tag_name: &str,
    heading: &mut String,
) -> bool {
    if !frames
        .last()
        .is_some_and(|frame| frame.name.eq_ignore_ascii_case(tag_name))
    {
        return false;
    }
    if let Some(frame) = frames.pop()
        && heading.len() == frame.text_start
    {
        heading.push(INLINE_OBJECT_MARKER);
    }
    true
}

fn push_heading_text(heading: &mut String, text: &str, struck: bool) {
    if struck {
        return;
    }
    if !text.contains(INLINE_OBJECT_MARKER) {
        heading.push_str(text);
        return;
    }
    for character in text.chars() {
        if character == INLINE_OBJECT_MARKER {
            heading.push(INLINE_OBJECT_MARKER_SUBSTITUTE);
        } else {
            heading.push(character);
        }
    }
}

fn markdown_text_binds_version(text: &str, version: &str, tag: &str) -> bool {
    for token in text.split_whitespace() {
        let token = trim_title_token(token);
        if title_token_contains_digit(token) {
            return token == version || token == tag;
        }
    }
    false
}

fn trim_title_token(token: &str) -> &str {
    token.trim_matches(|character| {
        character == INLINE_OBJECT_MARKER
            || matches!(
                character,
                '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | ':' | '"' | '\'' | '`' | '*' | '_'
            )
    })
}

fn inline_html_tag_name(fragment: &str) -> &str {
    let tag = fragment.trim();
    let inner = if let Some(closing) = tag.strip_prefix("</") {
        closing
    } else {
        tag.strip_prefix('<').unwrap_or(tag)
    };
    inner
        .split(|character: char| character.is_whitespace() || character == '>' || character == '/')
        .next()
        .unwrap_or_default()
}

fn inline_html_is_element_tag(fragment: &str) -> bool {
    let tag = fragment.trim_start();
    let name_index = if tag.starts_with("</") {
        2
    } else if tag.starts_with('<') {
        1
    } else {
        return false;
    };
    tag.as_bytes()
        .get(name_index)
        .is_some_and(|byte| byte.is_ascii_alphabetic())
}

fn inline_html_opens_container(fragment: &str) -> bool {
    inline_html_is_element_tag(fragment)
        && !fragment.trim_start().starts_with("</")
        && !inline_html_is_void_element_name(inline_html_tag_name(fragment))
        && !inline_html_suppressed_container_self_closes(fragment)
}

fn inline_html_is_suppressed_container(fragment: &str) -> bool {
    let name = inline_html_tag_name(fragment);
    [
        "script", "style", "template", "noscript", "noembed", "noframes", "title", "details",
        "dialog", "iframe", "object", "video", "audio", "canvas", "picture", "svg", "math",
        "button", "select", "textarea", "meter", "progress", "applet", "frameset",
    ]
    .iter()
    .any(|container| name.eq_ignore_ascii_case(container))
        || (inline_html_opening_has_suppressing_attribute(fragment)
            && !inline_html_is_void_element_name(name))
}

fn inline_html_opening_has_suppressing_attribute(fragment: &str) -> bool {
    let tag = fragment.trim();
    if !inline_html_is_element_tag(tag) || tag.starts_with("</") {
        return false;
    }
    let bytes = tag.as_bytes();
    let mut index = 1usize;
    while bytes
        .get(index)
        .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'/' && *byte != b'>')
    {
        index += 1;
    }
    loop {
        while bytes
            .get(index)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            index += 1;
        }
        let Some(byte) = bytes.get(index).copied() else {
            return false;
        };
        if byte == b'>' {
            return false;
        }
        if byte == b'/' {
            index += 1;
            continue;
        }
        let name_start = index;
        while bytes.get(index).is_some_and(|byte| {
            !byte.is_ascii_whitespace() && *byte != b'=' && *byte != b'>' && *byte != b'/'
        }) {
            index += 1;
        }
        if index == name_start {
            index += 1;
            continue;
        }
        let name = &tag[name_start..index];
        while bytes
            .get(index)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            index += 1;
        }
        if bytes.get(index) == Some(&b'=') {
            index += 1;
            while bytes
                .get(index)
                .is_some_and(|byte| byte.is_ascii_whitespace())
            {
                index += 1;
            }
            match bytes.get(index).copied() {
                Some(quote @ (b'"' | b'\'')) => {
                    index += 1;
                    while bytes.get(index).is_some_and(|byte| *byte != quote) {
                        index += 1;
                    }
                    if bytes.get(index) == Some(&quote) {
                        index += 1;
                    }
                }
                Some(_) => {
                    while bytes
                        .get(index)
                        .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'>')
                    {
                        index += 1;
                    }
                }
                None => {}
            }
        }
        if name.eq_ignore_ascii_case("hidden") || name.eq_ignore_ascii_case("style") {
            return true;
        }
    }
}

fn inline_html_is_void_element_name(name: &str) -> bool {
    [
        "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
        "keygen", "link", "meta", "param", "source", "track", "wbr",
    ]
    .iter()
    .any(|void| name.eq_ignore_ascii_case(void))
}

fn inline_html_suppressed_container_self_closes(fragment: &str) -> bool {
    let name = inline_html_tag_name(fragment);
    (name.eq_ignore_ascii_case("svg") || name.eq_ignore_ascii_case("math"))
        && fragment.trim_end().ends_with("/>")
}

fn html_struck_tag_delta(fragment: &str) -> i8 {
    let tag = fragment.trim();
    let closing = tag.starts_with("</");
    let name = inline_html_tag_name(fragment);
    if !["del", "s", "strike"]
        .iter()
        .any(|struck| name.eq_ignore_ascii_case(struck))
    {
        return 0;
    }
    if closing {
        -1
    } else if tag.ends_with("/>") {
        0
    } else {
        1
    }
}

fn title_token_contains_digit(token: &str) -> bool {
    token.chars().any(|character| character.is_ascii_digit())
}

fn read_utf8_file(path: &Path, label: &str) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("{label} is absent or unreadable: {error}"))?;
    String::from_utf8(bytes).map_err(|error| format!("{label} is not valid UTF-8: {error}"))
}

fn resolve_candidate_tree(candidate_sha: &str) -> Result<String, String> {
    let commit_args = vec![
        "rev-parse".to_string(),
        "--verify".to_string(),
        format!("{candidate_sha}^{{commit}}"),
    ];
    let commit = capture_process_output("git", &commit_args, &[]).map_err(|error| error.message)?;
    let commit = String::from_utf8(commit)
        .map_err(|error| format!("git returned non-UTF-8 commit identity: {error}"))?;
    if commit.trim() != candidate_sha {
        return Err("candidate SHA did not resolve to itself as a commit".to_string());
    }
    let tree_args = vec!["rev-parse".to_string(), format!("{candidate_sha}^{{tree}}")];
    let tree = capture_process_output("git", &tree_args, &[]).map_err(|error| error.message)?;
    let tree = String::from_utf8(tree)
        .map_err(|error| format!("git returned non-UTF-8 tree identity: {error}"))?;
    let tree = tree.trim().to_string();
    if !valid_hex_digest(&tree, 40) {
        return Err("resolved candidate tree is not a full lowercase SHA".to_string());
    }
    Ok(tree)
}

fn write_admission_outputs(
    evaluation: &AdmissionEvaluation,
    receipt_path: &Path,
    admitted_notes_path: &Path,
) -> Result<(), String> {
    let receipt = admission_receipt(evaluation);
    if evaluation.violations.is_empty() {
        for path in [admitted_notes_path, receipt_path] {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("create {}: {error}", parent.display()))?;
            }
        }
        let notes = evaluation
            .notes_text
            .as_ref()
            .ok_or_else(|| "admission has no UTF-8 notes to copy".to_string())?;
        let receipt_text = pretty_json(&receipt)?;
        preflight_output_compatible(receipt_path, receipt_text.as_bytes(), "admission receipt")?;
        write_bytes_if_compatible(
            admitted_notes_path,
            notes.as_bytes(),
            "admitted release notes",
        )?;
        write_bytes_if_compatible(receipt_path, receipt_text.as_bytes(), "admission receipt")?;
    } else {
        let receipt_text = pretty_json(&receipt)?;
        write_bytes_if_compatible(receipt_path, receipt_text.as_bytes(), "admission receipt")?;
    }
    Ok(())
}

fn admission_receipt(evaluation: &AdmissionEvaluation) -> Value {
    let authority = evaluation.authority.as_ref();
    let admitted = evaluation.violations.is_empty();
    json!({
        "schema": ADMISSION_SCHEMA,
        "producer": "xtask github-release-notes admit",
        "status": if admitted { "admitted" } else { "rejected_pre_publication" },
        "version": authority.map(|value| value.version.clone()),
        "tag": authority.map(|value| value.tag.clone()),
        "target_commitish": authority.map(|value| value.target_commitish.clone()),
        "candidate_sha": authority.map(|value| value.candidate_sha.clone()),
        "candidate_tree": authority.map(|value| value.candidate_tree.clone()),
        "packet_sha256": authority.map(|value| value.packet_sha256.clone()),
        "notes_sha256": evaluation.notes_sha256,
        "notes_len": evaluation.notes_len,
        "prerelease": authority.map(|value| value.prerelease),
        "copy_acceptance_issues": authority.map(|value| value.copy_acceptance_issues.clone()).unwrap_or_default(),
        "admitted_notes_path": if admitted { Some(evaluation.admitted_notes_path.clone()) } else { None },
        "violations": evaluation.violations,
        "publication_mutation_attempted": false,
        "recovery": if admitted {
            "Pass only the immutable admitted-notes copy to the authorized release creation step, then verify the public GitHub readback before continuing distribution."
        } else {
            "Do not mutate GitHub. Repair or replace the release-notes packet and rerun admission in a fresh packet output before publication."
        },
        "non_claims": [
            "admission is not editorial approval",
            "packet row presence is structural validation, not proof of editorial substance",
            "admission does not create or authorize a GitHub Release",
            "a local --notes-file success is not public-body verification"
        ]
    })
}

#[derive(Default)]
struct AdmissionReadback {
    version: Option<String>,
    tag: Option<String>,
    target_commitish: Option<String>,
    candidate_sha: Option<String>,
    candidate_tree: Option<String>,
    prerelease: Option<bool>,
    packet_sha256: Option<String>,
    notes_sha256: Option<String>,
    notes_len: Option<u64>,
    admitted_notes_path: Option<String>,
    notes_text: Option<String>,
    violations: Vec<String>,
}

struct VerificationEvaluation {
    admission_tag: Option<String>,
    admission_target: Option<String>,
    admission_prerelease: Option<bool>,
    packet_sha256: Option<String>,
    expected_notes_sha256: Option<String>,
    expected_notes_len: Option<u64>,
    public_tag_object_target: Option<String>,
    public_body_sha256: Option<String>,
    public_body_len: Option<u64>,
    byte_exact_body_match: bool,
    violations: Vec<String>,
}

fn read_admission_receipt(admission_path: &Path) -> AdmissionReadback {
    let mut readback = AdmissionReadback::default();
    let mut violations = Vec::new();
    let admission_text = match read_utf8_file(admission_path, "release-notes admission receipt") {
        Ok(text) => Some(text),
        Err(error) => {
            violations.push(error);
            None
        }
    };
    let admission = admission_text.and_then(|text| match serde_json::from_str::<Value>(&text) {
        Ok(value) => Some(value),
        Err(error) => {
            violations.push(format!(
                "release-notes admission receipt is malformed JSON: {error}"
            ));
            None
        }
    });

    if let Some(admission) = admission {
        if string_field(&admission, "schema") != Some(ADMISSION_SCHEMA) {
            violations.push(format!(
                "release-notes admission receipt schema must be `{ADMISSION_SCHEMA}`"
            ));
        }
        if string_field(&admission, "status") != Some("admitted") {
            violations.push("release-notes admission receipt status is not admitted".to_string());
        }
        let receipt_violations_empty = admission
            .get("violations")
            .and_then(Value::as_array)
            .is_some_and(|listed| listed.is_empty());
        if !receipt_violations_empty {
            violations.push(
                "release-notes admission receipt does not retain an empty violation list"
                    .to_string(),
            );
        }
        let copy_acceptance_complete = admission
            .get("copy_acceptance_issues")
            .and_then(Value::as_array)
            .is_some_and(|issues| {
                issues.iter().all(Value::is_u64)
                    && REQUIRED_COPY_ACCEPTANCE_ISSUES.iter().all(|required| {
                        issues.iter().any(|issue| issue.as_u64() == Some(*required))
                    })
            });
        if !copy_acceptance_complete {
            violations.push(
                "release-notes admission receipt does not retain the required #1466/#1805 copy acceptance identities"
                    .to_string(),
            );
        }
        readback.version = string_field(&admission, "version").map(str::to_string);
        readback.tag = string_field(&admission, "tag").map(str::to_string);
        readback.target_commitish =
            string_field(&admission, "target_commitish").map(str::to_string);
        readback.candidate_sha = string_field(&admission, "candidate_sha").map(str::to_string);
        readback.candidate_tree = string_field(&admission, "candidate_tree").map(str::to_string);
        readback.prerelease = admission.get("prerelease").and_then(Value::as_bool);
        readback.packet_sha256 = string_field(&admission, "packet_sha256").map(str::to_string);
        readback.notes_sha256 = string_field(&admission, "notes_sha256").map(str::to_string);
        readback.notes_len = admission.get("notes_len").and_then(Value::as_u64);
        if readback.version.is_none()
            || readback.tag.is_none()
            || readback.target_commitish.is_none()
            || readback.candidate_sha.is_none()
            || readback.candidate_tree.is_none()
            || readback.prerelease.is_none()
            || readback.packet_sha256.is_none()
            || readback.notes_sha256.is_none()
            || readback.notes_len.is_none()
        {
            violations.push(
                "release-notes admission receipt is missing exact version, tag, target, candidate, prerelease, packet, or notes identity"
                    .to_string(),
            );
        }
        if let Some(version) = readback.version.as_deref() {
            if !valid_release_version(version) {
                violations.push(
                    "release-notes admission receipt version is not a supported release version"
                        .to_string(),
                );
            }
            let expected_tag = format!("v{version}");
            if readback.tag.as_deref() != Some(expected_tag.as_str()) {
                violations.push(
                    "release-notes admission receipt tag does not exactly match its version"
                        .to_string(),
                );
            }
            if valid_release_version(version)
                && readback.prerelease != Some(version.contains("-rc."))
            {
                violations.push(
                    "release-notes admission receipt prerelease bit does not match its version"
                        .to_string(),
                );
            }
        }
        for (label, value) in [
            ("target identity", readback.target_commitish.as_deref()),
            ("candidate SHA", readback.candidate_sha.as_deref()),
            ("candidate tree", readback.candidate_tree.as_deref()),
        ] {
            if value.is_some_and(|value| !valid_hex_digest(value, 40)) {
                violations.push(format!(
                    "release-notes admission receipt {label} is not a 40-character lowercase hex identity"
                ));
            }
        }
        if readback.target_commitish != readback.candidate_sha {
            violations.push(
                "release-notes admission receipt target identity differs from its candidate SHA"
                    .to_string(),
            );
        }
        for (label, value) in [
            ("packet digest", readback.packet_sha256.as_deref()),
            ("notes digest", readback.notes_sha256.as_deref()),
        ] {
            if value.is_some_and(|digest| !valid_hex_digest(digest, 64)) {
                violations.push(format!(
                    "release-notes admission receipt {label} is not a 64-character lowercase hex SHA-256"
                ));
            }
        }
        let admitted_path = admission
            .get("admitted_notes_path")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if admitted_path.is_empty()
            || admitted_path.chars().any(char::is_control)
            || Path::new(admitted_path)
                .components()
                .any(|part| matches!(part, Component::ParentDir))
        {
            violations.push(
                "release-notes admission receipt does not name an immutable admitted notes copy"
                    .to_string(),
            );
        } else {
            readback.admitted_notes_path = Some(admitted_path.to_string());
            match fs::read(admitted_path) {
                Ok(bytes) => {
                    let actual_digest = sha256_bytes(&bytes);
                    if Some(actual_digest.as_str()) != readback.notes_sha256.as_deref() {
                        violations.push(
                            "immutable admitted release-notes copy changed or no longer matches its receipt digest"
                                .to_string(),
                        );
                    }
                    if readback.notes_len != Some(bytes.len() as u64) {
                        violations.push(
                            "immutable admitted release-notes copy length no longer matches its receipt"
                                .to_string(),
                        );
                    }
                    match String::from_utf8(bytes) {
                        Ok(text) => {
                            violations.extend(validate_notes_text(&text).into_iter().map(
                                |violation| {
                                    format!("immutable admitted release-notes copy {violation}")
                                },
                            ));
                            if let (Some(version), Some(tag)) =
                                (readback.version.as_deref(), readback.tag.as_deref())
                                && !markdown_heading_binds_version(&text, version, tag)
                            {
                                violations.push(
                                    "immutable admitted release-notes copy no longer binds the first active whitespace field containing a digit in its release-title Markdown heading to the receipt version or tag"
                                        .to_string(),
                                );
                            }
                            readback.notes_text = Some(text);
                        }
                        Err(_) => violations.push(
                            "immutable admitted release-notes copy is no longer valid UTF-8"
                                .to_string(),
                        ),
                    }
                }
                Err(error) => violations.push(format!(
                    "immutable admitted release-notes copy is absent or unreadable: {error}"
                )),
            }
        }
    }
    readback.violations = violations;
    readback
}

fn evaluate_verification(
    admission_path: &Path,
    release_json_path: &Path,
    tag_object_path: &Path,
) -> VerificationEvaluation {
    let mut violations = Vec::new();
    let AdmissionReadback {
        tag: admission_tag,
        target_commitish: admission_target,
        prerelease: admission_prerelease,
        packet_sha256,
        notes_sha256: expected_notes_sha256,
        notes_len: expected_notes_len,
        notes_text: expected_notes_text,
        violations: admission_violations,
        ..
    } = read_admission_receipt(admission_path);
    violations.extend(admission_violations);

    let mut public_tag_object_target = None;
    let tag_object_text = match read_utf8_file(
        tag_object_path,
        "post-publication GitHub tag object readback",
    ) {
        Ok(text) => Some(text),
        Err(error) => {
            violations.push(error);
            None
        }
    };
    if let Some(text) = tag_object_text {
        let target = text.trim();
        if !valid_hex_digest(target, 40) {
            violations.push(
                "post-publication GitHub tag object readback is not a full lowercase commit SHA"
                    .to_string(),
            );
        } else {
            if let Some(expected) = admission_target.as_deref()
                && target != expected
            {
                violations.push(
                    "post-publication GitHub tag object target differs from the authorized candidate SHA"
                        .to_string(),
                );
            }
            public_tag_object_target = Some(target.to_string());
        }
    }

    let release_text = match read_utf8_file(release_json_path, "GitHub Release readback JSON") {
        Ok(text) => Some(text),
        Err(error) => {
            violations.push(error);
            None
        }
    };
    let release = release_text.and_then(|text| match serde_json::from_str::<Value>(&text) {
        Ok(value) => Some(value),
        Err(error) => {
            violations.push(format!(
                "GitHub Release readback is malformed JSON: {error}"
            ));
            None
        }
    });
    let mut public_body_sha256 = None;
    let mut public_body_len = None;
    let mut byte_exact_body_match = false;
    if let Some(release) = release {
        let body = release.get("body").and_then(Value::as_str);
        match body {
            Some(body) => {
                public_body_sha256 = Some(sha256_bytes(body.as_bytes()));
                public_body_len = Some(body.len() as u64);
                if body.trim().is_empty() {
                    violations.push(
                        "public GitHub Release body is empty or whitespace-only".to_string(),
                    );
                }
                if let Some(expected) = expected_notes_text.as_ref() {
                    byte_exact_body_match = body == expected;
                    if !byte_exact_body_match {
                        violations.push(
                            "public GitHub Release body does not match the authorized notes byte-for-byte"
                                .to_string(),
                        );
                    }
                }
            }
            None => violations.push(
                "public GitHub Release readback has no string `body`; post-publication copy is unverified"
                    .to_string(),
            ),
        }
        if string_field(&release, "tagName") != admission_tag.as_deref() {
            violations.push(
                "public GitHub Release tag differs from the authorized release tag".to_string(),
            );
        }
        if string_field(&release, "targetCommitish") != admission_target.as_deref() {
            violations.push(
                "public GitHub Release target identity differs from the authorized candidate SHA"
                    .to_string(),
            );
        }
        if bool_field(&release, "isDraft") != Some(false) {
            violations.push(
                "public GitHub Release readback is a draft or does not expose `isDraft: false`"
                    .to_string(),
            );
        }
        if bool_field(&release, "isPrerelease") != admission_prerelease {
            violations.push(
                "public GitHub Release prerelease state differs from the authorized packet"
                    .to_string(),
            );
        }
    }

    violations.sort();
    violations.dedup();
    VerificationEvaluation {
        admission_tag,
        admission_target,
        admission_prerelease,
        packet_sha256,
        expected_notes_sha256,
        expected_notes_len,
        public_tag_object_target,
        public_body_sha256,
        public_body_len,
        byte_exact_body_match,
        violations,
    }
}

fn verification_receipt(evaluation: &VerificationEvaluation) -> Value {
    let verified = evaluation.violations.is_empty();
    json!({
        "schema": VERIFICATION_SCHEMA,
        "producer": "xtask github-release-notes verify",
        "status": if verified { "verified" } else { "failed_public_verification" },
        "tag": evaluation.admission_tag,
        "target_commitish": evaluation.admission_target,
        "prerelease": evaluation.admission_prerelease,
        "packet_sha256": evaluation.packet_sha256,
        "expected_notes_sha256": evaluation.expected_notes_sha256,
        "expected_notes_len": evaluation.expected_notes_len,
        "public_tag_object_target": evaluation.public_tag_object_target,
        "public_body_sha256": evaluation.public_body_sha256,
        "public_body_len": evaluation.public_body_len,
        "byte_exact_body_match": evaluation.byte_exact_body_match,
        "violations": evaluation.violations,
        "publication_hold": !verified,
        "recovery": if verified {
            "Public GitHub Release copy matches the authorized bytes; continue only the separately authorized distribution sequence."
        } else {
            "Hold publication. Record the public state and obtain a corrective-release decision through the existing #1470 authority; do not automatically edit, retarget, retry, or roll back the public release."
        },
        "non_claims": [
            "verification is not editorial approval",
            "verification validates the local admission receipt's internal consistency but does not authenticate its producer",
            "release targetCommitish is release metadata consistency evidence, while the post-publication tag object readback is the target identity control",
            "verification does not prove assets, registry publication, marketplace publication, or installability",
            "a failed public verification is evidence for a corrective-release decision, not automatic rollback authority"
        ]
    })
}

fn string_field<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value.get(field).and_then(Value::as_str)
}

fn bool_field(value: &Value, field: &str) -> Option<bool> {
    value.get(field).and_then(Value::as_bool)
}

fn pretty_json(value: &Value) -> Result<String, String> {
    serde_json::to_string_pretty(value).map_err(|error| format!("serialize receipt: {error}"))
}

fn write_json_receipt(path: &Path, value: &Value) -> Result<(), String> {
    let text = pretty_json(value)?;
    write_bytes_if_compatible(path, text.as_bytes(), "JSON receipt")
}

fn preflight_output_compatible(path: &Path, bytes: &[u8], label: &str) -> Result<(), String> {
    match fs::read(path) {
        Ok(existing) if existing == bytes => Ok(()),
        Ok(_) => Err(format!(
            "refusing to replace existing {label}; use a fresh packet output"
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot inspect existing {label}: {error}")),
    }
}

fn verify_existing_output_compatible(path: &Path, bytes: &[u8], label: &str) -> Result<(), String> {
    match fs::read(path) {
        Ok(existing) if existing == bytes => Ok(()),
        Ok(_) => Err(format!(
            "refusing to replace existing {label}; use a fresh packet output"
        )),
        Err(error) => Err(format!("cannot inspect existing {label}: {error}")),
    }
}

fn write_bytes_if_compatible(path: &Path, bytes: &[u8], label: &str) -> Result<(), String> {
    match fs::read(path) {
        Ok(existing) if existing == bytes => return Ok(()),
        Ok(_) => {
            return Err(format!(
                "refusing to replace existing {label}; use a fresh packet output"
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot inspect existing {label}: {error}")),
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let temporary = write_temporary_output(path, bytes, label)?;
    match fs::hard_link(&temporary, path) {
        Ok(()) => {
            let _ = fs::remove_file(&temporary);
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&temporary);
            verify_existing_output_compatible(path, bytes, label)
        }
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(format!(
                "install {} without replacement: {error}",
                path.display()
            ))
        }
    }
}

fn write_temporary_output(path: &Path, bytes: &[u8], label: &str) -> Result<PathBuf, String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if path.file_name().is_none() {
        return Err(format!(
            "{label} path `{}` does not name a file",
            path.display()
        ));
    }
    for attempt in 0..100u64 {
        let counter = TEMP_OUTPUT_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(
            ".ripr-release-output.{}.{}.{}.tmp",
            std::process::id(),
            counter,
            attempt
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    let _ = fs::remove_file(&temporary);
                    return Err(format!("stage {label} in {}: {error}", temporary.display()));
                }
                return Ok(temporary);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(format!("stage {label} in {}: {error}", temporary.display()));
            }
        }
    }
    Err(format!(
        "cannot allocate a unique staging path for {label} near {}",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reports::release_server::sha256_bytes;

    const VERSION: &str = "0.11.0";
    const TAG: &str = "v0.11.0";
    const CANDIDATE: &str = "1111111111111111111111111111111111111111";
    const TREE: &str = "2222222222222222222222222222222222222222";

    fn write_test_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            assert!(fs::create_dir_all(parent).is_ok(), "create test directory");
        }
        assert!(fs::write(path, bytes).is_ok(), "write test file");
    }

    fn test_json_value(text: &str) -> Value {
        let parsed: Result<Value, _> = serde_json::from_str(text);
        assert!(parsed.is_ok(), "test JSON must parse");
        parsed.unwrap_or_else(|_| serde_json::json!({}))
    }

    fn positive_notes() -> String {
        "# ripr 0.11.0\n\nStatic mutation-exposure analyzer update with documented compatibility boundaries.\n\nCompatibility: existing Rust workspace inputs remain subject to the documented static-evidence limits.\n".to_string()
    }

    fn packet_text() -> &'static str {
        "{\"schema\":\"ripr.test_note_packet.v1\",\"accepted\":true}\n"
    }

    fn authority_json(notes_sha256: &str) -> String {
        authority_json_for(VERSION, TAG, false, notes_sha256)
    }

    fn authority_json_for(
        version: &str,
        tag: &str,
        prerelease: bool,
        notes_sha256: &str,
    ) -> String {
        serde_json::json!({
            "schema": AUTHORITY_SCHEMA,
            "authority_issue": 1469,
            "version": version,
            "tag": tag,
            "target_commitish": CANDIDATE,
            "candidate_sha": CANDIDATE,
            "candidate_tree": TREE,
            "packet_sha256": sha256_bytes(packet_text().as_bytes()),
            "notes_sha256": notes_sha256,
            "prerelease": prerelease,
            "copy_acceptance_issues": [1466, 1805],
            "shipped_product": ["ripr is a static mutation-exposure analyzer for Rust workspaces."],
            "compatibility": ["Existing Rust workspace inputs remain within documented static-evidence boundaries."],
            "non_claims": ["This packet does not claim runtime mutation outcomes or editorial approval automation."]
        })
        .to_string()
    }

    fn resolver_ok(_candidate: &str) -> Result<String, String> {
        Ok(TREE.to_string())
    }

    fn remote_target_ok(_repository: &str, _tag: &str) -> Result<String, String> {
        Ok(CANDIDATE.to_string())
    }

    fn admission_fixture(
        name: &str,
        notes: &[u8],
        authority: &str,
    ) -> (PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
        let root = crate::tests::temp_dir(name);
        let authority_path = root.join("authority.json");
        let packet_path = root.join("note-packet.json");
        let notes_path = root.join("release-notes.md");
        let receipt_path = root.join("admission.json");
        let admitted_path = root.join("admitted-release-notes.md");
        write_test_file(&authority_path, authority.as_bytes());
        write_test_file(&packet_path, packet_text().as_bytes());
        write_test_file(&notes_path, notes);
        (
            authority_path,
            packet_path,
            notes_path,
            receipt_path,
            admitted_path,
        )
    }

    fn evaluate_positive_or_negative(
        name: &str,
        notes: &[u8],
        authority: &str,
    ) -> (AdmissionEvaluation, PathBuf) {
        let (authority_path, packet_path, notes_path, _receipt_path, admitted_path) =
            admission_fixture(name, notes, authority);
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted_path).unwrap_or_default(),
            &mut resolver_ok,
        );
        (evaluation, admitted_path)
    }

    #[test]
    fn admission_accepts_exact_packet_bound_notes() {
        let notes = positive_notes();
        let authority = authority_json(&sha256_bytes(notes.as_bytes()));
        let (evaluation, _admitted_path) =
            evaluate_positive_or_negative("notes-admission-positive", notes.as_bytes(), &authority);
        assert!(
            evaluation.violations.is_empty(),
            "{:?}",
            evaluation.violations
        );
        let receipt = admission_receipt(&evaluation);
        assert_eq!(receipt["status"], "admitted");
        assert_eq!(receipt["notes_sha256"], sha256_bytes(notes.as_bytes()));
    }

    #[test]
    fn admission_accepts_prerelease_candidate_bound_notes() {
        let notes = "# ripr v0.11.0-rc.1\n\nStatic mutation-exposure analyzer release candidate with documented compatibility boundaries.\n".to_string();
        let authority = authority_json_for(
            "0.11.0-rc.1",
            "v0.11.0-rc.1",
            true,
            &sha256_bytes(notes.as_bytes()),
        );
        let (evaluation, _admitted_path) = evaluate_positive_or_negative(
            "notes-admission-prerelease-positive",
            notes.as_bytes(),
            &authority,
        );
        assert!(
            evaluation.violations.is_empty(),
            "{:?}",
            evaluation.violations
        );
        let receipt = admission_receipt(&evaluation);
        assert_eq!(receipt["status"], "admitted");
        assert_eq!(receipt["prerelease"], true);
    }

    #[test]
    fn admission_rejects_discriminating_bad_inputs() {
        let good = positive_notes();
        let wrong_digest = "4444444444444444444444444444444444444444444444444444444444444444";
        let whitespace = "  \n\t".to_string();
        let placeholder = good.replace("Compatibility", "TODO Compatibility");
        let unresolved_template = good.replace("0.11.0", "<version>");
        let unresolved_spaced_template = good.replace("0.11.0", "{{ version }}");
        let wrong_version = good.replace("0.11.0", "0.10.0");
        let wrong_title_compatibility_subheading =
            "# ripr v0.10.0\n\n## Upgrading to v0.11.0\n\nCompatibility notes.\n".to_string();
        let incidental_title_version =
            "# ripr v0.10.0 (upgrade to v0.11.0)\n\nCompatibility notes.\n".to_string();
        let struck_title_version =
            "# ripr v0.10.0 ~~v0.11.0~~\n\nCompatibility notes.\n".to_string();
        let image_alt_title_version =
            "# ripr ![v0.11.0](badge.png) v0.10.0\n\nCompatibility notes.\n".to_string();
        let alt_only_title_version =
            "# ripr ![v0.11.0](badge.png)\n\nCompatibility notes.\n".to_string();
        let badge_spliced_title_version =
            "# ripr v0.11.![badge](badge.png)0\n\nCompatibility notes.\n".to_string();
        let html_image_spliced_title_version =
            "# ripr v0.11.<img src=\"badge.png\">0\n\nCompatibility notes.\n".to_string();
        let html_break_spliced_title_version =
            "# ripr v0.11.<br>0\n\nCompatibility notes.\n".to_string();
        let struck_spliced_title_version =
            "# ripr v0.11.~~x~~0\n\nCompatibility notes.\n".to_string();
        let svg_tooltip_title_version =
            "# ripr <svg><title>v0.11.0</title></svg>v0.10.0\n\nCompatibility notes.\n".to_string();
        let quoted_hidden_tooltip_version =
            "# ripr <span title=\"tooltip hidden \">v0.10.0</span> (upgrade to v0.11.0)\n\nCompatibility notes.\n".to_string();
        let inline_markup_spliced_version =
            "# ripr v0.11.<!-- splice -->0\n\nCompatibility notes.\n".to_string();
        let bold_prerelease_suffixed_version =
            "# ripr **v0.11.0**-rc.1\n\nCompatibility notes.\n".to_string();
        let suffixed_version = good.replace("0.11.0", "0.11.0-hotfix");
        let improperly_formatted_heading = good.replacen("# ripr", "#ripr", 1);
        for (name, notes, authority, expected) in [
            (
                "whitespace",
                whitespace.clone(),
                authority_json(&sha256_bytes(whitespace.as_bytes())),
                "whitespace-only",
            ),
            (
                "placeholder",
                placeholder.clone(),
                authority_json(&sha256_bytes(placeholder.as_bytes())),
                "unresolved placeholder",
            ),
            (
                "unresolved-template",
                unresolved_template.clone(),
                authority_json(&sha256_bytes(unresolved_template.as_bytes())),
                "unresolved placeholder",
            ),
            (
                "unresolved-spaced-template",
                unresolved_spaced_template.clone(),
                authority_json(&sha256_bytes(unresolved_spaced_template.as_bytes())),
                "unresolved placeholder",
            ),
            (
                "wrong-version",
                wrong_version.clone(),
                authority_json(&sha256_bytes(wrong_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "wrong-title-compatibility-subheading",
                wrong_title_compatibility_subheading.clone(),
                authority_json(&sha256_bytes(
                    wrong_title_compatibility_subheading.as_bytes(),
                )),
                "Markdown heading",
            ),
            (
                "incidental-title-version",
                incidental_title_version.clone(),
                authority_json(&sha256_bytes(incidental_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "struck-title-version",
                struck_title_version.clone(),
                authority_json(&sha256_bytes(struck_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "image-alt-title-version",
                image_alt_title_version.clone(),
                authority_json(&sha256_bytes(image_alt_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "alt-only-title-version",
                alt_only_title_version.clone(),
                authority_json(&sha256_bytes(alt_only_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "badge-spliced-title-version",
                badge_spliced_title_version.clone(),
                authority_json(&sha256_bytes(badge_spliced_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "html-image-spliced-title-version",
                html_image_spliced_title_version.clone(),
                authority_json(&sha256_bytes(html_image_spliced_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "html-break-spliced-title-version",
                html_break_spliced_title_version.clone(),
                authority_json(&sha256_bytes(html_break_spliced_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "struck-spliced-title-version",
                struck_spliced_title_version.clone(),
                authority_json(&sha256_bytes(struck_spliced_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "svg-tooltip-title-version",
                svg_tooltip_title_version.clone(),
                authority_json(&sha256_bytes(svg_tooltip_title_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "quoted-hidden-tooltip-version",
                quoted_hidden_tooltip_version.clone(),
                authority_json(&sha256_bytes(quoted_hidden_tooltip_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "inline-markup-spliced-version",
                inline_markup_spliced_version.clone(),
                authority_json(&sha256_bytes(inline_markup_spliced_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "bold-prerelease-suffixed-version",
                bold_prerelease_suffixed_version.clone(),
                authority_json(&sha256_bytes(bold_prerelease_suffixed_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "suffixed-version",
                suffixed_version.clone(),
                authority_json(&sha256_bytes(suffixed_version.as_bytes())),
                "Markdown heading",
            ),
            (
                "improperly-formatted-heading",
                improperly_formatted_heading.clone(),
                authority_json(&sha256_bytes(improperly_formatted_heading.as_bytes())),
                "Markdown heading",
            ),
            (
                "stale-digest",
                good.clone(),
                authority_json(wrong_digest),
                "notes digest",
            ),
        ] {
            let (evaluation, _) = evaluate_positive_or_negative(
                &format!("notes-admission-{name}"),
                notes.as_bytes(),
                &authority,
            );
            assert!(
                evaluation
                    .violations
                    .iter()
                    .any(|violation| violation.contains(expected)),
                "{name}: {:?} missing {expected}",
                evaluation.violations
            );
        }
    }

    #[test]
    fn admission_rejects_missing_notes_candidate_and_packet_defects() {
        let good = positive_notes();
        let digest = sha256_bytes(good.as_bytes());
        let root = crate::tests::temp_dir("notes-admission-missing-file");
        let authority_path = root.join("authority.json");
        let packet_path = root.join("note-packet.json");
        let missing_notes = root.join("missing.md");
        write_test_file(&authority_path, authority_json(&digest).as_bytes());
        write_test_file(&packet_path, packet_text().as_bytes());
        let missing_file = evaluate_admission(
            &authority_path,
            &packet_path,
            &missing_notes,
            admission_receipt_path(&root.join("admitted.md")).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(
            missing_file
                .violations
                .iter()
                .any(|violation| violation.contains("absent or unreadable"))
        );

        let (authority_path, packet_path, notes_path, _receipt, admitted) = admission_fixture(
            "notes-admission-packet-digest-mismatch",
            good.as_bytes(),
            &authority_json(&digest),
        );
        write_test_file(
            &packet_path,
            b"{\"schema\":\"ripr.test_note_packet.v1\",\"accepted\":false}\n",
        );
        let packet_mismatch = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(
            packet_mismatch
                .violations
                .iter()
                .any(|violation| violation.contains("packet bytes do not match"))
        );

        let mut packet: Value = test_json_value(&authority_json(&digest));
        packet["target_commitish"] = serde_json::json!("9999999999999999999999999999999999999999");
        let (evaluation, _) = evaluate_positive_or_negative(
            "notes-admission-target-mismatch",
            good.as_bytes(),
            &packet.to_string(),
        );
        assert!(
            evaluation
                .violations
                .iter()
                .any(|violation| violation.contains("target identity differs"))
        );

        let rc_notes = "# ripr v0.11.0-rc.1\n\nRelease-candidate notes with documented compatibility boundaries.\n";
        let mismatched_prerelease = authority_json_for(
            "0.11.0-rc.1",
            "v0.11.0-rc.1",
            false,
            &sha256_bytes(rc_notes.as_bytes()),
        );
        let (evaluation, _) = evaluate_positive_or_negative(
            "notes-admission-prerelease-bit-mismatch",
            rc_notes.as_bytes(),
            &mismatched_prerelease,
        );
        assert!(
            evaluation
                .violations
                .iter()
                .any(|violation| violation.contains("prerelease bit"))
        );

        let mut packet: Value = test_json_value(&authority_json(&digest));
        packet["copy_acceptance_issues"] = serde_json::json!([1466]);
        let (evaluation, _) = evaluate_positive_or_negative(
            "notes-admission-missing-copy-acceptance",
            good.as_bytes(),
            &packet.to_string(),
        );
        assert!(
            evaluation
                .violations
                .iter()
                .any(|violation| violation.contains("#1805"))
        );

        let mut packet: Value = test_json_value(&authority_json(&digest));
        packet["compatibility"] = serde_json::json!([]);
        let (evaluation, _) = evaluate_positive_or_negative(
            "notes-admission-empty-compatibility-packet",
            good.as_bytes(),
            &packet.to_string(),
        );
        assert!(
            evaluation
                .violations
                .iter()
                .any(|violation| violation.contains("non-empty compatibility"))
        );

        let mut packet: Value = test_json_value(&authority_json(&digest));
        packet["compatibility"] = serde_json::json!(["Existing inputs remain supported.", " \n\t"]);
        let (evaluation, _) = evaluate_positive_or_negative(
            "notes-admission-whitespace-compatibility-entry",
            good.as_bytes(),
            &packet.to_string(),
        );
        assert!(
            evaluation
                .violations
                .iter()
                .any(|violation| violation.contains("whitespace-only entry"))
        );

        let (authority_path, packet_path, notes_path, _receipt, admitted) = admission_fixture(
            "notes-admission-tree-mismatch",
            good.as_bytes(),
            &authority_json(&digest),
        );
        let mut wrong_tree =
            |_candidate: &str| Ok("5555555555555555555555555555555555555555".to_string());
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted).unwrap_or_default(),
            &mut wrong_tree,
        );
        assert!(
            evaluation
                .violations
                .iter()
                .any(|violation| violation.contains("candidate tree"))
        );
    }

    fn release_json(body: &str) -> String {
        serde_json::json!({
            "tagName": TAG,
            "targetCommitish": CANDIDATE,
            "isDraft": false,
            "isPrerelease": false,
            "body": body,
            "url": "https://github.com/EffortlessMetrics/ripr/releases/tag/v0.11.0"
        })
        .to_string()
    }

    fn write_tag_object_fixture(root: &Path, target: &str) -> PathBuf {
        let path = root.join("tag-object.sha");
        write_test_file(&path, format!("{target}\n").as_bytes());
        path
    }

    fn write_valid_admission_fixture(
        name: &str,
        version: &str,
        tag: &str,
        prerelease: bool,
        notes: &str,
    ) -> (PathBuf, PathBuf) {
        let authority =
            authority_json_for(version, tag, prerelease, &sha256_bytes(notes.as_bytes()));
        let (authority_path, packet_path, notes_path, admission_path, admitted_path) =
            admission_fixture(name, notes.as_bytes(), &authority);
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted_path).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(
            evaluation.violations.is_empty(),
            "{name}: {:?}",
            evaluation.violations
        );
        assert!(
            write_admission_outputs(&evaluation, &admission_path, &admitted_path).is_ok(),
            "write admitted notes fixture"
        );
        (admission_path, admitted_path)
    }

    #[test]
    fn create_invokes_transport_with_exact_admitted_copy_and_identity() {
        let notes = positive_notes();
        let (admission_path, _admitted_path) = write_valid_admission_fixture(
            "notes-create-positive-input",
            VERSION,
            TAG,
            false,
            &notes,
        );
        let readback = read_admission_receipt(&admission_path);
        assert!(readback.violations.is_empty(), "{:?}", readback.violations);
        let mut remote_probe = None;
        let mut transport_args = None;
        let mut transport_input = None;
        let result = create_github_release_with_runner(
            &readback,
            RELEASE_REPOSITORY,
            |repository, tag| {
                remote_probe = Some((repository.to_string(), tag.to_string()));
                remote_target_ok(repository, tag)
            },
            |args, input| {
                transport_args = Some(args.to_vec());
                transport_input = Some(input.to_vec());
                Ok(())
            },
        );
        assert!(
            result.is_ok(),
            "valid admission should reach mock transport"
        );
        assert_eq!(
            remote_probe,
            Some((RELEASE_REPOSITORY.to_string(), TAG.to_string()))
        );
        assert!(transport_args.is_some(), "mock transport did not run");
        let transport_args = transport_args.unwrap_or_else(Vec::new);
        assert_eq!(transport_args[0..3], ["release", "create", TAG]);
        let repo_flag = transport_args
            .iter()
            .position(|argument| argument == "--repo");
        assert!(repo_flag.is_some(), "missing repo argument");
        let repo_flag = repo_flag.unwrap_or(0);
        let expected_repo = format!("github.com/{RELEASE_REPOSITORY}");
        assert_eq!(
            transport_args.get(repo_flag + 1).map(String::as_str),
            Some(expected_repo.as_str())
        );
        assert!(transport_args.contains(&"--verify-tag".to_string()));
        assert!(transport_args.contains(&"--target".to_string()));
        assert!(transport_args.contains(&CANDIDATE.to_string()));
        assert!(transport_args.contains(&"--title".to_string()));
        assert!(transport_args.contains(&format!("ripr {VERSION}")));
        assert!(!transport_args.contains(&"--prerelease".to_string()));
        let notes_flag = transport_args
            .iter()
            .position(|argument| argument == "--notes-file");
        assert!(notes_flag.is_some(), "missing notes-file argument");
        let notes_flag = notes_flag.unwrap_or(0);
        assert_eq!(
            transport_args.get(notes_flag + 1).map(String::as_str),
            Some("-")
        );
        assert_eq!(transport_input, Some(notes.into_bytes()));
    }

    #[test]
    fn create_refuses_missing_or_substituted_remote_tag_before_transport() {
        let notes = positive_notes();
        let (admission_path, _admitted_path) = write_valid_admission_fixture(
            "notes-create-remote-tag-input",
            VERSION,
            TAG,
            false,
            &notes,
        );
        let readback = read_admission_receipt(&admission_path);
        assert!(readback.violations.is_empty(), "{:?}", readback.violations);

        let mut transport_attempted = false;
        let missing = create_github_release_with_runner(
            &readback,
            RELEASE_REPOSITORY,
            |_repository, _tag| Err("tag missing".to_string()),
            |_args, _input| {
                transport_attempted = true;
                Ok(())
            },
        );
        assert!(missing.is_err(), "missing tag must refuse creation");
        assert!(
            missing
                .err()
                .unwrap_or_default()
                .contains("exact existing tag target cannot be verified"),
            "missing-tag error must name the failed preflight"
        );
        assert!(!transport_attempted, "missing tag must not mutate");

        let substituted = create_github_release_with_runner(
            &readback,
            RELEASE_REPOSITORY,
            |_repository, _tag| Ok("9999999999999999999999999999999999999999".to_string()),
            |_args, _input| {
                transport_attempted = true;
                Ok(())
            },
        );
        assert!(
            substituted.is_err(),
            "substituted tag target must refuse creation"
        );
        assert!(
            substituted
                .err()
                .unwrap_or_default()
                .contains("not authorized candidate"),
            "substitution error must name the authorized candidate mismatch"
        );
        assert!(!transport_attempted, "substituted tag must not mutate");
    }

    #[test]
    fn create_marks_prerelease_and_refuses_invalid_copy_before_transport() {
        let rc_notes = "# ripr v0.11.0-rc.1\n\nRelease-candidate notes with documented compatibility boundaries.\n";
        let (rc_admission_path, _rc_admitted_path) = write_valid_admission_fixture(
            "notes-create-prerelease-input",
            "0.11.0-rc.1",
            "v0.11.0-rc.1",
            true,
            rc_notes,
        );
        let rc_readback = read_admission_receipt(&rc_admission_path);
        let mut transport_args = None;
        let result = create_github_release_with_runner(
            &rc_readback,
            RELEASE_REPOSITORY,
            remote_target_ok,
            |args, _input| {
                transport_args = Some(args.to_vec());
                Ok(())
            },
        );
        assert!(result.is_ok(), "valid prerelease admission should create");
        assert!(
            transport_args
                .unwrap_or_else(Vec::new)
                .contains(&"--prerelease".to_string()),
            "prerelease bit must reach the transport"
        );

        let notes = positive_notes();
        let (admission_path, admitted_path) = write_valid_admission_fixture(
            "notes-create-mutated-copy-input",
            VERSION,
            TAG,
            false,
            &notes,
        );
        assert!(
            fs::write(&admitted_path, format!("{notes}\nmutated\n")).is_ok(),
            "mutate admitted notes fixture"
        );
        let readback = read_admission_receipt(&admission_path);
        let mut transport_attempted = false;
        let result = create_github_release_with_runner(
            &readback,
            RELEASE_REPOSITORY,
            remote_target_ok,
            |_args, _input| {
                transport_attempted = true;
                Ok(())
            },
        );
        assert!(result.is_err(), "mutated copy must refuse creation");
        assert!(
            !transport_attempted,
            "remote mutation must not be attempted"
        );

        let (valid_admission_path, _) = write_valid_admission_fixture(
            "notes-create-wrong-repository-input",
            VERSION,
            TAG,
            false,
            &notes,
        );
        let valid_readback = read_admission_receipt(&valid_admission_path);
        let result = create_github_release_with_runner(
            &valid_readback,
            "example/not-ripr",
            remote_target_ok,
            |_args, _input| {
                transport_attempted = true;
                Ok(())
            },
        );
        assert!(result.is_err(), "wrong repository must refuse creation");
        assert!(!transport_attempted, "wrong repository must not mutate");
    }

    #[test]
    fn verifier_accepts_byte_exact_public_readback() {
        let root = crate::tests::temp_dir("notes-verify-positive");
        let notes = positive_notes();
        let authority = authority_json(&sha256_bytes(notes.as_bytes()));
        let (authority_path, packet_path, notes_path, admission_path, admitted_path) =
            admission_fixture("notes-verify-positive-input", notes.as_bytes(), &authority);
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted_path).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(
            write_admission_outputs(&evaluation, &admission_path, &admitted_path).is_ok(),
            "write admitted notes fixture"
        );
        let release_path = root.join("release.json");
        let mock_published_body_result = fs::read_to_string(&admitted_path);
        assert!(
            mock_published_body_result.is_ok(),
            "mock transport must read the admitted copy"
        );
        let mock_published_body = mock_published_body_result.unwrap_or_default();
        assert_eq!(mock_published_body, notes);
        write_test_file(&release_path, release_json(&mock_published_body).as_bytes());
        let tag_object_path = write_tag_object_fixture(&root, CANDIDATE);
        let verification = evaluate_verification(&admission_path, &release_path, &tag_object_path);
        assert!(
            verification.violations.is_empty(),
            "{:?}",
            verification.violations
        );
        let receipt = verification_receipt(&verification);
        assert_eq!(receipt["status"], "verified");
        assert_eq!(receipt["byte_exact_body_match"], true);
    }

    #[test]
    fn verifier_rejects_missing_or_substituted_post_publication_tag_object() {
        let notes = positive_notes();
        let (admission_path, _admitted_path) = write_valid_admission_fixture(
            "notes-verify-tag-object-input",
            VERSION,
            TAG,
            false,
            &notes,
        );
        let root = crate::tests::temp_dir("notes-verify-tag-object-substitution");
        let release_path = root.join("release.json");
        write_test_file(&release_path, release_json(&notes).as_bytes());
        let substituted_tag_object =
            write_tag_object_fixture(&root, "9999999999999999999999999999999999999999");
        let verification =
            evaluate_verification(&admission_path, &release_path, &substituted_tag_object);
        assert!(
            verification
                .violations
                .iter()
                .any(|violation| violation.contains("tag object target differs")),
            "tag-object substitution must fail even when release metadata matches: {:?}",
            verification.violations
        );

        let missing_tag_object = root.join("missing-tag-object.sha");
        let missing = evaluate_verification(&admission_path, &release_path, &missing_tag_object);
        assert!(
            missing
                .violations
                .iter()
                .any(|violation| violation.contains("tag object readback is absent or unreadable")),
            "missing tag-object proof must fail closed: {:?}",
            missing.violations
        );

        let malformed_root = crate::tests::temp_dir("notes-verify-tag-object-malformed");
        let malformed_tag_object = write_tag_object_fixture(&malformed_root, "not-a-commit-sha");
        let malformed =
            evaluate_verification(&admission_path, &release_path, &malformed_tag_object);
        assert!(
            malformed
                .violations
                .iter()
                .any(|violation| violation.contains("is not a full lowercase commit SHA")),
            "malformed tag-object proof must fail closed: {:?}",
            malformed.violations
        );
    }

    #[test]
    fn verifier_rejects_missing_empty_truncated_and_substituted_public_copy() {
        let notes = positive_notes();
        let authority = authority_json(&sha256_bytes(notes.as_bytes()));
        let (authority_path, packet_path, notes_path, admission_path, admitted_path) =
            admission_fixture("notes-verify-negative-input", notes.as_bytes(), &authority);
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted_path).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(
            write_admission_outputs(&evaluation, &admission_path, &admitted_path).is_ok(),
            "write admitted notes fixture"
        );

        for (name, release_json, expected) in [
            (
                "missing-body",
                serde_json::json!({
                    "tagName": TAG,
                    "targetCommitish": CANDIDATE,
                    "isDraft": false,
                    "isPrerelease": false
                })
                .to_string(),
                "no string `body`",
            ),
            (
                "empty-body",
                release_json(" \n\t"),
                "empty or whitespace-only",
            ),
            (
                "truncated-body",
                release_json(&notes[..notes.len().saturating_sub(4)]),
                "does not match the authorized notes byte-for-byte",
            ),
            (
                "tag-substitution",
                release_json(&notes).replace(TAG, "v0.10.0"),
                "tag differs",
            ),
            (
                "ref-substitution",
                release_json(&notes).replace(CANDIDATE, "9999999999999999999999999999999999999999"),
                "target identity differs",
            ),
        ] {
            let root = crate::tests::temp_dir(&format!("notes-verify-{name}"));
            let release_path = root.join("release.json");
            write_test_file(&release_path, release_json.as_bytes());
            let tag_object_path = write_tag_object_fixture(&root, CANDIDATE);
            let verification =
                evaluate_verification(&admission_path, &release_path, &tag_object_path);
            assert!(
                verification
                    .violations
                    .iter()
                    .any(|violation| violation.contains(expected)),
                "{name}: {:?} missing {expected}",
                verification.violations
            );
        }
    }

    #[test]
    fn verifier_rejects_internally_invalid_admission_identity() {
        let notes = positive_notes();
        let authority = authority_json(&sha256_bytes(notes.as_bytes()));
        let (authority_path, packet_path, notes_path, admission_path, admitted_path) =
            admission_fixture(
                "notes-verify-invalid-admission-identity",
                notes.as_bytes(),
                &authority,
            );
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted_path).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(
            write_admission_outputs(&evaluation, &admission_path, &admitted_path).is_ok(),
            "write admitted notes fixture"
        );
        let admission_text_result = fs::read_to_string(&admission_path);
        assert!(admission_text_result.is_ok(), "read admission fixture");
        let admission_text = admission_text_result.unwrap_or_default();
        let mut admission = test_json_value(&admission_text);
        admission["target_commitish"] = serde_json::json!("main");
        let serialized_result = serde_json::to_string_pretty(&admission);
        assert!(serialized_result.is_ok(), "serialize admission fixture");
        let serialized = serialized_result.unwrap_or_default();
        assert!(
            fs::write(&admission_path, serialized).is_ok(),
            "mutate admission fixture"
        );
        let root = crate::tests::temp_dir("notes-verify-invalid-admission-release");
        let release_path = root.join("release.json");
        write_test_file(
            &release_path,
            release_json(&notes).replace(CANDIDATE, "main").as_bytes(),
        );
        let tag_object_path = write_tag_object_fixture(&root, CANDIDATE);
        let verification = evaluate_verification(&admission_path, &release_path, &tag_object_path);
        assert!(
            verification
                .violations
                .iter()
                .any(|violation| violation.contains("admission receipt target identity")),
            "{:?}",
            verification.violations
        );
    }

    #[test]
    fn rejected_admission_retains_receipt_without_admitted_copy() {
        let whitespace = " \n\t".to_string();
        let authority = authority_json(&sha256_bytes(whitespace.as_bytes()));
        let (authority_path, packet_path, notes_path, receipt_path, admitted_path) =
            admission_fixture(
                "notes-admission-rejected-output",
                whitespace.as_bytes(),
                &authority,
            );
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted_path).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(!evaluation.violations.is_empty());
        assert!(
            write_admission_outputs(&evaluation, &receipt_path, &admitted_path).is_ok(),
            "write rejection receipt"
        );
        assert!(receipt_path.exists(), "rejection receipt retained");
        assert!(
            !admitted_path.exists(),
            "rejected admission must not create a publishable copy"
        );
    }

    #[test]
    fn verifier_and_create_revalidate_copy_semantics_not_only_matching_digests() {
        let notes = positive_notes();
        let (admission_path, admitted_path) = write_valid_admission_fixture(
            "notes-semantically-substituted-copy-input",
            VERSION,
            TAG,
            false,
            &notes,
        );
        let whitespace = " \n\t";
        assert!(
            fs::write(&admitted_path, whitespace).is_ok(),
            "replace admitted copy with whitespace"
        );
        let admission_text_result = fs::read_to_string(&admission_path);
        assert!(admission_text_result.is_ok(), "read admission fixture");
        let mut admission = test_json_value(&admission_text_result.unwrap_or_default());
        admission["notes_sha256"] = serde_json::json!(sha256_bytes(whitespace.as_bytes()));
        admission["notes_len"] = serde_json::json!(whitespace.len());
        let serialized_result = serde_json::to_string_pretty(&admission);
        assert!(serialized_result.is_ok(), "serialize admission fixture");
        assert!(
            fs::write(&admission_path, serialized_result.unwrap_or_default()).is_ok(),
            "bind mutated receipt to the whitespace digest"
        );

        let readback = read_admission_receipt(&admission_path);
        assert!(
            readback
                .violations
                .iter()
                .any(|violation| violation.contains("whitespace-only")),
            "digest-matched whitespace must still be rejected: {:?}",
            readback.violations
        );
        let mut transport_attempted = false;
        let create_result = create_github_release_with_runner(
            &readback,
            RELEASE_REPOSITORY,
            remote_target_ok,
            |_args, _input| {
                transport_attempted = true;
                Ok(())
            },
        );
        assert!(create_result.is_err(), "whitespace copy must not create");
        assert!(
            !transport_attempted,
            "remote mutation must not be attempted"
        );

        let root = crate::tests::temp_dir("notes-semantically-substituted-copy-release");
        let release_path = root.join("release.json");
        write_test_file(&release_path, release_json(whitespace).as_bytes());
        let tag_object_path = write_tag_object_fixture(&root, CANDIDATE);
        let verification = evaluate_verification(&admission_path, &release_path, &tag_object_path);
        assert!(
            verification
                .violations
                .iter()
                .any(|violation| violation.contains("whitespace-only")),
            "verification must retain the admission failure: {:?}",
            verification.violations
        );
    }

    #[test]
    fn output_paths_reject_input_or_output_collision() {
        let root = crate::tests::temp_dir("notes-output-path-collisions");
        let input = root.join("input.md");
        let receipt = root.join("receipt.json");
        let admitted = root.join("admitted.md");
        assert!(
            validate_distinct_output_paths(&[&input], &[&receipt, &admitted]).is_ok(),
            "distinct input/output paths"
        );
        assert!(
            validate_distinct_output_paths(&[&input], &[&input]).is_err(),
            "output replacing input"
        );
        assert!(
            validate_distinct_output_paths(&[&input], &[&receipt, &receipt]).is_err(),
            "duplicate outputs"
        );

        #[cfg(unix)]
        {
            let real_directory = root.join("real");
            assert!(
                fs::create_dir_all(&real_directory).is_ok(),
                "create symlink target directory"
            );
            let alias_directory = root.join("alias");
            assert!(
                std::os::unix::fs::symlink(&real_directory, &alias_directory).is_ok(),
                "create directory symlink"
            );
            let direct_output = real_directory.join("same-output.json");
            let aliased_output = alias_directory.join("same-output.json");
            assert!(
                validate_distinct_output_paths(&[&input], &[&direct_output, &aliased_output])
                    .is_err(),
                "symlinked output destinations must collide"
            );
        }
    }

    #[test]
    fn rejected_admission_retains_receipt_when_copy_parent_is_not_a_directory() {
        let whitespace = " \n\t".to_string();
        let authority = authority_json(&sha256_bytes(whitespace.as_bytes()));
        let (authority_path, packet_path, notes_path, _unused_receipt, unused_admitted) =
            admission_fixture(
                "notes-admission-rejected-blocked-copy-parent",
                whitespace.as_bytes(),
                &authority,
            );
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&unused_admitted).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(!evaluation.violations.is_empty());

        let output_root = crate::tests::temp_dir("notes-admission-rejected-blocked-copy-output");
        let blocking_parent = output_root.join("not-a-directory");
        write_test_file(&blocking_parent, b"regular file");
        let admitted_path = blocking_parent.join("admitted.md");
        let receipt_path = output_root.join("receipt.json");
        assert!(
            write_admission_outputs(&evaluation, &receipt_path, &admitted_path).is_ok(),
            "rejected admission must retain its receipt without needing the copy parent"
        );
        assert!(receipt_path.exists(), "rejection receipt retained");
        assert!(
            !admitted_path.exists(),
            "rejected admission must not create a publishable copy"
        );
    }

    #[test]
    fn receipt_writer_is_idempotent_and_refuses_replacement() {
        let root = crate::tests::temp_dir("notes-receipt-writer-compatible-output");
        let receipt = root.join("verification.json");
        assert!(
            write_bytes_if_compatible(&receipt, b"first", "verification receipt").is_ok(),
            "initial receipt write"
        );
        assert!(
            write_bytes_if_compatible(&receipt, b"first", "verification receipt").is_ok(),
            "identical receipt rewrite is idempotent"
        );
        assert!(
            write_bytes_if_compatible(&receipt, b"different", "verification receipt").is_err(),
            "different receipt bytes must be refused"
        );
        assert_eq!(
            fs::read(&receipt).unwrap_or_default(),
            b"first",
            "refused replacement must preserve the original bytes"
        );
    }

    #[test]
    fn positive_admission_preflights_incompatible_receipt_before_copy_install() {
        let notes = positive_notes();
        let (mut evaluation, _unused_admitted) = evaluate_positive_or_negative(
            "notes-admission-preflight-receipt-input",
            notes.as_bytes(),
            &authority_json(&sha256_bytes(notes.as_bytes())),
        );
        assert!(evaluation.violations.is_empty());
        let output_root = crate::tests::temp_dir("notes-admission-preflight-receipt-output");
        let receipt = output_root.join("admission.json");
        let admitted = output_root.join("admitted.md");
        evaluation.admitted_notes_path = admission_receipt_path(&admitted).unwrap_or_default();
        write_test_file(&receipt, b"existing incompatible receipt\n");

        let result = write_admission_outputs(&evaluation, &receipt, &admitted);
        assert!(result.is_err(), "incompatible receipt must fail admission");
        assert_eq!(
            fs::read(&receipt).unwrap_or_default(),
            b"existing incompatible receipt\n",
            "preflight must preserve the existing receipt"
        );
        assert!(
            !admitted.exists(),
            "known receipt conflict must stop before installing an orphan notes copy"
        );
    }

    #[test]
    fn concurrent_output_writers_do_not_replace_conflicting_bytes() {
        use std::sync::{Arc, Barrier};

        let root = crate::tests::temp_dir("notes-concurrent-no-clobber-writers");
        let target = root.join("conflicting.json");
        let barrier = Arc::new(Barrier::new(2));
        let (first_result, second_result) = std::thread::scope(|scope| {
            let first_target = target.clone();
            let first_barrier = Arc::clone(&barrier);
            let first = scope.spawn(move || {
                first_barrier.wait();
                write_bytes_if_compatible(&first_target, b"first", "test output")
            });
            let second_target = target.clone();
            let second_barrier = Arc::clone(&barrier);
            let second = scope.spawn(move || {
                second_barrier.wait();
                write_bytes_if_compatible(&second_target, b"second", "test output")
            });
            (
                first
                    .join()
                    .unwrap_or_else(|_| Err("first writer panicked".to_string())),
                second
                    .join()
                    .unwrap_or_else(|_| Err("second writer panicked".to_string())),
            )
        });
        assert_eq!(
            [first_result.is_ok(), second_result.is_ok()]
                .iter()
                .filter(|success| **success)
                .count(),
            1,
            "exactly one conflicting writer may succeed"
        );
        let expected = if first_result.is_ok() {
            b"first".as_slice()
        } else {
            b"second".as_slice()
        };
        assert_eq!(
            fs::read(&target).unwrap_or_default(),
            expected,
            "the losing writer must not replace the winning bytes"
        );

        let identical = root.join("identical.json");
        let identical_barrier = Arc::new(Barrier::new(2));
        let (first_result, second_result) = std::thread::scope(|scope| {
            let first_target = identical.clone();
            let first_barrier = Arc::clone(&identical_barrier);
            let first = scope.spawn(move || {
                first_barrier.wait();
                write_bytes_if_compatible(&first_target, b"same", "test output")
            });
            let second_target = identical.clone();
            let second_barrier = Arc::clone(&identical_barrier);
            let second = scope.spawn(move || {
                second_barrier.wait();
                write_bytes_if_compatible(&second_target, b"same", "test output")
            });
            (
                first
                    .join()
                    .unwrap_or_else(|_| Err("first writer panicked".to_string())),
                second
                    .join()
                    .unwrap_or_else(|_| Err("second writer panicked".to_string())),
            )
        });
        assert!(
            first_result.is_ok() && second_result.is_ok(),
            "identical concurrent writes are idempotent"
        );
        assert_eq!(fs::read(&identical).unwrap_or_default(), b"same");
    }

    #[test]
    fn concurrent_admissions_do_not_clobber_copy_or_receipt() {
        use std::sync::{Arc, Barrier};

        let first_notes = positive_notes();
        let second_notes = "# ripr v0.11.0\n\nA distinct static mutation-exposure analyzer update with documented compatibility boundaries.\n\nCompatibility: existing Rust workspace inputs remain within documented static-evidence boundaries.\n".to_string();
        let (mut first_evaluation, _) = evaluate_positive_or_negative(
            "notes-concurrent-admission-first-input",
            first_notes.as_bytes(),
            &authority_json(&sha256_bytes(first_notes.as_bytes())),
        );
        let (mut second_evaluation, _) = evaluate_positive_or_negative(
            "notes-concurrent-admission-second-input",
            second_notes.as_bytes(),
            &authority_json(&sha256_bytes(second_notes.as_bytes())),
        );
        assert!(first_evaluation.violations.is_empty());
        assert!(second_evaluation.violations.is_empty());

        let output_root = crate::tests::temp_dir("notes-concurrent-admission-outputs");
        let receipt = output_root.join("admission.json");
        let admitted = output_root.join("admitted.md");
        first_evaluation.admitted_notes_path =
            admission_receipt_path(&admitted).unwrap_or_default();
        second_evaluation.admitted_notes_path =
            admission_receipt_path(&admitted).unwrap_or_default();
        let barrier = Arc::new(Barrier::new(2));
        let (first_result, second_result) = std::thread::scope(|scope| {
            let first_receipt = receipt.clone();
            let first_admitted = admitted.clone();
            let first_barrier = Arc::clone(&barrier);
            let first_evaluation = &first_evaluation;
            let first = scope.spawn(move || {
                first_barrier.wait();
                write_admission_outputs(first_evaluation, &first_receipt, &first_admitted)
            });
            let second_receipt = receipt.clone();
            let second_admitted = admitted.clone();
            let second_barrier = Arc::clone(&barrier);
            let second_evaluation = &second_evaluation;
            let second = scope.spawn(move || {
                second_barrier.wait();
                write_admission_outputs(second_evaluation, &second_receipt, &second_admitted)
            });
            (
                first
                    .join()
                    .unwrap_or_else(|_| Err("first admission writer panicked".to_string())),
                second
                    .join()
                    .unwrap_or_else(|_| Err("second admission writer panicked".to_string())),
            )
        });

        assert_eq!(
            [first_result.is_ok(), second_result.is_ok()]
                .iter()
                .filter(|success| **success)
                .count(),
            1,
            "exactly one conflicting admission may report success"
        );
        let (expected_notes, expected_digest) = if first_result.is_ok() {
            (&first_notes, sha256_bytes(first_notes.as_bytes()))
        } else {
            (&second_notes, sha256_bytes(second_notes.as_bytes()))
        };
        assert_eq!(
            fs::read(&admitted).unwrap_or_default(),
            expected_notes.as_bytes(),
            "the losing admission must not replace the admitted notes copy"
        );
        let receipt_bytes = fs::read(&receipt).unwrap_or_default();
        let receipt_json: Value = serde_json::from_slice(&receipt_bytes).unwrap_or(Value::Null);
        assert_eq!(receipt_json["notes_sha256"], expected_digest);
    }

    #[cfg(unix)]
    #[test]
    fn admission_receipt_path_preserves_literal_backslashes() {
        let root = crate::tests::temp_dir("notes-backslash-receipt-path");
        let path = root.join("literal\\backslash.md");
        let result = admission_receipt_path(&path);
        assert!(result.is_ok(), "UTF-8 Unix backslash path must be retained");
        let receipt_path = result.unwrap_or_default();
        assert!(Path::new(&receipt_path).is_absolute());
        assert_eq!(receipt_path, path.to_str().unwrap_or_default());
        assert!(receipt_path.contains('\\'), "{receipt_path}");
    }

    #[cfg(unix)]
    #[test]
    fn backslash_admitted_copy_round_trips_through_receipt_readback() {
        let notes = positive_notes();
        let authority = authority_json(&sha256_bytes(notes.as_bytes()));
        let (authority_path, packet_path, notes_path, _unused_receipt, _unused_admitted) =
            admission_fixture(
                "notes-backslash-roundtrip-input",
                notes.as_bytes(),
                &authority,
            );
        let output_root = crate::tests::temp_dir("notes-backslash-roundtrip-output");
        let admitted = output_root.join("literal\\backslash.md");
        let receipt = output_root.join("admission.json");
        let receipt_path = admission_receipt_path(&admitted).unwrap_or_default();
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            receipt_path.clone(),
            &mut resolver_ok,
        );
        assert!(
            evaluation.violations.is_empty(),
            "{:?}",
            evaluation.violations
        );
        assert!(
            write_admission_outputs(&evaluation, &receipt, &admitted).is_ok(),
            "write backslash-path admission outputs"
        );
        let readback = read_admission_receipt(&receipt);
        assert_eq!(
            readback.admitted_notes_path.as_deref(),
            Some(receipt_path.as_str())
        );
        assert_eq!(readback.notes_text.as_deref(), Some(notes.as_str()));
        assert!(readback.violations.is_empty(), "{:?}", readback.violations);
    }

    #[test]
    fn markdown_heading_binding_uses_rendered_heading_blocks() {
        for accepted in [
            "# ripr `v0.11.0`\n\nBody.\n",
            "ripr v0.11.0\n============\n\nBody.\n",
            "ripr\nv0.11.0\n------------\n\nBody.\n",
            "# **ripr v0.11.0**\n\nBody.\n",
            "<!--\n```text\nhidden fence example without a closing fence\n-->\n# ripr v0.11.0\n\nBody.\n",
            "# ripr v0.11.0 <!-- editorial note -->\n\nBody.\n",
            "# ripr v0.11.0 (upgrade from v0.10.0)\n\nBody.\n",
            "# ripr ~~v0.10.0~~ v0.11.0\n\nBody.\n",
            "# ripr <del>v0.10.0</del> v0.11.0\n\nBody.\n",
            "# ripr v0.11.0<del>x</del> (upgrade from v0.10.0)\n\nBody.\n",
            "# ripr v0.11.0 ![upgrade badge](badge.png)\n\nBody.\n",
            "# ripr v0.11.0![upgrade badge](badge.png)\n\nBody.\n",
            "# ripr <span title=\"tooltip hidden \">v0.11.0</span>\n\nBody.\n",
            "# ripr <span>v0.11.0</span>\n\nBody.\n",
            "# ripr [v0.11.0](https://example.com)\n\nBody.\n",
            "# ripr v0.11.**0**\n\nBody.\n",
            "# ripr v0.11.`0`\n\nBody.\n",
            "# ripr v0.11.0<br>\n\nBody.\n",
            "# ripr v0.11.0\n\n## Upgrading to v0.10.0\n\nBody.\n",
        ] {
            assert!(
                markdown_heading_binds_version(accepted, VERSION, TAG),
                "accepted form must bind the version: {accepted:?}"
            );
        }
        for rejected in [
            "```\n# v0.11.0\n```\n# v0.10.0\n",
            "~~~markdown\n# v0.11.0\n~~~\n# v0.10.0\n",
            "    # v0.11.0\n# v0.10.0\n",
            "- v0.11.0\n---\n",
            "# ripr v0.10.0\n\n| Version | Compatibility |\n| --- | --- |\n| v0.11.0 | supported |\n---\n",
            "# ripr v0.10.0\n\n## Upgrading to v0.11.0\n\nBody.\n",
            "# ripr v0.10.0 (upgrade to v0.11.0)\n\nBody.\n",
            "# ripr v0 (upgrade to v0.11.0)\n\nBody.\n",
            "# ripr version-0.10.0 (upgrade to v0.11.0)\n\nBody.\n",
            "# ripr v0.10.0 ~~v0.11.0~~\n\nBody.\n",
            "# ripr ~~v0.11.0~~\n\nBody.\n",
            "# ripr <del>v0.11.0</del>\n\nBody.\n",
            "# ripr v0.11.<del>x </del>0\n\nBody.\n",
            "# ripr v0.11.~~x~~0\n\nBody.\n",
            "# ripr v0.11.<del>x</del>0\n\nBody.\n",
            "# ripr ![v0.11.0](badge.png) v0.10.0\n\nBody.\n",
            "# ripr ![v0.11.0](badge.png)\n\nBody.\n",
            "# ripr v0.11.![badge](badge.png)0\n\nBody.\n",
            "# ripr v0.11.<img src=\"badge.png\">0\n\nBody.\n",
            "# ripr v0.11.<br>0\n\nBody.\n",
            "# ripr v0.11.<svg viewBox=\"0 0 1 1\"></svg>0\n\nBody.\n",
            "# ripr <svg><title>v0.11.0</title></svg>v0.10.0\n\nBody.\n",
            "# ripr <script>v0.11.0</script>v0.10.0\n\nBody.\n",
            "# ripr <details>v0.11.0</details>v0.10.0\n\nBody.\n",
            "# ripr <progress>v0.11.0</progress>v0.10.0\n\nBody.\n",
            "# ripr <span hidden>v0.11.0</span>v0.10.0\n\nBody.\n",
            "# ripr <span style=\"display:none\">v0.11.0</span>v0.10.0\n\nBody.\n",
            "# ripr <span hidden><span></span>v0.11.0</span>v0.10.0\n\nBody.\n",
            "# ripr <span title=\"tooltip hidden \">v0.10.0</span> (upgrade to v0.11.0)\n\nBody.\n",
            "# ripr v0.11.<!-- splice -->0\n\nBody.\n",
            "# ripr v0.11.<span></span>0\n\nBody.\n",
            "# ripr v0.11.[](https://example.com)0\n\nBody.\n",
            "# ripr **v0.11.0**-rc.1\n\nBody.\n",
            "# ripr v0.11.0![badge](badge.png)-rc.1\n\nBody.\n",
            "# ripr v0.11.0~~x~~-rc.1\n\nBody.\n",
            "# ripr v0.11.[^note]0\n\nBody.\n\n[^note]: editorial note\n",
            "> # ripr v0.11.0\n\n# ripr v0.10.0\n",
            "- # ripr v0.11.0\n\n# ripr v0.10.0\n",
            "<!-- # v0.11.0 -->\n# ripr v0.10.0\n",
            "<div>\n# v0.11.0\n</div>\n# ripr v0.10.0\n",
            "# ripr v0.10.0\n\n[^hidden]: # ripr v0.11.0\n",
        ] {
            assert!(
                !markdown_heading_binds_version(rejected, VERSION, TAG),
                "non-heading or wrong rendered heading must not bind: {rejected:?}"
            );
        }
    }

    #[test]
    fn release_versions_reject_noncanonical_shapes() {
        for invalid in ["0.11.0-", "01.11.0", "0.11.0-rc.01", "0.11.0-rc.0"] {
            assert!(!valid_release_version(invalid), "{invalid}");
        }
    }

    #[test]
    fn verifier_rejects_substituted_local_admitted_copy() {
        let notes = positive_notes();
        let authority = authority_json(&sha256_bytes(notes.as_bytes()));
        let (authority_path, packet_path, notes_path, admission_path, admitted_path) =
            admission_fixture(
                "notes-verify-local-substitution",
                notes.as_bytes(),
                &authority,
            );
        let evaluation = evaluate_admission(
            &authority_path,
            &packet_path,
            &notes_path,
            admission_receipt_path(&admitted_path).unwrap_or_default(),
            &mut resolver_ok,
        );
        assert!(
            write_admission_outputs(&evaluation, &admission_path, &admitted_path).is_ok(),
            "write admitted notes fixture"
        );
        assert!(
            fs::write(&admitted_path, format!("{notes}\nmutated\n")).is_ok(),
            "mutate admitted notes fixture"
        );
        let root = crate::tests::temp_dir("notes-verify-local-substitution-release");
        let release_path = root.join("release.json");
        write_test_file(&release_path, release_json(&notes).as_bytes());
        let tag_object_path = write_tag_object_fixture(&root, CANDIDATE);
        let verification = evaluate_verification(&admission_path, &release_path, &tag_object_path);
        assert!(
            verification
                .violations
                .iter()
                .any(|violation| violation.contains("copy changed"))
        );
    }
}
