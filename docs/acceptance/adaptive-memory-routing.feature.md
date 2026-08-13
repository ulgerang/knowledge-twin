# Feature: Adaptive evidence-backed memory routing

## Scenario: Interpret one source through multiple bounded views

Given canonical source events and exact Evidence Slices are available

When multiple declared Lenses emit candidate Referents and Claims

Then their interpretations coexist without changing the canonical source

And Working Memory selects exact Lens and policy versions for the current task

## Scenario: Route a supported-language question without labels

Given candidate Claim retrieval has returned PostgreSQL-eligible sessions

When the all-question policy invokes bounded evidence adjudication

Then the adjudicator receives only the question, date, anonymized candidates, and user-authored evidence

And answers, answer-session IDs, question type, and metrics are absent until ranking is final

And accepted evidence may promote only supplied candidates using supplied evidence units

And activation does not depend on English aggregation cues

## Scenario: Promote evidence from below the requested result cutoff

Given the bounded adjudication candidate count is larger than the requested output count

When accepted evidence refers to an eligible candidate below the output cutoff

Then that candidate may be promoted before the final result is truncated

And the returned result count does not exceed the requested output count

## Scenario: Preserve the deterministic candidate rank on provider failure

Given candidate Claim retrieval completed successfully

When evidence adjudication times out, fails validation, or yields no accepted evidence

Then the original candidate rank is returned unchanged

And the fallback reason and provider policy versions are visible

And no canonical event, assertion, relation, Claim, Referent, or Entity merge is written
