# Week 2 — 권위 모델: PostgreSQL 단일 정규 권위

> 8주 커리큘럼 2주차. 20장, 실습 포함.

---

## Slide 1 — 이번 주 목표

**"권위(Authority)"란?** 데이터가 *진짜*인지 결정하는 곳입니다.

이번 주가 끝나면 여러분은:

- 왜 PostgreSQL 하나만 정규 권위인지, 두 번째 권위가 만들어지면 어떤 일이 벌어지는지 설명할 수 있다
- "정규 테이블" vs "버릴 수 있는 투영"을 구분한다
- 투영 신선도(projection freshness)가 어떻게 정직하게 보고되는지 이해한다
- 특화 DB(그래프/벡터)가 언제, 어떤 조건으로 추가될 수 있는지 설명한다
- ADR 0002(권위)와 0004(특화 투영 게이트)를 인용할 수 있다

---

## Slide 2 — ADR 0002 핵심 명제

> "PostgreSQL은 최초이자 유일한 정규 저장소 권위다."
> — `docs/decisions/0002-postgresql-storage-authority.md`

PostgreSQL이 소유하는 것:

- 스키마와 마이그레이션
- 이벤트 + 멱등 트랜잭션
- 스코프 / 포함 관계
- 단언 + 관계 유효성
- 출처(source revisions)와 provenance
- 정규 승격/은퇴
- 투영 워터마크

**첫 구현은** 재귀 CTE, 클로저 투영, JSONB, 범위/유효성 열, 인덱스, FTS를 **철저히 평가한 후**에 다른 DB를 고려한다.

---

## Slide 3 — 왜 단일 권위인가?

**두 개의 쓰기 가능한 권위가 있으면 생기는 일:**

```
   ┌─ PostgreSQL ──→ "관계 R 활성"
   │
권위 둘
   │
   └─ 그래프 DB ──→ "관계 R 비활성"
```

- 어느 쪽이 진실인가?
- 승격/은퇴 이력이 어디에 있는가?
- 권한 누가 결정하는가?
- 출처 추적 누가 하는가?

> "두 번째 쓰기 가능 권위는 이력, 승격, 유효성, 권한을 분할하여 정규 진실을 모호하게 만든다."
> — ADR 0002 근거

**해결:** 권위는 하나. 다른 모든 것은 투영이다.

---

## Slide 4 — 정규 vs 버릴 수 있는 (Canonical vs Disposable)

마이그레이션 `0001_foundation.sql`이 만드는 테이블을 두 그룹으로 나눕니다:

**정규 (절대 삭제 안 됨):**
- `events` — 불변 이벤트 원장
- `idempotency_receipts` — 멱등 영수증
- `outbox` — 트랜잭셔널 아웃박스
- `sources`, `source_revisions`, `provenance` — 출처/증명
- `source_watermarks` — 출처 워터마크
- `containment_history` — 스코프 포함 이력
- `assertion_lifecycle_history` — 단언 생명주기 이력
- `relation_lifecycle_history` — 관계 생명주기 이력

**버릴 수 있는 투영 (재구축 가능):**
- `current_scopes`, `current_entities`, `current_state_facets`
- `active_assertions`, `active_relations`
- `search_documents` (GIN 인덱스 tsvector)
- `current_space_profiles`, `projection_watermarks`

---

## Slide 5 — "투영"이 정확히 무엇인가?

> "현재 상태는 재구축 가능한 투영이다. 숨겨진 권위가 아니다."
> — 불변량 #2

**투영** = 정규 이벤트에서 파생된 뷰. 언제든 원본 이벤트에서 다시 만들 수 있다.

예: 엔티티 E의 현재 `status` 패싯을 알고 싶다면:

```sql
-- 투영에서 읽기 (빠름)
SELECT value FROM current_state_facets
WHERE entity_id = $1 AND facet = 'status';

-- 또는 정규 이벤트에서 재구성 (느리지만 항상 정확)
SELECT value FROM events
WHERE event_type = 'entity_state_facet_set'
  AND entity_id = $1 AND payload->>'facet' = 'status'
ORDER BY ledger_sequence DESC LIMIT 1;
```

**핵심:** 두 쿼리가 다른 결과를 낸다면, **투영이 잘못된 것**이다.

---

## Slide 6 — 재구축 (Rebuild) 계약

`twin-storage-postgres/src/query.rs:125`의 `rebuild_projections()`:

