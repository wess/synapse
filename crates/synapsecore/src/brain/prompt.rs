//! Conservative recall for context a harness will supply automatically.

use super::{Brain, EvidenceStatus, Memory, projectkey, rank, store};
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const TERMS: usize = 10;
const HITS: usize = 3;
const EXCERPT: usize = 280;
const TEXT: usize = 750;

#[derive(Serialize)]
pub(crate) struct Passage {
    pub id: i64,
    pub excerpt: String,
    pub abridged: bool,
}

impl Brain {
    pub(crate) async fn promptcontext(
        &self,
        prompt: &str,
        project: Option<&Path>,
    ) -> Result<Vec<Passage>> {
        let (words, _) = store::terms(prompt);
        let mut seen = HashSet::new();
        let terms: Vec<_> = words
            .into_iter()
            .map(|word| {
                word.trim_matches(|character: char| !character.is_alphanumeric())
                    .to_lowercase()
            })
            .filter(|word| (3..=80).contains(&word.len()))
            .filter(|word| seen.insert(word.clone()))
            .take(TERMS)
            .collect();
        if terms.len() < 2 {
            return Ok(Vec::new());
        }

        let projectkey = project
            .map(projectkey)
            .transpose()?
            .flatten()
            .unwrap_or_default();
        let hits = rank::rank(
            self.pool(),
            &terms,
            HITS,
            rank::Reach::Visible(&projectkey, true),
            rank::Purpose::Prompt,
        )
        .await?;
        if hits.is_empty() {
            return Ok(Vec::new());
        }

        // Only load the first passage of each candidate for screening. The ranked
        // stemmed snippet below is a better window when the match is deeper.
        let mut candidates: Vec<Memory> = Vec::new();
        let mut snippets = HashMap::new();
        for hit in hits {
            let query = format!(
                "SELECT memory.rowid AS id, substr(memory.body, 1, ?) AS body, \
                 '' AS source, meta.scope, meta.project, meta.created, meta.superseded, \
                 length(memory.body) > ? AS abridged \
                 FROM memory JOIN memorymeta meta ON meta.memoryid = memory.rowid \
                 WHERE memory.rowid = ? AND {}",
                store::VISIBLE
            );
            let row = sqlx::query_as::<_, Memory>(&query)
                .bind(EXCERPT as i64)
                .bind(EXCERPT as i64)
                .bind(hit.id)
                .bind(&projectkey)
                .fetch_optional(self.pool())
                .await?;
            if let Some(row) = row {
                snippets.insert(hit.id, hit.excerpt);
                candidates.push(row);
            }
        }
        let mut withheld: HashSet<i64> = self
            .evidence(&candidates, project)
            .await?
            .into_iter()
            .filter(|finding| finding.status != EvidenceStatus::Current)
            .map(|finding| finding.memory)
            .collect();
        let checkout = crate::brain::drift::Checkout::at(project);
        for finding in crate::brain::drift::scan(&candidates, &checkout) {
            withheld.extend(finding.ids);
        }

        let mut remaining = TEXT;
        let mut context = Vec::with_capacity(candidates.len());
        for row in candidates {
            if withheld.contains(&row.id) {
                continue;
            }
            let mut excerpt = row.body;
            if row.abridged {
                if let Some(Some(snippet)) = snippets.remove(&row.id) {
                    excerpt = snippet.replace([rank::OPEN, rank::CLOSE], "");
                }
            }
            if crate::brain::redact(&excerpt).count != 0 {
                continue;
            }
            let end = excerpt.floor_char_boundary(excerpt.len().min(EXCERPT).min(remaining));
            let abridged = row.abridged || end < excerpt.len();
            excerpt.truncate(end);
            if excerpt.trim().is_empty()
                || context.iter().any(|item: &Passage| item.excerpt == excerpt)
            {
                continue;
            }
            remaining -= end;
            context.push(Passage {
                id: row.id,
                excerpt,
                abridged,
            });
        }
        Ok(context)
    }
}
