# Week 3 — 이벤트 소싱과 시간 모델: twin-core

> 8주 커리큘럼 3주차. 20장, 실습 포함.

---

## Slide 1 — 이번 주 목표

`twin-core`는 **저장소 무관, 도메인 중립 커널 타입**을 제공합니다.

이번 주가 끝나면 여러분은:

- 6개 ID 타입과 5개 검증된 텍스트 타입을 구분하고 사용한다
- `KernelEvent`의 11개 변형을 이해한다
- `EventEnvelope`의 모든 필드와 검증 규칙을 설명한다
- 단언 생명주기(candidate→canonical→retired)를 코드로 추적한다
- 이벤트를 JSON으로 직렬화/역직렬화하고 라운드트립을 검증한다
- `twin-core`가 DB/비동기 의존성을 갖지 않음을 테스트로 증명한다

---

## Slide 2 — twin-core의 위치와 헌장

```
┌─────────────────────────────────────────┐
│  apps/twin-api (axum HTTP)              │
├─────────────────────────────────────────┤
│  twin-storage-postgres (SQLx + 투영)    │
├──────────────┬──────────────────────────┤
│ twin-query   │  twin-domain-sdk          │
│ (RRF 융합)   │  (팩 프로토콜)             │
├──────────────┴──────────────────────────┤
│  twin-core  ← 이번 주 여기               │
│  (ID, 이벤트, 단언, 출처 — SQL 없음)     │
└─────────────────────────────────────────┘
```

**의존성** (`twin-core/Cargo.toml`): `serde`, `serde_json`, `thiserror`, `uuid`, `time` — **그게 전부**. `sqlx`, `tokio`, `reqwest` 없음.

> 크레이트 설명: "Knowledge Twin을 위한 저장소 무관, 도메인 중립 커널 타입."

---

## Slide 3 — 6개 ID 타입

`twin-core/src/id.rs` — `id_type!` 매크로가 만드는 6개 `Uuid` 기반 불투명 타입:

```rust
pub struct EventId(Uuid);      // 이벤트 정체성
pub struct SpaceId(Uuid);      // 최상위 테넌트/프로젝트 경계
pub struct ScopeId(Uuid);      // 재귀 스코프
pub struct EntityId(Uuid);     // 팩트/패싯/관계 소유
pub struct AssertionId(Uuid);  // 타입화 단언
pub struct RelationId(Uuid);   // 버전화 관계 간선
```

각각의 API (매크로로 생성):

```rust
EventId::new()              // Uuid::new_v4()
EventId::from_uuid(uuid)    // 결정적 생성
event_id.as_uuid()           // Uuid 추출
// + Default, From<Uuid>, Display, FromStr, serde transparent
```

**핵심:** `ScopeId`와 `EntityId`가 같은 Uuid를 감싸도 **다른 타입**입니다 (`id.rs:139-147`에서 컴파일러가 거부). 타입 안전성.

---

## Slide 4 — 5개 검증된 텍스트 타입

`twin-core/src/text.rs` — 기본 타입 `NonBlank(String)`:

```rust
impl NonBlank {
    pub fn new(value: impl Into<String>) -> TwinResult<Self> {
        let s = value.into();
        if s.trim().is_empty() {
            return Err(TwinError::BlankValue);
        }
        Ok(Self(s))
    }
    pub fn as_str(&self) -> &str { &self.0 }
}
```

`nonblank_type!` 매크로가 만드는 5개 래퍼:

| 타입 | 목적 | 예 |
|---|---|---|
| `ProducerId` | 이벤트 제출 어댑터/에이전트 | `"intent-adapter"` |
| `ProfileNamespace` | 프로필 충돌 방지 (필수) | `"coding.external"` |
| `IdempotencyKey` | 재시도 중복 제거 (producer 범위) | `"key-1"` |
| `SourceIdentity` | 외부 출처 정체성 | `"git://repo@sha"` |
| `SourceRevision` | 외부 출처 개정 | `"commit:abc123"` |

