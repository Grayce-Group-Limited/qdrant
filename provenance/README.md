# Patched Edge SDK provenance

This branch, `grayce/edge-0.9.0`, packages the published `qdrant-edge` 0.9.0 crate with the consuming project's local
patches. It is maintained for the consuming project `Grayce-Group-Limited/Business-Intelligence-Platform-Knowledge-Graph`
(vendored at `third-party/qdrant`), not as an upstream-supported Edge release. It replaces the 0.8.0 stack
(`edge-sdk-0.8.0-bbd54cf6` and the `grayce/*` branches up to `af6638b4`), which is its first parent, so the history
stays one line. No upstream pull request is open for any patch.

```text
crates.io qdrant-edge 0.9.0
    -> unchanged standalone package import
    -> LICENSE and this provenance file
    -> rustfmt of the vendored Rust sources (layout only)
    -> local patches, one commit each (sections below)
    -> immutable consuming-project gitlink at third-party/qdrant
```

## Source identities

- Archive: https://static.crates.io/crates/qdrant-edge/qdrant-edge-0.9.0.crate
- Archive SHA256: `0bf059f7c7f5145aea9b8ccfea3e6f9bcf7d0fd2440132a1489c02124473468c`, equal to the `cksum` of
  version 0.9.0 in the crates.io index (`https://index.crates.io/qd/ra/qdrant-edge`), checked on 10 Dec 2026.
- Import commit: `09d080d7157a3595f79674132d0dcc2a38df5faf`, the first commit of this branch after `af6638b4`; its tree is the archive's 1,240 files without
  changes (`diff -r` against the extracted archive is empty).
- The manifest's version is 0.9.0; the immutable gitlink, not the version, identifies the patched tree. Do not use the
  moving branch as a release identity.

## Patches of the 0.8.0 stack that are not carried

- The upstream HNSW fix `bbd54cf6f01fddbf63c779d682391ab8a6e885cf` (upstream PR 10239, `LinksContainer`'s
  equidistant-candidate rule, with its duplicate-vector regression test): 0.9.0 contains it. Its
  `src/segment/index/hnsw_index/links_container.rs` has the same `is_redundant` rule and test as the 0.8.0 stack's
  patched file; the only differences are 0.9.0's own (`score_point` returns a result, the test takes an ambient
  guard). So the `edge-layout.patch`, `bbd54cf.patch` and `modification-notice.patch` of the 0.8.0 stack are gone.

## License and attribution

The package declares Apache-2.0 and credits the Qdrant Team in its unchanged manifest. The archive includes no root
license file. `../LICENSE` is the Apache-2.0 text the 0.8.0 stack fetched from upstream at
`bbd54cf6f01fddbf63c779d682391ab8a6e885cf`, SHA256 `c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4`.
Each file a local patch changes carries a file-level modification notice (Apache-2.0 section 4(b)). Existing bundled
source notices stay unchanged. This file does not claim a complete transitive-license audit.

## Reproduce and verify the import

Run from this checkout. Use a new, empty directory for the work.

```sh
set -eu
sdk="$PWD"
work="$(mktemp -d)"
curl --fail --location https://static.crates.io/crates/qdrant-edge/qdrant-edge-0.9.0.crate -o "$work/source.crate"
printf '%s  %s\n' 0bf059f7c7f5145aea9b8ccfea3e6f9bcf7d0fd2440132a1489c02124473468c "$work/source.crate" | sha256sum -c -
tar -xzf "$work/source.crate" -C "$work"
mkdir "$work/import"
git -C "$sdk" archive 09d080d7157a3595f79674132d0dcc2a38df5faf | tar -x -C "$work/import"
diff -r "$work/qdrant-edge-0.9.0" "$work/import"
```

## Build contract and maintenance

The consuming project's maintainers own this branch, patch review and gitlink updates. For each update: authenticate
the replacement archive, import it unchanged, carry every local patch as its own commit with a section here, and
review an immutable commit before the gitlink moves. The consuming project's `SEARCH_ENGINE` constant and seal `SDK`
label name the gitlink commit.

The `grayce/*` branches form one stack: each starts from the commit the consuming project pinned before it. Start the
next branch from the pinned commit, not from an older branch.

The crate stays outside the consuming project's Cargo workspace. In this nested location, `cargo metadata` discovers
the enclosing workspace and fails; build and test from a copy outside it (section "Tests of the local patches").

