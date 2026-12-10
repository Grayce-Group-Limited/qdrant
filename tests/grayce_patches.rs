// Added to published qdrant-edge 0.9.0: tests of local patches 7, 8 and 9 through the public API,
// with the shard configuration the knowledge graph writes. See provenance/README.md.

// The knowledge graph writes its shards with these deprecated settings.
#![allow(deprecated)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Once;

use qdrant_edge::{
    Condition, Distance, EdgeConfig, EdgeOptimizersConfig, EdgeShard, EdgeShardRead,
    EdgeSparseVectorParamsBuilder, EdgeVectorParamsBuilder, FeatureFlags, Filter, HnswIndexConfig,
    IdfCorpusParams, IdfParams, Modifier, NamedQuery, PointId, PointInsertOperations,
    PointOperations, PointStructPersisted, QuantizationConfig, QuantizationSearchParams, QueryEnum,
    QueryRequestBuilder, ReadOnlyEdgeShard, ScoredPoint, ScoringQuery, SearchParams, SparseVector,
    UpdateOperation, VectorInternal, VectorStructInternal, VectorStructPersisted,
    init_feature_flags,
};

const DIMENSIONS: usize = 64;

/// A read-only open needs the segment manifest, which the writer writes under this flag.
fn init_flags() {
    static FLAGS: Once = Once::new();
    FLAGS.call_once(|| {
        let mut flags = FeatureFlags::default();
        flags.write_segment_manifest = true;
        init_feature_flags(flags);
    });
}

/// A small deterministic generator: the tests need varied data, not good randomness.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    /// A value in `[-scale, scale]`.
    fn unit(&mut self, scale: f32) -> f32 {
        (self.next() % 20001) as f32 / 10000.0 * scale - scale
    }
}

/// The shard configuration of the knowledge graph's corpus shards, with `quantization`.
fn config(quantization: serde_json::Value) -> EdgeConfig {
    let quantization: QuantizationConfig = serde_json::from_value(quantization).unwrap();
    EdgeConfig {
        on_disk_payload: Some(false),
        vectors: HashMap::from([(
            "dense".into(),
            EdgeVectorParamsBuilder::new(DIMENSIONS, Distance::Dot)
                .on_disk(true)
                .quantization_config(quantization)
                .build(),
        )]),
        sparse_vectors: HashMap::from([(
            "bm25".into(),
            EdgeSparseVectorParamsBuilder::new()
                .modifier(Modifier::Idf)
                .full_scan_threshold(0)
                .on_disk(true)
                .build(),
        )]),
        hnsw_config: Some(HnswIndexConfig {
            m: 0,
            payload_m: None,
            ef_construct: 100,
            full_scan_threshold: 16,
            max_indexing_threads: 1,
            ..Default::default()
        }),
        optimizers: Some(EdgeOptimizersConfig {
            indexing_threshold: Some(1),
            default_segment_number: Some(1),
            max_segment_size: Some(16384),
            vacuum_min_vector_number: Some(1),
            deleted_threshold: Some(0.0),
            ..Default::default()
        }),
        max_search_threads: Some(1),
        ..Default::default()
    }
}

fn int8(bounds: Option<(f32, f32)>) -> serde_json::Value {
    let mut scalar = serde_json::json!({"type": "int8", "quantile": 0.99, "memory": "pinned"});
    if let Some((lower, upper)) = bounds {
        scalar["bounds"] = serde_json::json!({"lower": lower, "upper": upper});
    }
    serde_json::json!({ "scalar": scalar })
}

fn point(id: u64, dense: Vec<f32>, terms: &[(u32, f32)]) -> PointStructPersisted {
    let mut vectors = HashMap::from([("dense".to_string(), VectorInternal::Dense(dense))]);
    if !terms.is_empty() {
        let sparse = SparseVector::new(
            terms.iter().map(|(index, _)| *index).collect(),
            terms.iter().map(|(_, weight)| *weight).collect(),
        )
        .unwrap();
        vectors.insert("bm25".to_string(), VectorInternal::Sparse(sparse));
    }
    PointStructPersisted {
        id: PointId::NumId(id),
        vector: VectorStructPersisted::from(VectorStructInternal::Named(vectors)),
        payload: None,
    }
}

