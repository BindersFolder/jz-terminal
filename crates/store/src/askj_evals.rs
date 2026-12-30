use std::collections::{BTreeMap, HashMap};

use anyhow::{Result, bail, ensure};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::{Store, now};

pub const ASKJ_EVAL_ROLES: &[&str] = &["live", "quick", "deep", "replay", "custom"];
pub const ASKJ_EVAL_CAP: usize = 1000;
pub const ASKJ_FAVORITES_CAP: usize = 50;

#[cfg(test)]
pub(crate) const SCHEMA_59: &[&str] = &[
    "askj_eval_runs",
    "idx_askj_eval_runs_role_model",
    "askj_threads",
    "askj_model_favorites",
    "sqlite_autoindex_askj_model_favorites_1",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AskjEvalRun {
    pub id: i64,
    pub batch_id: String,
    pub role: String,
    pub prompt_title: String,
    pub prompt_text: String,
    pub context_symbol: String,
    pub replay_id: Option<i64>,
    pub model: String,
    pub provider: String,
    pub ok: bool,
    pub error: String,
    pub ttft_ms: i64,
    pub latency_ms: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read: i64,
    pub cost_usd: f64,
    pub tool_calls_ok: i64,
    pub tool_calls_err: i64,
    pub response_text: String,
    pub rating: Option<i64>,
    pub tags: String,
    pub notes: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewAskjEvalRun {
    pub batch_id: String,
    pub role: String,
    pub prompt_title: String,
    pub prompt_text: String,
    pub context_symbol: String,
    pub replay_id: Option<i64>,
    pub model: String,
    pub provider: String,
    pub ok: bool,
    pub error: String,
    pub ttft_ms: i64,
    pub latency_ms: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read: i64,
    pub cost_usd: f64,
    pub tool_calls_ok: i64,
    pub tool_calls_err: i64,
    pub response_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AskjEvalSummary {
    pub role: String,
    pub model: String,
    pub provider: String,
    pub runs: usize,
    pub ok_count: usize,
    pub ok_rate: f64,
    pub avg_ttft_ms: f64,
    pub avg_latency_ms: f64,
    pub avg_cost_usd: f64,
    pub tool_calls_ok: i64,
    pub tool_calls_err: i64,
    pub rated_count: usize,
    pub avg_rating: Option<f64>,
    pub top_tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatThreadInfo {
    pub id: i64,
    pub title: String,
    pub custom_title: bool,
    pub message_count: i64,
    pub preview: String,
    pub updated_at: String,
}

fn eval_row(r: &Row<'_>) -> rusqlite::Result<AskjEvalRun> {
    let ok: i64 = r.get("ok")?;
    Ok(AskjEvalRun {
        id: r.get("id")?,
        batch_id: r.get("batch_id")?,
        role: r.get("role")?,
        prompt_title: r.get("prompt_title")?,
        prompt_text: r.get("prompt_text")?,
        context_symbol: r.get("context_symbol")?,
        replay_id: r.get("replay_id")?,
        model: r.get("model")?,
        provider: r.get("provider")?,
        ok: ok != 0,
        error: r.get("error")?,
        ttft_ms: r.get("ttft_ms")?,
        latency_ms: r.get("latency_ms")?,
        input_tokens: r.get("input_tokens")?,
        output_tokens: r.get("output_tokens")?,
        cache_read: r.get("cache_read")?,
        cost_usd: r.get("cost_usd")?,
        tool_calls_ok: r.get("tool_calls_ok")?,
        tool_calls_err: r.get("tool_calls_err")?,
        response_text: r.get("response_text")?,
        rating: r.get("rating")?,
        tags: r.get("tags")?,
        notes: r.get("notes")?,
        created_at: r.get("created_at")?,
    })
}

fn clip(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

fn thread_preview(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    if chars.len() <= max {
        flat
    } else {
        let mut out: String = chars.into_iter().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

impl Store {
    pub fn insert_askj_eval(&self, row: &NewAskjEvalRun) -> Result<AskjEvalRun> {
        let role = row.role.trim().to_ascii_lowercase();
        ensure!(
            ASKJ_EVAL_ROLES.contains(&role.as_str()),
            "role must be live, quick, deep, replay, or custom"
        );
        let model = clip(&row.model, 120);
        ensure!(!model.is_empty(), "model is required");
        let ts = now();
        let c = self.conn();
        let count: i64 = c.query_row("SELECT COUNT(*) FROM askj_eval_runs", [], |r| r.get(0))?;
        if count as usize >= ASKJ_EVAL_CAP {
            c.execute(
                "DELETE FROM askj_eval_runs WHERE id IN (SELECT id FROM askj_eval_runs ORDER BY id ASC LIMIT ?1)",
                params![(count as usize - ASKJ_EVAL_CAP + 1) as i64],
            )?;
        }
        c.execute(
            "INSERT INTO askj_eval_runs \
             (batch_id, role, prompt_title, prompt_text, context_symbol, replay_id, model, provider, \
              ok, error, ttft_ms, latency_ms, input_tokens, output_tokens, cache_read, cost_usd, \
              tool_calls_ok, tool_calls_err, response_text, rating, tags, notes, created_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,NULL,'','',?20)",
            params![
                clip(&row.batch_id, 64),
                role,
                clip(&row.prompt_title, 120),
                clip(&row.prompt_text, 2500),
                clip(&row.context_symbol, 24).to_ascii_uppercase(),
                row.replay_id,
                model,
                clip(&row.provider, 40),
                if row.ok { 1 } else { 0 },
                clip(&row.error, 800),
                row.ttft_ms.max(0),
                row.latency_ms.max(0),
                row.input_tokens.max(0),
                row.output_tokens.max(0),
                row.cache_read.max(0),
                row.cost_usd.max(0.0),
                row.tool_calls_ok.max(0),
                row.tool_calls_err.max(0),
                clip(&row.response_text, 8000),
                ts,
            ],
        )?;
        let id = c.last_insert_rowid();
        let out = c.query_row(
            "SELECT * FROM askj_eval_runs WHERE id = ?1",
            params![id],
            eval_row,
        )?;
        Ok(out)
    }

    pub fn list_askj_evals(
        &self,
        role: Option<&str>,
        model: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AskjEvalRun>> {
        let role_f = role
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty() && s != "all");
        let model_f = model
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let cap = limit.clamp(1, 200) as i64;
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT * FROM askj_eval_runs \
             WHERE (?1 IS NULL OR role = ?1) \
               AND (?2 IS NULL OR LOWER(model) LIKE '%' || ?2 || '%') \
             ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![role_f, model_f, cap], eval_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn rate_askj_eval(
        &self,
        id: i64,
        rating: Option<i64>,
        tags: Option<&str>,
        notes: Option<&str>,
    ) -> Result<Option<AskjEvalRun>> {
        if let Some(r) = rating {
            ensure!((1..=5).contains(&r), "rating must be 1 to 5");
        }
        let c = self.conn();
        let existing = c
            .query_row(
                "SELECT * FROM askj_eval_runs WHERE id = ?1",
                params![id],
                eval_row,
            )
            .optional()?;
        let Some(cur) = existing else {
            return Ok(None);
        };
        let next_rating = rating.or(cur.rating);
        let next_tags = match tags {
            Some(t) => clip(t, 240),
            None => cur.tags,
        };
        let next_notes = match notes {
            Some(n) => clip(n, 600),
            None => cur.notes,
        };
        c.execute(
            "UPDATE askj_eval_runs SET rating = ?1, tags = ?2, notes = ?3 WHERE id = ?4",
            params![next_rating, next_tags, next_notes, id],
        )?;
        Ok(Some(c.query_row(
            "SELECT * FROM askj_eval_runs WHERE id = ?1",
            params![id],
            eval_row,
        )?))
    }

    pub fn delete_askj_eval(&self, id: i64) -> Result<bool> {
        let n = self
            .conn()
            .execute("DELETE FROM askj_eval_runs WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    pub fn askj_eval_leaderboard(&self, role: Option<&str>) -> Result<Vec<AskjEvalSummary>> {
        let runs = self.list_askj_evals(role, None, 200)?;
        struct Acc {
            provider: String,
            runs: usize,
            ok_count: usize,
            ttft_sum: f64,
            ttft_n: usize,
            lat_sum: f64,
            cost_sum: f64,
            tc_ok: i64,
            tc_err: i64,
            rat_sum: f64,
            rat_n: usize,
            tags: HashMap<String, usize>,
        }
        let mut map: BTreeMap<(String, String), Acc> = BTreeMap::new();
        for r in runs {
            let entry = map.entry((r.role.clone(), r.model.clone())).or_insert(Acc {
                provider: r.provider.clone(),
                runs: 0,
                ok_count: 0,
                ttft_sum: 0.0,
                ttft_n: 0,
                lat_sum: 0.0,
                cost_sum: 0.0,
                tc_ok: 0,
                tc_err: 0,
                rat_sum: 0.0,
                rat_n: 0,
                tags: HashMap::new(),
            });
            entry.runs += 1;
            if r.ok {
                entry.ok_count += 1;
            }
            if r.ttft_ms > 0 {
                entry.ttft_sum += r.ttft_ms as f64;
                entry.ttft_n += 1;
            }
            entry.lat_sum += r.latency_ms as f64;
            entry.cost_sum += r.cost_usd;
            entry.tc_ok += r.tool_calls_ok;
            entry.tc_err += r.tool_calls_err;
            if let Some(rt) = r.rating {
                entry.rat_sum += rt as f64;
                entry.rat_n += 1;
            }
            for t in r.tags.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                *entry.tags.entry(t.to_string()).or_insert(0) += 1;
            }
        }
        let mut out: Vec<AskjEvalSummary> = map
            .into_iter()
            .map(|((role, model), a)| {
                let mut tag_vec: Vec<(String, usize)> = a.tags.into_iter().collect();
                tag_vec.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
                let top_tags = tag_vec.into_iter().take(4).map(|(k, _)| k).collect();
                AskjEvalSummary {
                    role,
                    model,
                    provider: a.provider,
                    runs: a.runs,
                    ok_count: a.ok_count,
                    ok_rate: if a.runs > 0 {
                        a.ok_count as f64 / a.runs as f64
                    } else {
                        0.0
                    },
                    avg_ttft_ms: if a.ttft_n > 0 {
                        a.ttft_sum / a.ttft_n as f64
                    } else {
                        0.0
                    },
                    avg_latency_ms: if a.runs > 0 {
                        a.lat_sum / a.runs as f64
                    } else {
                        0.0
                    },
                    avg_cost_usd: if a.runs > 0 {
                        a.cost_sum / a.runs as f64
                    } else {
                        0.0
                    },
                    tool_calls_ok: a.tc_ok,
                    tool_calls_err: a.tc_err,
                    rated_count: a.rat_n,
                    avg_rating: if a.rat_n > 0 {
                        Some(a.rat_sum / a.rat_n as f64)
                    } else {
                        None
                    },
                    top_tags,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.avg_rating
                .unwrap_or(-1.0)
                .total_cmp(&a.avg_rating.unwrap_or(-1.0))
                .then_with(|| b.ok_rate.total_cmp(&a.ok_rate))
                .then_with(|| a.avg_latency_ms.total_cmp(&b.avg_latency_ms))
        });
        Ok(out)
    }

    pub fn chat_conversation_exists(&self, id: i64) -> Result<bool> {
        let found: Option<i64> = self
            .conn()
            .query_row(
                "SELECT id FROM chat_conversations WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn list_chat_threads(&self, limit: usize) -> Result<Vec<ChatThreadInfo>> {
        let cap = limit.clamp(1, 100) as i64;
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT c.id, \
                    COALESCE(t.title, '') AS custom_title, \
                    (SELECT COUNT(*) FROM chat_messages m WHERE m.conversation_id = c.id) AS msg_count, \
                    COALESCE((SELECT m.text FROM chat_messages m WHERE m.conversation_id = c.id AND m.role = 'user' ORDER BY m.id ASC LIMIT 1), '') AS first_user, \
                    COALESCE((SELECT MAX(m.created_at) FROM chat_messages m WHERE m.conversation_id = c.id), t.updated_at, c.started_at) AS last_at \
             FROM chat_conversations c \
             LEFT JOIN askj_threads t ON t.conversation_id = c.id \
             ORDER BY last_at DESC, c.id DESC \
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![cap], |r| {
            let id: i64 = r.get(0)?;
            let custom: String = r.get(1)?;
            let msg_count: i64 = r.get(2)?;
            let first_user: String = r.get(3)?;
            let updated_at: String = r.get(4)?;
            let has_custom = !custom.trim().is_empty();
            let title = if has_custom {
                custom.trim().to_string()
            } else if !first_user.trim().is_empty() {
                thread_preview(&first_user, 56)
            } else {
                "New thread".to_string()
            };
            Ok(ChatThreadInfo {
                id,
                title,
                custom_title: has_custom,
                message_count: msg_count,
                preview: thread_preview(&first_user, 80),
                updated_at,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn rename_chat_thread(&self, conversation_id: i64, title: &str) -> Result<bool> {
        let clean = clip(title, 80);
        ensure!(!clean.is_empty(), "title must be 1 to 80 characters");
        if !self.chat_conversation_exists(conversation_id)? {
            return Ok(false);
        }
        let ts = now();
        self.conn().execute(
            "INSERT INTO askj_threads (conversation_id, title, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT(conversation_id) DO UPDATE SET title = excluded.title, updated_at = excluded.updated_at",
            params![conversation_id, clean, ts],
        )?;
        Ok(true)
    }

    pub fn delete_chat_thread(&self, conversation_id: i64) -> Result<i64> {
        if !self.chat_conversation_exists(conversation_id)? {
            bail!("thread {conversation_id} not found");
        }
        let c = self.conn();
        c.execute(
            "DELETE FROM chat_tool_calls WHERE message_id IN (SELECT id FROM chat_messages WHERE conversation_id = ?1)",
            params![conversation_id],
        )?;
        c.execute(
            "DELETE FROM chat_messages WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        c.execute(
            "DELETE FROM askj_threads WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        c.execute(
            "DELETE FROM chat_conversations WHERE id = ?1",
            params![conversation_id],
        )?;
        let next: Option<i64> =
            c.query_row("SELECT MAX(id) FROM chat_conversations", [], |r| r.get(0))?;
        match next {
            Some(id) => Ok(id),
            None => {
                c.execute(
                    "INSERT INTO chat_conversations (started_at) VALUES (?1)",
                    params![now()],
                )?;
                Ok(c.last_insert_rowid())
            }
        }
    }

    pub fn list_model_favorites(&self) -> Result<Vec<String>> {
        let c = self.conn();
        let mut stmt =
            c.prepare("SELECT model FROM askj_model_favorites ORDER BY pinned_at ASC, model ASC")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn set_model_favorite(&self, model: &str, pinned: bool) -> Result<Vec<String>> {
        let clean = clip(model, 120);
        ensure!(!clean.is_empty(), "model is required");
        if pinned {
            let count: i64 =
                self.conn()
                    .query_row("SELECT COUNT(*) FROM askj_model_favorites", [], |r| {
                        r.get(0)
                    })?;
            if count as usize >= ASKJ_FAVORITES_CAP {
                bail!("at most {ASKJ_FAVORITES_CAP} pinned favorite models");
            }
            self.conn().execute(
                "INSERT INTO askj_model_favorites (model, pinned_at) VALUES (?1, ?2) \
                 ON CONFLICT(model) DO NOTHING",
                params![clean, now()],
            )?;
        } else {
            self.conn().execute(
                "DELETE FROM askj_model_favorites WHERE model = ?1",
                params![clean],
            )?;
        }
        self.list_model_favorites()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evals_insert_rate_leaderboard_and_delete() {
        let s = Store::open_in_memory().unwrap();
        let r1 = s
            .insert_askj_eval(&NewAskjEvalRun {
                batch_id: "b1".into(),
                role: "live".into(),
                prompt_title: "L2 SPY".into(),
                prompt_text: "read book".into(),
                context_symbol: "spy".into(),
                replay_id: None,
                model: "gemini-3.5-flash-lite".into(),
                provider: "gemini".into(),
                ok: true,
                error: String::new(),
                ttft_ms: 180,
                latency_ms: 420,
                input_tokens: 300,
                output_tokens: 80,
                cache_read: 0,
                cost_usd: 0.0002,
                tool_calls_ok: 1,
                tool_calls_err: 0,
                response_text: "Thin ask wall.".into(),
            })
            .unwrap();
        assert_eq!(r1.context_symbol, "SPY");
        let rated = s
            .rate_askj_eval(r1.id, Some(5), Some("fast, sharp L2"), Some("nice"))
            .unwrap()
            .unwrap();
        assert_eq!(rated.rating, Some(5));
        assert_eq!(rated.tags, "fast, sharp L2");

        let board = s.askj_eval_leaderboard(Some("live")).unwrap();
        assert_eq!(board.len(), 1);
        assert_eq!(board[0].avg_rating, Some(5.0));
        assert_eq!(board[0].top_tags, vec!["fast", "sharp L2"]);

        assert!(s.delete_askj_eval(r1.id).unwrap());
        assert!(s.list_askj_evals(None, None, 10).unwrap().is_empty());
    }

    #[test]
    fn threads_rename_auto_title_and_delete_creates_fresh() {
        let s = Store::open_in_memory().unwrap();
        let c1 = s.chat_conversation().unwrap();
        s.add_chat_message(c1, "user", "Check NVDA spread before open", "done")
            .unwrap();
        let list = s.list_chat_threads(20).unwrap();
        assert_eq!(list[0].id, c1);
        assert_eq!(list[0].title, "Check NVDA spread before open");
        assert!(!list[0].custom_title);

        assert!(s.rename_chat_thread(c1, "NVDA Prep").unwrap());
        let list2 = s.list_chat_threads(20).unwrap();
        assert_eq!(list2[0].title, "NVDA Prep");
        assert!(list2[0].custom_title);

        let next = s.delete_chat_thread(c1).unwrap();
        assert!(s.chat_conversation_exists(next).unwrap());
        assert!(s.chat_messages(next, 10).unwrap().is_empty());
        assert_eq!(s.list_chat_threads(20).unwrap()[0].title, "New thread");
    }

    #[test]
    fn model_favorites_pin_and_unpin() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.list_model_favorites().unwrap().is_empty());
        let favs = s
            .set_model_favorite("venice:openai-gpt-54-mini", true)
            .unwrap();
        assert_eq!(favs, vec!["venice:openai-gpt-54-mini"]);
        let favs2 = s
            .set_model_favorite("venice:openai-gpt-54-mini", false)
            .unwrap();
        assert!(favs2.is_empty());
    }
}
