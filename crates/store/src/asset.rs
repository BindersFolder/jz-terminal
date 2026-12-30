use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};

/// What a kept Webull or Alpaca order row is in. A row kept before crypto reads as a stock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OrderAsset {
    #[default]
    Stock,
    Crypto,
}

impl OrderAsset {
    pub fn word(self) -> &'static str {
        match self {
            OrderAsset::Stock => "stock",
            OrderAsset::Crypto => "crypto",
        }
    }
}

impl FromSql for OrderAsset {
    fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
        match v.as_str()? {
            "stock" => Ok(OrderAsset::Stock),
            "crypto" => Ok(OrderAsset::Crypto),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}
