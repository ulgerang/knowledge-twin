//! Phase 4.7 specialized-projection benchmark.
//!
//! Seeds 10K entities + 20K relations via set-based SQL, then measures real
//! hybrid query executor latency for exact, tag, FTS, graph, and combined
//! workloads. Marked `#[ignore]` to keep normal `cargo test` fast.
//!
//! Run: `cargo test -p twin-storage-postgres --test bench_hybrid -- --ignored --nocapture`

use std::str::FromStr;
use std::time::{Duration, Instant};

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use twin_core::*;
use twin_query::*;
use twin_storage_postgres::{PostgresStore, migrate};

fn bench_uuid(i: u32) -> uuid::Uuid {
    uuid::Uuid::parse_str(&format!("{i:08x}-0000-0000-0000-{i:012x}")).unwrap()
}

fn percentile(sorted_durations: &[Duration], p: f64) -> Duration {
    let idx = ((sorted_durations.len() as f64 - 1.0) * p).round() as usize;
    sorted_durations[idx.min(sorted_durations.len() - 1)]
}

struct BenchResult {
    name: &'static str,
    p50: Option<Duration>,
    p95: Option<Duration>,
    target_p95: Duration,
    error: Option<String>,
}

// ---------------------------------------------------------------------------
// TestDb setup (shared pattern)
// ---------------------------------------------------------------------------

struct TestDb {
    pool: PgPool,
    admin_pool: Option<PgPool>,
    schema: Option<String>,
    #[allow(dead_code)]
    _container: Option<testcontainers::ContainerAsync<testcontainers::GenericImage>>,
}

impl TestDb {
    async fn cleanup(self) {
        let Self {
            pool,
            admin_pool,
            schema,
            _container,
        } = self;
        pool.close().await;
        if let (Some(admin), Some(schema)) = (admin_pool, schema) {
            let _ = sqlx::query(&format!("DROP SCHEMA \"{schema}\" CASCADE"))
                .execute(&admin)
                .await;
            admin.close().await;
        }
        drop(_container);
    }
}

async fn setup() -> TestDb {
    if let Ok(url) = std::env::var("TEST_DATABASE_URL") {
        let base = PgConnectOptions::from_str(&url).expect("parse");
        let admin = PgPoolOptions::new()
            .connect_with(base.clone())
            .await
            .expect("admin");
        let schema = format!("bench_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE SCHEMA \"{schema}\""))
            .execute(&admin)
            .await
            .expect("schema");
        let opts = base.options([("search_path", schema.as_str())]);
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await
            .expect("pool");
        migrate(&pool).await.expect("migrate");
        TestDb {
            pool,
            admin_pool: Some(admin),
            schema: Some(schema),
            _container: None,
        }
    } else {
        use testcontainers::core::{IntoContainerPort, WaitFor};
        use testcontainers::runners::AsyncRunner;
        use testcontainers::{GenericImage, ImageExt};
        let image = GenericImage::new("postgres", "17-alpine")
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_env_var("POSTGRES_PASSWORD", "postgres");
        let container = image.start().await.expect("start");
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("port");
        let url = format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres");
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect(&url)
            .await
            .expect("connect");
        migrate(&pool).await.expect("migrate");
        TestDb {
            pool,
            admin_pool: None,
            schema: None,
            _container: Some(container),
        }
    }
}

// ---------------------------------------------------------------------------
// Bulk seed via set-based SQL
// ---------------------------------------------------------------------------

struct SeedInfo {
    space: uuid::Uuid,
    scope: uuid::Uuid,
    profile: String,
    #[allow(dead_code)]
    n_entities: u32,
}

