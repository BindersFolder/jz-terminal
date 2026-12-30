use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use backtest::Window;
use backtest::bot1::Ctx;
use backtest::engine::{Market, backtest};
use backtest::fed::redact;
use backtest::out::{num, pct, ratio, write_csv, write_json, write_text};
use backtest::prices::WindowData;
use chrono::{NaiveDate, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use station_core::WindowDates;
use station_core::secrets::Env;
use strategies::ai_layer::{Call, CoreWithCalls};
use strategies::trend::{Line, TrendSwitch};
use strategies::{MarketView, Strategy};

const CAVEAT: &str = "This is a replay, not a clean test. The model may remember what happened after these dates, and even with the dates hidden, a statement's wording can give away when it was written.";

fn dir(ctx: &Ctx) -> PathBuf {
    ctx.path("results/ai_replay")
}

fn core_settings(ctx: &Ctx) -> Result<(String, String, usize)> {
    let c = &ctx
        .settings
        .system
        .bot1
        .as_ref()
        .context("no bot1 core")?
        .core;
    Ok((c.engine.clone(), c.safe.clone(), c.line_days))
}

fn instructions(ctx: &Ctx) -> Result<String> {
    let (e, s, l) = core_settings(ctx)?;
    Ok(format!(
        "Read the current and previous Fed policy statements and what the core holds now. The core holds {e} when {e} is above its {l}-day average, and {s} when it's below. Make your own judgment about what the core should hold for the next few weeks. Pick one action: hold (no change), {e}, {s} or cash. For anything but hold, pick how many trading days it lasts: 5, 10 or 20. Hold is always 0 days. The action starts at the next market open and then ends. Give exactly one sentence of reasoning, based only on these statements. Reply with only this JSON: {{\"action\": \"...\", \"days\": 0, \"reason\": \"...\"}}"
    ))
}

fn schema(ctx: &Ctx) -> Result<Value> {
    let (e, s, _) = core_settings(ctx)?;
    Ok(json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["hold", e, s, "cash"]},
            "days": {"type": "integer", "enum": [0, 5, 10, 20]},
            "reason": {"type": "string"},
        },
        "required": ["action", "days", "reason"],
        "additionalProperties": false,
    }))
}

fn statements(ctx: &Ctx) -> Result<Vec<(NaiveDate, String, String)>> {
    let src = std::fs::read_to_string(ctx.path("data/fed/sources.csv"))
        .context("run tools/download_fed.py first")?;
    let mut out = vec![];
    for line in src.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        let d: NaiveDate = f[0].parse()?;
        let text = std::fs::read_to_string(ctx.path(&format!("data/fed/{d}.txt")))?;
        out.push((d, text.trim().to_string(), f[2].to_string()));
    }
    out.sort_by_key(|x| x.0);
    Ok(out)
}

fn replay_data(ctx: &Ctx) -> Result<(WindowData, Vec<String>)> {
    let (e, s, _) = core_settings(ctx)?;
    let t = vec![e, s, ctx.bot1.cash.clone()];
    let read: Vec<&str> = t.iter().map(String::as_str).collect();
    let mut data = ctx.store.read(Window::GateTest, &read)?;
    data.dates = WindowDates {
        start: ctx.settings.research.windows.training.start,
        end: data.dates.end,
    };
    Ok((data, t))
}

