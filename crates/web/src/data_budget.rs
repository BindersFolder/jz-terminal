use std::time::Instant;

use alerts::Messenger;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use engine::{OrderPort, calendar};
use schwab::market::{self, Lane, Lanes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Answer, App, IBKR_PANEL_PER_MINUTE, schwab_page};

pub const WEBULL_HTTP_PER_MINUTE: usize = 300;
pub const WEBULL_PANEL_PER_MINUTE: usize = webull::DATA_PER_MINUTE;
pub const SCHWAB_PANEL_PER_MINUTE: usize = market::OWN_PER_MINUTE - market::TICKET_PER_MINUTE;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DepthBudget {
    pub configured: bool,
    pub http_used: usize,
    pub http_limit: usize,
    pub panel_ceiling: usize,
    pub stream_connected: bool,
    #[serde(default)]
    pub cooling_s: Option<u64>,
    pub src: String,
}

#[derive(Serialize)]
struct BudgetBody {
    schwab: Value,
    ibkr: Value,
    webull: DepthBudget,
    src: &'static str,
}

pub fn build_budget(
    lanes: &Lanes,
    schwab_signed_in: bool,
    ibkr_used: usize,
    webull_lane: (usize, usize, Option<u64>),
    now: Instant,
    now_utc: DateTime<Utc>,
) -> Value {
    let bars_used = lanes.lane_used(Lane::Chart, now);
    let rest_used = lanes.lane_used(Lane::Rest, now);
    let quote_used = lanes.lane_used(Lane::Quote, now);
    let scanner_used = lanes.lane_used(Lane::Scanner, now);
    let schwab_used = bars_used + rest_used + quote_used + scanner_used;
    let cooling = lanes.cooling(now);
    let quiet = calendar::gateway_quiet(now_utc);

    let body = BudgetBody {
        schwab: json!({
            "signed_in": schwab_signed_in,
            "cooling": cooling,
            "own_limit": market::OWN_PER_MINUTE,
            "ticket_reserved": market::TICKET_PER_MINUTE,
            "ticket_room_left": lanes.ticket_room(now),
            "panel_ceiling": SCHWAB_PANEL_PER_MINUTE,
            "used": schwab_used,
            "bars_used": bars_used,
            "bars_limit": market::BARS_PER_MINUTE,
            "rest_used": rest_used,
            "rest_limit": market::REST_PER_MINUTE,
            "quote_used": quote_used,
            "quote_room": market::QUOTE_ROOM,
            "scanner_used": scanner_used,
            "scanner_limit": market::SCANNER_PER_MINUTE,
            "src": "schwab::market::Lanes in memory (1-minute window; ticket_reserved=18 kept whole)",
        }),
        ibkr: json!({
            "used": ibkr_used,
            "panel_ceiling": IBKR_PANEL_PER_MINUTE,
            "quiet": quiet,
            "src": "App::ibkr_reads in memory (1-minute window of bar, quote and scanner reads)",
        }),
        webull: DepthBudget {
            configured: true,
            http_used: webull_lane.0,
            http_limit: WEBULL_HTTP_PER_MINUTE,
            panel_ceiling: webull_lane.1,
            stream_connected: false,
            cooling_s: webull_lane.2,
            src: "Webull data lane in memory, crates/webull Pace (1-minute window of every Webull market-data read; held 60 s after a 429)".into(),
        },
        src: "in-memory 1-minute rate-limit ledgers (read only)",
    };
    serde_json::to_value(body).expect("budget json")
}

pub fn alpaca_budget(used: usize) -> Value {
    json!({
        "scanner_used": used,
        "scanner_limit": crate::scanner::wide::ALPACA_PER_MINUTE,
        "src": "scanner::wide::Ledger in memory (1-minute window of the scanner's Alpaca reads)",
    })
}

pub fn webull_scanner_budget(used: usize) -> Value {
    json!({
        "scanner_used": used,
        "scanner_limit": crate::scanner::wide::WEBULL_PER_MINUTE,
        "src": "scanner::wide::Ledger in memory (1-minute window of the scanner's Webull gainers and losers reads)",
    })
}

pub fn webull_copy_budget(used: usize) -> Value {
    json!({
        "used": used,
        "limit": crate::scanner::daily::COPY_PER_MINUTE,
        "webull_limit": 300,
        "src": "scanner::daily copy ledger in memory (1-minute window of the daily list's Webull watchlist requests; Webull allows 300 a minute for each watchlist call)",
    })
}

