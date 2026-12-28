//! Synthetic in-memory baseline for later cache comparisons.
use crate::{domain::Message, fixtures::room};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn percentiles(mut samples: Vec<Duration>) -> String {
    samples.sort_unstable();
    format!("{:?}/{:?}/{:?}", samples[49], samples[94], samples[98])
}

pub fn bench(count: u64, seed: u64) -> Result<String, String> {
    if !(50..=1_000_000).contains(&count) {
        return Err("use 50 to 1000000 messages".into());
    }
    let mut room = room("Benchmark", "", 0);
    room.messages.clear();
    let phrases = [
        "Meet at the station",
        "¿Nos vemos en la estación?",
        "До встречи",
        "駅で会おう",
        "إلى اللقاء",
    ];
    let mut expected = 0;
    let start = Instant::now();
    for id in 1..=count {
        let topic = (id.wrapping_add(seed)) % 31;
        expected += usize::from(topic == 7);
        let text = phrases[id.wrapping_add(seed) as usize % phrases.len()];
        room.merge(Message::text(id, format!("{text} {id} #topic{topic}")));
    }
    let build = start.elapsed();
    let mut pages = Vec::new();
    let mut searches = Vec::new();
    for run in 0..=100 {
        let end = 50 + seed.wrapping_add(run * 7919) % (count - 49);
        let start = Instant::now();
        let page = room
            .messages
            .range(..=end)
            .rev()
            .take(50)
            .collect::<Vec<_>>();
        let elapsed = start.elapsed();
        if !black_box(page)
            .iter()
            .map(|(id, _)| **id)
            .eq((end - 49..=end).rev())
        {
            return Err(format!("page mismatch at run {run}"));
        }
        if run > 0 {
            pages.push(elapsed);
        }
        let start = Instant::now();
        let hits = room
            .messages
            .values()
            .filter(|m| m.body.summary().ends_with(black_box(" #topic7")))
            .count();
        let elapsed = start.elapsed();
        if black_box(hits) != expected {
            return Err(format!("hashtag mismatch at run {run}"));
        }
        if run > 0 {
            searches.push(elapsed);
        }
    }
    Ok(format!(
        "RAM only seed={seed} messages={count} build={build:?} warmup=1 runs=100 p50/p95/p99 page50={} hashtag_scan={} hits={expected}",
        percentiles(pages),
        percentiles(searches)
    ))
}

#[test]
fn smallest_dataset_has_one_valid_page() {
    assert!(bench(49, 0).is_err());
    assert!(bench(1_000_001, 0).is_err());
    assert!(bench(50, u64::MAX).is_ok());
}
