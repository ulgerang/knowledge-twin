# Feature: Domain-neutral temporal Knowledge Twin

The following scenarios are implementation contracts. They do not require Cucumber.

## Scenario: Reconstruct the current and historical state of one entity

Given an entity has requested, observed, verified, and superseded events

And every event records source revision and provenance

When a user queries the current state

Then only the active canonical state is returned

And the response includes its source and projection watermarks

When the user queries an earlier event or revision

Then the state active at that boundary is returned

And later events remain absent from that historical view

## Scenario: Query a recursive project scope

Given an organization contains a workspace

And the workspace contains project A

And project A contains group B

And group B contains components C and D

When a user queries project A recursively

Then B, C, and D are included once

And the containment path is visible

And a containment cycle would be rejected

## Scenario: Preserve explicit cross-project relations

Given component D in project A depends on service F in project F

When a user expands project A dependencies within the allowed graph budget

Then the D-to-F edge is returned with provenance and validity

And project F does not become a child of project A

And the more restrictive access policy applies

## Scenario: Keep agent inference out of canonical state

Given an agent proposes that entity A implements requirement R

And no human promotion or deterministic verification exists

When a canonical-only query is executed

Then the proposed assertion is excluded

And a candidate-inclusive query identifies it as candidate evidence

## Scenario: Accept coding evidence without embedding coding products

Given an external coding adapter emits versioned OpenSpec, GDC, Git, and test fixture envelopes through the public protocol

When feature A progresses from request to verified implementation

Then the timeline and impacted structure graph are queryable

And coding state facets are defined by the external profile policy

And the kernel has no GDC-specific entity or relation types

And Knowledge Twin has no runtime dependency on GDC or GDC Sentinel

## Scenario: Support fiction without changing the kernel vocabulary

Given the Fiction Pack maps a character, scenes, story events, and canon evidence

When a later scene contradicts and supersedes an earlier claim

Then both claims and their sources remain queryable

And the active canon follows the Fiction Pack authority policy

And the kernel has no fiction-specific entity or relation types

## Scenario: Combine coding and fiction profiles safely

Given a game project enables coding.external and fiction.worldbuilding

And a quest concept is implemented by a namespaced external coding node

When the project graph is queried

Then the quest and code node remain separate namespaced identities

And the implementedBy bridge is explicit and provenance-bound

And neither Pack can promote the other Pack's assertions

## Scenario: Combine deterministic retrieval lanes

Given PostgreSQL exact, tag, FTS, and graph projections are current

When a query uses all enabled lanes

Then scope, permission, time, and active-state hard filters run first

And lane ranks are fused by a versioned deterministic policy

And every result contains minimal match, source, authority, profile, and freshness evidence

And detailed graph paths are returned only when requested

## Scenario: Report freshness honestly

Given one source revision is newer than its projection watermark

When a fast query runs

Then the latest known projection is returned as stale

When a fresh query runs

Then the source is reconciled before the response

Or the response explains why freshness could not be established

## Scenario: Keep PostgreSQL as the sole canonical authority

Given canonical events, assertions, relations, provenance, and watermarks are committed in PostgreSQL

And an optional ontology or graph database has consumed a one-way projection feed

When the optional projection is deleted or unavailable

Then canonical writes and historical queries remain available from PostgreSQL

And the optional store cannot promote, retract, or retire canonical records

When the optional projection returns candidate identities after it is rebuilt

Then permissions, validity, canonical status, and freshness are revalidated in PostgreSQL

## Scenario: Rebuild all projections

Given the PostgreSQL event ledger and source fixtures are intact

When current-state, graph, tag, and FTS projections are removed and rebuilt

Then canonical state and active relations match the pre-rebuild result

And no runtime query needs to scan OpenSpec or OKF Markdown
