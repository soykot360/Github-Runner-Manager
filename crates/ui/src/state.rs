//! Component state as small copyable handles, so event handlers read and write it without cloning anything first.
//!
//! A handle always gives the newest value. After its component is gone, reading gives the default and writing does
//! nothing: what a handler still needs after waiting, it reads before.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::marker::PhantomData;
use std::rc::Rc;

use gloo::timers::callback::Timeout;
use yew::functional::{UseForceUpdateHandle, hook, use_effect_with, use_force_update, use_memo};

struct Slot {
    value: Rc<dyn Any>,
    update: UseForceUpdateHandle,
}

thread_local! {
    static SLOTS: RefCell<HashMap<usize, Slot>> = RefCell::default();
    static NEXT: Cell<usize> = const { Cell::new(0) };
}

/// A number no other caller got.
fn next() -> usize {
    NEXT.with(|next| {
        next.set(next.get() + 1);
        next.get()
    })
}

pub struct S<T>(usize, PhantomData<fn() -> T>);

impl<T> Clone for S<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for S<T> {}
impl<T> PartialEq for S<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T: Clone + Default + 'static> S<T> {
    pub fn get(self) -> T {
        let value = SLOTS.with(|slots| slots.borrow().get(&self.0).map(|slot| slot.value.clone()));
        value.and_then(|value| value.downcast_ref::<T>().cloned()).unwrap_or_default()
    }

    /// Writes without showing the component again.
    pub fn quiet(self, value: T) {
        let value = Rc::new(value);
        // The old value is dropped once the slots are free again: that can run code which uses them.
        let _old = SLOTS.with(|slots| slots.borrow_mut().get_mut(&self.0).map(|slot| std::mem::replace(&mut slot.value, value)));
    }

    /// Writes and shows the component again, also when the value is the same: a field then shows its state again
    /// instead of what was typed.
    pub fn set(self, value: T) {
        self.quiet(value);
        let update = SLOTS.with(|slots| slots.borrow().get(&self.0).map(|slot| slot.update.clone()));
        if let Some(update) = update {
            update.force_update();
        }
    }

    pub fn change(self, change: impl FnOnce(&mut T)) {
        let mut value = self.get();
        change(&mut value);
        self.set(value);
    }
}

struct Guard(usize);

impl Drop for Guard {
    fn drop(&mut self) {
        let _old = SLOTS.with(|slots| slots.borrow_mut().remove(&self.0));
    }
}

#[hook]
pub fn use_s<T, F>(init: F) -> S<T>
where
    T: Clone + Default + 'static,
    F: FnOnce() -> T,
{
    let update = use_force_update();
    let guard = use_memo((), move |()| {
        let (id, value) = (next(), Rc::new(init())); // init may read other state
        SLOTS.with(|slots| slots.borrow_mut().insert(id, Slot { value, update }));
        Guard(id)
    });
    S(guard.0, PhantomData)
}

/// State that starts with its default.
#[hook]
pub fn use_d<T: Clone + Default + 'static>() -> S<T> {
    use_s(T::default)
}

thread_local! {
    static KEPT: RefCell<HashMap<String, Rc<dyn Any>>> = RefCell::default();
}

/// State that is there again when its page is, until the app closes. Computers have the same pages, so the key names
/// the computer too.
#[hook]
pub fn use_kept<T: Clone + Default + PartialEq + 'static>(key: String) -> S<T> {
    let state = use_s(|| KEPT.with(|kept| kept.borrow().get(&key).and_then(|value| value.downcast_ref::<T>().cloned())).unwrap_or_default());
    use_effect_with(state.get(), move |value| {
        let value: Rc<dyn Any> = Rc::new(value.clone());
        let _old = KEPT.with(|kept| kept.borrow_mut().insert(key, value));
    });
    state
}

/// The value of the newest render, for handlers and timers made by an earlier one.
#[hook]
pub fn use_latest<T: Clone + Default + 'static>(value: T) -> S<T> {
    let kept = use_d::<T>();
    kept.quiet(value);
    kept
}

/// An id for the element of one component.
#[hook]
pub fn use_id(prefix: &'static str) -> Rc<String> {
    use_memo((), move |()| format!("{prefix}-{}", next()))
}

/// Whether what started a read still wants its answer.
#[derive(Clone)]
pub struct Live(Rc<Cell<bool>>);

impl Live {
    pub fn on(&self) -> bool {
        self.0.get()
    }
}

/// Runs an effect whose answer is dropped once deps changed or the component is gone.
#[hook]
pub fn use_live<D: PartialEq + 'static>(deps: D, effect: impl FnOnce(&D, Live) + 'static) {
    use_effect_with(deps, move |deps| {
        let live = Live(Rc::new(Cell::new(true)));
        effect(deps, live.clone());
        move || live.0.set(false)
    });
}

pub fn go(work: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(work);
}

/// Runs later; dropping the answer stops it.
pub fn after(milliseconds: u32, work: impl FnOnce() + 'static) -> Timeout {
    Timeout::new(milliseconds, work)
}
