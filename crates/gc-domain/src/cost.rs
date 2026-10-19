//! What a project's agents have cost: tokens by day, model family and
//! feature ([`Spend`]), and what they would cost at API prices
//! ([`Prices`]).
//!
//! On a Claude subscription nothing is paid per token, so a cost here is
//! the API-equivalent price of the tokens spent, never money paid: a
//! screen says it with "≈". Money is kept in whole micro-dollars
//! ([`Micros`]), so every type stays `Eq` and sums are exact.
//!
//! A [`Spend`] keeps tokens, not money: the prices are settings, and a
//! change to them shows at once, without reading anything again.

use std::collections::BTreeMap;

use jiff::civil::Date;

/// An amount of US dollars, in millionths.
pub type Micros = u64;

/// One dollar, in [`Micros`].
pub const DOLLAR: Micros = 1_000_000;

/// A family of Claude models, which share a price.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Family {
    /// Fable, such as `claude-fable-5-1`.
    Fable,
    /// Opus, such as `claude-opus-5-5`.
    Opus,
    /// Sonnet, such as `claude-sonnet-5-5`.
    Sonnet,
    /// Haiku, such as `claude-haiku-5-5`.
    Haiku,
    /// Any other model: counted, never priced.
    Other,
}

impl Family {
    /// The family of `model`, by the name in its id.
    ///
    /// ```
    /// use gc_domain::cost::Family;
    ///
    /// assert_eq!(Family::of("claude-opus-5-5"), Family::Opus);
    /// assert_eq!(Family::of("claude-3-5-haiku-20241022"), Family::Haiku);
    /// assert_eq!(Family::of("<synthetic>"), Family::Other);
    /// ```
    pub fn of(model: &str) -> Self {
        let model = model.to_ascii_lowercase();
        [
            ("fable", Self::Fable),
            ("opus", Self::Opus),
            ("sonnet", Self::Sonnet),
            ("haiku", Self::Haiku),
        ]
        .into_iter()
        .find_map(|(name, family)| model.contains(name).then_some(family))
        .unwrap_or(Self::Other)
    }

    /// Its name, in lowercase, such as `opus`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Fable => "fable",
            Self::Opus => "opus",
            Self::Sonnet => "sonnet",
            Self::Haiku => "haiku",
            Self::Other => "other",
        }
    }
}

/// Tokens spent, by how they are priced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Usage {
    /// Fresh input.
    pub input: u64,
    /// Output, thinking included.
    pub output: u64,
    /// Input written to the cache for five minutes.
    pub cache_write_5m: u64,
    /// Input written to the cache for an hour.
    pub cache_write_1h: u64,
    /// Input read from the cache.
    pub cache_read: u64,
}

impl Usage {
    /// Every token, of every kind.
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_write_5m + self.cache_write_1h + self.cache_read
    }

    /// The same, with `other`'s tokens added.
    #[must_use]
    pub fn plus(self, other: Self) -> Self {
        Self {
            input: self.input + other.input,
            output: self.output + other.output,
            cache_write_5m: self.cache_write_5m + other.cache_write_5m,
            cache_write_1h: self.cache_write_1h + other.cache_write_1h,
            cache_read: self.cache_read + other.cache_read,
        }
    }

    /// The greater of each kind of the two: what one message's usage
    /// is, told twice as it streamed (its output grows), in any order.
    #[must_use]
    pub fn max(self, other: Self) -> Self {
        Self {
            input: self.input.max(other.input),
            output: self.output.max(other.output),
            cache_write_5m: self.cache_write_5m.max(other.cache_write_5m),
            cache_write_1h: self.cache_write_1h.max(other.cache_write_1h),
            cache_read: self.cache_read.max(other.cache_read),
        }
    }
}

