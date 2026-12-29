# Legacy cases

The inputs the legacy probes and drivers ran, kept because the tests replay the same cases against the observations in [`legacy-observations`](../legacy-observations):

- [`inputs/`](inputs): the case files (`*-cases.txt`) and the documents the capture plan opened.
- [`automation/capture-probe.lua`](automation/capture-probe.lua): the Lua probe; the automation tests run it in HikariSub's host.
- [`automation/document-scripts/`](automation/document-scripts): the S4 Document scripts.

The probes, drivers and the legacy capture workflow were removed in LC1 ([#459](https://github.com/altqx/hikari/issues/459)). To rerun a capture, use [`tools/legacy-capture`](https://github.com/altqx/hikari/tree/350c1152a3560230913ce89d163ebd52766cc5ce/tools/legacy-capture) at 350c1152a, which also holds the capture plan (`plan.json`). The `tools/legacy-capture/inputs` its commands name are the files in [`inputs/`](inputs).
