# Spike: spell checking with `spellbook` (#1885)

Phase 0 check for Q1149: can `spellbook` (MPL-2.0) replace Hunspell across every dictionary HikariSub ships (`en_US`, `pl`, `th_TH`, `ko_KR`, `ta_IN`) and user/plugin dictionaries, or should Hunspell stay behind a thin C layer?

Measured 2026-12-10. Sections 1–5 are observed facts from running the spike harness (`spikes/spelling/` on branch `spike/spelling`) against the pinned dictionaries in `cmake/HikariDictionaries.cmake`. Section 6 holds the go/no-go verdict and Phase 1 recommendation.

## Summary

| Platform | Verdict | Why |
|---|---|---|
| Linux | **No-go** | Released `spellbook 0.4.2` fails Korean (`ko_KR`, 4/5 fixtures, 0/400 inflected words) because it ignores `AF` flag aliases under `FLAG num`. Even unreleased `master` (`119625e5b6fb`) still rejects everyday Korean plural+particle and compound-affix words (`친구들과`, `사람들이`, 78/400 inflected words), and suggestion latency is 1.5×–3.2× slower than Hunspell (651 ms p95 on `pl`, 655 ms p95 on `ko_KR`). |
| Windows | **No-go** | Same platform-independent dictionary logic failures and suggestion latency regressions. Keep Hunspell via a direct Rust FFI binding to its own C API (no C/C++ of our own) on both platforms. |

## 1. Environment, versions, and dictionaries

- **Machine:** AMD Ryzen 5 5600 (6 cores / 12 threads), Linux 7.3.6-16-omarchy x86_64, CPU-only (no GPU adapter involved).
- **Toolchain:** `rustc 1.100.1` (`20ddd0171`), `--release`, built in a 4G systemd unit (`CARGO_BUILD_JOBS=2`). Target dir `out/cargo/n11` was 17 MiB.
- **Baselines compared:**
  - **Hunspell:** host `libhunspell-1.7` version `1.7.6` via its C API (`hunspell/hunspell.h`, zero C++).
  - **`spellbook` (released):** `0.4.2` from crates.io (MPL-2.0).
  - **`spellbook` (unreleased `master`):** `github.com/helix-editor/spellbook` commit `119625e5b6fb` (2026-07-11, fixes `AF` aliases under `FLAG num`; no release cut since `0.4.2`).
- **Dictionaries tested:** exact SHA-256-pinned files from `cmake/HikariDictionaries.cmake`, including HikariSub's patched `packaging/dictionaries/ta_IN.aff`:

| Language | `.aff` | `.dic` (lines) | `SET` | `ICONV` / `OCONV` | `COMPOUND*` directives |
|---|---:|---:|---|---:|---:|
| `en_US` | 3.0 KiB | 680 KiB (62,120) | `ISO8859-1` | 0 / 0 | 5 |
| `pl` | 252 KiB | 5.01 MiB (348,902) | `ISO8859-2` | 0 / 0 | 0 |
| `th_TH` | 1.5 KiB | 1.18 MiB (50,447) | `UTF-8` | 0 / 0 | 0 |
| `ko_KR` | 10.58 MiB | 2.73 MiB (101,598) | `UTF-8` | 11,173 / 11,173 | 18 (`COMPOUNDRULE` × 14, `COMPOUNDMORESUFFIXES`, `ONLYINCOMPOUND`, `COMPOUNDMIN`) |
| `ta_IN` | 12.1 KiB | 2.31 MiB (83,607) | `UTF-8` | 0 / 0 | 0 |

- **Corpus per language:** all 18 words from `tests/fixtures/spelling/bundled_words.txt`, 80–105 curated valid words, 20–40 curated typos with expected target, 800 deterministically sampled `.dic` stems, up to 400 Hunspell-accepted inflected/case forms, 400 deterministic single-edit typos with expected target, and 25–27 edge cases (empty string, numbers, punctuation, apostrophes, cross-script words, NFD/NFC Hangul, 256-char string).

## 2. Accept / reject parity

Every bundled dictionary parsed cleanly in `spellbook` once decoded from its `SET` encoding to UTF-8.

