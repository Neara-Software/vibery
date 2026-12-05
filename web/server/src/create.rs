//! Create Fibery entities from a small JSON request, checked against the schema first.
//!
//! `POST /api/entities` takes `{"database": "Engineering/Design", "fields": {"Name": "…"}}`.
//! Every field is checked against `schema.json` and the local copy before anything is
//! sent. If any check fails, the reply lists every problem and nothing is written, so
//! the caller fixes those fields and sends the same request again.
//! `GET /api/contract?db=…` lists the fields a request may set and how to give each one.

use crate::api::AppState;
use crate::util::{format_uuid, parse_uuid};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const FIBERY: &str = "https://neara.fibery.io";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Text,
    Int,
    Decimal,
    Bool,
    Date,
    DateTime,
    Markdown,
    User,
    Ref,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Text => "a string",
            Kind::Int => "an integer",
            Kind::Decimal => "a number",
            Kind::Bool => "true or false",
            Kind::Date => "a date like \"2026-12-05\"",
            Kind::DateTime => "a date-time like \"2026-12-05T09:00:00Z\"",
            Kind::Markdown => "a markdown string",
            Kind::User => "a user's name, email or uuid",
            Kind::Ref => "an entity's public id, exact title or uuid",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub target: String,
    pub many: bool,
}

/// What a create request may set, per database.
#[derive(Default)]
pub struct Contracts {
    dbs: HashMap<String, Db>,
}

struct Db {
    title: Option<String>,
    writable: Vec<Field>,
    /// Fields that exist but are formulas, lookups, auto-links, synced or read-only.
    fixed: Vec<String>,
}

const SKIP_TARGETS: &[&str] = &["comments/comment", "Collaboration~Documents/Reference", "fibery/view"];

impl Contracts {
    pub fn load(data: &Path) -> anyhow::Result<Self> {
        let s: Value = serde_json::from_slice(&std::fs::read(data.join("schema.json"))?)?;
        let types = s["fibery/types"].as_array().cloned().unwrap_or_default();
        let names: std::collections::HashSet<&str> =
            types.iter().filter_map(|t| t["fibery/name"].as_str()).collect();
        let mut dbs = HashMap::new();
        for t in &types {
            let Some(db) = t["fibery/name"].as_str() else { continue };
            let mut d = Db { title: None, writable: vec![], fixed: vec![] };
            for f in t["fibery/fields"].as_array().into_iter().flatten() {
                let (Some(name), Some(ty)) = (f["fibery/name"].as_str(), f["fibery/type"].as_str()) else { continue };
                if f["fibery/deleted?"].as_bool() == Some(true) {
                    continue;
                }
                let meta = &f["fibery/meta"];
                let flag = |k: &str| meta[k].as_bool().unwrap_or(false);
                if flag("ui/title?") {
                    d.title = Some(name.to_string());
                }
                if name.starts_with("fibery/") {
                    continue;
                }
                let kind = match ty {
                    "fibery/text" | "fibery/url" | "fibery/email" => Kind::Text,
                    "fibery/int" => Kind::Int,
                    "fibery/decimal" => Kind::Decimal,
                    "fibery/bool" => Kind::Bool,
                    "fibery/date" => Kind::Date,
                    "fibery/date-time" => Kind::DateTime,
                    "Collaboration~Documents/Document" => Kind::Markdown,
                    "fibery/user" => Kind::User,
                    t if !t.starts_with("fibery/") && !SKIP_TARGETS.contains(&t) && names.contains(t) => Kind::Ref,
                    _ => continue,
                };
                let many = flag("fibery/collection?");
                let fixed = flag("fibery/readonly?")
                    || flag("formula/formula?")
                    || flag("formula/lookup?")
                    || flag("link-rule/link-rule?")
                    || flag("ui/hidden?")
                    || !meta["sync/field"].is_null()
                    || (many && !matches!(kind, Kind::User | Kind::Ref));
                if fixed {
                    d.fixed.push(name.to_string());
                } else {
                    d.writable.push(Field { name: name.to_string(), kind, target: ty.to_string(), many });
                }
            }
            dbs.insert(db.to_string(), d);
        }
        Ok(Contracts { dbs })
    }
}

