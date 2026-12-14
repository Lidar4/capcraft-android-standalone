// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 CapCraft contributors
//
// Smart Cut analysis adapted from the MIT-licensed SmartCut project. The
// desktop CapCut project reader and mutator are intentionally not included.

//! Local, non-destructive transcript analysis for Smart Cut.
//!
//! This module is the UniFFI bridge. The dependency-free algorithm lives in
//! [`super::ai_core`] so it can be tested without compiling the media stack.

use crate::MobileError;
use crate::ai_core;
use crate::speech::TranscriptLine;

#[derive(Debug, Clone, uniffi::Record)]
pub struct SmartCutRange {
    pub start_us: i64,
    pub end_us: i64,
    pub reason: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SmartCutDuplicate {
    pub earlier_index: u32,
    pub later_index: u32,
    pub similarity: f64,
    pub earlier_text: String,
    pub later_text: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SmartCutPlan {
    pub ranges: Vec<SmartCutRange>,
    pub duplicates: Vec<SmartCutDuplicate>,
    pub analyzed_lines: u32,
    pub project_duration_us: i64,
    pub total_cut_us: i64,
}

/// Analyzes a transcript without mutating the project.
///
/// Gaps use transcript timing; duplicate takes use bounded nearest-restart
/// matching. The returned ranges are sorted, merged, and checked against the
/// project duration and maximum-cut guard.
#[uniffi::export]
pub fn analyze_smart_cut(
    lines: Vec<TranscriptLine>,
    project_duration_us: i64,
    silence_threshold_us: i64,
    duplicate_threshold: f64,
) -> Result<SmartCutPlan, MobileError> {
    let core_lines = lines
        .into_iter()
        .map(|line| ai_core::Segment {
            start_us: line.start_us,
            end_us: line.end_us,
            text: line.text,
        })
        .collect();
    let plan = ai_core::analyze(
        core_lines,
        project_duration_us,
        silence_threshold_us,
        duplicate_threshold,
    )
    .map_err(|error| MobileError::Failed(format_analysis_error(error)))?;
    Ok(SmartCutPlan {
        ranges: plan
            .ranges
            .into_iter()
            .map(|range| SmartCutRange {
                start_us: range.start_us,
                end_us: range.end_us,
                reason: range.reason.to_owned(),
            })
            .collect(),
        duplicates: plan
            .duplicates
            .into_iter()
            .map(|duplicate| SmartCutDuplicate {
                earlier_index: duplicate.earlier_index as u32,
                later_index: duplicate.later_index as u32,
                similarity: duplicate.similarity,
                earlier_text: duplicate.earlier_text,
                later_text: duplicate.later_text,
            })
            .collect(),
        analyzed_lines: plan.analyzed_lines as u32,
        project_duration_us: plan.project_duration_us,
        total_cut_us: plan.total_cut_us,
    })
}

fn format_analysis_error(error: ai_core::AnalysisError) -> String {
    match error {
        ai_core::AnalysisError::NegativeProjectDuration => {
            "project duration cannot be negative".to_owned()
        }
        ai_core::AnalysisError::InvalidSegment {
            start_us,
            end_us,
            duration_us,
        } => format!(
            "invalid transcript range {start_us}..{end_us} for project duration {duration_us}"
        ),
        ai_core::AnalysisError::ExcessiveCutRatio {
            total_cut_us,
            duration_us,
        } => format!(
            "Smart Cut proposed {:.1}% of the project; review the transcript or use stricter settings",
            total_cut_us as f64 * 100.0 / duration_us as f64
        ),
    }
}
