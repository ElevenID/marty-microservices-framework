use std::collections::{BTreeMap, BTreeSet};

use mmf_observability::{MetricDefinition, MetricRegistry, MetricType};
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
    let recorder = registry.clone();
    let mut descriptors = BTreeSet::new();
    let mut samples = BTreeMap::new();
    for case in fixture.cases {
        let name = case.definition.full_name();
        registry.register(case.definition.clone()).unwrap();
        // Re-registering the same definition is idempotent and preserves data.
        for update in case.updates {
            match case.definition.metric_type {
                MetricType::Counter => recorder.increment(&name, update.labels, update.value),
                MetricType::Gauge => recorder.set_gauge(&name, update.labels, update.value),
                MetricType::Histogram | MetricType::Summary => {
                    recorder.observe(&name, update.labels, update.value)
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