/// Writes `points` into a new shard in `path`, optimized and flushed as the knowledge graph
/// writes its shards, and returns the writer.
fn write(path: &Path, config: EdgeConfig, points: Vec<PointStructPersisted>) -> EdgeShard {
    init_flags();
    let writer = EdgeShard::new(path, config).unwrap();
    for batch in points.chunks(64) {
        writer
            .update(UpdateOperation::PointOperation(
                PointOperations::UpsertPoints(PointInsertOperations::PointsList(batch.to_vec())),
            ))
            .unwrap();
    }
    writer.optimize().unwrap();
    writer.flush().unwrap();
    writer
}

/// Every hit of a query as `(id, score bits)`, in rank order.
fn hits(points: Vec<ScoredPoint>) -> Vec<(PointId, u32)> {
    points
        .into_iter()
        .map(|point| (point.id, point.score.to_bits()))
        .collect()
}

fn lexical(terms: &[(u32, f32)], corpus: Filter) -> qdrant_edge::QueryRequest {
    let query = SparseVector::new(
        terms.iter().map(|(index, _)| *index).collect(),
        terms.iter().map(|(_, weight)| *weight).collect(),
    )
    .unwrap();
    QueryRequestBuilder::new(1000)
        .query(ScoringQuery::Vector(QueryEnum::Nearest(NamedQuery::new(
            VectorInternal::Sparse(query),
            "bm25",
        ))))
        .params(SearchParams {
            idf: Some(IdfParams::Corpus(IdfCorpusParams { corpus })),
            ..SearchParams::default()
        })
        .build()
}

/// A corpus filter that admits every point but is not the empty filter, so a read-only segment
/// collects the corpus points for the query instead of reusing them.
fn every_point_but_not_empty() -> Filter {
    Filter::new_must_not(Condition::HasId(
        [PointId::NumId(u64::MAX)].into_iter().collect(),
    ))
}

fn lexical_points(generator: &mut Lcg, count: u64) -> Vec<PointStructPersisted> {
    (0..count)
        .map(|id| {
            let terms: Vec<(u32, f32)> = (0..1 + generator.next() % 6)
                .map(|_| generator.next() as u32 % 40)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|index| (index, 1.0 + (generator.next() % 3) as f32))
                .collect();
            point(id, vec![0.1; DIMENSIONS], &terms)
        })
        .collect()
}

const QUERIES: [&[(u32, f32)]; 4] = [
    &[(3, 1.0)],
    &[(1, 1.0), (7, 2.0)],
    &[(0, 1.0), (13, 1.0), (39, 1.0)],
    &[(5, 0.5), (6, 1.5), (8, 1.0), (21, 1.0)],
];

/// Patch 7: a read-only follower that keeps the whole-corpus points of a sealed segment ranks
/// and scores every lexical query exactly as the writer, which keeps none, and as the follower
/// itself under a non-empty corpus filter that admits the same points, which bypasses the kept
/// points. Equal again after the writer deletes points and the follower live-reloads.
#[test]
fn whole_corpus_points_give_the_same_lexical_results() {
    let directory = tempfile::tempdir().unwrap();
    let mut generator = Lcg(7);
    let writer = write(
        directory.path(),
        config(int8(None)),
        lexical_points(&mut generator, 300),
    );
    let follower =
        ReadOnlyEdgeShard::open_mmap(directory.path(), Some(config(int8(None)))).unwrap();

    compare(&writer, &follower);

    writer
        .update(UpdateOperation::PointOperation(
            PointOperations::DeletePoints {
                ids: (0..300).step_by(3).map(PointId::NumId).collect(),
            },
        ))
        .unwrap();
    writer.flush().unwrap();
    follower.live_reload().unwrap();
    compare(&writer, &follower);
}

fn compare(writer: &EdgeShard, follower: &impl EdgeShardRead) {
    for terms in QUERIES {
        let expected = hits(writer.query(lexical(terms, Filter::default())).unwrap());
        assert!(!expected.is_empty());
        // The first query collects the points, the second reuses them.
        for _ in 0..2 {
            let kept = hits(follower.query(lexical(terms, Filter::default())).unwrap());
            assert_eq!(kept, expected);
        }
        let collected = hits(
            follower
                .query(lexical(terms, every_point_but_not_empty()))
                .unwrap(),
        );
        assert_eq!(collected, expected);
    }
}

