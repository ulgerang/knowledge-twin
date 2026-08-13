# Feature: LongMemEval candidate Claim retrieval

## Scenario: Project bounded label-free user-turn Claims

Given a LongMemEval transcript imported as canonical source events

When the declared token-mention Lens projects each user turn into candidate Claims

Then each user turn contributes at most the Lens's declared per-turn output bound

And each projection request stays within the Lens's declared batch output bound

And extraction and ranking receive no answer, answer-session ID, question type, or metric

And the Claims remain candidate interpretations with exact source slices

## Scenario: Finalize complete source coverage before candidate retrieval

Given every imported transcript source is explicitly covered by the declared Lens run

When the run is finalized at its canonical ledger boundary

Then Working Memory may return matching candidate Claims with visible completeness metadata

But if coverage is incomplete, stale, or truncated, the benchmark query fails closed
