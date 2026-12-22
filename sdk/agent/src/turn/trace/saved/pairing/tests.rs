//! Which thoughts are kept whole: by the request that wrote them, across a
//! continuation, and where the parts and the blocks do not pair.
use std::collections::HashSet;
use std::time::Instant;

use model::{StopReason, Usage};

use super::*;
use crate::turn::trace::NodeId;

fn request(n: u32, ending: Option<RequestEnding>, stop: Option<StopReason>) -> RequestLog {
    RequestLog {
        id: NodeId(u64::from(n)),
        fold: NodeId(u64::from(n)),
        n,
        model: "nemotron".to_string(),
        began: Instant::now(),
        ended: None,
        ending,
        usage: Usage::default(),
        cache_reported: false,
        usage_reported: false,
        first_token_ms: None,
        stop,
        broke: None,
        watch: None,
        head: String::new(),
        drafted: None,
        sent: None,
    }
}

fn thought_part(request: u32, continues: bool) -> PartLog {
    PartLog {
        id: NodeId(100 + u64::from(request)),
        kind: PartKind::Thinking,
        request: Some(request),
        began: Instant::now(),
        ended: None,
        head: String::new(),
        shown: true,
        continues,
    }
}

fn thought(text: &str) -> Block {
    Block::Thinking {
        text: text.to_string(),
        elapsed_ms: None,
    }
}

fn log_of(requests: Vec<RequestLog>, parts: Vec<PartLog>) -> TraceLog {
    let mut ids = 0;
    let mut log = TraceLog::new(&mut ids);
    log.requests = requests;
    log.parts = parts;
    log
}

fn answered(n: u32) -> RequestLog {
    request(n, Some(RequestEnding::Answered), Some(StopReason::EndTurn))
}

fn places(found: HashSet<usize>) -> Vec<usize> {
    let mut places: Vec<usize> = found.into_iter().collect();
    places.sort_unstable();
    places
}

#[test]
fn only_the_thought_of_the_request_that_ended_badly_is_kept_whole() {
    let blocks = [thought("one"), thought("two"), thought("three")];
    let blocks: Vec<&Block> = blocks.iter().collect();
    for bad in [
        request(
            2,
            Some(RequestEnding::Answered),
            Some(StopReason::MaxTokens),
        ),
        request(2, Some(RequestEnding::Stopped), None),
        request(2, Some(RequestEnding::Failed), None),
        request(2, None, None),
    ] {
        let log = log_of(
            vec![answered(1), bad, answered(3)],
            vec![
                thought_part(1, false),
                thought_part(2, false),
                thought_part(3, false),
            ],
        );
        assert_eq!(places(thoughts_to_keep_whole(&blocks, &log)), [1]);
    }
}

#[test]
fn a_thought_carried_across_a_length_limit_is_one_block_whole() {
    let blocks = [thought("one"), thought("two and its rest")];
    let blocks: Vec<&Block> = blocks.iter().collect();
    let log = log_of(
        vec![
            answered(1),
            request(
                2,
                Some(RequestEnding::Answered),
                Some(StopReason::MaxTokens),
            ),
            answered(3),
        ],
        vec![
            thought_part(1, false),
            thought_part(2, false),
            thought_part(3, true),
        ],
    );
    assert_eq!(places(thoughts_to_keep_whole(&blocks, &log)), [1]);
    // The continuation's request ending badly is the same block's.
    let log = log_of(
        vec![
            answered(1),
            answered(2),
            request(3, Some(RequestEnding::Stopped), None),
        ],
        log.parts,
    );
    assert_eq!(places(thoughts_to_keep_whole(&blocks, &log)), [1]);
}

#[test]
fn where_the_parts_and_the_blocks_do_not_pair_every_thought_is_kept_when_a_request_ended_badly() {
    let blocks = [
        thought("one"),
        Block::Text {
            text: "between".to_string(),
        },
        thought("two"),
        thought("  \n"),
        thought("three"),
    ];
    let blocks: Vec<&Block> = blocks.iter().collect();
    // Two parts for three thoughts with words.
    let parts = vec![thought_part(1, false), thought_part(2, false)];
    let bad = log_of(
        vec![
            answered(1),
            request(
                2,
                Some(RequestEnding::Answered),
                Some(StopReason::MaxTokens),
            ),
        ],
        parts.clone(),
    );
    assert_eq!(places(thoughts_to_keep_whole(&blocks, &bad)), [0, 2, 4]);
    let fine = log_of(vec![answered(1), answered(2)], parts);
    assert!(thoughts_to_keep_whole(&blocks, &fine).is_empty());
}

#[test]
fn long_thoughts_share_the_budget_newest_first_and_a_bad_request_is_not_counted() {
    let long = |mark: char| thought(&mark.to_string().repeat(100 * 1024));
    let blocks = [long('a'), long('b'), long('c'), long('d'), long('e')];
    let blocks: Vec<&Block> = blocks.iter().collect();
    // Each costs 64 KB: four fit in 256 KB.
    let log = log_of(
        (1..=5).map(answered).collect(),
        (1..=5).map(|n| thought_part(n, false)).collect(),
    );
    assert_eq!(places(thoughts_to_keep_whole(&blocks, &log)), [1, 2, 3, 4]);
    // The first request ended badly: it is kept whatever the budget, and the
    // four newest still fit.
    let mut requests: Vec<RequestLog> = (1..=5).map(answered).collect();
    requests[0] = request(
        1,
        Some(RequestEnding::Answered),
        Some(StopReason::MaxTokens),
    );
    let log = log_of(requests, (1..=5).map(|n| thought_part(n, false)).collect());
    assert_eq!(
        places(thoughts_to_keep_whole(&blocks, &log)),
        [0, 1, 2, 3, 4]
    );
}