/// What a family's tokens cost, per million of each kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Price {
    /// Fresh input.
    pub input: Micros,
    /// Output.
    pub output: Micros,
    /// Writing to the cache for five minutes.
    pub cache_write_5m: Micros,
    /// Writing to the cache for an hour.
    pub cache_write_1h: Micros,
    /// Reading from the cache.
    pub cache_read: Micros,
}

impl Price {
    /// A price from dollars per million tokens: input, output, cache
    /// writes for five minutes and for an hour, cache reads.
    pub const fn new(dollars: [f64; 5]) -> Self {
        Self {
            input: from_dollars(dollars[0]),
            output: from_dollars(dollars[1]),
            cache_write_5m: from_dollars(dollars[2]),
            cache_write_1h: from_dollars(dollars[3]),
            cache_read: from_dollars(dollars[4]),
        }
    }

    /// What `usage` costs at this price, rounded down to the micro-dollar.
    ///
    /// ```
    /// use gc_domain::cost::{DOLLAR, Price, Usage};
    ///
    /// let opus = Price::new([4.0, 20.0, 5.0, 8.0, 0.2]);
    /// let usage = Usage { input: 1_000_000, output: 500_000, ..Usage::default() };
    /// assert_eq!(opus.of(&usage), 14 * DOLLAR);
    /// ```
    pub fn of(&self, usage: &Usage) -> Micros {
        let pairs = [
            (usage.input, self.input),
            (usage.output, self.output),
            (usage.cache_write_5m, self.cache_write_5m),
            (usage.cache_write_1h, self.cache_write_1h),
            (usage.cache_read, self.cache_read),
        ];
        let sum: u128 = pairs
            .iter()
            .map(|&(tokens, price)| u128::from(tokens) * u128::from(price))
            .sum();
        Micros::try_from(sum / 1_000_000).unwrap_or(Micros::MAX)
    }

    /// A price as a setting writes it: five amounts in dollars per
    /// million tokens, in [`Price::new`]'s order, apart by `/`, commas
    /// or spaces; or why it doesn't read so.
    ///
    /// ```
    /// use gc_domain::cost::Price;
    ///
    /// let price = Price::parse("4 / 20 / 5 / 8 / 0.20").unwrap();
    /// assert_eq!(price, Price::new([4.0, 20.0, 5.0, 8.0, 0.2]));
    /// assert_eq!(price.to_string(), "4 / 20 / 5 / 8 / 0.20");
    /// assert!(Price::parse("4 / 20").is_err());
    /// assert!(Price::parse("4 / 20 / 5 / 8 / free").is_err());
    /// ```
    pub fn parse(text: &str) -> Result<Self, String> {
        let amounts: Vec<&str> = text
            .split(|c: char| c == '/' || c == ',' || c.is_whitespace())
            .filter(|part| !part.is_empty())
            .collect();
        let [input, output, write_5m, write_1h, read] = amounts[..] else {
            return Err(
                "five amounts, $ per million tokens: input / output / cache write 5m / 1h / cache read"
                    .into(),
            );
        };
        Ok(Self {
            input: micros(input)?,
            output: micros(output)?,
            cache_write_5m: micros(write_5m)?,
            cache_write_1h: micros(write_1h)?,
            cache_read: micros(read)?,
        })
    }
}

impl std::fmt::Display for Price {
    /// As [`Price::parse`] reads it, each amount as short as it goes.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let amounts = [
            self.input,
            self.output,
            self.cache_write_5m,
            self.cache_write_1h,
            self.cache_read,
        ];
        let words: Vec<String> = amounts.iter().map(|m| plain(*m)).collect();
        f.write_str(&words.join(" / "))
    }
}

/// `dollars` in micro-dollars, rounded to the nearest: `0.2` isn't
/// exact as a float.
const fn from_dollars(dollars: f64) -> Micros {
    (dollars * DOLLAR as f64 + 0.5) as Micros
}

