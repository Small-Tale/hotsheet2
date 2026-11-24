# HS2 architecture explorer sample

This is a narrow Structurizr pilot for HS2-MW7T1C. It models web ticket search
and local Git-backed ticket creation from the web client or CLI, across the web,
server, shared Rust code, index, and store. `workspace.dsl` is the current
authored model. `proposal.dsl` extends it with an explicitly **hypothetical**
search cache to demonstrate a semantic architecture diff. The proposal is not
implemented or approved.

The runtime and dynamic views use C4 containers. `SearchCode` and `CreateCode` use Structurizr
custom elements because shared Rust crates and source modules are not independently
running C4 containers. Click a code element in the viewer for its source link.
The model is illustrative and scoped to local Git ticket data; it does not claim
to cover external providers, auth, watcher events, or the whole application.

## Watch the real search flow

Open the [side-by-side playback](real-playback.html). Its left pane shows actual
Hot Sheet browser frames at five checkpoints; the right pane shows observed
client DOM state, the HTTP request and response, and the real isolated Rust
server's boundary state. The [Domotion animation](real-sequence.svg) plays the
same checkpoints, and the [browser video](real-capture/actual-client.webm)
shows the uninterrupted UI interaction.

The capture uses a synthetic 12-ticket Git store. The project-picker shell is
stubbed so the browser can open that disposable checkout; ticket reads go to
the real server. The test holds the first search response briefly after the
server answers to make the before/after state visible. The server code path
shown in the playback is inferred from source rather than traced internally.
Search itself is read-only, so no persistent server state changes. The
[capture data](real-capture/capture.json) records the actual query parameters,
status, result identity, and sampled DOM state.

Regenerate the capture from the repository root after building the isolated
fixture binaries, then render the side-by-side animation from `clients/web`:

```sh
cargo build -p hotsheet-cli -p hotsheet-server --bins --features hotsheet-aitools/test-permission-vault
cd clients/web
zsh -ic 'HOTSHEET_ARCHITECTURE_CAPTURE=1 npx playwright test tests/architecture-capture.spec.ts --workers=1'
zsh -ic 'npx --no-install domotion animate ../../spikes/architecture-explorer/real-sequence.json -o ../../spikes/architecture-explorer/real-sequence.svg'
```

## Explore the architecture model

The branch includes [runtime](generated/baseline/images/Runtime.png),
[search path](generated/baseline/images/SearchCode.png), and
[creation path](generated/baseline/images/CreateCode.png) previews. The
**SearchConcepts** view in Structurizr goes further into the client's state and
request pipeline.
Generate the interactive viewer from the DSL with the commands below. Press
**Space** to switch views; use the mouse wheel to zoom. The static viewer does not include the DSL's
documentation and decision pages.

Use Structurizr local with Java 21 or later. Download the official WAR from
<https://download.structurizr.com/structurizr.war>, then from this directory run:

```sh
java -jar /path/to/structurizr.war local .
```

Open <http://localhost:8080>. Switch among **Context**, **Runtime**,
**WebSearch**, **CliCreate**, **SearchConcepts**, **SearchCode**, and **CreateCode**. The local viewer provides zoom,
element details, source links, and navigation among views. To explore the
current and hypothetical models as separate interactive static sites, run:

```sh
java -jar /path/to/structurizr.war export -workspace workspace.dsl -format static -output generated/baseline/site
java -jar /path/to/structurizr.war export -workspace proposal.dsl -format static -output /tmp/hs2-architecture-proposal
```

Open `generated/baseline/site/index.html` and
`/tmp/hs2-architecture-proposal/index.html`. Static exports are generated
locally rather than committed with Structurizr's bundled JavaScript assets.

The earlier [concept-only sketch](search-walkthrough.html) remains in the spike
as a comparison; the recorded playback above is the review artifact for the
client and server interaction. Structurizr accepts absolute URLs for element
links, so portable local walkthroughs open separately from model nodes.

The checked-in DSL can be validated without the viewer:

```sh
java -jar /path/to/structurizr.war validate -workspace workspace.dsl
java -jar /path/to/structurizr.war inspect -workspace workspace.dsl
```

## Compare

Structurizr stores a model, not a native semantic Git diff. Export two revisions
to JSON, then compare stable DSL identifiers and relationships:

```sh
mkdir -p /tmp/hs2-architecture-before /tmp/hs2-architecture-after
java -jar /path/to/structurizr.war export -workspace workspace.dsl -format json -output /tmp/hs2-architecture-before
java -jar /path/to/structurizr.war export -workspace proposal.dsl -format json -output /tmp/hs2-architecture-after
zsh -ic 'node diff.mjs /tmp/hs2-architecture-before/workspace.json /tmp/hs2-architecture-after/proposal.json'
```

For historical comparison, export `workspace.dsl` from two Git revisions and
run the same diff. The script deliberately ignores Structurizr's generated
numeric IDs and implied context relationships. It is only a pilot: before using
it as a product feature, compare changes to descriptions, technology, tags, and
views too, and pin the Structurizr version used for both exports.

## What to judge

- Can the runtime and dynamic views explain the selected flows quickly?
- Do `SearchCode` and `CreateCode` help locate evidence, or are they too granular?
- Are the custom elements a useful bridge to Rust and TypeScript code?
- Does the semantic diff answer more than a Git text diff?
- What needs automation to prevent the authored model drifting from source?

Archify offers an attractive interactive explanation format and source-backed
repository diagrams. This sample tests the more formal, reviewable model and
stable-element comparison that HS2-MW7T1C asks about. Archify could still be a
presentation layer later; this pilot does not evaluate or depend on it.
