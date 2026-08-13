# Week 8 — 벤치마킹: LongMemEval / V2 / BEAM

> 8주 커리큘럼 8주차(마지막). 20장, 실습 포함.

---

## Slide 1 — 이번 주 목표

`tools/` 아래 3개 벤치마크 어댑터가 Knowledge Twin의 **검색 품질을 측정**합니다. 지금까지 배운 모든 것(API, 쿼리, 이벤트 수집)이 여기서 한데 모입니다.

이번 주가 끝나면 여러분은:

- 3개 어댑터(LongMemEval V1/V2/BEAM)의 차이를 설명한다
- "검색 vs QA" 분리 원칙과 "라벨-블라인드 경계"를 이해한다
- recall@k, nDCG@k 메트릭을 해석한다
- BEAM 어댑터의 단위/엔드투엔드 테스트를 실행한다
- "QA 정확도는 어떤 벤치마크에서도 아직 생성되지 않았음"을 설명한다

---

## Slide 2 — 3개 어댑터 비교

| | LongMemEval V1 | LongMemEval V2 | BEAM |
|---|---|---|---|
| 데이터 | 채팅 세션 | 웹 에이전트 궤적 (스크린샷+AXTree) | 다중 규모 대화 (100K~10M 톡) |
| 팩 | `benchmark.longmemeval` | `benchmark.longmemeval-v2` | `benchmark.beam` |
| 프로필 | `longmemeval.conversation` | `longmemeval.trajectory` | `beam.conversation` |
| 패싯 | `lme:transcript` | `lme:axtree` | `beam:transcript` |
| 레인 | FTS + claims/evidence | FTS만 | FTS만 |
| 메트릭 | recall@k, nDCG@k | 정답 정확도 + LAFS | recall@k, nDCG@k |
| 실행 증거 | 500문항 완료 | 코드만 | **100K 400문항 완료** |

모두 **라벨-블라인드**: 골드 정답/증거 ID/질문 유형이 검색/수집 입력으로 넘어가지 않음.

---

## Slide 3 — 검색 vs QA 분리 (핵심 원칙)

모든 어댑터가 따르는 원칙:

```
┌──────────────────────────────────────────────┐
│  검색(retrieval) — 이 도구가 측정              │
│    입력: 질문 텍스트                           │
│    출력: 순위 매긴 세션/궤적 목록              │
│    메트릭: recall@k, nDCG@k (골드 대비)        │
│    API 키 불필요                               │
├──────────────────────────────────────────────┤
│  QA 정확도 — 별도 실험 (이 도구 밖)            │
│    입력: 검색 결과 + 리더 모델                 │
│    판정: 공식 LLM-as-judge                     │
│    API 키 필요                                 │
└──────────────────────────────────────────────┘
```

> "QA 정확도를 저장소 전용 메트릭으로 보고하지 마라." — 각 어댑터 README

---

## Slide 4 — 라벨-블라인드 경계 (불변량 적용)

어떤 정보가 검색/모델 입력으로 **넘어가지 않는가**:

| 골드 정보 | 검색 입력 | 수집 입력 | 모델 입력 |
|---|---|---|---|
| `answer` / `ideal_answer` | ✗ | ✗ | ✗ |
| `source_chat_ids` / `answer_session_ids` | ✗ | ✗ | ✗ |
| `question_type` | ✗ | ✗ | ✗ |
| `has_answer` | ✗ | ✗ | ✗ |
| 질문 텍스트 | ✓ | ✗ | (플래너만) |
| 세션 트랜스크립트 | (결과만) | ✓ | (후보만, 익명화) |

BEAM 테스트(`test_run_retrieval.py`)의 "POISON" 테스트가 이것을 직접 검증합니다.

---

## Slide 5 — BEAM 어댑터 구조

`tools/beam/run_retrieval.py` (~927줄, 순수 Python stdlib):

