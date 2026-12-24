use crate::shared::KeepAlive;
use crate::{ErasedFrom, Rubick, Shared, UiAllocator};
use std::borrow::Borrow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::ops::Deref;
use std::ptr::NonNull;
use std::rc::Rc;
use std::slice::SliceIndex;
use std::str::FromStr;

/// An owning, read-only projection into a shared value.
///
/// An internal projected reference stores a strong owner plus a selector. It
/// never stores a raw pointer into the selected field.
struct SharedRef<Owner: ?Sized, Field: ?Sized, Select> {
    owner: Shared<Owner>,
    select: Select,
    field: PhantomData<*const Field>,
}

impl<Owner: ?Sized, Field, Select> SharedRef<Owner, Field, Select>
where
    Field: ?Sized,
    Select: for<'a> Fn(&'a Owner) -> &'a Field,
{
    /// Borrows the selected field.
    #[must_use]
    #[inline]
    pub fn get(&self) -> &Field {
        (self.select)(&self.owner)
    }
}

trait SharedValue<T: ?Sized> {
    fn get(&self) -> &T;
}

impl<Owner: ?Sized, Field, Select> SharedValue<Field> for SharedRef<Owner, Field, Select>
where
    Owner: 'static,
    Field: ?Sized + 'static,
    Select: for<'a> Fn(&'a Owner) -> &'a Field + 'static,
{
    #[inline]
    fn get(&self) -> &Field {
        SharedRef::get(self)
    }
}

// SAFETY: The template carries the vtable for the concrete `SharedRef`, whose
// `SharedValue<Field>` implementation returns a borrow tied to that owner.
unsafe impl<Owner: ?Sized, Field, Select> ErasedFrom<SharedRef<Owner, Field, Select>> for dyn SharedValue<Field>
where
    Owner: 'static,
    Field: ?Sized + 'static,
    Select: for<'a> Fn(&'a Owner) -> &'a Field + 'static,
{
    const TEMPLATE: *const Self = std::ptr::null::<SharedRef<Owner, Field, Select>>() as *const dyn SharedValue<Field>;
}

struct ProjectedShareRef<T: ?Sized + 'static, U: ?Sized + 'static, Select> {
    source: ShareRef<T>,
    select: Select,
    target: PhantomData<*const U>,
}

impl<T, U, Select> SharedValue<U> for ProjectedShareRef<T, U, Select>
where
    T: ?Sized + 'static,
    U: ?Sized + 'static,
    Select: for<'a> Fn(&'a T) -> &'a U,
{
    #[inline]
    fn get(&self) -> &U {
        (self.select)(self.source.get())
    }
}

// SAFETY: The template carries the vtable for `ProjectedShareRef`, whose
// `SharedValue<U>` implementation returns a borrow tied to the source handle.
unsafe impl<T, U, Select> ErasedFrom<ProjectedShareRef<T, U, Select>> for dyn SharedValue<U>
where
    T: ?Sized + 'static,
    U: ?Sized + 'static,
    Select: for<'a> Fn(&'a T) -> &'a U + 'static,
{
    const TEMPLATE: *const Self = std::ptr::null::<ProjectedShareRef<T, U, Select>>() as *const dyn SharedValue<U>;
}

enum ShareRefStorage<T: ?Sized + 'static> {
    /// A target that was found when the handle was made and stays where it is for as long as the
    /// handle does: `owner` keeps it, or, with no owner, it is static.
    ///
    /// Only for targets that cannot differ from one access to the next: a whole value held as it
    /// is, or a fixed part of one. An owner is never given mutable access once it is in here.
    Held {
        target: NonNull<T>,
        owner: Option<Shared<dyn KeepAlive>>,
    },
    /// A selector of the caller's, which is asked on every access.
    Selected(Shared<Rubick<dyn SharedValue<T>, 1>>),
}

/// A type-erased, owning read-only reference to a shared value.
///
/// `ShareRef<T>` is the stable interface for APIs that need to retain a
/// projected value without knowing the owner or selector types used to obtain
/// it. Cloning the handle clones its ownership reference; it never clones the
/// selected value. The returned borrow from [`ShareRef::get`] is tied to the
/// handle. Static-backed handles retain a static reference directly.
///
/// A handle to a whole value, as made from a `String`, an [`Rc`] or a [`Shared`],
/// costs one allocation, and none for a clone or for a [`slice`](ShareRef::slice)
/// of a string. A handle made with a selector costs two, asks the selector on every
/// access, and so is the one to use only when a part has to be picked out.
///
/// [`Shared::project`] creates a projected handle directly. Use
/// [`ShareRef::from_rc`] to retain a value held by an [`Rc`], or
/// [`ShareRef::from_static`] for a value with a static lifetime.
pub struct ShareRef<T: ?Sized + 'static> {
    value: ShareRefStorage<T>,
}