```
1. 전역 어드바이저리 락 획득 (advisory_key("__twin_rebuild__", "global"))
2. 7개 투영 테이블 + projection_watermarks TRUNCATE
3. 정규 이벤트에서 고정 순서로 재구성:
   a. current_space_profiles ← DISTINCT space_registered 이벤트
   b. current_scopes ← 열린 containment_history 구간
   c. current_entities ← 최신 entity_registered
   d. current_state_facets ← 최신 entity_state_facet_set (엔티티×패싯)
   e. active_assertions ← 열린 단언 구간
   f. active_relations ← 열린 관계 구간
   g. search_documents ← 모든 문서 UNION ALL
   h. projection_watermarks ← 7 투영 × 모든 space/profile
4. 커밋 (원자적). 실패 시 이전 투영 보존.
```

> 정규 이력 행은 재구축으로 절대 삭제되지 않는다.

---

## Slide 7 — 신선도 (Freshness) 정직 보고

투영은 "결국 일관적"입니다. 따라서 **모든 쿼리는 자신이 사용한 워터마크를 보고**합니다.

`projection_freshness()`가 반환하는 것 (`query.rs:77-87`):

```rust
pub struct ProjectionFreshness {
    pub projection_name: String,
    pub space_id: SpaceId,
    pub profile_namespace: ProfileNamespace,
    pub canonical_ledger_seq: i64,   // 항상 events에서 재계산
    pub projected_ledger_seq: i64,   // 워터마크 테이블에서
    pub stale: bool,                 // projected < canonical
    pub source_boundaries: Vec<SourceBoundary>,
}
```

**중요한 정직성:** `canonical_ledger_seq`는 **워터마크 테이블을 신뢰하지 않고** 항상 `events` 테이블에서 스칼라 서브쿼리로 재계산합니다.

---

## Slide 8 — Fast / Fresh / AsOf — 세 가지 일관성 모드

| 모드 | 의미 | 언제 쓰나 |
|---|---|---|
| **Fast** | 최신 알려진 투영 + 워터마크 (stale 가능) | 대부분의 읽기 |
| **Fresh** | 요청된 출처에 대해 조정(reconcile) 실행 후 응답 | 출처가 최신인지 확인 필요할 때 |
| **AsOf** | 명시적 경계(ledger_sequence 또는 source_revision)에서 정규 이벤트만으로 재구성 | 과거 재구성 |

> "API는 fast 모드를 현재라고 워터마크 없이 표시해서는 안 된다."
> — `query-and-consistency.md:255-268`

AsOf 모드는 `current_*` 테이블을 **전혀 읽지 않고** 정규 테이블만 읽습니다 (`hybrid_asof.rs`).

---

## Slide 9 — ADR 0004: 특화 투영 벤치마크 게이트

**결정:** 파운데이션은 어떤 온톨로지/그래프/벡터 DB도 **채택하지 않는다**.

**이유 — 10k/20k 벤치마크 결과 (모든 목표 미달):**

| 레인 | 측정 p95 | 목표 |
|---|---|---|
| Exact | ~3,187 ms | < 100 ms |
| Tag | ~5,200 ms | < 200 ms |
| FTS | 5s 타임아웃 | < 500 ms |
| Combined | 5s 타임아웃 | < 1s |

> "이것은 PostgreSQL 통과가 아니라, 채택-또는-연기 결정이다."

**중요한 통찰:** 실패는 PostgreSQL 쿼리 플랜/인덱싱 문제이다. 외부 후보조차 동일한 하드 필터와 유효성 재검증이 필요하므로, 더 빠른 특화 저장소가 PostgreSQL의 권위 역할을 제거하지는 않는다.

---

## Slide 10 — 특화 DB가 추가되는 조건 (엄격한 게이트)

특화 DB(그래프/벡터/온톨로지)는 **다음을 모두 만족할 때만** 추가될 수 있다:

1. **측정된 결정 게이트**가 PostgreSQL이 워크로드를 감당할 수 없음을 증명
2. PostgreSQL에서 **단방향** 이벤트/아웃박스 수용
3. **지연(lag) 가시적** 보고
4. **버리고 재구축 가능** (disposable)
5. **정규 쓰기 불가** (canonical write 없음)
6. 반환된 모든 ID는 PostgreSQL에 대해 **재검증**

