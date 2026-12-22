//! From the review and the loaded file to what the list shows: cards, ribbons and rows.

use super::*;

/// The lines a note or step covers, in its author's colour slot: (slot, first line, last line).
type NoteRibbon = (usize, u32, u32);

impl FileView {
    /// Rebuild cards, ribbons and rows from the review and the loaded file.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let review = self.review.read(cx);
        let prepared = PreparedText::new(&doc.text);

        let mut note_ribbons = Vec::new();
        let mut cards = note_cards(
            review,
            &self.path,
            &prepared,
            &self.expanded_replies,
            &mut note_ribbons,
        );
        cards.extend(step_cards(review, &self.path, &prepared, &mut note_ribbons));
        if self.rail_on {
            // In the rail, top to bottom as their lines are in the file.
            cards.sort_by_key(|c| (c.seed.start_line, c.seed.end_line, c.step.is_none()));
        } else {
            cards.sort_by_key(|c| c.place.order());
        }
        let ribbons = ribbons(&self.blame, note_ribbons, doc.lines.len());

        // A composer whose card is gone (the note was resolved elsewhere, or no longer
        // anchors) keeps its draft: it moves under the lines it was about.
        if let Some(composer) = self.composer.as_mut() {
            let hosted = composer
                .host_card
                .as_ref()
                .is_none_or(|host| cards.iter().any(|card| card.id == *host && !card.resolved));
            if !hosted {
                composer.host_card = None;
            }
        }
        let own_composer = self
            .composer
            .as_ref()
            .filter(|c| c.host_card.is_none())
            // If the file shrank under an open composer, it stays reachable under the last line.
            .map(|c| c.seed.end_line.clamp(1, (doc.lines.len() as u32).max(1)));
        // With a rail the code keeps its lines to itself: no cards between them.
        let places: Vec<Place> = if self.rail_on {
            Vec::new()
        } else {
            cards.iter().map(|c| c.place).collect()
        };
        let rows = layout_rows(doc, &places, own_composer);
        if cards.len() == self.rail.item_count() {
            // A streamed answer or a reply changes a card's height.
            for ix in 0..cards.len() {
                self.rail.splice(ix..ix + 1, 1);
            }
        } else {
            self.rail.reset(cards.len());
            self.in_view = None;
        }

        self.cards = cards;
        self.ribbons = ribbons;
        if rows == self.rows {
            // Same structure: only cards can have changed size (a streamed answer, a reply).
            for (ix, row) in rows.iter().enumerate() {
                if matches!(row, Row::Card(_) | Row::Composer) {
                    self.list.splice(ix..ix + 1, 1);
                }
            }
        } else {
            let top = self.list.logical_scroll_top();
            self.list.reset(rows.len());
            if top.item_ix < rows.len() {
                self.list.scroll_to(top);
            }
            self.rows = rows;
        }
        self.schedule_blame(cx);
    }
}

/// A card for each note on this file that is open, or was resolved this session.
fn note_cards(
    review: &RepoReview,
    path: &str,
    prepared: &PreparedText,
    expanded_replies: &HashSet<String>,
    ribbons: &mut Vec<NoteRibbon>,
) -> Vec<Card> {
    let mut cards = Vec::new();
    for a in review.state.annotations.iter().filter(|a| {
        (a.status == Status::Open || review.recently_resolved.contains(&a.id))
            && a.anchor.path == path
            && a.anchor.side == gloss_core::anchor::Side::New
    }) {
        let Some(at) = resolve_anchor(&a.anchor, prepared) else {
            continue;
        };
        let (author, model) = byline(&a.actor);
        let resolved = a.status != Status::Open;
        if !resolved {
            ribbons.push((color_slot(&a.actor), at.start_line, at.end_line));
        }
        let run = review.asks.get(&a.id).map(|r| RunView {
            agent: r.agent.clone(),
            elapsed: r.started.elapsed().as_secs(),
            output: r.output.clone(),
            error: r.error.clone(),
        });
        cards.push(Card {
            id: a.id.clone(),
            actor: a.actor.clone(),
            author,
            model,
            slot: color_slot(&a.actor),
            body: a.body.clone(),
            created_at: a.created_at.clone(),
            severity: Some(a.severity),
            step: None,
            replies: a
                .replies
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let key = format!("{}:{i}", a.id);
                    let lines = r.body.lines().count();
                    let long = (lines > LONG_REPLY_LINES)
                        .then(|| (expanded_replies.contains(&key), lines));
                    let text = match long {
                        Some((false, _)) => lead(&r.body),
                        _ => r.body.clone(),
                    };
                    ReplyView {
                        actor: r.actor.clone(),
                        text,
                        key,
                        long,
                    }
                })
                .collect(),
            place: Place::Below(at.end_line),
            is_current: false,
            resolved,
            seed: AskSeed {
                path: path.to_string(),
                start_line: at.start_line,
                end_line: at.end_line,
                step: None,
            },
            thread: Some(a.id.clone()),
            run,
        });
    }
    cards
}

