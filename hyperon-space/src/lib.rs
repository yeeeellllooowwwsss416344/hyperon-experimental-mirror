//! Space is a storage for atoms with search queries execution capability.
//! This module is intended to keep different space implementations.

pub mod index;

use std::fmt::Display;
use std::borrow::Cow;
use std::sync::{self, Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use hyperon_common::FlexRef;
use hyperon_atom::*;
use hyperon_atom::matcher::{Bindings, BindingsSet, apply_bindings_to_atom_move};
use hyperon_atom::subexpr::split_expr;

/// Symbol to concatenate queries to space.
pub const COMMA_SYMBOL : Atom = sym!(",");
pub const ATOM_TYPE_SPACE: Atom = sym!("SpaceType");

/// Contains information about space modification event.
#[derive(Clone, Debug, PartialEq)]
pub enum SpaceEvent {
    /// Atom is added into a space.
    Add(Atom),
    /// Atom is removed from space.
    Remove(Atom),
    /// First atom is replaced by the second one.
    Replace(Atom, Atom),
}

/// Space modification event observer trait.
///
/// # Examples
///
/// ```
/// use hyperon_atom::sym;
/// use hyperon_space::*;
/// use hyperon::space::grounding::*;
/// use std::sync::{Arc, Mutex};
///
/// struct MyObserver {
///     events: Vec<SpaceEvent>
/// }
///
/// impl SpaceObserver for MyObserver {
///     fn notify(&mut self, event: &SpaceEvent) {
///         self.events.push(event.clone());
///     }
/// }
///
/// let mut space = GroundingSpace::new();
/// let observer = space.common().register_observer(MyObserver{ events: Vec::new() });
/// 
/// space.add(sym!("A"));
/// space.replace(&sym!("A"), sym!("B"));
/// space.remove(&sym!("B"));
///
/// assert_eq!(observer.borrow().events, vec![SpaceEvent::Add(sym!("A")),
///     SpaceEvent::Replace(sym!("A"), sym!("B")),
///     SpaceEvent::Remove(sym!("B"))]);
/// ```
pub trait SpaceObserver: Send {
    /// Notifies about space modification.
    fn notify(&mut self, event: &SpaceEvent);
}

/// A reference to a SpaceObserver that has been registered with a Space
#[derive(Clone)]
pub struct SpaceObserverRef<T: SpaceObserver> (Arc<Mutex<T>>);

impl<T: SpaceObserver> SpaceObserverRef<T> {
    /// Returns a guard to access the [SpaceObserver]
    pub fn borrow(&self) -> MutexGuard<'_, T> {
        self.0.lock().expect("Mutex is poisoned")
    }
    /// Returns a guard to mutably access the [SpaceObserver]
    pub fn borrow_mut(&self) -> MutexGuard<'_, T> {
        self.0.lock().expect("Mutex is poisoned")
    }
    /// Returns the contents of the `SpaceObserverRef`
    ///
    /// This method is used in the implementation of the C API bindings, and is probably
    /// not necessary for Rust API clients
    pub fn into_inner(self) -> Arc<Mutex<T>> {
        self.0
    }
}

impl<T: SpaceObserver> From<Arc<Mutex<T>>> for SpaceObserverRef<T> {
    fn from(observer: Arc<Mutex<T>>) -> Self {
        Self(observer)
    }
}

/// A common object that needs to be maintained by all objects implementing the Space trait
#[derive(Default)]
pub struct SpaceCommon {
    pub observers: RwLock<Vec<sync::Weak<Mutex<dyn SpaceObserver>>>>,
}
impl SpaceCommon {
    /// Registers space modifications `observer`. Observer is automatically deregistered when
    /// the returned [SpaceObserverRef] and any clones are dropped.
    /// 
    /// See [SpaceObserver] for usage example.
    pub fn register_observer<T: SpaceObserver + 'static>(&self, observer: T) -> SpaceObserverRef<T> {
        let observer_ref = Arc::new(Mutex::new(observer));
        let erased: Arc<Mutex<dyn SpaceObserver>> = observer_ref.clone();
        self.observers
            .write()
            .expect("RwLock is poisoned")
            .push(Arc::downgrade(&erased));
        SpaceObserverRef(observer_ref)
    }

    /// Notifies all registered observers about space modification `event`.
    pub fn notify_all_observers(&self, event: &SpaceEvent) {
        let mut cleanup = false;
        let observers = self.observers.read().expect("RwLock is poisoned");
        for observer in observers.iter() {
            if let Some(observer) = observer.upgrade() {
                observer.lock().expect("Mutex is poisoned").notify(event);
            } else {
                cleanup = true;
            }
        }
        drop(observers);
        if cleanup {
            self.observers.write().expect("RwLock is poisoned").retain(|w| w.strong_count() > 0);
        }
    }
}

