# Feature: Rebuildable semantic memory projection

## Scenario: Rebuild semantic memory units

Given canonical transcript events and a fixed projector and model revision

When the semantic projection is deleted and rebuilt at the same watermark

Then memory unit IDs, input digests, vectors, and entity mappings are equivalent

And canonical history is unchanged

## Scenario: Bind semantic ingress to its Pack and canonical source

Given a canonical string facet owned by one exact Pack and two current source entities

When a projection submits invented unit text, an unrelated Pack manifest, or coverage for only one source

Then invented text and the unrelated Pack are rejected

And incomplete source coverage cannot advance the semantic freshness watermark

And exact source substrings for both sources under one model and policy permit monotonic finalization

## Scenario: Revalidate semantic candidates

Given semantically similar memories exist inside and outside a permitted scope

When the semantic lane runs for that scope

Then only PostgreSQL-eligible entity IDs can be ranked

And every final result has canonical evidence and freshness metadata

And an enabled semantic candidate bound embeds only PostgreSQL-eligible lexical candidates and is visible in the policy signature

## Scenario: Cover distributed evidence

Given a count or temporal-order question is supported by multiple sessions

When semantic units and coverage-aware fusion are evaluated

Then distinct supporting session entities can occupy the bounded result set

And repeated execution at a fixed policy and watermark is deterministic

## Scenario: Ignore benchmark-only labels

Given source transcripts, dates, and question text are unchanged

When answers, evidence IDs, question types, and turn labels are replaced

Then projection digests and ranked entity IDs remain unchanged

## Scenario: Plan a collection query without labels

Given a versioned model-assisted planner with a bounded JSON schema

When it receives only an opaque request key, question text, and question date

Then its accepted output contains generic retrieval aspects and aggregation intent only

And answers, evidence IDs, question types, turn labels, and metrics cannot affect the plan

And invalid or unavailable output falls back to the original question without a canonical write

And hosted calls use an empty MCP configuration with shell, browser, computer, app, plugin, image, workspace, and delegation tools disabled

## Scenario: Revalidate model-assisted evidence

Given PostgreSQL-eligible candidates are represented by per-request opaque tokens

When a model-assisted reranker identifies implicit support in supplied user memory

Then every accepted item references known candidate and memory-unit tokens

And each memory-unit token resolves to exact supplied source text

And duplicate external corpus IDs retain distinct ranked occurrences

And every accepted item references known opaque evidence obligations

And repeated calls agree on intent, aggregation, and obligation kinds before stable fusion

And repeat-intersection evidence covers every required obligation after support filtering

And coverage ordering uses obligation IDs, support, directness, and stable source rank without parsing the question language

And mapped entity IDs pass final PostgreSQL revalidation

And unknown or mismatched tokens, unstable frames, incomplete coverage, exhausted bounded retries, or empty consensus preserve the original rank

## Scenario: Revalidate multilingual model-assisted evidence

Given a question and supplied user memories are written in a non-English language supported by the hosted model

When repeated model-assisted reranker calls return the same bounded opaque obligation frame

Then the executor applies the same token validation, repeat intersection, coverage ordering, and fallback rules without language-specific cue or stemming tables

## Scenario: Pass the complete quality gate

Given the official cleaned LongMemEval-S dataset and evaluation script

When all 500 questions are ranked without gold-label access

Then every required official session metric is at least 0.97

And build, storage, latency, model, policy, hash, and rebuild evidence is recorded