/// A card for each walkthrough step on this file, above the step's first line.
fn step_cards(
    review: &RepoReview,
    path: &str,
    prepared: &PreparedText,
    ribbons: &mut Vec<NoteRibbon>,
) -> Vec<Card> {
    let mut cards = Vec::new();
    if let Some(w) = review.walkthrough() {
        let total = w.steps.len();
        for (i, s) in w.steps.iter().enumerate() {
            if s.anchor.path != path {
                continue;
            }
            let Some(at) = resolve_anchor(&s.anchor, prepared) else {
                continue;
            };
            let step = StepRef {
                walkthrough_id: w.id.clone(),
                index: i,
            };
            let is_current = review.current_step.as_ref() == Some(&step);
            let title = s.body.lines().next().unwrap_or("").to_string();
            let (author, model) = byline(&s.actor);
            ribbons.push((color_slot(&s.actor), at.start_line, at.end_line));
            cards.push(Card {
                id: s.id.clone(),
                actor: s.actor.clone(),
                author,
                model,
                slot: color_slot(&s.actor),
                body: s.body.clone(),
                created_at: w.created_at.clone(),
                severity: None,
                step: Some((step, total)),
                replies: Vec::new(),
                place: Place::Above(at.start_line),
                is_current,
                resolved: false,
                seed: AskSeed {
                    path: path.to_string(),
                    start_line: at.start_line,
                    end_line: at.end_line,
                    step: Some(title),
                },
                thread: None,
                run: None,
            });
        }
    }
    cards
}

/// Ribbons per author colour: real agent blame when known, else the ranges notes cover.
fn ribbons(
    blame: &[Option<Attribution>],
    note_ribbons: Vec<NoteRibbon>,
    line_count: usize,
) -> Vec<Option<usize>> {
    let mut ribbons: Vec<Option<usize>> = vec![None; line_count];
    if blame.iter().any(|a| a.is_some()) {
        for (ix, attribution) in blame.iter().enumerate() {
            if let (Some(a), Some(slot)) = (attribution, ribbons.get_mut(ix)) {
                *slot = Some(color_slot(&Actor {
                    kind: ActorKind::Agent,
                    name: a.agent.clone(),
                    session: None,
                    model: None,
                }));
            }
        }
    } else {
        for (slot, start, end) in note_ribbons {
            for line in start..=end {
                if let Some(r) = (line as usize)
                    .checked_sub(1)
                    .and_then(|ix| ribbons.get_mut(ix))
                {
                    *r = Some(slot);
                }
            }
        }
    }
    ribbons
}

/// Rows: the file top to bottom, removed lines in place, step cards above their first line
/// and note cards under their last. `places` are the cards' places, sorted top to bottom;
/// `own_composer` is the line a composer with no host card sits under.
fn layout_rows(doc: &Doc, places: &[Place], own_composer: Option<u32>) -> Vec<Row> {
    let mut removed_after: HashMap<u32, Vec<Row>> = HashMap::new();
    for (ix, h) in doc.hunks.iter().enumerate() {
        if h.removed.is_empty() {
            continue;
        }
        // Removed lines sit above what replaced them, or after the line they followed.
        let after = if h.new_count == 0 {
            h.new_start
        } else {
            h.new_start.saturating_sub(1)
        };
        removed_after
            .entry(after)
            .or_default()
            .extend((0..h.removed.len()).map(|i| Row::Removed(ix, i)));
    }
    place_rows(doc.lines.len() as u32, &removed_after, places, own_composer)
}

/// `layout_rows` on plain numbers: `removed_after` are the removed rows that follow each line
/// (0: before the first).
fn place_rows(
    line_count: u32,
    removed_after: &HashMap<u32, Vec<Row>>,
    places: &[Place],
    own_composer: Option<u32>,
) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::with_capacity(line_count as usize + places.len() + 8);
    let mut card_ix = 0usize;
    // Everything that follows `line`, up to the next line: cards under it, then the step that
    // starts on the next line, which reads before the lines it replaced.
    let after_line = |line: u32, rows: &mut Vec<Row>, card_ix: &mut usize| {
        while places
            .get(*card_ix)
            .is_some_and(|p| p.order() <= (line + 1, 0))
        {
            rows.push(Row::Card(*card_ix));
            *card_ix += 1;
        }
        rows.extend(removed_after.get(&line).into_iter().flatten().cloned());
    };
    after_line(0, &mut rows, &mut card_ix);
    for line in 1..=line_count {
        rows.push(Row::Line(line));
        // Notes on this line first, then a composer of its own.
        while places.get(card_ix).is_some_and(|p| p.order() <= (line, 1)) {
            rows.push(Row::Card(card_ix));
            card_ix += 1;
        }
        if own_composer == Some(line) {
            rows.push(Row::Composer);
        }
        after_line(line, &mut rows, &mut card_ix);
    }
    rows.extend((card_ix..places.len()).map(Row::Card));
    if own_composer.is_some() && line_count == 0 {
        rows.push(Row::Composer); // the file is empty now: keep the draft reachable
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_card_sits_above_its_lines_and_a_note_under_its_own() {
        let places = [Place::Above(2), Place::Below(3)];
        let rows = place_rows(4, &HashMap::new(), &places, None);
        assert_eq!(
            rows,
            vec![
                Row::Line(1),
                Row::Card(0),
                Row::Line(2),
                Row::Line(3),
                Row::Card(1),
                Row::Line(4),
            ]
        );
    }

    #[test]
    fn a_step_card_sits_above_the_lines_its_first_line_replaced() {
        let removed = HashMap::from([(1, vec![Row::Removed(0, 0), Row::Removed(0, 1)])]);
        // A note under line 1 and a composer there stay with line 1.
        let places = [Place::Below(1), Place::Above(2)];
        let rows = place_rows(2, &removed, &places, Some(1));
        assert_eq!(
            rows,
            vec![
                Row::Line(1),
                Row::Card(0),
                Row::Composer,
                Row::Card(1),
                Row::Removed(0, 0),
                Row::Removed(0, 1),
                Row::Line(2),
            ]
        );
    }

    #[test]
    fn a_step_on_the_first_line_opens_the_file() {
        let removed = HashMap::from([(0, vec![Row::Removed(0, 0)])]);
        let rows = place_rows(1, &removed, &[Place::Above(1)], None);
        assert_eq!(rows, vec![Row::Card(0), Row::Removed(0, 0), Row::Line(1)]);
    }
}