/// `0.125` dollars as micro-dollars; not a negative amount, nor one
/// finer than a micro-dollar.
fn micros(text: &str) -> Result<Micros, String> {
    let text = text.trim_start_matches('$');
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let fits = !text.is_empty()
        && whole.chars().all(|c| c.is_ascii_digit())
        && fraction.chars().all(|c| c.is_ascii_digit())
        && fraction.len() <= 6;
    if !fits {
        return Err(format!("{text:?} isn't an amount in dollars"));
    }
    let whole: Micros = if whole.is_empty() {
        0
    } else {
        whole.parse().map_err(|_| format!("{text:?} is too much"))?
    };
    let fraction: Micros = format!("{fraction:0<6}").parse().unwrap_or(0);
    Ok(whole.saturating_mul(DOLLAR).saturating_add(fraction))
}

/// Micro-dollars as a plain amount: whole dollars bare, else at least
/// cents, such as `4`, `0.20` or `0.125`.
fn plain(micros: Micros) -> String {
    let (whole, fraction) = (micros / DOLLAR, micros % DOLLAR);
    if fraction == 0 {
        return whole.to_string();
    }
    let digits = format!("{fraction:06}");
    let digits = digits.trim_end_matches('0');
    format!("{whole}.{digits:0<2}")
}

/// The prices of each family, per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prices {
    /// Fable's.
    pub fable: Price,
    /// Opus's.
    pub opus: Price,
    /// Sonnet's.
    pub sonnet: Price,
    /// Haiku's.
    pub haiku: Price,
}

impl Prices {
    /// Anthropic's published API prices for each family's current
    /// model, as of 2026-10-06, in dollars per million tokens (input,
    /// output, cache write 5m, cache write 1h, cache read): Fable 5.1
    /// 10 / 50 / 12.50 / 20 / 0.25, Opus 5.5 4 / 20 / 5 / 8 / 0.20,
    /// Sonnet 5.5 2 / 10 / 2.50 / 4 / 0.20, Haiku 5.5 0.10 / 0.50 /
    /// 0.125 / 0.20 / 0.01. Cache writes are 1.25 times input for five
    /// minutes and twice for an hour. Older models of a family are priced
    /// as its current one.
    pub const PUBLISHED: Self = Self {
        fable: Price::new([10.0, 50.0, 12.5, 20.0, 0.25]),
        opus: Price::new([4.0, 20.0, 5.0, 8.0, 0.2]),
        sonnet: Price::new([2.0, 10.0, 2.5, 4.0, 0.2]),
        haiku: Price::new([0.1, 0.5, 0.125, 0.2, 0.01]),
    };

    /// `family`'s price; none for a model of no known family.
    pub fn of(&self, family: Family) -> Option<&Price> {
        match family {
            Family::Fable => Some(&self.fable),
            Family::Opus => Some(&self.opus),
            Family::Sonnet => Some(&self.sonnet),
            Family::Haiku => Some(&self.haiku),
            Family::Other => None,
        }
    }

    /// What `usage` of `family` costs; nothing when it has no price.
    pub fn cost(&self, family: Family, usage: &Usage) -> Micros {
        self.of(family).map_or(0, |price| price.of(usage))
    }
}

impl Default for Prices {
    fn default() -> Self {
        Self::PUBLISHED
    }
}

/// Where tokens were spent: on which day, by which family, for which
/// feature.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Bucket {
    /// The day, where they were counted.
    pub day: Date,
    /// The family of the model.
    pub family: Family,
    /// The issue it was for, such as `HGR-263`; `None` for work in the
    /// main working copy, or in a worktree named after no issue.
    pub feature: Option<String>,
}

