//! Base prices that rise while the player buys bases.
//!
//! The price only matters when an item is given up, because every other part of a plan is about the
//! item at hand. So a plan is described by two numbers per state: x = expected cost until the item
//! is finished or given up, and y = probability of giving it up. The expected cost to finish is
//! x + y u, where u is what a new start costs from there on.
//!
//! u depends only on the number of bases bought. After the last price it stays the same, which is
//! the usual problem with a fixed price. From there u follows backwards, base by base. The best plan
//! changes with u, but only slowly, so a few plans are enough for thousands of bases:
//! `Plans::find` adds plans until more of them can't lower the cost noticeably.

use crate::solve::{Back, Best, Mdp, Policy};
use serde::{Deserialize, Serialize};

/// The price at this place in the list of offers is the second one the player looks up.
pub const LOOK_UP: u32 = 50;
/// Expected cost that better plans may still save, relative to the whole.
const TOLERANCE: f64 = 1e-3;
const MAX_PLANS: usize = 16;

/// What the player knows about the market, next to the price of the cheapest base.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rising {
    /// Number of bases on the market.
    pub market: u32,
    /// Price of the 50th cheapest, or of the last one if there are fewer.
    pub later: f64,
}

impl Rising {
    /// Position of the second known price.
    pub fn place(&self) -> u32 {
        self.market.min(LOOK_UP)
    }

    pub fn check(&self, first: f64) -> Result<(), String> {
        if !(2..=100_000).contains(&self.market) {
            return Err("A rising base price needs at least 2 bases on the market.".into());
        }
        if !(first > 0.0 && self.later >= first && self.later.is_finite()) {
            return Err(format!(
                "Base number {} can't be cheaper than the first one, and none can be free.",
                self.place()
            ));
        }
        Ok(())
    }

    /// Price of every base on the market, cheapest first: the same percentage more for each one up
    /// to the second known price, then the same amount more as in the last step. The offers get
    /// sparse there, and a percentage would explode.
    pub fn prices(&self, first: f64) -> Vec<f64> {
        let steps = f64::from(self.place() - 1);
        let factor = (self.later / first).powf(1.0 / steps);
        let last_step = self.later - self.later / factor;
        (0..self.market)
            .map(|i| {
                let i = f64::from(i);
                if i <= steps {
                    first * factor.powf(i)
                } else {
                    self.later + (i - steps) * last_step
                }
            })
            .collect()
    }
}

/// A plan as seen from a new base.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct StartLine {
    /// The cost of a new start it was made for.
    back: f64,
    /// Expected cost until this item is finished or given up.
    x: f64,
    /// Probability that it gets finished.
    success: f64,
}

impl StartLine {
    fn new(b: &Best, start: usize) -> StartLine {
        StartLine {
            back: b.back,
            x: b.cycle.x[start],
            success: b.cycle.p_success,
        }
    }
    fn y(&self) -> f64 {
        1.0 - self.success
    }
    fn cost(&self, back: f64) -> f64 {
        self.x + self.y() * back
    }
}

/// Costs by the number of bases bought so far, from 0 to all on the market. More than that cost as
/// much as the last one.
#[derive(Clone, Debug)]
pub struct Chain {
    /// Price of each base.
    pub prices: Vec<f64>,
    /// What giving up the item costs from there on, minus the price of the first base: the actions
    /// already contain that.
    pub back: Vec<f64>,
    /// Expected cost to finish from the newest base, without its price.
    pub start: Vec<f64>,
    /// Best plan.
    pub plan: Vec<usize>,
    /// Probability that the newest base is not enough.
    pub fail: Vec<f64>,
}

impl Chain {
    pub fn new(prices: &[f64], lines: &[StartLine]) -> Chain {
        let (n, first) = (prices.len(), prices[0]);
        let cheapest = |cost: &dyn Fn(&StartLine) -> f64| {
            let all = lines.iter().map(cost).enumerate();
            all.min_by(|a, b| a.1.total_cmp(&b.1)).expect("a plan")
        };
        let mut c = Chain {
            prices: prices.to_vec(),
            back: vec![0.0; n + 1],
            start: vec![0.0; n + 1],
            plan: vec![0; n + 1],
            fail: vec![0.0; n + 1],
        };
        let more = prices[n - 1] - first;
        for k in (0..=n).rev() {
            (c.plan[k], c.start[k]) = if k == n {
                cheapest(&|l| (l.x + l.y() * more) / l.success)
            } else {
                c.back[k] = prices[k] - first + c.start[k + 1];
                cheapest(&|l| l.cost(c.back[k]))
            };
            if k == n {
                c.back[k] = c.start[k] + more;
            }
            c.fail[k] = lines[c.plan[k]].y();
        }
        c
    }

    fn at(&self, bases: usize) -> usize {
        bases.min(self.prices.len())
    }

    /// Price of the next base after this many.
    pub fn next_price(&self, bases: usize) -> f64 {
        self.prices[bases.min(self.prices.len() - 1)]
    }

    pub fn back(&self, bases: usize) -> f64 {
        self.back[self.at(bases)]
    }

    pub fn plan(&self, bases: usize) -> usize {
        self.plan[self.at(bases)]
    }

