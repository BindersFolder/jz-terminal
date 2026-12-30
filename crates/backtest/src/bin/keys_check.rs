use anyhow::Result;
use station_core::secrets::Env;

fn main() -> Result<()> {
    let env = Env::load(&backtest::out::root())?;
    for k in ["ANTHROPIC_API_KEY", "CLAUDE_MODEL"] {
        println!("{k}: {}", if env.is_set(k) { "set" } else { "not set" });
    }
    if let Some(k) = env.secret("ANTHROPIC_API_KEY") {
        let v = k.expose();
        println!(
            "key starts like an API key (sk-ant-api): {}",
            v.starts_with("sk-ant-api")
        );
        println!(
            "key starts like an admin or OAuth credential (sk-ant-admin / sk-ant-oat): {}",
            v.starts_with("sk-ant-admin") || v.starts_with("sk-ant-oat")
        );
        println!(
            "key holds a space, tab, quote or #: {}",
            v.contains([' ', '\t', '"', '\'', '#'])
        );
    }
    if let Some(m) = env.plain("CLAUDE_MODEL") {
        println!("CLAUDE_MODEL: {m}");
    }
    Ok(())
}
