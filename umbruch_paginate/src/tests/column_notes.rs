//! Footnotes at the bottom of the columns of a container.

use super::*;

/// The area of the notes: 4 of a rule and what is around it.
const AREA: crate::FootnoteArea = crate::FootnoteArea { inline_size: 300.0, overhead: 4.0, max_content_height: None };

/// Paragraphs of lines of 10 with a break of the columns between them. `calls`: by paragraph, the lines with a call and the
/// lines of its note.
fn content(paragraphs: &[u32], calls: &[(u32, u32, &[f64])], policy: crate::FootnotePolicy) -> (Vec<Item>, Notes) {
    let mut flow = GalleyFlow::new();
    for (number, &lines) in paragraphs.iter().enumerate() {
        if number > 0 {
            flow.break_at(ALLOWED, BreakLevel::Column);
        }
        flow.paragraph(&vec![10.0; lines as usize], 1, 1, false);
    }
    let (problem, galley) = flow.finish(page(100.0));
    let mut service = Notes { galley, calls: HashMap::new(), notes: vec![], containers: vec![], lists: NoteLists::default() };
    for &(paragraph, line, note) in calls {
        let call = crate::FootnoteCall { note: BoxRef(NOTES + service.notes.len() as u32), policy };
        service.notes.push(note.to_vec());
        service.calls.entry(paragraph).or_default().push((line, call));
    }
    (problem.items, service)
}

/// The columns of all fragments of a container on pages where this is available.
fn fragments(items: &[Item], service: &mut Notes, columns: Columns, available: f32) -> Vec<FragmentPlan> {
    let numbering = Numbering::new(items, |_| 0);
    let content = Content { items, repeats: &[], numbering: &numbering };
    let room = ColumnRoom::Fragment { available, fresh: available, bottom: 0.0, page_breaks: true };
    let (mut plans, mut from) = (vec![], None);
    loop {
        let mut plan = FragmentPlan::default();
        plan_columns(service, content, columns, from, room, Variants::default(), &mut plan);
        from = plan.end;
        plans.push(plan);
        assert!(plans.len() < 200, "the fragments do not get to the end");
        if from.is_none() {
            return plans;
        }
    }
}

fn two(fill: ColumnFill) -> Columns {
    Columns { count: 2, inline: 300.0, fill, in_turn: false, footnote_area: Some(AREA) }
}

/// The notes of every column: the number of the note, and the line that it starts with there.
fn notes(plan: &FragmentPlan) -> Vec<Vec<(u32, u32)>> {
    let line = |at: Position| if let Position::InParagraph { cut, .. } = at { cut.0 } else { 0 };
    plan.notes.iter().map(|column| column.iter().map(|part| (part.note.0 - NOTES, line(part.start))).collect()).collect()
}

const AUTO: crate::FootnotePolicy = crate::FootnotePolicy::Auto;

#[test]
fn a_note_is_in_the_column_that_has_its_call() {
    // 18 lines and 2 notes of 6, in columns of 100: the notes make them 9 and 9
    let (items, mut service) = content(&[18], &[(0, 3, &[6.0]), (0, 15, &[6.0])], AUTO);
    for fill in [ColumnFill::Balance, ColumnFill::Auto] {
        let plans = fragments(&items, &mut service, two(fill), 100.0);
        assert_eq!(plans.len(), 1);
        assert_eq!(notes(&plans[0]), [vec![(0, 0)], vec![(1, 0)]]);
        assert_eq!(plans[0].used, [100.0, 100.0]);
        assert_eq!(plans[0].floats_used, [10.0, 10.0]);
        assert_eq!((plans[0].footnotes, plans[0].overflow), (FootnoteCost::default(), false));
    }
}

