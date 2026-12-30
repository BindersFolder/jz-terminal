use std::net::SocketAddr;

use alerts::Messenger;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use engine::OrderPort;
use serde_json::{Map, Value, json};

use super::{Answer, ApiError, App};

pub const VERSION: i64 = 1;
pub const BODY_MAX: usize = 16 * 1024;
const MAX_NODES: usize = 20_000;
const MAX_DEPTH: usize = 16;

pub const READOUT_STYLES: &[&str] = &["top_bar", "floating_box", "both"];
pub const CANDLE_SPACINGS: &[&str] = &["tight", "normal", "wide"];
pub const VOLUME_PLACEMENTS: &[&str] = &["separate_pane", "overlaid", "off"];
pub const GRID_MODES: &[&str] = &["both", "horizontal", "vertical", "off"];
pub const BACKGROUND_PRESETS: &[&str] = &["#000000", "#0b0d10", "#11161d"];
pub const SHADING_STRENGTHS: &[&str] = &["subtle", "medium"];
pub const CANDLE_PRESETS: &[&str] = &["green_red", "cyan_orange", "white_amber"];
pub const TRADE_LABEL_PLACEMENTS: &[&str] = &["left", "right"];
pub const SESSION_HOURS_MODES: &[&str] = &["regular", "extended", "overnight"];
pub const SCALE_MODES: &[&str] = &["linear", "logarithmic"];
pub const PRICE_ADJUSTMENTS: &[&str] = &["as_traded", "dividend_adjusted"];

const SECTIONS: &[&str] = &["display", "appearance", "trade", "axis"];
const BAD_KEYS: &[&str] = &["__proto__", "constructor", "prototype"];

#[derive(Clone, Copy)]
enum Rule {
    Bool,
    Enum(&'static [&'static str], &'static str),
}

const DISPLAY_RULES: &[(&str, Rule)] = &[
    ("crosshair", Rule::Bool),
    (
        "readoutStyle",
        Rule::Enum(READOUT_STYLES, "must be top_bar, floating_box or both"),
    ),
    (
        "candleSpacing",
        Rule::Enum(CANDLE_SPACINGS, "must be tight, normal or wide"),
    ),
    ("highLowMarks", Rule::Bool),
    (
        "volumePlacement",
        Rule::Enum(VOLUME_PLACEMENTS, "must be separate_pane, overlaid or off"),
    ),
    ("sessionMarkers", Rule::Bool),
    ("newsMarkers", Rule::Bool),
];

const APPEARANCE_RULES: &[(&str, Rule)] = &[
    (
        "grid",
        Rule::Enum(GRID_MODES, "must be both, horizontal, vertical or off"),
    ),
    ("watermark", Rule::Bool),
    (
        "background",
        Rule::Enum(
            BACKGROUND_PRESETS,
            "must be an allowlisted background colour (#000000, #0b0d10, #11161d)",
        ),
    ),
    ("preMarketShading", Rule::Bool),
    ("afterHoursShading", Rule::Bool),
    ("overnightShading", Rule::Bool),
    (
        "shadingStrength",
        Rule::Enum(SHADING_STRENGTHS, "must be subtle or medium"),
    ),
    (
        "candlePreset",
        Rule::Enum(
            CANDLE_PRESETS,
            "must be an allowlisted candle colour preset (green_red, cyan_orange, white_amber)",
        ),
    ),
    ("liveOpenBarHighlight", Rule::Bool),
];

const TRADE_RULES: &[(&str, Rule)] = &[
    ("costBasisLine", Rule::Bool),
    ("openOrderLines", Rule::Bool),
    ("optionPositions", Rule::Bool),
    (
        "labelPlacement",
        Rule::Enum(TRADE_LABEL_PLACEMENTS, "must be left or right"),
    ),
];

const AXIS_RULES: &[(&str, Rule)] = &[
    (
        "sessionHours",
        Rule::Enum(
            SESSION_HOURS_MODES,
            "must be regular, extended or overnight",
        ),
    ),
    (
        "scaleMode",
        Rule::Enum(SCALE_MODES, "must be linear or logarithmic"),
    ),
    (
        "priceAdjustment",
        Rule::Enum(PRICE_ADJUSTMENTS, "must be as_traded or dividend_adjusted"),
    ),
    ("barCloseCountdown", Rule::Bool),
    ("lastIndicatorValues", Rule::Bool),
    ("bidAskLines", Rule::Bool),
    ("openPrevCloseLines", Rule::Bool),
];

