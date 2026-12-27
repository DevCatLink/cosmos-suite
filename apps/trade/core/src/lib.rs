//! The part of Cosmos Trade that needs no window and no network: play-money accounts and their orders, trading
//! hours, the made-up practice market, and reading Alpaca's answers. Nothing in here can reach a broker.

pub mod account;
pub mod alpaca;
pub mod gold;
pub mod lines;
pub mod money;
pub mod practice;
pub mod race;
pub mod time;

use serde::{Deserialize, Serialize};

/// What is traded: it decides the trading hours and where prices come from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum Class { Stock, Crypto, Practice, Metal }

/// The latest price of one symbol, in dollars.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Quote {
    pub last: f64,
    pub bid: f64,
    pub ask: f64,
    /// When `last` was traded (Unix seconds).
    pub at: i64,
    /// Close of the day before the one `day_start` belongs to.
    pub prev_close: f64,
    /// Start of the last trading day that has prices.
    pub day_start: i64,
}

impl Quote {
    /// Bid and ask count only when they are close together. Outside the busy hours, and on a single small
    /// exchange like IEX, they can be far from any real price, so the last trade is used then.
    fn spread_ok(&self) -> bool { self.bid > 0.0 && self.ask >= self.bid && (self.ask - self.bid) / self.ask <= 0.01 && (self.ask / self.last - 1.0).abs() < 0.02 }
    pub fn buy_price(&self) -> f64 { if self.spread_ok() { self.ask } else { self.last } }
    pub fn sell_price(&self) -> f64 { if self.spread_ok() { self.bid } else { self.last } }
    pub fn change(&self) -> f64 { if self.prev_close > 0.0 { self.last - self.prev_close } else { 0.0 } }
    pub fn change_pct(&self) -> f64 { if self.prev_close > 0.0 { (self.last / self.prev_close - 1.0) * 100.0 } else { 0.0 } }
}

/// Open, high, low and close of one stretch of time that starts at `t`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar { pub t: i64, pub o: f64, pub h: f64, pub l: f64, pub c: f64, pub v: f64 }
