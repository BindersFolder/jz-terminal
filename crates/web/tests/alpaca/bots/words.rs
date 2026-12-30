//! Typed words: the card they give, the question they lead to, and what goes on to the chat.

use super::*;

fn bare(when: Value, act: Value) -> String {
    let rule = json!({"watch": {"stock": "QMVR", "when": when}, "do": act});
    json!({"kind": "rule", "rule": rule}).to_string()
}

impl Bots {
    /// The model's next answer, whatever it is asked.
    fn next(&self, answer: &str) {
        *self.model.by_hand.lock().unwrap() = Some(answer.into());
    }
}

#[tokio::test]
async fn a_price_changed_by_hand_takes_its_filled_in_limit_along() {
    let b = Bots::new().await;
    for (to, limit) in [("5.10", "5.15"), ("4.90", "4.94")] {
        let card = b.sentence(1).await;
        let id = card["bot"]["id"].as_i64().unwrap();
        let mut rule = card["bot"]["rule"].clone();
        rule["watch"]["when"] = json!({"over": to});
        let path = format!("/api/bots/{id}/rule");
        let (s, v) = b.e.w.post(&path, json!({"version": 1, "rule": rule})).await;
        assert_eq!(s, StatusCode::OK, "{to}: {v}");
        assert_eq!(v["bot"]["rule"]["do"]["not_over"], limit, "{v}");
        let filled = v["bot"]["filled_in"].as_array().unwrap();
        assert!(filled.contains(&json!("do.not_over")), "{v}");
    }
}

#[tokio::test]
async fn a_percent_rule_says_what_it_pays_over() {
    let b = Bots::new().await;
    b.e.price(Source::Sip, "ZLTX", stock(4.35, 4.0));
    let card = b.sentence(6).await;
    let act = line(&card["bot"], "do");
    assert!(!act.contains("the price then"), "{act}");
    assert!(act.contains("paying up to $4.44"), "{act}");
}

#[tokio::test]
async fn an_answer_nobody_can_read_keeps_the_question() {
    let b = Bots::new().await;
    b.chat("bot, Buy GRTW when it breaks out.").await;
    assert_eq!(b.all().await.len(), 1);
    b.next("I cannot do that.");
    b.chat("Over $7.50 I think").await;
    // The question is still open, in the chat and on the card.
    assert_eq!(b.all().await[0]["state"], "asking");
    let live = b.chat("Over $7.50, stop at $7.10").await;
    let all = b.all().await;
    assert_eq!((all.len(), &all[0]["name"]), (1, &json!("GRTW over $7.50")));
    assert_eq!(all[0]["message_id"], live["message_id"]);
}

#[tokio::test]
async fn an_answer_that_says_hey_bot_is_still_the_answer() {
    let b = Bots::new().await;
    b.chat("bot, Buy GRTW when it breaks out.").await;
    b.chat("Hey bot, over $7.50, stop at $7.10").await;
    let all = b.all().await;
    assert_eq!((all.len(), &all[0]["name"]), (1, &json!("GRTW over $7.50")));
}

#[tokio::test]
async fn long_words_and_an_odd_answer_go_on_to_the_chat() {
    let b = Bots::new().await;
    let long = format!("Bot fills looked odd today. {}", "And so on. ".repeat(120));
    let live = b.chat(&long).await;
    assert_eq!(
        (&live["status"], &live["text"]),
        (&json!("done"), &json!(CHAT_WORDS))
    );
    b.next("I cannot do that.");
    let live = b.chat("bot fills looked odd today").await;
    assert_eq!(
        (&live["status"], &live["text"]),
        (&json!("done"), &json!(CHAT_WORDS))
    );
}

#[tokio::test]
async fn one_answer_in_a_fence_or_with_a_word_before_it_is_read() {
    let b = Bots::new().await;
    let good = bare(
        json!({"over": "5.00"}),
        json!({"act": "buy", "stop": {"price": "4.80"}}),
    );
    for around in [
        format!("```json\n{good}\n```"),
        format!("Here is the rule: {good}"),
        format!("{good}\nIt starts when you press Start."),
    ] {
        let v = b.given("Buy QMVR over $5.00, stop $4.80", &around).await;
        assert_eq!(v["kind"], "draft", "{around}: {v}");
    }
}

#[tokio::test]
async fn a_stop_that_cannot_be_put_in_the_rule_is_asked_for_once_more() {
    let b = Bots::new().await;
    let none = bare(json!({"over": "5.00"}), json!({"act": "buy"}));
    let v = b.given("Buy QMVR over $5.00", &none).await;
    let id = v["bot"]["id"].as_i64();
    b.next(&none);
    let v = b.typed("below the last low", id).await;
    assert_eq!(v["kind"], "asking", "{v}");
    let q = "Give the stop as a price, dollars or a percent.";
    assert_eq!(v["bot"]["questions"][0]["words"], q);
    b.next(&none);
    let v = b.typed("none", id).await;
    assert_eq!(v["kind"], "draft", "{v}");
    assert!(line(&v["bot"], "do").ends_with("No stop"), "{v}");
}