fn rules_for(section: &str) -> Option<&'static [(&'static str, Rule)]> {
    match section {
        "display" => Some(DISPLAY_RULES),
        "appearance" => Some(APPEARANCE_RULES),
        "trade" => Some(TRADE_RULES),
        "axis" => Some(AXIS_RULES),
        _ => None,
    }
}

fn plain_text(s: &str) -> bool {
    let invisible =
        |c: char| matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2069 | 0xFEFF);
    !s.chars().any(|c| c.is_control() || invisible(c))
}

fn check_tree(root: &Value) -> Option<&'static str> {
    let mut stack = vec![(root, 0usize)];
    let mut nodes = 0usize;
    while let Some((v, d)) = stack.pop() {
        nodes += 1;
        if nodes > MAX_NODES {
            return Some("chart settings have too many nested items");
        }
        match v {
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
            Value::String(s) => {
                if !plain_text(s) {
                    return Some("chart settings text cannot contain control characters");
                }
            }
            Value::Array(arr) => {
                if d > MAX_DEPTH {
                    return Some("chart settings are nested too deeply");
                }
                if nodes + arr.len() > MAX_NODES {
                    return Some("chart settings have too many nested items");
                }
                for item in arr {
                    if matches!(item, Value::Array(_) | Value::Object(_)) {
                        stack.push((item, d + 1));
                    } else {
                        nodes += 1;
                        if let Value::String(s) = item
                            && !plain_text(s)
                        {
                            return Some("chart settings text cannot contain control characters");
                        }
                    }
                }
            }
            Value::Object(map) => {
                if d > MAX_DEPTH {
                    return Some("chart settings are nested too deeply");
                }
                if nodes + map.len() > MAX_NODES {
                    return Some("chart settings have too many nested items");
                }
                for (k, child) in map {
                    if BAD_KEYS.contains(&k.as_str()) || !plain_text(k) {
                        return Some("chart settings have disallowed object keys");
                    }
                    if matches!(child, Value::Array(_) | Value::Object(_)) {
                        stack.push((child, d + 1));
                    } else {
                        nodes += 1;
                        if let Value::String(s) = child
                            && !plain_text(s)
                        {
                            return Some("chart settings text cannot contain control characters");
                        }
                    }
                }
            }
        }
    }
    None
}

fn validate_section(
    sec: &str,
    raw: &Value,
    require_all: bool,
    out: &mut Vec<String>,
) -> Option<Value> {
    let Some(obj) = raw.as_object() else {
        out.push(format!("{sec} must be an object"));
        return None;
    };
    let rules = rules_for(sec).expect("known section");
    for k in obj.keys() {
        if BAD_KEYS.contains(&k.as_str()) {
            out.push(format!("{sec} has a disallowed key"));
            continue;
        }
        let Some((_, rule)) = rules.iter().find(|(name, _)| *name == k.as_str()) else {
            let short: String = k.chars().take(24).collect();
            out.push(format!("{sec}.{short} is not a known {sec} setting"));
            continue;
        };
        let val = &obj[k];
        match rule {
            Rule::Bool => {
                if !val.is_boolean() {
                    out.push(format!("{sec}.{k} must be true or false"));
                }
            }
            Rule::Enum(allowed, desc) => {
                if !val.as_str().is_some_and(|s| allowed.contains(&s)) {
                    out.push(format!("{sec}.{k} {desc}"));
                }
            }
        }
    }
    let mut cleaned = Map::new();
    for (name, _) in rules {
        match obj.get(*name) {
            Some(v) => {
                cleaned.insert((*name).to_string(), v.clone());
            }
            None if require_all => {
                out.push(format!("{sec}.{name} is required"));
            }
            None => {}
        }
    }
    Some(Value::Object(cleaned))
}

pub fn partial_problems(raw: &Value) -> Vec<String> {
    let Some(obj) = raw.as_object() else {
        return vec!["its chart settings must be an object".into()];
    };
    if let Some(tree_err) = check_tree(raw) {
        return vec![tree_err.into()];
    }
    let mut out = vec![];
    if let Some(ver) = obj.get("version") {
        match ver.as_i64() {
            Some(VERSION) => {}
            Some(v) if v > VERSION => out.push(format!(
                "chart settings version {v} is newer than this program reads ({VERSION})"
            )),
            _ => out.push(format!("chart settings version must be {VERSION}")),
        }
    }
    for sec in SECTIONS {
        if let Some(sub) = obj.get(*sec) {
            let _ = validate_section(sec, sub, false, &mut out);
        }
    }
    out
}

