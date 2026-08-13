## Why

LongMemEval needs a public, non-canonical candidate-projection path to measure
explicit-Lens lexical retrieval without leaking benchmark labels.

## What Changes

- Add structural SDK candidate Claim and Lens-run wire contracts and loopback endpoints.
- Add an opt-in LongMemEval Claim lexical retrieval mode; FTS remains default.

## Impact

Candidate rows and coverage only; canonical events, assertions, and relations remain unchanged.