    pub fn need(&self) -> Need {
        // Chance that the first k bases were not enough.
        let (mut open, mut average, mut enough) = (1.0, 0.0, None);
        for k in 1..self.prices.len() {
            average += open;
            open *= self.fail[k];
            if open <= UNLUCKY && enough.is_none() {
                enough = Some(k);
            }
        }
        // The last base on the market, and any that come after it.
        let n = self.prices.len();
        let after = Need::constant(self.fail[n]);
        let enough = enough.unwrap_or_else(|| n - 1 + tries(self.fail[n], UNLUCKY / open));
        Need {
            average: average + open * after.average,
            enough,
            too_few: Some(open * self.fail[n]),
        }
    }
}

/// How many bases a craft needs.
#[derive(Clone, Copy, Debug)]
pub struct Need {
    pub average: f64,
    /// This many are enough in 9 of 10 crafts.
    pub enough: usize,
    /// Chance to need more than the market has, if that is known.
    pub too_few: Option<f64>,
}

const UNLUCKY: f64 = 0.1;

/// The number of tries after which the chance of only failures is `left` or less.
fn tries(fail: f64, left: f64) -> usize {
    if fail <= left {
        return 1;
    }
    (left.ln() / fail.ln() - 1e-9).ceil() as usize
}

impl Need {
    /// If every base has the same chance to be not enough.
    pub fn constant(fail: f64) -> Need {
        Need {
            average: 1.0 / (1.0 - fail),
            enough: tries(fail, UNLUCKY),
            too_few: None,
        }
    }
}

/// The best plans for some costs of a new start, lowest first.
pub struct Plans {
    pub best: Vec<Best>,
    pub lines: Vec<StartLine>,
    pub chain: Chain,
}

impl Plans {
    /// `solve(policy to begin with, cost of a return, number of the plan)`. `earlier` are plans for
    /// nearly the same model.
    pub fn find(
        prices: &[f64],
        first: Policy,
        earlier: Option<Plans>,
        start: usize,
        mut solve: impl FnMut(Policy, Back, usize) -> Result<Best, String>,
    ) -> Result<Plans, String> {
        let more = prices[prices.len() - 1] - prices[0];
        let mut best: Vec<Best> = Vec::new();
        // Every cost of a new start is between those of a craft where all bases cost as much as the
        // cheapest one, and as much as the last one.
        let mut known = earlier.map_or(vec![], |e| e.best);
        let last = known.pop().map_or_else(|| first.clone(), |b| b.policy);
        for (i, b) in known.into_iter().enumerate() {
            let back = if i == 0 {
                Back::Same(0.0)
            } else {
                Back::Cost(b.back)
            };
            best.push(solve(b.policy, back, i + 1)?);
        }
        if best.is_empty() {
            best.push(solve(first, Back::Same(0.0), 1)?);
        }
        let n = best.len() + 1;
        best.push(solve(last, Back::Same(more), n)?);
        loop {
            best.sort_by(|a, b| a.back.total_cmp(&b.back));
            let lines: Vec<StartLine> = best.iter().map(|b| StartLine::new(b, start)).collect();
            let chain = Chain::new(prices, &lines);
            let next = next_plan(&chain, &lines).filter(|_| best.len() < MAX_PLANS);
            let Some(back) = next else {
                return Ok(Plans { best, lines, chain });
            };
            let near = best
                .iter()
                .min_by(|a, b| (a.back - back).abs().total_cmp(&(b.back - back).abs()))
                .expect("a plan");
            best.push(solve(
                near.policy.clone(),
                Back::Cost(back),
                best.len() + 1,
            )?);
        }
    }

    /// The best plan for the first base, with the costs and the chances to finish it.
    pub fn first(&self, mdp: &Mdp) -> (Policy, Vec<f64>, Vec<f64>) {
        let back = self.chain.back(1);
        let (policy, (values, finish)) = (0..mdp.states.len())
            .map(|s| {
                let costs = (self.best.iter()).map(|b| (b, b.cycle.x[s] + b.cycle.y[s] * back));
                let best = costs.min_by(|a, b| a.1.total_cmp(&b.1));
                let (b, cost) = best.expect("a plan");
                (b.policy[s], (cost, 1.0 - b.cycle.y[s]))
            })
            .unzip();
        (policy, values, finish)
    }
}

/// The cost of a new start for which another plan helps most, if it helps enough.
///
/// As a function of u, the best cost is concave. So between two costs for which the best plan is
/// known, it is not below the straight line between them, and not above any plan.
fn next_plan(chain: &Chain, lines: &[StartLine]) -> Option<f64> {
    let mut missing = vec![(0.0, 0.0); lines.len()]; // (possible saving, with u as weight)
    let mut open = 1.0;
    for k in 1..chain.prices.len() {
        let u = chain.back[k];
        let above = lines.partition_point(|l| l.back < u);
        if above > 0 && above < lines.len() {
            let (a, b) = (&lines[above - 1], &lines[above]);
            let t = (u - a.back) / (b.back - a.back);
            let least = (1.0 - t) * a.cost(a.back) + t * b.cost(b.back);
            let gap = open * (chain.start[k] - least).max(0.0);
            missing[above].0 += gap;
            missing[above].1 += gap * u;
        }
        open *= chain.fail[k];
    }
    let total: f64 = missing.iter().map(|m| m.0).sum();
    if total < TOLERANCE * chain.start[1] {
        return None;
    }
    let most = missing.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    Some(most.1 / most.0)
}