/// What a project's agents have spent on one machine, by [`Bucket`].
///
/// ```
/// use gc_domain::cost::{Bucket, DOLLAR, Family, Prices, Spend, Usage};
///
/// let today = "2026-10-19".parse().unwrap();
/// let mut spend = Spend::new(today);
/// let million = Usage { input: 1_000_000, ..Usage::default() };
/// spend.add(Bucket { day: today, family: Family::Opus, feature: Some("HGR-276".into()) }, million);
/// spend.add(Bucket { day: today, family: Family::Sonnet, feature: None }, million);
///
/// let prices = Prices::PUBLISHED;
/// assert_eq!(spend.cost(&prices), 6 * DOLLAR);
/// assert_eq!(spend.by_family(&prices)[0], (Family::Opus, 4 * DOLLAR));
/// assert_eq!(spend.by_feature(&prices), [("HGR-276".to_string(), 4 * DOLLAR)]);
/// assert_eq!(spend.daily(&prices, 2), [0, 6 * DOLLAR]);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spend {
    /// The day it was counted on, where it was counted: the last of
    /// [`Spend::daily`]'s days.
    pub today: Date,
    /// The tokens spent, by bucket.
    pub buckets: BTreeMap<Bucket, Usage>,
}

impl Spend {
    /// Nothing spent yet, counted on `today`.
    pub fn new(today: Date) -> Self {
        Self {
            today,
            buckets: BTreeMap::new(),
        }
    }

    /// Adds `usage` to `bucket`.
    pub fn add(&mut self, bucket: Bucket, usage: Usage) {
        let kept = self.buckets.entry(bucket).or_default();
        *kept = kept.plus(usage);
    }

    /// Every token spent.
    pub fn tokens(&self) -> u64 {
        self.buckets.values().map(Usage::total).sum()
    }

    /// What it all costs at `prices`.
    pub fn cost(&self, prices: &Prices) -> Micros {
        self.buckets
            .iter()
            .map(|(bucket, usage)| prices.cost(bucket.family, usage))
            .sum()
    }

    /// What each family cost, the most first; those that cost nothing
    /// left out.
    pub fn by_family(&self, prices: &Prices) -> Vec<(Family, Micros)> {
        let mut by: BTreeMap<Family, Micros> = BTreeMap::new();
        for (bucket, usage) in &self.buckets {
            *by.entry(bucket.family).or_default() += prices.cost(bucket.family, usage);
        }
        most_first(by)
    }

    /// What each feature cost, the most first; work for no feature, and
    /// features that cost nothing, left out.
    pub fn by_feature(&self, prices: &Prices) -> Vec<(String, Micros)> {
        let mut by: BTreeMap<String, Micros> = BTreeMap::new();
        for (bucket, usage) in &self.buckets {
            if let Some(feature) = &bucket.feature {
                *by.entry(feature.clone()).or_default() += prices.cost(bucket.family, usage);
            }
        }
        most_first(by)
    }

    /// What each of the last `days` days cost, the oldest first, ending
    /// on [`Spend::today`].
    pub fn daily(&self, prices: &Prices, days: usize) -> Vec<Micros> {
        let mut totals = vec![0; days];
        for (bucket, usage) in &self.buckets {
            let Ok(ago) = self.today.since(bucket.day) else {
                continue;
            };
            let ago = usize::try_from(ago.get_days()).ok();
            if let Some(i) = ago.filter(|ago| *ago < days).map(|ago| days - 1 - ago) {
                totals[i] += prices.cost(bucket.family, usage);
            }
        }
        totals
    }
}

