// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 CapCraft contributors
//
// Smart Cut analysis adapted from the MIT-licensed SmartCut project.

//! Dependency-free Smart Cut transcript analysis.

use std::collections::HashSet;

pub const DEFAULT_SILENCE_THRESHOLD_US: i64 = 1_000_000;
pub const DEFAULT_DUPLICATE_THRESHOLD: f64 = 0.8;
pub const DEFAULT_LOOKAHEAD_US: i64 = 30_000_000;
pub const DEFAULT_MAX_DUPLICATE_SPAN_US: i64 = 90_000_000;
pub const MIN_DUPLICATE_WORDS: usize = 4;
pub const MAX_TOTAL_CUT_RATIO: f64 = 0.5;

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start_us: i64,
    pub end_us: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub start_us: i64,
    pub end_us: i64,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Duplicate {
    pub earlier_index: usize,
    pub later_index: usize,
    pub similarity: f64,
    pub earlier_text: String,
    pub later_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub ranges: Vec<Range>,
    pub duplicates: Vec<Duplicate>,
    pub analyzed_lines: usize,
    pub project_duration_us: i64,
    pub total_cut_us: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnalysisError {
    NegativeProjectDuration,
    InvalidSegment {
        start_us: i64,
        end_us: i64,
        duration_us: i64,
    },
    ExcessiveCutRatio {
        total_cut_us: i64,
        duration_us: i64,
    },
}

pub fn analyze(
    mut lines: Vec<Segment>,
    project_duration_us: i64,
    silence_threshold_us: i64,
    duplicate_threshold: f64,
) -> Result<Plan, AnalysisError> {
    if project_duration_us < 0 {
        return Err(AnalysisError::NegativeProjectDuration);
    }
    lines.sort_by_key(|line| (line.start_us, line.end_us));
    for line in &lines {
        if line.start_us < 0 || line.end_us <= line.start_us || line.end_us > project_duration_us {
            return Err(AnalysisError::InvalidSegment {
                start_us: line.start_us,
                end_us: line.end_us,
                duration_us: project_duration_us,
            });
        }
    }
    if lines.is_empty() {
        return Ok(Plan {
            ranges: Vec::new(),
            duplicates: Vec::new(),
            analyzed_lines: 0,
            project_duration_us,
            total_cut_us: 0,
        });
    }

    let silence_threshold_us = if silence_threshold_us > 0 {
        silence_threshold_us
    } else {
        DEFAULT_SILENCE_THRESHOLD_US
    };
    let duplicate_threshold =
        if duplicate_threshold.is_finite() && (0.0..=1.0).contains(&duplicate_threshold) {
            duplicate_threshold
        } else {
            DEFAULT_DUPLICATE_THRESHOLD
        };

    let mut candidates = Vec::new();
    if lines[0].start_us >= silence_threshold_us {
        candidates.push(Range {
            start_us: 0,
            end_us: lines[0].start_us,
            reason: "silence before speech",
        });
    }
    for pair in lines.windows(2) {
        let gap = pair[1].start_us - pair[0].end_us;
        if gap >= silence_threshold_us {
            candidates.push(Range {
                start_us: pair[0].end_us,
                end_us: pair[1].start_us,
                reason: "silence between speech",
            });
        }
    }
    let last = lines.last().expect("non-empty");
    if project_duration_us - last.end_us >= silence_threshold_us {
        candidates.push(Range {
            start_us: last.end_us,
            end_us: project_duration_us,
            reason: "silence after speech",
        });
    }

    let mut duplicates = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        if normalize(&lines[i].text).len() < MIN_DUPLICATE_WORDS {
            i += 1;
            continue;
        }
        let mut restart = None;
        for j in i + 1..lines.len() {
            if lines[j].start_us - lines[i].start_us > DEFAULT_LOOKAHEAD_US {
                break;
            }
            let similarity = text_similarity(&lines[i].text, &lines[j].text);
            if similarity >= duplicate_threshold {
                restart = Some((j, similarity));
                break;
            }
        }
        if let Some((j, similarity)) = restart {
            let start_us = lines[i].start_us;
            let end_us = lines[j].start_us;
            if end_us > start_us && end_us - start_us <= DEFAULT_MAX_DUPLICATE_SPAN_US {
                candidates.push(Range {
                    start_us,
                    end_us,
                    reason: "duplicate take",
                });
                duplicates.push(Duplicate {
                    earlier_index: i,
                    later_index: j,
                    similarity,
                    earlier_text: lines[i].text.clone(),
                    later_text: lines[j].text.clone(),
                });
                i = j;
                continue;
            }
        }
        i += 1;
    }

    let ranges = merge_ranges(candidates);
    let total_cut_us = ranges
        .iter()
        .map(|range| range.end_us - range.start_us)
        .sum();
    if project_duration_us > 0
        && total_cut_us as f64 / project_duration_us as f64 > MAX_TOTAL_CUT_RATIO
    {
        return Err(AnalysisError::ExcessiveCutRatio {
            total_cut_us,
            duration_us: project_duration_us,
        });
    }
    Ok(Plan {
        ranges,
        duplicates,
        analyzed_lines: lines.len(),
        project_duration_us,
        total_cut_us,
    })
}

