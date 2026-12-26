# 0025: Rename the project to Bronzepilot

Date: 2026-12-26. Status: accepted by the owner.

## Context

Another public tool for Talos operators is called [talos-pilot](https://github.com/Handfish/talos-pilot), and Talos is reported to be a trademark of Sidero Labs ([review](../user-needs.md#7-name)). No release exists, so nobody has data, packages or links to migrate.

## Decision

The project is called **Bronzepilot**, one word with one capital. In the Greek myth Talos was a giant made of bronze. The name was chosen because it is easy to say on the phone and its domains were free.

- The code lives in a new repository, `agiledevel/bronzepilot`, with the complete Git history. `agiledevel/talos-pilot` is archived, not deleted, because its pull requests and runs are the evidence that the verification records link to.
- The bundle identifier is `dev.bronzepilot.desktop`, the vault service is `dev.bronzepilot.encryption-key`, and the Protobuf package is `bronzepilot.helper.v1`. The binary, helper, packages, database, environment variables and scratch directory follow the same name.
- The icon shows a bronze Greek helmet with pilot goggles. Its [vector source](../../assets/app-icon.svg) is in the repository.

## What keeps the old name

- Verification records and earlier decisions, because they describe what was true then.
- The recorded fixture `talos-pilot-c4-20261009` and its `talos-pilot-list-probe` namespace. The [allowlist](../verification/fixtures/talos-c4-disposable.md) permits exactly these names. TP02 replaces the fixture and its names together, with the names of the approved [renamed fixture](../verification/fixtures/talos-c4-disposable.md#renamed-fixture).

## Consequences

A development build made before the rename keeps its settings and vault key under the old identifier. The new build does not read them; import the credentials again.

The bundle identifier uses `bronzepilot.dev`. The owner reported on 2026-12-26 that the domains are registered. A limited public word search was recorded on 2026-12-26; see [Trademark search](#trademark-search-2026-12-26). It is not a legal clearance. The owner decides before the first public package.

## Verification

`pnpm verify --all` passed on Linux with the new names: 28 of 28 checks, including the native suite, the production build and the production exclusion check. On GitHub the helper, Rust and package lanes run on Linux, macOS and Windows; the checks of [pull request 1](https://github.com/agiledevel/bronzepilot/pull/1) are the record for each system. The package payload tests run only on Linux. No installer with the new name has been installed yet; TP06 and TP10 do that.

## Trademark search, 2026-12-26

Recorded for [issue 22](https://github.com/agiledevel/bronzepilot/issues/22). The owner accepted this delegated search as the trademark search for TP18 and asked that every limitation below stay recorded here. This record contains no legal conclusion, and it does not approve publishing a package under the name.

Terms, all unrestricted by status, date, territory or office: `Bronzepilot`, `Bronze Pilot`, `Bronze-Pilot`, `Bronzpilot`, `Bronzepilots`. One researcher searched on 2026-12-26 (UTC) in public web interfaces, in dedicated browser tabs that were closed afterwards.

| Register                                                               | Mode used                            | All classes                                 | Classes 9 and 42                                                                 |
| ---------------------------------------------------------------------- | ------------------------------------ | ------------------------------------------- | -------------------------------------------------------------------------------- |
| [EUIPO eSearch plus](https://euipo.europa.eu/eSearch/), EU trade marks | Basic search                         | 0 for each term                             | Covered by the all-class search; no separate class counts                        |
| [TMview](https://www.tmdn.org/tmview/), index of several offices       | Trade mark name, _Is_                | 0 for each term; _Bronzepilot_ fuzzy also 0 | 0 for _Bronzepilot_ and _Bronze Pilot_                                           |
| [WIPO Global Brand Database](https://branddb.wipo.int/)                | Brand name, _Match exact expression_ | 0 for each term                             | 0 for _Bronzepilot_ and _Bronze Pilot_                                           |
| [USPTO](https://tmsearch.uspto.gov/), federal                          | Combined mark field, all five terms  | 0 for each term                             | 0 for all five terms joined by OR; 0 for a wildcard query needing both fragments |
| [SZTNH e-kutatás](https://epub.sztnh.gov.hu/e-kutatas/), Hungary       | Title contains                       | 0 for each term                             | 0 for _Bronzepilot_ and _Bronze Pilot_                                           |
| [UK IPO](https://www.gov.uk/search-for-trademark)                      | Not searched                         | Not searched                                | Not searched                                                                     |

**Fuzzy matching.** TMview fuzzy search for _Bronze Pilot_ returned 26,312 rows in all classes, 4,514 in class 9 and 2,885 in class 42. These counts overlap and must not be added together. The first 30 rows shown in each class were checked for both fragments _bronz_ and _pilot_ in either order; none contained both. The remaining rows were not assessed, so these counts are neither a conflict nor an absence of conflict.

**Positive controls.** The interfaces returned results for a known term: TMview _Is_ for _PILOT_ returned 1,756 rows in all classes and 330 in class 9, and USPTO `CM:pilot AND IC:009` returned 1,091. These controls show that TMview and USPTO returned rows for known terms. They do not rule out query or filter errors for every zero result.

**Limitations.**

- This is a public word search only. It does not cover figurative marks or logos, similarity of sound, meaning or translation, similarity of goods and services, unregistered use, company names, or domain names.
- The UK IPO search page showed a security check before query entry, so the UK register was not searched directly. Great Britain's participation in TMview cannot establish a direct UK result or how complete its UK data is. This record makes no statement about TMview's UK coverage.
- The US federal register (USPTO) and the Hungarian register were searched directly. US state registers were excluded. Other national and regional registers were not searched directly; WIPO and TMview aggregate some of them, and their collections were not checked one by one.
- Modes differ. TMview _Is_ and WIPO _Match exact expression_ are exact. The other interfaces may match literal strings inside larger marks and may normalise punctuation and spacing.
- Collections overlap, and WIPO's landing page reported 90 sources. Individual collections may lag their index.
- Browser problems were handled as follows. One long browser call timed out and was repeated with shorter checks. An ambiguous observation was discarded and TMview was reloaded to confirm the _Is_ mode before filtered counts were recorded. One Hungarian host showed a browser error, and the linked host was used.
- One researcher ran the searches and no second person repeated them.
- Results are as of 2026-12-26 and can change.

**Owner decision.** The owner accepted this search for recording here and kept the publication decision. This record contains no legal conclusion and no publication authorization. Any public package still needs the owner's decision.
