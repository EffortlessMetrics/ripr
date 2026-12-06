# 0.11 RC authority reconciliation

Observation date: 2026-12-06 UTC, with public inventory captured at
`2026-12-06T09:47:27Z`. Claim owner:
[#1847](https://github.com/EffortlessMetrics/ripr/issues/1847).
This is the successor to the 2026-10-13 dated observation, not a retargeting of
that old receipt; the prior record remains in Git history under its original
subject and date.

Inspected public source `main`:
`17006048317251e29e663406ff09f02eb383cd81`, tree
`3cf67ea824eea48c2898d9adf0458e79fab1173c`.
Observed swarm `main`:
`b1d89eb02dd1776b878104ff8497412e52fbc0fb`, tree
`3c5757e1ac8a66b21e782f8fca524147b9299ee4`.
Both heads are inventory observations, not release pins.

This packet is a dated reconciliation. It is not a release selection,
qualification receipt, ship decision, canonical owner authorization packet,
activation record, tag/event receipt, publication receipt or stable-channel
authorization.

## Observed public state

The connected GitHub public API route returned:

| Exact query | Observation |
| --- | --- |
| [Source tag refs](https://api.github.com/repos/EffortlessMetrics/ripr/git/refs/tags) | 11 refs: `v0.1.0`, `v0.2.0`, `v0.3.0`, `v0.3.1`, `v0.4.0`, `v0.5.0`, `v0.6.0`, `v0.7.0`, `v0.8.0`, `v0.9.0`, `v0.10.0`. No `v0.11.0` or RC ref in this response. |
| [Matching 0.11 tag refs](https://api.github.com/repos/EffortlessMetrics/ripr/git/matching-refs/tags/v0.11.0) | Successful JSON `[]`. |
| [Source releases, page 1 / 100](https://api.github.com/repos/EffortlessMetrics/ripr/releases?per_page=100) | 11 records, all non-draft non-prerelease public stable releases; latest `v0.10.0`, ID `339699640`, published `2026-06-15T17:26:17Z`. No 0.11 release and no RC release. The page is shorter than 100. |
| [Source main](https://api.github.com/repos/EffortlessMetrics/ripr/branches/main) | Exact source SHA/tree above. |
| [Swarm main](https://api.github.com/repos/EffortlessMetrics/ripr-swarm/branches/main) | Exact swarm SHA/tree above; not a selected candidate. |

Read-only public distribution metadata showed no RC placement on any observed
channel. This inventory did not download, install or hash channel bytes:

| Channel inventory | Observed versions relevant to 0.11 |
| --- | --- |
| [crates.io `ripr`](https://crates.io/api/v1/crates/ripr) | `0.1.0` through `0.10.0`; no 0.11 or RC version. |
| [PyPI `ripr-rs`](https://pypi.org/pypi/ripr-rs/json) | only `0.11.0a1`; no `rc` version and no stable 0.11. |
| [npm `@effortlessmetrics/ripr`](https://registry.npmjs.org/@effortlessmetrics%2fripr) | `0.11.0-alpha.1` and `0.11.0-alpha.2`; `latest=0.11.0-alpha.1`, `next=0.11.0-alpha.2`; no `rc` version. |
| VS Marketplace `EffortlessMetrics.ripr` | `0.2.0`, `0.3.0`, `0.3.1`, `0.4.0`, `0.5.0`, `0.6.0`, `0.7.0`, `0.8.0` and `0.10.0` in the full `IncludeVersions` inventory; no 0.11 or RC version. |
| [Open VSX `EffortlessMetrics/ripr`](https://open-vsx.org/api/EffortlessMetrics/ripr) | `0.2.0`, `0.3.0`, `0.3.1`, `0.4.0`, `0.5.0`, `0.6.0`, `0.7.0`, `0.8.0` and `0.10.0`; no 0.11 or RC version. |

The npm/PyPI alpha objects are public alpha package metadata, not GitHub RC
publication, stable publication, qualification of the final candidate, or
authority for another channel. They also do not make the source-development
`0.11.0-alpha.2` metadata a released product identity.

The [retained observation](rc-public-observation.json) records the exact
inventories, search dispositions, subject boundaries and selection frontier.
This pass did not download or hash public assets, execute an RC, verify a
marketplace VSIX, inspect secret state, or perform any external mutation.
Public absence at this timestamp is not perpetual absence; execution must
re-read these inventories at its own boundary.

## Prior RC receipts and current selection frontier

No terminal receipt for an actually published public RC was found. The exact
GitHub issue searches retained in the observation record show only open
contracts or warnings against unsupported claims:

| Evidence read | Earned conclusion |
| --- | --- |
| `repo:EffortlessMetrics/ripr "PUBLIC_RC_PUBLISHED"` | Only the #1632 state/contract text matched. No terminal public-RC publication receipt was found. |
| `repo:EffortlessMetrics/ripr "RC1 published"` | Only #1847 matched, as a warning not to make that unsupported claim. |
| `repo:EffortlessMetrics/ripr "publication receipt" "rc.1"` | Open contract/authority issues matched; none is a receipt for an actually published RC1. |
| [Historical qualification 5695500204](https://github.com/EffortlessMetrics/ripr/issues/1578#issuecomment-5695500204), [all-features follow-up](https://github.com/EffortlessMetrics/ripr/issues/1578#issuecomment-5695505360), [generation clarification](https://github.com/EffortlessMetrics/ripr/issues/1578#issuecomment-5703069687) | Private baseline evidence for exact `bf39b6184c11fb1fabf6d1843cfec17e76a3349f`; includes check-pr anomaly, single-target manifest refusal and external Perl-tool failure. The clarification explicitly says it is **not terminal #1578 qualification**. It proves neither public RC1 publication nor qualification of current alpha or a successor. |
| [#2766 selection readback 7389230388](https://github.com/EffortlessMetrics/ripr-swarm/issues/2766#issuecomment-7389230388) | The December 3 readback still reports `scope_pending`, no product M selected, no captured PR roster, and only `schema-convergence`/`release-docs` pending. It does not admit a cut, change the packet, request hosted CI or authorize a release. |
| [#1609 freeze-readiness comment 7075818108](https://github.com/EffortlessMetrics/ripr-swarm/issues/1609#issuecomment-7075818108) | The freeze-readiness command's recorded run was `not_ready`; a ready receipt would still not pin, qualify or authorize a candidate. |
| [#2769 package/installation frontier 7367194668](https://github.com/EffortlessMetrics/ripr-swarm/issues/2769#issuecomment-7367194668) | Installed release replay remains `0/4` for full/reduced × inherited/explicit configuration pending immutable #1609 admission. Existing development executables and preview receipts are not final installed-package qualification. |
| [#2379 readiness update 7437401919](https://github.com/EffortlessMetrics/ripr-swarm/issues/2379#issuecomment-7437401919) | A December 5 publish dry-run rehearsal passed on swarm main `83fe0e36`, with clean package install and first-run checks recorded. It selected no candidate and made no tag, release or registry publication; the same comment leaves publication authority/channel selection to Steven. |
| [#1632 current programme](https://github.com/EffortlessMetrics/ripr/issues/1632#issuecomment-6791356009) | The public RC and independent public verification remain mandatory. The five-case governed cohort is optional maturity/adoption evidence, not a publication or stable gate. |
| [#1634 current prerequisites](https://github.com/EffortlessMetrics/ripr/issues/1634#issuecomment-6791335282) | The exact GitHub-only RC remains open; `RC_COHORT_RECEIPT_SHA256` is no longer a required activation input. Exact ship, workflow, subject, owner-ruling, public inventory and withheld-channel inputs remain required. |
| [#1637 current stable contract](https://github.com/EffortlessMetrics/ripr/issues/1637#issuecomment-6791346565) | Stable review consumes exact same-candidate ship, publication and independent verification. Cohort absence does not itself force `remain_prerelease`; terminal cohort evidence still counts on its merits. |
| [#1469 successor ship-packet delta](https://github.com/EffortlessMetrics/ripr/issues/1469#issuecomment-6791298572) | The eventual packet must describe the bounded product actually qualified, including the Rust-first support contract, complete package set, exact product evidence, blockers/residuals and per-channel publication plan. This comment is a requirement update, not the immutable ship packet. |
| [#1469 authenticated reader landing 7282410539](https://github.com/EffortlessMetrics/ripr/issues/1469#issuecomment-7282410539) | Swarm #16699 landed the bounded authenticated publication-input reader. It creates no write capability and does not establish retained artifact origin, execution consumption, durable restart authority, full #1469/#1646 acceptance or final-candidate qualification. |

#1632–#1637 remain open contracts. Their bodies/comments are not terminal
receipts of an actual public RC1. The current public inventory shows neither
RC1 nor RC2.

## Authority, history and intent

| Evidence | Earned conclusion |
| --- | --- |
| [Historical owner ruling 5465404692](https://github.com/EffortlessMetrics/ripr/issues/1606#issuecomment-5465404692) | Conditional GitHub-only `v0.11.0-rc.1` authority for exact qualified server/VSIX subjects and attestations. Preconditions include exact J6, first-parent ancestry reaching `ad291d1bc936d00847d9712d2adf9ea56ca19533`, W7 `83217e97ec6847db41d757f57279a8b1ca433fe6`, product `0.11.0`, and an immutable #1469 `ship` packet. It grants neither another RC ordinal nor stable/registry/marketplace/new-secret authority. Its applicability to the fresh public→swarm→public graph is not established. |
| [October 9 handoff 6088242959](https://github.com/EffortlessMetrics/ripr/issues/1606#issuecomment-6088242959) | Multiple RCs accepted; next `v0.11.0-rc.2` placement **tentative**. Frozen next-RC qualification remains HOLD. This is neither a completed RC1 publication receipt nor a new exact ruling. |
| [October 7 revision](https://github.com/EffortlessMetrics/ripr-swarm/issues/2379#issuecomment-6043629810), [October 12 controller](https://github.com/EffortlessMetrics/ripr-swarm/issues/2379#issuecomment-6121797869) | **Do not cut yet**; lighter cut, with known false-verdict correction and fresh measurement before cut. The current frontier reads above still report `scope_pending`, `not_ready` or rehearsal-only evidence rather than a selected cut. |
| [Source controller 6121798990](https://github.com/EffortlessMetrics/ripr/issues/1606#issuecomment-6121798990), [RC reconciliation amendment](https://github.com/EffortlessMetrics/ripr/issues/1632#issuecomment-6121801086) | #1632–#1637 keep their historical exact `rc.1` contracts. A different ref requires a new exact ruling. No source candidate or public action is selected. |
| [#1651 canonical authorization packet plan](https://github.com/EffortlessMetrics/ripr/issues/1651) | Canonical owner-authorization packets are the intended machine-verifiable bridge. The same issue directs the implementation to reconcile the current RC ref through #1847/#1632 rather than treating literal historical `rc.1` as authority. No live exact packet has been posted or consumed. |
| [#1646 current-source checkpoint](https://github.com/EffortlessMetrics/ripr/issues/1646#issuecomment-6894514092) | Current source publication orchestration remains a hard blocker for stable GitHub/marketplace transactions until one typed event/channel plan, exact admitted subjects, one GitHub release writer, zero publication-time rebuilds and separate channel authority/credentials exist. This is not an RC authorization. |

The historical `rc.1` ruling is real but conditional. This packet neither
revokes nor silently renews it. Before it could be exercised, #1606/#1632 must
establish that every exact ancestry/candidate/channel/subject/workflow
precondition still applies under the current graph, or obtain a superseding
exact ruling. Tentative `rc.2` intent is not such a ruling.

## Separate subject identities

| Subject | Current state and semantic owner |
| --- | --- |
| Old #1818 history carrier | Open draft PR #1818 remains at historical carrier head `c7cdc92f5c873d005d8cada63be6ed917bba6325`, currently draft/conflicted and explicitly `DO NOT MERGE`; it is evidence, not the final qualified J. [Current sync reconciliation](https://github.com/EffortlessMetrics/ripr/issues/1768#issuecomment-6121850226) preserves the complete-subject PR evidence refusal; #1627/#1840 own its resolution. No narrowing, cap change or qualification transfer. |
| Fresh second sync | The eventual exact `SWARM_PARENT` must be selected and pinned under the live-head selection rule after the inbound history sync and before qualification/source preflight. The active inbound carrier is now swarm PR #17103, open and conflicted at `281d85ab639f2cb462160d9c776b60f7a6c8e6c9` when re-read on 2026-12-06; it imports public `17006048317251e29e663406ff09f02eb383cd81` but is not a selected or qualified candidate. A successful old carrier merge cannot substitute for this fresh exact path. |
| Frozen source candidate | #1467 owns exact `SOURCE_RELEASE_HEAD/TREE` and readiness digests after the fresh sync and source tail. Current main is an ordinary source development commit, not that freeze. |
| Product/package version | Source workspace/editor remain `0.11.0-alpha.2`; observed swarm workspace/editor are `0.11.0`. Source #1466 owns final coherence. The established server RC model uses suffix-free product `0.11.0`; npm/PEP440 prerelease recipes are separately selected channel contracts. No version is chosen or rewritten here. |
| Release ref/catalog placement | Historical `v0.11.0-rc.1` vs tentative `v0.11.0-rc.2`; selected ref is unset. Placement parser acceptance and version-shaped names are syntax evidence only. |
| Server generation, manifest, catalog and VSIX | #1639/#1642 own exact generation/descriptor/archive/manifest/catalog/VSIX identities. A new candidate or placement requires fresh producer-bound evidence and requalification; never append RC2 to an old qualified catalog or retag old VSIX receipts. |
| Package and installed qualification | #1578/#1468 own retained exact .crate/binary/VSIX/server bytes, digests and nonempty installed/platform/consumer journeys. Historical RC1/private alpha/ordinary CI evidence stays with its own SHA/tree/bytes; no label or ordinal promotes it. |
| Ship and activation | #1469 immutable `ship` or `do_not_ship` packet; #1651/#1652 bind the ruling to exact packet/event; #1631/#1644/#1646 own classifier and one publication transaction. This reconciliation is none of those objects. |
| Public consumption and stable | #1635 verifies actual public bytes; #1633/#1636 are optional governed adoption evidence; #1637 decides stable readiness. #1470 separately authorizes each stable channel/secret. K remains post-stable public verification. |

## Source orchestration, docs and tests

Current source already separates product identity from placement syntax, but
that is not publication authority:

- `xtask/src/release_server_invocation_tests.rs` admits multiple canonical RC
  placement shapes as fixtures while explicitly saying that syntax neither
  selects a next ordinal nor exercises the historical `rc.1` ruling. Its legacy
  upload control stops `v0.11.0-rc.1`, `v0.11.0-rc.2`, other RC-shaped input
  and alpha input before even a fake transport.
- `docs/RELEASE.md`, `docs/RELEASE_TRANSACTION.md` and
  `docs/RELEASE_BINARIES.md` point operators back to this reconciliation and
  forbid deriving a placement by incrementing an RC number.
- `.github/workflows/release-server-binaries.yml` accepts a placement-shaped
  input and binds it to checked-out suffix-free product identity. Its legacy
  upload command is not exact RC authorization/transport.
- `.github/workflows/publish-extension.yml` still carries the generic-tag
  marketplace topology owned by #1646. It is a stable/publication blocker, not
  evidence that an RC or stable channel may be published.
- Source now carries `docs/release-candidates/0.11.0-live-head-selection.json`
  as active selection-rule/template authority. Its transaction fields remain
  null: no `SWARM_PARENT`, protected candidate tag, source parent, merge base,
  counts or ordered-range digest is pinned, so it is neither a selection nor
  publication authority.
- Source also carries native source-promotion acceptance validation for a
  future retained exact live-head manifest and qualification bundle. That is
  candidate-custody evidence machinery, not canonical RC owner authorization.
  Source still does not contain the #1651/#1652 packet/event implementation or
  the #1646 one-publication-owner transaction. Supplied fixtures and local
  packet JSON are non-authoritative.

No stale hardcoded release ref is promoted by this packet. Conversely, the
absence of a selected ref is itself part of the current authority state:
source orchestration must continue to fail closed until exact authority exists.

## Historical contracts and renewal fields

Reusable procedures do not make historical subject bindings reusable. Preserve
existing issues, owner rulings, published refs and all old receipts unchanged.

| Contract | Historical exact binding | Renew for a newly authorized ref/candidate |
| --- | --- | --- |
| #1632 umbrella | `refs/tags/v0.11.0-rc.1`, ruling, product `0.11.0`, same immutable input bundle | Record the explicit superseding ruling/ref and child subject dispositions; candidate SHA/tree, readiness/qualification/consumer/ship/workflow/subject/attestation digests. Do not rename old receipts. |
| #1633 cohort selection | Candidate/ship/profile-dependent population, seed and pre-public-outcome freeze | Optional governed study. If run, use fresh eligibility/ownership inventory, population digest, ship/public-candidate-derived seed, deterministic order, five primary cases / three reserves, bases, routes and substitution law. Its absence is not a publication/stable hold; candidate semantics still require reselection before outcomes. |
| #1634 publication | Exact RC1 ref, annotated event/authorization transport and admitted bundle | Exact ruling issuer/comment/body/authorization digests, activation ID, source SHA/tree, ship/bundle/catalog/subject digests, workflow SHA/schema, tag object/peeled SHA, event actor/run/attempt, release ID/metadata and pre/post inventory. Optional cohort digest only when a terminal study exists. |
| #1635 independent verification | Exact RC1 public tag/release and subject bytes | Fresh public URLs/IDs/inventories, downloaded hashes, manifest/checksum/attestation matches, extraction/host states, installed CLI/LSP/editor/trust/cache/shutdown and repeated journeys. Never substitute private binaries or mere asset metadata. |
| #1636 cohort execution | Frozen cohort and exact public RC1 subjects | Optional post-RC adoption evidence. If run, exact selected RC/public executable/VSIX hashes and case/base/route identities, all attempt receipts, verification and static movement separately, full denominator and safety ledger. Failed cases remain visible. |
| #1637 stable decision | Same public RC1 candidate/ship/public/cohort/verification digests | New ancestry-separated decision object consuming the exact renewed inputs, limitations, strongest counter-read and one allowed decision. `repair_and_publish_next_rc` still does not authorize a number. Optional cohort absence is not itself a defect or hold. |
| Source release docs/tests | Generic J/K and packaging procedures; historical examples and observations | Runbook inputs must come from selected immutable receipts and exact ruling. Product names remain product-versioned. Parser/fake-transport controls may use multiple ordinals without granting authority. The legacy uploader refuses **every** RC before transport. |

## One conditional execution handoff

This is the single conditional handoff for
[#1606](https://github.com/EffortlessMetrics/ripr/issues/1606),
[#1632](https://github.com/EffortlessMetrics/ripr/issues/1632), and the
eventual exact [#1469](https://github.com/EffortlessMetrics/ripr/issues/1469)
packet:

1. Keep the live no-cut/false-verdict hold. Complete the inbound history sync
   and its repairs first; then pin the exact live-head `SWARM_PARENT` at the
   transaction boundary and qualify that exact swarm subject before source
   integration. Continue through the source tail, #1466 coherence, #1467
   freeze, final-source #1578 qualification, #1468 consumer verdict and #1469
   ship decision. Record each actual subject/receipt; no alpha, rehearsal,
   publish dry-run or carrier evidence is silently promoted.
2. Re-read public refs/releases/distribution metadata and exact
   controller/ruling identities at the execution boundary. Unknown, denied,
   stale, partial, mismatched or contradictory state holds. An unexpected
   existing RC is an identity/resume question for #1634, not proof that the
   next ordinal is available.
3. If exercising RC1 is proposed, establish that the historical ruling's exact
   ancestry/candidate/channel/subject/workflow preconditions still apply under
   the current graph. Reconcile incompatible preconditions through
   #1606/#1632; an absent public tag does not make old authority executable.
4. If any different RC ref is proposed for publication, first establish the
   exact integrated candidate, generation, qualification, consumer verdict
   and #1469 ship packet. Then obtain a **new explicit exact owner/channel
   ruling** and instantiate it through the canonical #1651/#1652 packet/event
   path. Activation consumes those frozen inputs; optional cohort renewal
   follows its own contract. Tentative RC2 intent and parser acceptance are
   insufficient. No automatic increment or fallback exists.
5. Only the correct external-action owner may consume terminal exact inputs
   through the existing #1651→#1652→#1646/#1644 transaction. This task performs
   no tag, release, asset, registry, marketplace, credential or permissions
   action and does not dispatch release qualification. Stable remains #1470.

Current disposition: **HOLD; selected release ref and frozen candidate unset**.
The next required owner fact is the live cut/selection decision and compatible
exact authority after the exact integrated candidate and #1469 packet exist.
A label, issue closure, ordinary source PR merge, historical green run,
rehearsal, public alpha package or ordinal change cannot satisfy that
condition.
