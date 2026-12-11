//! Recall expectations that need several pieces of evidence or name a decoy.

use super::{Case, Evaluation, Scored, summarize};
use crate::brain::{Brain, Optimization};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rules {
    #[serde(default)]
    require: Vec<Vec<String>>,
    #[serde(default)]
    decoys: Vec<String>,
    within: Option<usize>,
    max_noise: Option<usize>,
}

impl Rules {
    fn active(&self) -> bool {
        !self.require.is_empty()
            || !self.decoys.is_empty()
            || self.within.is_some()
            || self.max_noise.is_some()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trials {
    #[serde(rename = "case", default)]
    trials: Vec<Trial>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Trial {
    query: String,
    project: Option<PathBuf>,
    #[serde(default)]
    expect: Vec<String>,
    #[serde(default)]
    checks: Rules,
}

#[derive(Default, Serialize)]
pub(crate) struct Check {
    pub query: String,
    pub evidence: Vec<Evidence>,
    pub decoy_rank: Option<usize>,
    pub failures: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct Evidence {
    alternatives: Vec<String>,
    rank: Option<usize>,
    shown_rank: Option<usize>,
}

#[derive(Serialize)]
pub(crate) struct Checked {
    #[serde(flatten)]
    pub evaluation: Evaluation,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
}

pub(crate) fn trials(raw: &str) -> Result<Vec<Trial>> {
    let parsed: Trials = toml::from_str(raw).context("could not read the cases file")?;
    ensure!(
        !parsed.trials.is_empty(),
        "the cases file has no [[case]] entries"
    );
    for trial in &parsed.trials {
        let rules = &trial.checks;
        let answerable = !trial.expect.is_empty() || !rules.require.is_empty();
        ensure!(!trial.query.trim().is_empty(), "a case has an empty query");
        ensure!(
            rules.require.iter().all(|group| !group.is_empty())
                && trial
                    .expect
                    .iter()
                    .chain(rules.require.iter().flatten())
                    .chain(&rules.decoys)
                    .all(|text| !text.trim().is_empty()),
            "empty evidence label in {:?}",
            trial.query
        );
        ensure!(
            rules.within.is_none_or(|rank| rank > 0),
            "checks.within must be positive in {:?}",
            trial.query
        );
        ensure!(
            answerable || (rules.within.is_none() && rules.decoys.is_empty()),
            "rank and decoy checks require evidence in {:?}",
            trial.query
        );
        ensure!(
            !answerable || rules.max_noise.is_none(),
            "checks.max_noise is for unanswered queries in {:?}",
            trial.query
        );
    }
    Ok(parsed.trials)
}

impl Brain {
    pub(crate) async fn evaluatechecked(
        &self,
        trials: Vec<Trial>,
        limit: u32,
        budget: Option<Optimization>,
    ) -> Result<Checked> {
        let mut scored = Vec::with_capacity(trials.len());
        let mut checks = Vec::new();
        for trial in trials {
            let case = Case {
                query: trial.query,
                project: trial.project,
                expect: trial.expect,
            };
            let (score, check) = self.score(&case, &trial.checks, limit, budget).await?;
            scored.push(score);
            if trial.checks.active() {
                checks.push(check);
            }
        }
        Ok(Checked {
            evaluation: summarize(scored, limit),
            checks,
        })
    }

    pub(super) async fn score(
        &self,
        case: &Case,
        rules: &Rules,
        limit: u32,
        budget: Option<Optimization>,
    ) -> Result<(Scored, Check)> {
        let started = std::time::Instant::now();
        let (_, recalled) = self
            .recallscoped(&case.query, limit, budget, case.project.as_deref())
            .await?;
        let micros = started.elapsed().as_micros().min(u64::MAX as u128) as u64;
        let groups: Vec<_> = [&case.expect]
            .into_iter()
            .filter(|group| !group.is_empty())
            .chain(&rules.require)
            .collect();
        let labels: Vec<_> = groups.iter().map(|group| lowercase(group)).collect();
        let decoys = lowercase(&rules.decoys);
        let mut evidence: Vec<_> = groups
            .into_iter()
            .map(|group| Evidence {
                alternatives: group.clone(),
                rank: None,
                shown_rank: None,
            })
            .collect();
        let mut decoy_rank = None;
        if !evidence.is_empty() {
            for (offset, hit) in recalled.iter().enumerate() {
                let rank = offset + 1;
                let shown = hit.body.to_lowercase();
                let full = self
                    .memory(hit.id)
                    .await?
                    .map(|row| row.body.to_lowercase());
                let full = full.as_deref().unwrap_or(&shown);
                let mut relevant = false;
                for (labels, fact) in labels.iter().zip(&mut evidence) {
                    if contains(full, labels) {
                        relevant = true;
                        fact.rank.get_or_insert(rank);
                    }
                    if contains(&shown, labels) {
                        fact.shown_rank.get_or_insert(rank);
                    }
                }
                if !relevant && contains(full, &decoys) {
                    decoy_rank.get_or_insert(rank);
                }
            }
        }

        let answerable = !evidence.is_empty();
        let rank = evidence
            .iter()
            .try_fold(0, |latest, fact| fact.rank.map(|rank| latest.max(rank)))
            .filter(|rank| *rank > 0);
        let shown = answerable && evidence.iter().all(|fact| fact.shown_rank.is_some());
        let returned = recalled.len();
        let mut failures = Vec::new();
        if rules.active() {
            let within = rules.within.unwrap_or(returned);
            for fact in &evidence {
                if fact.shown_rank.is_none_or(|rank| rank > within) {
                    failures.push(format!(
                        "evidence missing from the first {within} results ({})",
                        fact.alternatives.join(" or ")
                    ));
                }
            }
            if let Some(decoy) = decoy_rank.filter(|decoy| rank.is_none_or(|rank| *decoy < rank)) {
                failures.push(format!("decoy at rank {decoy} precedes required evidence"));
            }
            if let Some(max) = rules.max_noise.filter(|max| returned > *max) {
                failures.push(format!(
                    "returned {returned} irrelevant memories, limit {max}"
                ));
            }
        }
        Ok((
            Scored {
                query: case.query.clone(),
                answerable,
                rank,
                shown,
                returned,
                characters: recalled
                    .iter()
                    .map(|memory| memory.body.chars().count())
                    .sum(),
                micros,
            },
            Check {
                query: case.query.clone(),
                evidence,
                decoy_rank,
                failures,
            },
        ))
    }
}

fn lowercase(words: &[String]) -> Vec<String> {
    words.iter().map(|word| word.to_lowercase()).collect()
}

fn contains(body: &str, labels: &[String]) -> bool {
    labels.iter().any(|text| body.contains(text.as_str()))
}
