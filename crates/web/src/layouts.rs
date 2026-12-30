use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Answer, ApiError, App};
use alerts::Messenger;
use engine::OrderPort;

pub const CAP: usize = 20;
pub const BODY_MAX: usize = 64 * 1024;
pub const MARKS_MAX: usize = 4 * 1024;
pub const DESC_MAX: usize = 140;
pub const TRACKS_MAX: usize = 6;
pub const AREAS_MAX: usize = 24;
pub const TABS_MAX: usize = 8;
pub const PANELS_MAX: usize = 24;
pub const VERSION: i64 = 2;
pub const PANEL_TYPES: &[&str] = &[
    "watchlist",
    "books",
    "chart",
    "orders",
    "news",
    "askj",
    "level2",
    "trade",
    "bots",
    "orderentry",
    "quotes",
];
pub const MANY_PANELS: &[&str] = &["chart", "level2", "trade", "watchlist", "quotes"];
pub const BUILT_INS: &[&str] = &[
    "MAIN",
    "READ",
    "DESK",
    "DUAL DESK",
    "TRADE",
    "DAY",
    "SWING",
    "CHARTS 2x2",
    "CHARTS 3x3",
    "WATCHLISTS",
    "ACCOUNT",
    "RESEARCH",
    "STOCK 1",
    "STOCK 2",
    "STOCK 3",
    "ORDER",
    "DAY TRADE",
    "STOCK",
];
pub const ALWAYS_SHOWN: &[&str] = &["MAIN", "DESK"];
const LINKS: &[&str] = &["desk", "none", "1", "2", "3", "4", "5", "6"];

fn plain_text(s: &str) -> bool {
    let invisible =
        |c: char| matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF);
    !s.chars().any(|c| c.is_control() || invisible(c))
}

