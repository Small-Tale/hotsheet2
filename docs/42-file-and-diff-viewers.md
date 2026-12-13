# 42. File and diff viewers

**Status:** Design only (HS2-Z6QFSK). The generic viewer interface, adapters
and client chooser described here are planned.

Hot Sheet currently launches the configured Git difftool for validated ticket
and repository review actions. The
[CLI and server contract](04-core-server-cli.md#44-the-cli-hotsheet-cli) already
resolves the registered checkout, derives review targets from current Git
metadata and preserves the boundaries between a ticket's separate commit runs.
The new interface uses those contracts for Git review and adds a common way
to open files or choose other installed tools.

## Operations

Define a top-level viewer plugin capability independent of AI tools. A client
lists available viewers and their capabilities for the current host and
checkout, then asks the host to launch one supported operation.

| Operation             | Validated input                                                            |
| --------------------- | -------------------------------------------------------------------------- |
| Open file             | Checkout-relative file, optionally a one-based line and column             |
| Compare files         | Two checkout-relative files                                                |
| Review working tree   | Unstaged changes in the chosen checkout                                    |
| Review index          | Staged changes in the chosen checkout                                      |
| Compare Git revisions | Two resolved revision endpoints in one repository                          |
| Restrict to paths     | Nonempty selected paths within the requested comparison, where supported   |
| Compare directories   | Two validated directories, or a revision comparison with directory support |

Open-at-location, path restriction and directory comparison are advertised
separately where relevant. A column requires line support as well. A capability
absent from the selected adapter is unsupported. Do not silently drop a location
or a path restriction or widen an operation to another checkout. Return
unsupported and let the caller offer a supported alternative explicitly.

A ticket review first uses the existing ticket discovery and review plan.
Preserve separate runs, rename-aware paths and staged versus unstaged scope.
An adapter receives the resolved operation for each run. Choosing a different
viewer cannot include another ticket's intervening commits.

## Discovery and selection

Reuse the [shared plugin manifest](38-plugin-protocol.md#383-package-layout-and-manifest)
and [capability negotiation](38-plugin-protocol.md#384-contract). A viewer
manifest declares a stable ID, display name, supported platforms, operation
features and a known launch recipe or a versioned behavioral adapter. A simple
adapter selects a built-in typed recipe. A behavioral adapter can negotiate
features and prepare a typed launch request for more capable tools. In both
cases the host owns checkout validation, tool selection and launch. The
client sends a viewer ID and an operation, without specifying a command,
argument template, environment, or working directory.

Discovery uses the host's supported platform adapters and explicitly configured
programs. A discovered tool can be unavailable or awaiting approval. Neither
discovery nor a manifest's capability declaration grants launch authority.
Select a compatible viewer from the explicit request or from a saved
machine-local default for the operation. When multiple candidates remain,
offer a chooser in the client or list the candidates in the CLI. If a saved
viewer is missing or can't handle the operation, report that state and let
the caller select another. Do not save an automatic replacement or copy a
machine's program paths and defaults into shared project settings.

## Launch authority

Apply the existing [host-local launch rules](08-distributed-and-remote.md#822-host-approved-browser-sessions-hs2-7dbjms)
at the act of launch. A remote browser or mobile client can inspect applicable
review metadata under its existing permission but cannot open a program on
the server. A tool ID, Git ref, or stored client settings grant no authority.

Resolve the canonical registered checkout on the host. Resolve selected paths
against that root, including rename mapping for historical selections. Operating
system path aliases, symlinks, and Windows reparse points may not take a target
outside its checkout. Resolve refs in that checkout to immutable Git objects
and verify their membership in the requested review. Revalidate path and
revision intent before launch, and report a changed or missing target without
switching to a different file or ref. Derive the process working directory
from the validated checkout. The client cannot provide an arbitrary directory.

Follow the [plugin approval and digest rules](38-plugin-protocol.md#387-trust-consent-and-secrets)
for code-bearing adapters. Pin the selected local executable or reviewed
launch recipe and recheck when it changes. Build an argument array from
typed data. Do not pass client or ticket text through a shell, or expose
arbitrary process arguments through the protocol. A behavioral adapter cannot
grant itself a new program or working directory. Credentials and ticket
contents are outside the launch arguments and diagnostic output.

External viewers run with the machine user's privileges. A trusted viewer may
allow editing live files. When a capability promises snapshot comparison,
materialize separate inputs without links back to working files and
pass the adapter only the reviewed copies for that operation. Advertise
snapshot operations only when the host can retain the temporary inputs for
the viewer and reclaim them using its reported lifetime. The approved plugin
model relies on user trust.

Use the shared process journal for lifecycle evidence. Distinguish invalid or
stale target, unsupported capability, missing or untrusted viewer, and spawn
failure. A detached viewer can acknowledge a successful launch without
providing a review result. Expose cancellation only when the supervisor still
owns the operation or child. On an uncertain launch outcome, report the
uncertainty and avoid automatic replay.

## Git compatibility and platform coverage

The baseline Git adapter delegates to the user's configured difftool, with
current per-file and selected-range behavior preserved. Keep resolving and
passing the selected tool explicitly. A missing configuration must not
cause an implicit platform-default launch. A separately selected GUI mode
can honor the configured GUI tool once the adapter supports it. A custom
difftool command is executable user configuration and belongs in the
reviewed Git adapter, never in a generic viewer request. Directory diff is a
distinct capability. It can materialize working files differently from
per-file review, so it requires its own conformance coverage.
[Git difftool reference](https://git-scm.com/docs/git-difftool)

macOS, Linux and Windows share the same operation contract. Keep platform
discovery, launch, file-name representation and availability checks in the
host/adapter layer. Verify macOS bundle and command-line discovery, Linux
desktop and command-line launch, and Windows executable discovery and argument
handling before advertising each adapter. Across all three, test spaces and
Unicode in paths, rejected out-of-checkout targets, tool replacement, missing
GUI dependencies and capabilities that are absent on one platform.

HS2-53X794 owns the host, CLI/server parity and new capability conformance.
HS2-6E2GEY owns the Git adapter and platform-specific viewers. HS2-T8ZFV8 owns
client actions and the chooser. Review notes and proof artifacts are tracked
separately by HS2-GCZR4Z and have their own workflow.
