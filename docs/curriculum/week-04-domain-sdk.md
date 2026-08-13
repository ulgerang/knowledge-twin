# Week 4 — 도메인 팩 프로토콜: twin-domain-sdk

> 8주 커리큘럼 4주차. 20장, 실습 포함.

---

## Slide 1 — 이번 주 목표

`twin-domain-sdk`는 `twin-core` 위에 **공개 도메인 팩 프로토콜(와이어 타입 + 검증)**을 쌓습니다.

이번 주가 끝나면 여러분은:

- 도메인 중립 커널과 도메인 특화 팩의 분리를 설명한다
- `PackManifest`의 모든 필드를 이해하고 직접 선언한다
- 호환성 검사(25가지 거부 사유)를 트리거하고 해석한다
- 이벤트 제출과 쿼리 봉투를 검증한다
- 후보 투영(클레임/렌즈) 와이어 계약의 목적을 설명한다
- "네임스페이스 강제"가 혼합 프로필 충돌을 어떻게 막는지 증명한다

---

## Slide 2 — 왜 도메인 팩인가?

> "커널은 구조만 알고, 팩이 의미를 정의한다."
> — 불변량 #10

**문제:** 코딩 프로젝트의 `requested`/`verified`와 픽션의 `canon`/`apocrypha`를 같은 커널 enum에 넣으면?

```
KernelEvent {
    facet: ???  // "requested"? "canon"? "verified"?
}
```

**해결:** 커널은 `facet: NonBlank`만 알고, **의미는 팩 페이로드 값으로**.

```
코딩 팩: facet = "code:status", value = "verified"
픽션 팩: facet = "fiction:canon", value = "canon"
```

커널에는 코딩/픽션 enum이 없습니다. 각각이 팩 어휘입니다.

---

## Slide 3 — 팩과 커널의 경계

```
┌─────────────────────────────────────────────┐
│ Domain Pack (별도 저장소/프로세스 가능)       │
│  - 코딩 의미 (requested, designed, ...)      │
│  - 픽션 의미 (canon, apocrypha, ...)         │
│  - 검증 규칙, 승격 정책                       │
│  - 수집 어댑터                                │
└────────────────┬────────────────────────────┘
                 │ 오직 버전화된 공개 프로토콜로만
                 ▼
┌─────────────────────────────────────────────┐
│ twin-domain-sdk (프로토콜 타입 + 검증)        │
│  PackManifest, PackEventSubmission,          │
│  PackQueryEnvelope, 호환성 검사              │
├─────────────────────────────────────────────┤
│ twin-core (도메인 중립 커널)                  │
│  EventEnvelope, KernelEvent, ID, Provenance  │
└─────────────────────────────────────────────┘
```

> 팩은 PostgreSQL 테이블에 직접 쓰지 않는다. (불변량의 적용)

---

## Slide 4 — PackManifest: 팩의 ID 카드

```rust
// twin-domain-sdk/src/types.rs:11-36
pub struct PackManifest {
    pub protocol_version: u16,           // PROTOCOL_VERSION = 1
    pub pack_id: String,                 // "intent.approved"
    pub pack_version: semver::Version,   // "0.1.0"
    pub kernel_range: semver::VersionReq,// ">=0.1.0"
    pub profiles: Vec<String>,           // ["intent.approved"]
    pub namespace_prefixes: Vec<String>, // ["intent:"]
    pub entity_types: Vec<String>,       // ["intent:request"]
    pub event_types: Vec<String>,        // ["intent:proposed"]
    pub relation_types: Vec<String>,     // ["intent:implements"]
    pub state_facets: Vec<String>,       // ["intent:status"]
    pub fact_predicates: Vec<String>,    // (선택)
    pub fact_roles: Vec<String>,         // (선택)
    pub fact_inference_policy: Option<...>,
    pub lenses: Vec<LensDeclaration>,    // (선택)
    pub authority_policy: String,        // "intent.approved/authority-v1"
    pub query_policy: String,            // "intent.approved/query-default"
    pub migrations: Vec<MigrationDeclaration>,
}
```

---

## Slide 5 — 네임스페이스 강제 규칙

모든 어휘 엔트리는 **선언된 접두어로 시작**해야 합니다:

```rust
// validation.rs:471-475
fn is_namespaced(entry: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|p| !p.is_empty() && entry.starts_with(p))
}
```

**올바른 예** (`prefixes = ["intent:"]`):
- `intent:request` ✓
- `intent:status` ✓
- `intent:implements` ✓

**거부되는 예:**
- `request` ✗ (접두어 없음)
- `code:request` ✗ (선언되지 않은 접두어)
- `intent` ✗ (`intent:` 콜론 누락)

> "프로필 네임스페이스는 필수다. 혼합 코딩/픽션 프로필이 충돌해선 안 된다." — 불변량 #11