/// The int8 score of point `id` for `query` under a quantized search without rescoring.
fn int8_score(shard: &impl EdgeShardRead, query: &[f32], id: u64) -> u32 {
    let request = QueryRequestBuilder::new(1000)
        .query(ScoringQuery::Vector(QueryEnum::Nearest(NamedQuery::new(
            VectorInternal::Dense(query.to_vec()),
            "dense",
        ))))
        .params(SearchParams {
            quantization: Some(QuantizationSearchParams {
                ignore: false,
                rescore: Some(false),
                oversampling: None,
            }),
            ..SearchParams::default()
        })
        .build();
    shard
        .query(request)
        .unwrap()
        .into_iter()
        .find(|point| point.id == PointId::NumId(id))
        .unwrap()
        .score
        .to_bits()
}

/// The int8 records of the only dense segment of the shard in `path`: one per point, each the
/// vector's correction and its codes.
fn int8_records(path: &Path) -> HashSet<Vec<u8>> {
    let files: Vec<PathBuf> = walk(path)
        .into_iter()
        .filter(|file| {
            file.file_name()
                .is_some_and(|name| name == "quantized.data")
        })
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    let data = std::fs::read(&files[0]).unwrap();
    let record = DIMENSIONS + size_of::<f32>();
    assert_eq!(data.len() % record, 0);
    data.chunks(record).map(<[u8]>::to_vec).collect()
}

fn walk(path: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(path).unwrap() {
        let entry = entry.unwrap().path();
        if entry.is_dir() {
            files.extend(walk(&entry));
        } else {
            files.push(entry);
        }
    }
    files
}

/// A shard in a new directory of `count` points with components in `[-scale, scale]`, plus
/// point `u64::MAX` with `shared`.
fn shard(
    bounds: Option<(f32, f32)>,
    seed: u64,
    count: u64,
    scale: f32,
    shared: &[f32],
) -> (tempfile::TempDir, impl EdgeShardRead) {
    let directory = tempfile::tempdir().unwrap();
    let mut generator = Lcg(seed);
    let mut points: Vec<_> = (0..count)
        .map(|id| {
            let vector = (0..DIMENSIONS).map(|_| generator.unit(scale)).collect();
            point(id, vector, &[])
        })
        .collect();
    points.push(point(u64::MAX, shared.to_vec(), &[]));
    let config = config(int8(bounds));
    write(directory.path(), config.clone(), points).finish();
    let reader = ReadOnlyEdgeShard::open_mmap(directory.path(), Some(config)).unwrap();
    (directory, reader)
}

/// Patch 8: with explicit bounds, one vector in segments of different data gets the same int8
/// codes and correction, and the same int8 score for every query. Without them it gets neither.
/// The third segment is small enough for the plain min/max range that the bounds replace too.
#[test]
fn explicit_bounds_give_one_vector_the_same_codes_and_score_in_every_segment() {
    let mut generator = Lcg(11);
    let shared: Vec<f32> = (0..DIMENSIONS).map(|_| generator.unit(0.5)).collect();
    let queries: Vec<Vec<f32>> = (0..4)
        .map(|_| (0..DIMENSIONS).map(|_| generator.unit(1.0)).collect())
        .collect();
    let segments = |bounds| {
        [
            shard(bounds, 1, 300, 1.0, &shared),
            shard(bounds, 2, 300, 0.3, &shared),
            shard(bounds, 3, 3, 0.8, &shared),
        ]
    };

    let bounded = segments(Some((-1.0, 1.0)));
    let records: Vec<_> = bounded
        .iter()
        .map(|(directory, _)| int8_records(directory.path()))
        .collect();
    let common: Vec<_> = records[0]
        .iter()
        .filter(|record| records[1..].iter().all(|other| other.contains(*record)))
        .collect();
    assert_eq!(
        common.len(),
        1,
        "exactly the shared vector's record is in every segment"
    );
    for query in &queries {
        let scores: Vec<_> = bounded
            .iter()
            .map(|(_, reader)| int8_score(reader, query, u64::MAX))
            .collect();
        assert!(scores.iter().all(|score| *score == scores[0]), "{scores:?}");
    }

    let computed = segments(None);
    let records: Vec<_> = computed
        .iter()
        .map(|(directory, _)| int8_records(directory.path()))
        .collect();
    assert!(records[0].is_disjoint(&records[1]));
    let query = &queries[0];
    assert_ne!(
        int8_score(&computed[0].1, query, u64::MAX),
        int8_score(&computed[1].1, query, u64::MAX),
    );
}

