//! A mark registers the path of the source it dirties in the index only while that pays.

use super::*;

fn source_at(path: &[ElementId]) -> Rc<DirtySource> {
    let source = DirtySource::new(Rc::new(Cell::new(false)));
    source.set_path(path);
    source
}

#[test]
fn a_source_marked_while_the_index_is_unusable_is_registered_by_the_pass_that_reaches_it() {
    let path = [ElementId::next(), ElementId::next(), ElementId::next()];
    let source = source_at(&path);
    invalidate_dirty_paths();

    assert!(source.mark());
    assert!(
        !dirty_path_contains(path[2]),
        "the pass that follows walks everything, so the mark has nothing to register for"
    );

    // The pass reaches the source and sees it dirty and not indexed.
    source.set_path(&path);
    assert!(
        path.iter().all(|id| dirty_path_contains(*id)),
        "a dirty source the pass reached must be on the index the pass leaves behind"
    );

    source.clear();
    assert!(
        path.iter().all(|id| !dirty_path_contains(*id)),
        "clearing leaves a path behind"
    );
}

#[test]
fn one_mark_stops_registering_paths_at_its_limit_and_discards_the_index() {
    let sources: Vec<(Rc<DirtySource>, [ElementId; 2])> = (0..MARK_PATHS_REGISTERED_LIMIT + 6)
        .map(|_| {
            let path = [ElementId::next(), ElementId::next()];
            (source_at(&path), path)
        })
        .collect();
    mark_dirty_paths_ready();

    {
        let (_scope, outermost) = begin_rebuild_mark();
        assert!(outermost);
        for (source, _) in &sources {
            assert!(source.mark());
        }
    }

    let registered = sources.iter().filter(|(_, path)| dirty_path_contains(path[1])).count();
    assert_eq!(registered, MARK_PATHS_REGISTERED_LIMIT);
    assert!(
        !dirty_paths_are_ready(),
        "a mark past its limit leaves the pass to walk everything"
    );
    for (source, path) in &sources {
        source.clear();
        assert!(!dirty_path_contains(path[1]));
    }
}

#[test]
fn marks_that_stand_alone_each_count_from_zero() {
    mark_dirty_paths_ready();
    for _ in 0..MARK_PATHS_REGISTERED_LIMIT * 3 {
        let path = [ElementId::next(), ElementId::next()];
        let source = source_at(&path);
        assert!(source.mark());
        assert!(dirty_path_contains(path[1]), "a lone mark must register its path");
        source.clear();
    }
    assert!(dirty_paths_are_ready(), "lone marks must not discard the index");
}