#[allow(clippy::useless_format)]
async fn bulk_seed(
    pool: &PgPool,
    #[allow(dead_code)] n_entities: u32,
    n_relations: u32,
) -> SeedInfo {
    let space = bench_uuid(0xA0_00_00);
    let scope = bench_uuid(0xB0_00_00);
    let profile = "bench.profile";

    // 1. Source / revision / provenance
    let source_id: i64 =
        sqlx::query_scalar("INSERT INTO sources (identity) VALUES ('bench://src') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    let source_revision_id: i64 = sqlx::query_scalar(
        "INSERT INTO source_revisions (source_id, revision) VALUES ($1, 'rev-1') RETURNING id",
    )
    .bind(source_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let provenance_id: i64 = sqlx::query_scalar(
        "INSERT INTO provenance (actor, method, confidence) VALUES ('bench', 'deterministic', 1.0) RETURNING id",
    )
    .fetch_one(pool).await.unwrap();

    // 2. Space registered event
    sqlx::query(
        "INSERT INTO events (event_id, space_id, profile_namespace, producer_id, idempotency_key, \
         payload_digest, event_type, payload_version, payload, occurred_at, \
         source_id, source_revision_id, provenance_id, protocol_version, pack_id, pack_version) \
         VALUES ($1, $2, $3, 'bench', 'space', decode(repeat('ab',32),'hex'), \
         'space_registered', 1, '{}'::jsonb, now(), $4, $5, $6, 1, 'bench.harness', '0.1.0')",
    )
    .bind(bench_uuid(0x01_00_00))
    .bind(space)
    .bind(profile)
    .bind(source_id)
    .bind(source_revision_id)
    .bind(provenance_id)
    .execute(pool)
    .await
    .unwrap();

    // current_space_profiles
    sqlx::query("INSERT INTO current_space_profiles (space_id, profile_namespace) VALUES ($1, $2)")
        .bind(space)
        .bind(profile)
        .execute(pool)
        .await
        .unwrap();

    // 3. Scope created event
    let scope_ledger: i64 = sqlx::query_scalar(
        "INSERT INTO events (event_id, space_id, scope_id, profile_namespace, producer_id, idempotency_key, \
         payload_digest, event_type, payload_version, payload, occurred_at, \
         source_id, source_revision_id, provenance_id, protocol_version, pack_id, pack_version) \
         VALUES ($1, $2, $3, $4, 'bench', 'scope', decode(repeat('ab',32),'hex'), \
         'scope_created', 1, $7, now(), $5, $6, $8, 1, 'bench.harness', '0.1.0') \
         RETURNING ledger_sequence",
    )
    .bind(bench_uuid(0x02_00_00))
    .bind(space)
    .bind(scope)
    .bind(profile)
    .bind(source_id)
    .bind(source_revision_id)
    .bind(serde_json::json!({"parent": null, "label": "root"}))
    .bind(provenance_id)
    .fetch_one(pool).await.unwrap();

    // containment_history
    sqlx::query(
        "INSERT INTO containment_history (space_id, profile_namespace, scope_id, parent_scope_id, \
         valid_from_seq, opened_event) VALUES ($1, $2, $3, NULL, $4, $4)",
    )
    .bind(space)
    .bind(profile)
    .bind(scope)
    .bind(scope_ledger)
    .execute(pool)
    .await
    .unwrap();

    // current_scopes
    sqlx::query(
        "INSERT INTO current_scopes (scope_id, space_id, profile_namespace, parent_scope_id, label) \
         VALUES ($1, $2, $3, NULL, 'root')",
    )
    .bind(scope).bind(space).bind(profile)
    .execute(pool).await.unwrap();

    // 4. Bulk entity_registered events
    sqlx::query(&format!(
        "INSERT INTO events (event_id, space_id, scope_id, entity_id, profile_namespace, \
         producer_id, idempotency_key, payload_digest, event_type, payload_version, payload, occurred_at, \
         source_id, source_revision_id, provenance_id, protocol_version, pack_id, pack_version) \
         SELECT (lpad(to_hex(65536+i),8,'0')||'-0000-0000-0000-'||lpad(to_hex(65536+i),12,'0'))::uuid, \
                $1, $2, (lpad(to_hex(i),8,'0')||'-0000-0000-0000-'||lpad(to_hex(i),12,'0'))::uuid, \
                $3, 'bench', 'ent-'||i, decode(repeat('ab',32),'hex'), 'entity_registered', 1, \
                jsonb_build_object('scope', $2::text, 'label', 'entity-'||i), now(), \
                $4, $5, $6, 1, 'bench.harness', '0.1.0' \
         FROM generate_series(1, $7::int) AS i",
    ))
    .bind(space).bind(scope).bind(profile)
    .bind(source_id).bind(source_revision_id).bind(provenance_id)
    .bind(n_entities as i32)
    .execute(pool).await.unwrap();

    // current_entities
    sqlx::query(&format!(
        "INSERT INTO current_entities (entity_id, space_id, profile_namespace, scope_id, label) \
         SELECT (lpad(to_hex(i),8,'0')||'-0000-0000-0000-'||lpad(to_hex(i),12,'0'))::uuid, \
                $1, $2, $3, 'entity-'||i \
         FROM generate_series(1, $4::int) AS i",
    ))
    .bind(space)
    .bind(profile)
    .bind(scope)
    .bind(n_entities as i32)
    .execute(pool)
    .await
    .unwrap();

    // 5. Bulk facet events + projections
    // Determine the first entity event ledger_sequence
    let _first_ent_ledger: i64 = sqlx::query_scalar(
        "SELECT MIN(ledger_sequence) FROM events WHERE event_type = 'entity_registered'",
    )
    .fetch_one(pool)
    .await
    .unwrap();

    sqlx::query(&format!(
        "INSERT INTO events (event_id, space_id, scope_id, entity_id, profile_namespace, \
         producer_id, idempotency_key, payload_digest, event_type, payload_version, payload, occurred_at, \
         source_id, source_revision_id, provenance_id, protocol_version, pack_id, pack_version) \
         SELECT (lpad(to_hex(131072+i),8,'0')||'-0000-0000-0000-'||lpad(to_hex(131072+i),12,'0'))::uuid, \
                $1, $2, (lpad(to_hex(i),8,'0')||'-0000-0000-0000-'||lpad(to_hex(i),12,'0'))::uuid, \
                $3, 'bench', 'facet-'||i, decode(repeat('ab',32),'hex'), 'entity_state_facet_set', 1, \
                jsonb_build_object('entity', (lpad(to_hex(i),8,'0')||'-0000-0000-0000-'||lpad(to_hex(i),12,'0'))::uuid, \
                                   'facet', 'bench:status', 'value', \
                                   CASE WHEN i % 3 = 0 THEN 'active' WHEN i % 3 = 1 THEN 'draft' ELSE 'retired' END), \
                now(), $4, $5, $6, 1, 'bench.harness', '0.1.0' \
         FROM generate_series(1, $7::int) AS i",
    ))
    .bind(space).bind(scope).bind(profile)
    .bind(source_id).bind(source_revision_id).bind(provenance_id)
    .bind(n_entities as i32)
    .execute(pool).await.unwrap();

    let first_facet_ledger: i64 = sqlx::query_scalar(
        "SELECT MIN(ledger_sequence) FROM events WHERE event_type = 'entity_state_facet_set'",
    )
    .fetch_one(pool)
    .await
    .unwrap();

    // current_state_facets with set_seq referencing the facet event
    sqlx::query(&format!(
        "INSERT INTO current_state_facets (entity_id, space_id, profile_namespace, facet, value, set_seq) \
         SELECT (lpad(to_hex(i),8,'0')||'-0000-0000-0000-'||lpad(to_hex(i),12,'0'))::uuid, \
                $1, $2, 'bench:status', \
                to_jsonb(CASE WHEN i % 3 = 0 THEN 'active' WHEN i % 3 = 1 THEN 'draft' ELSE 'retired' END), \
                $3 + i - 1 \
         FROM generate_series(1, $4::int) AS i",
    ))
    .bind(space).bind(profile).bind(first_facet_ledger)
    .bind(n_entities as i32)
    .execute(pool).await.unwrap();

    // 6. search_documents
    sqlx::query(&format!(
        "INSERT INTO search_documents (space_id, profile_namespace, entity_id, doc_type, doc_key, body) \
         SELECT $1, $2, (lpad(to_hex(i),8,'0')||'-0000-0000-0000-'||lpad(to_hex(i),12,'0'))::uuid, \
                'entity', 'ent-'||i, 'entity-'||i || ' ' || \
                CASE WHEN i % 3 = 0 THEN 'active' WHEN i % 3 = 1 THEN 'draft' ELSE 'retired' END \
         FROM generate_series(1, $3::int) AS i",
    ))
    .bind(space).bind(profile).bind(n_entities as i32)
    .execute(pool).await.unwrap();

    // 7. Bulk relations: entity_i -> entity_((i+1) % N) + entity_i -> entity_((i*7+3) % N)
    sqlx::query(&format!(
        "INSERT INTO events (event_id, space_id, scope_id, entity_id, profile_namespace, \
         producer_id, idempotency_key, payload_digest, event_type, payload_version, payload, occurred_at, \
         source_id, source_revision_id, provenance_id, protocol_version, pack_id, pack_version) \
         SELECT (lpad(to_hex(196608+j),8,'0')||'-0000-0000-0000-'||lpad(to_hex(196608+j),12,'0'))::uuid, \
                $1, $2, sub_uuid::uuid, $3, 'bench', 'rel-'||j, decode(repeat('ab',32),'hex'), \
                'relation_activated', 1, \
                jsonb_build_object('relation', rel_uuid, 'subject', sub_uuid::text, \
                                   'predicate', 'bench:links', 'object', obj_uuid::text, \
                                   'object_space', $1::text, 'object_profile', $3), \
                now(), $4, $5, $6, 1, 'bench.harness', '0.1.0' \
         FROM generate_series(1, $7::int) AS j, \
         LATERAL ( \
             SELECT lpad(to_hex(CASE WHEN j <= $7/2 THEN j ELSE j - $7/2 END),8,'0')||'-0000-0000-0000-'||lpad(to_hex(CASE WHEN j <= $7/2 THEN j ELSE j - $7/2 END),12,'0') AS sub_uuid, \
                    lpad(to_hex(CASE WHEN j <= $7/2 THEN (j+1) % $8 + 1 ELSE ((j-$7/2)*7+3) % $8 + 1 END),8,'0')||'-0000-0000-0000-'||lpad(to_hex(CASE WHEN j <= $7/2 THEN (j+1) % $8 + 1 ELSE ((j-$7/2)*7+3) % $8 + 1 END),12,'0') AS obj_uuid, \
                    (lpad(to_hex(262144+j),8,'0')||'-0000-0000-0000-'||lpad(to_hex(262144+j),12,'0'))::uuid AS rel_uuid \
         ) sub",
    ))
    .bind(space).bind(scope).bind(profile)
    .bind(source_id).bind(source_revision_id).bind(provenance_id)
    .bind(n_relations as i32)
    .bind(n_entities as i32)
    .execute(pool).await.unwrap();

    let first_rel_ledger: i64 = sqlx::query_scalar(
        "SELECT MIN(ledger_sequence) FROM events WHERE event_type = 'relation_activated'",
    )
    .fetch_one(pool)
    .await
    .unwrap();

    // active_relations
    sqlx::query(&format!(
        "INSERT INTO active_relations (relation_id, space_id, profile_namespace, subject_id, predicate, object_id, object_space_id, object_profile_namespace) \
         SELECT (lpad(to_hex(262144+j),8,'0')||'-0000-0000-0000-'||lpad(to_hex(262144+j),12,'0'))::uuid, \
                $1, $2, sub_uuid::uuid, 'bench:links', obj_uuid::uuid, $1, $2 \
         FROM generate_series(1, $3::int) AS j, \
         LATERAL ( \
             SELECT lpad(to_hex(CASE WHEN j <= $3/2 THEN j ELSE j - $3/2 END),8,'0')||'-0000-0000-0000-'||lpad(to_hex(CASE WHEN j <= $3/2 THEN j ELSE j - $3/2 END),12,'0') AS sub_uuid, \
                    lpad(to_hex(CASE WHEN j <= $3/2 THEN (j+1) % $4 + 1 ELSE ((j-$3/2)*7+3) % $4 + 1 END),8,'0')||'-0000-0000-0000-'||lpad(to_hex(CASE WHEN j <= $3/2 THEN (j+1) % $4 + 1 ELSE ((j-$3/2)*7+3) % $4 + 1 END),12,'0') AS obj_uuid \
         ) sub",
    ))
    .bind(space).bind(profile)
    .bind(n_relations as i32)
    .bind(n_entities as i32)
    .execute(pool).await.unwrap();

    // relation_lifecycle_history
    sqlx::query(&format!(
        "INSERT INTO relation_lifecycle_history (space_id, profile_namespace, relation_id, subject_id, predicate, object_id, object_space_id, object_profile_namespace, valid_from_seq, opened_event) \
         SELECT $1, $2, (lpad(to_hex(262144+j),8,'0')||'-0000-0000-0000-'||lpad(to_hex(262144+j),12,'0'))::uuid, \
                sub_uuid::uuid, 'bench:links', obj_uuid::uuid, $1, $2, \
                $5 + j - 1, $5 + j - 1 \
         FROM generate_series(1, $3::int) AS j, \
         LATERAL ( \
             SELECT lpad(to_hex(CASE WHEN j <= $3/2 THEN j ELSE j - $3/2 END),8,'0')||'-0000-0000-0000-'||lpad(to_hex(CASE WHEN j <= $3/2 THEN j ELSE j - $3/2 END),12,'0') AS sub_uuid, \
                    lpad(to_hex(CASE WHEN j <= $3/2 THEN (j+1) % $4 + 1 ELSE ((j-$3/2)*7+3) % $4 + 1 END),8,'0')||'-0000-0000-0000-'||lpad(to_hex(CASE WHEN j <= $3/2 THEN (j+1) % $4 + 1 ELSE ((j-$3/2)*7+3) % $4 + 1 END),12,'0') AS obj_uuid \
         ) sub",
    ))
    .bind(space).bind(profile)
    .bind(n_relations as i32)
    .bind(n_entities as i32)
    .bind(first_rel_ledger)
    .execute(pool).await.unwrap();

    // 8. Projection watermarks
    let max_ledger: i64 = sqlx::query_scalar("SELECT MAX(ledger_sequence) FROM events")
        .fetch_one(pool)
        .await
        .unwrap();
    for proj in [
        "current_space_profiles",
        "current_scopes",
        "current_entities",
        "current_state_facets",
        "active_assertions",
        "active_relations",
        "search_documents",
    ] {
        sqlx::query("INSERT INTO projection_watermarks (projection_name, space_id, profile_namespace, canonical_ledger_seq, projected_ledger_seq) VALUES ($1, $2, $3, $4, $4) ON CONFLICT DO NOTHING")
            .bind(proj).bind(space).bind(profile).bind(max_ledger)
            .execute(pool).await.unwrap();
    }

    // Analyze for up-to-date statistics
    sqlx::query("ANALYZE").execute(pool).await.unwrap();

    SeedInfo {
        space,
        scope,
        profile: profile.to_string(),
        n_entities,
    }
}

// ---------------------------------------------------------------------------
// Measurement
// ---------------------------------------------------------------------------

async fn measure<F, Fut>(
    name: &'static str,
    target: Duration,
    iterations: usize,
    f: F,
) -> BenchResult
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    // Warmup
    for _ in 0..3 {
        if let Err(error) = f().await {
            println!("  {name:20}  ERROR during warmup: {error}");
            return BenchResult {
                name,
                p50: None,
                p95: None,
                target_p95: target,
                error: Some(error),
            };
        }
    }
    // Measure
    let mut durations: Vec<Duration> = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        if let Err(error) = f().await {
            println!("  {name:20}  ERROR during measurement: {error}");
            return BenchResult {
                name,
                p50: None,
                p95: None,
                target_p95: target,
                error: Some(error),
            };
        }
        durations.push(start.elapsed());
    }
    durations.sort();
    let p50 = percentile(&durations, 0.50);
    let p95 = percentile(&durations, 0.95);
    let pass = p95 <= target;
    println!(
        "  {:20}  p50={:.1}ms  p95={:.1}ms  target<{:.0}ms  {}",
        name,
        p50.as_secs_f64() * 1000.0,
        p95.as_secs_f64() * 1000.0,
        target.as_secs_f64() * 1000.0,
        if pass { "PASS" } else { "FAIL" },
    );
    BenchResult {
        name,
        p50: Some(p50),
        p95: Some(p95),
        target_p95: target,
        error: None,
    }
}