#[test]
fn columns_are_balanced_with_their_notes() {
    // 10 lines, and a note of 36 that is called for by the first: 3 and 7 lines
    let (items, mut service) = content(&[10], &[(0, 1, &[36.0])], AUTO);
    let plans = fragments(&items, &mut service, two(ColumnFill::Balance), 200.0);
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].used, [70.0, 70.0]);
    assert_eq!(notes(&plans[0]), [vec![(0, 0)], vec![]]);
    // a container that is not split is as high as that, too
    let numbering = Numbering::new(&items, |_| 0);
    let content = Content { items: &items, repeats: &[], numbering: &numbering };
    let mut plan = FragmentPlan::default();
    plan_columns(&mut service, content, two(ColumnFill::Balance), None, ColumnRoom::Content { content: 100.0 }, Variants::default(), &mut plan);
    assert_eq!((plan.used, plan.height), (vec![70.0, 70.0], 70.0));
}

#[test]
fn a_note_that_has_no_room_goes_on_in_the_next_column_and_the_next_fragment() {
    // the call is on the last line that the first column has room for: the note of 5 lines of 10 is split
    let (items, mut service) = content(&[30], &[(0, 1, &[10.0; 30])], AUTO);
    let plans = fragments(&items, &mut service, two(ColumnFill::Auto), 104.0);
    // (the text has a line in every column at the least)
    assert_eq!(notes(&plans[0])[0], [(0, 0)]);
    let parts: usize = plans.iter().map(|plan| notes(plan).iter().flatten().count()).sum();
    assert!(parts > 2, "{parts}");
    let used: f64 = plans.iter().flat_map(|plan| plan.notes.iter()).flatten().map(|part| part.part.used).sum();
    assert_eq!(used, 300.0);
    assert!(plans[0].footnotes.splits > 0);
    let list = plans[0].end.unwrap().notes;
    assert_eq!(service.lists.get(list).len(), 1);
}

#[test]
fn a_line_with_a_call_goes_to_the_column_that_has_room_for_the_note() {
    // the call is on line 9, and there is no room for the note below it
    for policy in [AUTO, crate::FootnotePolicy::Line] {
        let (items, mut service) = content(&[14], &[(0, 9, &[20.0])], policy);
        let plans = fragments(&items, &mut service, two(ColumnFill::Auto), 100.0);
        assert_eq!(plans[0].columns[0].1, Position::InParagraph { item: 0, cut: Cut(8) });
        assert_eq!(notes(&plans[0]), [vec![], vec![(0, 0)]]);
    }
}

#[test]
fn columns_that_have_the_rest_of_the_content_have_all_its_notes() {
    let (items, mut service) = content(&[10], &[(0, 9, &[10.0; 9]), (0, 10, &[10.0; 9])], AUTO);
    let numbering = Numbering::new(&items, |_| 0);
    let content = Content { items: &items, repeats: &[], numbering: &numbering };
    let limited = crate::FootnoteArea { max_content_height: Some(20.0), ..AREA };
    for (height, area) in [(50.0, AREA), (100.0, AREA), (60.0, limited), (400.0, limited)] {
        for fill in [ColumnFill::Balance, ColumnFill::Auto] {
            let columns = Columns { footnote_area: Some(area), ..two(fill) };
            let mut plan = FragmentPlan::default();
            plan_columns(&mut service, content, columns, None, ColumnRoom::Fixed(height), Variants::default(), &mut plan);
            let used: f64 = plan.notes.iter().flatten().map(|part| part.part.used).sum();
            assert_eq!((plan.columns.len() <= 2, used, plan.end), (true, 180.0, None), "{height} {fill:?}");
            assert_eq!(plan.overflow, height < 200.0, "{height} {fill:?}");
            assert!(plan.footnotes.policy_violations > 0 || area == AREA);
        }
    }
}

