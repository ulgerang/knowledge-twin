# Phase 3 Tasks

## 1. Reference Fiction Pack

- [ ] Create proposed examples/domain-packs/fiction/ manifest, namespace, authority policy, and state facets using the public SDK or protocol.
- [ ] Define character, scene, chapter, location, world rule, and story event mappings.
- [ ] Define contradiction and supersession as explicit events and relations.
- [ ] Prove the reference pack has no direct PostgreSQL or projection-table access.

## 2. Fiction Fixture

- [ ] Create a character who moves locations, changes a relationship, and is later contradicted by another scene.
- [ ] Include author-approved canon and unapproved planning notes.
- [ ] Include story time and source revision time.

## 3. Mixed Fixture

- [ ] Create a fiction quest entity and a namespaced external coding implementation entity.
- [ ] Link them with an explicit implementedBy relation and provenance.
- [ ] Verify neither profile can impersonate the other's identity or authority.

## 4. Query

- [ ] Query the current canon state and its history.
- [ ] Query related scenes, characters, and contradictions.
- [ ] Query the quest and its code implementation through the bridge edge.
- [ ] Query one project containing both profiles without duplicate entities.

## 5. Verification

- [ ] Run focused Fiction and mixed-profile tests.
- [ ] Run all workspace tests.
- [ ] Run openspec validate define-knowledge-twin-foundation --strict.

## Handoff Check

- [ ] Record whether the kernel required any domain-specific change and treat such a change as a design review trigger.
