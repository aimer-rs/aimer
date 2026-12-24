use super::*;
use crate::{memory_tag, usage};

#[repr(align(64))]
#[derive(Clone, Copy)]
struct Wide(u8);

#[test]
fn nothing_is_committed_until_a_block_is_asked_for() {
    let arena: Arena = Arena::new(1024);
    assert_eq!(arena.committed_bytes(), 0);
    let empty: Vec<u64, Arena> = Vec::new_in(arena.clone());
    let zero_sized = Box::new_in((), arena.clone());
    assert_eq!(arena.committed_bytes(), 0, "blocks of no size take no chunk");
    drop((empty, zero_sized));
}

#[test]
fn blocks_are_aligned_and_do_not_overlap() {
    let arena: Arena = Arena::new(1024);
    let mut bytes = Vec::new();
    let mut numbers = Vec::new();
    let mut wide = Vec::new();
    for round in 0..200u8 {
        bytes.push(Box::new_in(round, arena.clone()));
        numbers.push(Box::new_in(u64::from(round) << 32, arena.clone()));
        wide.push(Box::new_in(Wide(round), arena.clone()));
    }
    for round in 0..200u8 {
        let at = usize::from(round);
        assert_eq!(*bytes[at], round);
        assert_eq!(*numbers[at], u64::from(round) << 32);
        assert_eq!(wide[at].0, round);
        assert_eq!((&raw const *numbers[at]).addr() % align_of::<u64>(), 0);
        assert_eq!((&raw const *wide[at]).addr() % 64, 0);
    }
    assert!(arena.committed_bytes() > 1024, "more than one chunk was needed");
}

#[test]
fn a_block_larger_than_a_chunk_gets_its_own_and_the_chunk_in_use_stays_in_use() {
    let arena: Arena = Arena::new(1024);
    let first = Box::new_in(1u32, arena.clone());
    let big = Box::new_in([9u8; 5000], arena.clone());
    assert_eq!(arena.committed_bytes(), 1024 + 5000);
    let second = Box::new_in(2u32, arena.clone());
    assert_eq!(
        arena.committed_bytes(),
        1024 + 5000,
        "the small block fits the first chunk"
    );
    assert_eq!((*first, *second, big[4999]), (1, 2, 9));
}

#[test]
fn the_latest_block_grows_in_place_and_an_older_one_is_moved_with_its_contents() {
    let arena: Arena = Arena::new(4096);
    let mut numbers: Vec<u32, Arena> = Vec::with_capacity_in(4, arena.clone());
    numbers.extend(0..4);
    let at = numbers.as_ptr();
    numbers.reserve_exact(4);
    assert_eq!(numbers.as_ptr(), at, "nothing was allocated after it");

    let _after = Box::new_in(0u8, arena.clone());
    numbers.extend(4..64);
    assert_ne!(numbers.as_ptr(), at);
    assert!(numbers.iter().copied().eq(0..64));

    numbers.truncate(2);
    numbers.shrink_to_fit();
    assert_eq!(numbers.as_slice(), [0, 1]);
    assert_eq!(arena.committed_bytes(), 4096);
}

#[test]
fn the_latest_block_that_is_freed_is_given_out_again() {
    let arena: Arena = Arena::new(1024);
    let first = Box::new_in(1u64, arena.clone());
    let at = (&raw const *first).addr();
    drop(first);
    let again = Box::new_in(2u64, arena.clone());
    assert_eq!((&raw const *again).addr(), at);
}

#[test]
fn the_chunks_live_as_long_as_anything_in_them_and_are_all_freed_after() {
    memory_tag! { Chunks = "arena test"; }
    let arena = Arena::over(256, Tracked::<Chunks>::new());
    let mut numbers = Vec::new_in(arena.clone());
    numbers.extend(0..500u32);
    let held = arena.committed_bytes();
    assert_eq!(usage::<Chunks>().bytes, held);
    drop(arena);
    assert_eq!(usage::<Chunks>().bytes, held, "the vector keeps the arena");
    assert!(numbers.iter().copied().eq(0..500));
    drop(numbers);
    assert_eq!((usage::<Chunks>().bytes, usage::<Chunks>().blocks), (0, 0));
}

#[test]
fn a_chunk_of_no_size_still_works() {
    let arena: Arena = Arena::new(0);
    let number = Box::new_in(5u64, arena.clone());
    assert_eq!(*number, 5);
}

#[test]
fn zeroed_memory_is_zeroed_though_it_was_used_before() {
    let arena: Arena = Arena::new(1024);
    let layout = Layout::from_size_align(32, 8).expect("a valid layout");
    let block = arena.allocate(layout).expect("memory").cast::<u8>();
    // SAFETY: the block is 32 bytes long, was just allocated with `layout`, and is freed once.
    unsafe {
        block.write_bytes(0xAB, 32);
        arena.deallocate(block, layout);
    }
    let again = arena.allocate_zeroed(layout).expect("memory").cast::<u8>();
    assert_eq!(again, block, "the same place is given out");
    // SAFETY: all 32 bytes were initialized by `allocate_zeroed`.
    unsafe {
        assert!(
            std::slice::from_raw_parts(again.as_ptr(), 32)
                .iter()
                .all(|byte| *byte == 0)
        );
        let grown = arena
            .grow_zeroed(again, layout, Layout::from_size_align(64, 8).expect("a valid layout"))
            .expect("memory");
        assert!(grown.as_ref().iter().all(|byte| *byte == 0));
    }
}
