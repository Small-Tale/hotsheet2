---
name: hotsheet-ci-bisect
description: Replay one attributed red batch CI test across the batch's shipping commits and record the result when asked to investigate that case.
allowed-tools: Read, Grep, Glob, Edit, Write, Bash
---
<!-- hotsheet-skill-version: 1 -->

Use this skill for a specific attributed test failure that still needs a cause.
Read the existing attribution follow-up and confirm the CI run, test identity,
and saved version-1 batch manifest. Verify that the local repository has the
manifest's shipping commits. A build failure or failed CI setup step needs its
own diagnosis because it has no test case to replay.

Run the headless command from the project's tooling checkout. Pass the test
identity reported by attribution and the runner's working directory when it is
a package. Forward the original Playwright engine for a browser failure.

```sh
node scripts/ci-bisect.mjs --project <checkout> --manifest <batch.json> \
  --check '<attributed test identity>'
```

For a project with separately installed tooling, call the same script from its
tooling checkout and keep `--project` pointed at the repository under review.
Use the project's normal local test toolchain and platform policy. If the script
or runner inputs are unavailable, report the missing prerequisite and keep the
attribution provisional.

When authorized to record the result, include `--follow-up <slug>`,
`--store <ticket-store>`, and `--run-id <CI-run>` on that invocation. The command
limits itself to the local scratch checkout and edits the matching attribution
follow-up once for the same finding. Keep shipping and integration scheduling
under their existing workflows.

Report the matched case, its observed passing predecessor, the failing commit,
and the owning ticket. An inconclusive replay leaves the original
ranking provisional. See `docs/33-ci-failure-attribution.md` for supported case
identities and the assumption about a stable transition across the batch.
