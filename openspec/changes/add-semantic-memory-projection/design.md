## Context

Knowledge Twin currently stores each LongMemEval session as one entity and one
transcript facet. PostgreSQL FTS ranks that entire transcript. The full run
found 103 `recall_all@5` failures: 44 multi-session, 44 temporal, and 15 other.
At top 50, eleven of twelve strict misses contained some but not all evidence;
one doctor-count question demonstrated synonym failure (`doctor` versus
`physician`, `ENT specialist`, and `dermatologist`).

The problem is representational. Tuning one OR query cannot express atomic
memories, semantic equivalence, evidence coverage, or relative-time intent.

## Goals / Non-Goals

**Goals:**

- represent retrievable memory below session granularity while returning
  stable canonical entity IDs;
- support semantic and temporal candidate generation without gold labels;
- retrieve distributed evidence with an explicit, versioned coverage policy;
- keep PostgreSQL as the only authority and make the projection fully
  discardable and rebuildable;
- achieve at least 0.97 on every official LongMemEval-S session metric:
  `recall_all@5`, `ndcg_any@5`, `recall_all@10`, and `ndcg_any@10`.

**Non-goals:**

- do not make extracted chunks, embeddings, or model inference canonical;
- do not allow projection writes to create assertions or relations;
- do not use answer, `answer_session_ids`, `has_answer`, question type, or
  other benchmark-only labels for projection construction or ranking;
- do not add an independently writable vector or graph database;
- do not claim reader/judge QA accuracy from retrieval scores.

## Decisions

### Multi-granularity memory units

A projection builder reads canonical transcript facet values and emits bounded
memory units with stable IDs derived from entity ID, source event sequence,
unit kind, ordinal, and projector version. Initial unit kinds are full session,
individual user turns, individual assistant turns, and bounded adjacent-turn
windows. Units retain entity ID, occurred time, source ledger sequence, and
profile namespace. They are search projections, never assertions.

### Versioned local embedding interface

The reference projector uses a local ONNX embedding provider through a narrow
model interface. Every vector records provider, model, revision, dimension,
normalization, tokenizer/chunk policy version, input digest, and source
watermark. Model changes create a new projection version and require rebuild;
they never rewrite canonical history.

The comparative gate may evaluate several model revisions. A model is not
adopted merely because it is available: complete quality, build time, storage,
query latency, and deletion/rebuild evidence are required.

### PostgreSQL exact semantic scoring

The reference implementation stores normalized vectors in PostgreSQL as a
rebuildable projection. Candidate scoring is exact within the already resolved
eligible entity set. LongMemEval spaces contain at most 62 sessions, so this
tests semantic quality without introducing an approximate index or second
database. A future ANN engine remains subject to Decision 0004.

Unit scores are aggregated to entity scores with a reported policy. Stable
entity identity breaks ties. Final result evidence is loaded from canonical
PostgreSQL tables exactly as in existing lanes.

### Coverage-aware fusion

The planner distinguishes focused lookup from collection intent using only the
question text and time boundary. Count, list, comparison, and ordering intents
select a coverage policy that rewards distinct high-scoring entities and
multiple query aspects rather than repeated matches from one session. The
policy and its inputs are reported and deterministic for a fixed model
revision.

Temporal intent uses the question date and canonical occurrence time to create
bounded relative-time features. Time metadata can rerank semantically eligible
sessions but cannot bypass permission, profile, validity, or scope filters.

### Bounded lexical-to-semantic cascade

The full-corpus comparison remains available, but the operational path may
first request a versioned top-N set from the PostgreSQL lexical lane and embed
only those already eligible sessions. This reduces projection work without
moving hard filters into the model process. An empty lexical set falls back to
the full semantic path. The requested bound and actual embedded-session count
are recorded, the projector version changes when this policy changes, and the
streaming merger rejects fragments with different bounds.

### Versioned model-assisted query planning

The comparative benchmark may use a model-assisted planner when deterministic
text rules and a single embedding query do not express implicit roles,
collections, or event-time intent. The initial provider is GPT-5.6 Luna through
an ephemeral, read-only Codex CLI invocation because the task is bounded JSON
extraction and transformation. The provider is not part of the kernel and the
planner contract does not depend on Codex-specific response types.

The Codex invocation uses the versioned `codex-json-no-tools-v1` provider
policy. It ignores user configuration and repository rules, supplies an empty
MCP-server table, uses strict configuration and a read-only empty temporary
working directory, and explicitly disables shell, browser, computer, app,
plugin, workspace-dependency, image, MCP-discovery, and delegation features.
The policy identifier is embedded in `provider_version`; consequently an
artifact produced before tool lockdown cannot be replayed or merged with a
locked-down run.

The planner receives only the question, question date, an opaque request key,
and a versioned JSON schema. It cannot receive transcripts, answers, evidence
session IDs, `has_answer`, question types, abstention flags, or previous metric
results. It emits bounded retrieval aspects, collection intent, aggregation
intent, and an event-time requirement. It is explicitly forbidden from
answering the question or inventing people, places, dates, or objects that do
not occur in the question.

Each plan records the requested model, Codex CLI version, prompt and schema
versions, safe-input digest, output digest, elapsed time, and repeatability
evidence. Cached plans are disposable projections. Ranking validates the plan
against its schema and safe-input digest before embedding any aspect. Invalid,
timed-out, or unavailable plans fall back to the original question without
changing authority or availability.

