# Performance observations, 2026-12-08: AMD Ryzen 5 5600 6-Core Processor

**Uncalibrated observation** (PERF-0 #1675) on a bound host. Its inventory is in [`hosts/sapphire.md`](../../hosts/sapphire.md). The host is bound (H3 #126) but not calibrated, and the harness reports `calibrated: false`. No result here is a budget pass. Gates that need calibrated A/V loopback capture stay inconclusive.

Harness fingerprint: `AMD Ryzen 5 5600 6-Core Processor|12|Linux 7.3.6-11-omarchy|gcc 16.2.1 20260810`. Repetition rule (docs/performance.md): five runs, at least 1,000 timed operations, 10 s warmup (W), nearest-rank p95/p99/max per run, never pooled.

Contamination rule: a run is contaminated when the load average exceeds 1.5 at its start, or other processes use more than a median 25% or a peak 100% of a core during it. Both are sampled every ~2 s.

## Workload runs

| Run | Workload | Per-run p95 (ms) | Per-run p99 (ms) | Per-run max (ms) | Spread | Load 1-min (start / max) | Other CPU (median / peak) | Contention | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| beta7-sapphire | `core.ass_load.50k_lines` | 70.706 / 69.779 / 77.181 / 70.243 / 70.276 | 75.963 / 72.810 / 91.993 / 72.087 / 73.990 | 78.153 / 73.920 / 92.935 / 78.092 / 84.350 | 10.6% | 1.4 / 2.68 | 12.4% / 348.5% | **contaminated** | inconclusive (uncalibrated observation) |
| beta7-sapphire | `core.edit_session.commit.50k` | 0.014 / 0.014 / 0.018 / 0.014 / 0.014 | 3.091 / 3.092 / 3.092 / 3.092 / 3.090 | 3.093 / 3.132 / 3.136 / 3.116 / 3.104 | 27.0% | 1.4 / 2.68 | 12.4% / 348.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `core.ass_save.50k_lines` | 0.563 / 0.563 / 0.564 / 0.569 / 0.568 | 0.572 / 0.566 / 0.571 / 0.602 / 0.582 | 0.573 / 0.576 / 0.594 / 0.622 / 0.614 | 1.1% | 1.4 / 2.68 | 12.4% / 348.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `core.ass_save.renderer.tlmode.50k_lines` | 48.021 / 47.907 / 47.170 / 46.812 / 48.009 | 49.158 / 50.853 / 49.209 / 47.833 / 52.582 | 50.879 / 52.761 / 49.620 / 49.717 / 75.932 | 2.6% | 1.4 / 2.68 | 12.4% / 348.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `core.frame_lookup.ntsc.x1000` | 0.010 / 0.010 / 0.010 / 0.010 / 0.010 | 0.013 / 0.013 / 0.010 / 0.010 / 0.010 | 0.013 / 0.016 / 0.013 / 0.013 / 0.013 | 0% | 1.4 / 2.68 | 12.4% / 348.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `core.edit_session.commit.50k_fonts` | 3.593 / 3.754 / 3.586 / 3.578 / 3.683 | 3.761 / 3.940 / 5.048 / 3.645 / 3.837 | 3.868 / 4.406 / 5.292 / 3.857 / 3.976 | 4.9% | 1.4 / 2.68 | 12.4% / 348.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `app.editor.keystroke.50k` | 35.790 / 34.425 / 34.661 / 34.776 / 37.467 | 88.809 / 86.560 / 91.156 / 88.881 / 88.600 | 91.070 / 89.754 / 93.877 / 90.441 / 94.805 | 8.8% | 2.3 / 3.24 | 5.9% / 185.2% | **contaminated** | inconclusive (uncalibrated observation) |
| beta7-sapphire | `app.live_edit.keystroke.20k` | 86.611 / 87.961 / 87.454 / 86.361 / 87.349 | 95.531 / 91.272 / 92.291 / 90.925 / 91.513 | 96.715 / 92.776 / 98.430 / 94.957 / 92.868 | 1.9% | 2.3 / 3.24 | 5.9% / 185.2% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.load.en_TEST` | 1.780 | 1.780 | 1.780 | 0% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.load.ko_TEST` | 0.283 | 0.283 | 0.283 | 0% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.load.pl_TEST` | 5.275 | 5.275 | 5.275 | 0% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.load.ta_TEST` | 1.000 | 1.000 | 1.000 | 0% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.start` | 0.191 | 0.191 | 0.191 | 0% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.first_pass_5000` | 93.548 | 93.548 | 93.548 | 0% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.first_pass_waiting_5000` | 68.936 | 68.936 | 68.936 | 0% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.cached_pass_5000` | 65.184 | 65.184 | 65.184 | 0% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `spelling.cached_line` | 0.039 / 0.039 / 0.039 / 0.039 / 0.039 | 0.039 / 0.039 / 0.040 / 0.047 / 0.040 | 0.042 / 0.043 / 0.057 / 0.073 / 0.054 | 0.5% | 2.53 / 2.53 | 14.9% / 49.5% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `subtitles.heavy.video_1080p` | 2.187 / 2.079 / 2.121 / 2.141 / 2.193 | 2.335 / 2.119 / 2.159 / 2.314 / 2.297 | 2.469 / 2.144 / 2.264 / 3.168 / 2.501 | 5.5% | 1.73 / 2.73 | 9.4% / 183.8% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `subtitles.heavy.screen_1080p.video_720p` | 2.710 / 2.587 / 2.250 / 2.237 / 2.217 | 3.024 / 2.942 / 2.354 / 2.278 / 2.276 | 3.162 / 3.036 / 2.365 / 2.295 / 2.328 | 22.2% | 1.73 / 2.73 | 9.4% / 183.8% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `subtitles.heavy.screen_4k.video_1080p` | 9.305 / 8.982 / 9.808 / 8.566 / 8.526 | 10.228 / 9.706 / 10.276 / 8.974 / 9.931 | 11.055 / 10.051 / 10.688 / 9.007 / 13.800 | 15.0% | 1.73 / 2.73 | 9.4% / 183.8% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `ui.grid_paint.50k_lines.1280x720` | 2.133 / 2.122 / 2.120 / 2.155 / 2.140 | 3.068 / 2.237 / 2.134 / 2.211 / 2.238 | 3.998 / 2.628 / 2.150 / 2.439 / 2.269 | 1.6% | 2.16 / 2.39 | 8.9% / 126.7% | **contaminated** | inconclusive (uncalibrated observation) |
| beta7-sapphire | `ui.grid_filter.select_all_toggle.50k_lines` | 1.878 / 2.159 / 1.965 / 1.827 / 1.841 | 1.970 / 2.912 / 2.163 / 1.851 / 1.885 | 2.027 / 4.327 / 2.255 / 1.957 / 2.115 | 18.2% | 2.16 / 2.39 | 8.9% / 126.7% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `ui.grid_filter.run_marks_toggle.50k_lines` | 0.273 / 0.273 / 0.274 / 0.274 / 0.285 | 0.275 / 0.276 / 0.280 / 0.277 / 0.369 | 0.287 / 0.297 / 0.291 / 0.278 / 0.398 | 4.4% | 2.16 / 2.39 | 8.9% / 126.7% | **contaminated** | diagnostic (uncalibrated observation) |
| beta7-sapphire | `ui.grid_model.commit_one_line.50k` | 24.868 / 24.356 / 28.461 / 26.607 / 26.043 | 26.198 / 26.328 / 34.768 / 27.734 / 27.516 | 26.845 / 26.828 / 41.106 / 28.445 / 28.610 | 16.9% | 2.16 / 2.39 | 8.9% / 126.7% | **contaminated** | diagnostic (uncalibrated observation) |

- beta7-sapphire `core.ass_load.50k_lines`: contaminated by other processes peaked at 348% CPU (limit 100%). Busiest others: opencode 121%, claude 78%, t3 73%, node-MainThread 46%, Discord 40%.
- beta7-sapphire `core.edit_session.commit.50k`: contaminated by other processes peaked at 348% CPU (limit 100%). Busiest others: opencode 121%, claude 78%, t3 73%, node-MainThread 46%, Discord 40%.
- beta7-sapphire `core.ass_save.50k_lines`: contaminated by other processes peaked at 348% CPU (limit 100%). Busiest others: opencode 121%, claude 78%, t3 73%, node-MainThread 46%, Discord 40%.
- beta7-sapphire `core.ass_save.renderer.tlmode.50k_lines`: contaminated by other processes peaked at 348% CPU (limit 100%). Busiest others: opencode 121%, claude 78%, t3 73%, node-MainThread 46%, Discord 40%.
- beta7-sapphire `core.frame_lookup.ntsc.x1000`: contaminated by other processes peaked at 348% CPU (limit 100%). Busiest others: opencode 121%, claude 78%, t3 73%, node-MainThread 46%, Discord 40%.
- beta7-sapphire `core.edit_session.commit.50k_fonts`: contaminated by other processes peaked at 348% CPU (limit 100%). Busiest others: opencode 121%, claude 78%, t3 73%, node-MainThread 46%, Discord 40%.
- beta7-sapphire `app.editor.keystroke.50k`: contaminated by load average 2.3 at start (limit 1.5); other processes peaked at 185% CPU (limit 100%). Busiest others: opencode 150%, t3 82%, t3code 68%, node-MainThread 44%, python 33%.
- beta7-sapphire `app.live_edit.keystroke.20k`: contaminated by load average 2.3 at start (limit 1.5); other processes peaked at 185% CPU (limit 100%). Busiest others: opencode 150%, t3 82%, t3code 68%, node-MainThread 44%, python 33%.
- beta7-sapphire `spelling.load.en_TEST`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `spelling.load.ko_TEST`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `spelling.load.pl_TEST`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `spelling.load.ta_TEST`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `spelling.start`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `spelling.first_pass_5000`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `spelling.first_pass_waiting_5000`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `spelling.cached_pass_5000`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `spelling.cached_line`: contaminated by load average 2.53 at start (limit 1.5). Busiest others: t3 41%, codex 15%, t3code 9%, claude 5%.
- beta7-sapphire `subtitles.heavy.video_1080p`: contaminated by load average 1.73 at start (limit 1.5); other processes peaked at 184% CPU (limit 100%). Busiest others: opencode 164%, node-MainThread 47%, t3 35%, python 34%, bun 28%.
- beta7-sapphire `subtitles.heavy.screen_1080p.video_720p`: contaminated by load average 1.73 at start (limit 1.5); other processes peaked at 184% CPU (limit 100%). Busiest others: opencode 164%, node-MainThread 47%, t3 35%, python 34%, bun 28%.
- beta7-sapphire `subtitles.heavy.screen_4k.video_1080p`: contaminated by load average 1.73 at start (limit 1.5); other processes peaked at 184% CPU (limit 100%). Busiest others: opencode 164%, node-MainThread 47%, t3 35%, python 34%, bun 28%.
- beta7-sapphire `ui.grid_paint.50k_lines.1280x720`: contaminated by load average 2.16 at start (limit 1.5); other processes peaked at 127% CPU (limit 100%). Busiest others: t3 90%, claude 76%, t3code 73%, btrfs-transaction 18%, kworker/u48:29-btrfs-endio-write 10%.
- beta7-sapphire `ui.grid_filter.select_all_toggle.50k_lines`: contaminated by load average 2.16 at start (limit 1.5); other processes peaked at 127% CPU (limit 100%). Busiest others: t3 90%, claude 76%, t3code 73%, btrfs-transaction 18%, kworker/u48:29-btrfs-endio-write 10%.
- beta7-sapphire `ui.grid_filter.run_marks_toggle.50k_lines`: contaminated by load average 2.16 at start (limit 1.5); other processes peaked at 127% CPU (limit 100%). Busiest others: t3 90%, claude 76%, t3code 73%, btrfs-transaction 18%, kworker/u48:29-btrfs-endio-write 10%.
- beta7-sapphire `ui.grid_model.commit_one_line.50k`: contaminated by load average 2.16 at start (limit 1.5); other processes peaked at 127% CPU (limit 100%). Busiest others: t3 90%, claude 76%, t3code 73%, btrfs-transaction 18%, kworker/u48:29-btrfs-endio-write 10%.

## Sampled workloads

Each workload takes 20 samples (contract C/W rule; a check that only counts failures may take fewer) and reports nearest-rank p50 / p95 / max over them. `fresh` starts the app once per sample; `in-process` repeats the action inside one running app (W). Memory is read inside the app at the event named.

| Run | Workload | Process | Span | p50 / p95 / max (ms) | Samples | Failed | Peak RSS p50 (MiB) | PSS / private p50 (MiB) | Contention | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| beta7-sapphire | `app.startup.warm` | fresh | spawn → first_frame | 786.2 / 848.8 / 886.9 | 20 | 0 | 240.2 | 219.4 | **contaminated** | inconclusive |
|  |  |  | process_start → first_frame | 765.4 / 828.0 / 866.0 | 20 |  |  |  |  |  |
|  |  |  | qguiapp_ready → window_complete | 716.5 / 769.7 / 817.5 | 20 |  |  |  |  |  |
|  |  |  | window_complete → first_frame | 44.1 / 49.0 / 56.9 | 20 |  |  |  |  |  |
| beta7-sapphire | `app.startup.new_user_folder` | fresh | spawn → first_frame | 835.4 / 1137.8 / 1196.0 | 20 | 0 | 240.5 | 219.7 | **contaminated** | diagnostic |
|  |  |  | process_start → first_frame | 814.9 / 1113.5 / 1175.3 | 20 |  |  |  |  |  |
|  |  |  | qguiapp_ready → window_complete | 769.4 / 1068.6 / 1130.5 | 20 |  |  |  |  |  |
|  |  |  | window_complete → first_frame | 43.9 / 47.3 / 48.3 | 20 |  |  |  |  |  |
| beta7-sapphire | `app.quit.unreachable_runtime` | fresh | spawn → first_frame | 877.8 / 1080.0 / 1080.0 | 3 | 0 | — | — | **contaminated** | diagnostic |
| beta7-sapphire | `app.open.1k` | in-process | openFile → grid_painted | 77.0 / 172.0 / 1348.4 | 20 | 0 | — | — | **contaminated** | diagnostic |
|  |  |  | openFile → grid_frame_swapped | 78.3 / 174.6 / 1350.1 | 20 |  |  |  |  |  |
| beta7-sapphire | `app.open.10k` | in-process | openFile → grid_painted | 186.2 / 212.9 / 218.3 | 20 | 0 | — | — | **contaminated** | diagnostic |
|  |  |  | openFile → grid_frame_swapped | 187.4 / 214.1 / 219.7 | 20 |  |  |  |  |  |
| beta7-sapphire | `app.open.50k` | in-process | openFile → grid_painted | 454.4 / 571.9 / 576.7 | 20 | 0 | — | — | **contaminated** | inconclusive |
|  |  |  | openFile → grid_frame_swapped | 455.7 / 573.1 / 578.0 | 20 |  |  |  |  |  |
| beta7-sapphire | `app.open.200k` | in-process | openFile → grid_painted | 1286.9 / 1789.2 / 2218.4 | 20 | 0 | — | — | **contaminated** | diagnostic |
|  |  |  | openFile → grid_frame_swapped | 1288.2 / 1790.7 / 2219.8 | 20 |  |  |  |  |  |

- `app.startup.warm` (beta7-sapphire): p95 849 ms against Empty startup → input-ready workspace, W 1500 ms: within; measures spawn → first presented frame of the main window, 20 fresh processes (frameSwapped, not a native presentation trace; the first frame is not proven input-ready).
- `app.open.50k` (beta7-sapphire): p95 573 ms against G open → parsed, selectable visible grid, W 2000 ms: within; measures openFile → the Grid painted the new Document and that frame was swapped, 20 samples inside one running app (no native presentation trace).

## One-shot readings

- `core.edit_session.history.50k` (beta7-sapphire, contaminated): heapMiBAfter100Commits 6.8, heapMiBAfter20Commits 4.6, residentMiBAfter100Commits 0.1, residentMiBAfter20Commits 0.1.
- `core.edit_session.history.50k_fonts` (beta7-sapphire, contaminated): heapMiBAfter20Commits 16.6, residentMiBAfter20Commits 0.4.
- `app.memory_cycle.G_V` (beta7-sapphire, contaminated): cycles 30, finalGrowthMiB 0.7, fittedMiBPerCycleLast10 0.0, privateMiBAfterPriming 952.4, privateMiBFinal 953.1.

## Budget rows

| Row | Release bound | Coverage | Verdict | Detail |
| --- | --- | --- | --- | --- |
| Empty startup → input-ready workspace, C / W | 4 s / 1.5 s | partial | **inconclusive** | app.startup.warm (W: spawn → first presented frame, 20 fresh processes; C needs the page cache dropped, not measured); based on beta7-sapphire (contaminated) |
| G open → parsed, selectable visible grid, C / W | 4 s / 2 s | partial | **inconclusive** | app.open.50k (W, inside one running app: openFile → Grid painted → frame swapped; C not measured); based on beta7-sapphire (contaminated) |
| G scroll, W: presented-frame interval p95 / p99 | 20 / 34 ms | partial | **inconclusive** | ui.grid_paint.50k_lines.1280x720 (CPU paint only); based on beta7-sapphire (contaminated) |
| G select/reveal; E keystroke/composition update → visible, W | 50 ms | partial | **inconclusive** | app.editor.keystroke.50k (keystroke on G only; E fixture with 10,000-character lines and IME not packaged); based on beta7-sapphire (contaminated) |
| V exact indexed step, W | 100 ms | missing | **inconclusive** | no seek/frame-delivery workload; V fixture not packaged |
| V seeded random seek → correct frame, W / M | 500 / 1,500 ms | missing | **inconclusive** | no seek workload; V fixture not packaged |
| A waveform zoom → complete viewport, W / M | 50 / 250 ms | missing | **inconclusive** | no workload; A fixture not packaged |
| A spectrum zoom → complete viewport, W / M | 100 / 500 ms | missing | **inconclusive** | no workload (spectrum not built yet) |
| A/V offset p95 / max; drift (three 30-minute wired runs) | 40 / 80 ms; 20 ms | needs-calibration | **inconclusive** | needs calibrated audio-loopback/video capture (≤5 ms uncertainty); callback clocks cannot pass |
| G+V+A active peak CPU / attributable GPU memory | 1.5 GiB / 256 MiB | missing | **inconclusive** | no workload; no GPU allocation tracking |
| Memory growth over 30 open/edit/zoom/close cycles (final idle; fitted slope) | ≤32 MiB CPU / 16 MiB GPU; ≤0.5 / 0.25 MiB per cycle | partial | **inconclusive** | app.memory_cycle.G_V (the application's PSS only: no helpers, no zoom, no GPU memory); growth 0.7 MiB, slope 0.03 MiB per cycle: within the bound; based on beta7-sapphire (contaminated) |

- `core.ass_load.50k_lines` (beta7-sapphire): worst run p95 77.181 ms, p99 91.993 ms against G open → parsed, selectable visible grid, W p95 2000 ms / p99 4000 ms: component within the bound; measures only in-process parse of a generated 50,000-Line ASS script (no process start, file read, model, grid or presentation); uncalibrated host; contaminated by other CPU work.
- `app.editor.keystroke.50k` (beta7-sapphire): worst run p95 37.467 ms, p99 91.156 ms against G select/reveal; E keystroke/composition update → visible, W p95 50 ms / p99 100 ms: component within the bound; measures only one key into the edit box of the generated 50,000-Line script → the queued refresh → the next swapped frame, inside one running app (the G script, not the E fixture; no IME; frameSwapped, not a native presentation trace); uncalibrated host; contaminated by other CPU work.
- `ui.grid_paint.50k_lines.1280x720` (beta7-sapphire): worst run p95 2.155 ms, p99 3.068 ms against G scroll, W: presented-frame interval p95 20 ms / p99 34 ms: component within the bound; measures only CPU paint of one 1280×720 Grid frame into a QImage at scattered scroll positions over 50,000 Lines (offscreen; no scene graph, GPU or presented frames); uncalibrated host; contaminated by other CPU work.

## Workloads that do not exist yet

- **seek**: V exact indexed step and seeded random seek (W/M).
- **frame delivery**: presented-frame timing for indexed and general playback; native presentation traces.
- **overlay rendering**: libass overlay render/composite timing per frame (part of seek/step/scroll endpoints).
- **audio latency**: A/V offset and drift; needs calibrated loopback capture.
- **helper resource growth**: the media and Lua helpers' PSS over the 30 cycles (app.memory_cycle.G_V reads only the application).