pub fn read_settings(body: &Value) -> Result<Value, Vec<String>> {
    let mut out = vec![];
    if body.to_string().chars().count() > BODY_MAX {
        out.push(format!("chart settings are at most {} KB", BODY_MAX / 1024));
    }
    let Some(obj) = body.as_object() else {
        out.push("chart settings must be a JSON object".into());
        return Err(out);
    };
    if let Some(tree_err) = check_tree(body) {
        out.push(tree_err.into());
    }
    match obj.get("version").and_then(Value::as_i64) {
        Some(VERSION) => {}
        Some(v) if v > VERSION => out.push(format!(
            "version {v} is newer than this program reads ({VERSION})"
        )),
        _ => out.push(format!("the version must be {VERSION}")),
    }
    for k in obj.keys() {
        if k == "version" {
            continue;
        }
        if !SECTIONS.contains(&k.as_str()) {
            let short: String = k.chars().take(24).collect();
            out.push(format!("\"{short}\" is not a chart settings section"));
        }
    }
    let mut norm = Map::new();
    norm.insert("version".into(), json!(VERSION));
    for sec in SECTIONS {
        match obj.get(*sec) {
            Some(sub) => {
                if let Some(cleaned) = validate_section(sec, sub, true, &mut out) {
                    norm.insert((*sec).to_string(), cleaned);
                }
            }
            None => out.push(format!("{sec} is required")),
        }
    }
    if !out.is_empty() {
        return Err(out);
    }
    let normalized = Value::Object(norm);
    if normalized.to_string().chars().count() > BODY_MAX {
        return Err(vec![format!(
            "chart settings are at most {} KB",
            BODY_MAX / 1024
        )]);
    }
    Ok(normalized)
}

pub fn parse_and_validate_bytes(raw: &[u8]) -> Result<(Value, String), String> {
    if raw.len() > BODY_MAX {
        return Err(format!("chart settings are at most {} KB", BODY_MAX / 1024));
    }
    let text =
        std::str::from_utf8(raw).map_err(|_| "chart settings must be UTF-8 JSON".to_string())?;
    if text.chars().count() > BODY_MAX {
        return Err(format!("chart settings are at most {} KB", BODY_MAX / 1024));
    }
    let parsed: Value =
        serde_json::from_str(text).map_err(|e| format!("not valid chart settings JSON: {e}"))?;
    let normalized = read_settings(&parsed).map_err(|p| p.join("; "))?;
    let serialized = normalized.to_string();
    if serialized.len() > BODY_MAX || serialized.chars().count() > BODY_MAX {
        return Err(format!("chart settings are at most {} KB", BODY_MAX / 1024));
    }
    Ok((normalized, serialized))
}

pub fn get_json(store: &store::Store) -> anyhow::Result<Value> {
    match store.chart_settings()? {
        None => Ok(json!({
            "settings": null,
            "version": VERSION,
            "body_max": BODY_MAX,
            "src": "table chart_settings (unset)",
        })),
        Some(row) => {
            let parsed = serde_json::from_str::<Value>(&row.body).unwrap_or(Value::Null);
            Ok(json!({
                "settings": parsed,
                "version": row.version,
                "updated_at": row.updated_at,
                "body_max": BODY_MAX,
                "src": "table chart_settings, row id=1",
            }))
        }
    }
}

pub fn save_bytes(store: &store::Store, raw: &[u8]) -> Result<Value, ApiError> {
    let (normalized, serialized) = parse_and_validate_bytes(raw).map_err(ApiError::bad)?;
    let row = store.set_chart_settings(VERSION, &serialized)?;
    Ok(json!({
        "settings": normalized,
        "version": row.version,
        "updated_at": row.updated_at,
        "src": "table chart_settings, row id=1",
    }))
}

pub async fn get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(get_json(app.store())?))
}

