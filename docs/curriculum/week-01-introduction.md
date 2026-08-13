# Week 1 — Knowledge Twin 소개와 제품 경계

> 8주 커리큘럼 1주차. 각 슬라이드는 `---`로 구분됩니다. 주당 20장, 실습 포함.

---

## Slide 1 — 강의 목표

**8주 후 여러분은:**

- Knowledge Twin이 *무엇*이고 왜 새 프로젝트 경계로 만들어졌는지 설명할 수 있다
- 이벤트 소싱 + 단일 권위(PostgreSQL) + 투영 재구축 아키텍처를 이해한다
- 도메인 중립 커널과 도메인 팩을 구분하고 직접 팩을 선언할 수 있다
- 하이브리드 검색 레인과 융합(fusion) 알고리즘을 구현한다
- 공개 HTTP API로 이벤트를 수집하고 쿼리한다
- LongMemEval / BEAM 벤치마크를 실행하고 결과를 해석한다

각 주차는 **개념 → 코드 → 실습** 구조로 진행됩니다.

---

## Slide 2 — "지식의 디지털 트윈"이란?

Knowledge Twin은 **변화하는 도메인을 쿼리 가능한 디지털 트윈으로 표현**하는 시스템입니다.

> "현재 상태, 이력, 재귀 스코프, 관계, 출처(provenance), 신선도(freshness)를 검색 인덱스나 에이전트 추론을 권위로 취급하지 않으면서 검사할 수 있도록 표현한다."
> — `docs/architecture/knowledge-twin.md:7`

**핵심 질문 3가지:**

1. "이 엔티티의 *현재* 상태는?" (투영)
2. "과거 특정 시점에는?" (as-of)
3. "이 사실이 어디서 왔고 얼마나 최신인가?" (출처 + 신선도)

기존 검색엔진/그래프DB/LLM 메모리와의 차이: **권위를 인덱스에 두지 않는다**.

---

## Slide 3 — 왜 "새" 프로젝트인가? (ADR 0001)

세 기존 제품이 있었지만, Knowledge Twin은 **새 경계**로 시작합니다:

| 기존 제품 | 역할 | Knowledge Twin과의 관계 |
|---|---|---|
| OmniLiteDB | 메모리/그래프/OKF 선행작 | 크레이트·데몬·DB·recall 재사용 금지; 아이디어만 재서술 |
| GDC | 코드 구조 그래프 | 별도 저장소; 외부 버전화된 API로만 통합 |
| GDC Sentinel | 드리프트 감시 + 에이전트 오케스트레이션 | 별도 저장소; 어댑터는 별도 프로젝트 |

**이유** (`docs/decisions/0001-new-product-boundary.md`): 기존 제품에 끼워 넣으면 권위가 모호해지고 도메인 결합(특히 Risu 수집, auto-OKF 투영)이 묻어 들어옵니다.

> 유용한 개념은 프로젝트 소유 계약으로 재서술하고, 소스 트리를 복사하지 않는다.

---

## Slide 4 — 불변량(Invariants) 15선 — 그중 핵심 5개

AGENTS.md §4에 정의된 **15개 코어 불변량**이 모든 구현을 지배합니다. 가장 중요한 5개:

1. **이벤트는 append-only.** 수정은 retraction/replacement/supersession 이벤트로.
2. **현재 상태는 재구축 가능한 투영.** 숨겨진 권위가 아니다.
3. **후보(candidate)와 정규(canonical) 단언은 시각적으로 구분된다.**
4. **에이전트 추론은 명시적 승격 이벤트 없이 정규가 될 수 없다.**
5. **PostgreSQL이 유일한 정규 권위.** 그래프/벡터/FTS 인덱스는 버릴 수 있는 투영.

나머지 10개: 재귀 스코프(사이클 없음), 크로스 프로젝트 관계(명시적·버전화), 출처 기록, 인덱스 재구축 가능성, OKF는 임포트 표면, 도메인 의미는 팩으로, 프로필 네임스페이스 필수, 최소 메타데이터 노출, 특화 DB는 읽기 투영, 외부 후보는 PostgreSQL로 재검증.

---

## Slide 5 — 시스템 구조 한 장 요약

