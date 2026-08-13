# Week 6 — 하이브리드 쿼리와 일관성: twin-query

> 8주 커리큘럼 6주차. 20장, 실습 포함.

---

## Slide 1 — 이번 주 목표

`twin-query`는 **저장소 무관, 프로토콜 전용** 크레이트입니다 — SQL도 DB도 없이 요청 타입과 결정론적 융합 수학만 소유합니다.

이번 주가 끝나면 여러분은:

- 7개 검색 레인(Exact/Tag/Fts/Semantic/Graph/External/Fact)을 설명한다
- RRF(Reciprocal Rank Fusion) 가중 융합 공식을 손계산한다
- 하드 필터가 융합 *전에* 실행됨을 증명한다
- 세 일관성 모드(Fast/Fresh/AsOf)의 차이를 코드로 추적한다
- 쿼리 예산(QueryBudget)의 하드 한계를 나열한다
- "권한은 유사성에서 추론되지 않는다"를 설명한다

---

## Slide 2 — twin-query의 헌장

```
┌─────────────────────────────────────────────────┐
│ twin-query (프로토콜 + 수학, SQL/DB 없음)        │
│   - HybridQueryRequest, HardFilters, LaneKind    │
│   - fuse_rankings (RRF, 정수 고정소수점)         │
│   - validate_request (순수 함수, I/O 없음)       │
└────────────────┬────────────────────────────────┘
                 │ 검증된 요청 전달
                 ▼
┌─────────────────────────────────────────────────┐
│ twin-storage-postgres (실행)                     │
│   - execute_hybrid_query                         │
│   - 각 레인 → LaneRanking 생성                   │
│   - fuse_rankings 호출                           │
│   - 결과를 PostgreSQL로 재검증                   │
└─────────────────────────────────────────────────┘
```

> "정책과 실행의 분리. twin-query는 직렬화 가능한 요청과 결정론적 융합을 소유한다. SQL/저장소 의존성이 없다."
> — `architecture/query-and-consistency.md:7-27`

---

## Slide 3 — 7개 검색 레인 (LaneKind)

```rust
// twin-query/src/types.rs:12-24
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    Exact,    // 엔티티 ID 직접 조회
    Tag,      // 패싯/네임스페이스 태그 필터
    Fts,      // 전문 검색 (any-term)
    Semantic, // 벡터 임베딩 ANN
    Graph,    // 관계 그래프 순회 (BFS)
    External, // 호출자 제공 투영 후보
    Fact,     // 타입화 사실/술어 조회
}
```

**enabled_lanes: Vec<LaneKind>** — 비어있지 않고, 중복 없는 리스트. 각 레인은 해당하는 term 필드가 채워져 있어야 합니다.

---

## Slide 4 — 레인-Term 계약

각 레인이 요구하는 term 필드 (`validation.rs:30-49`):

| 레인 | 필수 term 필드 | 누락 시 에러 |
|---|---|---|
| `Exact` | `terms.entity_ids` 비어있지 않음 | `LaneMissingTerms { Exact }` |
| `Tag` | `terms.facet_constraints` 비어있지 않음 | `LaneMissingTerms { Tag }` |
| `Fts` | `terms.fts_text` 존재 + 비공백 | `LaneMissingTerms { Fts }` |
| `Semantic` | `terms.semantic`이 `Some` | `LaneMissingTerms { Semantic }` |
| `Graph` | `terms.graph_starts` 비어있지 않음 | `LaneMissingTerms { Graph }` |
| `External` | (요구사항 없음 — 항상 허용) | — |
| `Fact` | `terms.fact`이 `Some` | `LaneMissingTerms { Fact }` |

> 빈 enabled_lanes → `EmptyLanes`. 중복 → `DuplicateLane`.

---

## Slide 5 — HybridQueryRequest

```rust
// types.rs:227-236
pub struct HybridQueryRequest {
    pub filters: HardFilters,          // 하드 필터 (융합 전)
    pub terms: QueryTerms,             // 각 레인의 검색어
    pub enabled_lanes: Vec<LaneKind>,  // 비어있지 않음, 중복 없음
    pub consistency: QueryConsistency, // Fast | Fresh | AsOf
    pub explanation: ExplanationLevel, // Minimal | Detailed
    pub budget: QueryBudget,           // 시간/개수/깊이 한계
}
```