## Local patches

Each patch is one commit of this branch, in this order. Each changed file carries a modification notice.

### 1. Public feature initialization (carried from `c00671f4`)

`src/edge/reexports.rs` re-exports the existing `FeatureFlags` and `init_feature_flags`. Defaults and normalization
are unchanged. The consuming project initializes the flags once, before it opens any shard, and sets
`write_segment_manifest = true`: the 0.9.0 read-only open reads `segments_manifest.json`, which a shard writes only
under that flag.

### 2. Consuming terminal finish (carried from `2ef7086a`)

`EdgeShard::finish(self) -> EdgeFinishReport` drains the retained WAL workers, flushes the current WAL segment and the
segments, and destroys the shard, with independent outcomes (retired WAL flush, current WAL flush, segment creator,
segments). Returned phase errors do not skip later phases; synchronous panics propagate without a report; `Drop`
does not repeat its flush after `finish` starts. 0.9.0 puts the WAL behind `UpdateLog`, which may be `Disabled`
(`wal_enabled: false`): such a shard has no worker, so its report holds `None`, `None` and an `Ok` current flush.
Changed files: `src/edge/edge_shard/mod.rs`, `src/edge/edge_shard/update_log.rs`, `src/edge/mod.rs`,
`src/shard/wal.rs`, `src/wal/mod.rs`, `src/wal/segment_creator.rs`.

### 3. Declared `serverless` feature (new for 0.9.0)

The published 0.9.0 sources compile `ReadOnlyEdgeShard` and the rest of `src/edge/read_only` (and the delete-only and
update-only shards) only under `cfg(feature = "serverless")`, but the published manifest declares no such feature, so
no consumer can reach the read-only follower. `Cargo.toml` gets `[features] serverless = []` with a notice; nothing
else changes. The consuming project enables the feature. The other undeclared features the sources test for (`api`,
`gpu`, `staging`, `testing`, `basic-tokenizer`) stay undeclared.

### 4. Read-only `open_mmap` takes the caller's config (carried from `a3a49b1d`)

`ReadOnlyEdgeShard::open_mmap(path, config: Option<EdgeConfig>)` passes the config to `open`, so the caller's
`max_search_threads` sizes the follower's search pool instead of the CPU-derived default of four threads per CPU.
Changed files: `src/edge/read_only/lifecycle.rs`, `src/edge/read_only/tests.rs` (the two pool-size assertions of the
0.8.0 patch, and the new argument at the other test call).

### 5. In-RAM immutable dense advice (carried from `32822496`)

The read-only follower computed normal advice for an `InRamMmap` dense storage but dropped it: the immutable dense
vector blob was always mapped with the global advice (random by default) plus a sequential twin mapping. Since Linux
6.3, reclaim ignores accesses through a random- or sequential-advised mapping, so a blob read on every exact search
was the first page cache evicted under memory pressure. The storage type's advice is threaded into
`ReadOnlyImmutableDenseVectorStorage::{preopen, open}` and `ImmutableDenseVectorData::{preopen, open}`; with normal
advice the blob is mapped once, with that advice. The on-disk placement and the writer keep the global advice and the
sequential twin. Changed files: `src/segment/vector_storage/dense/immutable_dense_vectors.rs`,
`src/segment/vector_storage/dense/read_only/immutable/lifecycle.rs`,
`src/segment/vector_storage/dense/read_only/immutable/mod.rs` (tests only) and
`src/segment/vector_storage/read_only/lifecycle.rs`. Stored formats and search results are unchanged. The consuming
project's test `release::corpus::tests::page_advice` checks the mapping flags of a sealed shard (consuming issue
KG-1348).

### 6. Sparse posting-list propagation always writes the entry before the start (carried from `4d5c63d1`, `af6638b4`)

