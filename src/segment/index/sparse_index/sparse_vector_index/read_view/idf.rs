// Modified from published qdrant-edge 0.9.0: a read-only segment keeps the whole-corpus IDF
// statistics' point set between probes. See provenance/README.md.

//! IDF statistics for sparse vector scoring with the `idf` modifier.
//!
//! Statistics — the document count `N` and per-term document frequencies
//! `df(term)` — are computed either globally (over all indexed vectors) or
//! over an *IDF corpus*: the points matching a caller-supplied filter.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

use crate::common::bitvec::{BitSliceExt as _, BitVec};
use crate::common::types::{DeferredBehavior, PointOffsetType};
use crate::sparse::common::types::DimId;
use crate::sparse::index::inverted_index::InvertedIndex;
use crate::sparse::index::posting_list_common::PostingListIter as _;

use super::SparseVectorIndexReadView;
use crate::segment::common::operation_error::{OperationResult, check_process_stopped};
use crate::segment::id_tracker::IdTrackerRead;
use crate::segment::index::PayloadIndexRead;
use crate::segment::types::Filter;
use crate::segment::vector_storage::VectorStorageRead;

/// Membership representation of a corpus within one segment.
///
/// The representation drives how document frequencies are counted:
///
/// - A small corpus is kept as a sorted id list, and df is counted by
///   skipping through the query terms' posting lists — cost scales with the
///   corpus, not with posting lengths or segment size.
/// - A large corpus is kept as a dense membership mask (an id list for it
///   would cost more than the mask), and df is counted by walking the
///   posting lists against the mask.
pub(crate) enum CorpusPoints {
    SortedIds(Vec<PointOffsetType>),
    Mask(BitVec),
}

/// The document count `N` and the corpus points of the whole-corpus filter (the empty
/// [`Filter`]) in one read-only segment, collected by the first probe that asks for them.
///
/// Without it, every probe with corpus-scoped IDF over the whole corpus checks every point of
/// the segment against the empty filter (consuming project issue KG-2516). The value depends
/// only on the segment's visible points and deleted vectors, which change only in a live
/// reload; `ReadOnlySegment::live_reload` clears it before it applies a change. So a cached
/// value equals what a probe would collect.
#[derive(Default)]
pub(crate) struct WholeCorpusPoints(OnceLock<(usize, CorpusPoints)>);

impl WholeCorpusPoints {
    /// Forgets the collected points, for a segment whose points are about to change.
    pub(crate) fn clear(&mut self) {
        self.0.take();
    }

    /// The collected points, collecting them with `collect` on the first call. Concurrent first
    /// calls may each collect; they collect the same value and one is kept.
    fn get_or_collect(
        &self,
        collect: impl FnOnce() -> OperationResult<(usize, CorpusPoints)>,
    ) -> OperationResult<&(usize, CorpusPoints)> {
        if let Some(collected) = self.0.get() {
            return Ok(collected);
        }
        let collected = collect()?;
        Ok(self.0.get_or_init(|| collected))
    }
}

/// Whether `filter` is the whole-corpus filter: no condition at all.
fn is_whole_corpus(filter: &Filter) -> bool {
    let Filter {
        should,
        min_should,
        must,
        must_not,
    } = filter;
    should.is_none() && min_should.is_none() && must.is_none() && must_not.is_none()
}