```rust
// types.rs:141-154
pub struct QueryTerms {
    pub entity_ids: Vec<EntityId>,
    pub facet_constraints: Vec<FacetConstraint>,
    pub fts_text: Option<String>,
    pub graph_starts: Vec<EntityId>,
    pub semantic: Option<SemanticQueryTerms>,
    pub fact: Option<FactQueryTerms>,
}
```

---

## Slide 6 — HardFilters (융합 전 강제)

```rust
// types.rs:127-138
pub struct HardFilters {
    pub target_space: SpaceId,
    pub target_profiles: Vec<ProfileNamespace>,      // 1..=64
    pub permitted_scope_roots: Vec<ScopeId>,         // 1..=1024
    pub recursive_scopes: bool,
    pub type_constraints: Vec<FacetConstraint>,
    pub canonical_assertions_only: bool,
}
```

> "이 필터들은 후보 융합 전에 실행된다 ... 어떤 레인도 필터링된 후보를 재도입할 수 없다."
> — `query-and-consistency.md:178-191`

**핵심 불문律:**
> "빈 허용-scope 집합은 모든 결과를 거부한다; 권한은 유사성이나 그래프 도달성에서 추론되지 않는다."

64 프로필 한계의 이유: 워킹 메모리 CTE가 PostgreSQL의 65,535 바인드 파라미터 한계 아래로 유지하기 위해.

---

## Slide 7 — QueryBudget과 하드 한계

```rust
// types.rs:77-107
pub struct QueryBudget {
    pub max_elapsed_ms: u32,         // 기본 5,000 / 최대 60,000
    pub max_results: u32,            // 기본 50 / 최대 1,000
    pub max_candidates: u32,         // 기본 1,000 / 최대 10,000
    pub max_graph_depth: u32,        // 기본 3 / 최대 10
    pub max_graph_nodes: u32,        // 기본 100 / 최대 10,000
    pub max_graph_edges: u32,        // 기본 200 / 최대 20,000
    pub max_type_expansions: u32,    // 기본 10 / 최대 100
    pub max_reconciliations: u32,    // 기본 5 / 최대 50
    pub max_explanation_bytes: u32,  // 기본 4,096 / 최대 1,048,576
}
```

> "모든 것이 한계가 있다. 예산 잘림은 결과에 가시적이어야 한다."
> — `query-and-consistency.md:282-303`

---

## Slide 8 — 융합: 가중 RRF (1/2) — 공식

`fusion.rs:14-16`의 상수:

```rust
const K: i64 = 60;           // RRF 상수
const MICROS: i64 = 1_000_000; // 고정소수점 승수 (부동소수점 비결정론 방지)
```

점수 공식: 엔티티 `e`가 레인 `L`에서 1-인덱스 순위 `r`이라면:

```
기여 = weight_L × MICROS / (K + r)
총점 = 모든 매칭 레인의 기여 합
```

**모든 정수 연산** — 부동소수점 비결정론이 없습니다.

**기본 가중치** (`fusion.rs:48-58`):

| 레인 | 가중치 |
|---|---|
| Exact | 100 |
| Fact | 70 |
| Tag | 80 |
| Fts | 60 |
| Semantic | 60 |
| Graph | 50 |
| External | 30 |

---

## Slide 9 — 융합: 가중 RRF (2/2) — 손계산 예

**시나리오:** 엔티티 E가 FTS 레인에서 순위 1, Exact 레인에서 순위 3

```
FTS 기여:   60 × 1,000,000 / (60 + 1) = 983,606 마이크로
Exact 기여: 100 × 1,000,000 / (60 + 3) = 1,587,301 마이크로
총점:       983,606 + 1,587,301 = 2,570,907 마이크로
```

테스트 검증 (`query_tests.rs:974-990`): 단일 레인, 가중치 100, 순위 1 → `100 × 1,000,000 / 61 = 1,639,344`.