/// Adds projection and [`ShareRef`] conversion methods to [`Rc`] values.
///
/// Import this trait to project a field from an `Rc` into an owning
/// [`ShareRef`]. The returned handle retains an `Rc` clone, so it remains
/// valid after the original `Rc` is dropped; the selected field is not cloned.
///
/// # Examples
///
/// ```
/// use aimer_rubick::RcProjectExt;
/// use std::rc::Rc;
///
/// struct State { title: String }
///
/// let state = Rc::new(State { title: String::from("Aimer") });
/// let title = state.project(|state| state.title.as_str());
/// drop(state);
///
/// assert_eq!(&*title, "Aimer");
/// ```
pub trait RcProjectExt<T: ?Sized + 'static> {
    /// Creates an owning handle to the complete `Rc` value.
    ///
    /// The returned handle retains an `Rc` clone. Use
    /// [`into_share_ref`](Self::into_share_ref) to transfer the `Rc` instead.
    fn as_share_ref(&self) -> ShareRef<T>;

    /// Converts this `Rc` into an owning read-only handle to its value.
    ///
    /// This moves the `Rc` into the returned handle without incrementing its
    /// strong-reference count.
    fn into_share_ref(self) -> ShareRef<T>;

    /// Creates an owning handle to a borrowed part of the `Rc` value.
    fn project<Field, Select>(&self, select: Select) -> ShareRef<Field>
    where
        Field: ?Sized + 'static,
        Select: for<'a> Fn(&'a T) -> &'a Field + 'static;
}

impl<T: ?Sized + 'static> RcProjectExt<T> for Rc<T> {
    #[inline]
    fn as_share_ref(&self) -> ShareRef<T> {
        ShareRef::from_rc(self)
    }

    #[inline]
    fn into_share_ref(self) -> ShareRef<T> {
        ShareRef::holding(self, UiAllocator::current(), Rc::as_ref)
    }

    #[inline]
    fn project<Field, Select>(&self, select: Select) -> ShareRef<Field>
    where
        Field: ?Sized + 'static,
        Select: for<'a> Fn(&'a T) -> &'a Field + 'static,
    {
        ShareRef::from_projection(Shared::new(Rc::clone(self)), move |owner: &Rc<T>| {
            select(owner.as_ref())
        })
    }
}

