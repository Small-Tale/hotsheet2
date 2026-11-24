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

## Explore

The branch includes [runtime](generated/baseline/images/Runtime.png),
[search path](generated/baseline/images/SearchCode.png), and
[creation path](generated/baseline/images/CreateCode.png) previews. The
**SearchConcepts** view in Structurizr goes further into the client's state and
request pipeline.
For a deeper view, open the [interactive web search walkthrough](search-walkthrough.html)
or its [Domotion animated SVG](search-sequence.svg). The walkthrough shows the
Search tickets control, typed query, client state, example HTTP request and
response, server work, and result rendering. Its UI and ticket rows are
schematic synthetic examples, not a capture of the running application.
The walkthrough links relevant source and documentation at each step. Structurizr
accepts absolute URLs for element links, so the local walkthrough is opened
separately instead of attached to a model element.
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

To regenerate the animated SVG with the project's Domotion dependency, run
this from `clients/web` using the configured login shell:

```sh
zsh -ic 'npx --no-install domotion animate ../../spikes/architecture-explorer/search-sequence.json -o ../../spikes/architecture-explorer/search-sequence.svg'
```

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
node diff.mjs /tmp/hs2-architecture-before/workspace.json /tmp/hs2-architecture-after/proposal.json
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