**정렬 순서** (`fusion.rs:194-198`):
1. `score_micros` 내림차순
2. `EntityId` 오름차순 (안정적 타이브레이크)

---

## Slide 10 — 융합 타입

```rust
// fusion.rs:70-100
pub struct LaneRanking {
    pub lane: LaneKind,
    pub rankings: Vec<EntityId>,  // 순위 1 = 첫 요소
}

pub struct FusedEntity {
    pub entity_id: EntityId,
    pub matched_lanes: Vec<LaneKind>,
    pub score_micros: i64,
    pub per_lane: Vec<LaneContribution>,
}

pub struct LaneContribution {
    pub lane: LaneKind,
    pub rank: u32,
    pub contribution_micros: i64,
}
```

```rust
pub fn fuse_rankings(
    policy: &FusionPolicy,
    rankings: &[LaneRanking],
) -> Result<Vec<FusedEntity>, QueryError>
```

---

## Slide 11 — 융합 에러 (결정론적 강제)

```rust
// fusion.rs:126-128, 에러 케이스
pub enum QueryError {
    DuplicatePolicyWeight,    // 같은 레인 가중치 2번
    ZeroPolicyWeight,         // 가중치 0 (항상 거부)
    DuplicateLaneRanking,     // 같은 레인 랭킹 2개
    DuplicateEntityInLane,    // 한 레인 내 같은 엔티티 2번
    // ...
}
```

> 가중치 0은 거부된다 — 점수에 기여하지 않는 레인을 "비활성"으로 표시하는 대신 enabled_lanes에서 제거해야 한다.

이것은 "우연히" 레인을 끄는 것을 방지합니다. 의도적이려면 명시적으로 제거.

---

## Slide 12 — 응답: HybridQueryResponse

```rust
// types.rs:504-512
pub struct HybridQueryResponse {
    pub results: Vec<QueryResult>,
    pub fusion_policy_version: String,
    pub applied_budget: QueryBudget,
    pub truncated: bool,
    pub truncation_reasons: Vec<String>,
    pub consistency: ConsistencyOutcome,
}
```