```
BEAM chat.json (batches → turns → messages)
    │
    │ build_turn_groups() — 턴 그룹핑 (user+assistant 쌍)
    ▼
turn-groups (메시지 ID 매핑)
    │
    │ ingest_chat() — POST /v1/events/batch
    │   (space_registered, scope_created, entity_registered×N,
    │    entity_state_facet_set×N, facet="beam:transcript")
    ▼
probing_questions.json
    │
    │ process_question() — POST /v1/query (FTS)
    ▼
순위 결과 → 골드 매핑 → recall/nDCG@k
```

골드 정규화: `source_chat_ids` 3가지 형태 → 단일 메시지 ID 집합 → 턴 그룹 엔티티.

---

## Slide 6 — BEAM 골드 정규화 (3가지 형태)

`flatten_source_chat_ids()` (`run_retrieval.py:460-480`):

```python
# 형태 1: list[int] — 7가지 질문 유형
[0, 2, 4]  →  [0, 2, 4]

# 형태 2: dict[str, list[int]] — 3가지 질문 유형
{"first_statement": [4], "second_statement": [0]}  →  [4, 0]  →  [0, 4]

# 형태 3: 없음 — 기권 질문
None  →  []
```

각 메시지 ID는 `message_ids_to_entities()`로 **그것을 포함하는 턴 그룹 엔티티**에 매핑됩니다.

> 같은 턴 그룹의 메시지는 같은 엔티티를 공유한다.

---

## Slide 7 — BEAM 메트릭 계산

`retrieval_metrics()` (`run_retrieval.py:541-552`) at cutoffs `CUTOFFS = (1, 3, 5, 10, 30, 50)`:

```python
def retrieval_metrics(ranked_entity_ids, gold_entity_set):
    relevances = [1 if eid in gold else 0 for eid in ranked_entity_ids]
    # recall_any@k: 상위 k개에 골드 최소 1개
    # recall_all@k: 상위 k개에 골드 전부
    # ndcg_any@k: DCG/IDCG (위치 log2 감쇠)
```

**요약 출력** (`print_summary`):
```
recall_any@1, recall_any@3, recall_all@5, ndcg_any@5,
recall_all@10, ndcg_any@10, recall_all@50, ndcg_any@50
```

기권 질문은 JSONL에 포함되되 **집계에서 제외** (LongMemEval의 `_abs` 처리와 동일).

---

## Slide 8 — LongMemEval V1 — 가장 성숙

`tools/longmemeval/` (8개 소스 파일 + 6개 테스트 + 2개 JSON 스키마):

| 파일 | 역할 |
|---|---|
| `run_retrieval.py` (47.8KB) | 메인: 수집 + 3모드(fts/claims/claims-evidence) |
| `luna_candidate_reranker.py` (53.8KB) | GPT-5.6 증거 재랭커 (schema v4) |
| `semantic_projection.py` (35KB) | 임베딩 의미 검색 비교 도구 |
| `luna_query_planner.py` | 스키마 바운드 쿼리 플래너 |
| `merge_ranked_outputs.py` | 분할 실행 병합 (바이트 보존) |
| `expand_full_space_candidates.py` | 전체 후보 공간 확장 |
| `codex_json_provider.py` | 샌드박스 Codex CLI 프로바이더 |

**실행 증거 (유일):** LongMemEval-S 전체 500문항 → `recall_all@5=0.7809`, `ndcg_any@5=0.8130`.

---

## Slide 9 — LongMemEval V1 실행 결과

`docs/acceptance/longmemeval-readiness-evidence.md`:

| 메트릭 | 500문항 결과 |
|---|---|
| `recall_all@5` | 0.7809 |
| `ndcg_any@5` | 0.8130 |
| `recall_all@10` | 0.8851 |
| `ndcg_any@10` | 0.8410 |

런타임: ~72분, 48,734 이벤트, 500 spaces.

**약점 집중:** 다중 세션 유형(0.6364), 시간 추론 유형(0.6535).

