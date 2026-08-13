# Knowledge Twin 8주 실습 커리큘럼

> Knowledge Twin 프로젝트의 전체 스택을 8주에 걸쳐 학습합니다.
> 각 주차는 20장의 슬라이드 + 실습으로 구성됩니다.
> 대상: 중급 Rust 개발자. 코드 리딩·컴파일·테스트 실습 포함.

## 커리큘럼 구성

| 주차 | 주제 | 크레이트/도구 | 실습 유형 | DB 필요 |
|---|---|---|---|---|
| [1주](week-01-introduction.md) | Knowledge Twin 소개와 제품 경계 | 전체 저장소 | 빌드 + 테스트 실행 | 선택 |
| [2주](week-02-authority-model.md) | 권위 모델 — PostgreSQL 단일 정규 권위 | 마이그레이션 + 쿼리 | 테스트 읽기 + 해석 | 선택 |
| [3주](week-03-twin-core.md) | 이벤트 소싱과 시간 모델 | `twin-core` | Rust 코드 작성 | ✗ |
| [4주](week-04-domain-sdk.md) | 도메인 팩 프로토콜 | `twin-domain-sdk` | Rust 코드 작성 | ✗ |
| [5주](week-05-storage-postgres.md) | 저장소와 트랜잭션 | `twin-storage-postgres` | 통합 테스트 실행 | ✓ |
| [6주](week-06-twin-query.md) | 하이브리드 쿼리와 일관성 | `twin-query` | Rust 코드 + 손계산 | ✗ |
| [7주](week-07-twin-api.md) | HTTP API와 투영 | `twin-api` | curl 실습 | ✓ |
| [8주](week-08-benchmarks.md) | 벤치마킹 | `tools/beam`, `tools/longmemeval*` | Python 테스트 + 메트릭 | ✓ |

## 학습 경로

```
개념 (1-2주)          구현 (3-6주)                통합 (7-8주)
┌─────────────┐   ┌───────────────────┐   ┌─────────────────┐
│ 제품 경계    │   │ twin-core (3)     │   │ twin-api (7)    │
│ 권위 모델    │ → │ twin-domain-sdk(4)│ → │ benchmarks (8)  │
│             │   │ storage-postgres(5)│   │                 │
│             │   │ twin-query (6)    │   │                 │
└─────────────┘   └───────────────────┘   └─────────────────┘
```

## 사전 줸비물

- **Rust 1.88+** (`rustc --version`)
- **Docker** (testcontainers postgres:17-alpine용) — 5, 7, 8주 필수
- **Python 3.12+** — 8주 벤치마크 실습
- **curl** — 7주 HTTP 실습

## 핵심 불변량 (모든 주차에서 다룸)

1. 이벤트는 append-only. 수정은 retraction/replacement/supersession.
2. 현재 상태는 재구축 가능한 투영. 숨겨진 권위가 아님.
3. 후보와 정규 단언은 시각적으로 구분.
4. 에이전트 추론은 명시적 승격 없이 정규가 될 수 없음.
5. PostgreSQL이 유일한 정규 권위. 그래프/벡터/FTS는 버릴 수 있는 투영.

## 완료 기준

각 주차가 끝나면:
- 슬라이드 20장 학습
- 실습 3-4개 완료
- 과제(읽기/코드 작성) 수행
- 다음 주차 준비

8주 완료 후:
- Knowledge Twin 전체 스택 이해 (커널 → 저장소 → 쿼리 → API → 벤치마크)
- 단일 정규 권위 아키텍처 설명 가능
- 도메인 팩 프로토콜로 새 팩 선언 가능
- 하이브리드 쿼리 융합 수학 이해
- 벤치마크 결과 해석 및 정직한 보고 원칙 이해

## 관련 문서

- [AGENTS.md](../../AGENTS.md) — 에이전트 가이드 (강제 읽기 순서, 불변량, 권위 우선순위)
- [docs/START-HERE.md](../START-HERE.md) — 프로젝트 시작점
- [docs/decisions/](../decisions/) — 4개 ADR (제품 경계, 권위, 스택, 특화 투영)
- [docs/architecture/](../architecture/) — 아키텍처 문서
- [docs/acceptance/](../acceptance/) — BDD 인수 시나리오