각 `QueryResult`는 **필수적으로** `minimal_explanation`을 가집니다 (불변량 #12):

```rust
// types.rs:476-491
pub struct QueryResult {
    pub entity_id: EntityId,
    pub label: String,
    pub scope_id: ScopeId,
    pub profile: ProfileNamespace,
    pub matched_lanes: Vec<LaneKind>,
    pub score_micros: i64,
    pub minimal_explanation: MinimalExplanation, // 필수
    pub detailed_explanation: Option<...>,        // 선택 (opt-in)
    // ...
}
```

> "상세 설명은 opt-in일 수 있지만, 모든 결과는 최소 매치/출처/권위/신선도 메타데이터를 노출해야 한다."

---

## Slide 13 — 일관성 결과 보고

```rust
// types.rs:494-501
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ConsistencyOutcome {
    Fast,
    FreshEstablished,
    FreshUnavailable,
    AsOfResolved { boundary_ledger: i64 },
}
```

> "API는 fast 모드를 워터마크 없이 현재라고 표시해서는 안 된다."
> — `query-and-consistency.md`

- **Fast** — 최신 투영 (stale 가능, 워터마크로 판단)
- **FreshEstablished** — 요청 출처에 대해 조정 성공
- **FreshUnavailable** — 조정 실패 (이유 명시)
- **AsOfResolved** — 경계에서 정규 이벤트로 재구성

---

## Slide 14 — Semantic 레인 (엄격한 검증)

```rust
// types.rs:179-191
pub struct SemanticQueryTerms {
    pub model_provider: String,
    pub model_name: String,
    pub model_revision: String,
    pub projector_version: String,
    pub memory_unit_policy: String,
    pub entity_aggregation_policy: String,  // 반드시 "entity-max-unit-v1"
    pub coverage_policy: String,            // 반드시 "distinct-entity-v1"
    pub query_vector: Vec<f32>,             // 1..=4096 차원, 유한, 단위 정규화
}
```

검증 (`validation.rs:108-154`):
- `query_vector` 1-4096 차원 (`SEMANTIC_VECTOR_HARD_MAX_DIMENSIONS = 4096`)
- 모든 원소 유한 (NaN/Inf 거부)
- 단위 정규화: 제곱합이 1.0 ± 0.001

> 의미 레인은 게이트가 열려 있어야 활성화 (500문항 ≥0.97 채택 게이트).

---

## Slide 15 — Fact 레인과 Graph 레인

**Fact 레인** (`types.rs:156-176`):
```rust
pub struct FactQueryTerms {
    pub predicate: String,           // 반드시 ":" 포함 (네임스페이스)
    pub state: Option<String>,       // affirmed | negated | uncertain
    pub role: Option<String>,        // 네임스페이스
    pub max_derivation_depth: u32,   // <= 32
    // 파이프라인 버전 필드들
}
```

**Graph 레인** — `graph_starts`에서 시작하는 유계 반복 BFS:
- `max_graph_depth` (기본 3)
- `max_graph_nodes` (기본 100)
- `max_graph_edges` (기본 200)

Graph BFS는 `active_relations`를 사용하되, 각 간선을 `relation_lifecycle_history`에 대해 재검증.

---

## Slide 16 — 워킹 메모리 (두 번째 쿼리 프로토콜)

```rust
// types.rs:279-287
pub struct WorkingMemoryRequest {
    pub task_key: String,             // <= 256 바이트
    pub filters: HardFilters,
    pub consistency: QueryConsistency,// Fresh 금지
    pub lenses: Vec<LensSelection>,   // 1..=16, 정확한 렌즈 버전
    pub selector: ClaimSelector,
    pub budget: QueryBudget,
}
```

검증 (`validation.rs:260-351`):
- `canonical_assertions_only` 금지 (워킹 메모리는 후보 클레임을 위한 것)
- `Fresh` 금지
- 각 Claim의 증거 슬라이스 ID, referent ID를 **Rust에서 재계산하여 재검증**

> 워킹 메모리는 호출자가 정확한 팩/렌즈 버전을 선택하게 하고, 반환 전 모든 클레임 증거를 PostgreSQL에 대해 재검증한다.

---

## Slide 17 — 실습 준비

이번 주는 **DB 없이** 진행 — `twin-query`는 순수 Rust입니다.

```bash
cd /root/works/26/knowledge-twin
cargo test -p twin-query  # 모두 통과 확인
```

**4개 실습:**
1. RRF 점수 손계산 + 코드 검증
2. 하드 필터 + 레인-Term 계약 위반 실험
3. 다중 레인 융합 시뮬레이션
4. 금지 의존성 테스트 읽기

---

## Slide 18 — 실습 6-A: RRF 점수 손계산

`/tmp/kt-lab-w6/` 프로젝트:

```toml
[dependencies]
twin-query = { path = "/root/works/26/knowledge-twin/crates/twin-query" }
twin-core = { path = "/root/works/26/knowledge-twin/crates/twin-core" }
```

```rust
use twin_query::{fuse_rankings, FusionPolicy, LaneKind, LaneRanking};
use twin_core::EntityId;
use uuid::Uuid;

fn main() {
    let e1 = EntityId::from_uuid(Uuid::nil());
    let e2 = EntityId::from_uuid(Uuid::from_u128(1));

    // FTS 레인: [e1, e2]
    let fts = LaneRanking {
        lane: LaneKind::Fts,
        rankings: vec![e1, e2],
    };

    let policy = FusionPolicy::WeightedRrfV1 {
        weights: vec![(LaneKind::Fts, 60)],
    };

    let fused = fuse_rankings(&policy, &[fts]).unwrap();
    for entity in &fused {
        println!("엔티티 {} 점수: {} 마이크로",
            entity.entity_id, entity.score_micros);
    }

    // 손계산 검증: e1 순위 1 → 60×1,000,000/(60+1) = 983,606
    assert_eq!(fused[0].score_micros, 983_606);
    // e2 순위 2 → 60×1,000,000/(60+2) = 967,741
    assert_eq!(fused[1].score_micros, 967_741);
    println!("✓ 손계산과 일치");
}
```

**과제:** Exact 레인(가중치 100)을 추가하고, e1이 두 레인 모두에서 순위 1일 때 점수를 계산하시오.

---

## Slide 19 — 실습 6-B: 검증 위반 실험

```rust
use twin_query::{validate_request, HybridQueryRequest, HardFilters,
                 QueryTerms, LaneKind, QueryConsistency, ExplanationLevel,
                 QueryBudget, QueryError};
use twin_core::{SpaceId, ScopeId, ProfileNamespace};

let req = HybridQueryRequest {
    filters: HardFilters {
        target_space: SpaceId::new(),
        target_profiles: vec![ProfileNamespace::new("lab").unwrap()],
        permitted_scope_roots: vec![ScopeId::new()],
        recursive_scopes: true,
        type_constraints: vec![],
        canonical_assertions_only: false,
    },
    terms: QueryTerms {
        entity_ids: vec![],           // 비어있음
        facet_constraints: vec![],
        fts_text: None,               // 비어있음
        graph_starts: vec![],
        semantic: None,
        fact: None,
    },
    enabled_lanes: vec![LaneKind::Exact],  // Exact는 entity_ids 필요
    consistency: QueryConsistency::Fast,
    explanation: ExplanationLevel::Minimal,
    budget: QueryBudget::default(),
};

match validate_request(&req) {
    Err(QueryError::LaneMissingTerms { lane, .. }) => {
        println!("✓ 올바르게 거부: {:?} 레인에 term 없음", lane);
    }
    other => panic!("예상과 다름: {:?}", other),
}
```

**과제:**
1. 빈 `enabled_lanes` → `EmptyLanes` 트리거
2. 중복 레인 → `DuplicateLane` 트리거
3. `max_results: 0` → 예산 검증 에러 트리거

---

## Slide 20 — 실습 6-C & 6-D: 다중 레인 융합 + 정리

**6-C: 3개 레인 융합 시뮬레이션:**

```rust
let e1 = EntityId::from_uuid(Uuid::nil());
let e2 = EntityId::from_uuid(Uuid::from_u128(1));
let e3 = EntityId::from_uuid(Uuid::from_u128(2));

let rankings = vec![
    LaneRanking { lane: LaneKind::Fts,    rankings: vec![e1, e2, e3] },
    LaneRanking { lane: LaneKind::Tag,    rankings: vec![e2, e1] },
    LaneRanking { lane: LaneKind::Exact,  rankings: vec![e3] },
];

let policy = FusionPolicy::WeightedRrfV1 {
    weights: vec![
        (LaneKind::Fts, 60), (LaneKind::Tag, 80), (LaneKind::Exact, 100),
    ],
};

let fused = fuse_rankings(&policy, &rankings).unwrap();
println!("순위:");
for (i, entity) in fused.iter().enumerate() {
    println!("  {}. {} (점수 {}, 레인 {:?})",
        i + 1, entity.entity_id, entity.score_micros, entity.matched_lanes);
}
```

**과제:** 출력의 순서가 점수 내림차순인지 확인. e2가 두 레인(FTS+Tag)에 매칭되므로 e1을 추월할 수 있음을 관찰.

**6-D: 금지 의존성 테스트 읽기:**
```bash
grep -n "forbidden\|sqlx\|tokio" crates/twin-query/tests/query_tests.rs | head
```
`query_tests.rs:1054-1078`의 `no_forbidden_dependencies`가 `sqlx`, `twin-storage-postgres`, `tokio`, `reqwest`, `hyper`, `git2`를 거부하는지 확인.

**이번 주 과제:**
1. 3-레인 융합 결과를 손계산으로 검증
2. Semantic 벡터 검증(단위 정규화) 위반 케이스 만들어보기
3. `architecture/query-and-consistency.md` 전체 읽기

**다음 주:** HTTP API와 투영 — `twin-api`가 이 쿼리를 HTTP로 노출하는 방법.