---

## Slide 6 — 호환성 검사: 25가지 거부 사유

`check_manifest_compatibility()` (`validation.rs:26-321`)는 **단락하지 않고 모든 사유를 수집**합니다:

| 카테고리 | 예시 사유 |
|---|---|
| 버전 | `ProtocolVersionMismatch`, `KernelVersionUnsupported` |
| 어휘 | `ProfileUndeclared`, `DuplicateVocabulary`, `NonNamespacedVocabulary` |
| 마이그레이션 | `InvalidMigrationOrder`, `MigrationChainGap`, `MigrationChainNotAtPackVersion` |
| 팩 메타 | `BlankPackId`, `BlankAuthorityPolicy`, `BlankQueryPolicy`, `EmptyProfiles` |
| 접두어 | `BlankProfile`, `DuplicateProfile`, `DuplicatePrefix`, `InvalidPrefix` |
| 사실/렌즈 | `InvalidFactInferencePolicy`, `UndeclaredFactVocabulary`, `InvalidLensDeclaration` |

**순서가 결정론적**입니다 (`protocol_tests.rs:501-520`이 정확한 4-element 순서 검증).

---

## Slide 7 — 호환성 보고서

```rust
// types.rs:323-331
pub struct CompatibilityReport {
    pub compatible: bool,
    pub pack_id: String,
    pub pack_version: semver::Version,
    pub protocol_version: u16,
    pub kernel_version: String,
    pub reasons: Vec<CompatibilityReason>,
}
```

`compatible == false`면 `reasons`에 **모든** 거부 사유가 들어 있습니다. 사용자가 한 번에 모든 문제를 볼 수 있습니다.

```rust
let report = check_manifest_compatibility(&manifest);
if !report.compatible {
    for reason in &report.reasons {
        eprintln!("거부: {:?}", reason);
    }
}
```

---

## Slide 8 — 이벤트 제출 프로토콜

```rust
// types.rs:108-113
pub struct PackEventSubmission {
    pub protocol_version: u16,
    pub pack_ref: PackReference,      // pack_id + pack_version
    pub envelope: EventEnvelope,      // twin-core 재사용
}
```

검증 순서 (`validate_event_submission`, `validation.rs:328-380`):

1. `check_manifest_compatibility(manifest)` → 호환 불가면 `IncompatibleManifest`
2. `submission.protocol_version == PROTOCOL_VERSION`
3. 정확한 `pack_ref` 일치 (pack_id + pack_version)
4. `envelope.profile`이 `manifest.profiles`에 선언되어 있는지
5. `envelope.event.payload_version() == KERNEL_PAYLOAD_VERSION`
6. `envelope.validate()` (twin-core 일관성 규칙)

---

## Slide 9 — 쿼리 봉투 프로토콜

```rust
// types.rs:127-138
pub struct PackQueryEnvelope {
    pub protocol_version: u16,
    pub pack_ref: PackReference,
    pub request_id: String,
    pub target_space: SpaceId,
    pub target_profiles: Vec<String>,
    pub consistency: QueryConsistency,   // Fast | Fresh | AsOf
    pub result_limit: u32,               // 1..=500
    pub payload_version: u16,
    pub payload: Value,
}
```

`QueryConsistency` (`types.rs:119-125`):

```rust
pub enum QueryConsistency {
    Fast,
    Fresh,
    AsOf { ledger_sequence: i64 },  // >= 1
}
```

검증 (`validate_query_envelope`, `validation.rs:388-467`): request_id 비공백, result_limit 1-500, target_profiles 비어있지 않음/중복 없음/선언됨.

---

## Slide 10 — LensDeclaration (선택 투영 계약)

```rust
// types.rs:39-50
pub struct LensDeclaration {
    pub lens_id: String,              // "intent:evidence-extractor"
    pub lens_version: String,         // "intent:v1"
    pub input_contract_version: String,
    pub output_contract_version: String,
    pub execution_kind: LensExecutionKind,  // Deterministic | ExternalProjection
    pub source_facets: Vec<String>,
    pub output_predicates: Vec<String>,
    pub max_claims_per_slice: u32,    // <= LENS_HARD_MAX_CLAIMS_PER_SLICE
    pub max_claims_per_batch: u32,    // <= LENS_HARD_MAX_CLAIMS_PER_BATCH
}
```

렌즈 검증 (`validation.rs:228-258`):
- ID/버전 네임스페이스
- source_facets 비어있지 않음, distinct, `state_facets`에 선언됨
- output_predicates 네임스페이스, distinct
- `max_claims_per_slice <= max_claims_per_batch`
- 둘 다 하드 한계(10,000) 이내

---

## Slide 11 — 사실 추론 정책 (선택)

팩은 제한된 서브타입/역 규칙을 선언할 수 있습니다:

```rust
// types.rs:68-82
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FactInferenceRule {
    Subtype { rule_id, predicate, child, parent: String },
    Inverse { rule_id, predicate, inverse_predicate: String },
}
```

```rust
// types.rs:59-66
pub struct FactInferencePolicy {
    pub policy_version: String,
    pub max_derivation_depth: u32,  // <= 32 (FACT_POLICY_HARD_MAX)
    pub max_derived_facts: u32,     // <= 10_000
    pub rules: Vec<FactInferenceRule>,
}
```

**예:** `code:react_component`가 `code:component`의 서브타입이면, `code:component` 질의가 React 컴포넌트도 반환.

---

## Slide 12 — 마이그레이션 체인

팩 버전이 올라갈 때 어휘/규칙 변경을 선언합니다:

```rust
// types.rs:85-92
pub struct MigrationDeclaration {
    pub from_version: semver::Version,
    pub to_version: semver::Version,
    pub description: String,
    pub assertions_remain_valid: bool,
    pub indexes_require_rebuild: bool,
}
```

**체인 규칙** (`validation.rs:293-310`):
- `from < to` (버전 역순 금지)
- 중복 `from` 금지
- 연속성: `windows(2)`에서 각 `to == 다음 from`
- 마지막 `to_version == pack_version`

예: 팩 0.3.0의 체인 → `0.1.0→0.2.0`, `0.2.0→0.3.0`.

---

## Slide 13 — 후보 투영 (Candidate Claims) 와이어 계약