0.9.0 has upstream's own early stop in `PostingList::propagate_max_next_weight_to_the_left` (it returns at the first
entry whose `max_next_weight` equals the propagated value), so the quadratic insert of consuming issue KG-1397 is gone
upstream. The fork's three tests were run against the published 0.9.0 file (a scratch crate that compiles
`posting_list.rs` and `posting_list_common.rs` on their own, because the SDK's `cfg(test)` baseline does not compile):
`test_max_next_weight_after_random_operations` and `test_propagation_stops_at_unchanged_entry` pass, and
`test_insert_before_negative_infinity_tail` fails (`-inf` instead of `5.0`): an element inserted in the middle starts
with `DEFAULT_MAX_NEXT_WEIGHT`, which equals the propagated value when every weight to its right is negative infinity,
so upstream stops before writing past it and its weight never reaches its predecessors. So the fork's rule is carried
onto upstream's loop: the entry right before the start is always written, and the stop compares bits. The three tests
are appended to the file's test module; with the change all 10 tests of the file pass in the scratch crate. Weights
the consuming project writes are BM25 weights (positive), so the case does not occur in its data; the patch keeps the
lists bit-identical to a fresh build in every case. Changed file: `src/sparse/index/posting_list.rs`.

### 7. Whole-corpus IDF points kept per read-only segment (new for 0.9.0; consuming issue KG-2516 (a))

A sparse search with corpus-scoped IDF (`IdfParams::Corpus`) resolves its corpus filter in every segment on every
probe (`collect_corpus_points`, `src/segment/index/sparse_index/sparse_vector_index/read_view/idf.rs`): for the
whole-corpus filter (the empty `Filter`) that checks every point of the segment, once per probe. The consuming project
sends that filter on every lexical probe, so each probe costs O(points of the shard) before it reads one posting list.

A read-only segment now keeps the document count `N` and the corpus points of the whole-corpus filter
(`WholeCorpusPoints`, a `OnceLock` in `ReadOnlySparseVectorIndex`), collected by the first probe that asks for them.
The value depends only on the segment's visible points and deleted vectors, and a read-only segment changes those
only in `ReadOnlySegment::live_reload`, which forgets every sparse index's kept points before it replays a change
(also when the replay then fails part-way). Writable segments (`SparseVectorIndex`) keep nothing: they can change under
their readers. Any other filter is resolved on every probe, as before. The statistics are the ones a fresh collection
computes, so search results are unchanged; a test compares them (section "Tests of the local patches"). Changed
files: `src/segment/index/sparse_index/sparse_vector_index/read_view/idf.rs`,
`src/segment/index/sparse_index/sparse_vector_index/read_view/mod.rs`,
`src/segment/index/sparse_index/sparse_vector_index/read_only/mod.rs`,
`src/segment/index/sparse_index/sparse_vector_index.rs`, `src/segment/index/read_only/mod.rs`,
`src/segment/segment/read_only/live_reload.rs`.

### 8. Explicit int8 bounds on the scalar quantization config (new for 0.9.0; consuming ADR 0170 decision 3)

`ScalarQuantizationConfig` gets an optional `bounds: {lower, upper}` (`ScalarQuantizationBounds`, re-exported).
When it is set, `EncodedVectorsU8::encode` encodes every vector of the segment with that range and computes none:
neither the sampled quantile range nor the plain min/max range it uses when the quantile finds no interval (a segment
of fewer than 127 vectors). A vector's codes, its per-vector correction and an encoded query then depend only on the
vector and the two bounds, so the same vector has bit-identical codes and int8 score in every segment written with the
same bounds, whatever else the segment holds. Values outside the range are clipped to codes 0 and 127. When the field
is absent, encoding is unchanged, and the field is not serialized, so configs and segments written before the patch
read and compare as before. The config-mismatch optimizer compares the whole config (`mismatch_requires_rebuild`), so
a writer that opens a shard with other bounds re-quantizes it. There is no setter for a shard's quantization config;
the consuming project passes the bounds in the config it creates or loads a writer with. `Hash` leaves the bounds out,
as it leaves `quantile` out (floats); equal configs still hash equally. Changed files: `src/segment/types.rs`,
`src/quantization/encoded_vectors_u8.rs`, `src/segment/vector_storage/quantized/quantized_vectors/scalar/create.rs`,
`src/edge/reexports.rs`, and every struct literal of the config (`bounds: None`): `src/segment/compat.rs`,
`src/segment/vector_storage/dense/dense_vector_storage.rs` and test-only files. A test checks the identity (section
"Tests of the local patches").

### 9. Lexical scores in the query's term order, and public BM25 term ids (new for 0.9.0; consuming ADR 0170, C15)

A sparse search remapped its query to the segment's local term ids and sorted it by them (`remap_vector`); the batched
search then summed a point's term contributions in that order, and the plain search scored through `score_vectors`
in the same order. A segment numbers its terms in the order in which it met them, so the same point scored with the
same weights summed its float contributions in a different order in segments of different data, and its score
differed in the last bits. The consuming project appends points to a sealed shard (delta materialization) and compares
it with a shard written whole, so it needs the same bits in both.