**PENDING:** QA 정확도 (리더 모델 + 공식 판정자 미구성). 벡터 검색 + 특수 투영은 Decision 0004로 연기.

---

## Slide 9b — BEAM 100K 실행 결과 (실제)

BEAM 100K 전체 400문항 (기권 40, 채점 가능 354) — `.local/beam/kt-100k-full.jsonl`:

| 메트릭 | BEAM 100K (354문항) | LongMemEval-S (500문항) |
|---|---|---|
| `recall_any@1` | **17.8%** | — |
| `recall_all@5` | **18.4%** | 78.1% |
| `ndcg_any@5` | **25.7%** | 81.3% |
| `recall_all@10` | **28.5%** | 88.5% |
| `recall_all@50` | **71.8%** | — |

**해석:** `recall_all@50`이 71.8%이므로 관련 턴 그룹의 대부분은 상위 50개 내에 존재합니다. 하지만 상위 5개 내 정확한 배치가 약합니다(FTS-only 한계).

> LongMemEval보다 낮은 이유: BEAM은 질문당 여러 골드 세션을 가질 수 있고, 100K 대화에서는 노이즈가 더 많습니다. FTS-only 검색은 다중 세션·시간 추론 유형에서 특히 약합니다.

---

## Slide 10 — LongMemEval V2 — 궤적 벤치마크

`tools/longmemeval-v2/` (슬림, 5개 파일):

- 웹 에이전트 **궤적**(스크린샷 + AXTree 상태 시퀀스) 평가
- 공식 V2 `Memory` ABC 구현 → 업스트림 harness에 위임
- `KnowledgeTwinMemory` 백엔드: AXTree 텍스트 인덱싱, 궤적당 FTS 쿼리 팬아웃, 스크린샷 경로 반환

**메트릭:** 정답 정확도 + **LAFS**(Latency-Accuracy Frontier Score)

**상태:** 코드 구현 + 테스트 완료, OpenSpec tasks `[x]`. 하지만 **증거 파일 없음** — 실제 실행 메트릭 기록 없음.

**격리:** V1과 완전 분리 (다른 프로필/팩/패싯/namespace).

---

## Slide 11 — 벤치마크 공통 API 사용 패턴

3개 어댑터 모두 동일한 2개 라우트만 사용:

```python
# 1. 수집 — POST /v1/events/batch
POST /v1/events/batch
{
  "manifest": { /* BEAM/LME 팩 선언 */ },
  "submissions": [ /* events/batch */ ]
}

# 2. 쿼리 — POST /v1/query
POST /v1/query
{
  "filters": {
    "target_space": "<deterministic-uuid>",
    "target_profiles": ["beam.conversation"],
    "permitted_scope_roots": ["<deterministic-uuid>"],
    ...
  },
  "terms": { "fts_text": "질문 텍스트", ... },
  "enabled_lanes": ["fts"],
  ...
}
```

> 어댑터는 twin-api의 **블랙박스 클라이언트**다. Rust 크레이트는 BEAM/LME를 모른다.

---

## Slide 12 — 결정론적 ID와 멱등 재실행

모든 어댑터가 **UUID5(네임스페이스, 키)**로 결정적 ID 생성:

```python
# BEAM 예 (run_retrieval.py:113)
ID_NAMESPACE = uuid.UUID("b1a0e7f2-3c4d-5e6a-8b9c-0d1e2f3a4b5c")

def stable_uuid(kind, chat_key, suffix=""):
    return str(uuid.uuid5(ID_NAMESPACE, f"{kind}/{chat_key}/{suffix}"))
```

**효과:** 재실행 시 같은 space/scope/entity/event ID → 멱등. 이미 수집된 데이터는 중복 생성 안 됨.

BEAM/V1/V2는 **각자 다른 UUID namespace**를 사용 → 같은 DB에서 충돌 없이 공존.

---

## Slide 13 — 일시적 HTTP 에러 재시도