pub async fn get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let now = Instant::now();
    let now_utc = app.now_utc();
    let schwab_signed_in = schwab_page::status(&app, now_utc)["state"] == "signed_in";
    let lanes = app.schwab.market.lanes();
    let ibkr_used = app.ibkr_reads_used(now);
    let mut v = build_budget(
        &lanes,
        schwab_signed_in,
        ibkr_used,
        webull::data_budget(),
        now,
        now_utc,
    );
    v["alpaca"] = alpaca_budget(app.scanner.alpaca.used(now_utc));
    v["webull_scanner"] = webull_scanner_budget(app.scanner.webull.used(now_utc));
    v["webull_copy"] = webull_copy_budget(app.scanner.copy_ledger.used(now_utc));
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use chrono::NaiveDate;

    use super::*;

    #[derive(Deserialize)]
    struct ParsedBudget {
        webull: DepthBudget,
    }

    fn number_const(src: &str, name: &str) -> usize {
        let pat = format!("export const {name} =");
        let s = &src[src.find(&pat).unwrap_or_else(|| panic!("missing {pat}")) + pat.len()..];
        s[..s.find(';').unwrap()].trim().parse::<usize>().unwrap()
    }

    #[test]
    fn the_screen_and_the_server_share_the_same_budget_ceilings() {
        let p =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../screen/src/layouts.ts");
        let src = std::fs::read_to_string(p).unwrap();
        let c = |k| number_const(&src, k);
        assert_eq!(c("SCHWAB_PANEL_CEILING"), SCHWAB_PANEL_PER_MINUTE);
        assert_eq!(c("IBKR_PANEL_CEILING"), IBKR_PANEL_PER_MINUTE);
        assert_eq!(c("WEBULL_PANEL_CEILING"), WEBULL_PANEL_PER_MINUTE);
        const { assert!(WEBULL_PANEL_PER_MINUTE * 2 <= WEBULL_HTTP_PER_MINUTE) };
    }

    #[test]
    fn snapshot_reads_real_schwab_lanes_reserves_ticket_room_and_reports_quiet_window() {
        let lanes = Lanes::default();
        let t0 = Instant::now();
        lanes.take(Lane::Chart, t0).unwrap();
        lanes.take(Lane::Chart, t0).unwrap();
        lanes.take(Lane::Rest, t0).unwrap();
        lanes.take(Lane::Quote, t0).unwrap();
        lanes.take(Lane::Quote, t0).unwrap();
        lanes.take(Lane::Quote, t0).unwrap();
        lanes.take(Lane::Scanner, t0).unwrap();
        lanes.take(Lane::Ticket, t0).unwrap();
        lanes.take(Lane::Ticket, t0).unwrap();

        let quiet_time = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 8, 30);
        let b = build_budget(&lanes, true, 5, (12, 150, None), t0, quiet_time);

        assert_eq!(b["schwab"]["signed_in"], true);
        assert_eq!(b["schwab"]["own_limit"], 93);
        assert_eq!(b["schwab"]["ticket_reserved"], 18);
        assert_eq!(b["schwab"]["ticket_room_left"], 16);
        assert_eq!(b["schwab"]["panel_ceiling"], 75);
        assert_eq!(b["schwab"]["bars_used"], 2);
        assert_eq!(b["schwab"]["bars_limit"], 10);
        assert_eq!(b["schwab"]["rest_used"], 1);
        assert_eq!(b["schwab"]["rest_limit"], 25);
        assert_eq!(b["schwab"]["quote_used"], 3);
        assert_eq!(b["schwab"]["quote_room"], 40);
        assert_eq!(b["schwab"]["scanner_used"], 1);
        assert_eq!(b["schwab"]["scanner_limit"], 12);
        assert_eq!(b["schwab"]["used"], 7);
        assert!(b["schwab"]["cooling"].is_null());

        assert_eq!(b["ibkr"]["used"], 5);
        assert_eq!(b["ibkr"]["panel_ceiling"], 30);
        assert_eq!(b["ibkr"]["quiet"], true);

        let parsed: ParsedBudget = serde_json::from_value(b).unwrap();
        assert!(parsed.webull.configured);
        assert_eq!(parsed.webull.http_used, 12);
        assert_eq!(parsed.webull.panel_ceiling, 150);
        assert_eq!(parsed.webull.http_limit, 300);
        assert_eq!(parsed.webull.cooling_s, None);
        assert!(!parsed.webull.stream_connected);

        lanes.cool(t0, quiet_time);
        let b_cool = build_budget(
            &lanes,
            true,
            5,
            (0, 150, Some(59)),
            t0 + Duration::from_secs(1),
            quiet_time,
        );
        let cool = b_cool["schwab"]["cooling"].as_str().unwrap();
        assert!(cool.contains("429"));
        let parsed: ParsedBudget = serde_json::from_value(b_cool.clone()).unwrap();
        assert_eq!(parsed.webull.cooling_s, Some(59));

        let open_time = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 10, 30);
        let b_after = build_budget(
            &lanes,
            false,
            0,
            (0, 150, None),
            t0 + Duration::from_secs(60),
            open_time,
        );
        assert_eq!(b_after["schwab"]["used"], 0);
        assert_eq!(b_after["ibkr"]["quiet"], false);
    }

    #[test]
    fn the_scanner_s_alpaca_reads_have_their_own_line() {
        let v = alpaca_budget(2);
        assert_eq!(v["scanner_used"], 2);
        assert_eq!(v["scanner_limit"], 6);
        let w = webull_scanner_budget(1);
        assert_eq!(
            (w["scanner_used"].clone(), w["scanner_limit"].clone()),
            (json!(1), json!(2))
        );
        let c = webull_copy_budget(3);
        assert_eq!(
            (c["used"].clone(), c["limit"].clone()),
            (json!(3), json!(10))
        );
    }

    #[test]
    fn this_module_has_no_way_to_an_order() {
        let src = include_str!("data_budget.rs");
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
            "_ticket",
            "optionticket",
            "optionhand",
            "ownorders",
        ] {
            assert!(!code.contains(banned), "data_budget.rs mentions {banned}");
        }
    }
}
