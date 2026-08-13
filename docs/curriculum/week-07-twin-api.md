# Week 7 — HTTP API와 투영: twin-api

> 8주 커리큘럼 7주차. 20장, 실습 포함. **Docker/PostgreSQL 필요.**

---

## Slide 1 — 이번 주 목표

`twin-api`는 axum 0.8 기반 **루프백 전용 HTTP 바이너리**입니다 — 지금까지 배운 모든 크레이트(twin-core/domain-sdk/query/storage)를 하나의 실행 가능한 서비스로 묶습니다.

이번 주가 끝나면 여러분은:

- 10개 HTTP 라우트의 목적과 요청/응답 형태를 설명한다
- 루프백 전용 바인딩의 보안 의미를 이해한다
- 이벤트 수집 → 쿼리 엔드투엔드를 curl로 실행한다
- 비밀 안전 에러 매핑을 검증한다
- `Server-Timing` 헤더와 멱등 응답을 관찰한다
- 인수 테스트(api_integration)를 해석한다

---

## Slide 2 — 기술 스택

```toml
# apps/twin-api/Cargo.toml
axum = { version = "0.8", default-features = false,
         features = ["http1", "json", "tokio"] }
tokio = { version = "1", features = ["net", "rt-multi-thread", "macros", "time", "signal"] }
sqlx = "0.8.6"  # postgres, runtime-tokio, macros, migrate, uuid, json, time
twin-core, twin-domain-sdk, twin-query, twin-storage-postgres  # path 의존성
```

**lib + bin 분할** (`Cargo.toml`): `[lib] name = "twin_api"` + `[[bin]] name = "twin-api"`. 이 분할은 **의도적** — 통합 테스트가 서브프로세스 없이 `build_router`를 직접 호출할 수 있다 (`src/lib.rs:1-6`).

---

## Slide 3 — 서버 시작 흐름

`src/main.rs:20-67`:

```
1. Config::from_env() → KT_DATABASE_URL(필수), KT_BIND_ADDR(기본 8787),
                          KT_MAX_CONNECTIONS(기본 10, 1-100)
2. PgPoolOptions::new().max_connections(N).connect(&database_url)
3. twin_storage_postgres::migrate(&pool)  ← 시작 시 마이그레이션 자동
4. PostgresStore::new(pool.clone())
5. build_router(store, pool)
6. TcpListener::bind(config.bind_addr)
7. axum::serve(listener, app).with_graceful_shutdown(shutdown_signal())
```

`shutdown_signal()` (`main.rs:70-94`): SIGINT(Ctrl-C)와 SIGTERM(Unix)을 `tokio::select!`로 대기 후 "draining connections…" 출력.

---

## Slide 4 — 루프백 전용 바인딩 (보안 불변량)

`src/config.rs:68-72`:

```rust
if !bind_addr.ip().is_loopback() {
    return Err(format!(
        "KT_BIND_ADDR must be a loopback address (127.0.0.x or ::1); got {bind_addr}"
    ));
}
```

| 주소 | 결과 |
|---|---|
| `127.0.0.1:8787` | ✓ 허용 |
| `[::1]:8787` | ✓ 허용 |
| `0.0.0.0:8787` | ✗ 거부 |
| `10.0.0.1:8787` | ✗ 거부 |

**의미:** 외부 직접 노출 없음. 인증된 프록시 뒤에서 로컬 전용 서비스로 운영.

> 이것은 단순한 기본값이 아니라 **강제 불변량** — env로 `0.0.0.0`을 줘도 거부됨.

---

## Slide 5 — 10개 라우트 전체 목록

`src/router.rs:29-58`의 `build_router`:

```rust
Router::new()
    // 헬스
    .route("/livez",  get(handlers::livez))           // 200 {"status":"ok"}
    .route("/readyz", get(handlers::readyz))           // SELECT 1 → 200/503
    // 이벤트 수집
    .route("/v1/events",       post(handlers::create_event))       // 단일
    .route("/v1/events/batch", post(handlers::create_event_batch)) // 1-256 원자적
    // 쿼리
    .route("/v1/query",           post(handlers::query))
    .route("/v1/working-memory",  post(handlers::working_memory))
    // 후보 투영 (4-라우트 서브 API)
    .route("/v1/candidate-projections/claims",            post(...))
    .route("/v1/candidate-projections/lens-runs",         post(...))
    .route("/v1/candidate-projections/lens-runs/coverage", post(...))
    .route("/v1/candidate-projections/lens-runs/finalize", post(...))
```

---

## Slide 6 — 헬스 체크

**`GET /livez`** (`handlers.rs:41-43`):
- 항상 200 `{"status":"ok"}`
- DB 확인 안 함 — 프로세스가 살아있는지만

**`GET /readyz`** (`handlers.rs:49-60`):
- `SELECT 1`을 5초 타임아웃으로 실행
- 200 `{"status":"ready"}` 또는 503
- 연결 정보 누출 없음

```bash
curl http://127.0.0.1:8787/livez   # {"status":"ok"}
curl http://127.0.0.1:8787/readyz  # {"status":"ready"}
```

**왜 둘로 나뉘었나?** livez는 쿠버네츠 liveness(재시작 결정), readyz는 readiness(트래픽 수용 결정).

---

## Slide 7 — 이벤트 수집 요청 형태

**`POST /v1/events`** — 단일 (`handlers.rs:67-78`):

```rust
pub struct EventRequest {
    pub manifest: PackManifest,        // 팩 선언 (호환성 검사용)
    pub submission: PackEventSubmission, // protocol + pack_ref + envelope
}
```

**`POST /v1/events/batch`** — 1-256개 원자적:

```rust
pub struct EventBatchRequest {
    pub manifest: PackManifest,
    pub submissions: Vec<PackEventSubmission>, // 1-256
}
```

**본문 크기 한계** (`handlers.rs:28-31`):
- 일반 엔드포인트: `MAX_BODY_BYTES = 1 MiB`
- `/v1/events/batch`와 `/v1/candidate-projections/claims`: `MAX_BATCH_BODY_BYTES = 16 MiB`

---

## Slide 8 — 이벤트 수집 응답 형태

```rust
// handlers.rs:119-143
pub struct EventReceiptResponse {
    pub event_id: EventId,
    pub ledger_sequence: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub recorded_at: OffsetDateTime,   // 항상 RFC 3339
    pub duplicate: bool,
}

pub struct EventBatchReceiptResponse {
    pub receipts: Vec<EventReceiptResponse>,  // 순서 보존
}
```

**멱등 동작:** 같은 `producer_id` + `idempotency_key` + 페이로드 재시도 → `duplicate: true` + 동일 `event_id`/`ledger_sequence`.

테스트 (`api_integration.rs:335-354`): 첫 POST는 `duplicate: false`, 두 번째 동일 POST는 `duplicate: true`.

---

## Slide 9 — 하이브리드 쿼리 엔드포인트

**`POST /v1/query`** (`handlers.rs:195-219`):

```
요청 본문: twin_query::HybridQueryRequest (JSON)
응답: twin_query::HybridQueryResponse (JSON)
헤더: Server-Timing: kt_query;dur=<ms>
```

핸들러 로직:
```rust
pub async fn query(State(state): State<AppState>, body: Bytes) -> ... {
    let request: HybridQueryRequest = serde_json::from_slice(&body)?;
    let started = Instant::now();
    let response = state.store.execute_hybrid_query(&request, &[], None).await?;
    let dur = started.elapsed().as_millis();
    // Server-Timing 헤더 추가 (비밀/SQL/경로 누출 없음)
    ([(HEADER_SERVER_TIMING, format!("kt_query;dur={dur}")]), response)
}
```

