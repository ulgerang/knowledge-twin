# Feature: Scalable and resumable LongMemEval execution

## Scenario: Roll back an invalid event batch

Given a batch contains a valid space registration and a later invalid event

When the batch is submitted through the public API

Then the request fails as one unit

And neither canonical event is committed

## Scenario: Retry an accepted event batch

Given an ordered event batch has committed successfully

When the exact batch is submitted again

Then the original ordered receipts are returned as duplicates

And no canonical event is duplicated

## Scenario: Match partial natural-language terms

Given eligible session documents contain different terms from one question

And no single document contains every question term

When the FTS lane executes once for the complete question

Then partial lexical matches are returned in deterministic rank order

And all results are revalidated against PostgreSQL hard filters

## Scenario: Observe query duration

Given a valid structured query

When the query succeeds through the public API

Then the response contains a numeric Server-Timing duration

And the header exposes no database credential, SQL, or internal path

## Scenario: Resume an interrupted benchmark

Given a JSONL output contains completed question IDs

When the runner starts in resume mode against the same dataset and configuration

Then completed questions are skipped

And only missing questions are ingested and queried

And every new result is flushed with ingest and query timing

## Scenario: Retry a transient benchmark request

Given the service responds with HTTP 408, 429, or 503

When the runner has retry budget remaining

Then it retries with bounded exponential backoff

And a non-transient response is not retried by this policy