```
┌─────────────┐   ┌──────────────┐   ┌──────────────────────────┐
│ Sources /   │→ │ Domain Pack  │→ │ PostgreSQL append-only    │
│ agents      │   │ adapters     │   │ event ledger (정규 권위)  │
└─────────────┘   └──────────────┘   └────────────┬─────────────┘
                                                   │ 재구축
                          ┌────────────────────────┴────────────┐
                          ▼                                      ▼
                 ┌─────────────────┐              ┌──────────────────────┐
                 │ 현재 상태 투영   │              │ 그래프/태그/FTS/      │
                 │ (정규 상태)      │              │ 벡터 인덱스 (버림 가능)│
                 └────────┬────────┘              └──────────┬───────────┘
                          │                                  │
                          └──────────┬───────────────────────┘
                                     ▼
                          ┌──────────────────────┐
                          │ 하이브리드 쿼리 계획자 │ → 결과 + 증거 + 신선도
                          └──────────────────────┘
```

**기억할 점:** 화살표는 왼쪽에서 오른쪽으로만 흐른다. 인덱스가 정규 상태를 역으로 바꿀 수 없다.

---

## Slide 6 — 시간 모델: 4가지 시간

Knowledge Twin은 시간을 **4가지**로 구분합니다 (`architecture/knowledge-twin.md:95-103`):

| 시간 | 의미 | 예 |
|---|---|---|
| **occurred_at** | 도메인에서 일어난 시간 | "2024-03-15에 배포했다" |
| **recorded_at** | 시스템이 알게 된 시간 | "2024-03-16 09:00에 수집" |
| **source revision** | 외부 출처의 개정 | Git 커밋 SHA, 문서 버전 |
| **validity interval** | 이 사실이 유효한 기간 | valid_from ~ valid_to |

> **"수정은 과거 이벤트를 다시 쓰지 않는다."**

이것이 "as-of 쿼리"를 가능하게 합니다: 특정 시점의 상태를 정확히 재구성할 수 있다.

---

## Slide 7 — 5개 정규 개념

아키텍처의 기둥이 되는 5개 개념 (`architecture/knowledge-twin.md:27-93`):

1. **Scope** — 재귀 컨테이너 (조직→워크스페이스→프로젝트→그룹→컴포넌트). 정준 부모 1개, 사이클 없음.
2. **Entity** — 팩트/상태/관계/이력을 가지는 안정적 정체성. *커널은 범용 desired/observed 필드가 없다.*
3. **Event** — 불변 발생/관찰/제안/승인/철회/조정. 멱등 키 + 시간 + 출처 포함.
4. **Assertion** — 주어-술어-값 단언. 상태: candidate → canonical → retired/retracted.
5. **Relation** — 방향성·버전화된 간선. 유효 구간 + 출처.

**기억할 점:** 커널은 *구조만* 알고, *의미*는 팩이 정의한다.

---

## Slide 8 — 단언 생명주기 (Assertion Lifecycle)

```
       AssertionProposed            AssertionPromoted
  ┌──────────────────┐        ┌──────────────────────┐
  │                  │        │ evidence 필수         │
  │   candidate      │ ────── │→ canonical           │
  │  (추론/미검증)    │        │ (HumanApproval 또는  │
  │                  │        │  DeterministicVerif.) │
  └──────────────────┘        └──────────┬───────────┘
           │                              │
           │ AssertionRetired             │ AssertionRetracted
           ▼                              ▼
       retired                       retracted
   (더 이상 활성,                (철회/대체,
    이력 보존)                    이력 보존)
```

**핵심 규칙** (`twin-core/src/lifecycle.rs:26-29`): candidate → canonical로 가는 유일한 경로는 `AssertionPromoted` 이벤트 하나이며, 반드시 `PromotionEvidence`를 포함해야 한다.

승격 없이 추론이 정규가 되면 불변량 #4 위반이다.

---

## Slide 9 — 저장소를 처음부터 살펴보기

이 저장소는 **구현된 Rust 2024 파운데이션**입니다. 폴더 구조:

```
knowledge-twin/
├── crates/
│   ├── twin-core/              # 저장소 무관 커널 타입 (이벤트, ID, 단언)
│   ├── twin-domain-sdk/        # 공개 도메인 팩 프로토콜 (와이어 타입 + 검증)
│   ├── twin-query/             # 하이브리드 쿼리 프로토콜 + RRF 융합 (SQL 없음)
│   └── twin-storage-postgres/  # 정규 영속 계층 (마이그레이션, 트랜잭션, 투영)
├── apps/
│   └── twin-api/               # axum HTTP 바이너리 (루프백 전용)
├── tools/
│   ├── longmemeval/            # LongMemEval V1 벤치마크 어댑터
│   ├── longmemeval-v2/         # LongMemEval V2 (궤적) 어댑터
│   └── beam/                   # BEAM 벤치마크 어댑터
├── docs/                       # 아키텍처, 결정, 인수 기준
└── openspec/changes/           # 동작 변경 제안
```

다음 주차부터 각 크레이트를 하나씩 파고듭니다.