// ---------------------------------------------------------------------------
// Benchmark test
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn specialized_projection_benchmark() {
    let n_entities: u32 = std::env::var("BENCH_ENTITIES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10_000);
    let n_relations: u32 = std::env::var("BENCH_RELATIONS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20_000);
    let iterations: usize = std::env::var("BENCH_ITERATIONS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);

    println!("=== Phase 4.7 Specialized Projection Benchmark ===");
    println!("Scale: {n_entities} entities, {n_relations} relations, {iterations} iterations");
    println!("Environment: testcontainer PostgreSQL 17");
    println!();

    let test_db = setup().await;
    let pool = &test_db.pool;

    let seed = bulk_seed(pool, n_entities, n_relations).await;
    let store = PostgresStore::new(pool.clone());
    let space = SpaceId::from_uuid(seed.space);
    let scope = ScopeId::from_uuid(seed.scope);
    let profile_ns = ProfileNamespace::new(&seed.profile).unwrap();
    let entity_3 = EntityId::from_uuid(bench_uuid(3));
    let entity_6 = EntityId::from_uuid(bench_uuid(6));
    let entity_9 = EntityId::from_uuid(bench_uuid(9));

    let make_request = |lanes: Vec<LaneKind>, terms: QueryTerms| HybridQueryRequest {
        filters: HardFilters {
            target_space: space,
            target_profiles: vec![profile_ns.clone()],
            permitted_scope_roots: vec![scope],
            recursive_scopes: true,
            type_constraints: vec![FacetConstraint {
                facet: "bench:status".into(),
                allowed_values: vec![serde_json::json!("active")],
            }],
            canonical_assertions_only: false,
        },
        terms,
        enabled_lanes: lanes,
        consistency: QueryConsistency::Fast,
        explanation: ExplanationLevel::Minimal,
        budget: QueryBudget::default(),
    };

    let mut results: Vec<BenchResult> = Vec::new();

    // 1. Exact identity
    {
        let req = make_request(
            vec![LaneKind::Exact],
            QueryTerms {
                entity_ids: vec![entity_3, entity_6, entity_9],
                facet_constraints: vec![],
                fts_text: None,
                graph_starts: vec![],
                semantic: None,
                fact: None,
            },
        );
        let store = &store;
        results.push(
            measure(
                "Exact (3 IDs)",
                Duration::from_millis(100),
                iterations,
                || async {
                    store
                        .execute_fast_hybrid_query(&req, &[])
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                },
            )
            .await,
        );
    }

    // 2. Tag facet constraint
    {
        let req = make_request(
            vec![LaneKind::Tag],
            QueryTerms {
                entity_ids: vec![],
                facet_constraints: vec![FacetConstraint {
                    facet: "bench:status".into(),
                    allowed_values: vec![serde_json::json!("active")],
                }],
                fts_text: None,
                graph_starts: vec![],
                semantic: None,
                fact: None,
            },
        );
        let store = &store;
        results.push(
            measure(
                "Tag (active)",
                Duration::from_millis(200),
                iterations,
                || async {
                    store
                        .execute_fast_hybrid_query(&req, &[])
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                },
            )
            .await,
        );
    }

    // 3. FTS
    {
        let req = make_request(
            vec![LaneKind::Fts],
            QueryTerms {
                entity_ids: vec![],
                facet_constraints: vec![],
                fts_text: Some("entity active".into()),
                graph_starts: vec![],
                semantic: None,
                fact: None,
            },
        );
        let store = &store;
        results.push(
            measure(
                "FTS (entity active)",
                Duration::from_millis(200),
                iterations,
                || async {
                    store
                        .execute_fast_hybrid_query(&req, &[])
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                },
            )
            .await,
        );
    }

    // 4. Graph BFS depth 2
    {
        let req = make_request(
            vec![LaneKind::Graph],
            QueryTerms {
                entity_ids: vec![],
                facet_constraints: vec![],
                fts_text: None,
                graph_starts: vec![entity_3],
                semantic: None,
                fact: None,
            },
        );
        let store = &store;
        results.push(
            measure(
                "Graph depth 3",
                Duration::from_millis(500),
                iterations,
                || async {
                    store
                        .execute_fast_hybrid_query(&req, &[])
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                },
            )
            .await,
        );
    }

    // 5. Combined all lanes
    {
        let req = make_request(
            vec![
                LaneKind::Exact,
                LaneKind::Tag,
                LaneKind::Fts,
                LaneKind::Graph,
            ],
            QueryTerms {
                entity_ids: vec![entity_3],
                facet_constraints: vec![FacetConstraint {
                    facet: "bench:status".into(),
                    allowed_values: vec![
                        serde_json::json!("active"),
                        serde_json::json!("draft"),
                        serde_json::json!("retired"),
                    ],
                }],
                fts_text: Some("entity".into()),
                graph_starts: vec![entity_3],
                semantic: None,
                fact: None,
            },
        );
        let store = &store;
        results.push(
            measure(
                "Combined 4-lane",
                Duration::from_millis(500),
                iterations,
                || async {
                    store
                        .execute_fast_hybrid_query(&req, &[])
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                },
            )
            .await,
        );
    }

    // Summary
    println!();
    println!("--- Summary ---");
    let all_pass = results
        .iter()
        .all(|result| result.p95.is_some_and(|p95| p95 <= result.target_p95));
    for r in &results {
        if let (Some(p50), Some(p95)) = (r.p50, r.p95) {
            let status = if p95 <= r.target_p95 { "PASS" } else { "FAIL" };
            println!(
                "  {}: p50={:.1}ms p95={:.1}ms target<{:.0}ms [{status}]",
                r.name,
                p50.as_secs_f64() * 1000.0,
                p95.as_secs_f64() * 1000.0,
                r.target_p95.as_secs_f64() * 1000.0
            );
        } else {
            println!(
                "  {}: ERROR [{}]",
                r.name,
                r.error.as_deref().unwrap_or("unknown benchmark error")
            );
        }
    }
    println!();
    println!(
        "Overall: {}",
        if all_pass {
            "ALL TARGETS MET — specialized stores deferred"
        } else {
            "SOME TARGETS NOT MET — review needed"
        }
    );
    println!("Foundation evidence, not production capacity proof.");

    test_db.cleanup().await;
    assert!(all_pass, "one or more benchmark p95 targets were missed");
}