Luna output is never an assertion and cannot write canonical tables. Any later
candidate fact extractor must additionally bind each inferred fact to an exact
canonical entity and turn reference and pass PostgreSQL validity and permission
revalidation before influencing final ranking.

### Evidence-bound candidate reranking

Question-only expansion cannot decide whether an eligible memory implicitly
expresses a requested role or event. An optional second stage may therefore
receive a bounded set of candidates that the lexical-semantic path already
ranked and PostgreSQL already admitted. Real entity IDs are replaced by
per-request opaque tokens before provider invocation. Only user-authored memory
text, canonical occurrence time, question text, and question date cross the
boundary; benchmark labels and metrics remain excluded.

The default comparison keeps 50 candidates. A separately signed full-space
comparison may raise the bound to 64, which covers the cleaned benchmark's
maximum session space after PostgreSQL revalidation. The candidate count is a
merge signature field, so 50- and 64-candidate fragments cannot mix.

Every supplied user-memory unit has a per-request opaque unit token nested
under its candidate token. Schema v4 makes the model return candidate and unit
tokens, bounded support strength, and a bounded set of opaque evidence
obligations. Each evidence item binds to one or more obligation IDs. The
consumer rejects unknown obligations, unknown candidate tokens, and unit tokens
that do not belong to the returned candidate; the unit token resolves to exact
supplied source text without trusting a model-generated quotation. Candidate
tokens identify ranked occurrences, not external corpus IDs, so duplicate
source IDs remain distinct through fusion. Multiple valid items for the same
candidate are deterministically consolidated without multiplying rank weight.
The schema v4 evidence-window bound (ten evidence items and ten obligations)
is deliberately larger than the displayed top-k promotion bound, so questions
with more than five gold sessions become representable while the benchmark's
`recall_all@5` and `recall_all@10` output semantics stay anchored by the
separate promotion constant.

The executor does not parse question language. Repeated calls must agree on
intent, aggregation, and the multiset of obligation kinds. Opaque IDs are
canonicalized across calls, and only repeat-intersection candidate bindings can
cover the canonical obligations. Stable evidence is ordered by marginal
obligation coverage, support strength, directness, and source rank. If the
frame differs, any required obligation is uncovered, or a configured strength
threshold removes required coverage, the original rank is preserved. The old
English-token stemming and TF-IDF expansion policy is disabled for schema v4;
unselected candidates cannot be inferred by executor-side lexical rules. The
v4 activation policy is `all`; the old English aggregation-cue router is not a
supported v4 policy, so non-English questions reach the same model boundary.
Provider retries remain explicitly bounded, and exhaustion preserves the input
rank. Accepted tokens are mapped back to entity IDs and revalidated against
PostgreSQL.
The aggregation-only development policy matched count, amount, average, and
total cues. Focused temporal and recommendation probes showed that this left
required evidence below rank one. The frozen full-run policy therefore invokes
the reranker for every question. Benchmark type, abstention identity, and
observed score never control provider invocation; failed or empty consensus
still preserves the frozen lexical-semantic input rank.

The complete comparison may independently rerank either the pinned lexical
top-50 input or the pinned semantic-fusion top-50 input. A non-semantic input
must record its exact base-ranking revision in every output fragment. The
streaming merger rejects a missing revision, mismatched revisions, or any
attempt to mix lexical and semantic policy signatures. This comparison does
not weaken the semantic adoption gate; it establishes whether the expensive
projection adds measurable candidate coverage beyond a fixed lexical base.

### Adoption gate

The gate uses the official cleaned LongMemEval-S SHA-256 already recorded in
acceptance evidence. Gold fields are available only after ranking for metric
calculation. Success requires all four official metrics to be at least 0.97 on
all 470 scored questions, exact 500-record output order, 500 query requests or
fewer, and direct proof of projection deletion/rebuild equivalence and visible
watermarks.

## Risks / Trade-offs

- [Embedding build cost] → batch locally, cache by input digest, measure full
  build time, and preserve resume checkpoints.
- [Model-specific behavior] → record exact revisions and keep the provider
  interface replaceable.
- [Projection leakage into authority] → use projection-only tables and prohibit
  assertion/relation writes from the projector.
- [Benchmark overfitting] → prohibit all benchmark labels from ranking and add
  non-benchmark semantic, temporal, scope, profile, and rebuild fixtures.
- [Hosted planner drift or nondeterminism] → record the requested model and
  tool version, cache exact input/output digests, measure repeated calls, keep
  plans replaceable, and fall back when validation fails.
- [Hosted provider can access unrelated tools or services] → ignore inherited
  configuration and rules, pass an empty MCP table, explicitly disable every
  external tool surface, bind the policy version into caches and merge
  signatures, and discard all pre-lockdown benchmark artifacts.
- [Planner cost and latency] → call it once per question, keep aspect output
  bounded, cache by safe-input digest, and require an ablation benefit before
  full-run activation.
- [Candidate reranker hallucination] → expose only opaque candidate, unit, and
  obligation tokens, require exact supplied source binding, intersect repeated
  evidence membership, require complete obligation coverage, revalidate entity
  eligibility, and preserve the original rank on failure or frame disagreement.
- [Coverage policy hurts focused queries] → classify intent from query text,
  report the policy, and verify type-stratified regressions.
