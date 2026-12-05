use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use prometheus_client::collector::Collector;
use prometheus_client::encoding::{
    DescriptorEncoder, EncodeMetric, MetricEncoder, prometheus_text,
};
use prometheus_client::metrics::counter::Counter;
use prometheus_client::metrics::family::{Family, MetricConstructor};
use prometheus_client::metrics::gauge::Gauge;
use prometheus_client::metrics::histogram::Histogram;
use prometheus_client::metrics::{MetricType as PrometheusType, TypedMetric};
use prometheus_client::registry::Registry;
use serde::{Deserialize, Serialize};

use crate::ObservabilityError;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricType {
    Counter,
    Gauge,
    Histogram,
    Summary,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct MetricDefinition {
    pub name: String,
    pub metric_type: MetricType,
    pub help: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub labels: BTreeSet<String>,
    #[serde(default)]
    pub buckets: Vec<f64>,
    #[serde(default = "default_max_series")]
    pub max_series: usize,
}

const fn default_max_series() -> usize {
    1_000
}

impl MetricDefinition {
    pub fn validate(&self) -> Result<(), ObservabilityError> {
        if !valid_metric_name(&self.name)
            || (!self.namespace.is_empty() && !valid_metric_name(&self.namespace))
        {
            return Err(ObservabilityError::InvalidMetricName(self.full_name()));
        }
        if self.help.trim().is_empty() || self.max_series == 0 {
            return Err(ObservabilityError::InvalidMetricDefinition(
                self.full_name(),
            ));
        }
        if self.labels.iter().any(|label| !valid_label_name(label)) {
            return Err(ObservabilityError::InvalidMetricDefinition(
                self.full_name(),
            ));
        }
        if self.metric_type == MetricType::Histogram
            && (self.buckets.is_empty()
                || self.buckets.iter().any(|bucket| !bucket.is_finite())
                || self.buckets.windows(2).any(|pair| pair[0] >= pair[1]))
        {
            return Err(ObservabilityError::InvalidMetricDefinition(
                self.full_name(),
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn full_name(&self) -> String {
        if self.namespace.is_empty() {
            self.name.clone()
        } else {
            format!("{}_{}", self.namespace, self.name)
        }
    }
}

type Labels = Vec<(String, String)>;

#[derive(Clone, Debug)]
enum Sample {
    Counter(Counter<f64, AtomicU64>),
    Gauge(Gauge<f64, AtomicU64>),
    Distribution(Histogram),
}

impl TypedMetric for Sample {}

impl EncodeMetric for Sample {
    fn encode(&self, encoder: MetricEncoder<'_>) -> Result<(), fmt::Error> {
        match self {
            Self::Counter(metric) => metric.encode(encoder),
            Self::Gauge(metric) => metric.encode(encoder),
            Self::Distribution(metric) => metric.encode(encoder),
        }
    }

    fn metric_type(&self) -> PrometheusType {
        match self {
            Self::Counter(_) => PrometheusType::Counter,
            Self::Gauge(_) => PrometheusType::Gauge,
            Self::Distribution(_) => PrometheusType::Histogram,
        }
    }
}

#[derive(Clone, Debug)]
struct SampleConstructor {
    metric_type: MetricType,
    buckets: Vec<f64>,
}

impl MetricConstructor<Sample> for SampleConstructor {
    fn new_metric(&self) -> Sample {
        match self.metric_type {
            MetricType::Counter => Sample::Counter(Counter::default()),
            MetricType::Gauge => Sample::Gauge(Gauge::default()),
            MetricType::Histogram => {
                Sample::Distribution(Histogram::new(self.buckets.iter().copied()))
            }
            // MMF summaries expose count and sum only. An upstream histogram
            // with no finite buckets owns both accumulators; the adapter below
            // omits its implicit +Inf bucket from the legacy summary contract.
            MetricType::Summary => Sample::Distribution(Histogram::new([])),
        }
    }
}

#[derive(Clone, Debug)]
struct MetricFamily {
    definition: MetricDefinition,
    samples: Family<Labels, Sample, SampleConstructor>,
    series_count: usize,
}

impl MetricFamily {
    fn new(definition: MetricDefinition) -> Self {
        let samples = Family::new_with_constructor(SampleConstructor {
            metric_type: definition.metric_type,
            buckets: definition.buckets.clone(),
        });
        Self {
            definition,
            samples,
            series_count: 0,
        }
    }

    fn labels(&self, labels: BTreeMap<String, String>) -> Result<Labels, ObservabilityError> {
        let actual = labels.keys().cloned().collect::<BTreeSet<_>>();
        if actual != self.definition.labels {
            return Err(ObservabilityError::MetricLabelMismatch {
                expected: self.definition.labels.clone(),
                actual,
            });
        }
        let key = labels.into_iter().collect();
        if self.samples.get(&key).is_none() && self.series_count >= self.definition.max_series {
            return Err(ObservabilityError::MetricCardinalityExceeded(
                self.definition.full_name(),
            ));
        }
        Ok(key)
    }

    fn sample(&mut self, key: &Labels) -> Sample {
        if self.samples.get(key).is_none() {
            self.series_count += 1;
        }
        self.samples.get_or_create_owned(key)
    }

    fn render(&self, output: &mut String) {
        let mut registry = Registry::default();
        // Collectors retain MMF's help text and descriptors before the first
        // observation. Registry::register adds punctuation and skips empties.
        registry.register_collector(Box::new(self.clone()));
        let mut encoded = String::new();
        prometheus_text::encode(&mut encoded, &registry)
            .expect("encoding built-in metrics to a String cannot fail");

        let name = self.definition.full_name();
        let bucket_prefix = format!("{name}_bucket{{");
        let mut bounds = self.definition.buckets.iter();
        for line in encoded.split_terminator('\n') {
            let line = match self.definition.metric_type {
                MetricType::Histogram if line.starts_with(&bucket_prefix) => {
                    // The upstream Go-compatible float format can change the
                    // identity of very small/large `le` labels. Retain MMF's
                    // existing finite bound spelling without re-encoding any
                    // caller-provided labels.
                    let (labels, bound) = line
                        .rsplit_once("le=\"")
                        .expect("upstream histogram buckets include a final le label");
                    let (bound, suffix) = bound
                        .split_once('"')
                        .expect("upstream histogram bounds are quoted");
                    if bound == "+Inf" {
                        bounds = self.definition.buckets.iter();
                        line
                    } else {
                        // The upstream encoder emits the configured bounds in
                        // order for each series, followed by its +Inf bucket.
                        let bound = bounds
                            .next()
                            .expect("upstream histogram preserves configured bucket order");
                        output.push_str(labels);
                        output.push_str("le=\"");
                        output.push_str(&bound.to_string());
                        output.push('"');
                        suffix
                    }
                }
                MetricType::Summary if line.starts_with(&bucket_prefix) => continue,
                MetricType::Counter | MetricType::Summary if line.starts_with("# TYPE ") => {
                    output.push_str("# TYPE ");
                    output.push_str(&name);
                    if self.definition.metric_type == MetricType::Counter {
                        " counter"
                    } else {
                        " summary"
                    }
                }
                _ => line,
            };
            output.push_str(line);
            output.push('\n');
        }
    }
}

impl Collector for MetricFamily {
    fn encode(&self, mut encoder: DescriptorEncoder<'_>) -> Result<(), fmt::Error> {
        let metric_type = match self.definition.metric_type {
            // MMF accepts complete counter names, including names without
            // _total. Unknown suppresses automatic suffixing; render restores
            // the counter TYPE without rewriting any sample identifiers.
            MetricType::Counter => PrometheusType::Unknown,
            MetricType::Gauge => PrometheusType::Gauge,
            MetricType::Histogram | MetricType::Summary => PrometheusType::Histogram,
        };
        self.samples.encode(encoder.encode_descriptor(
            &self.definition.full_name(),
            &self.definition.help,
            None,
            metric_type,
        )?)
    }
}

/// Provider-neutral metric definitions and cardinality policy, backed by
/// `prometheus-client` storage and Prometheus 0.0.4 encoding.
#[derive(Clone, Debug, Default)]
pub struct MetricRegistry {
    families: Arc<Mutex<BTreeMap<String, MetricFamily>>>,
}

impl MetricRegistry {
    pub fn register(&self, definition: MetricDefinition) -> Result<(), ObservabilityError> {
        definition.validate()?;
        let name = definition.full_name();
        let mut families = self.lock_families();
        if let Some(existing) = families.get(&name) {
            if existing.definition == definition {
                return Ok(());
            }
            return Err(ObservabilityError::MetricAlreadyRegistered(name));
        }
        families.insert(name, MetricFamily::new(definition));
        Ok(())
    }

    pub fn increment(
        &self,
        name: &str,
        labels: BTreeMap<String, String>,
        amount: f64,
    ) -> Result<(), ObservabilityError> {
        if !amount.is_finite() || amount < 0.0 {
            return Err(ObservabilityError::InvalidMetricValue(name.to_owned()));
        }
        let mut families = self.lock_families();
        let family = family_mut(&mut families, name)?;
        if family.definition.metric_type != MetricType::Counter {
            return Err(ObservabilityError::MetricTypeMismatch(name.to_owned()));
        }
        let key = family.labels(labels)?;
        let Sample::Counter(counter) = family.sample(&key) else {
            unreachable!("metric type and storage are constructed together")
        };
        counter.inc_by(amount);
        Ok(())
    }

    pub fn set_gauge(
        &self,
        name: &str,
        labels: BTreeMap<String, String>,
        value: f64,
    ) -> Result<(), ObservabilityError> {
        if !value.is_finite() {
            return Err(ObservabilityError::InvalidMetricValue(name.to_owned()));
        }
        let mut families = self.lock_families();
        let family = family_mut(&mut families, name)?;
        if family.definition.metric_type != MetricType::Gauge {
            return Err(ObservabilityError::MetricTypeMismatch(name.to_owned()));
        }
        let key = family.labels(labels)?;
        let Sample::Gauge(gauge) = family.sample(&key) else {
            unreachable!("metric type and storage are constructed together")
        };
        gauge.set(value);
        Ok(())
    }

    pub fn observe(
        &self,
        name: &str,
        labels: BTreeMap<String, String>,
        value: f64,
    ) -> Result<(), ObservabilityError> {
        if !value.is_finite() {
            return Err(ObservabilityError::InvalidMetricValue(name.to_owned()));
        }
        let mut families = self.lock_families();
        let family = family_mut(&mut families, name)?;
        let key = family.labels(labels)?;
        if !matches!(
            family.definition.metric_type,
            MetricType::Histogram | MetricType::Summary
        ) {
            return Err(ObservabilityError::MetricTypeMismatch(name.to_owned()));
        }
        let Sample::Distribution(distribution) = family.sample(&key) else {
            unreachable!("metric type and storage are constructed together")
        };
        distribution.observe(value);
        Ok(())
    }

    /// Encode a Prometheus 0.0.4 scrape. Series order is unspecified.
    #[must_use]
    pub fn render_prometheus(&self) -> String {
        let families = self.lock_families();
        let mut output = String::new();
        for family in families.values() {
            family.render(&mut output);
        }
        output
    }

    fn lock_families(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, MetricFamily>> {
        self.families
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn family_mut<'a>(
    families: &'a mut BTreeMap<String, MetricFamily>,
    name: &str,
) -> Result<&'a mut MetricFamily, ObservabilityError> {
    families
        .get_mut(name)
        .ok_or_else(|| ObservabilityError::MetricNotRegistered(name.to_owned()))
}

fn valid_metric_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|byte| {
        (byte.is_ascii_alphabetic() || byte == b'_' || byte == b':')
            && bytes.all(|item| item.is_ascii_alphanumeric() || matches!(item, b'_' | b':'))
    })
}

fn valid_label_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|byte| {
        (byte.is_ascii_alphabetic() || byte == b'_')
            && bytes.all(|item| item.is_ascii_alphanumeric() || item == b'_')
    })
}
