use std::any::Any;
use std::fmt::{Debug, Display};
use std::sync::Mutex;

use hyperon_atom::matcher::BindingsSet;
use hyperon_atom::Atom;
use hyperon_common::FlexRef;
use hyperon_space::{DynSpace, Space, SpaceCommon, SpaceEvent, SpaceMut, SpaceVisitor};
use metta_on_mork::MorkSpace;

pub fn mork_space() -> DynSpace {
    DynSpace::new(LockedMorkSpace::new())
}

pub struct LockedMorkSpace {
    inner: Mutex<MorkSpace>,
    common: SpaceCommon,
}

impl LockedMorkSpace {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(MorkSpace::new()),
            common: SpaceCommon::default(),
        }
    }
}

impl Space for LockedMorkSpace {
    fn common(&self) -> FlexRef<'_, SpaceCommon> {
        FlexRef::from_simple(&self.common)
    }

    fn query(&self, query: &Atom) -> BindingsSet {
        self.inner.lock().unwrap().query(query)
    }

    fn atom_count(&self) -> Option<usize> {
        self.inner.lock().unwrap().atom_count()
    }

    fn subst(&self, pattern: &Atom, template: &Atom) -> Vec<Atom> {
        self.inner.lock().unwrap().subst(pattern, template)
    }

    fn visit(&self, v: &mut dyn SpaceVisitor) -> Result<(), ()> {
        self.inner.lock().unwrap().visit(v)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl SpaceMut for LockedMorkSpace {
    fn add(&mut self, atom: Atom) {
        self.inner.lock().unwrap().add(atom.clone());
        self.common.notify_all_observers(&SpaceEvent::Add(atom));
    }

    fn remove(&mut self, atom: &Atom) -> bool {
        let removed = self.inner.lock().unwrap().remove(atom);
        if removed {
            self.common.notify_all_observers(&SpaceEvent::Remove(atom.clone()));
        }
        removed
    }

    fn replace(&mut self, from: &Atom, to: Atom) -> bool {
        let replaced = self.inner.lock().unwrap().replace(from, to.clone());
        if replaced {
            self.common.notify_all_observers(&SpaceEvent::Replace(from.clone(), to));
        }
        replaced
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl Debug for LockedMorkSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Debug::fmt(&*self.inner.lock().unwrap(), f)
    }
}

impl Display for LockedMorkSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Display::fmt(&*self.inner.lock().unwrap(), f)
    }
}
