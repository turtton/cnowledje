# AGENTS.md — cnowledje

Read-only Confluence & Jira CLI (Server / Data Center) written in Rust.

## Commands

```bash
cargo build                  # debug build
cargo build --release        # release build
cargo test                   # unit tests (in-module) + integration tests
cargo clippy                 # lint
cargo fmt                    # format
cargo install --path .       # install binary as `cnowledje`
nix build                    # Nix package build
nix develop                  # enter dev shell (provides bashInteractive)
```

CI (`.github/workflows/ci.yml`) runs the same checks on every pull request. Run them locally before committing:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-targets --locked
```

## Project structure

| Path | Role |
|---|---|
| `src/lib.rs` | Library crate — re-exports all public modules |
| `src/main.rs` | Binary entrypoint; adds `mod cli` (not part of lib) |
| `src/cli.rs` | clap arg structs — **binary-only, not in lib** |
| `src/client.rs` | `ConfluenceClient` — HTTP (GET-only) |
| `src/client/comments.rs` | `ConfluenceClient::get_page_comments` — batched `child/comment` GETs, `_links.next` offset parsing, cross-batch ID de-duplication |
| `src/jira_client.rs` | `JiraClient` — HTTP (GET-only), shares `build_http_client`/`handle_response` with `client.rs` |
| `src/config.rs` | Config loading: env vars → system keyring (token only) → TOML file → defaults. Also loads `JiraConfig` (`load_jira_config`) |
| `src/page_history/` | Page version history (network-free): response types, previous-version chain traversal (`list_versions`/`show_version`/`diff_versions` take a `fetch` closure), unified diff (`similar`) and text rendering |
| `src/client/page_history.rs` | `ConfluenceClient::content_version_request` / `get_content_version` — GET `/content/{id}` for the latest or a historical version (child module of `client.rs`) |
| `src/cli/page_history.rs` | clap args for `page-history list\|show\|diff` — binary-only |
| `src/history_cmd.rs` | Binary-side runner for `page-history` (config, limit resolution, printing); distinct from the lib `page_history` module |
| `src/cql.rs` | CQL generation + page ID extraction |
| `src/jql.rs` | JQL generation + issue key extraction (Jira analogue of `cql.rs`) |
| `src/markdown.rs` | Confluence storage HTML → Markdown converter; also renders Jira issue description/comments (`render_issue_content`) |
| `src/models.rs` | Confluence + Jira API response types, `UnifiedSearchOutput` and other CLI output types, `NOTICE`/`JIRA_NOTICE` constants |
| `src/skill.rs` | Bundled `SKILL.md` files (`BUNDLED_SKILLS`, `include_str!`) + `install_skill` (writes to `~/.agents/skills`) |
| `src/types.rs` | `SearchIn`, `SearchSource`, `PageFormat`, `IssueFormat`, `CommentsFormat` enums |
| `src/page_comments.rs` | `page-comments` DTOs (`CommentListResponse`, `RawComment`), output model (`PageCommentsOutput`, `PageCommentOutput`, `CommentKind`) and `build_comments` (parent/kind/selection/resolution assembly), `CommentsFetch`, `build_report` (stdout text + the single stderr warning) |
| `src/page_comments/` | `excerpt.rs` (`MarkerIndex`: `ac:inline-comment-marker` text by `ac:ref`), `render.rs` (Markdown/plain renderers), `tests.rs` (unit tests) |
| `src/cli/page_comments.rs` | `page-comments` clap args/help and `run_page_comments` — **binary-only** |
| `src/error.rs` | `ConfluenceError` enum |
| `src/format.rs` | Output formatting helpers |
| `tests/integration_tests.rs` | Integration tests — use lib crate, no live HTTP |

> `src/cli.rs` is NOT exported from `src/lib.rs`. Integration tests import from the lib crate directly.

## Configuration

Priority: **env vars > system keyring (token only) > TOML file > hard-coded defaults**

| Env var | Required | Default |
|---|---|---|
| `CONFLUENCE_BASE_URL` | env **or** TOML `base_url` | — |
| `CONFLUENCE_TOKEN` | env, keyring, or both (never in TOML) | — |
| `CONFLUENCE_API_PATH` | No | `/rest/api` |
| `CONFLUENCE_ALLOWED_SPACES` | No | (all spaces allowed) |
| `CONFLUENCE_DEFAULT_SPACE` | No | — |
| `JIRA_BASE_URL` | env **or** TOML `jira_base_url` | — |
| `JIRA_TOKEN` | env, keyring, or both (never in TOML) | — |
| `JIRA_API_PATH` | No | `/rest/api/2` |
| `JIRA_ALLOWED_PROJECTS` | No | (all projects allowed) |
| `JIRA_DEFAULT_PROJECT` | No | — |

Config file (path resolved via `dirs::config_dir()`, profiles: `[default]`, `[staging]`, …):
- Linux: `~/.config/cnowledje/config.toml`
- macOS: `~/Library/Application Support/cnowledje/config.toml`
- Windows: `%APPDATA%\cnowledje\config.toml`

TOML-only settings (no env var override): `default_limit` (default: 10), `max_limit` (default: 50). Note: `default_limit` is not applied to `search`/`children` `--limit` (hardcoded to 10 in clap); only `page-history list` uses it when `--limit` is omitted (capped by `max_limit`).

**Token resolution order:**
- Confluence: `CONFLUENCE_TOKEN` env var → system keyring (service `cnowledje`, account = profile name) → error.
- Jira: `JIRA_TOKEN` env var → system keyring (service `cnowledje-jira`, account = profile name) → error.

Never write either token in the config file.

Token keyring commands require a backend argument:
```text
cnowledje config token confluence set [--profile <name>]
cnowledje config token confluence delete [--profile <name>]
cnowledje config token jira set [--profile <name>]
cnowledje config token jira delete [--profile <name>]
```
The previous form with `set` or `delete` directly after `token`, including the optional `--jira` selector, is no longer supported. The separate Jira service (`cnowledje-jira`) allows Confluence and Jira tokens to coexist for the same profile.

`cnowledje config check` validates Confluence and Jira **independently** — a backend with no `base_url` configured prints `(not configured)` and is skipped; a backend that resolves `base_url` **and** a token gets its fields printed plus a live connectivity check (Confluence: `content/search`; Jira: `/myself`); a backend with `base_url` set but no resolvable token (or any other config error) prints `configuration error: ...` and is recorded as a failure without a connectivity check. If *both* backends are entirely unconfigured, it errors with `MissingBaseUrl` (legacy single-backend behavior preserved). Otherwise, the first failure encountered across either backend is returned as the command's error.
`cnowledje config init [--profile <name>] [--confluence] [--jira]` updates configuration interactively without replacing an entire profile. `--confluence` and `--jira` select only those sections and skip the section-selection prompts; without either flag, each section is offered interactively (configured sections default to No). Selected fields are prefilled from the profile and merged back, while unselected backend fields remain unchanged. Existing profiles also keep shared limits unless their separate confirmation is accepted. `config init` has no `--force` option.


`cnowledje skill install [--force]` writes every entry in `skill::BUNDLED_SKILLS` (currently `confluence-lookup` and `jira-lookup`) to `~/.agents/skills/<name>/SKILL.md`. Use `--force` when upgrading the binary to overwrite an older installed version; the command aborts on the first skill whose destination differs and `--force` wasn't passed (already-installed skills before it are not rolled back).

## Key implementation details

- **`both` search** runs two CQL queries concurrently via `tokio::try_join!` (title + text), deduplicates by page ID, title matches sorted first. Internal fetch limit per query: `min(limit * 2, max_limit)`.
- **CQL is generated internally** — raw CQL input from users/agents is intentionally not supported.
- **Token redaction** — `CONFLUENCE_TOKEN` and `JIRA_TOKEN` are never logged; both `ConfluenceClient`/`JiraClient` mark their Bearer header `sensitive` via the shared `client::build_http_client`. Tracing output goes to stderr only.
- **Confluence macros** (`ac:structured-macro`) — supported macros are converted as follows:
  - `expand` → `<details open>` with `<summary>▸ title</summary>`, expanded body, and a closing `</details>` boundary
  - `code` / `noformat` → fenced code block (with language for `code`)
  - `mermaid-cloud` → fenced `mermaid` block from an embedded plain-text body or the current page's text attachment named by `filename`. `run_page` resolves each exact filename once via GET `/content/<id>/child/attachment?filename=...`, using `_links.download` and `_links.base` rather than guessing a download path. Context paths and query parameters are preserved; links and download redirects must stay on the configured origin. `revision` versions the SVG and is not applied to source downloads. Failed/empty/non-UTF-8/oversized (>1 MiB) sources remain explicit `source unavailable` references with stderr diagnostics. Pure conversion stays network-free.
  - `info` / `note` / `warning` / `tip` → `> **Label:**` blockquote
  - `panel` → blockquote with optional title header
  - `status` → inline `[title]` badge (rendered as `<span>` to avoid breaking paragraphs)
  - `toc` → `[TOC]`
  - `pagetree` → root title/ID reference resolved by `navigation::resolve_page_trees` (`@self`, `@parent`, `@home`/omitted, named roots); `@none` refers to all pages in the selected space. Failures remain explicit unresolved references; no commands or child lists are inserted into page content. Pure Markdown conversion without page context retains the configuration placeholder. Root identities are keyed to avoid shifts across skipped translations; duplicate identities are resolved once.
  - `anchor` → an HTML `<a id="…"></a>` target; same-page `ac:link ac:anchor` links retain their fragment destinations
  - `excerpt` → renders its local rich-text body (including hidden excerpts); `atlassian-macro-output-type=INLINE` preserves inline placement
  - `excerpt-include` / `excerpt-includeplus` → `> [excerpt from: Page Name]` placeholder (cross-page fetch is out of scope). `run_page` resolves the referenced page's ID via a CQL exact-title search (scoped to `ri:space-key` if present, else the current page's space) and appends it as `(id: 123456)`; falls back silently to title-only on a search miss/error. `markdown::extract_excerpt_refs` + `html_to_markdown_with_excerpt_ids` do the extraction/injection — `html_to_markdown` itself stays a pure, network-free function.
  - `sv-translation` → language-selected expansion (see `--language` flag)
  - All other macros → `[unsupported confluence macro: NAME]`
- **Content output** — page bodies, Jira descriptions, and all returned comments are rendered in full. `--max-chars` and the `omitted_comments` JSON field have been removed; legacy TOML `max_page_chars` entries are ignored.
- **JSON error output** — in `--json` mode, errors are emitted as `{"error":{"kind":"…","message":"…"}}`.
- **Space allowlist** — if `allowed_spaces` is set, passing an unlisted space to `search` is a hard error. `page <id>` does **not** check `allowed_spaces`; access is controlled solely by the token's Confluence permissions.
- **Page URL formats** — `page` accepts a numeric ID or a URL containing `?pageId=<id>` or `/pages/<id>`. Pretty URLs like `/display/SPACE/Title` are **not** supported and return an error.
- **JQL is generated internally** (`src/jql.rs`) — raw JQL input from users/agents is intentionally not supported. `build_search_jql` AND-joins clauses in a fixed order (project → text → status → assignee → reporter → issuetype → labels) with a trailing ` ORDER BY updated DESC`; repeatable filters (`--status`/`--type`/`--label`) render as `field in (...)` (OR semantics) when more than one value is given.
- **Unified search routing** — `search` targets both backends when `--source` is omitted or is `all`; `--source confluence` and `--source jira` target only the named backend. `--space`/`--in` are Confluence-only; `--project`/`--status`/`--assignee`/`--reporter`/`--type` are Jira-only; `--label` applies to both backends. Using a backend's flags while `--source` excludes it is an argument error. A query-less search requires a Jira filter or `--label`; `--label` permits label-only Confluence search, while `--in` requires a query.
- **Confluence label search and metadata** — `--label` is a shared filter, AND-joined as a CQL `label` clause; repeated labels use `label in (...)` with OR semantics. A query-less label-only search uses one `build_label_cql` query and reports `matched_by: ["label"]`; `--label` alone does not pin Jira. `search` and `get_page` expand `metadata.labels` and include `labels` in their output.
- **Search configuration and execution** — a backend selected explicitly by `--source` (including `--source all`) or one with its own flags is pinned, so its configuration errors fail the command. An unpinned backend may be skipped with a stderr warning only for a missing base URL or missing default space/project; other errors fail, and if both are skipped the first skip error is returned. When both legs run, they use `tokio::try_join!`, so either failure fails the command. Human output always labels each executed backend; JSON serializes `UnifiedSearchOutput` as `{ "query": string | null, "confluence": SearchOutput | null, "jira": JiraSearchOutput | null }`, retaining both backend keys even when one is `null`.
- **`search --source jira` runs a single JQL query** — no dedup/multi-query merge like Confluence's `both` mode.
- **`issue` rendering** — `expand=renderedFields` HTML is converted via the existing `html_to_markdown` (which handles Confluence `ac:` macros too, but Jira's rendered HTML simply doesn't contain them; `language` is always `None` since `sv-translation` is Confluence-only); when rendered HTML is absent/empty, raw Jira wiki markup is returned as trimmed plain text instead. Descriptions and all returned comments are rendered in full without a character budget.
- **Jira issue key extraction** (`jql::extract_issue_key`) accepts a bare key (`PROJ-123`, case-normalized to uppercase) or a URL containing `/browse/<KEY>`; other URL shapes (e.g. Cloud's `?selectedIssue=`) are unsupported and return `InvalidIssueKey`.
- **Jira keyring** uses a separate service name `cnowledje-jira` (vs. Confluence's `cnowledje`) so both tokens can coexist per profile; `config::keyring_entry` is the shared private helper behind both.
- **Jira project allowlist** — `search --source jira` enforces `jira_allowed_projects` via `validate_projects` (same shape as Confluence's `allowed_spaces`). `issue <key>` does **not** check it — same policy as `page <id>`; access is controlled solely by the token's Jira permissions.

## Testing

Unit tests live inside each module (`#[cfg(test)]`). Integration tests are in `tests/integration_tests.rs` and cover:
- CQL generation (single/multi-space, escaping, label clauses, `both`/`title`/`text` modes)
- Page ID extraction from numeric strings and URLs (`?pageId=` and `/pages/<id>` patterns)
- Markdown conversion (headings, lists, tables, code blocks, macros, Japanese UTF-8, full output beyond 50000 chars, sv-translation language selection)
- Jira issue rendering (`render_issue_content`: HTML/raw fallback, long descriptions and complete comment output, empty description/comments)
- JQL generation (project/status/issuetype/label single vs. `in (...)`, clause order + trailing sort, filters-only queries) and issue key extraction (bare key, `/browse/<KEY>` URL, invalid input)
- Format helpers (`make_page_url`, `make_issue_url`) and `UnifiedSearchOutput` JSON serialization, including stable `null` backend keys
- Config round-trips including `jira_*` `ProfileConfig` fields and `load_profile_config_at_path` merge preservation
- Bundled skill set (`skill::BUNDLED_SKILLS` contains exactly `confluence-lookup` and `jira-lookup`)
- Unified search source planning (routing, query-less filter searches, and conflicting backend flags) and clap parsing for flattened `issue`, `search --source`, and `config init` section flags
- Page history (`src/page_history/` unit tests, `src/client/page_history.rs` request-building tests, `src/cli/page_history.rs` clap tests, `tests/page_history.rs`): in-memory fixtures only — version chains (e.g. 7→5→1), limits and `--from-version` resumption, terminal vs. unexpanded `history`, mismatched/non-descending versions, historical response IDs that differ from the input ID, empty vs. missing body, Markdown-level diffs (Japanese, `sv-translation`, multiple hunks, reversed/same versions) and request method/URL/query (built with `.build()`, never sent)
- `page-comments` (no live HTTP; all unit tests in-module): `src/client/comments.rs` (unsent GET request method/path/query incl. repeated `location`, relative/absolute/foreign `_links.next` offset extraction, scripted batch supply: short pages, duplicate IDs, non-advancing offsets, the first-request resolution fallback and every case that must not fall back, mid-pagination and restart failures, zero comments), `src/page_comments/tests.rs` (inline/footer/reply linkage, reply-to-reply parents for both `ancestors` orders and across batches, missing vs. empty `ancestors`, unresolvable/ambiguous parents → `null`, kind inheritance and non-inline/footer `location`, odd `extensions` shapes, author/created sources and verbatim ISO timestamps, resolution pass-through and forced `null` after fallback with the exact warning, selection via `originalSelection`/`markerRef`, `--language`, 50,000+ char bodies untruncated, Markdown/plain/JSON rendering), and `src/cli/page_comments.rs` (clap defaults, `--json` exclusivity, `storage-html`/`--max-chars`/unplanned-option rejection, empty-ID and `/display/...` rejection)

