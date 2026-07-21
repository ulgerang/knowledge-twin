# Feature: LongMemEval retrieval benchmark adapter

## Scenario: Isolate histories while preserving source sessions

Given two LongMemEval questions with timestamped history sessions

When the adapter ingests them through the public event API

Then each question has its own deterministic space and root scope

And each session transcript retains its source revision and occurred time

And no answer or evidence label becomes a canonical assertion

## Scenario: Emit official-compatible retrieval evidence

Given a question has labelled evidence session IDs

When the adapter runs its bounded FTS query

Then every returned entity is mapped back to its original session ID

And the JSONL record contains ranked session IDs and session-level retrieval metrics

And the metrics are calculated only after retrieval completes

## Scenario: Report abstention and answer-evaluation boundaries honestly

Given a question ID ends in `_abs`

When the adapter writes its retrieval output

Then the question remains in the output but outside retrieval aggregates

And no QA correctness is reported without a separately configured reader and official judge
