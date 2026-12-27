# Ticket-source plugin kit

A ticket-source plugin is an executable with a code-bearing `manifest.toml`.
The host launches the approved executable, negotiates a protocol version and
transport, and configures a source connection. Rust plugins can register typed
handlers with `TicketSource`. Plugins in any language can use the same
[protobuf contract](../hotsheet-plugin-protocol/proto/hotsheet/plugin/v1/ticket_source.proto)
and [protocol guide](../../docs/38-plugin-protocol.md).

## Build and verify the sample

Build the in-memory sample from the Hot Sheet repository. Copy its manifest and
binary into a package directory. On Windows, copy the binary with the
`.exe` suffix.

```sh
cargo build -p hotsheet-ticket-source-sdk --bin hs-example-ticket-source
mkdir ticket-source-sample
cp crates/hotsheet-ticket-source-sdk/example/manifest.toml ticket-source-sample/
cp target/debug/hs-example-ticket-source ticket-source-sample/
hotsheet-cli plugin install ./ticket-source-sample
hotsheet-cli plugin verify example-ticket-source
```

Install displays the package's executable, capabilities, declared settings and
digest before requesting consent. For unattended installs of a reviewed
artifact, `--yes` records that consent. Package contents are copied into the machine
plugin directory. Changes to an installed artifact need a new explicit trust
decision. The plugin runs with the user's privileges, so inspect the executable
and package before approval.

The sample has one in-memory ticket, `SAMPLE-1`, and declares no settings or secrets.
Its ordinary locator is `memory://sample`. After registering a disposable
checkout, try the complete headless lifecycle (HS2-WTHN4K).

```sh
hotsheet-cli provider-attach-plugin example-ticket-source memory://sample --checkout <checkout>
hotsheet-cli provider-enable <connection-id>
hotsheet-cli provider-get <connection-id> SAMPLE-1 --checkout <checkout>
hotsheet-cli provider-disable <connection-id>
hotsheet-cli provider-remove <connection-id>
hotsheet-cli plugin remove example-ticket-source
```

The sample supports unfiltered queries ordered by ID, creation time, or update
time on both transports. Its checkout keyset and counts return the one synthetic
ticket.

## Implement the source

1. Give the package a stable lowercase ID, a version, a supported protocol
   range, the `ticket_source` capability and an executable path relative to
   the package. Declare typed settings and secrets in the manifest. Use
   executable targets for platform-specific filenames.
2. Register the generated `CONFIGURE`, `DESCRIBE`, `PARSE_NATIVE_ID`, `QUERY`
   and `GET` methods. Register a write, paging or streaming method when
   implemented, and advertise only supported features and query fields in
   `Describe`. An unregistered method returns `unsupported`.
3. Keep configuration scoped to the supplied connection ID. Repeat
   `Configure` safely after launch or restart, and check the connection ID
   on every request. Return provider-native IDs with that same scope. The
   host qualifies them and owns project-local overlays.
4. Return structured error codes such as `invalid_argument`, `not_found`,
   `conflict`, `authentication` and `rate_limited`. Decode failures from the
   SDK omit payload contents. Credentials are delivered through typed
   configuration and auth messages. Keep them in memory and out of logs,
   error text, argv, environment variables and package data.
5. For a change feed, send typed events with opaque, resumable cursors and
   honor cancellation. Accept the last applied cursor when a caller opens a
   new stream. A successful stream ends with an empty reply. Keep protocol
   traffic on stdout and diagnostics on stderr.

`TicketSource::serve` runs the existing stdio loop. It starts with a JSON
`$/hello` exchange and then uses the negotiated newline-delimited JSON-RPC or
framed protobuf transport. JSON support is required. Protobuf is optional.
Use the negotiated protocol version and generated descriptors for the matching
contract. The protocol guide describes additive fields under v1 and negotiation
when a future version changes compatibility. Requests can run concurrently.

## Provide a verification fixture

`plugin verify` opens the reserved `hotsheet-verify` connection to
`hotsheet://verification`, with empty settings and credentials. Serve
synthetic data locally for this locator. Return one to eight tickets using the
requested limit. `ParseNativeId` and `Get` must agree with the query on each
ticket's scope and native ID. If the fixture describes `watch`, the first
stream must yield one to 32 scoped events and finish. Resuming from its last
cursor must finish with no additional events.

Verification performs read-only calls, in addition to transporting the
synthetic configuration. A negotiated protobuf transport must pass the same
checks as JSON. Run the sample tests for end-to-end configuration, scope,
unsupported methods and cursor replay.

## Notifier sample

`hs-example-notifier` is a third-party `notifier` package sample (HS2-V9TA0W). It
serves one notifier, `example-log`, which appends each delivered message as a JSON line
to `deliveries.jsonl` in its plugin data directory. It records whether a token was set,
never the token itself. Its `fail` and `redaction_probe` settings only demonstrate typed
failures and the host's log redaction.

```sh
cargo build -p hotsheet-ticket-source-sdk --bin hs-example-notifier
mkdir notifier-sample
cp crates/hotsheet-ticket-source-sdk/example/notifier/manifest.toml notifier-sample/
cp target/debug/hs-example-notifier notifier-sample/
hotsheet-cli plugin install ./notifier-sample
hotsheet-cli plugin verify example-notifier
hotsheet-cli notify channel add log --notifier example-log
hotsheet-cli notify channel test log
```

The notifier contract, the mapping from the legacy one-shot envelope, the JSON-only
transport and the consent rules are in
[docs/32 §32.6.2](../../docs/32-notifier-plugins.md).

## Claim-backend sample

`hs-example-claim-backend` is a third-party `claim_backend` package that is the
backend itself (HS2-SC7B2V). It keeps claims in one locked JSON file per backend
configuration in its plugin data directory. The file lock keeps acquire atomic across
every Hot Sheet process that runs a copy. The sample owns the fencing counter and the
clock. It sees only renewal-token digests and stores nothing from a request's settings.
It answers `claim_backend.Describe` with `exclusive_with_fencing` and wait mechanism
`none`. Its `redaction_probe` setting only demonstrates the host's log redaction.

```sh
cargo build -p hotsheet-ticket-source-sdk --bin hs-example-claim-backend
mkdir claim-backend-sample
cp crates/hotsheet-ticket-source-sdk/example/claim-backend/manifest.toml claim-backend-sample/
cp target/debug/hs-example-claim-backend claim-backend-sample/
hotsheet-cli plugin install ./claim-backend-sample
hotsheet-cli plugin verify example-claim-backend
hotsheet-cli resource backend add files --kind external --setting package=example-claim-backend
hotsheet-cli resource namespace bind vms --backend files
hotsheet-cli resource acquire vms/one --duration 60s
```

Every request carries a configuration context. Refuse a request without one with
`invalid_argument`, and answer refused operations with a typed `failure` that uses the
codes in [docs/36 §36.16](../../docs/36-resource-claims.md). The selection, consent and
host rules are in [docs/38 §38.10.1](../../docs/38-plugin-protocol.md).