No live HTTP tests exist. Mock server tests are a planned future addition.

To run a single test: `cargo test <test_fn_name>`

## Intentionally out of scope

Do not add: raw CQL input, raw JQL input, write operations (POST/PUT/PATCH/DELETE), CQL `OR` for `both` mode (uses two separate queries by design), MCP server, RAG/embeddings, OAuth/SSO, attachment upload/delete.

## Page navigation

- `children <ID-or-URL> [--start N] [--limit N] [--json] [--profile NAME]` lists direct children using GET `/content/<id>/child/page`, with `children.page` expanded for `has_children` (null if absent).
- `children --space KEY` lists all current pages via GET `/content?spaceKey=...&type=page&status=current`; enforces `allowed_spaces`. ID-based listing uses token permissions, like `page`.
- Limits are positive and capped by `max_limit`; pagination is manual through `next_start` and `--start`. API next links supply offsets only and are never followed with credentials.
- `page` expands `ancestors`; root resolution may GET a space homepage or exact-title search but never fetches child lists. `src/navigation.rs` owns resolution and navigation output. Lists use API order, not macro sort/depth/excerpt settings.

## Page history

`page-history list|show|diff <ID-or-URL>` is a separate command; `page`, `PageArgs`, `run_page` and `PageOutput` are unchanged. All requests are GET `{base_url}{api_path}/content/{id}` (standard endpoint only — no experimental `/content/{id}/version`, Cloud v2, or fallback). The ID comes from `cql::extract_page_id`; an input URL's host is never contacted. Token permissions apply (no `allowed_spaces` check), like `page`.