---

## Slide 10 — 기술 스택 (ADR 0003)

| 층 | 기술 | 버전 |
|---|---|---|
| 언어 | Rust 2024 에디션 | 최소 1.88 |
| 비동기 런타임 | Tokio | 1 |
| 데이터베이스 드라이버 | SQLx (runtime 쿼리) | 0.8.6 |
| 데이터베이스 | PostgreSQL | 17 |
| 웹 프레임워크 | axum | 0.8 |
| 통합 테스트 | testcontainers (postgres:17-alpine) | 0.27.3 |

**결정 이유** (`0003-rust-postgresql-implementation-stack.md`):

- 하나의 타입 안전 워크스페이스가 커널과 저장소 계약을 모두 소유
- ORM이 두 번째 도메인 권위가 되는 것을 방지
- SQLite는 테스트/로컬 폴백이 아님 (동일한 실제 PostgreSQL 계약 사용)

---

## Slide 11 — 권위 우선순위

출처가 충돌할 때, AGENTS.md §3이 정하는 순서:

1. **사용자의 명시적 현재 지시**
2. **활성 OpenSpec 요구사항 + 수용된 결정**
3. **docs/acceptance/ 의 BDD 인수 시나리오**
4. **수용된 결정 기록 (ADR)**
5. **아키텍처·이니셔티브 문서**
6. **구현된 코드와 테스트 (관찰된 증거로 해석)**
7. **외부 저장소 동작 (정확한 개정 검증 후)**
8. **에이전트 추론**

> OpenSpec은 *승인된 제품 의도*를 기술한다. 런타임 이벤트 이력이 아니다.

이 순서는 "코드가 이렇게 되어 있으니 명세가 틀렸다"가 아니라 "명세가 이렇게 되어 있으니 코드를 고친다"를 원칙으로 합니다.

---

## Slide 12 — OpenSpec 워크플로

**동작을 바꾸기 전에:**

```
openspec list --json
→ 활성 변경 제안 읽기 (proposal, design, specs, tasks)
→ SHALL/MUST 로 요구사항 작성
→ 구현
→ 엄격 검증 (openspec validate <change> --strict)
```

이 저장소의 OpenSpec 변경 10개 (다음 슬라이드에서 요약).

**OpenSpec을 업데이트하지 않는 것:** 로그, 타임스탬프, 생성된 투영, 일상 상태 이력.

---

## Slide 13 — 열 OpenSpec 변경 개요

| 변경 | 한 줄 요약 |
|---|---|
| `define-knowledge-twin-foundation` | 커널 + 팩 프로토콜 + 하이브리드 쿼리 파운데이션 |
| `install-knowledge-twin-service` | twin-api 루프백 바이너리 + PostgreSQL 17 컨테이너 + systemd |
| `add-evidence-claims-working-memory` | 증거 슬라이스 + 후보 클레임 + 렌즈 + 워킹 메모리 |
| `add-typed-fact-retrieval` | 팩 선언 사실 어휘 + 서브타입/역 규칙 + 사실 레인 |
| `add-semantic-memory-projection` | 메모리 유닛 투영 + 로컬 임베딩 + 의미 레인 (게이트 있음) |
| `add-adaptive-memory-routing` | "온톨로지" 재구성 + 적응 검색 라우팅 |
| `add-longmemeval-benchmark` | LongMemEval V1 FTS 어댑터 |
| `add-longmemeval-candidate-claim-retrieval` | 후보 클레임 검색 모드 |
| `add-longmemeval-v2-benchmark` | LongMemEval V2 궤적 어댑터 |
| `improve-longmemeval-readiness` | 배치 엔드포인트 + any-term FTS + 타이밍 |

---

## Slide 14 — BDD 인수: 파운데이션의 11개 시나리오

`docs/acceptance/knowledge-twin-foundation.feature.md`는 **구현 계약**입니다. Given/When/Then:

1. 한 엔티티의 현재/과거 상태 재구성
2. 재귀 프로젝트 스코프 쿼리 (사이클 거부)
3. 크로스 프로젝트 관계 보존 (출처 포함)
4. 에이전트 추론을 정규 상태에서 분리
5. 코딩 증거를 코딩 제품 없이 수용
6. 커널 어휘 바꾸지 않고 픽션 지원
7. 코딩 + 픽션 프로필 안전 결합
8. 결정론적 검색 레인 결합
9. 신선도 정직 보고 (fast = stale 가능)
10. PostgreSQL을 유일 정규 권위로 유지
11. 모든 투영 재구축

**기억할 점:** 각 시나리오는 완료 시 직접 테스트 증거로 매핑되어야 한다.

