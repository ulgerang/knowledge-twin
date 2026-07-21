## ADDED Requirements

### Requirement: Rebuildable multi-granularity memory projection

The system SHALL derive bounded memory units only from canonical PostgreSQL
events and projections. Every unit and embedding SHALL expose its source entity,
source ledger sequence, projector and model versions, input digest, and
projection watermark. Deleting and rebuilding the projection SHALL reproduce
the same normalized units and vectors for the same versions.

#### Scenario: Semantic projection is rebuilt

- **WHEN** all semantic projection rows are deleted and rebuilt at a fixed
  canonical watermark and model revision
- **THEN** unit identities, input digests, vectors, entity mappings, and
  projection watermarks are equivalent
- **AND** canonical events, assertions, and relations are unchanged

### Requirement: PostgreSQL-authoritative semantic retrieval

The semantic lane SHALL score only entities already admitted by PostgreSQL
space, profile, recursive scope, permission, time, type, lifecycle, and
canonical filters. It SHALL return stable entity IDs and SHALL subject every
candidate to final PostgreSQL evidence revalidation. An optional semantic
candidate gate SHALL embed only the first N candidates already admitted by the
PostgreSQL lexical lane. Its bound SHALL be versioned and visible in projection
diagnostics and fragment signatures. An empty lexical gate SHALL fall back to
the full semantic path instead of silently returning no candidates.

#### Scenario: A high-similarity entity is outside the permitted scope

- **WHEN** an out-of-scope memory unit has higher semantic similarity than an
  in-scope unit
- **THEN** the out-of-scope entity is absent from candidates and final results

#### Scenario: Semantic scoring uses a bounded PostgreSQL candidate gate

- **WHEN** a versioned semantic candidate count is enabled
- **THEN** only the first N PostgreSQL-eligible lexical candidates are embedded
- **AND** the candidate bound is visible and prevents fragments with different
  bounds from being merged

### Requirement: Versioned semantic and coverage policy

Every semantic result SHALL report the embedding model revision, memory-unit
policy, entity aggregation policy, coverage policy, and projection watermark.
Count, set, comparison, and temporal-order queries SHALL support deterministic
coverage across distinct evidence entities.

#### Scenario: Evidence is distributed across sessions

- **WHEN** a collection query has relevant semantic units in multiple eligible
  sessions
- **THEN** the coverage policy can rank distinct supporting sessions ahead of
  redundant matches from one session
- **AND** repeated execution at the same versions and watermark has identical
  order

### Requirement: No benchmark-label leakage

Projection construction, query planning, candidate scoring, and ranking SHALL
NOT read expected answers, evidence session IDs, `has_answer`, question types,
or abstention labels. Those fields MAY be read only after ranking for metrics
and output compatibility.

#### Scenario: Gold labels are changed after ranking

- **WHEN** benchmark-only answer and evidence labels are changed without
  changing source transcripts, dates, or question text
- **THEN** memory units, embeddings, candidates, and ranked entity IDs are
  byte-for-byte unchanged

### Requirement: Replaceable model-assisted candidate planning

An enabled model-assisted planner SHALL receive only an opaque request key,
question text, question date, and its versioned prompt and schema. It SHALL NOT
receive transcripts, expected answers, evidence IDs, `has_answer`, question
types, abstention labels, or metric results. Its output SHALL be schema-bound,
bounded in size, versioned, digest-addressed, and treated only as a disposable
candidate projection. A hosted-provider invocation SHALL use an empty MCP
configuration and SHALL explicitly disable shell, browser, computer, app,
plugin, workspace-dependency, image, and delegation tool surfaces. The exact
provider policy SHALL be part of the recorded provider version and cache
signature. An invalid, unavailable, or timed-out plan SHALL fall
back to the original question without creating or changing canonical data.

#### Scenario: A collection query is expanded without benchmark labels

- **WHEN** the planner receives a count or set question through the safe input
  boundary
- **THEN** it can return bounded generic retrieval aspects and aggregation
  intent without returning an answer or corpus-specific facts
