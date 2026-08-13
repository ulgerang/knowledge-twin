# Week 5 — 저장소와 트랜잭션: twin-storage-postgres

> 8주 커리큘럼 5주차. 20장, 실습 포함. **이번 주부터 Docker/PostgreSQL 필요.**

---

## Slide 1 — 이번 주 목표

`twin-storage-postgres`는 **정규 영속 계층**입니다 — 스키마, 트랜잭션, 투영, 재구축을 모두 소유합니다.

이번 주가 끝나면 여러분은:

- 3개 마이그레이션이 만드는 스키마를 이해한다
- 단일/배치 이벤트 append의 원자성을 설명한다
- 멱등 키의 3가지 경우(새 이벤트/중복/충돌)를 코드로 검증한다
- as-of 읽기가 정규 이벤트만 사용하는지 확인한다
- 투영 재구축이 바이트 단위로 동등함을 증명한다
- testcontainers로 PostgreSQL 17 통합 테스트를 실행한다

---

## Slide 2 — public API 한눈에

```rust
// twin-storage-postgres/src/lib.rs
pub static MIGRATOR;                        // 컴파일 타임 임베디드 마이그레이션
pub async fn migrate(&PgPool) -> Result<()>;// 스키마 부트스트랩 (유일 진입점)

pub struct PostgresStore { pool: PgPool }
impl PostgresStore {
    pub fn new(pool: PgPool) -> Self;
    pub async fn append_pack_event(&self, sub, manifest) -> Result<EventReceipt>;
    pub async fn append_pack_events(&self, subs, manifest) -> Result<Vec<EventReceipt>>; // 원자적 배치
    pub async fn rebuild_projections(&self) -> Result<RebuildReport>;
    pub async fn current_state_facet(&self, entity, facet, space, profile) -> Result<Option<...>>;
    pub async fn state_facet_as_of(&self, entity, facet, ledger, space, profile) -> Result<Option<...>>;
    pub async fn projection_freshness(&self, name, space, profile) -> Result<ProjectionFreshness>;
    pub async fn execute_hybrid_query(&self, request, ...) -> Result<HybridQueryResponse>;
}
```

---

## Slide 3 — EventReceipt와 배치 한계

```rust
// store.rs:17-27
pub struct EventReceipt {
    pub event_id: EventId,
    pub ledger_sequence: i64,      // PostgreSQL이 할당 (IDENTITY)
    pub recorded_at: OffsetDateTime,// PostgreSQL이 할당
    pub duplicate: bool,           // 멱등 재시도면 true
}

pub const MAX_BATCH_EVENT_SUBMISSIONS: usize = 256;
```

> `event_id`는 앱이 제공하지만, `ledger_sequence`와 `recorded_at`은 PostgreSQL이 할당한다.
> — `event.rs` 주석

배치 제약:
- 빈 배치 → `Validation` 에러
- 256 초과 → `Validation` 에러
- 1-256 사이 → 단일 트랜잭션으로 원자적 커밋

---

## Slide 4 — 단일 이벤트 append 흐름

`append_pack_event` (`store.rs:52-63`):

```
1. validate_event_submission(submission, manifest)  ← 트랜잭션 열기 전
2. 트랜잭션 시작
3. submission_digest = SHA-256(JSON(submission))  ← digest.rs:117
4. pg_advisory_xact_lock(advisory_key(producer, idempotency_key))
5. idempotency_receipts 조회:
   - 같은 digest → 원래 영수증 반환, duplicate: true
   - 다른 digest → Err(IdempotencyConflict)
   - 없음 → 다음 단계
6. sources / source_revisions / provenance 업서트
7. events 행 삽입 (불변)
8. idempotency_receipts 삽입
9. apply_event() ← 투영 + lifecycle_history 갱신
10. outbox 행 삽입
11. source_watermarks + 7개 projection_watermarks 갱신
12. 커밋 (실패 시 전부 롤백)
```

---

## Slide 5 — 멱등 키의 3가지 경우

```
경우 1: 새 이벤트
  producer=P1, key=K1, digest=D1 → 삽입, duplicate: false, ledger=1

경우 2: 동일 재시도 (같은 digest)
  producer=P1, key=K1, digest=D1 → 원래 영수증, duplicate: true, ledger=1
  events 카운트 불변

경우 3: 키 재사용, 다른 페이로드 (충돌)
  producer=P1, key=K1, digest=D2 → Err(IdempotencyConflict)
  events 카운트 불변
```

테스트 증거 (`tests/append_contract.rs:239-397`):
- 경우 1 후 카운트 5
- 경우 2 후 카운트 5 (불변)
- 경우 3 후 카운트 5 (불변)