> "특화된 의미·온톨로지·그래프 데이터베이스는 두 번째 권위가 아니다."
> — `architecture/knowledge-twin.md:218-224`

---

## Slide 11 — 인덱스가 권위가 아니다 (불변량 #8)

```
┌─────────────────────────────────────────────┐
│            events 테이블 (권위)              │
│   ledger_sequence │ event_type │ payload     │
├─────────────────────────────────────────────┤
│        ↑↑↑ 위에서 아래로만 파생 ↑↑↑           │
├──────┬───────┬────────┬────────┬────────────┤
│ FTS  │ Tag   │ Vector │ Graph  │ search_docs │
│ 인덱스│ 인덱스 │ 인덱스  │ 클로저 │ (투영)      │
└──────┴───────┴────────┴────────┴────────────┘
  모두 버릴 수 있다. events가 살아있으면 재구축 가능.
```

**실제 적용:** `search_documents`의 tsvector GIN 인덱스가 손상되면 → `rebuild_projections()` 한 번이면 복구. 정규 이벤트는 영향 없음.

---

## Slide 12 — 외부 투영에서 온 후보 재검증 (불변량 #15)

외부 레인(예: 벡터 검색)이 후보를 반환하면, **PostgreSQL 하드 필터로 재검증**해야 합니다:

```
1. 외부 투영이 "이 엔티티들이 유사하다"고 반환
2. 각 엔티티 ID를 PostgreSQL로 가져와 확인:
   - 같은 space인가?
   - 허용된 scope인가?
   - 활성 상태인가 (retired/retracted 아닌가)?
   - 올바른 profile인가?
3. 통과한 것만 융합(fusion) 단계로
```

> "빈 허용-scope 집합은 모든 결과를 거부한다; 권한은 유사성이나 그래프 도달성에서 추론되지 않는다."
> — `query-and-consistency.md:14-16`

---

## Slide 13 — 크로스 권위 위반 시나리오 (금지 패턴)

**시나리오 A (금지):** 그래프DB에 직접 관계 쓰기
```
사용자 → 그래프DB.INSERT(관계)  ✗
```
관계의 출처·유효성·권한이 PostgreSQL 밖에서 결정됨.

**시나리오 B (금지):** 벡터DB 결과를 재검증 없이 반환
```
쿼리 → 벡터DB.검색 → 결과 직접 반환  ✗
```
스코프/권한/활성 필터를 건너뜀.

**시나리오 C (올바름):** 외부 투영은 후보만 제공
```
쿼리 → 외부투영(후보 ID) → PostgreSQL 재검증 → 융합 → 결과  ✓
```

---

## Slide 14 — 권위와 OKF의 관계 (불변량 #9)

**OKF(Open Knowledge Format)** 는 **임포트/익스포트/인간 검토 표면**입니다.

> "OKF는 임포트, 익스포트, 인간 검토 표면이다. 런타임 쿼리는 Markdown 파일을 스캔해서는 안 된다."
> — 불변량 #9

```
OKF Markdown  ──수집(임포트)──→  events (PostgreSQL)
     ↑                                │
     │                                │
     └────익스포트──────── 재구축 ──┘
     
런타임 쿼리 → events / 투영 (Markdown 직접 읽기 금지)
```

OKF 파일은 버전화된 출처로 취급되고, `source_revision`으로 추적됩니다.

---

## Slide 15 — 출처와 Provenance (불변량 #7)

모든 정규 단언은 **출처, 출처 개정, 권위 방법, 신선도**를 기록합니다:

```rust
// twin-core/src/event.rs EventEnvelope의 관련 필드
pub struct EventEnvelope {
    pub source: SourceIdentity,        // 예: "git://repo@sha"
    pub source_revision: SourceRevision, // 예: "commit:abc123"
    pub provenance: Provenance,        // actor, method, confidence
    pub occurred_at: OffsetDateTime,
    // ...
}
```

```rust
// twin-core/src/provenance.rs
pub struct Provenance {
    actor: NonBlank,       // 누가 (예: "agent-1", "human:alice")
    method: NonBlank,      // 어떻게 (예: "human", "deterministic-test")
    confidence: Option<f64>, // 0.0 ~ 1.0
}
```

confidence가 NaN/Infinity이거나 [0,1] 범위 밖이면 거부됩니다 (`provenance.rs:51-57`).

---

## Slide 16 — 실습 준비: 저장소 계층 이해