| Language | `spellbook` rev | Corpus | Overall agree | Fixtures (`bundled_words.txt`) | Real-word agree (excl. edge) | `sb=true, hs=false` (non-edge) | `hs=true, sb=false` (non-edge) |
|---|---|---:|---:|---:|---:|---:|---:|
| `en_US` | `0.4.2` | 1,772 | 99.89% | 2 / 2 | **100.00%** (1,747 / 1,747) | 0 | 0 |
| `pl` | `0.4.2` | 1,750 | 99.89% | 2 / 2 | **100.00%** (1,725 / 1,725) | 0 | 0 |
| `th_TH` | `0.4.2` | 1,329 | 99.85% | 2 / 2 | **100.00%** (1,304 / 1,304) | 0 | 0 |
| `ta_IN` | `0.4.2` | 1,365 | 99.85% | 7 / 7 | **100.00%** (1,340 / 1,340) | 0 | 0 |
| `ko_KR` | `0.4.2` | 1,754 | 73.83% | **4 / 5** | **73.94%** (1,277 / 1,727) | 3 | **447** (44/91 curated valid, 400/400 inflected) |
| `ko_KR` | `119625e5b6fb` | 1,754 | 95.27% | 5 / 5 | **95.37%** (1,647 / 1,727) | 0 | **80** (2/91 curated valid, 78/400 inflected) |

### Root causes verified in `spellbook` source

1. **`AF` aliases skipped under `FLAG num` (in released `0.4.2`, fixed in `119625e5b6fb`).**
   `ko_KR.aff` sets both `FLAG num` and `AF 68`. In `spellbook 0.4.2`, `src/aff/parser.rs:1191` (`decode_flagset`) takes a fast path whenever `matches!(flag_type, FlagType::Numeric)` and skips alias lookup. Every `ko_KR.dic` stem gets a literal flag equal to its alias index instead of the expanded flagset:
   - `학교/25` fails to expand `AF[25] = 2,4,9,11,530,532,537,540,541,630`, breaking all 99,069 suffix rules and rejecting `안녕하세요` (a bundled fixture), `감사합니다`, `사랑해요`, `괜찮아요`, `학교에서`, `먹었습니다`, and 400/400 inflected words.
   - `따뜻히/31` fails to expand `AF[31] = 15` (`FORBIDDENWORD`), causing `spellbook 0.4.2` to accept forbidden words.
2. **Compounds with affixes (`COMPOUNDRULE` + `COMPOUNDMORESUFFIXES`) are unimplemented (still broken on `master` `119625e5b6fb`).**
   - `src/aff/parser.rs:372` parses `COMPOUNDMORESUFFIXES` into `aff.options.compound_more_suffixes`, which is never read anywhere in `checker.rs`.
   - `src/checker.rs:2137-2152` (`check_compound_with_rules_impl`) only matches bare stems via `self.words.get(...)` and never strips suffixes on compound parts.
   - In `ko_KR`, `친구` (`AF[25]`, flag `9`) + `들` (`AF[1]`, flag `14` + particle suffixes `530..630`) is accepted by Hunspell via `COMPOUNDRULE (9)(14)` + `COMPOUNDMORESUFFIXES`. `spellbook` still rejects everyday Korean plural+particle words (`친구들과`, `사람들이`) and 78/400 inflected compound forms (`가까워지어가`, `가까워지어했다`, `감겨가`, `개장해했다`, etc.).
3. **Premature return in `compound_rule_matches` (still present on `master` `119625e5b6fb`).**
   In `src/aff.rs:926-928`, `if pattern_idx == pattern.len() { return data_idx == data.len(); }` exits the backtracking loop on the first branch that reaches the end of the pattern instead of continuing to try remaining branches on `stack`.
4. **Edge-case differences (all 5 languages):**
   - `spellbook::Dictionary::check("")` returns `true` (Hunspell returns `false`); `check("...")` returns `false` (Hunspell returns `true`).
   - On `ko_KR` (`119625e5b6fb`), a 256-char `'a'` string returns `true` (`MAX_WORD_LEN = 360`, matched via `COMPOUNDRULE`) where Hunspell returns `false`.

## 3. Suggestions parity and quality

Measured on 250 mutually-rejected words per language (all rejected fixtures and curated typos first, then synthetic typos).