> "같은 producer, idempotency key, payload 재시도는 원래 영수증 반환. 키 재사용 + 다른 페이로드는 충돌."
> — ADR 0003

---

## Slide 6 — 배치 원자성

`append_pack_events` (`store.rs:76-102`):

```rust
pub async fn append_pack_events(
    &self, submissions: &[PackEventSubmission], manifest: &PackManifest,
) -> Result<Vec<EventReceipt>, StorageError> {
    if submissions.is_empty() { return Err(Validation("empty")); }
    if submissions.len() > MAX_BATCH_EVENT_SUBMISSIONS { return Err(...); }

    // 1단계: 모두 먼저 검증
    for sub in submissions { validate_event_submission(sub, manifest)?; }

    // 2단계: 단일 트랜잭션
    let mut tx = pool.begin().await?;
    let mut receipts = vec![];
    for sub in submissions {
        receipts.push(append_validated_pack_event(&mut tx, sub, manifest).await?);
    }
    tx.commit().await?;  // ← 이 한 줄이 배치를 원자적으로 만듦
    Ok(receipts)
}
```

하나라도 실패하면 전체 배치 롤백. 영수증, 투영, 워터마크 전부 함께 커밋.

---

## Slide 7 — apply_event: 이벤트 → 투영 + 이력

`apply_event` (`store.rs:289-784`)는 `KernelEvent` 변형별로 **두 곳**에 씁니다:

| 변형 | lifecycle_history (정규) | 투영 (버릴 수 있음) |
|---|---|---|
| ScopeCreated | containment_history | current_scopes |
| EntityRegistered | (직접 이력 없음) | current_entities |
| EntityStateFacetSet | (직접 이력 없음) | current_state_facets |
| AssertionProposed | assertion_lifecycle_history | active_assertions |
| AssertionPromoted | assertion_lifecycle_history | active_assertions |
| RelationActivated | relation_lifecycle_history | active_relations |
| ... | ... | ... |

**인-트랜잭션 불변량 강제:**
- 스코프 사이클 감지 (재귀 CTE, `store.rs:428-466`)
- ScopeMoved의 `old_parent` 낙관적 일치 검사
- 단언 승격은 candidate 상태일 때만
- "하나의 열린 구간" 부분 유니크 인덱스

---

## Slide 8 — 3개 마이그레이션 개요

| 파일 | 내용 |
|---|---|
| `0001_foundation.sql` | 파운데이션: events 원장, 멱등, outbox, lifecycle_history 3종, 7개 투영 테이블, 워터마크 |
| `0002_semantic_memory_projection.sql` | semantic_memory_units + embeddings (REAL[] 벡터, 1-4096 차원) |
| `0003_typed_fact_projection.sql` | evidence_slices, referents, claims, claim_evidence_links, lens_projection_*, typed_facts 뷰 |

**foundation.sql의 핵심 제약:**
- `events.ledger_sequence BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY`
- `events_immutable` 트리거: BEFORE UPDATE OR DELETE 차단
- `search_documents`의 GIN 인덱스 tsvector
- 부분 유니크 인덱스로 "하나의 열린 구간" 강제
- 정규 FK에 `ON DELETE CASCADE` 없음

---

## Slide 9 — 읽기 API: 현재 vs 과거

**현재 (투영에서, 정규 재검증):**
```rust
// query.rs:402
pub async fn current_state_facet(&self, entity, facet, space, profile)
    -> Result<Option<StateFacetAsOf>>
```
투영을 읽되, 정규 `events` 행과 조인하여 **정확히 일치**하는지 확인. 일치하지 않으면 반환 안 함.

**과거 (정규만, 투영 무시):**
```rust
// query.rs:311
pub async fn state_facet_as_of(&self, entity, facet, as_of_ledger, space, profile)
    -> Result<Option<StateFacetAsOf>>
```
```sql
SELECT value FROM events
WHERE event_type = 'entity_state_facet_set'
  AND entity_id = $1 AND payload->>'facet' = $2
  AND ledger_sequence <= $3
ORDER BY ledger_sequence DESC LIMIT 1
```

**핵심:** AsOf는 `current_*` 테이블을 전혀 읽지 않습니다.

---

## Slide 10 — 재구축 (Rebuild) 상세

`rebuild_projections` (`query.rs:125-306`):

