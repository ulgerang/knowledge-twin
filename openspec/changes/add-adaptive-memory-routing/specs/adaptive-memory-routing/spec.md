## ADDED Requirements

### Requirement: The product model SHALL be evidence-backed dynamic memory

Current product and architecture documentation SHALL describe immutable source
events, exact Evidence Slices, versioned candidate interpretations, and bounded
Working Memory as the primary model. Ontology terminology SHALL be reserved for
a specific optional technology, interoperability contract, or historical
decision.

#### Scenario: Multiple interpretations share one source

- **WHEN** several declared Lenses interpret the same exact Evidence Slice
- **THEN** the candidate interpretations may coexist and change independently without changing the canonical source

### Requirement: Adaptive routing SHALL be label isolated and bounded

The composed retrieval path SHALL route using only question text, question
date, explicit caller policy, and already eligible candidate evidence. It SHALL
NOT pass answers, answer session IDs, question type, or metrics into routing,
adjudication, or rank construction. Candidate retrieval SHALL use the larger of
the requested output cutoff and the bounded adjudication candidate count, and
SHALL truncate only after adjudication.

#### Scenario: A supported-language question is routed

- **WHEN** candidate Claim retrieval completes under the all-question policy
- **THEN** bounded anonymized user evidence is supplied to the declared adjudication provider
- **AND** only schema-valid references to supplied candidates and evidence units may affect rank
- **AND** no English cue list determines whether the provider is invoked

#### Scenario: Evidence begins below the output cutoff

- **WHEN** an eligible evidence candidate is below the requested output cutoff but within the declared adjudication candidate count
- **THEN** the adjudicator may promote that candidate before the final output is truncated

#### Scenario: Adjudication is unavailable or invalid

- **WHEN** the provider fails, times out, returns invalid output, or produces no accepted evidence
- **THEN** the original candidate Claim rank is preserved with visible fallback diagnostics

### Requirement: Adaptive retrieval SHALL remain a read-only task view

Evidence adjudication SHALL NOT append canonical events, assertions, relations,
Claims, Referents, or Entity merges. All candidates SHALL already have passed
PostgreSQL hard filters and source revalidation.

#### Scenario: A composed query completes

- **WHEN** adaptive evidence routing promotes supplied candidates
- **THEN** the response records provider, policy, evidence, and freshness metadata
- **AND** canonical and candidate projection row counts remain unchanged by the adjudication stage