A search now remaps its query with `IndicesTracker::remap_query`, which drops unknown terms and keeps the caller's
order; `SearchContext::new` puts the posting lists back in that order after the batch loader returns them, and the
plain search sums `weight * query_weight` over the posting lists in that order instead of calling `score_vectors`.
Both searches then add a point's contributions in the query's order in every segment. Pruning and the batch path are
unchanged otherwise; `remap_vector`, which stored vectors use, still sorts. `mod bm25` is public, so the consuming
project can compute the term ids (`bm25::token_id`, murmur3 seed 0, `|i32|`) of its own unit-only weights. Changed
files: `src/segment/index/sparse_index/indices_tracker.rs`,
`src/segment/index/sparse_index/sparse_vector_index/read_view/search.rs`, `src/sparse/index/search_context.rs`,
`src/lib.rs`. Two tests check them (section "Tests of the local patches").

## Tests of the local patches

The SDK's own `cfg(test)` baseline does not compile (missing test fixtures and undeclared features), so its unit tests
cannot run here (consuming issue KG-1404). The local patches are tested in three ways; run each from a copy of this
checkout outside the consuming project's workspace, with Rust 1.98.1.

- `tests/grayce_patches.rs` (declared in `Cargo.toml` with a notice, run with
  `cargo test --features serverless --test grayce_patches`) uses the public API and the consuming project's shard
  configuration (int8 dense vectors, BM25 sparse vectors with IDF, no HNSW graph).
  - `whole_corpus_points_give_the_same_lexical_results` (patch 7): for four lexical queries over 300 points, the
    read-only follower (which keeps the whole-corpus points, cold and warm) returns the same ids and score bits as the
    writer (which keeps none) and as itself under a non-empty corpus filter that admits every point (which bypasses
    the kept points); again after the writer deletes a third of the points and the follower live-reloads. With the
    `live_reload` forgetting removed, the second comparison fails.
  - `explicit_bounds_give_one_vector_the_same_codes_and_score_in_every_segment` (patch 8): one vector in three shards
    of different data (300 vectors in `[-1, 1]`, 300 in `[-0.3, 0.3]`, and 3 vectors, which take the small-segment
    range) has the same int8 record (correction and codes, read from `quantized.data`) in all three, and the same int8
    score bits for four queries. Without bounds the shards share no record and the scores differ.
  - `lexical_scores_do_not_depend_on_the_segments_term_order` (patch 9): three shards of the same 300 weighted points,
    written in forward order, in reverse order, and as 200 points to which a shard reopened with `EdgeShard::load`
    (no vacuum, no merge) added the last 100 in a second segment, return the same ids and score bits for 20 lexical
    queries. With the query sorted by segment-local ids again (`remap_vector`) and the plain search on
    `score_vectors`, it fails.
  - `token_ids_are_public` (patch 9): `bm25::token_id` gives the pinned murmur3 ids of three terms.
- `src/sparse/index/posting_list.rs` (patch 6): a scratch crate compiles `posting_list.rs` and
  `posting_list_common.rs` on their own and runs the file's test module (section 6).
- `src/quantization/encoded_vectors_u8.rs` (tests only; consuming issue KG-2508, risk 3): the module `vnni_tests` adds
  `test_avx2_dot_matches_scalar` and `test_sse_dot_matches_scalar` (the C kernels return the exact integer dot
  product, same bits, up to 1,040 dimensions, where every sum of codes up to 127 is below 2^24, and for random codes
  at 1,536 and 2,048) and `test_vnni_and_avx2_dot_agree`. Upstream's own tests show that both VNNI kernels return the
  exact integer dot product at every dimension, so the AVX2 and VNNI kernels score the same codes with the same bits
  up to 1,040 dimensions. A scratch crate compiles the kernels and this test module verbatim (the lines from
  `impl_score_dot_avx512_vnni` to the end of the file, plus `ALIGNMENT`) with this package's `build_quantization.rs`.
  The VNNI tests skip themselves on a CPU without VNNI; the consuming project's qualification host has AVX2 and no
  VNNI, and QEMU's TCG emulates neither AVX-VNNI nor AVX-512, so there the VNNI kernels were not run.