| Language (`rev`) | Top-1 exact vs HS | `sb[0]` in HS top-5 | `hs[0]` in SB top-5 | Top-5 Jaccard | Target recall Top-1 (HS / SB) | Target recall Top-5 (HS / SB) | Empty (HS / SB) |
|---|---:|---:|---:|---:|---:|---:|---:|
| `en_US` (`0.4.2`) | 95.6% | 100.0% | 100.0% | 0.896 | 81.5% / 80.7% | 94.8% / **96.0%** | 0 / 0 |
| `pl` (`0.4.2`) | 98.0% | 99.6% | 99.6% | 0.487 | 95.6% / **96.4%** | 98.0% / **99.2%** | 1 / 0 |
| `th_TH` (`0.4.2`) | 97.6% | 98.4% | 98.4% | 0.968 | 77.5% / **77.9%** | 88.0% / **88.4%** | 0 / 0 |
| `ta_IN` (`0.4.2`) | 98.0% | 99.6% | 99.6% | 0.960 | 76.6% / 76.2% | 93.1% / 93.1% | 0 / 0 |
| `ko_KR` (`0.4.2`) | 82.0% | 92.8% | 85.2% | 0.755 | broken¹ | broken¹ | 0 / 0 |
| `ko_KR` (`119625e5`) | 93.2% | 99.2% | 97.6% | 0.872 | 53.6% / 51.6% (curated: 60.7% / 60.7%) | 69.8% / **84.3%** (curated: 82.1% / **92.9%**) | 0 / 0 |

¹ On `ko_KR` with `0.4.2`, curated typos fail badly because suffixes are broken: `안녕하세여` → `["안녕하여"]` (HS: `["안녕하세요"]`), `감사합니당` → `["감상하다"]` (HS: `["감사합니다"]`), `먹엇습니다` → `["먹음직스럽다"]` (HS: `["먹었습니다"]`), `반갑슴니다` → `["반달가슴곰"]` (HS: `["반갑습니다"]`).

Where affix decoding works (`en_US`, `pl`, `th_TH`, `ta_IN`, and `ko_KR` on `master`), `spellbook`'s Nuspell-derived suggester matches or slightly beats Hunspell on top-5 target recall (for example Polish `moze` → includes `może` and `jezyk` → includes `język`, where Hunspell omitted both).

## 4. Performance and memory

Fresh-process load time and `VmRSS` delta (via `/proc/self/status`), bulk `check` throughput across the full corpus, and `suggest` latency across 250 queries.

| Language (`rev`) | Load ms (HS / SB) | RSS delta MiB (HS / SB) | `check` µs/word (HS / SB) | `suggest` mean ms (HS / SB) | `suggest` p95 ms (HS / SB) |
|---|---:|---:|---:|---:|---:|
| `en_US` (`0.4.2`) | 11.1 / 14.4 | 3.91 / 6.51 (+66%) | 2.16 / **0.62** | 17.3 / 26.1 (1.5×) | 27.4 / 47.9 (1.7×) |
| `pl` (`0.4.2`) | 126.6 / 149.1 | 22.21 / 35.05 (+58%) | 5.34 / 7.38 | 127.0 / **331.6** (2.6×) | 204.3 / **650.6** (3.2×) |
| `th_TH` (`0.4.2`) | 22.0 / **17.4** | 3.92 / 5.21 (+33%) | 0.54 / **0.25** | 15.1 / 34.7 (2.3×) | 21.6 / 58.6 (2.7×) |
| `ta_IN` (`0.4.2`) | 43.4 / 44.8 | 6.31 / 10.07 (+60%) | 1.01 / **0.59** | 40.5 / 79.3 (2.0×) | 63.0 / 117.3 (1.9×) |
| `ko_KR` (`119625e5`) | 317.8 / **265.1** | 49.69 / **40.52** (−18%) | 8.47 / **53.04** (6.3×) | 99.7 / **315.6** (3.2×) | 249.9 / **654.7** (2.6×) |

`spellbook` is faster at `check` on simple affix dictionaries (`en_US`, `th_TH`, `ta_IN`), but 6.3× slower on `ko_KR` (and 1.4× slower on `pl`), uses 33%–66% more RSS on 4 of 5 dictionaries, and is 1.5×–3.2× slower on `suggest` across all five languages (reaching ~650 ms p95 on `pl` and `ko_KR`).

## 5. API, encoding, and crate audit