impl Clone for SpaceCommon {
    fn clone(&self) -> Self {
        Self {
            //We don't want to clone observers when a space is cloned, as that leads to a situation
            // where an observer can't know which space an event pertains to
            observers: RwLock::new(vec![]),
        }
    }
}

/// An interface for visiting space atoms.
pub trait SpaceVisitor {
    /// Method is called by [Space::visit] implementation for each atom from the atomspace.
    fn accept(&mut self, atom: Cow<Atom>);
}

/// One can use closure instead of implementing [SpaceVisitor] interface manually.
impl<T> SpaceVisitor for T where T: FnMut(Cow<Atom>) {
    fn accept(&mut self, atom: Cow<Atom>) {
        (*self)(atom)
    }
}

/// Read-only space trait.
pub trait Space: std::fmt::Debug + std::fmt::Display {
    /// Access the SpaceCommon object owned by the Space
    fn common(&self) -> FlexRef<'_, SpaceCommon>;

    /// Executes `query` on the space and returns variable bindings found.
    /// Query may include sub-queries glued by [grounding::COMMA_SYMBOL] symbol. 
    /// Each [Bindings](crate::atom::matcher::Bindings) instance in the returned [BindingsSet]
    /// represents single result.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyperon_atom::{expr, bind_set, sym};
    /// use hyperon_atom::matcher::BindingsSet;
    /// use hyperon::space::grounding::GroundingSpace;
    ///
    /// let space = GroundingSpace::from_vec(vec![expr!("A" "B"), expr!("B" "C")]);
    /// let query = expr!("," ("A" x) (x "C"));
    ///
    /// let result = space.query(&query);
    ///
    /// assert_eq!(result, bind_set![{x: sym!("B")}]);
    /// ```
    fn query(&self, query: &Atom) -> BindingsSet;

    /// Streams query results to a callback without materializing BindingsSet.
    /// Callback returns true to continue, false to stop (early termination).
    /// Returns number of results delivered to callback.
    ///
    /// **Warning:** Default fallback provides API compatibility only and does not
    /// provide memory-bounded streaming guarantees. Backends that need streaming
    /// must override this method.
    fn visit_query(
        &self,
        query: &Atom,
        callback: &mut dyn FnMut(Bindings) -> bool,
    ) -> usize {
        let results = self.query(query);
        let mut count = 0;
        for binding in results {
            count += 1;
            if !callback(binding) {
                break;
            }
        }
        count
    }

    /// Executes `pattern` query on the space and for each result substitutes
    /// variables in `template` by the values from `pattern`. Returns results
    /// of the substitution.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyperon_common::assert_eq_no_order;
    /// use hyperon_atom::expr;
    /// use hyperon_space::Space;
    /// use hyperon::space::grounding::GroundingSpace;
    ///
    /// let space = GroundingSpace::from_vec(vec![expr!("A" "B"), expr!("A" "C")]);
    ///
    /// let result = space.subst(&expr!("A" x), &expr!("D" x));
    ///
    /// assert_eq_no_order!(result, vec![expr!("D" "B"), expr!("D" "C")]);
    /// ```
    fn subst(&self, pattern: &Atom, template: &Atom) -> Vec<Atom> {
        self.query(pattern).drain(0..)
            .map(| bindings | apply_bindings_to_atom_move(template.clone(), &bindings))
            .collect()
    }

    /// Returns the number of Atoms in the space, or None if this can't be determined
    fn atom_count(&self) -> Option<usize> {
        None
    }

    /// Visit each atom of the space and call [SpaceVisitor::accept] method.
    /// This method is optional. Return `Err(())` if method is not implemented.
    /// `Cow<Atom>` is used to allow passing both references and values. First
    /// is appropriate for collection based atomspace. Second one is more
    /// usable if atomspace is a generator or when values cannot be extracted
    /// easily and should be reconstructed instead.
    fn visit(&self, v: &mut dyn SpaceVisitor) -> Result<(), ()>;

    /// Returns an `&dyn `[Any](std::any::Any) for spaces where this is possible
    fn as_any(&self) -> &dyn std::any::Any;
}

/// Mutable space trait.
pub trait SpaceMut: Space {
    /// Adds `atom` into space.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyperon_atom::sym;
    /// use hyperon_atom::matcher::BindingsSet;
    /// use hyperon::space::grounding::GroundingSpace;
    ///
    /// let mut space = GroundingSpace::from_vec(vec![sym!("A")]);
    /// 
    /// space.add(sym!("B"));
    ///
    /// assert_eq!(space.query(&sym!("A")), BindingsSet::single());
    /// assert_eq!(space.query(&sym!("B")), BindingsSet::single());
    /// assert_eq!(space.query(&sym!("C")), BindingsSet::empty());
    /// ```
    fn add(&mut self, atom: Atom);

