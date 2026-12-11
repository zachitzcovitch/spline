# Changelog

User-visible changes to Splinekit are recorded here. The project has no published
release yet; the workspace version is a development version.

## Unreleased

### Added

- Rust: every failure that came with a response keeps its `headers`, as the
  TypeScript client's do. `CallError`'s `Application`, `Framework`, `Http` and
  `Protocol` are struct variants with a boxed `headers` field (`Application {
  error, headers }`, `Framework { fault, headers }`, …), and
  `CallError::headers()` reads them for any kind. Matches add `..`. A call
  naming an operation the client doesn't have is now `Encode`, not
  `Protocol`, since no response was involved.

- TypeScript: every failure that came with a response carries its `headers`:
  `http`, `framework` and `protocol` failures, and an application error's
  context (`{ status, headers }`). A caller can read the service's request id
  or `Retry-After` without wrapping `fetch`. `transport` and `encode`
  failures, which have no response, are unchanged.

- HTTP: uploads. `#[http(put = "…", upload = "file", max_bytes = …, accept = [...])]`
  makes an operation's last argument, a `splinekit::Upload`, its whole request
  body; the other arguments travel in the path and query. The server refuses a
  type outside `accept` (415) or a declared length over `max_bytes` (413) before
  reading the body, and answers 413 when a body goes over while it's read. The
  handler reads the `Upload` once (`into_stream`, `into_bytes`). Both clients
  refuse a file they know is over `max_bytes` before sending it. The Rust client
  sends one from bytes, a file (`Upload::path`) or a stream; the TypeScript
  client from a `Blob`, a `Uint8Array` or `{ data, contentType }`, with
  `{ signal, onUploadProgress }` (progress through `XMLHttpRequest`, or the
  client's `uploadWithProgress`). OpenAPI describes the body as binary under
  each accepted type. Clients without an upload operation are generated as
  before. See [uploads](docs/http-binding.md#uploads).

- Schema: the `serde_json` feature describes `serde_json::Value` as any JSON
  value (one recursive definition, `JsonValue` in TypeScript) and
  `serde_json::Map<String, Value>` as an object of them, keys kept as written.

- HTTP: an operation can set its own request-body limit,
  `#[http(post = "/documents", body = "request", body_limit = 64 * 1024 * 1024)]`
  (an expression of type `usize`; a constant by absolute path). The server reads
  at most that many bytes (413 `body_too_large` past it), the binding exposes it as
  `HttpBinding::body_limit()`, and the OpenAPI description states it. Without it
  the limit stays 2 MiB. `HttpBinding` gains the `body_limit` field.

### Changed

- The Rust client's transport sends `http::Request<RequestBody>` (was
  `http::Request<Bytes>`): `RequestBody::Bytes` for JSON, `RequestBody::Upload`
  for an upload; a layer that re-sends a request uses `RequestBody::try_clone`.
  `ReqwestTransport`'s error type is `BoxError` (was `reqwest::Error`).
  `HttpBinding` gains the `upload` field.

### Fixed

- HTTP clients: the schema traversal limit is 512 steps (was 256). One level
  of a `serde_json::Value` is three steps, so at 256 a value deeper than about
  83 levels was accepted by the server and refused by the client's own walk.
  Now the walk allows as much as serde_json parses (128 levels); JSON parsers'
  own nesting limits still apply to the whole body (the Rust client parses a
  response with serde_json's, so a value wrapped deeper in the response than
  it was sent can still fail there).
- `body_limit = 0` is refused when the contract compiles, not only when it's
  described.

- HTTP: a contract can declare where its RFC 9457 problem types live,
  `#[http(problem_types = "https://example.com/errors")]` on the trait. Its routes
  then send `type` (the base, a slash, the code with hyphens) on every error, and
  the generated Rust and TypeScript clients accept only problem details whose
  `type` matches their `code`, so a gateway's JSON can't pass as the service's
  answer. Descriptions expose it as `problem_types()`; the contracts in one
  application must agree.

### Changed

- HTTP: `server::respond` and `server::respond_call` take the contract's problem
  types (`Option<&str>`), and `server::fault_response(fault, problem_types)`
  renders a fault with them. Problem-details schemas (and OpenAPI) allow an
  optional `type`.

- TypeScript: a string enum's type comes with a constant object of the same
  name, keyed by each value in capitals (`Availability.READY === "ready"`). A
  tagged union's tag values do too, named after the type and the tag
  (`PostErrorCode.FORBIDDEN`).
- Errors are RFC 9457 problem details (`application/problem+json`): a numeric
  `status` and a string `code`, plus the application error's fields or a
  framework fault's optional developer `detail`. HTTP application errors must be
  objects tagged by `code` (`#[serde(tag = "code")]`), may not use the binding's
  fault codes, and may not have fields named like RFC 9457 members; binding
  checks this. The `x-splinekit-error` header and the `{kind, value}` envelope are
  gone, so nothing on the wire names Splinekit and browsers need no extra CORS
  exposed header. Clients recognize a declared `code` at its status; an
  undeclared code is a framework fault. `Fault::message` is now
  `Fault::detail: Option<String>`.
- TypeScript: an HTTP application error carries the status it was answered with
  (`{ kind: "application", status, value }`). Results and call signatures take
  a fourth `ErrorContext` parameter for what a binding adds to an application
  error; the HTTP client's is `<Name>HttpErrorContext`.

### Added

- Directional JSON schemas, recursive/generic registration, and Serde-aware derives.
- Resource-grouped Rust contracts with stable operation identities and positional
  Rust/TypeScript call signatures.
- Axum HTTP routing, request-scoped service factories, reqwest clients, and
  executable TypeScript fetch clients with typed failures.
- PUT/PATCH/DELETE, `Patch<T>` omission semantics, and bodyless 204 responses.
- Compatible/strict response policies and old-contract/new-server conformance.
- `splinekit::api!` application composition, shared schemas/configuration, grouped
  clients, and cross-resource namespace/schema/route checks.
- A multi-crate blog tutorial with matching Rust and TypeScript workflows.
- Pinned toolchains, artifact-freshness checks, cross-language tests, contributor
  guidance, GitHub issue/PR templates, and MIT OR Apache-2.0 licensing.
- Reproducible metadata, TypeScript-export, loopback HTTP, and isolated TypeScript
  client benchmarks with fixture checks in CI and documented timing boundaries.
- Protocol-neutral typed Tower operation services and grouped in-process clients,
  including readiness, shared concurrency/backpressure, and cancellation checks.
- A lightweight `splinekit-http-contract` crate for HTTP descriptions and validation,
  separate from neutral contracts and the Axum/reqwest runtime.
- Neutral definition/service-bundle values and adapter-owned extension traits:
  `.http(policy)`, `.http_with(factory, policy)`, and `.in_process()`. Resource and
  application adapters preserve concrete service/policy bounds and shared state.
- Adapter entry points use `shared(implementation)` for a reusable instance and
  `contract()` for factory-supplied implementations, clarifying their lifetimes.
- An opt-in `splinekit::http::Error` derive with named `StatusCode` constants and
  compile-time status validation. `DeclaredErrors` selects the derived defaults.
- Policy-aware `::http::describe_with(&policy)` descriptions with per-status
  serialized application-error envelopes, headers, and content types. Custom
  policies remain supported and opaque unless they declare their response mapping.
- Neutral source-variant schema identities, preserving associations through Serde
  renames/tagging without adding HTTP fields to the schema or contract model.
- A standalone `splinekit-openapi` exporter producing inspectable, deterministic
  OpenAPI 3.1.2 documents from bound resources/applications. It preserves directional
  schemas, recursive/generic components, positional argument wire mappings, PATCH,
  204, and combined application/framework responses.
- Explicit OpenAPI server URLs, global bearer authentication, directional component
  name overrides, and JSON inspection/editing/rendering helpers.
- Checked-in blog and CRUD OpenAPI documents, freshness commands, independent
  Swagger Parser/Ajv validation, and live response conformance in CI.
- `f32`/`f64` as finite JSON numbers, formatted strings (`Shape::Formatted`: UUID,
  date-time, date, URI, decimal, 64/128-bit integer digits) and JavaScript-safe
  integers (`SAFE_INTEGER_BITS`). OpenAPI describes them with `format`/`pattern`
  and bounds; the generated TypeScript client checks them in arguments and
  responses. `splinekit::wire` descriptions let a type declare these forms through
  `#[splinekit(schema = ...)]`. See the new [wire types](docs/wire-types.md) guide.
- Optional `uuid`, `chrono`, `url` and `rust_decimal` features describe
  `uuid::Uuid`, `DateTime<Utc>`/`DateTime<FixedOffset>`, `NaiveDate`, `url::Url`
  and `rust_decimal::Decimal` by their Serde forms, checked against real
  serialization. Generated TypeScript checks dates by calendar (leap years, leap
  seconds, offsets) rather than `Date.parse`, which differs between engines and
  accepts impossible dates.
- `splinekit::codec::decimal_string` and `splinekit::codec::safe_number` (each
  with an `option` form) for `u64`/`i64`/`u128`/`i128`/`usize`/`isize`. The
  derive recognizes them in `#[serde(with = ...)]` and describes the field as
  integer digits or a JavaScript-safe integer, so one attribute is enough.
  Decimal strings accept only canonical digits; safe numbers refuse values
  JavaScript would round, in both directions. Bare wide integers and other
  codecs without a schema now point to these codecs in their errors.
- `splinekit::Open<E>`, a forward-compatible string enum: values a newer server
  adds arrive as `Open::Unknown(String)` (Rust) or the plain string (TypeScript
  `E | (string & {})`) instead of a protocol failure, and round-trip unchanged.
  New `Shape::Open`; OpenAPI lists the known values alongside any string.
- Idiomatic TypeScript property names: contract, application and HTTP client
  exports use camelCase of the Rust field name (`display_name` → `displayName`,
  `#[serde(rename = "type")] kind` → `kind`) while the wire keeps Serde's names.
  The derive records each field's Rust name (`Field::source_name`); the HTTP
  runtime renames keys in the same pass that validates arguments and decodes
  responses, refusing wire names and unknown properties in arguments. Map keys
  and enum values are never renamed; fields that would share a TypeScript name
  are an export error. `Typescript::export` (types for raw JSON) keeps wire
  names.
- TypeScript methods, resource groups and parameters are camelCase too
  (`no_content` → `noContent()`, `user_id` → `userId`); names that would collide
  are an export error. Operation identities are unchanged.
- Rust clients send through a Tower transport: `Client::with_transport` (and the
  generated clients' `with_transport`) takes any service from `HttpRequest`
  (`http::Request<Bytes>`) to `HttpResponse`, with `ReqwestTransport` as the
  default, so authentication, session refresh, retries and timeouts are layers.
  Works on wasm32 (no `Send` requirement there). `CallError::Transport` now
  carries a boxed error. The HTTP guide shows the same controls for TypeScript
  through the injected `fetch`.
- The HTTP binding splits by side: `http-client` (reqwest; builds for
  `wasm32-unknown-unknown`) and `http-server` (Axum), with `http` meaning both.
  Generated contracts and applications emit the client and router behind the
  matching feature, so a browser build never compiles Axum. `ErrorPolicy` and
  `Fault` move to the shared part of `splinekit-http`; `StatusCode` comes from
  the `http` crate. CI checks the facade and the blog's contracts crate for
  wasm32, and the dependency check keeps the client and server graphs apart.

### Maintenance

- Consolidated runtime and exporter prototypes into the Cargo workspace.
- Promoted Serde inspection/wire probes into maintained tests and removed obsolete
  standalone manifests, lockfiles, and prototype placeholders. Research notes retain
  the original design rationale and link to current code.

### Changed

- The project is now Splinekit: every crate is published under the `splinekit`
  name (`splinekit`, `splinekit-schema`, `splinekit-http`, …) because `spline` is
  taken on crates.io. Code imports `splinekit::`; the HTTP error marker header is
  `x-splinekit-error`, the OpenAPI extension `x-splinekit-error-policy`, and the
  partial-update schema `splinekit.Patch`. Regenerate clients and artifacts.
- Library dependencies use compatible version ranges from the evaluated release
  instead of exact pins (Axum, reqwest, Tower, Serde, serde_json, Syn), so
  applications can share newer compatible releases. `serde_derive_internals`
  stays exactly pinned behind the macro adapter.
- TypeScript exports use short public DTO names and authored parameter names.
  Equivalent directions share one declaration; differing nested wire shapes keep
  `Input`/`Output` distinctions. Collisions require explicit exporter overrides.
- Client signatures reference DTOs directly through readable client/result types;
  generated dispatch wrappers and per-operation type aliases are omitted from
  public exports. Regenerate clients and update older generated-type imports.
- Editor checks now verify signature help, narrowed hovers, and property completion
  against the generated blog client using the TypeScript language service.
- The blog tutorial relies on inferred DTO schema identities, demonstrating clean
  TypeScript names without explicit naming annotations.
- `#[splinekit::contract]` now exposes generated support in the trait's existing Rust
  module and infers the namespace from that module. Optional `module` preserves
  separate companion generation; optional `namespace` pins logical identities.
  The blog tutorial uses normal `users.rs`/`posts.rs` resource modules with no options.
- Generated operation arguments retain documentation on their schema fields while
  consuming parameter doc attributes before lowering to Rust function signatures.
- HTTP entry points and client/export configuration now use explicit `::http`
  modules. `describe()` and `splinekit::api!` compose neutral operations independently
  of HTTP routing; bound descriptions contain a separate HTTP plan map.
- HTTP dispatch invokes the same typed Tower adapters used in process. Configured
  operation services can be attached through `resource::http::operation::router`.
- Neutral TypeScript export retains the JSON unit shape; only HTTP-bound export
  gives 204 operations a `void` result.
- The blog declares default statuses on its public error types and shares them
  between server routing and export tooling through `DeclaredErrors`.
- The blog exporter generates TypeScript and OpenAPI together. Shared structural
  comparison in the neutral schema graph supports both exporters' directional names.
- OpenAPI documents use neutral service-error components and customer-facing prose,
  with internal transport markers and exporter-policy extensions omitted.