#[tokio::test]
async fn a_number_the_rule_does_not_hold_is_named() {
    let b = Bots::new().await;
    let good = bare(
        json!({"over": "5.00"}),
        json!({"act": "buy", "stop": {"price": "4.80"}}),
    );
    let words = "Buy QMVR over $5.00, stop $4.80, sell at 5.60";
    let v = b.given(words, &good).await;
    assert!(
        notes(&v["bot"]).contains(&"Not used from your words: 5.60."),
        "{v}"
    );
}

#[tokio::test]
async fn a_question_from_a_ready_made_button_is_no_answer_to_a_bot() {
    let b = Bots::new().await;
    b.chat("bot, Buy GRTW when it breaks out.").await;
    let ready = json!({"text": "Scan the day's highs", "ready_made": true});
    let (s, v) = b.e.w.post("/api/claude/send", ready).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(b.answered().await["text"], CHAT_WORDS);
    assert_eq!(b.all().await[0]["state"], "asking");
}

#[tokio::test]
async fn an_answer_about_another_stock_is_a_bot_of_its_own() {
    let b = Bots::new().await;
    b.chat("bot, Buy GRTW when it breaks out.").await;
    b.next(&bare(json!({"over": "5.00"}), json!({"act": "buy"})));
    b.chat("Hey bot, buy QMVR over 5.00").await;
    let all = b.all().await;
    let states: Vec<_> = all.iter().map(|v| (&v["said"], &v["state"])).collect();
    let want = [
        (&json!("Hey bot, buy QMVR over 5.00"), &json!("asking")),
        (
            &json!("bot, Buy GRTW when it breaks out."),
            &json!("asking"),
        ),
    ];
    assert_eq!(states, want);
}

#[tokio::test]
async fn the_check_reads_as_askj_does_keeps_no_bot_and_ends_with_the_days_money() {
    let b = Bots::new().await;
    let said: Vec<String> = [1, 8, 2]
        .map(|n| recorded().into_iter().find(|r| r["n"] == n).unwrap()["said"].clone())
        .map(|v| v.as_str().unwrap().into())
        .into();
    let st = &b.e.w.store;
    let day = "2026-12-04";
    let check = || {
        let mut out = vec![];
        let mut say = |l: String| out.push(l);
        web::chat::check_bots(st, b.model.as_ref(), day, b.e.now(), &said, &mut say);
        out
    };
    let out = check();
    assert_eq!(out[0], format!("1. {}", said[0]));
    let has = |t: &str| out.iter().any(|l| l.trim() == t);
    for line in [
        "Watch: QMVR trades over $5.00",
        "Do: Buy 80 shares (once), (paying up to $5.05). Stop $4.80",
        "Not yet: pullbacks, and finding stocks by itself. For now, name one stock and a price.",
        "$0.0000",
    ] {
        assert!(has(line), "{line}: {out:#?}");
    }
    assert!(
        out.iter().any(|l| l.trim().starts_with("Asks: ")),
        "{out:#?}"
    );
    assert_eq!(b.all().await, Vec::<Value>::new());
    // The very request that typed words lead to.
    let checked = b.model.bodies.lock().unwrap()[0].clone();
    b.typed(&said[0], None).await;
    assert_eq!(b.model.bodies.lock().unwrap().last(), Some(&checked));
    st.record_claude_usage(day, "m", [0; 4], 1000.0, 0, "x")
        .unwrap();
    assert_eq!(check().len(), 1);
}

#[tokio::test]
async fn a_day_that_is_named_and_is_the_day_it_runs_on_is_not_left_out() {
    let b = Bots::new().await;
    let rule = bare(
        json!({"over": "5"}),
        json!({"act": "buy", "stop": {"price": "4.80"}}),
    );
    let note = |v: &Value| {
        let all = notes(&v["bot"]).into_iter();
        let mut left: Vec<_> = all
            .filter_map(|n| n.strip_prefix("Not used from your words: "))
            .collect();
        left.pop().unwrap_or("").to_string()
    };
    let monday = "Hey bot, Monday if QMVR goes over 5 buy, stop 4.80";
    // On a Friday morning it would run today.
    let v = b.given(monday, &rule).await;
    assert_eq!(note(&v), "monday.");
    let id = v["bot"]["id"].as_i64().unwrap();
    // From the evening on it runs on Monday.
    b.e.go_to(at_ny(4, 21, 0, 0));
    assert_eq!(note(&b.one(id).await), "");
    assert_eq!(note(&b.given(monday, &rule).await), "");
    b.e.go_to(at_ny(3, 21, 0, 0));
    for (words, left) in [
        ("tomorrow", ""),
        ("on friday", ""),
        ("until friday", "until friday."),
        ("on monday", "monday."),
        ("every friday", "every friday."),
    ] {
        let words = format!("Buy QMVR over 5, stop 4.80, {words}");
        assert_eq!(note(&b.given(&words, &rule).await), left, "{words}");
    }
}