모든 어댑터의 `ApiClient`가 동일한 패턴:

```python
TRANSIENT_HTTP_STATUSES = frozenset({408, 429, 503})

for attempt in range(retries + 1):
    try:
        return urlopen(request, timeout=...)
    except HTTPError as e:
        if e.code in TRANSIENT_HTTP_STATUSES and attempt < retries:
            time.sleep(backoff * (2 ** attempt))  # 지수 백오프
            continue
        raise ApiError(...)
```

**재시도하는 것:** 408(Timeout), 429(Too Many Requests), 503(Unavailable).
**재시도 안 하는 것:** 400(Validation), 404(Not Found), 409(Conflict), 413(Payload Too Large).

---

## Slide 14 — 라벨-블라인드 경계 테스트 (BEAM)

`tools/beam/tests/test_run_retrieval.py`의 34개 테스트 중 핵심:

- `FlattenSourceChatIdsTests` — 골드 3가지 형태 정규화
- `ProcessQuestionTests::test_information_extraction_retrieval` — 골드 매칭
- `ProcessQuestionTests::test_abstention_excluded_from_metrics` — 기권 제외
- `ProcessQuestionTests::test_gold_uses_dict_source_chat_ids` — dict 형태 골드
- `ManifestTests::test_manifest_isolated_from_longmemeval` — 네임스페이스 격리

LongMemEval V1의 "POISON" 테스트는 더 직접적: question_type/answer/answer_session이 프로바이더에 **절대 도달하지 않음**을 검증.

---

## Slide 15 — OpenSpec 벤치마크 변경

| 변경 | 한 줄 |
|---|---|
| `add-longmemeval-benchmark` | LongMemEval V1 FTS 어댑터 |
| `improve-longmemeval-readiness` | 배치 엔드포인트 + any-term FTS + 타이밍 + 이력서 |
| `add-longmemeval-candidate-claim-retrieval` | 후보 클레임 검색 모드 |
| `add-longmemeval-v2-benchmark` | V2 궤적 어댑터 (10개 BDD 시나리오) |

V2의 10개 시나리오: 궤적 수집, namespace 격리, 결정론적 ID, FTS 매핑, 스크린샷 컨텍스트, 골드 분리, top-k 한계, 빈 메모리, 배치 경계, 일시 에러 재시도, save/load no-op.

---

## Slide 16 — ADR 0004: 벤치마크의 정직성

> "이것은 PostgreSQL 통과가 아니라, 채택-또는-연기 결정이다."

**의미론적 채택 게이트** (`add-semantic-memory-projection`):
- 500문항 LongMemEval-S 전체 실행
- 4개 메트릭(recall_all/ndcg @5/10) 모두 ≥ 0.97
- 게이트 통과 전까지 의미 레인은 비활성

**현재 상태:** 게이트 **미평가**. 의미 재랭커는 28문항 개발 슬라이스에서만 진단됨.

> "선택된 슬라이스를 no-regression 제어 집합이나 게이트 통과로 보고하지 마라."
> — `longmemeval-obligation-reranker-next-steps.md`

이것은 **정직한 엔지니어링**의 사례입니다.

---

## Slide 17 — 실습 준비: BEAM 테스트 실행

방금 전에 BEAM을 테스트했으므로, 이번 주 실습은 그 과정을 재현하고 해석합니다.

```bash
cd /root/works/26/knowledge-twin/tools/beam
python3 -m pytest tests/ -v
```

**4개 실습:**
1. BEAM 단위 테스트 실행 및 해석
2. 가짜 BEAM 데이터로 엔드투엔드 실행
3. 라벨-블라인드 검증
4. 메트릭 계산 손계산

---

## Slide 18 — 실습 8-A & 8-B: BEAM 단위 테스트 + 엔드투엔드

**8-A: 단위 테스트:**
```bash
cd /root/works/26/knowledge-twin/tools/beam
python3 -m pytest tests/ -v 2>&1 | tail -40
```