impl<T: ?Sized + 'static> ShareRef<T> {
    #[inline]
    pub(crate) fn from_projection<Owner: ?Sized, Select>(owner: Shared<Owner>, select: Select) -> Self
    where
        Owner: 'static,
        Select: for<'a> Fn(&'a Owner) -> &'a T + 'static,
    {
        let allocator = UiAllocator::current().or_else(|| owner.ui_allocator());
        let reference = SharedRef {
            owner,
            select,
            field: PhantomData,
        };
        match allocator {
            Some(allocator) => allocator.scope(|| {
                let value: Rubick<dyn SharedValue<T>, 1> = Rubick::erase(reference);
                Self {
                    value: ShareRefStorage::Selected(Shared::new_in(value, &allocator)),
                }
            }),
            None => {
                let value: Rubick<dyn SharedValue<T>, 1> = Rubick::erase(reference);
                Self {
                    value: ShareRefStorage::Selected(Shared::new(value)),
                }
            }
        }
    }

    /// Moves `owner` into one allocation and holds what `target` finds in it.
    ///
    /// `target` is asked once. It is for the whole value, or what the owner
    /// points at, which cannot change while only shared access is possible.
    #[inline]
    fn holding<Owner: 'static>(
        owner: Owner,
        allocator: Option<UiAllocator>,
        target: impl for<'a> FnOnce(&'a Owner) -> &'a T,
    ) -> Self {
        let (owner, stored) = Shared::<dyn KeepAlive>::inline_in(owner, allocator, |owner| owner as *mut dyn KeepAlive);
        // SAFETY: `stored` is the owner that was just moved into the allocation
        // `owner` keeps, and nothing has mutable access to it.
        let target = NonNull::from(target(unsafe { stored.as_ref() }));
        Self {
            value: ShareRefStorage::Held {
                target,
                owner: Some(owner),
            },
        }
    }

    /// [`holding`](Self::holding) for a value held by a [`Shared`], whose heap
    /// is used when no other is in scope.
    #[inline]
    pub(crate) fn holding_shared(owner: Shared<T>) -> Self {
        let allocator = UiAllocator::current().or_else(|| owner.ui_allocator());
        Self::holding(owner, allocator, |owner: &Shared<T>| &**owner)
    }

    /// Creates a handle to a value whose reference is valid for the program's
    /// lifetime.
    ///
    /// The static reference is stored directly, so construction and cloning do
    /// not allocate.
    #[must_use]
    #[inline]
    pub fn from_static(value: &'static T) -> Self {
        Self {
            value: ShareRefStorage::Held {
                target: NonNull::from(value),
                owner: None,
            },
        }
    }

    /// Creates a shared handle from an existing [`Rc`].
    ///
    /// The `Rc` is retained without cloning its value. Use [`ShareRef::project`]
    /// to narrow a `ShareRef<String>` to a `ShareRef<str>` without copying the
    /// string contents.
    #[must_use]
    #[inline]
    pub fn from_rc(rc: &Rc<T>) -> Self {
        Self::holding(Rc::clone(rc), UiAllocator::current(), Rc::as_ref)
    }

    /// Projects this handle to a borrowed subvalue without cloning it.
    ///
    /// `select` is asked on every access. For a fixed part of a string,
    /// [`slice`](ShareRef::slice) is far cheaper.
    #[must_use]
    #[inline]
    pub fn project<U, Select>(self, select: Select) -> ShareRef<U>
    where
        U: ?Sized + 'static,
        Select: for<'a> Fn(&'a T) -> &'a U + 'static,
    {
        let allocator = match &self.value {
            ShareRefStorage::Held { target, owner: None } => {
                // SAFETY: a target with no owner is static.
                let value: &'static T = unsafe { &*target.as_ptr() };
                return ShareRef::from_static(select(value));
            }
            ShareRefStorage::Held { owner: Some(owner), .. } => UiAllocator::current().or_else(|| owner.ui_allocator()),
            ShareRefStorage::Selected(value) => UiAllocator::current().or_else(|| value.ui_allocator()),
        };
        let projected = ProjectedShareRef {
            source: self,
            select,
            target: PhantomData,
        };
        match allocator {
            Some(allocator) => allocator.scope(|| {
                let value: Rubick<dyn SharedValue<U>, 1> = Rubick::erase(projected);
                ShareRef {
                    value: ShareRefStorage::Selected(Shared::new_in(value, &allocator)),
                }
            }),
            None => {
                let value: Rubick<dyn SharedValue<U>, 1> = Rubick::erase(projected);
                ShareRef {
                    value: ShareRefStorage::Selected(Shared::new(value)),
                }
            }
        }
    }

    /// Whether every access gives the same target, for as long as the handle lives.
    ///
    /// A handle made with a selector, by `project` or from such a handle, asks the selector each
    /// time, which may answer differently, and so is not fixed. Every other handle is. A
    /// [`slice`](ShareRef::slice) of a fixed handle is fixed too and costs nothing, while a
    /// slice of one that is not asks the selector as well.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_rubick::{ShareRef, Shared};
    ///
    /// assert!(ShareRef::<str>::from(String::from("held")).is_fixed());
    ///
    /// let pair = Shared::new((1_u32, 2_u32));
    /// assert!(!pair.project(|pair: &(u32, u32)| &pair.0).is_fixed());
    /// ```
    #[must_use]
    #[inline]
    pub fn is_fixed(&self) -> bool {
        matches!(self.value, ShareRefStorage::Held { .. })
    }

    /// Borrows the retained value.
    #[must_use]
    #[inline]
    pub fn get(&self) -> &T {
        match &self.value {
            // SAFETY: the owner held beside the target keeps it where it is,
            // or it is static; see `ShareRefStorage::Held`.
            ShareRefStorage::Held { target, .. } => unsafe { target.as_ref() },
            ShareRefStorage::Selected(value) => value.get(),
        }
    }

    /// Returns `true` when both handles resolve to the same target pointer.
    #[must_use]
    #[inline]
    pub fn ptr_eq(this: &Self, other: &Self) -> bool {
        std::ptr::eq(this.get(), other.get())
    }
}