**검증:** 공백-only 문자열 거부. 네임스페이스 강제는 한 단계 위(SDK)에서.

---

## Slide 5 — Provenance (출처 증명)

```rust
// twin-core/src/provenance.rs:11-16
pub struct Provenance {
    actor: NonBlank,       // 누가
    method: NonBlank,      // 어떻게
    confidence: Option<f64>, // 확신도
}
```

검증 규칙 (`provenance.rs:51-57`):
- `confidence`는 유한해야 함 (NaN/Infinity 거부)
- 범위 `[0.0, 1.0]`

```rust
Provenance::new(
    NonBlank::new("agent-1")?,
    NonBlank::new("human")?,
    Some(0.8),
)?
```

**중요:** `Deserialize` 구현이 `Self::new()`를 호출하므로, 역직렬화 시에도 검증이 실행됩니다. 잘못된 confidence의 JSON이 들어와도 거부됩니다.

---

## Slide 6 — 단언 생명주기 (AssertionLifecycle)

`twin-core/src/lifecycle.rs`:

```rust
#[serde(rename_all = "snake_case")]
pub enum AssertionLifecycle {
    Candidate,   // 추론/미검증
    Canonical,   // 명시적 승격
    Retired,     // 더 이상 활성 (이력 보존)
    Retracted,   // 철회/대체 (이력 보존)
}
```

승격 증거 (`lifecycle.rs:30-43`):

```rust
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PromotionEvidence {
    HumanApproval { approver: NonBlank, note: Option<String> },
    DeterministicVerification { method: NonBlank, detail: Option<String> },
}
```