/// `by`'s entries that cost something, the most first, a tie by key.
fn most_first<K: Ord>(by: BTreeMap<K, Micros>) -> Vec<(K, Micros)> {
    let mut all: Vec<(K, Micros)> = by.into_iter().filter(|(_, m)| *m > 0).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    #[test]
    fn every_kind_of_token_has_its_price() {
        let usage = Usage {
            input: 1_000_000,
            output: 1_000_000,
            cache_write_5m: 1_000_000,
            cache_write_1h: 1_000_000,
            cache_read: 1_000_000,
        };
        assert_eq!(Prices::PUBLISHED.opus.of(&usage), 37_200_000);
        assert_eq!(Prices::PUBLISHED.cost(Family::Other, &usage), 0);
        assert_eq!(usage.total(), 5_000_000);
    }

    #[test]
    fn a_few_tokens_cost_fractions_of_a_cent_and_add_up_exactly() {
        let one = Usage {
            output: 1,
            ..Usage::default()
        };
        assert_eq!(Prices::PUBLISHED.opus.of(&one), 20, "20 micro-dollars");
        let haiku_read = Usage {
            cache_read: 3,
            ..Usage::default()
        };
        assert_eq!(Prices::PUBLISHED.haiku.of(&haiku_read), 0, "rounded down");
    }

    #[test]
    fn a_message_told_twice_keeps_the_greater_of_each_kind() {
        let first = Usage {
            input: 2,
            output: 3,
            cache_read: 100,
            ..Usage::default()
        };
        let last = Usage {
            output: 2_864,
            ..first
        };
        assert_eq!(first.max(last), last);
        assert_eq!(last.max(first), last);
    }

    #[test]
    fn prices_read_back_as_they_are_written() {
        for price in [
            Prices::PUBLISHED.fable,
            Prices::PUBLISHED.opus,
            Prices::PUBLISHED.sonnet,
            Prices::PUBLISHED.haiku,
        ] {
            assert_eq!(Price::parse(&price.to_string()), Ok(price));
        }
        assert_eq!(
            Prices::PUBLISHED.haiku.to_string(),
            "0.10 / 0.50 / 0.125 / 0.20 / 0.01"
        );
        assert_eq!(
            Price::parse("$3, 15, 3.75, 6, .30").map(|p| p.cache_read),
            Ok(300_000)
        );
        assert!(Price::parse("1 2 3 4 5 6").is_err());
        assert!(Price::parse("1 2 3 4 -5").is_err());
        assert!(
            Price::parse("1 2 3 4 0.0000001").is_err(),
            "finer than a micro"
        );
    }

    #[test]
    fn the_last_days_end_today_and_older_ones_are_left_out() {
        let mut spend = Spend::new(day("2026-10-19"));
        let usage = Usage {
            output: 1_000_000,
            ..Usage::default()
        };
        for (d, family) in [
            ("2026-10-19", Family::Opus),
            ("2026-10-17", Family::Opus),
            ("2026-10-13", Family::Sonnet),
            ("2026-10-12", Family::Opus),
            ("2026-10-20", Family::Opus),
        ] {
            let bucket = Bucket {
                day: day(d),
                family,
                feature: None,
            };
            spend.add(bucket, usage);
        }
        assert_eq!(
            spend.daily(&Prices::PUBLISHED, 7),
            [10 * DOLLAR, 0, 0, 0, 20 * DOLLAR, 0, 20 * DOLLAR],
            "a week back is out, and so is a day after today"
        );
    }

    #[test]
    fn families_and_features_list_the_most_first() {
        let today = day("2026-10-19");
        let mut spend = Spend::new(today);
        let at = |family, feature: Option<&str>| Bucket {
            day: today,
            family,
            feature: feature.map(String::from),
        };
        let m = |input| Usage {
            input,
            ..Usage::default()
        };
        spend.add(at(Family::Sonnet, Some("HGR-263")), m(1_000_000));
        spend.add(at(Family::Opus, Some("HGR-274")), m(1_000_000));
        spend.add(at(Family::Opus, Some("HGR-274")), m(500_000));
        spend.add(at(Family::Opus, None), m(10_000_000));
        spend.add(at(Family::Other, Some("HGR-1")), m(9));
        let prices = Prices::PUBLISHED;
        assert_eq!(
            spend.by_family(&prices),
            [(Family::Opus, 46 * DOLLAR), (Family::Sonnet, 2 * DOLLAR)]
        );
        assert_eq!(
            spend.by_feature(&prices),
            [
                ("HGR-274".to_string(), 6 * DOLLAR),
                ("HGR-263".to_string(), 2 * DOLLAR)
            ]
        );
        assert_eq!(spend.tokens(), 12_500_009);
    }
}