> 외부 후보는 항상 `&[]`, 조정기는 항상 `None` (설치된 서비스에서).

---

## Slide 10 — 워킹 메모리 + 후보 투영 라우트

**`POST /v1/working-memory`** (`handlers.rs:222-230`):
- 요청: `WorkingMemoryRequest`, 응답: `WorkingMemoryView`

**후보 투영 4-라우트** (`handlers.rs:82-114`):
모두 `{ manifest, request }` 래퍼:

| 라우트 | 목적 | 응답 |
|---|---|---|
| `/v1/candidate-projections/claims` | 클레임 배치 투영 | `CandidateProjectionReceipt` |
| `/v1/candidate-projections/lens-runs` | 렌즈 실행 생성/재생 | `CandidateLensRunReceipt` |
| `/v1/candidate-projections/lens-runs/coverage` | 커버리지 기록 | `CandidateLensRunReceipt` |
| `/v1/candidate-projections/lens-runs/finalize` | 렌즈 실행 종료 | `CandidateLensRunReceipt` |

이 4개가 워킹 메모리 읽기를 먹여삭니다.

---

## Slide 11 — 에러 → HTTP 상태 매핑

`src/error.rs:15-30`의 `ApiError`:

| 변형 | HTTP | 안정적 코드 |
|---|---|---|
| `Validation(String)` | 400 | `validation_error` |
| `NotFound(String)` | 404 | `not_found` |
| `Timeout` | 408 | `query_timeout` |
| `Conflict(String)` | 409 | `conflict` |
| `PayloadTooLarge` | 413 | `payload_too_large` |
| `ServiceUnavailable` | 503 | `service_unavailable` |
| `Internal` | 500 | `internal_error` |

JSON 봉투: `{"error":{"code":"...","message":"..."}}`

---

## Slide 12 — 비밀 안전 에러 매핑

`From<StorageError> for ApiError` (`error.rs:92-123`)가 **원시 SQL 연결 문자열을 의도적으로 숨김**:

```rust
// sqlx::Error를 항상 503으로 매핑 (세부 정보 노출 없음)
StorageError::Query(sqlx_error) => ApiError::ServiceUnavailable(
    "database query failed".into()
)
```

테스트 (`error.rs:213-224`): `postgres://secret:password@host`가 포함된 sqlx 에러가 503 응답에서 `pass@`나 `password`를 **누출하지 않는지** 검증.

> 에러 메시지는 진실되되, 비밀/SQL/경로를 노출하지 않는다. (불변량의 적용)

---

## Slide 13 — AppState와 라우터 구조

```rust
// router.rs:17-23
#[derive(Clone)]
pub struct AppState {
    pub store: Arc<PostgresStore>,
    pub pool: PgPool,
}
```

`Clone`이 필요한 이유: axum의 `State` 추출자가 요청마다 상태를 복제하기 때문.

```rust
pub fn build_router(store: PostgresStore, pool: PgPool) -> Router {
    let state = AppState {
        store: Arc::new(store),
        pool,
    };
    Router::new()
        .route(...)
        .with_state(state)
}
```

> 라우터는 실행 없이 반환 — 테스트가 `oneshot` 또는 테스트 리스너를 사용할 수 있도록. (`router.rs:25-28`)

---

## Slide 14 — 통합 테스트 패턴 (oneshot)

`tests/api_integration.rs:120-137` — 서버 없이 라우터 테스트:

```rust
fn make_app(pool: &PgPool) -> axum::Router {
    let store = PostgresStore::new(pool.clone());
    build_router(store, pool.clone())
}

async fn send_get(pool: &PgPool, uri: &str) -> (StatusCode, Value) {
    let resp = make_app(pool)
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    read_response(resp).await
}
```

이 패턴은 서브프로세스나 실제 포트 바인딩 없이 HTTP 요청/응답을 시뮬레이션합니다.

---

## Slide 15 — 쿼리 빌더 헬퍼 (테스트에서)