```
1. advisory_key("__twin_rebuild__", "global") 락
2. TRUNCATE 7개 투영 + projection_watermarks
3. 고정 순서 재구성:
   a. current_space_profiles ← DISTINCT ON (space_id) space_registered
   b. current_scopes ← 열린 containment_history + LATERAL scope_created
   c. current_entities ← DISTINCT ON (entity_id) entity_registered ORDER BY seq DESC
   d. current_state_facets ← DISTINCT ON (entity_id, facet) ORDER BY seq DESC
   e. active_assertions ← 열린 assertion_lifecycle_history
   f. active_relations ← 열린 relation_lifecycle_history
   g. search_documents ← 엔티티/스코프/패싯/단언 문서 UNION ALL
4. projection_watermarks: 7 투영 × 모든 space/profile, canonical = projected = MAX(seq)
5. 커밋 (원자적). 실패 시 이전 투영 보존.
```

> 정규 이력 행은 재구축으로 절대 삭제되지 않는다.

---

## Slide 11 — 신선도 읽기

```rust
// query.rs:505
pub async fn projection_freshness(&self, projection_name, space, profile)
    -> Result<ProjectionFreshness>
```

반환 (`query.rs:77-87`):
```rust
pub struct ProjectionFreshness {
    pub canonical_ledger_seq: i64,   // events에서 재계산 (항상)
    pub projected_ledger_seq: i64,   // 워터마크 테이블에서
    pub stale: bool,                 // projected < canonical
    pub source_boundaries: Vec<SourceBoundary>,
}
```

**정직성 핵심:** `canonical_ledger_seq`는 워터마크 테이블을 신뢰하지 않고 항상 `SELECT MAX(ledger_sequence) FROM events`로 재계산.

테스트 (`read_apis.rs:385-436`): `projected_ledger_seq`를 수동으로 낮추면 `stale: true` + `ahead_of_projection: true`.

---

## Slide 12 — 관계 그래프 읽기

```rust
// query.rs:572
pub async fn active_relations_from(&self, subject, space, profile)
    -> Result<Vec<ActiveRelationResult>>
```

열린 `relation_lifecycle_history` 구간을 관계가 시작된 이벤트의 출처/provenance와 조인.

```rust
pub struct ActiveRelationResult {
    pub relation_id: RelationId,
    pub subject_id: EntityId,
    pub predicate: String,
    pub object_id: EntityId,
    pub object_space_id: SpaceId,
    pub object_profile_namespace: ProfileNamespace,
    pub valid_from_seq: i64,
    pub source_identity: String,
    pub source_revision: String,
    pub provenance_actor: String,
    pub provenance_method: String,
    pub canonical_ledger_seq: i64,
    pub projected_ledger_seq: i64,
    pub stale: bool,
}
```

---

## Slide 13 — 스코프 하위 트리 (재귀 CTE)

```rust
// query.rs:465
pub async fn descendants(&self, scope, space, profile)
    -> Result<Vec<ScopeDescendant>>
```

재귀 CTE로 `current_scopes`를 순회하며 경로(path)와 깊이(depth)를 계산하고 **사이클 가드** 포함:

```rust
pub struct ScopeDescendant {
    pub scope_id: ScopeId,
    pub depth: i32,
    pub path: Vec<Uuid>,  // 루트부터 여기까지
    pub label: String,
}
```

> 포함은 재귀적이고 사이클이 없다. 스코프는 정준 부모 1개. — 불변량 #5

---

## Slide 14 — 에러 타입

```rust
// error.rs:9
pub enum StorageError {
    Migration,
    Query,
    Protocol,
    Validation(String),
    Serialization,
    IdempotencyConflict { producer: String, key: String },
    NotFound,
    InvalidLifecycleTransition,
    ScopeCycle { scope: ScopeId, descendant: ScopeId },
    QueryProtocol,
    UnsupportedQueryMode,
    UnsupportedLane,
    QueryTimeout(Duration),
}
```

주목할 변형:
- `IdempotencyConflict` — 같은 키, 다른 페이로드
- `ScopeCycle` — 사이클 생성 시도
- `InvalidLifecycleTransition` — candidate 건너뛰고 canonical 시도

---

## Slide 15 — testcontainers 패턴

모든 통합 테스트의 공통 패턴 (`tests/append_contract.rs:179-207`):

```rust
use testcontainers::{GenericImage, GenericImageExt, WaitFor};

#[tokio::test]
async fn my_test() {
    let image = GenericImage::new("postgres", "17-alpine")
        .with_wait_for(WaitFor::message_on_stderr(
            "database system is ready to accept connections",
        ))
        .with_env_var("POSTGRES_PASSWORD", "postgres");
    let container = image.start().await.expect("start postgres");
    let port = container.get_host_port_ipv4(5432.tcp()).await.expect("port");
    let url = format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres");

    let pool = PgPoolOptions::new().max_connections(8).connect(&url).await.unwrap();
    twin_storage_postgres::migrate(&pool).await.unwrap();
    let store = PostgresStore::new(pool);
    // ... 테스트 ...
}
```

