//! Compare businesses across operations and operations across businesses.
//! Mean dot products are query scores against the respective mean vectors.
//! Reuse the cached E5 projections without encoding any new passages.
use super::Document;
use crate::task_memory::scope;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct Group {
    sum: f64,
    count: usize,
}

impl Group {
    fn add(&mut self, value: f32) {
        self.sum += f64::from(value);
        self.count += 1;
    }
    fn mean(&self) -> f64 {
        self.sum / self.count as f64
    }
}

// Require multiple independent peers. For the winning pair, remove its own
// vote on each axis and check the lead again against the original runner-up.
fn leader<'a>(groups: &'a HashMap<&str, Group>) -> Option<(&'a str, f64)> {
    let mut all = groups
        .iter()
        .filter(|(_, g)| g.count >= 4)
        .collect::<Vec<_>>();
    if all.len() < 4 {
        return None;
    }
    all.sort_unstable_by(|(_, a), (_, b)| b.mean().total_cmp(&a.mean()));
    let (name, best) = all[0];
    let mean = all.iter().map(|(_, g)| g.mean()).sum::<f64>() / all.len() as f64;
    let spread = (all
        .iter()
        .map(|(_, g)| (g.mean() - mean).powi(2))
        .sum::<f64>()
        / all.len() as f64)
        .sqrt();
    let threshold = (all[1].1.mean() + 0.002).max(mean + 1.4 * spread);
    (best.mean() > threshold).then_some((name, threshold))
}

pub(super) fn intersection(
    docs: &[Document<'_>],
    subject: &[f32],
    action: &[f32],
) -> Option<usize> {
    let mut subjects = HashMap::<_, Group>::new();
    let mut actions = HashMap::<_, Group>::new();
    let mut pairs = HashMap::new();
    let mut duplicates = HashSet::new();
    for (i, doc) in docs.iter().enumerate() {
        if let Some(key) = scope::facets(doc.title)
            && pairs.insert(key, i).is_some()
        {
            duplicates.insert(key);
        }
    }
    for (&(s, a), &i) in &pairs {
        if !duplicates.contains(&(s, a)) {
            subjects.entry(s).or_default().add(subject[i]);
            actions.entry(a).or_default().add(action[i]);
        }
    }
    let (s, domain_floor) = leader(&subjects)?;
    let (a, intent_floor) = leader(&actions)?;
    let &i = pairs.get(&(s, a))?;
    let above = |g: &Group, value: f32, floor: f64| {
        (g.sum - f64::from(value)) / (g.count - 1) as f64 > floor
    };
    (!duplicates.contains(&(s, a))
        && above(&subjects[s], subject[i], domain_floor)
        && above(&actions[a], action[i], intent_floor))
    .then_some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_independent_support_on_both_axes_and_a_unique_card() {
        let titles = (0..36)
            .map(|i| format!("group{}·type{}", i / 6, i % 6))
            .collect::<Vec<_>>();
        let docs = titles
            .iter()
            .map(|title| Document {
                title,
                concepts: &[],
                evidence: "",
            })
            .collect::<Vec<_>>();
        let mut business = [0.7; 36];
        let mut intent = business;
        business[6..12].fill(0.8);
        for i in (3..36).step_by(6) {
            intent[i] = 0.82;
        }
        assert_eq!(intersection(&docs, &business, &intent), Some(9));
        let mut dup = docs;
        dup.push(Document {
            title: &titles[9],
            concepts: &[],
            evidence: "",
        });
        let mut repeated_business = business.to_vec();
        let mut repeated_intent = intent.to_vec();
        repeated_business.push(business[9]);
        repeated_intent.push(intent[9]);
        assert_eq!(
            intersection(&dup, &repeated_business, &repeated_intent),
            None
        );
        dup.pop();
        intent.fill(0.7);
        intent[9] = 0.99;
        assert_eq!(intersection(&dup, &business, &intent), None);
        intent.fill(0.7);
        assert_eq!(intersection(&dup, &business, &intent), None);
    }
}
