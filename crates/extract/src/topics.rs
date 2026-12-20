//! A folder's topics, by meaning (S475, arc F1, ADR 0153): its documents grouped by code from the
//! vectors their passages were indexed by, each group named by the key phrases its cards share.
//!
//! - **No model asked.** A document's meaning is the mean of its passages' vectors; documents are
//!   grouped by k-means, seeded by the farthest point so the same folder always gives the same groups.
//! - **As many topics as the folder bears**: about one for every four documents, at most
//!   [`TOPICS_MOST`], one for a folder of a handful.
//! - **A topic is a lead, never evidence**: it says where to look, and a question still reads the
//!   documents it points to.

use std::collections::HashMap;

/// The most topics a folder is grouped into.
pub const TOPICS_MOST: usize = 12;
/// About this many documents to a topic.
const DOCUMENTS_A_TOPIC: usize = 4;
/// The rounds k-means is given to settle.
const ROUNDS: usize = 20;
/// The phrases a topic is named by.
const NAME_PHRASES: usize = 3;

/// One topic: the documents in it, by their place in what was given, and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Topic {
    pub name: String,
    pub phrases: Vec<String>,
    pub members: Vec<usize>,
}

/// A document's meaning: the mean of its passages' vectors, of length one. None for a document with
/// no vector.
pub fn meaning(passages: &[Vec<f32>]) -> Option<Vec<f32>> {
    let first = passages.first()?;
    let mut sum = vec![0f32; first.len()];
    for v in passages.iter().filter(|v| v.len() == first.len()) {
        for (s, x) in sum.iter_mut().zip(v) {
            *s += x;
        }
    }
    unit(sum)
}

fn unit(mut v: Vec<f32>) -> Option<Vec<f32>> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm == 0.0 || !norm.is_finite() {
        return None;
    }
    v.iter_mut().for_each(|x| *x /= norm);
    Some(v)
}

/// How alike two vectors of length one are: 1 the same, 0 unrelated.
pub fn alike(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The documents grouped into topics. `meanings[i]` is document i's meaning, if it has one;
/// `phrases[i]` its card's key phrases. A document with no meaning joins no topic.
pub fn topics(meanings: &[Option<Vec<f32>>], phrases: &[Vec<String>]) -> Vec<Topic> {
    let have: Vec<usize> = (0..meanings.len())
        .filter(|i| meanings[*i].is_some())
        .collect();
    if have.is_empty() {
        return Vec::new();
    }
    let vec = |i: usize| meanings[i].as_deref().unwrap_or_default();
    let k = have
        .len()
        .div_ceil(DOCUMENTS_A_TOPIC)
        .clamp(1, TOPICS_MOST)
        .min(have.len());
    // Seeds: the first document, then each time the one least like any seed so far.
    let mut centres: Vec<Vec<f32>> = vec![vec(have[0]).to_vec()];
    while centres.len() < k {
        let far = have
            .iter()
            .copied()
            .max_by(|a, b| {
                let near = |i: usize| {
                    centres
                        .iter()
                        .map(|c| alike(vec(i), c))
                        .fold(f32::MIN, f32::max)
                };
                near(*b).total_cmp(&near(*a)).then(b.cmp(a))
            })
            .unwrap_or(have[0]);
        centres.push(vec(far).to_vec());
    }
    let mut at: Vec<usize> = vec![0; meanings.len()];
    for _ in 0..ROUNDS {
        let mut moved = false;
        for &i in &have {
            let best = (0..centres.len())
                .max_by(|a, b| {
                    alike(vec(i), &centres[*a])
                        .total_cmp(&alike(vec(i), &centres[*b]))
                        .then(b.cmp(a))
                })
                .unwrap_or(0);
            if at[i] != best {
                at[i] = best;
                moved = true;
            }
        }
        for (c, centre) in centres.iter_mut().enumerate() {
            let members: Vec<Vec<f32>> = have
                .iter()
                .filter(|i| at[**i] == c)
                .map(|i| vec(*i).to_vec())
                .collect();
            if let Some(m) = meaning(&members) {
                *centre = m;
            }
        }
        if !moved {
            break;
        }
    }
    let mut out: Vec<Topic> = (0..centres.len())
        .map(|c| {
            let members: Vec<usize> = have.iter().copied().filter(|i| at[*i] == c).collect();
            let named = name(&members, phrases);
            Topic {
                name: named.join(", "),
                phrases: named,
                members,
            }
        })
        .filter(|t| !t.members.is_empty())
        .collect();
    out.sort_by(|a, b| {
        b.members
            .len()
            .cmp(&a.members.len())
            .then(a.members.cmp(&b.members))
    });
    for (n, t) in out.iter_mut().enumerate() {
        if t.name.is_empty() {
            t.name = format!("Topic {}", n + 1);
        }
    }
    out
}

/// The phrases most of a topic's documents carry, those of the most documents first.
fn name(members: &[usize], phrases: &[Vec<String>]) -> Vec<String> {
    let mut count: HashMap<&str, (usize, usize)> = HashMap::new();
    for (rank, &i) in members.iter().enumerate() {
        for (place, p) in phrases.get(i).into_iter().flatten().enumerate() {
            let e = count.entry(p.as_str()).or_insert((0, rank * 100 + place));
            e.0 += 1;
        }
    }
    let mut ranked: Vec<(&str, (usize, usize))> = count.into_iter().collect();
    ranked.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.1.1.cmp(&b.1.1)).then(a.0.cmp(b.0)));
    ranked
        .into_iter()
        .take(NAME_PHRASES)
        .map(|(p, _)| p.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32) -> Option<Vec<f32>> {
        unit(vec![x, y, 0.0])
    }

    #[test]
    fn documents_alike_in_meaning_share_a_topic_named_by_their_phrases() {
        let meanings = vec![
            v(1.0, 0.05),
            v(1.0, 0.0),
            v(0.95, 0.1),
            v(0.0, 1.0),
            v(0.1, 1.0),
            None,
            v(0.05, 0.95),
            v(1.0, 0.02),
        ];
        let p = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let phrases = vec![
            p(&["display cases", "furnace"]),
            p(&["display cases"]),
            p(&["display cases", "glass"]),
            p(&["harbour cafe"]),
            p(&["harbour cafe", "rota"]),
            p(&["nothing"]),
            p(&["harbour cafe"]),
            p(&["furnace"]),
        ];
        let t = topics(&meanings, &phrases);
        assert_eq!(t.len(), 2, "{t:?}");
        let cases = t.iter().find(|t| t.members.contains(&0)).unwrap();
        assert_eq!(cases.members, [0, 1, 2, 7]);
        assert_eq!(cases.phrases[0], "display cases");
        let cafe = t.iter().find(|t| t.members.contains(&3)).unwrap();
        assert_eq!(cafe.members, [3, 4, 6]);
        assert_eq!(cafe.phrases[0], "harbour cafe");
        // The document with no meaning joins none.
        assert!(t.iter().all(|t| !t.members.contains(&5)));
        // The same folder, the same topics.
        assert_eq!(t, topics(&meanings, &phrases));
    }

    #[test]
    fn a_document_meaning_is_its_passages_mean_of_length_one() {
        let m = meaning(&[vec![2.0, 0.0], vec![0.0, 2.0]]).unwrap();
        assert!((m[0] - m[1]).abs() < 1e-6 && (alike(&m, &m) - 1.0).abs() < 1e-5);
        assert!(meaning(&[]).is_none());
        assert!(topics(&[None], &[vec![]]).is_empty());
    }
}
