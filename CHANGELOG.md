# Marty Microservices Framework - Changelog

## [Unreleased]

### Changed

- Credential authorization now requires a caller-resolved `CedarPolicyEngine`.
  `CredentialVerificationPolicyEngine::new(cedar)` replaces the implicit preset
  and `Default`; the shared `CREDENTIAL_VERIFICATION_SCHEMA` remains available.
  Format, compliance, trust, algorithm, and freshness rules belong to the active
  domain policy. Diagnostics retain the configured Cedar policy identifiers.
- Made the 18-crate Rust workspace the only MMF implementation and marked
  every capability `native-active` in the machine-readable inventory.
- Replaced Python CI, dependency automation, contributor commands, and stale
  migration documentation with Rust-only equivalents and retirement guards.
- Replaced the obsolete CLI `--python-version` setting with tested
  `--rust-version` configuration.

### Added

- Added an immutable Rust release channel that validates all 18 crate package
  manifests, emits signed source/SBOM/provenance assets, and optionally
  publishes crates in dependency order behind the registry environment gate.

### Removed

- Breaking: retired the in-memory outbox scheduler and its legacy entry/dead-letter
  types, after Flow switched to native Apalis. Use native PostgreSQL jobs for
  durable delivery, fencing, retries and replay; the independent in-memory
  message transport and native routing partition function remain available.

- Breaking: removed the unused `mmf-workflow` crate, generic workflow/saga
  state machine, facade/re-exports and saga CLI scaffold. Use native
  `apalis-workflow` directly for technical workflows and keep business
  compensation semantics in their domain owner. Callback retry timing migrates
  to the existing resilience policy; no compatibility engine is retained.

- Breaking in 0.2: removed the custom metrics registry API in favor of native
  `prometheus-client`. See [Metrics API in 0.2](README.md#metrics-api-in-02)
  for removed guarantees and migration guidance.
- Removed the frozen `marty-msf` source, packaging, examples, generated
  reports, Python-specific operations tooling, and obsolete workflows after
  consumer, parity, artifact, dual-backup, and aggregate beta gates passed.

### Security

- Bound releases to annotated semantic-version tags whose commits are on
  protected `main` and whose versions exactly match the Cargo workspace.
- Retained exact release hashes, dual recovery copies, and a complete Git
  bundle before removing obsolete Python releases and tags.

## October 2025 - Framework Modernization Complete

### Major Achievements

#### ✅ Legacy Code Migration & Cleanup

**Marty Chassis → Framework Migration**

- Successfully migrated all `marty_chassis` dependencies to `src/framework` architecture
- Updated service templates, test infrastructure, and API gateway patterns
- Created backward compatibility shims with deprecation warnings
- Established clear migration patterns for existing services
- Legacy `marty_chassis` code completely removed from repository

#### ✅ Project Restructuring

**New Organized Structure**

- Restructured project layout following modern Python package standards
- Moved all source code to `mmf/` for better organization
- Consolidated all service templates under `services/` directory
- Organized documentation under `docs/` with clear categorization
- Created dedicated `ops/` directory for operational concerns

#### ✅ External Connectors Decomposition

- Decomposed monolithic 1,388-line module into focused packages:
  - `enums.py` - Core connector types and data formats
  - `config.py` - Configuration classes
  - `base.py` - Abstract connector interface
  - `transformation.py` - Data transformation engine
  - `connectors/` - Specific connector implementations
- All legacy shim imports successfully migrated
- Comprehensive unit test coverage established

#### ✅ Deployment Strategies Decomposition

- Decomposed 1,510-line module into organized package structure
- All consumers updated to use package imports
- Legacy shim files removed after verification

#### ✅ Plugin Configuration Modernization

- Removed legacy `PluginContext.get_plugin_config_sync` method
- Removed deprecated `config.plugins` fallback pattern
- New `PluginConfigManager` provides async configuration management

### Infrastructure & Platform Enhancements

#### ✅ Enhanced Observability Implementation

- Standardized OpenTelemetry instrumentation across all service templates
- Enhanced correlation ID tracking with multi-dimensional context
- Environment-aware configuration with automatic sampling rates
- Default Grafana dashboards for service and plugin debugging
- Complete infrastructure stack with OpenTelemetry Collector, Jaeger, and Prometheus

#### ✅ Service Mesh Integration

- First-class support for both Istio and Linkerd service meshes
- Comprehensive traffic management policies (circuit breakers, fault injection, retry policies)
- New CLI commands for service mesh installation and management
- Enhanced Kustomize overlays with service mesh configurations

#### ✅ Resilience Framework Implementation

- Standardized HTTP and Redis connection pooling with health monitoring
- Circuit breaker and bulkhead middleware integration with FastAPI
- Comprehensive load testing framework with realistic concurrency testing
- Plugin foundation with resilient infrastructure for all components

#### ✅ API Documentation & Contract Testing

- Unified API documentation system supporting REST and gRPC services
- Multiple output formats (HTML, Markdown, OpenAPI specs, Postman collections)
- Enhanced contract testing framework with gRPC support
- Consumer-driven contract testing with interactive creation tools
- Comprehensive CLI commands for API management and testing

### Framework Consolidation

#### ✅ Duplicate Implementation Cleanup

- Consolidated gRPC server implementations into `UnifiedGrpcServer`
- Removed deprecated `GRPCServiceFactory` and updated all templates
- Standardized database manager implementations
- Unified monitoring and observability components

#### ✅ Code Quality & Testing Enhancements

- SQL syntax fixes across all database initialization scripts
- Enhanced automated test conversion framework
- Comprehensive test coverage for all new components
- Code quality improvements with standardized patterns

### Consumer Impact

✅ **Clear Migration Path**: Working examples available for chassis → framework migration
✅ **Modern Templates**: All service templates use framework-first patterns
✅ **Backward Compatibility**: Existing services continue working during transition
✅ **Test Coverage**: Framework components properly validated by test suite
✅ **Enhanced Developer Experience**: Unified CLI, better documentation, clearer patterns

### Breaking Changes

- **Removed**: All `marty_chassis` imports (use framework equivalents)
- **Removed**: Legacy `PluginContext.get_plugin_config_sync` method
- **Removed**: Deprecated `config.plugins` fallback pattern
- **Removed**: `GRPCServiceFactory` (use `UnifiedGrpcServer`)

### Migration Guide

For services still using legacy patterns:

1. Update imports from `marty_chassis` to `src.marty_msf.framework`
2. Replace `PluginContext.get_plugin_config_sync` with `PluginConfigManager`
3. Update gRPC services to use `UnifiedGrpcServer`
4. Follow examples in `services/` directory for modern patterns

---

*This changelog consolidates all migration status documents and implementation summaries. For technical details, see individual documentation files in `docs/guides/` and `docs/architecture/`.*