이번 주 실습 목표: **투영이 재구축 가능하고 신선도가 정직하게 보고되는지** 직접 확인한다.

필요한 것:
- 1주차에서 띄운 PostgreSQL 17 + twin-api 환경
- 이 터미널에서 `cargo` 실행 가능

**다음 슬라이드에서 실습 4개 진행:**
1. 마이그레이션 구조 들여다보기
2. 투영 재구축 테스트 읽기
3. 신선도 읽기 API 테스트
4. as-of 쿼리로 과거 재구성

---

## Slide 17 — 실습 2-A: 마이그레이션과 정규/투영 테이블 식별

```bash
cd /root/works/26/knowledge-twin

# 마이그레이션 파일 목록
ls crates/twin-storage-postgres/migrations/

# foundation 마이그레이션에서 테이블 생성문 확인
grep -n "CREATE TABLE" crates/twin-storage-postgres/migrations/0001_foundation.sql
```

**과제:**
1. 각 `CREATE TABLE`을 읽고 **정규**인지 **투영**인지 분류하시오
2. `events` 테이블에 `BEFORE UPDATE OR DELETE` 트리거가 있는지 확인 (`events_immutable`)
3. `search_documents`의 `tsvector` 생성 열과 GIN 인덱스를 찾으시오

> 정답 기준: AGENTS.md 불변량 #2, #8과 마이그레이션의 `TRUNCATE`/`DELETE` 동작.

---

## Slide 18 — 실습 2-B: 재구축 바이트 단위 동등성 테스트 읽기

```bash
# rebuild_query.rs의 핵심 테스트 열기
grep -n "fn.*rebuild" crates/twin-storage-postgres/tests/rebuild_query.rs | head
```

`rebuild_query.rs:221-280, 652-694`를 읽고:

1. `snapshot_all_projections` 헬퍼가 무엇을 하는지 설명하시오
   (모든 투영 테이블을 정렬된 JSON 문자열로 캡처)
2. `rebuild_projections()` 후 투영 스냅샷이 어떻게 비교되는지
   (재구축 전후가 바이트 단위로 동일해야 함)
3. 정규 카운트(`events` + 모든 `*_lifecycle_history`)는 어떻게 검증되는지
   (변경 없어야 함)

**이것이 증명하는 것:** 투영은 정규 데이터에서 완전히 재현 가능하다.

---

## Slide 19 — 실습 2-C: 신선도 보고 + 크로스 프로필 누출 테스트

```bash
# 신선도 테스트: read_apis.rs의 projection_freshness 테스트
grep -n "fn.*freshness" crates/twin-storage-postgres/tests/read_apis.rs

# as-of / 크로스 프로필 테스트: rebuild_query.rs:707-778
grep -n "cross.profile\|state_facet_as_of" \
  crates/twin-storage-postgres/tests/rebuild_query.rs | head
```

**과제:**
1. `read_apis.rs:385-436` — `projected_ledger_seq`를 수동으로 낮췄을 때 `stale: true`가 되는지 확인
2. `rebuild_query.rs:754-761` — 엔티티 E의 패싯이 다른 프로필로 "누출"되지 않는지 (`leak.is_none()`)

> "현재와 과거 상태가 구분 가능해야 한다" (완료 기준). "크로스 스코프/프로필 누출이 없어야 한다."

---

## Slide 20 — 실습 2-D: as-of 쿼리로 과거 재구성 + 정리

**시나리오:** 상태가 `draft → published → archived`로 변할 때, 과거 특정 시점의 상태를 정확히 재구성.

```bash
# as-of 테스트 흐름 읽기
sed -n '707,778p' crates/twin-storage-postgres/tests/rebuild_query.rs
```

이해할 점:
1. `draft_ledger` 시점에서 `state_facet_as_of` → 값이 `{"level":3,"active":true}`
2. 같은 쿼리를 `current_state_facet`로 → 최신 값
3. **둘이 다를 수 있다** (과거 vs 현재). 이것이 as-of의 의미.

**이번 주 과제:**
1. ADR 0002와 0004를 처음부터 끝까지 읽기
2. `architecture/knowledge-twin.md:106-128` (권위 분할 구절) 읽고 요약
3. 테이블 분류(정규 vs 투영) 결과를 간단한 표로 작성

**다음 주:** 이벤트 소싱과 시간 모델 — `twin-core` 크레이트의 실제 타입.