후보 클레임은 **버릴 수 있는 해석**입니다 (불변량 #3):

```rust
// types.rs:187-202
pub struct CandidateClaim {
    pub subject: CandidateClaimEndpoint,
    pub predicate: String,
    pub object: CandidateClaimEndpoint,
    pub state: String,           // affirmed/negated/uncertain
    pub confidence: f64,
    pub evidence_slice_indices: Vec<usize>,
    // ... 유효 시간, 파생 정보
}
```

`CandidateClaimEndpoint` (`types.rs:204-221`):

```rust
pub enum CandidateClaimEndpoint {
    Entity { entity_id: EntityId },
    Referent { referent_index: usize },
    Concept { namespace: String, id: String, version: String },
    Literal { value: Value },
}
```

> 후보 단언과 정규 단언은 시각적으로 구분된다. (불변량 #3)

---

## Slide 14 — 후보 클레임이 정규가 되는 조건

> "에이전트 추론은 명시적 승격 또는 결정론적 검증 이벤트 없이 정규가 될 수 없다."
> — 불변량 #4

```
CandidateClaim (버릴 수 있음)
        │
        │  ← 절대 자동 승격 안 됨
        │
        ▼  명시적 AssertionPromoted 이벤트만이 경로
AssertionProposed (candidate)
        │
        │  PromotionEvidence (Human/Deterministic)
        ▼
Assertion (canonical)
```

클레임은 팩이나 에이전트가 *제안*한 해석입니다. 누군가(인간 또는 결정론적 검증기)가 명시적으로 승격하지 않으면 정규 상태에 영향을 주지 않습니다.

---

## Slide 15 — 프로토콜 버전과 커널 버전

```rust
// twin-domain-sdk/src/lib.rs
pub const PROTOCOL_VERSION: u16 = 1;
pub const KERNEL_VERSION: &str = "0.1.0";  // 워크스페이스 버전과 일치해야
```

- `PROTOCOL_VERSION` — 와이어 프로토콜 호환성 (팩/이벤트/쿼리)
- `KERNEL_VERSION` — twin-core의 커널 버전

팩 manifest의 `kernel_range`(예: `>=0.1.0`)가 `KERNEL_VERSION`과 일치하는지 검증됩니다.

**호환성:** 팩이 `kernel_range = ">=0.1.0,<0.2.0"`을 선언하면, 커널 0.1.x에서만 작동. 0.2.0에서는 거부.

---

## Slide 16 — 금지된 의존성 (테스트로 강제)

`twin-domain-sdk/tests/protocol_tests.rs:781-808`의 `no_forbidden_runtime_dependencies`:

```rust
#[test]
fn no_forbidden_runtime_dependencies() {
    let cargo_toml = include_str!("../Cargo.toml");
    // 금지: sqlx, twin-storage-postgres, gdc, sentinel, git2,
    //       tokio, postgres, reqwest, hyper, ...
    for forbidden in FORBIDDEN {
        assert!(!cargo_toml.contains(forbidden), ...);
    }
    // 필수: twin-core, serde, semver, thiserror
    for required in REQUIRED {
        assert!(cargo_toml.contains(required), ...);
    }
}
```

**이것이 보장하는 것:** SDK는 저장소/비동기/HTTP에 의존하지 않습니다. 팩 어댑터가 SDK만으로 커널과 대화할 수 있습니다.

---

## Slide 17 — 실습 준비

이번 주도 **DB 없이** 진행합니다. 준비:

```bash
cd /root/works/26/knowledge-twin
cargo test -p twin-domain-sdk  # 모두 통과 확인
```

**4개 실습:**
1. PackManifest 선언 + 호환성 검사
2. 호환성 거부 사유 전체 트리거
3. 이벤트 제출 검증
4. 네임스페이스 충돌 실험 (두 팩 충돌)

---

## Slide 18 — 실습 4-A: PackManifest 선언

`/tmp/kt-lab-w4/`에 새 프로젝트:

```toml
# Cargo.toml
[dependencies]
twin-domain-sdk = { path = "/root/works/26/knowledge-twin/crates/twin-domain-sdk" }
serde_json = "1"
semver = "1"
```

```rust
// src/main.rs
use twin_domain_sdk::{
    check_manifest_compatibility, PackManifest, PROTOCOL_VERSION,
};

fn main() {
    let manifest = PackManifest {
        protocol_version: PROTOCOL_VERSION,
        pack_id: "lab.todo".into(),
        pack_version: "0.1.0".parse().unwrap(),
        kernel_range: ">=0.1.0".parse().unwrap(),
        profiles: vec!["lab.todo".into()],
        namespace_prefixes: vec!["todo:".into()],
        entity_types: vec!["todo:task".into()],
        event_types: vec!["todo:created".into(), "todo:completed".into()],
        relation_types: vec!["todo:depends_on".into()],
        state_facets: vec!["todo:status".into()],
        fact_predicates: vec![],
        fact_roles: vec![],
        fact_inference_policy: None,
        lenses: vec![],
        authority_policy: "lab.todo/authority-v1".into(),
        query_policy: "lab.todo/query-v1".into(),
        migrations: vec![],
    };

    let report = check_manifest_compatibility(&manifest);
    println!("호환: {}", report.compatible);
    println!("사유 수: {}", report.reasons.len());
    assert!(report.compatible);
}
```

`cargo run` → "호환: true".

---

## Slide 19 — 실습 4-B: 거부 사유 트리거

위 manifest에서 **의도적으로 여러 규칙 위반**을 만들어보시오:

```rust
// 1. 프로토콜 버전 틀림
let mut bad = manifest.clone();
bad.protocol_version = 99;

// 2. pack_id 공백
bad.pack_id = "   ".into();

// 3. 빈 profiles
bad.profiles = vec![];

// 4. 네임스페이스 없는 어휘
bad.entity_types = vec!["task".into()];  // "todo:" 접두어 없음

// 5. 접두어 콜론 누락
bad.namespace_prefixes = vec!["todo".into()];  // "todo:" 여야

let report = check_manifest_compatibility(&bad);
println!("거부 사유:");
for reason in &report.reasons {
    println!("  - {:?}", reason);
}
```

**과제:**
1. 위 5개 위반이 각각 어떤 `CompatibilityReason`을 발생시키는지 기록
2. 위반을 하나씩만 넣었을 때와 전부 넣었을 때 `reasons` 개수 비교
3. 순서가 결정론적인지 두 번 실행하여 확인

---

## Slide 20 — 실습 4-C & 4-D: 이벤트 검증 + 네임스페이스 충돌

**4-C: 이벤트 제출 검증:**
```rust
use twin_domain_sdk::{validate_event_submission, PackEventSubmission, PackReference};
use twin_core::*;  // EventEnvelope, KernelEvent 등

let submission = PackEventSubmission {
    protocol_version: PROTOCOL_VERSION,
    pack_ref: PackReference {
        pack_id: "lab.todo".into(),
        pack_version: "0.1.0".parse().unwrap(),
    },
    envelope: /* 3주차 실습에서 만든 봉투, profile = "lab.todo" */,
};

// 호환 가능한 manifest로 검증
validate_event_submission(&submission, &manifest).expect("유효");

// profile 불일치 실험
let mut bad_sub = submission.clone();
bad_sub.envelope.profile = ProfileNamespace::new("other.pack").unwrap();
assert!(validate_event_submission(&bad_sub, &manifest).is_err());
```

**4-D: 두 팩 네임스페이스 충돌 실험:**
- 팩 A: 접두어 `shared:`, 팩 B: 접두어 `shared:` → 같은 프로필에서 충돌 확인
- 서로 다른 프로필(`a.profile`, `b.profile`)에서는 공존 가능한지 확인

**이번 주 과제:**
1. 위 4개 실습 완료
2. `examples/domain-packs/`의 코딩/픽션 참조 팩을 읽고 구조 비교
3. `protocol_tests.rs:501-520` (결정론적 순서 테스트) 읽기

**다음 주:** 저장소와 트랜잭션 — `twin-storage-postgres`가 이벤트를 실제로 영속하는 방법.