impl<T: Clone + 'static> ShareRef<[T]> {
    /// Clones the elements of `value` into an owned shared slice.
    #[must_use]
    #[inline]
    pub fn from_slice(value: &[T]) -> Self {
        Self::holding(Box::<[T]>::from(value), UiAllocator::current(), |value| value)
    }
}

impl<T: Clone + 'static, const N: usize> From<&[T; N]> for ShareRef<[T]> {
    fn from(value: &[T; N]) -> Self {
        Self::from_slice(value)
    }
}

impl<T: 'static, const N: usize> From<[T; N]> for ShareRef<[T]> {
    fn from(value: [T; N]) -> Self {
        Self::holding(Box::new(value) as Box<[T]>, UiAllocator::current(), |value| value)
    }
}

impl ShareRef<str> {
    /// Copies `value` into an owned string retained by this handle.
    #[must_use]
    #[inline]
    pub fn from_str_slice(value: &str) -> Self {
        Self::holding(Box::<str>::from(value), UiAllocator::current(), |value| value)
    }
}

impl From<String> for ShareRef<str> {
    fn from(value: String) -> Self {
        Self::holding(value.into_boxed_str(), UiAllocator::current(), |value| value)
    }
}

impl<T: FromStr + 'static> FromStr for ShareRef<T> {
    type Err = T::Err;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        T::from_str(value).map(|value| Self::holding(value, UiAllocator::current(), |value| value))
    }
}

impl Default for ShareRef<str> {
    #[inline]
    fn default() -> Self {
        Self::from_static("")
    }
}

impl<T> From<Shared<T>> for ShareRef<T> {
    fn from(this: Shared<T>) -> Self {
        this.into_share_ref()
    }
}

impl FromStr for ShareRef<str> {
    type Err = std::convert::Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_str_slice(value))
    }
}

impl<T: ?Sized + 'static> Clone for ShareRef<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            value: match &self.value {
                ShareRefStorage::Held { target, owner } => ShareRefStorage::Held {
                    target: *target,
                    owner: owner.clone(),
                },
                ShareRefStorage::Selected(value) => ShareRefStorage::Selected(value.clone()),
            },
        }
    }
}

impl<T: ?Sized + 'static> Deref for ShareRef<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        self.get()
    }
}

impl<T: ?Sized + 'static> AsRef<T> for ShareRef<T> {
    #[inline]
    fn as_ref(&self) -> &T {
        self.get()
    }
}

impl<T: ?Sized + 'static> Borrow<T> for ShareRef<T> {
    fn borrow(&self) -> &T {
        self.get()
    }
}

impl<T: Borrow<str> + 'static> Borrow<str> for ShareRef<T> {
    fn borrow(&self) -> &str {
        Borrow::<str>::borrow(self.get())
    }
}

impl<T: ?Sized + Hash + 'static> Hash for ShareRef<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.get().hash(state);
    }
}

impl<T: ?Sized + fmt::Debug + 'static> fmt::Debug for ShareRef<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.get(), formatter)
    }
}

impl<T: ?Sized + fmt::Display + 'static> fmt::Display for ShareRef<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.get(), formatter)
    }
}

impl<T, U> PartialEq<ShareRef<U>> for ShareRef<T>
where
    T: ?Sized + PartialEq<U> + 'static,
    U: ?Sized + 'static,
{
    fn eq(&self, other: &ShareRef<U>) -> bool {
        self.get() == other.get()
    }
}

impl<T: ?Sized + 'static> From<&'static T> for ShareRef<T> {
    fn from(value: &'static T) -> Self {
        ShareRef::from_static(value)
    }
}

impl<T: ?Sized + Eq + 'static> Eq for ShareRef<T> {}