`api_integration.rs:267-296` — 가장 깔끔한 "쿼리가 이렇게 생겼다" 예:

```rust
HybridQueryRequest {
    filters: HardFilters {
        target_space: space,
        target_profiles: vec![ProfileNamespace::new(profile).unwrap()],
        permitted_scope_roots: vec![scope],
        recursive_scopes: true,
        type_constraints: vec![],
        canonical_assertions_only: false,
    },
    terms: QueryTerms {
        entity_ids: vec![entity],
        facet_constraints: vec![],
        fts_text: None,
        graph_starts: vec![],
        semantic: None,
        fact: None,
    },
    enabled_lanes: vec![LaneKind::Exact],
    consistency: QueryConsistency::Fast,
    explanation: ExplanationLevel::Minimal,
    budget: QueryBudget::default(),
}
```

---

## Slide 16 — Server-Timing 헤더 검증

`api_integration.rs:647-666`:

```rust
let q = make_query(space, profile, scope, entity, QueryConsistency::Fast);
let response = send_post_response(pool, "/v1/query",
    serde_json::to_vec(&q).unwrap()).await;

let server_timing = response.headers().get("server-timing")
    .and_then(|v| v.to_str().ok())
    .expect("성공적 쿼리는 Server-Timing 노출해야 함");

assert!(server_timing.starts_with("kt_query;dur="));

let (status, json) = read_response(response).await;
assert_eq!(status, StatusCode::OK);
assert_eq!(json["consistency"]["outcome"], "fast");
```

> 쿼리 기간을 관찰하라 — 수치적 Server-Timing 헤더, 비밀/SQL/경로 누출 없음. (readiness feature)

---

## Slide 17 — DB 다운 시 secret-safe 503

`api_integration.rs:886-903`:

```rust
// 127.0.0.1:1 (연결 실패)에 대한 lazy 풀
let bad_pool = PgPoolOptions::new()
    .connect_lazy("postgres://postgres:password@127.0.0.1:1/nonexistent")
    .unwrap();

let response = send_get(&bad_pool, "/readyz").await;
assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);  // 503
assert!(body.contains("service_unavailable"));
// 비밀 누출 확인
assert!(!body.contains("pass@"));
assert!(!body.contains("nonexistent"));
```

DB가 다운되어도 503 + 안전한 메시지. 연결 문자열의 비밀이 응답에 절대 나타나지 않음.

---

## Slide 18 — 실습 준비: 서버 띄우기

```bash
# PostgreSQL 17 컨테이너 (1주차에서 계속 실행 중이면 생략)
docker run -d --name kt-pg -e POSTGRES_PASSWORD=postgres \
  -p 5432:5432 postgres:17-alpine

# 환경 변수
export KT_DATABASE_URL="postgres://postgres:postgres@127.0.0.1:5432/postgres"

# twin-api 실행 (백그라운드)
cargo run -p twin-api &
sleep 5  # 마이그레이션 + 바인드 대기

# 헬스 확인
curl -s http://127.0.0.1:8787/livez
```

**4개 실습:**
1. 단일 이벤트 수집 (curl)
2. 배치 이벤트 + 멱등 재시도
3. Exact 레인 쿼리 + Server-Timing
4. 비밀 누출 없음 확인 (에러 케이스)

---

## Slide 19 — 실습 7-A & 7-B: 이벤트 수집