/// Points of up to 12 of 60 terms each, with weights that are not short binary fractions, so
/// that sums in another order round differently.
fn weighted_points(generator: &mut Lcg, count: u64) -> Vec<PointStructPersisted> {
    (0..count)
        .map(|id| {
            let terms: Vec<(u32, f32)> = (0..1 + generator.next() % 12)
                .map(|_| generator.next() as u32 % 60)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|index| (index, 0.1 + (generator.next() % 1000) as f32 / 997.0))
                .collect();
            point(id, vec![0.1; DIMENSIONS], &terms)
        })
        .collect()
}

/// Every hit of a query as `(id, score bits)`, by id: tied hits may come in any order.
fn hit_set(points: Vec<ScoredPoint>) -> Vec<(u64, u32)> {
    let mut hits: Vec<_> = hits(points)
        .into_iter()
        .map(|(id, bits)| match id {
            PointId::NumId(id) => (id, bits),
            PointId::Uuid(_) => panic!("numeric ids only"),
        })
        .collect();
    hits.sort_unstable();
    hits
}

/// Patch 9: a point's lexical score bits do not depend on the segment that holds it. Three
/// shards hold the same points: one written in id order, one in reverse order (its segment meets
/// the terms in another order, so it numbers them differently), and one whose last third was
/// written into a second segment of a reopened shard that is not vacuumed (a delta). Every query,
/// its terms in ascending order with weights that make the order of a sum matter, gets the same
/// hits with the same score bits from all three.
#[test]
fn lexical_scores_do_not_depend_on_the_segments_term_order() {
    let mut generator = Lcg(13);
    let points = weighted_points(&mut generator, 300);
    let forward = tempfile::tempdir().unwrap();
    write(forward.path(), config(int8(None)), points.clone()).finish();
    let reverse = tempfile::tempdir().unwrap();
    write(
        reverse.path(),
        config(int8(None)),
        points.iter().rev().cloned().collect(),
    )
    .finish();
    let delta = tempfile::tempdir().unwrap();
    write(delta.path(), config(int8(None)), points[..200].to_vec()).finish();
    let mut reopened = config(int8(None));
    reopened.optimizers = Some(EdgeOptimizersConfig {
        indexing_threshold: Some(1),
        default_segment_number: Some(usize::MAX),
        max_segment_size: Some(16384),
        vacuum_min_vector_number: Some(usize::MAX),
        deleted_threshold: Some(1.0),
        ..Default::default()
    });
    let writer = EdgeShard::load(delta.path(), Some(reopened)).unwrap();
    writer
        .update(UpdateOperation::PointOperation(
            PointOperations::UpsertPoints(PointInsertOperations::PointsList(
                points[200..].to_vec(),
            )),
        ))
        .unwrap();
    writer.optimize().unwrap();
    writer.flush().unwrap();
    writer.finish();
    let shards: Vec<_> = [&forward, &reverse, &delta]
        .into_iter()
        .map(|directory| {
            ReadOnlyEdgeShard::open_mmap(directory.path(), Some(config(int8(None)))).unwrap()
        })
        .collect();
    assert!(shards[2].segments_count() > shards[0].segments_count());
    for _ in 0..20 {
        let terms: Vec<(u32, f32)> = (0..2 + generator.next() % 8)
            .map(|_| generator.next() as u32 % 60)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|index| (index, 1.0 + (generator.next() % 3) as f32))
            .collect();
        let expected = hit_set(shards[0].query(lexical(&terms, Filter::default())).unwrap());
        assert!(!expected.is_empty());
        for shard in &shards[1..] {
            assert_eq!(
                hit_set(shard.query(lexical(&terms, Filter::default())).unwrap()),
                expected,
                "{terms:?}"
            );
        }
    }
}

/// Patch 9: `bm25::token_id` is public and is murmur3 x86_32 (seed 0) of the term's UTF-8 bytes,
/// read as `i32`, absolute value. The ids are pinned: the consuming project stores them in sealed
/// shards, so a change of the hash is a format change there. "silver" hashes above `i32::MAX`.
#[test]
fn token_ids_are_public() {
    assert_eq!(qdrant_edge::bm25::token_id("copper"), 1_068_379_420);
    assert_eq!(qdrant_edge::bm25::token_id("silver"), 1_872_054_170);
    assert_eq!(qdrant_edge::bm25::token_id("a"), 1_009_084_850);
}