fn short(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// A request key is a field's full name (`Engineering/Parent`) or its last part (`Parent`, `parent`).
fn find_field<'a>(d: &'a Db, key: &str) -> Result<&'a Field, String> {
    if let Some(f) = d.writable.iter().find(|f| f.name == key) {
        return Ok(f);
    }
    let k = key.to_lowercase();
    let hits: Vec<&Field> = d.writable.iter().filter(|f| short(&f.name).to_lowercase() == k).collect();
    match hits.len() {
        1 => Ok(hits[0]),
        0 if d.fixed.iter().any(|f| f == key || short(f).to_lowercase() == k) => {
            Err("is computed or read-only in Fibery, so it can't be set".into())
        }
        0 => Err(format!(
            "is not a field of this database. Fields you can set: {}",
            d.writable.iter().map(|f| short(&f.name)).collect::<Vec<_>>().join(", ")
        )),
        _ => Err(format!(
            "matches {} fields; use the full name: {}",
            hits.len(),
            hits.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// The local db index of a Fibery type, when its rows are in the local copy.
fn local_db(s: &AppState, ty: &str) -> Option<u32> {
    let i = s.eng.catalog.dbs.iter().position(|d| d.name == ty && d.file.is_some())?;
    Some(i as u32)
}

fn title_of_row(s: &AppState, db: u32, row: &Value) -> String {
    let d = &s.eng.catalog.dbs[db as usize];
    d.title_field
        .as_deref()
        .and_then(|t| row.get(t))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// Resolve one reference to an entity of `target`, from the local copy.
fn resolve_ref(s: &AppState, target: &str, v: &str, warnings: &mut Vec<String>) -> Result<u128, String> {
    let v = v.trim();
    let db = local_db(s, target);
    if v.len() == 36 {
        if let Some(id) = parse_uuid(v) {
            return match db {
                Some(db) if s.rows.get(id).is_some_and(|(_, d)| d == db) => Ok(id),
                Some(_) => Err(format!("no {target} with id {v} in the local copy")),
                None => {
                    warnings.push(format!("{v} was not checked: {target} is not in the local copy"));
                    Ok(id)
                }
            };
        }
    }
    let db = db.ok_or_else(|| format!("{target} is not in the local copy, so give the entity's uuid"))?;
    if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
        let pid = v.parse().map_err(|_| format!("bad public id {v}"))?;
        return s.rows.resolve_pid(db, pid).ok_or_else(|| format!("no {target} with public id {v}"));
    }
    // Titles match ignoring case, spaces and punctuation: "design customer solutions"
    // finds "Design - Customer Solutions". It must still match exactly one entity.
    let norm = |x: &str| x.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let want = norm(v);
    let mut exact = vec![];
    let mut near = vec![];
    for id in s.rows.ids_in(db) {
        let Some((row, _)) = s.rows.get(id) else { continue };
        let t = title_of_row(s, db, &row);
        let tl = norm(&t);
        if tl == want {
            exact.push((id, row));
        } else if !want.is_empty() && tl.contains(&want) && near.len() < 5 {
            near.push(t);
        }
    }
    let name = |row: &Value| {
        let pid = row["fibery/public-id"].as_str().unwrap_or("");
        format!("\"{}\" ({pid})", title_of_row(s, db, row))
    };
    match exact.len() {
        1 => Ok(exact[0].0),
        0 if s.eng.catalog.dbs[db as usize].is_enum => {
            let all: Vec<String> = s.rows.ids_in(db).filter_map(|id| Some(title_of_row(s, db, &s.rows.get(id)?.0))).collect();
            Err(format!("\"{v}\" is not one of: {}", all.join(", ")))
        }
        0 if near.is_empty() => Err(format!("no {target} titled \"{v}\"")),
        0 => Err(format!("no {target} titled \"{v}\"; close: {}", near.join(", "))),
        n => Err(format!(
            "{n} {target} entities are titled \"{v}\"; give one's public id: {}",
            exact.iter().take(5).map(|(_, r)| name(r)).collect::<Vec<_>>().join(", ")
        )),
    }
}

fn resolve_user(s: &AppState, v: &str) -> Result<u128, String> {
    let hits = s.eng.resolve_users(v);
    match hits.len() {
        1 => Ok(hits[0].0),
        0 => Err(format!("no user matches \"{v}\"")),
        n => Err(format!(
            "{n} users match \"{v}\"; give an email: {}",
            hits.iter().take(5).map(|(_, u)| format!("{} <{}>", u.name, u.email)).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// What the request becomes once every field checks out.
struct Plan {
    db: String,
    id: u128,
    entity: Map<String, Value>,
    collections: Vec<(String, Vec<u128>)>,
    docs: Vec<(String, String)>,
    warnings: Vec<String>,
}

fn check(s: &AppState, body: &Value) -> Result<Plan, (String, Vec<Value>)> {
    let bad = |field: &str, problem: String| json!({"field": field, "problem": problem});
    let db = body["database"].as_str().unwrap_or("").to_string();
    let Some(d) = s.contracts.dbs.get(&db) else {
        let close: Vec<String> = s.eng.catalog.resolve_db(&db).iter().take(5).map(|d| d.name.clone()).collect();
        let hint = if close.is_empty() { String::new() } else { format!(" Did you mean: {}?", close.join(", ")) };
        return Err((db.clone(), vec![bad("database", format!("needs a full database name such as \"Engineering/Design\".{hint}"))]));
    };
    let Some(fields) = body["fields"].as_object() else {
        return Err((db, vec![bad("fields", "needs an object of field names to values".into())]));
    };
    let mut p = Plan { db: db.clone(), id: new_uuid(), entity: Map::new(), collections: vec![], docs: vec![], warnings: vec![] };
    let mut problems = vec![];
    let mut seen = std::collections::HashSet::new();
    for (key, v) in fields {
        let f = match find_field(d, key) {
            Ok(f) => f,
            Err(e) => {
                problems.push(bad(key, e));
                continue;
            }
        };
        if !seen.insert(f.name.clone()) {
            problems.push(bad(key, format!("sets {} a second time", f.name)));
            continue;
        }
        let need = |what: &str| bad(key, format!("needs {what}, got {v}"));
        match f.kind {
            Kind::User | Kind::Ref => {
                let items: Vec<&str> = match (f.many, v) {
                    (false, Value::String(x)) => vec![x.as_str()],
                    (true, Value::Array(a)) if a.iter().all(|x| x.is_string()) => a.iter().filter_map(|x| x.as_str()).collect(),
                    (true, _) => {
                        problems.push(need(&format!("a list, each {}", f.kind.label())));
                        continue;
                    }
                    (false, _) => {
                        problems.push(need(f.kind.label()));
                        continue;
                    }
                };
                let mut ids = vec![];
                for it in items {
                    let r = if f.kind == Kind::User { resolve_user(s, it) } else { resolve_ref(s, &f.target, it, &mut p.warnings) };
                    match r {
                        Ok(id) => ids.push(id),
                        Err(e) => problems.push(bad(key, e)),
                    }
                }
                if f.many {
                    p.collections.push((f.name.clone(), ids));
                } else if let Some(id) = ids.first() {
                    p.entity.insert(f.name.clone(), json!({"fibery/id": format_uuid(*id)}));
                }
            }
            Kind::Markdown => match v.as_str() {
                Some(md) => p.docs.push((f.name.clone(), md.to_string())),
                None => problems.push(need("a markdown string")),
            },
            Kind::Text if v.is_string() => {
                p.entity.insert(f.name.clone(), v.clone());
            }
            Kind::Int if v.is_i64() => {
                p.entity.insert(f.name.clone(), v.clone());
            }
            Kind::Decimal if v.is_number() => {
                p.entity.insert(f.name.clone(), v.clone());
            }
            Kind::Bool if v.is_boolean() => {
                p.entity.insert(f.name.clone(), v.clone());
            }
            Kind::Date if v.as_str().is_some_and(is_date) => {
                p.entity.insert(f.name.clone(), v.clone());
            }
            Kind::DateTime
                if v.as_str().is_some_and(|x| {
                    time::OffsetDateTime::parse(x, &time::format_description::well_known::Rfc3339).is_ok()
                }) =>
            {
                p.entity.insert(f.name.clone(), v.clone());
            }
            k => problems.push(need(k.label())),
        }
    }
    if let Some(t) = d.title.as_deref().filter(|t| d.writable.iter().any(|f| f.name == *t)) {
        if !seen.contains(t) {
            problems.push(bad(short(t), "is required: every entity needs a title".into()));
        } else if p.entity.get(t).and_then(|v| v.as_str()).is_some_and(|x| x.trim().is_empty()) {
            problems.push(bad(short(t), "can't be empty".into()));
        }
    }
    if problems.is_empty() {
        p.entity.insert("fibery/id".into(), json!(format_uuid(p.id)));
        Ok(p)
    } else {
        Err((db, problems))
    }
}

fn is_date(x: &str) -> bool {
    time::Date::parse(x, time::macros::format_description!("[year]-[month]-[day]")).is_ok()
}

fn new_uuid() -> u128 {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).expect("read /dev/urandom");
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    u128::from_be_bytes(b)
}

fn commands(p: &Plan) -> Vec<Value> {
    let id = format_uuid(p.id);
    let mut cmds = vec![json!({"command": "fibery.entity/create", "args": {"type": p.db, "entity": p.entity}})];
    for (field, ids) in p.collections.iter().filter(|c| !c.1.is_empty()) {
        cmds.push(json!({"command": "fibery.entity/add-collection-items", "args": {
            "type": p.db, "field": field, "entity": {"fibery/id": id},
            "items": ids.iter().map(|i| json!({"fibery/id": format_uuid(*i)})).collect::<Vec<_>>()}}));
    }
    let mut select = vec![json!("fibery/public-id")];
    for (field, _) in &p.docs {
        select.push(json!({ field: ["Collaboration~Documents/secret"] }));
    }
    cmds.push(json!({"command": "fibery.entity/query", "args": {
        "query": {"q/from": p.db, "q/select": select, "q/where": ["=", ["fibery/id"], "$id"], "q/limit": 1},
        "params": {"$id": id}}}));
    cmds
}

fn reply(code: StatusCode, v: Value) -> Response {
    (code, Json(v)).into_response()
}

#[derive(Deserialize)]
pub struct CreateQ {
    dry_run: Option<String>,
}

pub async fn create(State(s): State<Arc<AppState>>, Query(q): Query<CreateQ>, Json(body): Json<Value>) -> Response {
    let dry = q.dry_run.as_deref().is_some_and(|v| v != "0" && v != "false");
    let s2 = s.clone();
    let checked = tokio::task::spawn_blocking(move || check(&s2, &body)).await.expect("check panicked");
    let p = match checked {
        Ok(p) => p,
        Err((db, problems)) => {
            return reply(StatusCode::UNPROCESSABLE_ENTITY, json!({
                "error": format!("{} problem(s); nothing was written. Fix these fields and send the request again.", problems.len()),
                "problems": problems,
                "contract": format!("/api/contract?db={db}"),
            }))
        }
    };
    let cmds = commands(&p);
    if dry {
        return reply(StatusCode::OK, json!({"dry_run": true, "commands": cmds,
            "documents": p.docs.iter().map(|(f, md)| json!({"field": f, "chars": md.len()})).collect::<Vec<_>>(),
            "warnings": p.warnings}));
    }
    if std::env::var("VIBERY_WRITE_THROUGH").as_deref() != Ok("1") {
        return reply(StatusCode::FORBIDDEN, json!({"error": "write-through is off. Start the server with VIBERY_WRITE_THROUGH=1, or add ?dry_run=1 to check the request without writing."}));
    }
    let Some(key) = s.api_key.clone() else {
        return reply(StatusCode::FORBIDDEN, json!({"error": "no Fibery API key: set FIBERY_API_KEY or ~/.config/fibery/token"}));
    };
    let auth = format!("Token {key}");
    let sent = s.http.post(format!("{FIBERY}/api/commands")).header("Authorization", &auth).json(&cmds).send().await;
    let results: Vec<Value> = match sent {
        Ok(r) if r.status().is_success() => r.json().await.unwrap_or_default(),
        Ok(r) => {
            let code = r.status();
            let text = r.text().await.unwrap_or_default();
            return reply(StatusCode::BAD_GATEWAY, json!({"error": format!("Fibery answered {code}; nothing was created"), "fibery": text}));
        }
        Err(e) => return reply(StatusCode::BAD_GATEWAY, json!({"error": format!("could not reach Fibery: {e}")})),
    };
    let ok = |i: usize| results.get(i).is_some_and(|r| r["success"].as_bool() == Some(true));
    if !ok(0) {
        return reply(StatusCode::BAD_GATEWAY, json!({"error": "Fibery refused the create; nothing was created",
            "fibery": results.first().map(|r| r["result"].clone())}));
    }
    let id = format_uuid(p.id);
    let mut failed = vec![];
    let n_coll = p.collections.iter().filter(|c| !c.1.is_empty()).count();
    for (i, (field, _)) in p.collections.iter().filter(|c| !c.1.is_empty()).enumerate() {
        if !ok(1 + i) {
            failed.push(json!({"field": field, "error": results.get(1 + i).map(|r| r["result"].clone())}));
        }
    }
    let row = results.get(1 + n_coll).and_then(|r| r["result"].get(0)).cloned().unwrap_or(Value::Null);
    let pid = row["fibery/public-id"].as_str().unwrap_or("").to_string();
    for (field, md) in &p.docs {
        let secret = row[field]["Collaboration~Documents/secret"].as_str().unwrap_or("").to_string();
        let r = if secret.is_empty() {
            Err("Fibery returned no document for this field".to_string())
        } else {
            match s.http.put(format!("{FIBERY}/api/documents/{secret}?format=md")).header("Authorization", &auth)
                .json(&json!({"content": md})).send().await
            {
                Ok(r) if r.status().is_success() => Ok(()),
                Ok(r) => Err(format!("Fibery answered {}", r.status())),
                Err(e) => Err(e.to_string()),
            }
        };
        if let Err(e) = r {
            failed.push(json!({"field": field, "error": e, "retry": format!("PUT /api/doc/{secret} with {{\"markdown\": …}}")}));
        }
    }
    let url = format!("{FIBERY}/{}/{}-{pid}", p.db.replace(' ', "_"), slug(p.entity.get(s.contracts.dbs[&p.db].title.as_deref().unwrap_or("")).and_then(|v| v.as_str()).unwrap_or("")));
    let created = json!({"id": id, "public_id": pid, "url": url});
    if !failed.is_empty() {
        return reply(StatusCode::BAD_GATEWAY, json!({"error": format!("created {url}, but {} field(s) were not set. Don't create it again; set these on the new entity.", failed.len()),
            "created": created, "failed": failed}));
    }
    reply(StatusCode::CREATED, json!({"created": created, "warnings": p.warnings,
        "note": "Not in the local copy until scrape_fibery.py --update and vibery ingest."}))
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

#[derive(Deserialize)]
pub struct ContractQ {
    db: String,
}

pub async fn contract(State(s): State<Arc<AppState>>, Query(q): Query<ContractQ>) -> Response {
    let Some(d) = s.contracts.dbs.get(&q.db) else {
        return reply(StatusCode::NOT_FOUND, json!({"error": format!("no database named \"{}\"", q.db)}));
    };
    let s2 = s.clone();
    let db = q.db.clone();
    let fields: Vec<Value> = tokio::task::spawn_blocking(move || {
        let d = &s2.contracts.dbs[&db];
        d.writable
            .iter()
            .map(|f| {
                let mut o = json!({"name": f.name, "key": short(&f.name), "type": f.kind.label(), "many": f.many});
                if f.kind == Kind::Ref {
                    o["target"] = json!(f.target);
                    // Small option tables (states, single-selects): list the labels.
                    if let Some(tdb) = local_db(&s2, &f.target).filter(|t| s2.eng.catalog.dbs[*t as usize].is_enum) {
                        let labels: Vec<String> =
                            s2.rows.ids_in(tdb).filter_map(|id| Some(title_of_row(&s2, tdb, &s2.rows.get(id)?.0))).collect();
                        o["values"] = json!(labels);
                    }
                }
                o
            })
            .collect()
    })
    .await
    .unwrap_or_default();
    let title = d.title.as_deref().map(short).unwrap_or("Name");
    reply(StatusCode::OK, json!({
        "database": q.db, "title": d.title, "fields": fields,
        "example": {"database": q.db, "fields": {title: "…"}},
        "usage": "POST /api/entities with this shape. Add ?dry_run=1 to check without writing.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contracts() -> Contracts {
        let schema = json!({"fibery/types": [
            {"fibery/name": "Engineering/Design", "fibery/fields": [
                {"fibery/name": "fibery/id", "fibery/type": "fibery/uuid", "fibery/meta": {}},
                {"fibery/name": "Engineering/Name", "fibery/type": "fibery/text", "fibery/meta": {"ui/title?": true}},
                {"fibery/name": "Engineering/Parent", "fibery/type": "Engineering/Design", "fibery/meta": {"fibery/relation": "r"}},
                {"fibery/name": "Engineering/Order", "fibery/type": "fibery/int", "fibery/meta": {"formula/formula?": true}},
                {"fibery/name": "Engineering/Old", "fibery/type": "fibery/int", "fibery/meta": {}, "fibery/deleted?": true},
                {"fibery/name": "Engineering/Teams", "fibery/type": "Company/Team", "fibery/meta": {"fibery/collection?": true}},
                {"fibery/name": "Shared/Teams", "fibery/type": "Company/Team", "fibery/meta": {"fibery/collection?": true}},
                {"fibery/name": "Engineering/Description", "fibery/type": "Collaboration~Documents/Document", "fibery/meta": {}},
                {"fibery/name": "comments/comments", "fibery/type": "comments/comment", "fibery/meta": {"fibery/collection?": true}}]},
            {"fibery/name": "Company/Team", "fibery/fields": []},
            {"fibery/name": "comments/comment", "fibery/fields": []}]});
        let dir = std::env::temp_dir().join(format!("vibery-contract-{}", format_uuid(new_uuid())));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("schema.json"), schema.to_string()).unwrap();
        Contracts::load(&dir).unwrap()
    }

    #[test]
    fn contract_keeps_only_settable_fields() {
        let c = contracts();
        let d = &c.dbs["Engineering/Design"];
        let names: Vec<&str> = d.writable.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Engineering/Name", "Engineering/Parent", "Engineering/Teams", "Shared/Teams", "Engineering/Description"]);
        assert_eq!(d.title.as_deref(), Some("Engineering/Name"));
        assert_eq!(d.fixed, ["Engineering/Order"]);
        let parent = d.writable.iter().find(|f| f.name == "Engineering/Parent").unwrap();
        assert_eq!((parent.kind, parent.many, parent.target.as_str()), (Kind::Ref, false, "Engineering/Design"));
    }

    #[test]
    fn field_keys_match_full_or_short_name() {
        let c = contracts();
        let d = &c.dbs["Engineering/Design"];
        assert_eq!(find_field(d, "parent").unwrap().name, "Engineering/Parent");
        assert_eq!(find_field(d, "Shared/Teams").unwrap().name, "Shared/Teams");
        assert!(find_field(d, "Teams").unwrap_err().contains("use the full name"));
        assert!(find_field(d, "Order").unwrap_err().contains("computed or read-only"));
        assert!(find_field(d, "Parnt").unwrap_err().contains("Fields you can set: Name, Parent"));
        assert!(find_field(d, "Old").unwrap_err().contains("is not a field"));
    }

    #[test]
    fn dates_are_strict() {
        assert!(is_date("2026-12-05"));
        assert!(!is_date("5 Dec"));
        assert!(!is_date("2026-13-01"));
    }
}