**7-A: 단일 이벤트:**
```bash
curl -s -X POST http://127.0.0.1:8787/v1/events \
  -H "content-type: application/json" \
  -d '{
    "manifest": {
      "protocol_version": 1,
      "pack_id": "lab.todo", "pack_version": "0.1.0",
      "kernel_range": ">=0.1.0",
      "profiles": ["lab.todo"], "namespace_prefixes": ["todo:"],
      "entity_types": ["todo:task"], "event_types": ["todo:created"],
      "relation_types": [], "state_facets": ["todo:status"],
      "fact_predicates": [], "fact_roles": [],
      "fact_inference_policy": null, "lenses": [],
      "authority_policy": "lab.todo/auth-v1", "query_policy": "lab.todo/q-v1",
      "migrations": []
    },
    "submission": {
      "protocol_version": 1,
      "pack_ref": {"pack_id": "lab.todo", "pack_version": "0.1.0"},
      "envelope": {
        "event_id": "00000000-0000-0000-0000-000000000001",
        "producer_id": "lab-cli", "idempotency_key": "k1",
        "space": "00000000-0000-0000-0000-000000000010",
        "scope": "00000000-0000-0000-0000-000000000020",
        "entity": "00000000-0000-0000-0000-000000000030",
        "profile": "lab.todo",
        "occurred_at": "2026-01-01T00:00:00Z",
        "source": "lab://session", "source_revision": "rev-1",
        "provenance": {"actor": "lab", "method": "human", "confidence": 1.0},
        "event": {"type": "space_registered", "payload_version": 1}
      }
    }
  }'
```

**7-B: 멱등 재시도** — 같은 요청을 다시 보내고 `duplicate: true` 확인.

**과제:** `event.type`을 `"entity_state_facet_set"`으로, `entity`/`facet`/`value`를 추가하여 엔티티 상태를 설정하는 두 번째 이벤트를 보내시오.

---

## Slide 20 — 실습 7-C & 7-D: 쿼리 + 비밀 안전 + 정리

**7-C: Exact 쿼리 + Server-Timing:**
```bash
curl -i -s -X POST http://127.0.0.1:8787/v1/query \
  -H "content-type: application/json" \
  -d '{
    "filters": {
      "target_space": "00000000-0000-0000-0000-000000000010",
      "target_profiles": ["lab.todo"],
      "permitted_scope_roots": ["00000000-0000-0000-0000-000000000020"],
      "recursive_scopes": true, "type_constraints": [],
      "canonical_assertions_only": false
    },
    "terms": {
      "entity_ids": ["00000000-0000-0000-0000-000000000030"],
      "facet_constraints": [], "fts_text": null,
      "graph_starts": [], "semantic": null, "fact": null
    },
    "enabled_lanes": ["exact"],
    "consistency": {"mode": "fast"},
    "explanation": "minimal",
    "budget": {"max_elapsed_ms": 5000, "max_results": 50, "max_candidates": 1000,
               "max_graph_depth": 3, "max_graph_nodes": 100, "max_graph_edges": 200,
               "max_type_expansions": 10, "max_reconciliations": 5,
               "max_explanation_bytes": 4096}
  }' | head -20
```

**과제:** 응답 헤더에서 `server-timing: kt_query;dur=...`를 찾으시오. `consistency.outcome`이 `"fast"`인지 확인.

**7-D: 비밀 누출 없음 확인:**
```bash
# 잘못된 JSON → 400
curl -s -X POST http://127.0.0.1:8787/v1/events \
  -H "content-type: application/json" -d '{}' | python3 -m json.tool

# 존재하지 않는 라우트 → 404
curl -s http://127.0.0.1:8787/v1/nonexistent

# 본문 너무 큼 → 413 (1MiB+ 더미)
head -c 2000000 /dev/zero | tr '\0' 'a' | \
  curl -s -X POST http://127.0.0.1:8787/v1/events \
  -H "content-type: application/json" -d @- | python3 -m json.tool
```

**이번 주 과제:**
1. 4개 실습 완료 + 응답 상태 코드 기록
2. `api_integration.rs:483-644` (워킹 메모리 엔드투엔드 흐름) 읽기
3. `deploy_hardening.rs` 테스트가 systemd unit과 install.sh의 무엇을 검증하는지 읽기

**다음 주:** 벤치마킹 — LongMemEval과 BEAM 어댑터가 이 API를 사용해 검색 품질을 측정하는 방법.