- **Version query rules** — the latest version is requested **without** `version`/`status` (`expand=version,history.previousVersion[,body.storage]`). An older version N is requested as `status=historical&version=N`; `version=N` is never sent without `status=historical`. A response whose `version.number` differs from the request is `invalid_response`. `show`/`diff` first read the latest version and reuse it when the requested number equals it; a number above it is `not_found`.
- **Chain traversal** — the previous version comes from `history.previousVersion.number` of the version being read (never `latest - 1`; numbers may have gaps). The chain ends only when `history` exists, has no `previousVersion`, and `history._expandable` has no `previousVersion` key. A missing `history`, an unexpanded or number-less reference, or a previous number that is not smaller than the current one is `invalid_response` — partial history is never presented as complete. `list` takes `--from-version` (inclusive) and returns `next_version` (null after the first version); cost is about one GET per listed version. Default `--limit` is `default_limit` capped by `max_limit`; explicit values above `max_limit` are `limit_exceeded`.
- **IDs and URLs** — `page_id` in outputs is the ID extracted from the input; the response `id` of a historical version (which may be a different content ID) is neither validated nor printed. `show`'s `url` is built with `make_page_url` from that version's response `_links` and may be version-specific.
- **`show`/`diff` content** — bodies are converted with the pure `markdown::html_to_markdown` (same `--language` for both sides); no CQL-based `excerpt-include` ID resolution, because that would use the current page state. Bodies are never truncated (consistent with `page`). A missing `body.storage` is `invalid_response`; `""` is a valid empty body.
- **Diff** — `similar` (`TextDiff::from_lines`, unified format, context 3) over Markdown only; LF lines, a final LF is added to non-empty bodies. Headers are `page-<ID>-v<FROM>.md` / `page-<ID>-v<TO>.md`. Text stdout is only the patch (empty when identical); JSON is `{page_id, from_version, to_version, changed, diff}`. `diff` with no versions compares the previous-link version of the latest with the latest and fails (`invalid_arguments`) for a single-version page; FROM/TO may be given in either order and the same number yields an empty diff after checking it exists.
- **Errors** — adds only `invalid_response` (`ConfluenceError::InvalidResponse`); 401/403/404 keep their kinds, and 404 names the page and version.
- **Module layout** — pure logic and types live in the lib module `src/page_history/` (the `fetch` closure is injected so tests need no HTTP); `src/client/page_history.rs` builds/sends the request; the binary-only `src/cli/page_history.rs` (args) and `src/history_cmd.rs` (runner) are intentionally not named `page_history` at the same level as the lib module.
## Page comments