pub async fn save<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw: Bytes,
) -> Answer {
    app.require(&headers)?;
    let out = save_bytes(app.store(), &raw)?;
    app.log("/api/chart-settings", peer, "saved chart settings");
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_v1() -> Value {
        json!({
            "version": 1,
            "display": {
                "crosshair": true,
                "readoutStyle": "top_bar",
                "candleSpacing": "normal",
                "highLowMarks": false,
                "volumePlacement": "separate_pane",
                "sessionMarkers": false,
                "newsMarkers": false
            },
            "appearance": {
                "grid": "both",
                "watermark": false,
                "background": "#000000",
                "preMarketShading": false,
                "afterHoursShading": false,
                "overnightShading": false,
                "shadingStrength": "subtle",
                "candlePreset": "green_red",
                "liveOpenBarHighlight": false
            },
            "trade": {
                "costBasisLine": false,
                "openOrderLines": false,
                "optionPositions": false,
                "labelPlacement": "left"
            },
            "axis": {
                "sessionHours": "regular",
                "scaleMode": "linear",
                "priceAdjustment": "as_traded",
                "barCloseCountdown": false,
                "lastIndicatorValues": false,
                "bidAskLines": false,
                "openPrevCloseLines": false
            }
        })
    }

    #[test]
    fn valid_v1_saves_and_loads_and_unset_returns_null() {
        let store = store::Store::open_in_memory().unwrap();
        let initial = get_json(&store).unwrap();
        assert_eq!(initial["settings"], Value::Null);
        assert_eq!(initial["version"], 1);

        let mut custom = valid_v1();
        custom["appearance"]["background"] = json!("#0b0d10");
        custom["appearance"]["candlePreset"] = json!("cyan_orange");
        custom["axis"]["scaleMode"] = json!("logarithmic");
        custom["display"]["highLowMarks"] = json!(true);
        custom["trade"]["labelPlacement"] = json!("right");

        let saved = save_bytes(&store, custom.to_string().as_bytes()).unwrap();
        assert_eq!(saved["settings"]["appearance"]["background"], "#0b0d10");
        assert_eq!(
            saved["settings"]["appearance"]["candlePreset"],
            "cyan_orange"
        );
        assert_eq!(saved["settings"]["axis"]["scaleMode"], "logarithmic");

        let loaded = get_json(&store).unwrap();
        assert_eq!(loaded["settings"], custom);
        assert_eq!(loaded["src"], "table chart_settings, row id=1");
    }

    #[test]
    fn malformed_oversized_newer_version_unallowlisted_colours_and_bad_enums_are_refused() {
        let store = store::Store::open_in_memory().unwrap();
        let err_of = |raw: &[u8]| match save_bytes(&store, raw) {
            Ok(v) => panic!("expected refusal, got {v}"),
            Err(ApiError(_, msg, _)) => msg,
        };

        let e_json = err_of(b"{not json");
        assert!(e_json.contains("not valid chart settings JSON"), "{e_json}");

        let huge = format!(
            "{{\"version\":1,\"pad\":\"{}\"}}",
            "x".repeat(BODY_MAX + 10)
        );
        let e_big = err_of(huge.as_bytes());
        assert!(e_big.contains("16 KB"), "{e_big}");

        let mut v0 = valid_v1();
        v0["version"] = json!(0);
        assert!(err_of(v0.to_string().as_bytes()).contains("version must be 1"));

        let mut v2 = valid_v1();
        v2["version"] = json!(2);
        let e_v2 = err_of(v2.to_string().as_bytes());
        assert!(e_v2.contains("newer than this program reads"), "{e_v2}");

        let mut bad_bg = valid_v1();
        bad_bg["appearance"]["background"] = json!("#ffffff");
        let e_bg = err_of(bad_bg.to_string().as_bytes());
        assert!(e_bg.contains("allowlisted background colour"), "{e_bg}");

        let mut bad_candle = valid_v1();
        bad_candle["appearance"]["candlePreset"] = json!("#00ff00/#ff0000");
        let e_cp = err_of(bad_candle.to_string().as_bytes());
        assert!(e_cp.contains("allowlisted candle colour preset"), "{e_cp}");

        let mut bad_enum = valid_v1();
        bad_enum["display"]["volumePlacement"] = json!("floating");
        let e_en = err_of(bad_enum.to_string().as_bytes());
        assert!(e_en.contains("separate_pane, overlaid or off"), "{e_en}");

        let mut bad_scale = valid_v1();
        bad_scale["axis"]["scaleMode"] = json!("percentage");
        assert!(err_of(bad_scale.to_string().as_bytes()).contains("linear or logarithmic"));

        let mut bad_type = valid_v1();
        bad_type["trade"]["costBasisLine"] = json!("yes");
        assert!(err_of(bad_type.to_string().as_bytes()).contains("true or false"));

        let mut bad_key = valid_v1();
        bad_key["trade"]["autoCancel"] = json!(true);
        assert!(err_of(bad_key.to_string().as_bytes()).contains("not a known trade setting"));

        assert_eq!(get_json(&store).unwrap()["settings"], Value::Null);
    }

    #[test]
    fn partial_problems_validates_overrides_and_keeps_forward_compatible_sections() {
        assert!(
            partial_problems(&json!({
                "appearance": {"background": "#11161d"},
                "axis": {"scaleMode": "logarithmic"}
            }))
            .is_empty()
        );
        assert!(
            partial_problems(&json!({
                "chartsB": {"anchoredVwap": true},
                "display": {"highLowMarks": true}
            }))
            .is_empty()
        );
        assert!(!partial_problems(&json!("not-an-object")).is_empty());
        assert!(!partial_problems(&json!({"version": 2})).is_empty());
        assert!(
            partial_problems(&json!({"appearance": {"background": "#123456"}}))[0]
                .contains("allowlisted background colour")
        );
        assert!(
            partial_problems(&json!({"appearance": {"candlePreset": "rainbow"}}))[0]
                .contains("allowlisted candle colour preset")
        );
        assert!(
            partial_problems(&json!({"axis": {"sessionHours": "24_7"}}))[0]
                .contains("regular, extended or overnight")
        );
        assert!(!partial_problems(&json!({"display": {"note": "bad\u{202E}bidi"}})).is_empty());
    }

    fn screen_src() -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../screen/src/chartsettings.ts");
        std::fs::read_to_string(p).unwrap()
    }

    fn quoted_list(src: &str, after: &str) -> Vec<String> {
        let s = &src[src.find(after).unwrap_or_else(|| panic!("missing {after}"))..];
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
    fn the_screen_and_the_server_name_the_same_settings_bounds_and_allowlists() {
        let src = screen_src();
        assert_eq!(
            number_const(&src, "CHART_SETTINGS_VERSION"),
            VERSION as usize
        );
        assert_eq!(number_const(&src, "CHART_SETTINGS_BODY_MAX"), BODY_MAX);
        assert_eq!(
            quoted_list(&src, "export const READOUT_STYLES"),
            READOUT_STYLES
        );
        assert_eq!(
            quoted_list(&src, "export const CANDLE_SPACINGS"),
            CANDLE_SPACINGS
        );
        assert_eq!(
            quoted_list(&src, "export const VOLUME_PLACEMENTS"),
            VOLUME_PLACEMENTS
        );
        assert_eq!(quoted_list(&src, "export const GRID_MODES"), GRID_MODES);
        assert_eq!(
            quoted_list(&src, "export const BACKGROUND_PRESETS"),
            BACKGROUND_PRESETS
        );
        assert_eq!(
            quoted_list(&src, "export const SHADING_STRENGTHS"),
            SHADING_STRENGTHS
        );
        assert_eq!(
            quoted_list(&src, "export const CANDLE_PRESETS"),
            CANDLE_PRESETS
        );
        assert_eq!(
            quoted_list(&src, "export const TRADE_LABEL_PLACEMENTS"),
            TRADE_LABEL_PLACEMENTS
        );
        assert_eq!(
            quoted_list(&src, "export const SESSION_HOURS_MODES"),
            SESSION_HOURS_MODES
        );
        assert_eq!(quoted_list(&src, "export const SCALE_MODES"), SCALE_MODES);
        assert_eq!(
            quoted_list(&src, "export const PRICE_ADJUSTMENTS"),
            PRICE_ADJUSTMENTS
        );
    }

    #[test]
    fn this_module_has_no_way_to_an_order() {
        let src = include_str!("chart_settings.rs");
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
            "_ticket",
            "optionticket",
            "optionhand",
            "ownorders",
        ] {
            assert!(
                !code.contains(banned),
                "chart_settings.rs mentions {banned}"
            );
        }
    }
}
