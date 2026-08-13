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

### Requirement: Source-bound semantic projection ingress

Semantic projection ingress SHALL require the supplied Pack manifest to
declare the request profile and source facet, and the referenced canonical
facet event SHALL match the exact Pack ID/version, space, profile, entity,
facet, and ledger sequence. Every submitted unit body SHALL be a nonblank exact
substring of that canonical string facet; storage SHALL derive and retain the
source and unit digests internally. Caller-precomputed embeddings remain
disposable, versioned candidate projections: they SHALL be finite,
L2-normalized, dimension-consistent, and replay-stable for the exact unit and
model identity, and SHALL NOT create canonical knowledge or bypass final hard
filters.

A semantic model/policy watermark SHALL advance only after every current
matching source facet at the requested boundary has exact unit and embedding
coverage for that projector, unit policy, provider, model, and revision.
Incomplete coverage SHALL fail closed without a freshness watermark, and a
later finalization SHALL NOT regress an existing watermark.

#### Scenario: Invented text or an unrelated Pack is submitted

- **WHEN** a semantic unit body is absent from its canonical source facet or the manifest does not own the referenced source event
- **THEN** projection is rejected before the invalid unit can affect retrieval
- **AND** no freshness watermark is advanced

#### Scenario: One of two current sources is not projected

- **WHEN** only one of two current matching source facets has exact unit and model coverage at the requested boundary
- **THEN** finalization rejects the incomplete coverage
- **AND** projecting the second source permits one monotonic profile watermark to be recorded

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
activation policy SHALL be versioned and either select every question or depend
only on question text, never a benchmark question type or observed metric. An
accepted evidence item SHALL reference a supplied opaque candidate token and a
supplied opaque memory-unit token belonging to that candidate. The unit token
SHALL resolve deterministically to exact supplied source text without trusting
a model-generated quotation. Candidate tokens SHALL identify ranked
occurrences so repeated external corpus IDs cannot collapse distinct supplied
sessions. Multiple valid items for one candidate SHALL be
deterministically consolidated to one candidate and SHALL NOT multiply its
rank weight. The model SHALL express independently necessary evidence as
bounded opaque obligations and bind every evidence item to one or more known
obligation IDs. The executor SHALL compare only versioned intent, aggregation,
obligation kinds, and supplied token bindings; it SHALL NOT parse the question
with language-specific cue lists or stemming rules. Unknown or mismatched
candidate, memory-unit, or obligation tokens, invalid output, provider failure,
unstable repeated obligation frames, incomplete obligation coverage, and empty
repeat consensus SHALL NOT change the original rank after any explicitly
bounded provider retry is exhausted. Every accepted mapped entity SHALL pass
final PostgreSQL revalidation.

#### Scenario: Implicit support is recognized without trusting model text

- **WHEN** an eligible user memory implies the requested role without sharing
  the question's exact predicate
- **THEN** repeated reranker calls can identify its opaque candidate,
  memory-unit, and obligation tokens
- **AND** only versioned repeat-consensus membership, obligation coverage, and
  bounded support strength can influence fusion after final PostgreSQL
  revalidation

#### Scenario: Repeated obligation frames vary

- **WHEN** repeated valid outputs disagree on intent, aggregation, or the
  multiset of obligation kinds
- **THEN** the original rank is preserved with visible unstable-frame status
- **AND** model-generated event text cannot resolve the disagreement

#### Scenario: Stable obligations cover distributed evidence

- **WHEN** repeated outputs agree on an opaque obligation frame and on supplied
  candidate-to-obligation bindings
- **THEN** repeat-intersection evidence is ordered by deterministic marginal
  obligation coverage, support strength, directness, and stable source rank
- **AND** every required obligation must remain covered after the configured
  support threshold or the original rank is preserved
- **AND** no unselected candidate is added by language-specific lexical rules

#### Scenario: The question and memories are not English

- **WHEN** the hosted model returns a valid stable obligation frame for a
  supported language
- **THEN** the same schema validation, repeat consensus, coverage ordering, and
  fallback rules apply without a language-specific parser in the executor

#### Scenario: The reranker hallucinates a candidate, memory unit, or obligation

- **WHEN** model output contains an unknown candidate token, a memory-unit
  token that was not supplied under that candidate, or an unknown obligation ID
- **THEN** that evidence item is rejected before entity mapping
- **AND** it cannot create an assertion, relation, entity, or canonical event

#### Scenario: Evidence-window capacity is separated from displayed top-k

- **WHEN** the versioned schema, prompt, consensus, and fusion policies raise
  the evidence-window and obligation bounds above the displayed top-k
- **THEN** questions whose gold answer spans more sessions than the previous
  window cap become representable in the evidence window
- **AND** the displayed top-five and top-ten output semantics remain unchanged
  because promotion is bounded by a separate top-k constant
- **AND** a question that requires more sessions than the displayed top-five
  cutoff can express all of its evidence in the window while its top-five
  recall impossibility is reported explicitly rather than hidden

#### Scenario: Schema version invalidates prior attempt caches

- **WHEN** the schema, prompt, consensus, and fusion versions are bumped
  together as one signed revision
- **THEN** attempt caches recorded under a prior schema version cannot be
  replayed as if they were current
- **AND** the streaming merger rejects any fragment whose versioned signature
  differs from the uniform current signature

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