impl ShareRef<str> {
    /// A handle to the part of this string at `range`, which shares the string
    /// and allocates nothing.
    ///
    /// A range is a fixed part, so unlike [`project`](ShareRef::project) there
    /// is no selector to keep. For a handle that was itself made with a selector,
    /// the part is taken of whatever the selector gives, as `project` would.
    ///
    /// # Panics
    ///
    /// If `range` is past the end or cuts a character: at once, or, for a handle
    /// made with a selector, when it is read.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_rubick::ShareRef;
    ///
    /// let line = ShareRef::<str>::from(String::from("title: Aimer"));
    /// let title = line.clone().slice(7..);
    ///
    /// assert_eq!(&*title, "Aimer");
    /// ```
    #[must_use]
    #[inline]
    pub fn slice<I>(self, range: I) -> ShareRef<str>
    where
        I: SliceIndex<str, Output = str> + Clone + 'static,
    {
        match self.value {
            ShareRefStorage::Held { target, owner } => {
                // SAFETY: as in `get`; the part stays with the same owner.
                let part = NonNull::from(&unsafe { target.as_ref() }[range]);
                ShareRef {
                    value: ShareRefStorage::Held { target: part, owner },
                }
            }
            selected @ ShareRefStorage::Selected(_) => {
                ShareRef { value: selected }.project(move |value: &str| &value[range.clone()])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::{Shared, UiMemory};

    /// How many handles the tests of memory use make: enough to need many times the pages the heap
    /// takes at once, which is what it can be asked about.
    const MANY: usize = if cfg!(miri) { 200 } else { 100_000 };

    /// The handles `make` makes in a UI heap of their own, after `first`, and the bytes that heap
    /// grew by for them.
    fn grown_by<F, T>(first: impl FnOnce() -> F, make: impl Fn(&F, usize) -> T) -> (usize, Vec<T>) {
        let memory = UiMemory::new(256 * 1024 * 1024);
        memory.allocator().scope(|| {
            let first = first();
            let mut made = Vec::with_capacity(MANY);
            made.push(make(&first, 0));
            let before = memory.committed_bytes();
            made.extend((1..MANY).map(|index| make(&first, index)));
            (memory.committed_bytes() - before, made)
        })
    }

    /// Counts how often it is dropped, and owns a string.
    struct Owner {
        text: String,
        drops: Rc<Cell<usize>>,
    }

    impl Drop for Owner {
        fn drop(&mut self) {
            self.drops.set(self.drops.get() + 1);
        }
    }

    fn owner(drops: &Rc<Cell<usize>>) -> Owner {
        Owner {
            text: "pineapple on a pizza".to_owned(),
            drops: Rc::clone(drops),
        }
    }

    fn is_inside(part: &str, whole: &str) -> bool {
        let whole = whole.as_bytes().as_ptr_range();
        let part = part.as_bytes().as_ptr_range();
        whole.start <= part.start && part.end <= whole.end
    }

    #[test]
    fn a_slice_shares_the_text_and_outlives_the_handle_it_came_from() {
        let whole = ShareRef::<str>::from("pineapple on a pizza".to_owned());

        let slice = whole.clone().slice(0..9);
        let nested = slice.clone().slice(4..);

        assert!(is_inside(&slice, &whole) && is_inside(&nested, &whole));
        drop(whole);
        assert_eq!((&*slice, &*nested), ("pineapple", "apple"));
    }

    #[test]
    fn slicing_allocates_nothing() {
        let (bytes, kept) = grown_by(
            || ShareRef::<str>::from("pineapple on a pizza".to_owned()),
            |whole, _| whole.clone().slice(0..9),
        );

        assert_eq!(bytes, 0, "{} bytes for each slice", bytes / MANY);
        assert!(kept.iter().all(|slice| &**slice == "pineapple"));
    }

    #[test]
    fn holding_a_string_takes_one_small_allocation() {
        let (bytes, kept) = grown_by(|| (), |(), index| ShareRef::<str>::from(format!("text {index}")));

        assert!(bytes <= MANY * 112, "{} bytes each", bytes / MANY);
        assert_eq!(&*kept[MANY - 1], format!("text {}", MANY - 1));
    }

    #[test]
    fn a_handle_is_no_larger_than_three_words() {
        assert!(size_of::<ShareRef<str>>() <= 3 * size_of::<usize>());
    }

    #[test]
    fn a_selector_is_evaluated_on_every_access_and_so_is_a_slice_of_it() {
        let second = Rc::new(Cell::new(false));
        let chosen = Rc::clone(&second);
        let owner = Shared::new((String::from("apple pie"), String::from("lemon tart")));
        let selected: ShareRef<str> = owner.project(
            move |pair: &(String, String)| {
                if chosen.get() { pair.1.as_str() } else { pair.0.as_str() }
            },
        );
        let slice = selected.clone().slice(0..5);
        assert_eq!((&*selected, &*slice), ("apple pie", "apple"));

        second.set(true);

        assert_eq!((&*selected, &*slice), ("lemon tart", "lemon"));
    }

    #[test]
    fn only_a_handle_with_a_selector_to_ask_is_not_fixed() {
        let owned = ShareRef::<str>::from("pineapple".to_owned());
        let rc = Rc::new(7_u32);
        let shared = Shared::new(String::from("pizza"));
        let selected = shared.clone().project(|text: &String| text.as_str());

        assert!(owned.is_fixed() && owned.clone().slice(4..).is_fixed());
        assert!(ShareRef::from_static("static").is_fixed());
        assert!(ShareRef::from_rc(&rc).is_fixed() && shared.as_share_ref().is_fixed());
        assert!(
            ShareRef::from_static("static")
                .project(|text: &str| &text[1..])
                .is_fixed(),
            "a part of a static is a static"
        );
        assert!(!selected.is_fixed());
        assert!(!selected.clone().slice(1..).is_fixed());
        assert!(!owned.project(|text: &str| text).is_fixed());
    }

    #[test]
    fn a_slice_of_a_static_string_is_static() {
        let (bytes, slices) = grown_by(|| (), |(), _| ShareRef::from_static("pineapple").slice(4..));
        assert_eq!(bytes, 0);
        assert_eq!(&*slices[0], "apple");
    }

    #[test]
    #[should_panic]
    fn slicing_past_the_end_panics_at_once() {
        let _ = ShareRef::<str>::from("short".to_owned()).slice(2..9);
    }

    #[test]
    #[should_panic]
    fn slicing_inside_a_character_panics_at_once() {
        let _ = ShareRef::<str>::from("é".to_owned()).slice(1..);
    }

    #[test]
    fn an_owner_is_dropped_once_with_the_last_handle() {
        let drops = Rc::new(Cell::new(0));
        let shared = Shared::new(owner(&drops));
        let whole = shared.as_share_ref();
        let moved = shared.clone().into_share_ref();
        let field = shared.project(|owner: &Owner| owner.text.as_str());
        let slice = field.clone().slice(0..9);
        let again = whole.clone();
        assert_eq!(Shared::strong_count(&shared), 4);
        drop(shared);

        drop((whole, moved, field));
        assert_eq!(drops.get(), 0);
        assert_eq!((&*slice, again.text.as_str()), ("pineapple", "pineapple on a pizza"));
        drop(again);
        assert_eq!(drops.get(), 0);
        drop(slice);

        assert_eq!(drops.get(), 1);
    }

    #[test]
    fn handles_made_from_an_rc_hold_it() {
        let drops = Rc::new(Cell::new(0));
        let rc = Rc::new(owner(&drops));
        let held = ShareRef::from_rc(&rc);
        let moved = Rc::clone(&rc).into_share_ref();
        assert_eq!(Rc::strong_count(&rc), 3);
        assert!(ShareRef::ptr_eq(&held, &moved));
        assert!(std::ptr::eq(held.get(), &*rc));

        drop((rc, moved));
        assert_eq!(held.text, "pineapple on a pizza");
        drop(held);

        assert_eq!(drops.get(), 1);
    }

    #[test]
    fn owned_strings_and_slices_are_held_through_every_constructor() {
        let from_string = ShareRef::<str>::from(String::from("one"));
        let from_slice = ShareRef::<str>::from_str_slice("two");
        let parsed: ShareRef<str> = "three".parse().expect("any text is a string");
        let empty = ShareRef::<str>::default();
        let numbers = ShareRef::<[u32]>::from_slice(&[1, 2, 3]);
        let array = ShareRef::<[u32]>::from([4, 5]);
        let number: ShareRef<u32> = "42".parse().expect("a number");
        let shared: ShareRef<String> = Shared::new(String::from("four")).into();
        let narrowed = shared.clone().project(|text: &String| text.as_str());
        let unsized_owner = Shared::<str>::from("five").into_share_ref();

        assert_eq!(
            (&*from_string, &*from_slice, &*parsed, &*empty),
            ("one", "two", "three", "")
        );
        assert_eq!((&numbers[..], &array[..], *number), (&[1, 2, 3][..], &[4, 5][..], 42));
        assert_eq!((shared.as_str(), &*narrowed, &*unsized_owner), ("four", "four", "five"));
    }
}