> candidate → canonical로 가는 유일한 경로는 `AssertionPromoted` 이벤트 + 위 두 증거 중 하나. (불변량 #4)

---

## Slide 7 — KernelEvent의 11개 변형 (1/2)

`twin-core/src/event.rs:25-101` — `#[serde(tag = "type", rename_all = "snake_case")]`:

```rust
pub enum KernelEvent {
    // 스코프 계층
    SpaceRegistered { payload_version: u16 },
    ScopeCreated { payload_version, parent: Option<ScopeId>, label: NonBlank },
    ScopeMoved { payload_version, scope: ScopeId,
                 new_parent: Option<ScopeId>, old_parent: Option<ScopeId> },

    // 엔티티와 상태
    EntityRegistered { payload_version, scope: ScopeId, label: NonBlank },
    EntityStateFacetSet { payload_version, entity: EntityId,
                          facet: NonBlank, value: serde_json::Value },
```

모든 변형은 `payload_version: u16`을 가집니다. 현재 `KERNEL_PAYLOAD_VERSION = 1`.

---

## Slide 8 — KernelEvent의 11개 변형 (2/2)

```rust
    // 단언 생명주기
    AssertionProposed { payload_version, assertion: AssertionId,
                        subject: EntityId, predicate: NonBlank,
                        object: serde_json::Value },
    AssertionPromoted { payload_version, assertion: AssertionId,
                        evidence: PromotionEvidence },
    AssertionRetired { payload_version, assertion: AssertionId, reason: NonBlank },
    AssertionRetracted { payload_version, assertion: AssertionId, reason: NonBlank },

    // 관계
    RelationActivated { payload_version, relation: RelationId,
                        subject: EntityId, predicate: NonBlank, object: EntityId,
                        object_space: SpaceId, object_profile: ProfileNamespace },
    RelationRetired { payload_version, relation: RelationId, reason: NonBlank },
}
```

**설계 원칙** (`event.rs:18-24`): 이벤트는 **구조만** 기술한다. 도메인 의미는 불투명 payload `value`/`object`에 있다.

---

## Slide 9 — EventEnvelope: 프로토콜 컨테이너

```rust
// twin-core/src/event.rs:169-196
pub struct EventEnvelope {
    pub event_id: EventId,
    pub producer_id: ProducerId,
    pub idempotency_key: IdempotencyKey,
    pub space: SpaceId,
    pub scope: Option<ScopeId>,
    pub entity: Option<EntityId>,
    pub profile: ProfileNamespace,
    pub occurred_at: OffsetDateTime,   // 도메인 시간
    pub source: SourceIdentity,
    pub source_revision: SourceRevision,
    pub provenance: Provenance,
    pub event: KernelEvent,
}
```

**주의:** `recorded_at`과 `ledger_sequence`가 **없다**. 이들은 PostgreSQL이 할당하므로 봉투에 없다.

> `event_id`는 안정적 정체성; `occurred_at`은 도메인 이벤트 발생 시각.

---

## Slide 10 — EventEnvelope 검증 규칙

`EventEnvelope::validate()` (`event.rs:203-260`)가 강제하는 규칙:

| 규칙 | 설명 |
|---|---|
| payload_version | `KERNEL_PAYLOAD_VERSION`(=1)과 일치 |
| SpaceRegistered | scope, entity 설정 불가 |
| ScopeCreated/Moved | entity 설정 불가 |
| ScopeCreated | 반드시 scope 설정 |
| ScopeMoved | payload의 scope == envelope의 scope |
| EntityRegistered | scope 일치 + entity 존재 |
| EntityStateFacetSet | payload의 entity == envelope의 entity |
| AssertionProposed | subject == envelope의 entity |
| RelationActivated | subject == envelope의 entity |

**수동 `Deserialize`** (`event.rs:263-302`)가 `validate()`를 호출하므로, JSON 역직렬화 시 자동 검증됩니다.

---

## Slide 11 — JSON 와이어 형식 (실제 fixture)

`tests/fixtures/openspec-approved-intent.json`의 완전한 형태:

```json
{
  "protocol_version": 1,
  "pack_ref": { "pack_id": "intent.approved", "pack_version": "0.1.0" },
  "envelope": {
    "event_id": "01010101-0101-0101-0101-010101010101",
    "producer_id": "intent-adapter",
    "idempotency_key": "intent-key-1",
    "space": "01010101-0101-0101-0101-010101010101",
    "scope": "0a0a0a0a-0a0a-0a0a-0a0a-0a0a0a0a0a0a",
    "entity": "14141414-1414-1414-1414-141414141414",
    "profile": "intent.approved",
    "occurred_at": "2023-11-14T22:13:20Z",
    "source": "openspec://define-knowledge-twin-foundation/approved-intent",
    "source_revision": "change:define-knowledge-twin-foundation/v1",
    "provenance": { "actor": "openspec-fixture", "method": "approved-contract", "confidence": 1.0 },
    "event": {
      "type": "entity_state_facet_set",
      "payload_version": 1,
      "entity": "14141414-1414-1414-1414-141414141414",
      "facet": "intent:status",
      "value": "requested"
    }
  }
}
```

---

## Slide 12 — 에러 타입

```rust
// twin-core/src/error.rs
pub type TwinResult<T> = Result<T, TwinError>;

#[derive(Debug, Error)]
pub enum TwinError {
    BlankValue,
    ConfidenceOutOfRange(f64),
    UnsupportedPayloadVersion { expected: u16, actual: u16 },
    Envelope(String),
}
```

- `BlankValue` — 공백 문자열
- `ConfidenceOutOfRange(f64)` — 잘못된 confidence 값
- `UnsupportedPayloadVersion` — payload_version 불일치
- `Envelope(String)` — 봉투 일관성 규칙 위반

`twin-core`는 가장 낮은 계층이므로 에러가 단순합니다. 상위 계층(SDK, storage)이 더 풍부한 에러를 추가합니다.

---

## Slide 13 — lib.rs 공개 재내보내기

```rust
// twin-core/src/lib.rs:15-22
pub use error::{TwinError, TwinResult};
pub use event::{EventEnvelope, KERNEL_PAYLOAD_VERSION, KernelEvent};
pub use id::{AssertionId, EntityId, EventId, RelationId, ScopeId, SpaceId};
pub use lifecycle::{AssertionLifecycle, PromotionEvidence};
pub use provenance::Provenance;
pub use text::{IdempotencyKey, NonBlank, ProducerId,
                ProfileNamespace, SourceIdentity, SourceRevision};
```

소비자는 `use twin_core::*`로 이들 전체를 가져옵니다. 모든 타입이 직렬화 가능(`Serialize` + `Deserialize`).

---

## Slide 14 — 이벤트의 event_type() 판별자

`KernelEvent::event_type(&self) -> &'static str` (`event.rs:147-161`):

| 변형 | 문자열 |
|---|---|
| SpaceRegistered | `"space_registered"` |
| ScopeCreated | `"scope_created"` |
| ScopeMoved | `"scope_moved"` |
| EntityRegistered | `"entity_registered"` |
| EntityStateFacetSet | `"entity_state_facet_set"` |
| AssertionProposed | `"assertion_proposed"` |
| AssertionPromoted | `"assertion_promoted"` |
| AssertionRetired | `"assertion_retired"` |
| AssertionRetracted | `"assertion_retracted"` |
| RelationActivated | `"relation_activated"` |
| RelationRetired | `"relation_retired"` |

serde의 `"type"` 태그와 일치합니다. PostgreSQL의 `event_type` 열에 저장되는 값입니다.

---

## Slide 15 — 테스트에서 봉투 만들기 (패턴)

`twin-core/src/event.rs:325-344`의 헬퍼 패턴:

```rust
fn make_envelope(
    event: KernelEvent,
    scope: Option<ScopeId>,
    entity: Option<EntityId>,
) -> EventEnvelope {
    EventEnvelope {
        event_id: EventId::new(),
        producer_id: ProducerId::new("test-producer").expect("valid"),
        idempotency_key: IdempotencyKey::new("key-1").expect("valid"),
        space: SpaceId::new(),
        scope,
        entity,
        profile: ProfileNamespace::new("default").expect("valid"),
        occurred_at: fixed_time(),
        source: SourceIdentity::new("test-src").expect("valid"),
        source_revision: SourceRevision::new("rev-1").expect("valid"),
        provenance: provenance(),
        event,
    }
}
```

이 패턴을 이번 주 실습에서 직접 사용합니다.

---

## Slide 16 — 시간 모델 복습 (이벤트 관점)

`EventEnvelope`가 가진 시간:

```rust
pub occurred_at: OffsetDateTime,  // 도메인 시간
```

가지지 **않은** 시간 (PostgreSQL 할당):
- `recorded_at` — 시스템이 기록한 시간
- `ledger_sequence` — 원장 순서

외부 추적:
- `source` / `source_revision` — 외부 출처 정체성과 개정

**시간 4가지 복습:**
1. occurred_at (봉투)
2. recorded_at (PostgreSQL)
3. source_revision (봉투)
4. validity interval (assertion/relation lifecycle_history에서)

---

## Slide 17 — 실습 준비

이번 주 실습은 **데이터베이스 없이** 진행됩니다 — `twin-core`는 순수 Rust이기 때문입니다.

준비:
```bash
cd /root/works/26/knowledge-twin
cargo test -p twin-core  # 모두 통과 확인
```

**4개 실습:**
1. ID 타입 타입 안전성 체험
2. 이벤트 봉투 생성 + JSON 라운드트립
3. 검증 규칙 위반 실험
4. payload_version 불일치 / scope-entity 일관성

---

## Slide 18 — 실습 3-A: 새 프로젝트에서 twin-core 사용

```bash
# 실습용 임시 프로젝트 (저장소 밖)
mkdir -p /tmp/kt-lab-w3 && cd /tmp/kt-lab-w3
cargo init --name kt-lab-w3
```

`Cargo.toml`에 추가:
```toml
[dependencies]
twin-core = { path = "/root/works/26/knowledge-twin/crates/twin-core" }
serde_json = "1"
```

`src/main.rs`:
```rust
use twin_core::{EntityId, ScopeId, SpaceId};

fn main() {
    let scope = ScopeId::new();
    let entity = EntityId::new();
    let space = SpaceId::new();

    // 타입 안전성: 다른 타입은 컴파일 에러
    // let _: ScopeId = entity; // ✗ 컴파일 안 됨

    println!("scope:   {}", scope);
    println!("entity:  {}", entity);
    println!("space:   {}", space);
}
```

```bash
cargo run
```

**과제:** 주석 해제하여 타입 불일치가 컴파일 에러인지 확인하시오.

---

## Slide 19 — 실습 3-B: 이벤트 봉투 생성과 JSON 라운드트립

`src/main.rs`를 다음으로 교체:

```rust
use twin_core::{
    EventEnvelope, EventId, IdempotencyKey, KernelEvent, ProducerId,
    ProfileNamespace, Provenance, ScopeId, SourceIdentity,
    SourceRevision, SpaceId, EntityId, KERNEL_PAYLOAD_VERSION,
};
use time::OffsetDateTime;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let entity = EntityId::new();
    let event = KernelEvent::EntityStateFacetSet {
        payload_version: KERNEL_PAYLOAD_VERSION,
        entity,
        facet: "lab:status".try_into()?,
        value: serde_json::json!("active"),
    };

    let envelope = EventEnvelope {
        event_id: EventId::new(),
        producer_id: ProducerId::new("lab-producer")?,
        idempotency_key: IdempotencyKey::new("lab-key-1")?,
        space: SpaceId::new(),
        scope: Some(ScopeId::new()),
        entity: Some(entity),
        profile: ProfileNamespace::new("lab.profile")?,
        occurred_at: OffsetDateTime::now_utc(),
        source: SourceIdentity::new("lab://session-1")?,
        source_revision: SourceRevision::new("rev-1")?,
        provenance: Provenance::new(
            "lab-user".try_into()?,
            "human".try_into()?,
            Some(0.95),
        )?,
        event,
    };

    // 검증
    envelope.validate()?;

    // JSON 직렬화 → 역직렬화 라운드트립
    let json = serde_json::to_string_pretty(&envelope)?;
    println!("{}", json);

    let back: EventEnvelope = serde_json::from_str(&json)?;
    assert_eq!(envelope, back);
    println!("\n✓ 라운드트립 성공 (역직렬화 시 자동 검증)");
    Ok(())
}
```

`Cargo.toml`에 `time = "0.3"` 추가 후 `cargo run`.

**과제:** 출력에서 `"type": "entity_state_facet_set"`을 찾으시오.

---

## Slide 20 — 실습 3-C & 3-D: 검증 위반 실험 + 정리

**3-C: 잘못된 payload_version:**
```rust
// main() 안에 추가
let bad_event = KernelEvent::SpaceRegistered { payload_version: 99 };
// KERNEL_PAYLOAD_VERSION(=1)과 불일치
let bad_envelope = EventEnvelope { /* ... bad_event ... */ };
match bad_envelope.validate() {
    Ok(_) => println!("✗ 통과하면 안 됨"),
    Err(e) => println!("✓ 올바르게 거부: {:?}", e),
}
```

**3-D: SpaceRegistered에 scope 설정 (규칙 위반):**
```rust
let invalid = EventEnvelope {
    scope: Some(ScopeId::new()),  // SpaceRegistered는 scope 불가
    event: KernelEvent::SpaceRegistered { payload_version: 1 },
    // ... 나머지 필드 ...
};
match invalid.validate() {
    Err(e) => println!("✓ 거부됨: {:?}", e),
    Ok(_) => panic!("should reject"),
}
```

**이번 주 과제:**
1. 위 4개 실습 완료하고 각 에러 메시지 기록
2. `twin-core/src/event.rs:203-260`의 8개 검증 규칙 전부 직접 트리거해보기
3. `cargo tree -p twin-core`로 DB 관련 의존성이 0개임을 확인

**다음 주:** 도메인 팩 프로토콜 — `twin-domain-sdk`가 커널 위에 와이어 타입과 검증을 쌓는 방법.
