use std::collections::{BTreeMap, BTreeSet};

use mmf_observability::{MetricDefinition, MetricRegistry, MetricType, ObservabilityError};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    schema_version: u32,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    definition: MetricDefinition,
    updates: Vec<Update>,
    expected_descriptors: BTreeSet<String>,
    expected_samples: BTreeMap<String, f64>,
}

#[derive(Deserialize)]
struct Update {
    labels: BTreeMap<String, String>,
    value: f64,
}

#[test]
fn language_neutral_metrics_contract() {
    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../contracts/observability-metrics-behavior.json"
    ))
    .expect("valid metrics fixture");
    assert_eq!(fixture.schema_version, 1);
    let registry = MetricRegistry::default();
    let mut descriptors = BTreeSet::new();
    let mut samples = BTreeMap::new();
    for case in fixture.cases {
        let name = case.definition.full_name();
        registry.register(case.definition.clone()).unwrap();
        // Re-registering the same definition is idempotent and preserves data.
        for update in case.updates {
            match case.definition.metric_type {
                MetricType::Counter => registry.increment(&name, update.labels, update.value),
                MetricType::Gauge => registry.set_gauge(&name, update.labels, update.value),
                MetricType::Histogram | MetricType::Summary => {
                    registry.observe(&name, update.labels, update.value)
                }
            }
            .unwrap();
        }
        registry.register(case.definition).unwrap();
        descriptors.extend(case.expected_descriptors);
        samples.extend(case.expected_samples);
    }
    let rendered = registry.render_prometheus();
    let mut actual_descriptors = BTreeSet::new();
    let mut actual_samples = BTreeMap::new();
    for line in rendered.split_terminator('\n') {
        if line.starts_with('#') {
            assert!(actual_descriptors.insert(line.to_owned()));
        } else {
            let (sample, value) = line.rsplit_once(' ').expect("sample has numeric value");
            assert!(
                actual_samples
                    .insert(sample.to_owned(), value.parse::<f64>().unwrap())
                    .is_none()
            );
        }
    }
    assert_eq!(actual_descriptors, descriptors);
    assert_eq!(actual_samples, samples);
}

fn definition(metric_type: MetricType) -> MetricDefinition {
    MetricDefinition {
        name: "bounded".to_owned(),
        metric_type,
        help: "Bounded metric".to_owned(),
        namespace: String::new(),
        labels: BTreeSet::from(["route".to_owned()]),
        buckets: vec![0.0, 1.0],
        max_series: 1,
    }
}

fn labels(route: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("route".to_owned(), route.to_owned())])
}

fn update(
    registry: &MetricRegistry,
    metric_type: MetricType,
    route: &str,
    value: f64,
) -> Result<(), ObservabilityError> {
    match metric_type {
        MetricType::Counter => registry.increment("bounded", labels(route), value),
        MetricType::Gauge => registry.set_gauge("bounded", labels(route), value),
        MetricType::Histogram | MetricType::Summary => {
            registry.observe("bounded", labels(route), value)
        }
    }
}

#[test]
fn invalid_updates_and_conflicting_registration_do_not_consume_series() {
    for metric_type in [
        MetricType::Counter,
        MetricType::Gauge,
        MetricType::Histogram,
        MetricType::Summary,
    ] {
        let registry = MetricRegistry::default();
        let definition = definition(metric_type);
        registry.register(definition.clone()).unwrap();
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(matches!(
                update(&registry, metric_type, "invalid", value),
                Err(ObservabilityError::InvalidMetricValue(_))
            ));
        }
        if metric_type == MetricType::Counter {
            assert!(matches!(
                update(&registry, metric_type, "invalid", -1.0),
                Err(ObservabilityError::InvalidMetricValue(_))
            ));
            assert!(matches!(
                registry.set_gauge("bounded", labels("invalid"), 1.0),
                Err(ObservabilityError::MetricTypeMismatch(_))
            ));
            assert!(matches!(
                registry.increment("bounded", BTreeMap::new(), 1.0),
                Err(ObservabilityError::MetricLabelMismatch { .. })
            ));
        }
        assert!(matches!(
            registry.register(MetricDefinition {
                max_series: 2,
                ..definition
            }),
            Err(ObservabilityError::MetricAlreadyRegistered(_))
        ));
        update(&registry, metric_type, "accepted", 1.0).unwrap();
        let before_rejection = registry.render_prometheus();
        assert!(matches!(
            update(&registry, metric_type, "rejected", 1.0),
            Err(ObservabilityError::MetricCardinalityExceeded(_))
        ));
        assert_eq!(registry.render_prometheus(), before_rejection);
        update(&registry, metric_type, "accepted", 2.0).unwrap();
    }
}

#[test]
fn clones_share_samples_and_enforce_cardinality_during_concurrent_updates() {
    let registry = MetricRegistry::default();
    registry.register(definition(MetricType::Counter)).unwrap();
    registry
        .increment("bounded", labels("accepted"), 0.0)
        .unwrap();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let registry = registry.clone();
            scope.spawn(move || {
                for _ in 0..50 {
                    registry
                        .increment("bounded", labels("accepted"), 0.5)
                        .unwrap();
                    assert!(matches!(
                        registry.increment("bounded", labels("rejected"), 1.0),
                        Err(ObservabilityError::MetricCardinalityExceeded(_))
                    ));
                }
            });
        }
    });
    let rendered = registry.render_prometheus();
    let sample = rendered
        .split_terminator('\n')
        .find(|line| !line.starts_with('#'))
        .unwrap();
    assert_eq!(
        sample
            .rsplit_once(' ')
            .unwrap()
            .1
            .parse::<f64>()
            .unwrap()
            .to_bits(),
        100.0_f64.to_bits()
    );
    assert!(!rendered.contains("rejected"));
}