- **Thread safety:** `spellbook::Dictionary` is `Send + Sync` (verified at compile time).
- **Runtime user/project words (`UserDic.udic`, `.hikari/dictionary.txt`):**
  - `Dictionary::add(&mut self, input)` and `Dictionary::remove_stem(&mut self, word)` work for ordinary words (`HikariSub`, `kotek`, `C++`, `źdźbło`, and removing existing dictionary stems like `spelling`).
  - **Gotcha:** `Dictionary::add` parses Hunspell `.dic` `stem/flags` format; passing `"a/b"` or `"a\\/b"` splits on `/` and fails to make `check("a/b")` return `true`, whereas `Hunspell_add("a/b")` accepts it directly.
- **Non-UTF-8 `SET` encodings:** `spellbook::Dictionary::new(&str, &str)` requires UTF-8. Two bundled dictionaries are non-UTF-8 (`en_US` = `ISO8859-1`, `pl` = `ISO8859-2`), and user/plugin dictionaries can use `ISO8859-*`, `MICROSOFT-CP1251`, `TIS620-2533`, or `KOI8-R`. Pre-decoding via `encoding_rs` works cleanly for all seven encodings tested (`ISO8859-1`, `ISO8859-2`, `ISO8859-15`, `MICROSOFT-CP1251`, `TIS620-2533`, `KOI8-R`, `UTF-8`), except obscure Hunspell encodings such as `ISCII-DEVANAGARI`.
- **Maturity and crates tested (spike only, not added to main workspace):**

| Crate | Version | Licence | Notes |
|---|---|---|---|
| `spellbook` | `0.4.2` (and git `119625e5b6fb`) | MPL-2.0 (GPL-3.0 compatible) | README explicitly marks it *alpha*; no crates.io release since `0.4.2` (missing `#20` for 5 months). |
| `hashbrown` | `0.17.2` | MIT OR Apache-2.0 | Required dep of `spellbook`. |
| `foldhash` | `0.2.0` | Zlib | Default optional dep of `spellbook`. |
| `encoding_rs` | `0.8.44` | (Apache-2.0 OR MIT) AND BSD-3-Clause | Needed for `SET` decoding with `spellbook`, and for Hunspell C API word encoding. |

## 6. Verdict and Phase 1 recommendation

**Verdict: No-go on both Linux and Windows.** Keep Hunspell (Q1149 fallback), bound directly from Rust to Hunspell's own C API with no C or C++ code of our own.

Why:
1. Korean (`ko_KR`) is a bundled language we ship and test in CI. Released `spellbook 0.4.2` fails our bundled fixture (`안녕하세요`) and rejects all inflected Korean words; even unreleased `master` (`119625e5b6fb`) still fails `COMPOUNDRULE` + `COMPOUNDMORESUFFIXES` (`친구들과`, `사람들이`, 19.5% of inflected Korean corpus) and has an unfixed backtracking bug in `compound_rule_matches`.
2. Right-click suggestion latency regresses 1.5×–3.2× across every language (651 ms p95 in Polish, 655 ms p95 in Korean), and memory rises 33%–66% on 4 of 5 bundled languages.
3. Carrying a fork of an alpha spellchecker to implement `COMPOUNDMORESUFFIXES` and optimize `suggest` is worse than binding the C API Hunspell already exports.

### What Phase 1 should build

- **Direct Rust binding to Hunspell's own C API (`hikari-hunspell`) — no C or C++ layer of our own.** Hunspell already exports a complete pure-C API in `<hunspell/hunspell.h>` (`Hunspell_create`, `Hunspell_destroy`, `Hunspell_spell`, `Hunspell_suggest`, `Hunspell_add`, `Hunspell_remove`, `Hunspell_get_dic_encoding`, `Hunspell_free_list`), which is cleaner than writing a custom C/C++ wrapper layer. Link directly against the SDK's vcpkg `hunspell` port via `pkg-config` (Linux) / vcpkg link flags (Windows).
- Use `encoding_rs` (pure Rust, replaces ICU `ucnv_*` from `legacy_spelling.cpp`) to convert UTF-8 words to/from `Hunspell_get_dic_encoding()` with strict unmappable-char rejection, plus a Windows `\\?\` long-path helper for `Hunspell_create`.
- Keep the HikariSub `SpellChecker` logic (multi-script dictionary routing, background dictionary loading, `UserDic.udic` + `.hikari/dictionary.txt`, word cache, and #1793 immediate marks on toggle) in pure Rust above the thin Hunspell binding.
- Revisit `spellbook` only after upstream cuts a release with `COMPOUNDMORESUFFIXES` / affixed `COMPOUNDRULE` support and improved suggestion latency.
