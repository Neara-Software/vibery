# vibery-web API contract (source of truth between server and ui)

Server: Rust (axum), `web/server`, listens on `127.0.0.1:7878`. Serves `web/ui/dist` as static
files with SPA fallback (any non-/api GET -> index.html). UI dev server (vite) proxies `/api` to 7878.

All JSON. Times are unix seconds (i64). Ids are hyphenated lowercase UUID strings.

## GET /api/search?q=<vibery query>&limit=50&sort=relevance|recent|created|oldest
Uses the existing engine (`Parser::parse` + `Engine::search`), same syntax as `vibery syntax`.
```json
{ "hits": [{"id":"…","db":"Shared/Note","title":"…","public_id":"27735","snippet":"…",
            "created":0,"updated":0,"state":null,"inbound":17,"pinned":false}],
  "total": 1526, "by_db": [["Shared/Note", 1200], ["Engineering/Bet", 58]],
  "took_ms": 21.7, "warnings": ["#note -> HubSpot/Note, Shared/Note"], "plan": "…" }
```

## GET /api/entity/:id
```json
{ "id":"…", "db":"Shared/Note", "title":"…", "public_id":"27735",
  "created":0, "updated":0, "created_by": {"id":"…","name":"Sami K"} , "state": null,
  "url": "/Shared/Note/fibery-search-issues-27735",
  "fields":    [{"name":"Shared/Date","value":"2026-07-01"}],
  "relations": [{"field":"Shared/Parent note","items":[{"id":"…","title":"…","db":"Shared/Note"}]}],
  "people":    [{"field":"assignments/assignees","items":[{"id":"…","name":"…"}]}],
  "docs":      [{"field":"Shared/Description","secret":"…","markdown":"…"}],
  "comments":  [{"id":"…","author":"…","created":0,"markdown":"…"}],
  "backlinks": [{"field":"Shared/Child notes","id":"…","title":"…","db":"…"}] }
```
- `fields`: primitive values only (text, number, bool, date), skip null/empty, skip `fibery/*` internals
  except as already surfaced above. Enum/select values show their label.
- `relations`/`people`: resolved via the store (entity titles / user names); skip unresolvable.
- `docs[].markdown`: raw Fibery markdown from `../documents/<secret>.md` (fallback documents.jsonl),
  preprocessed server-side: Fibery mentions `[[label#^typeid/entityid]]`, `[[#^typeid/entityid]]`,
  `[[#@typeid/userid]]` -> `[Title](/e/<entityid>)` (or `@Name` for users). Images stay as
  `/api/files/<id>…` markdown links (the UI requests them via the proxy below).
- 404 `{ "error": "…" }` when unknown.

## GET /api/resolve?db=Shared/Note&pid=27735  ->  {"id":"…"}
Maps Fibery-style URLs (`/<Space>/<Db>/<slug>-<publicid>`) to entity ids.

## GET /api/dbs
`{ "spaces": [{"name":"Shared","dbs":[{"name":"Shared/Note","short":"Note","count":27265}]}] }`
Only databases with indexed entities (count = indexed count is fine if cheap, else omit).

## GET /api/syntax  ->  `{"text": "<the SYNTAX reference string>"}`

## GET /api/files/:fileid
Proxies `https://neara.fibery.io/api/files/<fileid>` with header `Authorization: Token <key>`,
key read from `~/.phab-helper.json` -> `.fibery.api_key`. Streams body + content-type. Cache to
`web/cache/files/` on disk.

## GET /api/doc/:secret  ->  `{"markdown":"…"}` (mentions preprocessed)
Local `../documents/<secret>.md`, else a read-only fetch of
`GET https://neara.fibery.io/api/documents/<secret>?format=md`, cached in `web/cache/docs/`.
Comment prose is NOT in the dump: `/api/entity` `comments[]` carry `"secret"` and `"markdown": null`
until fetched once; the UI should lazily call this endpoint for comments with null markdown
(~1 s first time, <1 ms after; afterwards /api/entity inlines it).

## PUT /api/doc/:secret   body `{"markdown":"…"}`  ->  `{"ok":true,"pushed":false}`
Writes the local copy (`../documents/<secret>.md`). Pushes to Fibery ONLY when env
`VIBERY_WRITE_THROUGH=1` (`PUT https://neara.fibery.io/api/documents/<secret>?format=md` with
`{"content": markdown}`), so the prototype never writes to the shared workspace by default.

## GET /api/contract?db=Engineering/Design
What a create request may set on one database, read from `schema.json`. Computed, lookup,
auto-linked, synced, hidden and read-only fields are left out. Option tables (workflow states,
single-selects) list their `values`.
```json
{ "database": "Engineering/Design", "title": "Engineering/Name",
  "fields": [{"name":"Engineering/Parent","key":"Parent","type":"an entity's public id, exact title or uuid",
              "many":false,"target":"Engineering/Design"},
             {"name":"workflow/state","key":"state","type":"…","many":false,
              "target":"workflow/state_Engineering/Design","values":["Draft","InReview","Approved","Abandoned"]}],
  "example": {"database":"Engineering/Design","fields":{"Name":"…"}} }
```

## POST /api/entities[?dry_run=1]
Creates one entity in Fibery. Body:
```json
{ "database": "Engineering/Design",
  "fields": { "Name": "Snap points", "Parent": "1154", "Teams": ["Design - Customer Solutions"],
              "state": "Draft", "Description": "Markdown body" } }
```
- `database` is the full name. A field key is its full name or its last part (`Parent`, case-insensitive).
- Values: text, numbers, booleans, `YYYY-MM-DD` dates and RFC 3339 date-times as JSON values; rich text
  as a markdown string; a relation as a public id, a title or a uuid, and a list of those for a
  to-many field; a user as a name, email or uuid. A title must match exactly one entity in the
  local copy, ignoring case, spaces and punctuation.
- Every field is checked against the schema and the local copy before anything is sent. If any
  check fails the reply is `422` and nothing is written:
  ```json
  { "error": "2 problem(s); nothing was written. Fix these fields and send the request again.",
    "problems": [{"field":"state","problem":"\"Nope\" is not one of: Draft, InReview, Approved, Abandoned"},
                 {"field":"Name","problem":"is required: every entity needs a title"}],
    "contract": "/api/contract?db=Engineering/Design" }
  ```
- `?dry_run=1` runs the same checks and returns the Fibery commands it would send, without writing.
- Writing needs `VIBERY_WRITE_THROUGH=1`, as for documents; otherwise `403`.
- It sends one `/api/commands` batch (`fibery.entity/create`, `add-collection-items` per to-many
  field, then a query for the public id and document secrets), then `PUT`s each markdown field.
  `201 {"created": {"id","public_id","url"}}` on success. If the entity was created but a later step
  failed, the reply is `502` with `created` and `failed`, so the caller sets those fields on the
  new entity instead of creating it again.
- The new entity is not in the local copy until `scrape_fibery.py --update` and `vibery ingest`.

The UI shows **+ new child** on entities whose database has a single `Parent` field pointing at
itself (designs), which creates a child with just a name and opens it in Fibery.