**과제:** 34개 테스트 각각이 무엇을 검증하는지 읽고 분류하시오:
- 시간 앵커 파싱 (4개)
- 골드 정규화 (6개)
- 턴 그룹핑 (3개)
- 메시지 매핑 (1개)
- 골드 해석 (3개)
- 메트릭 (3개)
- 답 필드 (6개)
- 수집 (3개)
- 프로세스 질문 (3개)
- 이력서 (1개)
- 매니페스트 격리 (1개)

**8-B: 엔드투엔드** (1주 차/실습에서 했던 모킹 서버 방식):
- 가짜 BEAM 데이터셋 2 chats 생성
- 모킹 twin-api로 `main()` 서브프로세스 실행
- JSONL 출력 검증: 6 레코드, 기권 제외, 골드 매칭

---

## Slide 19 — 실습 8-C: 라벨-블라인드 검증

`run_retrieval.py`의 `process_question` 함수를 읽고:

```python
# 골드는 어디에 사용되는가?
gold_msg_ids = flatten_source_chat_ids(source_raw)  # 질문에서 추출
gold_entity_set = gold_entities(gold_msg_ids, msg_to_entity)  # 엔티티 매핑

# 쿼리는 무엇을 보내는가?
response = client.post("/v1/query", fts_request(
    size, chat_id, question_text, top_k  # 질문 텍스트만!
))
# fts_request는 answer, source_chat_ids, question_type을 포함하지 않음

# 메트릭은 언제 계산되는가?
metrics = retrieval_metrics(ranked_entity_ids, gold_entity_set)  # 검색 후에만
```

**과제:**
1. `fts_request()` 함수에서 골드 필드가 빠져 있음을 코드로 확인
2. `ingest_chat()`에서 `answer`/`ideal_answer`/`source_chat_ids`가 이벤트 페이로드에 없음을 확인
3. 왜 이것이 중요한가? (단답: 편향 방지 — 모델/검색이 정답을 보면 평가가 무효)

---

## Slide 20 — 실습 8-D: 메트릭 손계산 + 커리큘럼 마무리

**시나리오:** 골드 엔티티 = {A, B}, 검색 순위 = [C, A, D, B]

| cutoff | recall_any@k | recall_all@k | ndcg_any@k |
|---|---|---|---|
| 1 | 0 (C는 골드 아님) | 0 | 0 |
| 3 | 1 (A 있음) | 0 (B 없음) | 1/log₂(3) = 0.6309 |
| 5 | 1 | 1 (A, B 모두) | (1/log₂3 + 1/log₂5) / (1+1/log₂2) |

```bash
# BEAM 테스트로 검증
python3 -c "
import importlib.util
spec = importlib.util.spec_from_file_location('r', 'run_retrieval.py')
r = importlib.util.module_from_spec(spec); spec.loader.exec_module(r)
m = r.retrieval_metrics(['C','A','D','B'], {'A','B'})
print('recall_any@1:', m['recall_any@1'])  # 0.0
print('recall_any@3:', m['recall_any@3'])  # 1.0
print('recall_all@5:', m['recall_all@5'])  # 1.0
"
```

**8주 커리큘럼 완료! 🎉**

**최종 과제:**
1. 위 메트릭 손계산과 코드 출력이 일치하는지 확인
2. `docs/acceptance/longmemeval-readiness-evidence.md`의 500문항 결과 해석
3. "QA 정확도가 아직 생성되지 않았다"가 왜 정직한 상태인지 2문단으로 서술
4. (선택) BEAM 실제 데이터셋을 클론하여 100K 파일럿 실행

**복습:** 1주(개념) → 2주(권위) → 3주(이벤트) → 4주(팩) → 5주(저장소) → 6주(쿼리) → 7주(API) → 8주(벤치마크). Knowledge Twin의 전체 스택을 커버했습니다.