fn prepare(ctx: &Ctx) -> Result<()> {
    let d = dir(ctx);
    let inst = instructions(ctx)?;
    write_text(
        &ctx.path("results/bot1/07_ai/fed_call_prompt.txt"),
        &(inst.clone() + "\n"),
    )?;
    let st = statements(ctx)?;
    let (data, t) = replay_data(ctx)?;
    let tk: Vec<&str> = t.iter().map(String::as_str).collect();
    let m = Market::from_window(&data, &tk)?;
    let (e, s, l) = core_settings(ctx)?;
    let mut core = TrendSwitch::new(&e, &s, Line::Sma(l));
    let mut packets = 0;
    for i in 0..st.len() {
        let (date, text, role) = &st[i];
        if role != "replay" {
            continue;
        }
        let (pdate, ptext, _) = &st[i - 1];
        let k = m
            .dates
            .iter()
            .rposition(|x| x < date)
            .context("no close before the statement")?;
        let held = core
            .targets(&MarketView::new(&m.dates, &m.bars, k + 1))
            .keys()
            .next()
            .cloned()
            .unwrap_or_else(|| "nothing".into());
        let dated = format!(
            "Current statement ({date}):\n{text}\n\nPrevious statement ({pdate}):\n{ptext}\n\nThe core holds now: {held}"
        );
        let hidden = format!(
            "Current statement:\n{}\n\nPrevious statement:\n{}\n\nThe core holds now: {held}",
            redact(text),
            redact(ptext)
        );
        write_json(
            &d.join(format!("packets/dated/{date}.json")),
            &json!({"statement_date": date, "core_held": held, "packet": dated}),
        )?;
        write_json(
            &d.join(format!("packets/hidden/{date}.json")),
            &json!({"statement_date": date, "core_held": held, "packet": hidden}),
        )?;
        packets += 1;
    }
    let (ed, et, _) = &st[1];
    write_text(
        &ctx.path("reports/ai_layer_redaction_example.md"),
        &format!(
            "# One statement before and after src redaction (backtest::fed::redact)\n\n## Before ({ed})\n\n{et}\n\n## After\n\n{}\n",
            redact(et)
        ),
    )?;
    println!(
        "{packets} statements to replay: {} calls (dated and hidden), plus at most one retry each",
        packets * 2
    );
    Ok(())
}

fn one_sentence(reason: &str) -> bool {
    let r = reason.trim();
    if r.is_empty() || !r.ends_with(['.', '!', '?']) {
        return false;
    }
    let abbr = regex::Regex::new(r"\b(?:[A-Z]\.){2,}").expect("regex");
    let body = abbr.replace_all(&r[..r.len() - 1], "X");
    !regex::Regex::new(r"[.!?]\s+\S")
        .expect("regex")
        .is_match(&body)
}

fn check(reply: &str, ctx: &Ctx) -> Result<(String, usize, String)> {
    let (e, s, _) = core_settings(ctx)?;
    let v: Value = serde_json::from_str(reply.trim()).context("not JSON")?;
    let action = v["action"].as_str().context("no action")?.to_string();
    let days = v["days"].as_u64().context("no days")? as usize;
    let reason = v["reason"].as_str().context("no reason")?.to_string();
    if !["hold", e.as_str(), s.as_str(), "cash"].contains(&action.as_str()) {
        bail!("action {action} is not one of the four");
    }
    if (action == "hold") != (days == 0) || ![0, 5, 10, 20].contains(&days) {
        bail!("days {days} do not fit action {action}");
    }
    if !one_sentence(&reason) {
        bail!("reason is not exactly one sentence");
    }
    Ok((action, days, reason))
}

