# Scope of this sample

This model follows only two paths: listing or searching tickets from the web
client, and creating a local Git-backed ticket from either the web client or CLI.
The source-module views are deliberately more detailed than the C4 runtime view.
The search concepts view and companion interaction walkthrough connect the user
control, Kerf state, request, response, and rendered results. Their UI and data
examples are synthetic rather than a captured production session.
External providers, auth, WebSocket updates, terminal sessions, and the rest of
Hot Sheet 2 are outside this sample.

The model was reviewed against `docs/01-architecture.md`,
`docs/04-core-server-cli.md`, and the source files linked from the feature-code
elements. It is an authored example, not an automatically extracted graph.