/// `kept`: the layouts saved so far. One saved before a built-in of its name came is still its owner's.
pub fn name_problem(name: &str, kept: &[String]) -> Option<String> {
    let n = name.chars().count();
    if n == 0 || n > 30 || name.trim() != name {
        return Some("a name is 1 to 30 characters, with no space at either end".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-')
    {
        return Some("a name has only letters, digits, spaces and dashes".into());
    }
    let is_name = |b: &str| b.eq_ignore_ascii_case(name);
    if BUILT_INS.iter().any(|b| is_name(b)) && !kept.iter().any(|k| is_name(k)) {
        return Some(format!(
            "{name} is a built-in layout: it cannot be saved over, renamed or deleted"
        ));
    }
    None
}

fn track_ok(v: &Value) -> bool {
    let Some(s) = v.as_str() else { return false };
    let (num, unit) = if let Some(x) = s.strip_suffix("fr") {
        (x, "fr")
    } else if let Some(x) = s.strip_suffix("px") {
        (x, "px")
    } else {
        return false;
    };
    let Ok(n) = num.parse::<f64>() else {
        return false;
    };
    n.is_finite()
        && !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit() || c == '.')
        && match unit {
            "fr" => n > 0.0 && n <= 100.0,
            _ => (40.0..=4000.0).contains(&n),
        }
}

fn clean_state(panel: &str, raw: Option<&Value>) -> Result<Value, String> {
    let Some(v) = raw else {
        return Ok(json!({}));
    };
    let Some(obj) = v.as_object() else {
        return Err("its state is an object".into());
    };
    let mut out = Map::new();
    for (k, val) in obj {
        if panel == "chart" && k == "settings" {
            if val.is_null() {
                continue;
            }
            let problems = super::chart_settings::partial_problems(val);
            if !problems.is_empty() {
                return Err(problems.join("; "));
            }
        }
        out.insert(k.clone(), val.clone());
    }
    Ok(Value::Object(out))
}

fn read_tab(
    t: &Value,
    label: &str,
    tab_idx: usize,
    counts: &mut BTreeMap<String, usize>,
    out_problems: &mut Vec<String>,
) -> Option<Value> {
    let Some(obj) = t.as_object() else {
        out_problems.push(format!("{label}: tab {} is an object", tab_idx + 1));
        return None;
    };
    let panel = obj.get("panel").and_then(Value::as_str).unwrap_or("");
    if !PANEL_TYPES.contains(&panel) {
        out_problems.push(format!(
            "{label}: \"{}\" is not a panel type",
            panel.chars().take(20).collect::<String>()
        ));
        return None;
    }
    *counts.entry(panel.to_string()).or_insert(0usize) += 1;
    let link = obj.get("link").and_then(Value::as_str).unwrap_or("desk");
    if !LINKS.contains(&link) {
        out_problems.push(format!("{label}: a link is desk, none, or 1 to 6"));
        return None;
    }
    let state = match clean_state(panel, obj.get("state")) {
        Ok(s) => s,
        Err(why) => {
            out_problems.push(format!("{label}: {why}"));
            return None;
        }
    };
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| {
            !s.is_empty()
                && s.chars().count() <= 16
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
        .map(str::to_string)
        .unwrap_or_else(|| format!("t{}", tab_idx + 1));
    Some(json!({
        "id": id,
        "panel": panel,
        "link": link,
        "state": state,
    }))
}

pub fn read_layout(body: &Value) -> Result<Value, Vec<String>> {
    let mut out = vec![];
    let size = body.to_string().chars().count();
    if size > BODY_MAX {
        out.push(format!("a layout is at most {} KB", BODY_MAX / 1024));
    }
    let Some(o) = body.as_object() else {
        out.push("a layout is a JSON object".into());
        return Err(out);
    };
    let ver = o.get("version").and_then(Value::as_i64);
    match ver {
        Some(1 | 2) => {}
        Some(v) if v > VERSION => out.push(format!(
            "version {v} is newer than this program reads ({VERSION})"
        )),
        _ => out.push(format!("the version is 1 or {VERSION}")),
    }
    let mut description: Option<String> = None;
    if let Some(d) = o.get("description") {
        match d.as_str() {
            Some(s) if s.chars().count() <= DESC_MAX && plain_text(s) => {
                if !s.is_empty() {
                    description = Some(s.to_string());
                }
            }
            _ => out.push(format!(
                "the description is plain text of at most {DESC_MAX} characters"
            )),
        }
    }
    let mut locked = false;
    if let Some(lk) = o.get("locked") {
        match lk.as_bool() {
            Some(b) => locked = b,
            None => out.push("locked is true or false".into()),
        }
    }
    let mut dims = [0usize; 2];
    for (i, k) in ["cols", "rows"].into_iter().enumerate() {
        match o.get(k).and_then(Value::as_array) {
            Some(t) if (1..=TRACKS_MAX).contains(&t.len()) && t.iter().all(track_ok) => {
                dims[i] = t.len()
            }
            _ => out.push(format!(
                "{k}: 1 to {TRACKS_MAX} sizes, each like 1fr or 250px"
            )),
        }
    }
    let Some(areas) = o.get("areas").and_then(Value::as_array) else {
        out.push("areas: a list of panels".into());
        return Err(out);
    };
    if areas.is_empty() || areas.len() > AREAS_MAX {
        out.push(format!("areas: 1 to {AREAS_MAX} areas"));
    }
    let mut taken = HashSet::new();
    let mut counts = BTreeMap::new();
    let mut total_panels = 0usize;
    let mut norm_areas = Vec::with_capacity(areas.len());

    for (i, a) in areas.iter().enumerate() {
        let n = i + 1;
        let label = format!("panel {n}");
        let Some(ao) = a.as_object() else {
            out.push(format!("{label}: an area is an object"));
            continue;
        };
        let at = |k: &str| ao.get(k).and_then(Value::as_u64).map(|v| v as usize);
        let (c, r) = (at("col"), at("row"));
        let (cs, rs) = (
            match ao.get("colSpan") {
                None => Some(1),
                Some(v) => v.as_u64().map(|x| x as usize),
            },
            match ao.get("rowSpan") {
                None => Some(1),
                Some(v) => v.as_u64().map(|x| x as usize),
            },
        );
        let fits = matches!((c, r, cs, rs), (Some(c), Some(r), Some(cs), Some(rs))
            if c >= 1 && r >= 1 && cs >= 1 && rs >= 1
                && c.checked_add(cs - 1).is_some_and(|e| e <= dims[0])
                && r.checked_add(rs - 1).is_some_and(|e| e <= dims[1]));
        if !fits && dims[0] > 0 && dims[1] > 0 {
            out.push(format!("{label}: its place is outside the grid"));
        } else if let (Some(c), Some(r), Some(cs), Some(rs)) = (c, r, cs, rs)
            && dims[0] > 0
            && dims[1] > 0
        {
            let mut overlap = false;
            for col in c..c + cs {
                for row in r..r + rs {
                    if !taken.insert((col, row)) {
                        overlap = true;
                    }
                }
            }
            if overlap {
                out.push(format!("{label}: sits over another"));
            }
        }

        let (tabs_val, active_idx) = if ver == Some(1) && !ao.contains_key("tabs") {
            let one = read_tab(a, &label, 0, &mut counts, &mut out);
            total_panels += 1;
            (one.into_iter().collect::<Vec<_>>(), 0usize)
        } else {
            match ao.get("tabs").and_then(Value::as_array) {
                Some(raw_tabs) if (1..=TABS_MAX).contains(&raw_tabs.len()) => {
                    total_panels += raw_tabs.len();
                    let active = match ao.get("active") {
                        None => Some(0usize),
                        Some(v) => v
                            .as_u64()
                            .map(|x| x as usize)
                            .filter(|&x| x < raw_tabs.len()),
                    };
                    if active.is_none() {
                        out.push(format!("{label}: active tab is outside its tabs"));
                    }
                    let mut built = Vec::with_capacity(raw_tabs.len());
                    for (ti, rt) in raw_tabs.iter().enumerate() {
                        if let Some(tv) = read_tab(rt, &label, ti, &mut counts, &mut out) {
                            built.push(tv);
                        }
                    }
                    (built, active.unwrap_or(0))
                }
                Some(_) => {
                    out.push(format!("{label}: 1 to {TABS_MAX} tabs per area"));
                    (vec![], 0)
                }
                None if ver == Some(1) => {
                    out.push(format!("{label}: tabs is a list"));
                    (vec![], 0)
                }
                None => {
                    out.push(format!("{label}: tabs is a list of 1 to {TABS_MAX} panels"));
                    (vec![], 0)
                }
            }
        };

        if let (Some(c), Some(r), Some(cs), Some(rs)) = (c, r, cs, rs)
            && !tabs_val.is_empty()
            && active_idx < tabs_val.len()
        {
            let act = &tabs_val[active_idx];
            norm_areas.push(json!({
                "id": format!("a{n}"),
                "col": c,
                "row": r,
                "colSpan": cs,
                "rowSpan": rs,
                "tabs": tabs_val,
                "active": active_idx,
                "panel": act["panel"],
                "link": act["link"],
                "state": act["state"],
            }));
        }
    }

    if total_panels > PANELS_MAX {
        out.push(format!("at most {PANELS_MAX} panels in one layout"));
    }
    for (p, n) in counts {
        if !MANY_PANELS.contains(&p.as_str()) && n > 1 {
            out.push(format!("{p} is on a layout once at most"));
        }
    }
    if !out.is_empty() {
        return Err(out);
    }

    let mut doc = Map::new();
    doc.insert("version".into(), json!(VERSION));
    if let Some(d) = description {
        doc.insert("description".into(), json!(d));
    }
    if locked {
        doc.insert("locked".into(), json!(true));
    }
    doc.insert("cols".into(), o["cols"].clone());
    doc.insert("rows".into(), o["rows"].clone());
    doc.insert("areas".into(), Value::Array(norm_areas));
    let normalized = Value::Object(doc);
    if normalized.to_string().chars().count() > BODY_MAX {
        return Err(vec![format!(
            "a layout is at most {} KB after v2 normalization",
            BODY_MAX / 1024
        )]);
    }
    Ok(normalized)
}

/// The layout as version 2 JSON, refused when that is larger than `BODY_MAX`.
pub fn normalized_json_for_save(body: &Value) -> Result<String, String> {
    let normalized = read_layout(body).map_err(|p| p.join("; "))?;
    Ok(normalized.to_string())
}

pub fn body_problems(body: &Value) -> Vec<String> {
    read_layout(body).err().unwrap_or_default()
}

pub fn marks_problems(marks: &Value, known: &[String]) -> Vec<String> {
    let mut out = vec![];
    if marks.to_string().chars().count() > MARKS_MAX {
        out.push(format!(
            "the list's marks are at most {} KB",
            MARKS_MAX / 1024
        ));
    }
    let Some(o) = marks.as_object() else {
        return vec!["the marks are a JSON object".into()];
    };
    for k in o.keys() {
        if k != "starred" && k != "hidden" {
            out.push(format!(
                "\"{}\" is not a mark: starred or hidden",
                k.chars().take(20).collect::<String>()
            ));
        }
    }
    for k in ["starred", "hidden"] {
        let Some(list) = o.get(k).and_then(Value::as_array) else {
            out.push(format!("{k}: a list of names"));
            continue;
        };
        for v in list {
            let ok = v.as_str().is_some_and(|n| {
                BUILT_INS.iter().any(|b| b.eq_ignore_ascii_case(n))
                    || known.iter().any(|s| s.eq_ignore_ascii_case(n))
            });
            if !ok {
                out.push(format!("{k}: only the names of layouts kept"));
                break;
            }
        }
    }
    for shown in ALWAYS_SHOWN {
        if o.get("hidden").and_then(Value::as_array).is_some_and(|l| {
            l.iter()
                .any(|v| v.as_str().is_some_and(|n| n.eq_ignore_ascii_case(shown)))
        }) {
            out.push(format!("{shown} is always shown"));
        }
    }
    out
}

fn to_json(r: &store::LayoutRow) -> Value {
    let parsed = serde_json::from_str::<Value>(&r.body).unwrap_or(Value::Null);
    let body = read_layout(&parsed).unwrap_or(parsed);
    json!({
        "name": r.name,
        "version": r.version,
        "body": body,
        "created_at": r.created_at,
        "updated_at": r.updated_at,
        "src": format!("table layouts, row id={}", r.id),
    })
}

fn refused(e: anyhow::Error) -> ApiError {
    eprintln!("screen: refused: {e:#}");
    ApiError::bad(e.to_string())
}

fn marks_of(app_marks: Option<String>) -> Value {
    app_marks
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({"starred": [], "hidden": []}))
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let rows = app.store().layouts()?;
    Ok(Json(json!({
        "layouts": rows.iter().map(to_json).collect::<Vec<_>>(),
        "marks": marks_of(app.store().layout_marks()?),
        "version": VERSION,
        "cap": CAP,
        "body_max": BODY_MAX,
        "tracks_max": TRACKS_MAX,
        "areas_max": AREAS_MAX,
        "tabs_max": TABS_MAX,
        "panels_max": PANELS_MAX,
        "panel_types": PANEL_TYPES,
        "src": "table layouts (not deleted); table layout_marks",
    })))
}

pub async fn one<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Answer {
    app.require(&headers)?;
    match app.store().layout(&name)? {
        Some(r) => Ok(Json(json!({"layout": to_json(&r)}))),
        None => Err(ApiError::bad(format!("no saved layout named {name}"))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveBody {
    name: String,
    body: Value,
}

fn kept_names<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Result<Vec<String>, ApiError> {
    Ok(app.store().layouts()?.into_iter().map(|r| r.name).collect())
}

pub async fn save<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<SaveBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not a layout: {}", e.body_text())))?;
    if let Some(p) = name_problem(&b.name, &kept_names(&app)?) {
        return Err(ApiError::bad(p));
    }
    let serialized = normalized_json_for_save(&b.body).map_err(ApiError::bad)?;
    let row = app
        .store()
        .layout_save(&b.name, VERSION, &serialized, CAP)
        .map_err(refused)?;
    app.log("/api/layouts", peer, &format!("saved layout {}", row.id));
    Ok(Json(json!({"layout": to_json(&row)})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameBody {
    to: String,
}

pub async fn rename<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(name): Path<String>,
    body: Result<Json<RenameBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not a new name: {}", e.body_text())))?;
    let kept = kept_names(&app)?;
    for n in [&name, &b.to] {
        if let Some(p) = name_problem(n, &kept) {
            return Err(ApiError::bad(p));
        }
    }
    let row = app.store().layout_rename(&name, &b.to).map_err(refused)?;
    app.log(
        "/api/layouts/{name}/rename",
        peer,
        &format!("renamed layout {}", row.id),
    );
    Ok(Json(json!({"layout": to_json(&row)})))
}

pub async fn delete<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Answer {
    app.require(&headers)?;
    if let Some(p) = name_problem(&name, &kept_names(&app)?) {
        return Err(ApiError::bad(p));
    }
    app.store().layout_delete(&name).map_err(refused)?;
    app.log("/api/layouts/{name}/delete", peer, "deleted a layout");
    Ok(Json(json!({"deleted": true, "name": name})))
}

pub async fn marks<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(json!({
        "marks": marks_of(app.store().layout_marks()?),
        "src": "table layout_marks",
    })))
}

pub async fn set_marks<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not the marks: {}", e.body_text())))?;
    let known = kept_names(&app)?;
    let p = marks_problems(&b, &known);
    if !p.is_empty() {
        return Err(ApiError::bad(p.join("; ")));
    }
    app.store().set_layout_marks(&b.to_string())?;
    app.log("/api/layout-marks", peer, "set the layout list's marks");
    Ok(Json(json!({"marks": b})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(areas: Value) -> Value {
        json!({"version": 1, "cols": ["250px", "1fr"], "rows": ["1fr", "1fr"], "areas": areas})
    }
    fn chart(col: u64, row: u64) -> Value {
        json!({"id": "a", "panel": "chart", "col": col, "row": row, "link": "1"})
    }

    #[test]
    fn a_layout_is_checked_here_whatever_the_screen_sends() {
        let v1 = doc(json!([
            {"id": "a", "panel": "chart", "col": 1, "row": 1, "link": "1", "state": {"symbol": "NVDA", "settings": {"wickUp": "#5fd38d"}}},
            {"panel": "news", "col": 2, "row": 1, "rowSpan": 2}
        ]));
        let norm = read_layout(&v1).expect("valid v1");
        assert_eq!(norm["version"], 2);
        assert_eq!(norm["areas"][0]["tabs"].as_array().unwrap().len(), 1);
        assert_eq!(norm["areas"][0]["active"], 0);
        assert_eq!(
            norm["areas"][0]["tabs"][0]["state"]["settings"],
            json!({"wickUp": "#5fd38d"})
        );

        let v2 = json!({
            "version": 2,
            "locked": true,
            "cols": ["1fr", "1fr"],
            "rows": ["1fr"],
            "areas": [
                {
                    "id": "a1", "col": 1, "row": 1, "active": 1,
                    "tabs": [
                        {"id": "t1", "panel": "chart", "link": "1", "state": {"symbol": "SPY"}},
                        {"id": "t2", "panel": "news", "link": "1", "state": {"filter": "mine"}}
                    ]
                },
                {
                    "id": "a2", "col": 2, "row": 1, "active": 0,
                    "tabs": [{"id": "t1", "panel": "watchlist", "link": "1", "state": {"list": 1}}]
                }
            ]
        });
        let norm2 = read_layout(&v2).expect("valid v2");
        assert_eq!(norm2["version"], 2);
        assert_eq!(norm2["locked"], true);
        assert_eq!(norm2["areas"][0]["active"], 1);
        assert_eq!(norm2["areas"][0]["tabs"].as_array().unwrap().len(), 2);

        assert!(!body_problems(&json!("x")).is_empty());
        let mut zero = doc(json!([chart(1, 1)]));
        zero["version"] = json!(0);
        assert!(!body_problems(&zero).is_empty());
        let mut newer = doc(json!([chart(1, 1)]));
        newer["version"] = json!(3);
        assert!(body_problems(&newer)[0].contains("newer"));
        assert!(
            !body_problems(&doc(
                json!([{"panel": "unknown_panel", "col": 1, "row": 1}])
            ))
            .is_empty()
        );
        assert!(
            !body_problems(&doc(json!([chart(3, 1)]))).is_empty(),
            "outside the grid"
        );
        assert!(
            !body_problems(&doc(json!([chart(1, 1), chart(1, 1)]))).is_empty(),
            "overlap refused"
        );
        assert!(!body_problems(&doc(json!([{"panel": "news", "col": 1, "row": 1}, {"panel": "news", "col": 2, "row": 1}]))).is_empty());
        let mut d = doc(json!([chart(1, 1)]));
        d["description"] = json!("x".repeat(141));
        assert!(!body_problems(&d).is_empty());
        d["description"] = json!("<b>bold</b> is only text");
        assert!(body_problems(&d).is_empty());
        d["description"] = json!("a\u{202E}b");
        assert!(!body_problems(&d).is_empty());
        d["cols"] = json!(["1fr; color: red"]);
        assert!(!body_problems(&d).is_empty());

        let eleven = json!({"version": 1, "cols": vec!["1fr"; 6], "rows": vec!["1fr"; 2],
            "areas": (0..11).map(|i| chart(i % 6 + 1, i / 6 + 1)).collect::<Vec<_>>()});
        assert!(body_problems(&eleven).is_empty());

        let nine_tabs = json!({
            "version": 2, "cols": ["1fr"], "rows": ["1fr"],
            "areas": [{
                "col": 1, "row": 1, "active": 0,
                "tabs": (0..=TABS_MAX).map(|_| json!({"panel": "chart", "link": "1", "state": {}})).collect::<Vec<_>>()
            }]
        });
        assert!(
            body_problems(&nine_tabs)
                .iter()
                .any(|p| p.contains("8 tabs"))
        );

        let too_many_panels = json!({
            "version": 2, "cols": vec!["1fr"; 5], "rows": ["1fr"],
            "areas": (0..5).map(|i| json!({
                "col": i + 1, "row": 1, "active": 0,
                "tabs": (0..5).map(|_| json!({"panel": "chart", "link": "1", "state": {}})).collect::<Vec<_>>()
            })).collect::<Vec<_>>()
        });
        assert!(
            body_problems(&too_many_panels)
                .iter()
                .any(|p| p.contains("24 panels"))
        );

        let mut big = doc(json!([chart(1, 1)]));
        big["description"] = json!("x");
        big["pad"] = json!("y".repeat(BODY_MAX));
        assert!(body_problems(&big).iter().any(|p| p.contains("KB")));

        let ok_override = doc(json!([{
            "id": "a", "panel": "chart", "col": 1, "row": 1, "link": "1",
            "state": {"symbol": "SPY", "settings": {"appearance": {"background": "#0b0d10"}, "axis": {"scaleMode": "logarithmic"}}}
        }]));
        assert!(body_problems(&ok_override).is_empty());

        let bad_override = doc(json!([{
            "id": "a", "panel": "chart", "col": 1, "row": 1, "link": "1",
            "state": {"symbol": "SPY", "settings": {"appearance": {"background": "#ffffff"}}}
        }]));
        assert!(
            body_problems(&bad_override)
                .iter()
                .any(|p| p.contains("allowlisted background colour"))
        );
    }

    #[test]
    fn a_place_at_the_ends_of_the_numbers_is_outside_the_grid() {
        let far = u64::MAX;
        for (k, v) in [
            ("col", far),
            ("row", far),
            ("colSpan", far),
            ("rowSpan", far),
            ("colSpan", far - 1),
            ("col", 0),
            ("colSpan", 0),
        ] {
            let mut a = chart(1, 1);
            a[k] = json!(v);
            let p = body_problems(&doc(json!([a])));
            assert!(
                p.iter().any(|x| x.contains("outside the grid")),
                "{k}={v}: {p:?}"
            );
        }
        let mut both = chart(1, 1);
        both["col"] = json!(far);
        both["colSpan"] = json!(2);
        both["row"] = json!(far);
        both["rowSpan"] = json!(far);
        assert!(!body_problems(&doc(json!([both]))).is_empty());
        let mut fits = chart(1, 1);
        fits["colSpan"] = json!(2);
        fits["rowSpan"] = json!(2);
        assert!(body_problems(&doc(json!([fits]))).is_empty());
    }

    #[test]
    fn names_and_marks() {
        assert!(name_problem("My day-2", &[]).is_none());
        for bad in [
            "",
            " x",
            "x".repeat(31).as_str(),
            "a<b>",
            "desk",
            "Main",
            "Charts 2X2",
        ] {
            assert!(name_problem(bad, &[]).is_some(), "{bad}");
        }
        let older = vec!["Main".to_string()];
        assert!(name_problem("main", &older).is_none());
        assert!(name_problem("READ", &older).is_some());
        let known = vec!["Mine".to_string()];
        assert!(
            marks_problems(
                &json!({"starred": ["mine", "TRADE"], "hidden": ["DAY"]}),
                &known
            )
            .is_empty()
        );
        assert!(!marks_problems(&json!({"starred": ["Gone"], "hidden": []}), &known).is_empty());
        for shown in ALWAYS_SHOWN {
            assert!(!marks_problems(&json!({"starred": [], "hidden": [shown]}), &known).is_empty());
        }
        assert!(!marks_problems(&json!({"starred": [], "hidden": [], "x": 1}), &known).is_empty());
    }

    fn screen() -> String {
        let p =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../screen/src/layouts.ts");
        std::fs::read_to_string(p).unwrap()
    }
    fn quoted_list(src: &str, after: &str) -> Vec<String> {
        let s = &src[src.find(after).unwrap()..];
        let s = &s[s.find('[').unwrap() + 1..s.find(']').unwrap()];
        s.split(',')
            .map(|x| x.trim().trim_matches('"').to_string())
            .filter(|x| !x.is_empty())
            .collect()
    }
    fn number_const(src: &str, name: &str) -> usize {
        let pat = format!("export const {name} =");
        let s = &src[src.find(&pat).unwrap_or_else(|| panic!("missing {pat}")) + pat.len()..];
        let expr = s[..s.find(';').unwrap()].trim();
        if let Some((a, b)) = expr.split_once('*') {
            a.trim().parse::<usize>().unwrap() * b.trim().parse::<usize>().unwrap()
        } else {
            expr.parse::<usize>().unwrap()
        }
    }

    #[test]
    fn the_screen_and_the_server_name_the_same_panels_bounds_and_built_ins() {
        let src = screen();
        assert_eq!(quoted_list(&src, "export const PANEL_TYPES"), PANEL_TYPES);
        assert_eq!(quoted_list(&src, "export const BUILT_IN_NAMES"), BUILT_INS);
        assert_eq!(number_const(&src, "LAYOUT_VERSION"), VERSION as usize);
        assert_eq!(number_const(&src, "BODY_MAX"), BODY_MAX);
        assert_eq!(number_const(&src, "CAP"), CAP);
        assert_eq!(number_const(&src, "DESC_MAX"), DESC_MAX);
        assert_eq!(number_const(&src, "TRACKS_MAX"), TRACKS_MAX);
        assert_eq!(number_const(&src, "AREAS_MAX"), AREAS_MAX);
        assert_eq!(number_const(&src, "TABS_MAX"), TABS_MAX);
        assert_eq!(number_const(&src, "PANELS_MAX"), PANELS_MAX);
        assert!(!src.contains("CHARTS_MAX ="));
        assert!(src.contains("[...s].length"));
    }

    #[test]
    fn unicode_code_point_bounds_and_normalized_v2_size_cap() {
        let mut ok_emoji = doc(json!([chart(1, 1)]));
        ok_emoji["description"] = json!("📈".repeat(DESC_MAX));
        assert!(body_problems(&ok_emoji).is_empty());

        let mut bad_emoji = doc(json!([chart(1, 1)]));
        bad_emoji["description"] = json!("📈".repeat(DESC_MAX + 1));
        assert!(!body_problems(&bad_emoji).is_empty());

        let mut ok_cjk = doc(json!([chart(1, 1)]));
        ok_cjk["description"] = json!("日".repeat(DESC_MAX));
        assert!(body_problems(&ok_cjk).is_empty());

        let cjk_v2 = json!({
            "version": 2,
            "cols": ["1fr"],
            "rows": ["1fr"],
            "areas": [{
                "col": 1,
                "row": 1,
                "active": 0,
                "tabs": [{
                    "id": "t1",
                    "panel": "chart",
                    "link": "1",
                    "state": {"settings": {"note": "日".repeat(24_000)}}
                }]
            }]
        });
        assert!(cjk_v2.to_string().len() > BODY_MAX);
        assert!(cjk_v2.to_string().chars().count() <= BODY_MAX);
        assert!(normalized_json_for_save(&cjk_v2).is_ok());

        let near_cap_v1 = json!({
            "version": 1,
            "cols": ["1fr"],
            "rows": ["1fr"],
            "areas": [{
                "id": "a1",
                "panel": "chart",
                "col": 1,
                "row": 1,
                "link": "1",
                "state": {"settings": {"pad": "x".repeat(36_000)}}
            }]
        });
        assert!(near_cap_v1.to_string().chars().count() < BODY_MAX);
        let err = normalized_json_for_save(&near_cap_v1).unwrap_err();
        assert!(err.contains("64 KB"));
    }

    #[test]
    fn this_module_has_no_way_to_an_order() {
        let src = include_str!("layouts.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        for banned in [
            ".engine",
            "host.",
            "BookKey",
            "submit",
            "preview(",
            "place_order",
            "cancel(",
            "cancel_",
            "modify_",
            "/api/ticket",
            "Intent",
            "OrderKind",
            "kalshi",
            "schwab",
        ] {
            assert!(!code.contains(banned), "layouts.rs mentions {banned}");
        }
    }
}