fn call(ctx: &Ctx) -> Result<()> {
    let env = Env::load(&ctx.root)?;
    let Some(client) = claude::Client::from_env(&env) else {
        bail!("ANTHROPIC_API_KEY or CLAUDE_MODEL is not set in .env: Prompt 7 is skipped");
    };
    let inst = std::fs::read_to_string(ctx.path("results/bot1/07_ai/fed_call_prompt.txt"))?
        .trim()
        .to_string();
    let sch = schema(ctx)?;
    let d = dir(ctx);
    let mut made = 0;
    for pass in ["dated", "hidden"] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(d.join(format!("packets/{pass}")))?
            .map(|e| Ok(e?.path()))
            .collect::<Result<_>>()?;
        files.sort();
        for f in files {
            let p: Value = serde_json::from_str(&std::fs::read_to_string(&f)?)?;
            let date = p["statement_date"].as_str().unwrap_or("").to_string();
            let out = d.join(format!("{pass}/{date}.json"));
            if out.exists() {
                continue;
            }
            let packet = p["packet"].as_str().unwrap_or("");
            let mut attempts = vec![];
            let mut ok = None;
            for _ in 0..2 {
                let r = client.json_call(&inst, packet, &sch, 4000)?;
                let verdict = if r.stop_reason == "refusal" {
                    Err(anyhow::anyhow!("refusal"))
                } else {
                    check(&r.text, ctx)
                };
                attempts.push(
                    json!({"message_id": r.id, "model": r.model, "stop_reason": r.stop_reason,
                    "text": r.text, "usage": r.usage, "valid": verdict.is_ok(),
                    "problem": verdict.as_ref().err().map(|e| e.to_string())}),
                );
                if let Ok(v) = verdict {
                    ok = Some(v);
                    break;
                }
            }
            let (action, days, reason, failed) = match ok {
                Some((a, n, r)) => (a, n, r, false),
                None => (
                    "hold".to_string(),
                    0,
                    "failed call: counts as hold".to_string(),
                    true,
                ),
            };
            let rec = json!({"statement_date": date, "pass": pass, "model": client.model,
                "saved_at": Utc::now().to_rfc3339(), "action": action, "days": days, "reason": reason,
                "failed": failed, "core_held": p["core_held"], "attempts": attempts});
            std::fs::create_dir_all(out.parent().expect("dir"))?;
            // create_new: a saved call is never overwritten.
            let mut fh = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&out)?;
            fh.write_all((serde_json::to_string_pretty(&rec)? + "\n").as_bytes())?;
            fh.sync_all()?;
            made += 1;
            println!(
                "{pass} {date}: {action} {days}{}",
                if failed { " (failed)" } else { "" }
            );
        }
    }
    println!("{made} calls made this run");
    Ok(())
}

fn call_files(d: &Path) -> Result<Vec<PathBuf>> {
    let mut v = vec![];
    for pass in ["dated", "hidden"] {
        let p = d.join(pass);
        if p.exists() {
            for e in std::fs::read_dir(p)? {
                v.push(e?.path());
            }
        }
    }
    v.sort();
    Ok(v)
}

fn sha(path: &Path) -> Result<String> {
    Ok(Sha256::digest(std::fs::read(path)?)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn seal(ctx: &Ctx) -> Result<()> {
    let d = dir(ctx);
    let want = std::fs::read_dir(d.join("packets/dated"))?.count() * 2;
    let files = call_files(&d)?;
    if files.len() != want {
        bail!(
            "{} of {want} calls saved: finish `bot1_ai call` first",
            files.len()
        );
    }
    let sealed = d.join("sealed.json");
    if sealed.exists() {
        bail!("results/ai_replay/sealed.json already exists");
    }
    let mut map = BTreeMap::new();
    for f in &files {
        map.insert(f.strip_prefix(&ctx.root)?.display().to_string(), sha(f)?);
    }
    write_json(
        &sealed,
        &json!({"sealed_at": Utc::now().to_rfc3339(), "files": map}),
    )?;
    println!("sealed {} call files", map.len());
    Ok(())
}

fn load_calls(ctx: &Ctx, pass: &str) -> Result<(Vec<Call>, Vec<Value>)> {
    let mut calls = vec![];
    let mut recs = vec![];
    for f in call_files(&dir(ctx))?
        .into_iter()
        .filter(|f| f.parent().is_some_and(|p| p.ends_with(pass)))
    {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f)?)?;
        calls.push(Call {
            statement_date: v["statement_date"].as_str().unwrap_or("").parse()?,
            action: v["action"].as_str().unwrap_or("hold").into(),
            days: v["days"].as_u64().unwrap_or(0) as usize,
        });
        recs.push(v);
    }
    Ok((calls, recs))
}

