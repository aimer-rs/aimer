use super::*;

#[test]
fn a_vector_is_counted_by_its_capacity_while_it_grows_shrinks_and_is_dropped() {
    memory_tag! { Mine = "grow"; }
    let mut values: TrackedVec<u64, Mine> = Vec::new_in(Tracked::new());
    assert_eq!(usage::<Mine>(), Usage::default(), "an empty vector holds nothing");

    values.push(1);
    assert_eq!(usage::<Mine>().blocks, 1);
    values.extend(0..1000);
    let grown = values.capacity() * 8;
    assert_eq!(usage::<Mine>().bytes, grown);
    assert_eq!(usage::<Mine>().blocks, 1, "growing is the same block");

    values.truncate(3);
    values.shrink_to_fit();
    assert_eq!(usage::<Mine>().bytes, values.capacity() * 8);
    assert!(usage::<Mine>().peak_bytes >= grown, "the most it was is remembered");

    drop(values);
    assert_eq!((usage::<Mine>().bytes, usage::<Mine>().blocks), (0, 0));
}

#[test]
fn a_box_a_clone_and_zeroed_memory_are_counted() {
    memory_tag! { Mine = "box"; }
    let boxed: TrackedBox<[u8; 100], Mine> = Box::new_in([7; 100], Tracked::new());
    let copy = boxed.clone();
    assert_eq!((usage::<Mine>().bytes, usage::<Mine>().blocks), (200, 2));
    drop((boxed, copy));

    let layout = Layout::from_size_align(64, 8).expect("a valid layout");
    let allocator = Tracked::<Mine>::new();
    let block = allocator.allocate_zeroed(layout).expect("memory");
    assert_eq!(usage::<Mine>().bytes, 64);
    // SAFETY: the block was just allocated with this layout, and all of it is initialized.
    unsafe {
        assert!(block.as_ref().iter().all(|byte| *byte == 0));
        allocator.deallocate(block.cast(), layout);
    }
    assert_eq!(usage::<Mine>().bytes, 0);
}

#[test]
fn tracking_and_releasing_a_vector_keep_its_buffer() {
    memory_tag! { Mine = "adopt"; }
    let mut plain = Vec::with_capacity(10);
    plain.extend([String::from("a"), String::from("b")]);
    let (buffer, capacity) = (plain.as_ptr(), plain.capacity());

    let tracked = track::<_, Mine>(plain);
    assert_eq!((tracked.as_ptr(), tracked.capacity()), (buffer, capacity));
    assert_eq!(tracked.as_slice(), ["a", "b"]);
    assert_eq!(
        (usage::<Mine>().bytes, usage::<Mine>().blocks),
        (capacity * size_of::<String>(), 1)
    );

    let plain = release(tracked);
    assert_eq!((plain.as_ptr(), plain.capacity()), (buffer, capacity));
    assert_eq!((usage::<Mine>().bytes, usage::<Mine>().blocks), (0, 0));
}

#[test]
fn vectors_of_nothing_are_counted_as_nothing() {
    memory_tag! { Mine = "nothing"; }
    let empty = track::<u8, Mine>(Vec::new());
    let zero_sized = track::<(), Mine>(vec![(), (), ()]);
    assert_eq!(zero_sized.len(), 3);
    assert_eq!(usage::<Mine>(), Usage::default());
    drop((release(empty), zero_sized));
    assert_eq!(usage::<Mine>(), Usage::default());
}

#[test]
fn collecting_counts_under_the_tag_named_and_no_other() {
    memory_tag! { Mine = "collect"; }
    memory_tag! { Other = "other"; }
    let numbers: TrackedVec<u32, Mine> = (0..50).collect_tracked();
    assert_eq!(usage::<Mine>().bytes, numbers.capacity() * 4);
    assert_eq!(usage::<Other>().bytes, 0);
    assert_eq!(Mine::NAME, "collect");
}

#[test]
fn a_vector_dropped_on_another_thread_is_taken_off_the_same_count() {
    memory_tag! { Mine = "threads"; }
    let numbers: TrackedVec<u32, Mine> = (0..50).collect_tracked();
    std::thread::spawn(move || drop(numbers))
        .join()
        .expect("the thread ends");
    assert_eq!((usage::<Mine>().bytes, usage::<Mine>().blocks), (0, 0));
}
