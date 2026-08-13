//! Versioned deterministic weighted reciprocal-rank fusion.
//!
//! Uses integer fixed-point scoring (no floating-point nondeterminism).
//! Policy `weighted-rrf-v1` uses `k = 60` and per-lane integer weights.

use std::collections::HashSet;

use twin_core::EntityId;

use crate::error::QueryError;
use crate::types::LaneKind;

/// RRF constant.
const K: i64 = 60;
/// Fixed-point multiplier (micros).
const MICROS: i64 = 1_000_000;

/// Versioned fusion policy.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "version", rename_all = "kebab-case")]
pub enum FusionPolicy {
    WeightedRrfV1 {
        /// Per-lane integer weights.
        weights: Vec<(LaneKind, u32)>,
    },
}

impl FusionPolicy {
    /// Look up the weight for a lane (0 if unset).
    pub fn weight_for(&self, lane: LaneKind) -> u32 {
        match self {
            Self::WeightedRrfV1 { weights } => weights
                .iter()
                .find(|(l, _)| *l == lane)
                .map(|(_, w)| *w)
                .unwrap_or(0),
        }
    }

    /// Policy version string.
    pub fn version(&self) -> &'static str {
        match self {
            Self::WeightedRrfV1 { .. } => "weighted-rrf-v1",
        }
    }

    /// Default weights for all six lanes.
    pub fn default_weights() -> Vec<(LaneKind, u32)> {
        vec![
            (LaneKind::Exact, 100),
            (LaneKind::Tag, 80),
            (LaneKind::Fts, 60),
            (LaneKind::Semantic, 60),
            (LaneKind::Graph, 50),
            (LaneKind::External, 30),
            (LaneKind::Fact, 70),
        ]
    }
}

impl Default for FusionPolicy {
    fn default() -> Self {
        Self::WeightedRrfV1 {
            weights: Self::default_weights(),
        }
    }
}

/// Ordered, unique entity rankings for one lane.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LaneRanking {
    pub lane: LaneKind,
    /// Ordered entity IDs (rank 1 = first element).
    pub rankings: Vec<EntityId>,
}

impl LaneRanking {
    /// Return the 0-indexed position of `entity` in this lane.
    pub fn rank_of(&self, entity: EntityId) -> Option<usize> {
        self.rankings.iter().position(|e| *e == entity)
    }
}

/// Per-lane contribution to a fused entity.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LaneContribution {
    pub lane: LaneKind,
    /// 1-indexed rank.
    pub rank: u32,
    pub contribution_micros: i64,
}

/// A deduplicated, scored entity after fusion.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FusedEntity {
    pub entity_id: EntityId,
    pub matched_lanes: Vec<LaneKind>,
    pub score_micros: i64,
    pub per_lane: Vec<LaneContribution>,
}

/// Fuse multiple lane rankings into a deterministic, deduplicated result list.
///
/// Scoring: for each entity `e` and lane `L` where `e` appears at 1-indexed
/// rank `r`, contribution = `weight_L * MICROS / (K + r)`. Total score is the
/// sum across all matching lanes.
///
/// Results are sorted by `score_micros` descending, then `EntityId` ascending
/// for stable tie-breaking.
///
/// # Errors
///
/// Returns [`QueryError::DuplicateLaneRanking`] if two rankings share a lane,
/// or [`QueryError::DuplicateEntityInLane`] if a single ranking contains the
/// same entity twice.
pub fn fuse_rankings(
    policy: &FusionPolicy,
    rankings: &[LaneRanking],
) -> Result<Vec<FusedEntity>, QueryError> {
    let FusionPolicy::WeightedRrfV1 { weights } = policy;
    let mut seen_weights = HashSet::new();
    for (lane, weight) in weights {
        if !seen_weights.insert(*lane) {
            return Err(QueryError::DuplicatePolicyWeight(*lane));
        }
        if *weight == 0 {
            return Err(QueryError::ZeroPolicyWeight(*lane));
        }
    }

    // Reject duplicate lanes.
    let mut seen_lanes = HashSet::new();
    for r in rankings {
        if !seen_lanes.insert(r.lane) {
            return Err(QueryError::DuplicateLaneRanking(r.lane));
        }
    }

    // Reject duplicate entities within a single lane.
    for r in rankings {
        let mut seen = HashSet::new();
        for e in &r.rankings {
            if !seen.insert(*e) {
                return Err(QueryError::DuplicateEntityInLane(
                    e.as_uuid().to_string(),
                    r.lane,
                ));
            }
        }
    }

    // Collect all unique entities.
    let mut all_entities: HashSet<EntityId> = HashSet::new();
    for r in rankings {
        all_entities.extend(&r.rankings);
    }

    // Score each entity.
    let mut results: Vec<FusedEntity> = all_entities
        .into_iter()
        .map(|entity| {
            let mut matched_lanes = Vec::new();
            let mut score_micros: i64 = 0;
            let mut per_lane = Vec::new();

            for r in rankings {
                if let Some(pos) = r.rank_of(entity) {
                    let rank = (pos + 1) as u32;
                    let weight = policy.weight_for(r.lane);
                    let contribution = (weight as i64) * MICROS / (K + rank as i64);
                    score_micros += contribution;
                    matched_lanes.push(r.lane);
                    per_lane.push(LaneContribution {
                        lane: r.lane,
                        rank,
                        contribution_micros: contribution,
                    });
                }
            }

            matched_lanes.sort();
            per_lane.sort_by_key(|c| c.lane);

            FusedEntity {
                entity_id: entity,
                matched_lanes,
                score_micros,
                per_lane,
            }
        })
        .collect();

    // Sort: score descending, then EntityId ascending.
    results.sort_by(|a, b| {
        b.score_micros
            .cmp(&a.score_micros)
            .then_with(|| a.entity_id.as_uuid().cmp(&b.entity_id.as_uuid()))
    });

    Ok(results)
}