    /// Removes `atom` from space. Returns true if atom was found and removed,
    /// and false otherwise.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyperon_atom::sym;
    /// use hyperon_atom::matcher::BindingsSet;
    /// use hyperon::space::grounding::GroundingSpace;
    ///
    /// let mut space = GroundingSpace::from_vec(vec![sym!("A")]);
    /// 
    /// space.remove(&sym!("A"));
    ///
    /// assert_eq!(space.query(&sym!("A")), BindingsSet::empty());
    /// ```
    fn remove(&mut self, atom: &Atom) -> bool;

    /// Replaces `from` atom to `to` atom inside space. Doesn't add `to` when
    /// `from` is not found. Returns true if atom was found and replaced, and
    /// false otherwise.
    ///
    /// # Examples
    ///
    /// ```
    /// use hyperon_atom::sym;
    /// use hyperon_atom::matcher::BindingsSet;
    /// use hyperon::space::grounding::GroundingSpace;
    ///
    /// let mut space = GroundingSpace::from_vec(vec![sym!("A")]);
    /// 
    /// space.replace(&sym!("A"), sym!("B"));
    ///
    /// assert_eq!(space.query(&sym!("A")), BindingsSet::empty());
    /// assert_eq!(space.query(&sym!("B")), BindingsSet::single());
    /// ```
    fn replace(&mut self, from: &Atom, to: Atom) -> bool;

    /// Returns an `&mut dyn `[Any](std::any::Any) for spaces where this is possible
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
}

#[derive(Clone)]
pub struct DynSpace(Arc<RwLock<dyn SpaceMut + Send + Sync>>);

pub struct DynSpaceCommonRef<'a> {
    space: RwLockReadGuard<'a, dyn SpaceMut + Send + Sync + 'static>,
}

impl core::ops::Deref for DynSpaceCommonRef<'_> {
    type Target = SpaceCommon;

    fn deref(&self) -> &Self::Target {
        self.space.common().into_simple()
    }
}

impl DynSpace {
    pub fn new<T: SpaceMut + Send + Sync + 'static>(space: T) -> Self {
        let shared = Arc::new(RwLock::new(space));
        DynSpace(shared)
    }
    pub fn borrow(&self) -> RwLockReadGuard<'_, dyn SpaceMut + Send + Sync + 'static> {
        self.0.read().expect("RwLock is poisoned")
    }
    pub fn borrow_mut(&self) -> RwLockWriteGuard<'_, dyn SpaceMut + Send + Sync + 'static> {
        self.0.write().expect("RwLock is poisoned")
    }
    pub fn common(&self) -> DynSpaceCommonRef<'_> {
        DynSpaceCommonRef{ space: self.borrow() }
    }
}

impl<T: SpaceMut + Send + Sync + 'static> From<T> for DynSpace {
    fn from(value: T) -> Self {
        DynSpace::new(value)
    }
}

impl core::fmt::Debug for DynSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl Display for DynSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A space can be formatted (for a trace or an error atom) while it is being
        // mutated, e.g. a grounded op that writes the space and whose own logging walks
        // it. Display must not panic on that re-entrant borrow, so fall back to a stable
        // placeholder when the cell is already borrowed.
        match self.0.try_read() {
            Ok(space) => write!(f, "{}", &*space),
            Err(_) => write!(f, "<space>"),
        }
    }
}

impl PartialEq for DynSpace {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl hyperon_atom::Grounded for DynSpace {
    fn type_(&self) -> Atom {
        ATOM_TYPE_SPACE
    }

    fn as_match(&self) -> Option<&dyn CustomMatch> {
        Some(self)
    }
}

impl CustomMatch for DynSpace {
    fn match_(&self, other: &Atom) -> matcher::MatchResultIter {
        Box::new(self.borrow().query(other).into_iter())
    }
}

pub fn complex_query<F>(query: &Atom, single_query: F) -> BindingsSet
where
    F: Fn(&Atom) -> BindingsSet,
{
    log::debug!("complex_query: query: {}", query);
    match split_expr(query) {
        // Cannot match with COMMA_SYMBOL here, because Rust allows
        // it only when Atom has PartialEq and Eq derived.
        Some((sym @ Atom::Symbol(_), args)) if *sym == COMMA_SYMBOL => {
            args.fold(BindingsSet::single(),
                |mut acc, query| {
                    let result = if acc.is_empty() {
                        acc
                    } else {
                        acc.drain(0..).flat_map(|prev| -> BindingsSet {
                            let query = matcher::apply_bindings_to_atom_move(query.clone(), &prev);
                            let mut res = single_query(&query);
                            res.drain(0..)
                                .flat_map(|next| next.merge(&prev))
                                .collect()
                        }).collect()
                    };
                    log::debug!("ModuleSpace::query: current result: {}", result);
                    result
                })
        },
        _ => single_query(query),
    }
}