fn score(ctx: &Ctx) -> Result<()> {
    let d = dir(ctx);
    let sealed: Value = serde_json::from_str(
        &std::fs::read_to_string(d.join("sealed.json"))
            .context("seal first: nothing is scored before sealed.json exists")?,
    )?;
    for (f, h) in sealed["files"].as_object().context("no files")? {
        if sha(&ctx.path(f))? != h.as_str().unwrap_or("") {
            bail!("{f} changed after sealing");
        }
    }
    let (data, t) = replay_data(ctx)?;
    let tk: Vec<&str> = t.iter().map(String::as_str).collect();
    let (e, s, l) = core_settings(ctx)?;
    let (dated, drecs) = load_calls(ctx, "dated")?;
    let (hidden, hrecs) = load_calls(ctx, "hidden")?;
    let w = &ctx.settings.research.windows;
    let spans = [
        (
            "whole replay",
            WindowDates {
                start: w.training.start,
                end: w.gate_test.end,
            },
        ),
        ("training", w.training),
        ("gate test", w.gate_test),
    ];
    let cfg = ctx.core_cfg();
    let mut table = vec![];
    let mut results = serde_json::Map::new();
    let mut eq_rows = vec![];
    for (span, dates) in spans {
        let wd = WindowData {
            window: data.window,
            dates,
            series: data.series.clone(),
            unlock: data.unlock,
        };
        let m = Market::from_window(&wd, &tk)?;
        let mut row = serde_json::Map::new();
        for (who, calls) in [
            ("core alone", vec![]),
            ("dated calls", dated.clone()),
            ("hidden calls", hidden.clone()),
        ] {
            let mut st = CoreWithCalls::new(
                TrendSwitch::new(&e, &s, Line::Sma(l)),
                &ctx.bot1.cash,
                calls,
            );
            let (rep, run, _) = backtest(&mut st, &m, &cfg)?;
            table.push(vec![
                span.into(),
                who.into(),
                num(Some(rep.normal.return_per_year)),
                num(Some(rep.normal.max_drawdown)),
                num(rep.normal.return_per_drawdown),
                num(Some(rep.double.return_per_year)),
                num(rep.double.return_per_drawdown),
            ]);
            if span == "whole replay" {
                for (dd, eq) in run.dates.iter().zip(&run.equity) {
                    eq_rows.push(vec![dd.to_string(), who.into(), eq.to_string()]);
                }
            }
            row.insert(who.into(), json!({"version_id": rep.version_id, "normal_costs": rep.normal, "double_costs": rep.double}));
        }
        results.insert(span.into(), Value::Object(row));
    }
    let rpd = |who: &str| {
        results["whole replay"][who]["normal_costs"]["return_per_drawdown"]
            .as_f64()
            .unwrap_or(f64::NEG_INFINITY)
    };
    let turn_on = rpd("hidden calls") > rpd("core alone");
    let agree = drecs
        .iter()
        .zip(&hrecs)
        .filter(|(a, b)| a["action"] == b["action"] && a["days"] == b["days"])
        .count();
    let agreed = agree as f64 / drecs.len().max(1) as f64;
    let failed = drecs
        .iter()
        .chain(&hrecs)
        .filter(|r| r["failed"] == json!(true))
        .count();
    let model = drecs
        .first()
        .and_then(|r| r["model"].as_str())
        .unwrap_or("")
        .to_string();
    let out = json!({"model": model, "statements": drecs.len(), "calls_dated": drecs.len(), "calls_hidden": hrecs.len(),
        "failed_calls": failed, "agreed": agreed, "results": results, "answer": if turn_on { "turn on" } else { "leave off" },
        "rule": "turn the layer on only if the core with the hidden calls beats the core alone on return per drawdown over the whole replay",
        "ai_layer_changed": false, "caveat": CAVEAT});
    write_json(&ctx.path("results/bot1/07_ai/score.json"), &out)?;
    let sec = ctx.path("results/bot1/07_ai");
    write_csv(
        &sec.join("table.csv"),
        &[
            "span",
            "run",
            "return_per_year",
            "max_drawdown",
            "return_per_drawdown",
            "return_per_year_double_costs",
            "return_per_drawdown_double_costs",
        ],
        &table,
    )?;
    write_csv(
        &sec.join("equity.csv"),
        &["date", "run", "equity"],
        &eq_rows,
    )?;
    let calls_rows: Vec<Vec<String>> = drecs
        .iter()
        .zip(&hrecs)
        .map(|(a, b)| {
            vec![
                a["statement_date"].as_str().unwrap_or("").into(),
                a["core_held"].as_str().unwrap_or("").into(),
                format!("{} {}", a["action"].as_str().unwrap_or(""), a["days"]),
                a["reason"].as_str().unwrap_or("").into(),
                format!("{} {}", b["action"].as_str().unwrap_or(""), b["days"]),
                b["reason"].as_str().unwrap_or("").into(),
            ]
        })
        .collect();
    write_csv(
        &sec.join("calls.csv"),
        &[
            "statement_date",
            "core_held",
            "dated_call",
            "dated_reason",
            "hidden_call",
            "hidden_reason",
        ],
        &calls_rows,
    )?;

    let mut md = format!(
        "# The AI layer (Bot 1 Prompt 7)\n\nModel: `{model}` (the same for every call).\n\n{CAVEAT}\n\n\
        {} statements; {} dated calls and {} hidden calls, {failed} failed (counted as hold). The two passes agreed on {}% of calls. \
        Every call file is in results/ai_replay/dated and results/ai_replay/hidden, sealed by sha256 in results/ai_replay/sealed.json before scoring.\n\n\
        ## Results\n\n| span | run | return/yr | max DD | return/DD | return/yr at 2x costs |\n|---|---|---|---|---|---|\n",
        drecs.len(),
        drecs.len(),
        hrecs.len(),
        pct(agreed)
    );
    for r in &table {
        md.push_str(&format!(
            "| {} | {} | {}% | {}% | {} | {}% |\n",
            r[0],
            r[1],
            pct(r[2].parse().unwrap_or(f64::NAN)),
            pct(r[3].parse().unwrap_or(f64::NAN)),
            ratio(r[4].parse().ok()),
            pct(r[5].parse().unwrap_or(f64::NAN))
        ));
    }
    md.push_str(&format!("\n## The answer, set before scoring\n\nTurn the layer on only if the core with the hidden calls beats the core alone on return per drawdown over the whole replay: **{}** (hidden {} against core alone {}; dated {}). \
        If the dated calls do much better than the hidden ones, the model probably remembered what happened. ai_layer in config/system.yaml is unchanged and waits for Jeszie's yes.\n\n## Every call\n\n| statement | core held | dated call | reason | hidden call | reason |\n|---|---|---|---|---|---|\n",
        if turn_on { "turn on" } else { "leave off" }, ratio(Some(rpd("hidden calls"))), ratio(Some(rpd("core alone"))), ratio(Some(rpd("dated calls")))));
    for r in &calls_rows {
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            r[0],
            r[1],
            r[2],
            r[3].replace('|', "/"),
            r[4],
            r[5].replace('|', "/")
        ));
    }
    write_text(&ctx.path("reports/ai_layer.md"), &md)?;
    println!(
        "FINGERPRINT P7: statements={}, model={model}, calls dated={}, calls hidden={}, agreed={}%, core return/dd={}, dated return/dd={}, hidden return/dd={}, answer={}",
        drecs.len(),
        drecs.len(),
        hrecs.len(),
        pct(agreed),
        ratio(Some(rpd("core alone"))),
        ratio(Some(rpd("dated calls"))),
        ratio(Some(rpd("hidden calls"))),
        if turn_on { "turn on" } else { "leave off" }
    );
    Ok(())
}

fn main() -> Result<()> {
    let ctx = Ctx::load()?;
    match std::env::args().nth(1).as_deref() {
        Some("prepare") => prepare(&ctx),
        Some("call") => call(&ctx),
        Some("seal") => seal(&ctx),
        Some("score") => score(&ctx),
        _ => bail!("usage: bot1_ai prepare | call | seal | score"),
    }
}

#[cfg(test)]
mod tests {
    use super::one_sentence;

    #[test]
    fn one_sentence_check() {
        assert!(one_sentence(
            "The Fed sounds cautious about the U.S. economy."
        ));
        assert!(!one_sentence("Rates stay high. Growth slows."));
        assert!(!one_sentence("No full stop"));
    }
}