**대안:** `TEST_DATABASE_URL` 환경 변수 → 격리된 스키마 생성.

---

## Slide 16 — 단언 생명주기 테스트 (통합)

`tests/append_contract.rs:579-708`의 가장 교육적인 테스트:

```
1. AssertionProposed → lifecycle: candidate
   active_assertions 카운트 = 1

2. AssertionPromoted (HumanApproval) → lifecycle: canonical
   active_assertions 카운트 = 1 (여전히 활성)
   assertion_lifecycle_history: candidate 구간 닫힘, canonical 구간 열림

3. AssertionRetracted → lifecycle: retracted
   active_assertions 카운트 = 0
   assertion_lifecycle_history: canonical 구간 닫힘, retracted 구간 열림
   총 3개 구간 (candidate, canonical, retracted)
```

> "후보 단언과 정규 단언은 시각적으로 구분된다." — 불변량 #3

---

## Slide 17 — 실습 준비 (Docker 필수)

```bash
# Docker 데몬 확인
docker info | head -3

# testcontainers가 postgres:17-alpine을 풀할 수 있는지
docker pull postgres:17-alpine
```

이번 주 실습은 **통합 테스트 실행 + 코드 읽기** 위주입니다. 직접 코드를 작성하기보다 저장소의 테스트를 통해 동작을 확인합니다.

**3개 실습 + 과제:**
1. 멱등 3가지 경우 통합 테스트 실행
2. 재구축 바이트 동등성 테스트 실행
3. as-of + 크로스 프로필 테스트 실행
4. (과제) 자체 통합 테스트 하나 작성

---

## Slide 18 — 실습 5-A: 멱등 테스트 실행 및 해석

```bash
# 멱등 계약 테스트만 실행
cargo test -p twin-storage-postgres --test append_contract -- \
  idempotency --nocapture
```

관찰할 것:
1. 첫 append: `duplicate: false`, `ledger_sequence: 1`
2. 동일 재시도: `duplicate: true`, 같은 `ledger_sequence`
3. 충돌: `Err(IdempotencyConflict { producer, key })`

```bash
# 전체 append 계약 (롤백 포함)
cargo test -p twin-storage-postgres --test append_contract -- --nocapture
```

**과제:** `append_contract.rs:403-464` (원자 롤백 테스트)를 읽고, outbox 트리거가 실패했을 때 모든 카운트가 불변인 이유를 설명하시오.

---

## Slide 19 — 실습 5-B: 재구축 바이트 동등성

```bash
# 재구축 + 쿼리 테스트
cargo test -p twin-storage-postgres --test rebuild_query -- --nocapture
```

`rebuild_query.rs:221-280`에서:
1. `snapshot_all_projections()` — 8개 투영 테이블을 정렬된 JSON으로 캡처
2. 이벤트 append 후 스냅샷 A
3. `rebuild_projections()` 실행
4. 스냅샷 B
5. `assert_eq!(A, B)` — **바이트 단위 동등**

또한 `canonical_counts` (events + 모든 lifecycle_history)가 재구축 전후로 불변인지 검증.

**과제:** 재구축 중 스코프 사이클이 있으면 어떻게 되는지 코드에서 찾으시오 (`query.rs:125` 근처).

---

## Slide 20 — 실습 5-C: as-of + 크로스 프로필 + 과제

```bash
# 읽기 API 테스트
cargo test -p twin-storage-postgres --test read_apis -- --nocapture
```

`rebuild_query.rs:707-778`의 as-of 흐름:
1. `draft_ledger`에서 `state_facet_as_of` → `{"level":3,"active":true}`
2. 업데이트 후 `current_state_facet` → 최신 값
3. **둘이 다름** → 과거와 현재 구분 가능

`rebuild_query.rs:754-761` 크로스 프로필:
```rust
let leak = store.state_facet_as_of(entity_e, "status", updated_ledger, sp1, &profile_external)
    .await.unwrap();
assert!(leak.is_none(), "entity E의 패싯이 external 프로필로 누출되면 안 됨");
```

**이번 주 과제:**
1. 위 3개 실습 완료
2. `append_contract.rs:579-708` (단언 생명주기)를 읽고 3개 구간을 직접 그리시오
3. (도전) `tests/`에 자체 테스트를 하나 추가: 두 스코프를 만들고 사이클 생성 시도가 `ScopeCycle` 에러로 실패하는지 확인

**다음 주:** 하이브리드 쿼리와 일관성 — `twin-query`가 7개 레인을 융합하는 수학.