---

## Slide 15 — 루프백 전용 배포 모델

`twin-api`는 **루프백 주소에만 바인딩**합니다 (`apps/twin-api/src/config.rs:68-72`):

```rust
if !bind_addr.ip().is_loopback() {
    return Err(format!(
        "KT_BIND_ADDR must be a loopback address (127.0.0.x or ::1); got {bind_addr}"
    ));
}
```

- 기본 주소: `127.0.0.1:8787`
- `0.0.0.0` 거부, `10.0.0.1` 거부, `[::1]` 허용

**왜?** 인증된 프록시 뒤에서 로컬 전용 서비스로 운영. 외부 직접 노출 없음.

환경 변수:
- `KT_DATABASE_URL` (필수)
- `KT_BIND_ADDR` (선택, 기본 8787)
- `KT_MAX_CONNECTIONS` (선택, 1-100, 기본 10)

---

## Slide 16 — 실습 환경 준비

**이번 주 실습 목표:** 저장소를 빌드하고, 전체 테스트를 돌리고, twin-api를 실행한다.

**사전 준비물:**

```bash
# Rust 툴체인 (1.88+)
rustc --version

# Docker (testcontainers용 postgres:17-alpine)
docker --version

# PostgreSQL 17 클라이언트 (옵션)
psql --version
```

**실습은 다음 슬라이드에서 계속.**

---

## Slide 17 — 실습 1-A: 저장소 클론과 빌드

```bash
cd /root/works/26/knowledge-twin

# 의존성 확인
cat Cargo.toml | head -20

# 전체 워크스페이스 빌드
cargo build --workspace

# 포맷 검사
cargo fmt --all -- --check

# 클리피 (경고를 에러로)
cargo clippy --workspace --all-targets -- -D warnings
```

**예상 결과:** 세 명령 모두 성공. 클리피 경고 0개.

> 저장소에 Docker가 없으면 통합 테스트(testcontainers)는 건너뜁니다. 다음 슬라이드에서 확인.

---

## Slide 18 — 실습 1-B: 단위 테스트 실행 (DB 불필요)

```bash
# twin-core: 저장소 무관, DB 없음
cargo test -p twin-core

# twin-domain-sdk: 프로토콜 검증, DB 없음
cargo test -p twin-domain-sdk

# twin-query: RRF 융합 수학, DB 없음
cargo test -p twin-query
```

이 세 크레이트는 **순수 Rust**입니다. PostgreSQL 없이도 실행됩니다. 각 크레이트의 테스트가 통과하는지 확인합니다.

**관찰할 점:**
- `twin-core` 의존성에 `sqlx`, `tokio`가 **없는지** 확인 (Cargo.toml)
- `twin-query`도 동일하게 금지 의존성 테스트가 있음

---

## Slide 19 — 실습 1-C: 통합 테스트 실행 (Docker 필요)

```bash
# Docker 데몬 확인
docker info | head -5

# 전체 통합 테스트 (testcontainers가 postgres:17-alpine 시작)
cargo test --workspace
```

**Docker가 없다면** `TEST_DATABASE_URL` 환경 변수로 로컬 PostgreSQL을 가리킬 수 있습니다:

```bash
export TEST_DATABASE_URL="postgres://postgres:postgres@127.0.0.1:5432/postgres"
cargo test -p twin-storage-postgres
```

**성공 기준:** 모든 테스트 통과. 통합 테스트는 실제 PostgreSQL 17 컨테이너를 띄우므로 시간이 걸립니다 (1-3분).

---

## Slide 20 — 실습 1-D: twin-api 실행 + 정리

```bash
# 1. PostgreSQL 17 컨테이너 시작
docker run -d --name kt-pg \
  -e POSTGRES_PASSWORD=postgres \
  -p 5432:5432 postgres:17-alpine

# 2. 데이터베이스 URL 설정
export KT_DATABASE_URL="postgres://postgres:postgres@127.0.0.1:5432/postgres"

# 3. twin-api 실행 (마이그레이션 자동 적용)
cargo run -p twin-api

# 다른 터미널에서:
curl http://127.0.0.1:8787/livez
# {"status":"ok"}

curl http://127.0.0.1:8787/readyz
# {"status":"ready"}
```

**이번 주 과제:**
1. 위 명령이 모두 성공하는지 확인
2. `docs/START-HERE.md`와 `docs/decisions/0001-new-product-boundary.md` 읽기
3. `cargo tree -p twin-core`를 실행해 의존성에 DB 관련 크레이트가 없는지 확인

**다음 주:** 권위 모델 — PostgreSQL이 단일 정규 권위가 되는 과정.