- **AND** changing any excluded benchmark label leaves the safe-input digest
  and accepted plan unchanged

#### Scenario: The planner returns invalid output

- **WHEN** provider output violates the schema, digest binding, or bounded
  aspect policy
- **THEN** the output cannot affect ranking
- **AND** retrieval falls back to the original question with visible planner
  status

#### Scenario: The hosted provider is tool-free

- **WHEN** a schema-bound planner or reranker invokes the hosted provider
- **THEN** user configuration and repository rules are ignored, MCP servers
  are empty, and every supported external tool surface is explicitly disabled
- **AND** a result from an older or different provider policy cannot be
  replayed from cache or merged into the complete benchmark

### Requirement: Evidence-bound model-assisted candidate reranking

An enabled model-assisted candidate reranker SHALL receive only the question,
question date, and a bounded set of already PostgreSQL-eligible user-memory
snippets identified by per-request opaque tokens. It SHALL NOT receive real
entity IDs, assistant-generated text, benchmark labels, or metric results. An
activation policy SHALL be versioned and depend only on question text, never a
benchmark question type or observed metric. An
accepted evidence item SHALL reference a supplied opaque candidate token and a
supplied opaque memory-unit token belonging to that candidate. The unit token
SHALL resolve deterministically to exact supplied source text without trusting
a model-generated quotation. Candidate tokens SHALL identify ranked
occurrences so repeated external corpus IDs cannot collapse distinct supplied
sessions. Multiple valid items for one candidate SHALL be
deterministically consolidated to one candidate and SHALL NOT multiply its
rank weight. Unknown or mismatched tokens, invalid output, provider failure,
and empty repeat consensus SHALL NOT change the original rank after any
explicitly bounded provider retry is exhausted. Every accepted mapped entity
SHALL pass final PostgreSQL revalidation.

#### Scenario: Implicit support is recognized without trusting model text

- **WHEN** an eligible user memory implies the requested role without sharing
  the question's exact predicate
- **THEN** repeated reranker calls can identify its opaque candidate and
  memory-unit tokens
- **AND** only versioned repeat-consensus membership and bounded support
  strength can influence fusion after final PostgreSQL revalidation

#### Scenario: Repeated evidence sets vary

- **WHEN** repeated valid outputs contain a stable intersection plus additional
  candidates
- **THEN** a deterministic graph over normalized event keys may select the
  unique largest connected component after removing question and generic
  collection terms
- **AND** when no unique component of at least two candidates exists, only the
  intersection can influence fusion

#### Scenario: Repeated evidence sessions are recovered conservatively

- **WHEN** repeat consensus accepts model-bound evidence anchors
- **THEN** a deterministic TF-IDF graph over supplied user-memory text may add
  a candidate only when it connects independently to at least two accepted
  anchors after question and generic collection terms are removed and remains
  inside the versioned expansion-rank boundary
- **AND** a stable five-item intersection may remove only one isolated outlier
  when the other four form the unique largest connected component
- **AND** model and graph promotions together remain bounded to five and pass
  final PostgreSQL revalidation

#### Scenario: The reranker hallucinates a candidate or memory unit

- **WHEN** model output contains an unknown candidate token or a memory-unit
  token that was not supplied under that candidate
- **THEN** that evidence item is rejected before entity mapping
- **AND** it cannot create an assertion, relation, entity, or canonical event

### Requirement: Complete retrieval quality gate

The semantic retrieval policy SHALL be adopted only after the official script
reports at least 0.97 for session `recall_all@5`, `ndcg_any@5`,
`recall_all@10`, and `ndcg_any@10` on the complete cleaned LongMemEval-S
dataset. The run SHALL retain all 500 output records in dataset order, exclude
only the official 30 abstention records from aggregate metrics, record exact
dataset/model/policy revisions, and report build time, query latency, storage,
and failures.

#### Scenario: One official metric is below target

- **WHEN** the complete official evaluation reports any required metric below
  0.97
- **THEN** the candidate remains experimental and the adoption task is not
  complete