- `page-comments <ID-or-URL> [--format markdown|plain|json | --json] [--language CODE] [--profile NAME]` prints a page's inline and footer comments with replies. It does not print the page body, has no filters, no `--limit`, no raw-HTML format, and no character limit; every returned comment is rendered in full. Posting/resolving comments is out of scope. The ID rules are `cql::extract_page_id`'s, and like `page` it does not apply `allowed_spaces`.
- **GET only.** One `get_page` call (title, URL, last modified, and the pre-conversion storage HTML used to resolve inline markers), then `GET {base}{api_path}/content/<id>/child/comment` (`src/client/comments.rs`) with `depth=all`, repeated `location=inline|footer|resolved`, `expand=body.storage,history,ancestors,extensions.inlineProperties,extensions.resolution`, `start`, `limit=25`. Server/Data Center v1 API only; no Cloud v2 and no excerpt-include CQL lookups.
- **Pagination.** Follow `_links.next` until absent, even after short or empty batches. Next links may be relative (`/rest/api/...` with a separate context-path `base`) or absolute; only their numeric `start` is read and every request is rebuilt against the configured server (the token is never sent to a link's host). An unreadable, blank or non-advancing `start`/next link is `ConfluenceError::InvalidResponse` (`invalid_response`, the variant shared with `page-history`); a batch without a `results` array fails JSON decoding (`request_error`); any failed batch fails the command before anything is printed. Comment IDs are de-duplicated across batches (first occurrence wins).
- **Resolution-expansion fallback.** Only the very first comment request (`start=0`, with `extensions.resolution`) can trigger a fallback: an HTTP 4xx/5xx other than 401/403/404 (`ConfluenceError::HttpError`) restarts once from `start=0` with `expand=body.storage,history,ancestors,extensions.inlineProperties` (everything else unchanged, the page is not refetched) and all later batches use that expand. Some DC versions (observed: 9.2.28) answer the resolution expansion with HTTP 500 on pages that have comments. Auth/not-found errors, transport/URL/decode/pagination errors, and any failure after the first batch or in the restarted request are returned without retry or partial output. After a successful fallback every `resolution_status` is `null` (even if the response contains one), the exit code stays 0, stdout is unchanged, and exactly one stderr line is written: `warning: comment request with extensions.resolution returned HTTP <status>; comments were retrieved without resolution status.` (no URL/token/body). `CommentsFetch.resolution_fallback` carries the status; `page_comments::build_report` produces stdout text + warning so it is testable without HTTP. There is no separate request to recover resolution state.
- **Fields.** Body = `body.storage.value` through `markdown::html_to_markdown` (`--language` applies to `sv-translation`). Author = `history.createdBy.displayName`, else `username`; created = `history.createdDate` — never `version`. `kind` comes from `extensions.location`, else a non-empty `originalSelection` or `markerRef` in `inlineProperties` (→ `inline`), else is inherited from the parent, else `unknown`. `resolution_status` is `extensions.resolution.status` verbatim (`null` when absent; absence is not "open"). `selection` = `inlineProperties.originalSelection`, else the text of the page's `ac:inline-comment-marker` whose `ac:ref` equals `markerRef` exactly and uniquely (`MarkerIndex`), else `null` — no fuzzy matching. `MarkerIndex` reads the storage with a small left-to-right tokenizer (comments end only at `-->`, CDATA only at `]]>`, quoted attribute values may contain `>`), so only real marker start tags count; malformed storage (unterminated comment/CDATA/quote/tag, mismatched or unclosed elements, repeated `ac:ref`) yields no selection from the fallback at all.
- **Replies.** Output is a flat array in API order linked by `id`/`parent_id` (no nesting). `parent_id` is `null` when the `ancestors` key is absent (unknown, distinct from an empty array); the page ID when there are no comment-typed ancestors; the ancestor's ID when there is one; with two or more, the ancestor that itself has exactly one fewer comment-typed ancestor, if unique (else `null`) — the order of `ancestors` is never relied on. `container` is never used for the parent. Unknown parent/kind are labelled `(parent unknown)` / `(kind unknown)` in Markdown/plain rather than shown as root/footer.
- **Output.** `PageCommentsOutput { page_id, title, url, last_modified, notice, comments }`; all three formats are rendered from this one model, and empty results print `(no comments)` / `"comments": []`. Errors in `--json` mode use `print_error_json`.