pub fn normalize(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|character| character.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

pub fn text_similarity(a: &str, b: &str) -> f64 {
    let a_words = normalize(a);
    let b_words = normalize(b);
    if a_words.is_empty() || b_words.is_empty() {
        return 0.0;
    }
    let a_set: HashSet<&str> = a_words.iter().map(String::as_str).collect();
    let b_set: HashSet<&str> = b_words.iter().map(String::as_str).collect();
    let intersection = a_set.intersection(&b_set).count() as f64;
    let union = a_set.union(&b_set).count() as f64;
    let jaccard = intersection / union;
    jaccard.max(sequence_ratio(&a_words.join(" "), &b_words.join(" ")))
}

fn sequence_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let mut previous = vec![0usize; b.len() + 1];
    for left in &a {
        let mut current = vec![0usize; b.len() + 1];
        for (j, right) in b.iter().enumerate() {
            current[j + 1] = if left == right {
                previous[j] + 1
            } else {
                current[j].max(previous[j + 1])
            };
        }
        previous = current;
    }
    2.0 * previous[b.len()] as f64 / (a.len() + b.len()) as f64
}

pub fn merge_ranges(mut ranges: Vec<Range>) -> Vec<Range> {
    if ranges.is_empty() {
        return Vec::new();
    }
    ranges.sort_by_key(|range| (range.start_us, range.end_us));
    let mut merged = vec![ranges[0].clone()];
    for range in ranges.into_iter().skip(1) {
        let last = merged.last_mut().expect("merged is non-empty");
        if range.start_us <= last.end_us {
            last.end_us = last.end_us.max(range.end_us);
            if last.reason != range.reason {
                last.reason = "silence and duplicate take";
            }
        } else {
            merged.push(range);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(start_us: i64, end_us: i64, text: &str) -> Segment {
        Segment {
            start_us,
            end_us,
            text: text.to_owned(),
        }
    }

    #[test]
    fn normalizes_case_punctuation_and_whitespace() {
        assert_eq!(
            normalize("  Hello, WORLD!  again..."),
            ["hello", "world", "again"]
        );
    }

    #[test]
    fn similarity_is_high_for_reordered_duplicate_words_and_low_for_empty_text() {
        assert!(text_similarity("make a video today", "today make video a") >= 0.8);
        assert_eq!(text_similarity("", "anything"), 0.0);
    }

    #[test]
    fn finds_beginning_middle_and_end_gaps() {
        let plan = analyze(
            vec![
                segment(1_100_000, 2_000_000, "Hello there"),
                segment(3_100_000, 8_900_000, "Keep going"),
            ],
            10_000_000,
            1_000_000,
            0.8,
        )
        .expect("plan");
        assert_eq!(plan.ranges.len(), 3);
        assert_eq!(plan.total_cut_us, 3_300_000);
    }

    #[test]
    fn detects_bounded_duplicate_takes() {
        let plan = analyze(
            vec![
                segment(0, 1_000_000, "Today we make a simple video"),
                segment(
                    2_000_000,
                    3_000_000,
                    "Today we make a simple video for everyone",
                ),
            ],
            4_000_000,
            10_000_000,
            0.8,
        )
        .expect("plan");
        assert_eq!(plan.duplicates.len(), 1);
        assert_eq!(plan.duplicates[0].earlier_index, 0);
    }

    #[test]
    fn merge_ranges_sorts_overlaps_and_labels_combined_reasons() {
        let merged = merge_ranges(vec![
            Range {
                start_us: 5,
                end_us: 10,
                reason: "duplicate take",
            },
            Range {
                start_us: 0,
                end_us: 6,
                reason: "silence before speech",
            },
        ]);
        assert_eq!(
            merged,
            vec![Range {
                start_us: 0,
                end_us: 10,
                reason: "silence and duplicate take"
            }]
        );
    }

    #[test]
    fn rejects_malformed_and_negative_duration_inputs() {
        assert!(matches!(
            analyze(vec![segment(2, 1, "bad")], 3, 0, 0.8),
            Err(AnalysisError::InvalidSegment { .. })
        ));
        assert_eq!(
            analyze(Vec::new(), -1, 0, 0.8),
            Err(AnalysisError::NegativeProjectDuration)
        );
    }

    #[test]
    fn empty_transcript_is_a_valid_noop_plan() {
        let plan = analyze(Vec::new(), 5_000_000, 0, 0.8).expect("empty plan");
        assert!(plan.ranges.is_empty());
        assert_eq!(plan.total_cut_us, 0);
    }

    #[test]
    fn maximum_cut_ratio_guard_rejects_an_overaggressive_plan() {
        let result = analyze(
            vec![segment(2_000_000, 3_000_000, "hello")],
            4_000_000,
            100_000,
            0.8,
        );
        assert!(matches!(
            result,
            Err(AnalysisError::ExcessiveCutRatio { .. })
        ));
    }
}