impl<I, V, P, TInvertedIndex> SparseVectorIndexReadView<'_, I, V, P, TInvertedIndex>
where
    I: IdTrackerRead,
    V: VectorStorageRead,
    P: PayloadIndexRead,
    TInvertedIndex: InvertedIndex,
{
    /// Update statistics for idf-dot similarity over the given corpus.
    ///
    /// Returns the number of documents contributing to the statistics:
    /// vectors of the points matching the corpus filter, or all indexed
    /// vectors when `corpus` is `None` (global statistics).
    pub fn fill_idf_statistics(
        &self,
        idf: &mut HashMap<DimId, usize>,
        corpus: Option<&Filter>,
        is_stopped: &AtomicBool,
    ) -> OperationResult<usize> {
        match corpus {
            None => self.fill_global_idf_statistics(idf),
            Some(corpus) => self.fill_corpus_idf_statistics(idf, corpus, is_stopped),
        }
    }

    /// Global statistics: df(term) is the whole posting list length.
    fn fill_global_idf_statistics(
        &self,
        idf: &mut HashMap<DimId, usize>,
    ) -> OperationResult<usize> {
        let iter = idf.iter_mut().filter_map(|(dim_id, count)| {
            let offset = self.indices_tracker.remap_index(*dim_id)?;
            Some((count, offset))
        });
        self.inverted_index
            .posting_list_len_batch(iter, |count, len| {
                *count += len;
                Ok(())
            })?;
        Ok(self.inverted_index.vector_count())
    }

    /// Corpus-scoped statistics: df(term) counts only the posting entries of
    /// points matching the corpus filter.
    fn fill_corpus_idf_statistics(
        &self,
        idf: &mut HashMap<DimId, usize>,
        corpus: &Filter,
        is_stopped: &AtomicBool,
    ) -> OperationResult<usize> {
        let collected;
        let (document_count, corpus_points) =
            match self.whole_corpus_points.filter(|_| is_whole_corpus(corpus)) {
                Some(whole) => {
                    let (document_count, corpus_points) =
                        whole.get_or_collect(|| self.collect_corpus_points(corpus, is_stopped))?;
                    (*document_count, corpus_points)
                }
                None => {
                    collected = self.collect_corpus_points(corpus, is_stopped)?;
                    (collected.0, &collected.1)
                }
            };

        let arena = blink_alloc::Blink::new();
        let ids = idf.iter_mut().filter_map(|(dim_id, count)| {
            let offset = self.indices_tracker.remap_index(*dim_id)?;
            Some((count, offset))
        });
        match corpus_points {
            CorpusPoints::Mask(mask) => {
                self.inverted_index
                    .get_batch(ids, &arena, |count, posting_list_iter| {
                        for element in posting_list_iter.into_std_iter() {
                            if mask.get_bit(element.record_id as usize).unwrap_or(false) {
                                *count += 1;
                            }
                        }
                        Ok(())
                    })?;
            }
            CorpusPoints::SortedIds(corpus_ids) => {
                self.inverted_index
                    .get_batch(ids, &arena, |count, mut posting_list_iter| {
                        let Some(last_id) = posting_list_iter.last_id() else {
                            return Ok(());
                        };
                        for &point_offset in corpus_ids {
                            if point_offset > last_id {
                                break;
                            }
                            if posting_list_iter.skip_to(point_offset).is_some() {
                                *count += 1;
                            }
                        }
                        Ok(())
                    })?;
            }
        }
        check_process_stopped(is_stopped)?;

        Ok(document_count)
    }

    /// Resolve the corpus filter once for this segment into the set of points
    /// that match the corpus AND have this sparse vector. Points without the
    /// vector are not documents of this corpus.
    ///
    /// The cardinality estimate picks the initial representation; since it is
    /// only an estimate, the id list degrades into the mask if the actual
    /// corpus outgrows the threshold.
    fn collect_corpus_points(
        &self,
        corpus: &Filter,
        is_stopped: &AtomicBool,
    ) -> OperationResult<(usize, CorpusPoints)> {
        let total_points = self.id_tracker.total_point_count();
        // At 1/32 of the segment the sorted id list (4 bytes/id) starts to
        // outweigh the dense mask (1 bit/point).
        let id_list_threshold = (total_points / 32).max(128);

        let cardinality = self.payload_index.estimate_cardinality(corpus)?;

        let deleted_vectors = self.vector_storage.deleted_vector_bitslice();

        let mut document_count: usize = 0;
        let mut corpus_ids: Vec<PointOffsetType> = Vec::new();
        let mut corpus_mask: Option<BitVec> =
            (cardinality.exp > id_list_threshold).then(|| BitVec::repeat(false, total_points));

        let points_iter = self.payload_index.iter_filtered_points(
            corpus,
            &cardinality,
            is_stopped,
            DeferredBehavior::VisibleOnly,
        )?;
        for point_offset in points_iter {
            // The deleted-vector bitvec grows lazily; an out-of-bounds bit
            // means the vector was never marked deleted.
            let has_vector = !deleted_vectors
                .get_bit(point_offset as usize)
                .unwrap_or(false);
            if !has_vector {
                continue;
            }
            document_count += 1;

            match &mut corpus_mask {
                Some(mask) => mask.set(point_offset as usize, true),
                None => {
                    corpus_ids.push(point_offset);
                    if corpus_ids.len() > id_list_threshold {
                        // The estimate undershot; degrade to the dense mask.
                        let mut mask = BitVec::repeat(false, total_points);
                        for &id in &corpus_ids {
                            mask.set(id as usize, true);
                        }
                        corpus_ids = Vec::new();
                        corpus_mask = Some(mask);
                    }
                }
            }
        }
        check_process_stopped(is_stopped)?;

        let corpus_points = match corpus_mask {
            Some(mask) => CorpusPoints::Mask(mask),
            None => {
                // `skip_to` only moves forward, so probe in ascending order.
                corpus_ids.sort_unstable();
                CorpusPoints::SortedIds(corpus_ids)
            }
        };
        Ok((document_count, corpus_points))
    }
}
