# Backend plumbing

MMF delegates metric storage and exposition to `prometheus-client` 0.26 and
concurrency mechanics to Tower 0.5. Tokio continues to enforce deadlines and
cooperative scheduling. Existing MMF public interfaces remain
the integration boundary for services.

## Ownership

| Responsibility | Implementation owner |
| --- | --- |
| Counter/gauge storage, histogram observations and label-series storage | `prometheus-client` |
| Prometheus 0.0.4 encoding, label and HELP escaping | `prometheus-client` |
| Metric definitions, exact labels, registration conflicts and cardinality admission | MMF |
| Legacy counter names and count/sum-only Summary exposition | Small MMF compatibility adapter |
| Concurrency readiness and permit lifetime | Tower |
| Deadline futures and cooperative scheduling | Tokio |
| Admission mode, timeout settings, error mapping and operational counters | MMF |
| Retry eligibility, backoff, circuit breakers and fallback policies | MMF |

## Metrics compatibility

`MetricRegistry` keeps its registration, increment, gauge, observation and
`render_prometheus` APIs. Names include the caller's namespace and are emitted
exactly as registered, including counters with or without `_total`. Distinct
names such as `requests` and `requests_total` remain distinct.

Each upstream family is exported through a collector so unobserved definitions
still emit their HELP and TYPE descriptors and HELP text retains its original
wording. Upstream performs escaping. The compatibility adapter suppresses
automatic counter suffixing and restores the public `counter` TYPE descriptor.

MMF Summary metrics continue to expose a `summary` descriptor, `_count` and
`_sum`. An upstream histogram with no finite buckets owns the accumulators;
the adapter omits its implicit bucket. Quantiles have never been part of this
MMF Summary contract.

The output remains Prometheus text format 0.0.4. HTTP scrape endpoints should use
`Content-Type: text/plain; version=0.0.4; charset=utf-8`. Series order and scalar numeric
formatting are left to upstream; consumers should interpret samples instead of
comparing whole scrape strings. Histogram boundaries, values and label identities
remain unchanged, including very small or large bounds and negative zero.

## Resilience compatibility

`Bulkhead::execute` and `ResilienceManager::execute` retain their generic future
and error interfaces, including borrowed and non-`Send` values. The concurrency
service forwards each operation's future and result directly.

Cloned bulkheads share the same concurrency capacity. Immediate rejection and
bounded admission waits retain their existing meaning. An execution deadline
starts after admission; the manager's outer deadline includes admission, retry
backoff and operation time. Dropping active or queued work releases its Tower
reservation. Existing success, failure, rejection and timeout counters retain
their MMF meanings.

Tokio's timeout checks elapsed deadlines even when an operation exhausts its
cooperative scheduling budget. Waiting admission wraps Tower readiness with
Tokio's cooperative adapter so repeated immediate completions continue to yield
to other tasks. These preserve the original semaphore/timeout behavior.

Callers continue to supply retry eligibility. Tower integration introduces no
automatic retry policy for issuance, signing or other side effects.

## Dependency and rollout impact

The lockfile adds `prometheus-client`, `prometheus-client-derive-encode` and
`dtoa`. Tower retains its existing version and enables `limit`
only in `mmf-resilience`. Paused-time tests enable Tokio's `test-util` as a
development dependency. These are in-process libraries with the existing Rust
1.95 requirement and require no additional runtime services.

The retired implementation consists of handwritten per-series numeric storage,
histogram/count/sum accumulation, label escaping and scrape serialization, plus
direct semaphore acquisition/permit management. MMF retains policy and the
documented exposition compatibility adapter. No upstream fork is introduced.

Language-neutral fixtures under `contracts/` and tests in the owning crates
exercise the retained contracts. The complete workspace gate remains:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Consumers adopt this change through a reviewed MMF revision and verify their
scrape endpoint and protected-operation lifecycle at the service boundary.

## Upstream references

- [Prometheus client 0.26.0](https://github.com/prometheus/client_rust/releases/tag/v0.26.0)
- [Prometheus 0.0.4 encoder](https://github.com/prometheus/client_rust/blob/v0.26.0/src/encoding/prometheus_text.rs)
- [Tower concurrency limit](https://docs.rs/tower/0.5.3/tower/limit/struct.ConcurrencyLimit.html)
- [Tokio timeout](https://docs.rs/tokio/1.54.1/tokio/time/fn.timeout.html)
- [Tokio cooperative adapter](https://docs.rs/tokio/1.54.1/tokio/task/coop/fn.cooperative.html)