/// The notes that wait are told apart by the container that they are for.
#[test]
fn the_notes_of_a_container_are_taken_out_of_a_cut() {
    let mut lists = NoteLists::default();
    let note = |number: u32| PendingNote::new(BoxRef(number));
    let at = ContainerCut::at_item(4);
    assert_eq!(lists.leave(at, &[]), at);
    let inner = lists.leave(at, &[note(1), note(2)]);
    let outer = lists.leave(inner, &[note(7)]);
    assert_eq!(lists.get(outer.notes), [note(1), note(2), note(7)]);
    assert_eq!(lists.take(outer, |note| note.0 == 7), (vec![note(7)], inner));
    assert_eq!(lists.take(inner, |note| note.0 < 7), (vec![note(1), note(2)], at));
    assert_eq!(lists.take(at, |_| true), (vec![], at));
}

/// Whatever the content is: every note is in the columns once, whole and in order, not in front of its call, and no column is
/// higher than it can be if there was a way.
#[test]
fn every_note_is_in_the_columns_from_its_call_on() {
    let mut rng = Rng(0x5eed_0fc0_1ab1_e500);
    let (mut split, mut late) = (0, 0);
    for case in 0..400 {
        let paragraphs: Vec<u32> = (0..1 + rng.next(6)).map(|_| 1 + rng.next(12) as u32).collect();
        let bodies: Vec<Vec<f64>> = (0..rng.next(7)).map(|_| vec![8.0; 1 + rng.next(if case % 3 == 0 { 20 } else { 4 }) as usize]).collect();
        let mut places: Vec<(u32, u32)> = bodies
            .iter()
            .map(|_| {
                let paragraph = rng.next(paragraphs.len() as u64) as u32;
                (paragraph, 1 + rng.next(u64::from(paragraphs[paragraph as usize])) as u32)
            })
            .collect();
        places.sort_unstable();
        let calls: Vec<_> = places.iter().zip(&bodies).map(|(&(paragraph, line), body)| (paragraph, line, &body[..])).collect();
        let policy = [AUTO, crate::FootnotePolicy::Line, crate::FootnotePolicy::Block][rng.next(3) as usize];
        let (items, mut service) = content(&paragraphs, &calls, policy);
        let fill = [ColumnFill::Auto, ColumnFill::Balance, ColumnFill::BalanceAll][rng.next(3) as usize];
        let area = crate::FootnoteArea { max_content_height: (rng.next(3) == 0).then_some(30.0), ..AREA };
        let columns = Columns { count: 1 + rng.next(3) as usize, fill, in_turn: rng.next(2) == 0, footnote_area: Some(area), ..two(fill) };
        let available = 40.0 + 10.0 * rng.next(12) as f32;
        let plans = fragments(&items, &mut service, columns, available);
        // where the notes go on, and the place in the content that each column starts and ends at
        let mut next: Vec<Option<Position>> = vec![Some(START); bodies.len()];
        let mut at = START;
        for plan in &plans {
            assert!(plan.columns.len() <= columns.count);
            assert_eq!(plan.notes.len(), plan.columns.len());
            assert!(!plan.overflow && plan.used.iter().all(|&used| used <= available + 0.01), "{case}: {plan:?}");
            for (&(start, end), parts) in plan.columns.iter().zip(plan.notes.iter()) {
                assert_eq!(start.order(), at.order(), "{case}");
                at = end;
                for part in parts {
                    let number = (part.note.0 - NOTES) as usize;
                    assert!(next[..number].iter().all(|next| next.is_none()), "{case}: the notes keep their order");
                    assert_eq!(next[number], Some(part.start), "{case}");
                    next[number] = part.part.end;
                    let (paragraph, line) = places[number];
                    let behind_call = Position::InParagraph { item: 2 * paragraph as usize, cut: Cut(line) };
                    assert!(end.order() >= behind_call.order(), "{case}: note {number} is in front of its call");
                    let is_late = part.start == START && start.order() >= behind_call.order();
                    late += usize::from(is_late);
                    split += usize::from(part.part.end.is_some());
                }
            }
            assert!(plan.end.is_some() || next.iter().all(|next| next.is_none()), "{case}: all notes are there");
        }
        assert_eq!(at, Position::Item(items.len()), "{case}");
    }
    assert!(split > 50 && late > 10, "{split} notes are split and {late} start late");
}
